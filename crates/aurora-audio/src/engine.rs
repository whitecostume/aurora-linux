//! Resident low-latency PipeWire sound effect mixing engine (UF39).
//!
//! Architecture:
//! - Preloads decoded 48 kHz stereo `f32` PCM buffers from the active XDG
//!   Sound Theme (`aurora`, `aurora-minimal`, `aurora-silent`) into memory on
//!   startup or theme switch.
//! - Keeps a single persistent PipeWire playback stream (`aurora-system-sounds`,
//!   `AUTOCONNECT` so default-sink hotplug follows automatically) that mixes up
//!   to [`MAX_VOICES`] (4) concurrent cues with zero `fork/exec` per trigger.
//! - Debounces identical micro-interaction events within [`DEBOUNCE_WINDOW`]
//!   (50 ms) to prevent chatter.
//! - Deactivates the PipeWire stream (`set_active(false)`) after a brief tail
//!   once all voices finish draining, guaranteeing **zero periodic idle CPU
//!   wakeups**, and wakes immediately on `pw::channel` for `< 15 ms` p99
//!   trigger-to-write latency.
//! - Degrades gracefully to a silent no-op when PipeWire is absent (WSL/CI).

use std::{
    collections::HashMap,
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use aurora_common::{ipc::SoundEvent, settings::SoundTheme};
use lewton::inside_ogg::OggStreamReader;
use pipewire as pw;
use pw::spa;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Maximum simultaneous sound effect voices mixed in real time.
pub const MAX_VOICES: usize = 4;
/// Minimum interval between repeated triggers of the same micro-interaction.
pub const DEBOUNCE_WINDOW: Duration = Duration::from_millis(50);
/// Hard upper bound for synchronous shutdown/logout sound playback (UF39).
pub const MAX_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(1200);
/// Keep the stream hot for ~240 ms of silence after the last voice ends so
/// rapid consecutive clicks avoid pause/unpause round-trips, then go idle.
const IDLE_TAIL_FRAMES: usize = (SAMPLE_RATE as usize) * 240 / 1000;

/// Decoded 48 kHz interleaved stereo PCM bank for one XDG Sound Theme.
#[derive(Clone, Default)]
pub struct SoundBank {
    theme: SoundTheme,
    cues: HashMap<SoundEvent, Arc<[f32]>>,
}

impl SoundBank {
    pub fn load(theme: SoundTheme) -> Self {
        let mut cues = HashMap::new();
        if theme == SoundTheme::Silent {
            return Self { theme, cues };
        }
        let Some(root) = find_theme_dir(theme) else {
            return Self { theme, cues };
        };
        let stereo = root.join("stereo");
        for event in SoundEvent::ALL {
            let stem = event.theme_file();
            let ogg = stereo.join(format!("{stem}.ogg"));
            let wav = stereo.join(format!("{stem}.wav"));
            let pcm = if ogg.is_file() {
                decode_ogg_file(&ogg).ok()
            } else if wav.is_file() {
                decode_wav_file(&wav).ok()
            } else {
                None
            };
            if let Some(samples) = pcm
                && !samples.is_empty()
            {
                cues.insert(event, Arc::from(samples));
            }
        }
        Self { theme, cues }
    }

    pub fn theme(&self) -> SoundTheme {
        self.theme
    }

    pub fn get(&self, event: SoundEvent) -> Option<Arc<[f32]>> {
        self.cues.get(&event).cloned()
    }

    pub fn len(&self) -> usize {
        self.cues.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }
}

/// Locate `<sounds-root>/<theme-dir>` across override, system, user and dev paths.
pub fn find_theme_dir(theme: SoundTheme) -> Option<PathBuf> {
    let dir_name = theme.dir_name();
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(override_dir) = env::var_os("AURORA_SOUND_DIR") {
        roots.push(PathBuf::from(override_dir));
    }
    if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        roots.push(PathBuf::from(data_home).join("sounds"));
    }
    roots.push(PathBuf::from("/usr/share/sounds"));
    roots.push(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/assets/sounds"
    )));
    roots
        .into_iter()
        .map(|root| root.join(dir_name))
        .find(|candidate| candidate.join("index.theme").is_file())
}

/// Decode an OGG Vorbis file to 48 kHz interleaved stereo `f32` PCM.
pub fn decode_ogg_file(path: &Path) -> Result<Vec<f32>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    decode_ogg_bytes(&bytes)
}

pub fn decode_ogg_bytes(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut reader = OggStreamReader::new(Cursor::new(bytes)).context("opening Ogg Vorbis")?;
    let channels = reader.ident_hdr.audio_channels as usize;
    let src_rate = reader.ident_hdr.audio_sample_rate;
    if channels == 0 || src_rate == 0 {
        bail!("invalid Ogg Vorbis header");
    }
    let mut interleaved = Vec::new();
    while let Some(packet) = reader.read_dec_packet_itl().context("decoding Vorbis")? {
        if channels == 1 {
            for sample in packet {
                let f = f32::from(sample) / 32768.0;
                interleaved.push(f);
                interleaved.push(f);
            }
        } else {
            for frame in packet.chunks_exact(channels) {
                interleaved.push(f32::from(frame[0]) / 32768.0);
                interleaved.push(f32::from(frame[1]) / 32768.0);
            }
        }
    }
    if src_rate == SAMPLE_RATE {
        Ok(interleaved)
    } else {
        Ok(resample_stereo_linear(&interleaved, src_rate, SAMPLE_RATE))
    }
}

/// Minimal RIFF WAVE PCM16/F32 stereo/mono decoder (fallback for custom `.wav` cues).
pub fn decode_wav_file(path: &Path) -> Result<Vec<f32>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("not a WAVE file");
    }
    let mut pos = 12usize;
    let mut audio_fmt = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " && body.len() >= 16 {
            audio_fmt = u16::from_le_bytes(body[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
        } else if id == b"data" {
            data = Some(body);
        }
        pos = body_end + (size & 1);
    }
    let raw = data.context("WAVE missing data chunk")?;
    if channels == 0 || sample_rate == 0 {
        bail!("WAVE missing fmt chunk");
    }
    let ch = channels as usize;
    let mut out = Vec::new();
    match (audio_fmt, bits) {
        (1, 16) => {
            for frame in raw.chunks_exact(ch * 2) {
                let l = i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0;
                let r = if ch >= 2 {
                    i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768.0
                } else {
                    l
                };
                out.push(l);
                out.push(r);
            }
        }
        (3, 32) => {
            for frame in raw.chunks_exact(ch * 4) {
                let l = f32::from_le_bytes(frame[0..4].try_into().unwrap());
                let r = if ch >= 2 {
                    f32::from_le_bytes(frame[4..8].try_into().unwrap())
                } else {
                    l
                };
                out.push(l);
                out.push(r);
            }
        }
        _ => bail!("unsupported WAVE format {audio_fmt}/{bits}-bit"),
    }
    if sample_rate == SAMPLE_RATE {
        Ok(out)
    } else {
        Ok(resample_stereo_linear(&out, sample_rate, SAMPLE_RATE))
    }
}

fn resample_stereo_linear(src: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let src_frames = src.len() / CHANNELS;
    if src_frames < 2 {
        return src.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round() as usize;
    let mut dst = Vec::with_capacity(dst_frames * CHANNELS);
    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(src_frames - 2);
        let frac = (pos - idx as f64) as f32;
        let a = idx * CHANNELS;
        let b = (idx + 1) * CHANNELS;
        dst.push(src[a] + (src[b] - src[a]) * frac);
        dst.push(src[a + 1] + (src[b + 1] - src[a + 1]) * frac);
    }
    dst
}

struct ActiveVoice {
    pcm: Arc<[f32]>,
    cursor: usize,
    gain: f32,
    sequence: u64,
    triggered_at: Instant,
    first_written: bool,
}

/// Pure, allocation-free 4-voice stereo mixer with 50 ms micro-interaction
/// debounce and soft limiting. Shared between the PipeWire RT callback and
/// deterministic unit tests.
pub struct MixerCore {
    voices: [Option<ActiveVoice>; MAX_VOICES],
    last_trigger: HashMap<SoundEvent, Instant>,
    next_seq: u64,
    idle_frames: usize,
    last_latency_us: Arc<AtomicU64>,
}

impl Default for MixerCore {
    fn default() -> Self {
        Self::new()
    }
}

impl MixerCore {
    pub fn new() -> Self {
        Self {
            voices: [const { None }; MAX_VOICES],
            last_trigger: HashMap::new(),
            next_seq: 0,
            idle_frames: 0,
            last_latency_us: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn last_latency_micros(&self) -> u64 {
        self.last_latency_us.load(Ordering::Relaxed)
    }

    /// Enqueue `pcm` for playback. Returns `false` if suppressed by the 50 ms
    /// micro-interaction debounce window or if `pcm` is empty.
    pub fn trigger(&mut self, event: SoundEvent, pcm: Arc<[f32]>, gain: f32, now: Instant) -> bool {
        if pcm.is_empty() || gain <= 0.0 {
            return false;
        }
        if event.is_micro_interaction()
            && let Some(prev) = self.last_trigger.get(&event)
            && now.saturating_duration_since(*prev) < DEBOUNCE_WINDOW
        {
            return false;
        }
        self.last_trigger.insert(event, now);
        self.next_seq = self.next_seq.wrapping_add(1);
        let voice = ActiveVoice {
            pcm,
            cursor: 0,
            gain: gain.clamp(0.0, 1.0),
            sequence: self.next_seq,
            triggered_at: now,
            first_written: false,
        };
        self.idle_frames = 0;

        // Place in first free slot, or steal the oldest active voice.
        if let Some(slot) = self.voices.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(voice);
        } else if let Some(oldest) = self
            .voices
            .iter_mut()
            .min_by_key(|slot| slot.as_ref().map_or(0, |v| v.sequence))
        {
            *oldest = Some(voice);
        }
        true
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|slot| slot.is_some()).count()
    }

    /// Mix interleaved stereo `f32` samples into `out` (zero allocations).
    /// Returns the number of voices still active after filling `out`.
    pub fn mix_into(&mut self, out: &mut [f32], now: Instant) -> usize {
        out.fill(0.0);
        let mut active = 0usize;
        for slot in &mut self.voices {
            let Some(voice) = slot.as_mut() else {
                continue;
            };
            if !voice.first_written {
                voice.first_written = true;
                let us = now
                    .saturating_duration_since(voice.triggered_at)
                    .as_micros()
                    .min(u64::MAX as u128) as u64;
                self.last_latency_us.store(us, Ordering::Relaxed);
            }
            let remaining = voice.pcm.len().saturating_sub(voice.cursor);
            let count = remaining.min(out.len());
            let slice = &voice.pcm[voice.cursor..voice.cursor + count];
            let g = voice.gain;
            for (dst, src) in out[..count].iter_mut().zip(slice.iter()) {
                *dst += *src * g;
            }
            voice.cursor += count;
            if voice.cursor >= voice.pcm.len() {
                *slot = None;
            } else {
                active += 1;
            }
        }
        // Soft limiter prevents clipping when 2..4 voices overlap.
        for sample in out.iter_mut() {
            if sample.abs() > 0.90 {
                *sample = sample.tanh() * 0.96;
            }
        }
        if active == 0 {
            self.idle_frames = self.idle_frames.saturating_add(out.len() / CHANNELS);
        } else {
            self.idle_frames = 0;
        }
        active
    }

    pub fn should_suspend_idle(&self) -> bool {
        self.active_voices() == 0 && self.idle_frames >= IDLE_TAIL_FRAMES
    }
}

enum EngineCmd {
    Play {
        event: SoundEvent,
        pcm: Arc<[f32]>,
        gain: f32,
        triggered_at: Instant,
    },
    Stop,
}

/// Resident PipeWire sound effect engine owned by `aurora-shell`.
///
/// Cheap to hold on the UI thread: `play` simply looks up the preloaded PCM
/// slice and sends an `Arc` over `pw::channel` (non-blocking, zero
/// `fork/exec`, zero allocations on audio thread). If PipeWire starts after
/// the shell or restarts mid-session, `play` schedules a throttled background
/// reconnect so system sounds never stay permanently muted.
pub struct SoundEngine {
    bank: SoundBank,
    tx: Arc<Mutex<Option<pw::channel::Sender<EngineCmd>>>>,
    active: Arc<AtomicBool>,
    last_latency_us: Arc<AtomicU64>,
    last_connect: Mutex<Option<Instant>>,
    connecting: Arc<AtomicBool>,
}

const RECONNECT_COOLDOWN: Duration = Duration::from_secs(2);

impl SoundEngine {
    /// Start the resident PipeWire mixer thread for `theme`.
    /// Never returns an error: if PipeWire is unavailable (headless CI, WSL),
    /// returns an inert silent engine so callers stay clean.
    pub fn start(theme: SoundTheme) -> Self {
        let bank = SoundBank::load(theme);
        let active = Arc::new(AtomicBool::new(false));
        let last_latency_us = Arc::new(AtomicU64::new(0));
        let tx_slot = Arc::new(Mutex::new(None));
        let connecting = Arc::new(AtomicBool::new(false));
        if env::var_os("AURORA_AUDIO_NO_PIPEWIRE").is_some() {
            return Self {
                bank,
                tx: tx_slot,
                active,
                last_latency_us,
                last_connect: Mutex::new(None),
                connecting,
            };
        }

        let (pw_tx, pw_rx) = pw::channel::channel::<EngineCmd>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let active_clone = active.clone();
        let latency_clone = last_latency_us.clone();
        let tx_cleanup = tx_slot.clone();

        let spawned = thread::Builder::new()
            .name("aurora-audio-mixer".to_string())
            .spawn(move || {
                run_resident_loop(pw_rx, ready_tx, active_clone, latency_clone);
                if let Ok(mut guard) = tx_cleanup.lock() {
                    *guard = None;
                }
            });

        let connected = spawned.is_ok()
            && matches!(ready_rx.recv_timeout(Duration::from_millis(600)), Ok(true));
        if connected && let Ok(mut guard) = tx_slot.lock() {
            *guard = Some(pw_tx);
        }
        Self {
            bank,
            tx: tx_slot,
            active,
            last_latency_us,
            last_connect: Mutex::new(Some(Instant::now())),
            connecting,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.tx.lock().ok().is_some_and(|guard| guard.is_some())
    }

    pub fn theme(&self) -> SoundTheme {
        self.bank.theme()
    }

    /// Hot-reload the in-memory PCM bank when the user changes sound themes.
    pub fn set_theme(&mut self, theme: SoundTheme) {
        if self.bank.theme() != theme {
            self.bank = SoundBank::load(theme);
        }
    }

    fn schedule_reconnect(&self, pending: Option<(SoundEvent, Arc<[f32]>, f32)>) {
        if env::var_os("AURORA_AUDIO_NO_PIPEWIRE").is_some() {
            return;
        }
        let now = Instant::now();
        let Ok(mut last) = self.last_connect.lock() else {
            return;
        };
        if last.is_some_and(|prev| now.saturating_duration_since(prev) < RECONNECT_COOLDOWN) {
            return;
        }
        if self.connecting.swap(true, Ordering::AcqRel) {
            return;
        }
        *last = Some(now);
        drop(last);

        let tx_slot = self.tx.clone();
        let active_clone = self.active.clone();
        let latency_clone = self.last_latency_us.clone();
        let connecting_flag = self.connecting.clone();
        let spawned = thread::Builder::new()
            .name("aurora-audio-mixer".to_string())
            .spawn(move || {
                let (pw_tx, pw_rx) = pw::channel::channel::<EngineCmd>();
                let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
                let tx_install = tx_slot.clone();
                let _ = thread::Builder::new()
                    .name("aurora-audio-connect".to_string())
                    .spawn(move || {
                        let ok =
                            matches!(ready_rx.recv_timeout(Duration::from_millis(800)), Ok(true));
                        if ok {
                            if let Some((event, pcm, gain)) = pending {
                                let _ = pw_tx.send(EngineCmd::Play {
                                    event,
                                    pcm,
                                    gain,
                                    triggered_at: Instant::now(),
                                });
                            }
                            if let Ok(mut guard) = tx_install.lock() {
                                *guard = Some(pw_tx);
                            }
                        }
                        connecting_flag.store(false, Ordering::Release);
                    });
                run_resident_loop(pw_rx, ready_tx, active_clone, latency_clone);
                if let Ok(mut guard) = tx_slot.lock() {
                    *guard = None;
                }
            });
        if spawned.is_err() {
            self.connecting.store(false, Ordering::Release);
        }
    }

    /// Trigger a preloaded sound effect with `gain` (`0.0..=1.0`).
    /// Non-blocking; returns `true` if dispatched to the resident mixer.
    pub fn play(&self, event: SoundEvent, gain: f32) -> bool {
        let Some(pcm) = self.bank.get(event) else {
            return false;
        };
        if let Ok(mut guard) = self.tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            if tx
                .send(EngineCmd::Play {
                    event,
                    pcm: pcm.clone(),
                    gain,
                    triggered_at: Instant::now(),
                })
                .is_ok()
            {
                return true;
            }
            *guard = None;
        }
        self.schedule_reconnect(Some((event, pcm, gain)));
        false
    }

    pub fn last_latency_micros(&self) -> u64 {
        self.last_latency_us.load(Ordering::Relaxed)
    }

    pub fn is_streaming(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }
}

impl Drop for SoundEngine {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(EngineCmd::Stop);
        }
    }
}

fn build_audio_format_pod() -> Result<Vec<u8>> {
    let mut audio_info = spa::param::audio::AudioInfoRaw::new();
    audio_info.set_format(spa::param::audio::AudioFormat::F32LE);
    audio_info.set_rate(SAMPLE_RATE);
    audio_info.set_channels(CHANNELS as u32);
    let mut pos = [0u32; spa::param::audio::MAX_CHANNELS];
    pos[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    pos[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    audio_info.set_position(pos);

    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let values = spa::pod::serialize::PodSerializer::serialize(
        Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map_err(|err| anyhow::anyhow!("serializing audio format pod: {err:?}"))?
    .0
    .into_inner();
    Ok(values)
}

fn run_resident_loop(
    rx: pw::channel::Receiver<EngineCmd>,
    ready_tx: mpsc::SyncSender<bool>,
    active_flag: Arc<AtomicBool>,
    last_latency_us: Arc<AtomicU64>,
) {
    pw::init();
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        let _ = ready_tx.send(false);
        return;
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        let _ = ready_tx.send(false);
        return;
    };
    let Ok(core) = context.connect_rc(None) else {
        let _ = ready_tx.send(false);
        return;
    };
    let Ok(stream) = pw::stream::StreamRc::new(
        core,
        "aurora-system-sounds",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Notification",
            *pw::keys::NODE_NAME => "aurora-system-sounds",
            *pw::keys::APP_NAME => "Aurora System Sounds",
            // Hint a low ~10 ms quantum (512 samples @ 48 kHz) for <= 15 ms p99.
            *pw::keys::NODE_LATENCY => "512/48000",
        },
    ) else {
        let _ = ready_tx.send(false);
        return;
    };

    let mixer = Arc::new(Mutex::new(MixerCore {
        last_latency_us,
        ..MixerCore::new()
    }));

    let mixer_cb = mixer.clone();
    let mixer_state = mixer.clone();
    let active_state = active_flag.clone();
    let mainloop_err = mainloop.downgrade();
    let Ok(_listener) = stream
        .add_local_listener_with_user_data(())
        .state_changed(move |stream, (), _old, new| match new {
            pw::stream::StreamState::Streaming => {
                active_state.store(true, Ordering::Relaxed);
            }
            pw::stream::StreamState::Paused => {
                // If a sound was queued while the stream was still Connecting
                // (for example, the login chord on the shell's first frame),
                // activate now that PipeWire has negotiated the format.
                let has_voices = mixer_state
                    .lock()
                    .is_ok_and(|guard| guard.active_voices() > 0);
                if has_voices {
                    let _ = stream.set_active(true);
                } else {
                    active_state.store(false, Ordering::Relaxed);
                }
            }
            pw::stream::StreamState::Unconnected => {
                active_state.store(false, Ordering::Relaxed);
            }
            pw::stream::StreamState::Error(_) => {
                active_state.store(false, Ordering::Relaxed);
                if let Some(ml) = mainloop_err.upgrade() {
                    ml.quit();
                }
            }
            pw::stream::StreamState::Connecting => {}
        })
        .process(move |stream, ()| {
            let should_suspend = {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let datas = buffer.datas_mut();
                if datas.is_empty() {
                    return;
                }
                let stride = (CHANNELS * std::mem::size_of::<f32>()) as i32;
                let Some(bytes) = datas[0].data() else {
                    return;
                };
                let frame_bytes = stride as usize;
                let max_frames = bytes.len() / frame_bytes;
                let target_frames = max_frames.min(512);
                let sample_count = target_frames * CHANNELS;

                let mut stack_buf = [0.0f32; 512 * CHANNELS];
                let slice = &mut stack_buf[..sample_count];
                let suspend = if let Ok(mut guard) = mixer_cb.try_lock() {
                    guard.mix_into(slice, Instant::now());
                    guard.should_suspend_idle()
                } else {
                    slice.fill(0.0);
                    false
                };

                let out_bytes = sample_count * std::mem::size_of::<f32>();
                for (dst, sample) in bytes[..out_bytes]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(slice.iter())
                {
                    *dst = sample.to_le_bytes();
                }
                let chunk = datas[0].chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = stride;
                *chunk.size_mut() = out_bytes as u32;
                suspend
            };

            // Queue `buffer` back before deactivating the stream so the last
            // silence tail drains cleanly without stalling PipeWire.
            if should_suspend {
                let _ = stream.set_active(false);
            }
        })
        .register()
    else {
        let _ = ready_tx.send(false);
        return;
    };

    let Ok(pod_bytes) = build_audio_format_pod() else {
        let _ = ready_tx.send(false);
        return;
    };
    let Some(pod) = spa::pod::Pod::from_bytes(&pod_bytes) else {
        let _ = ready_tx.send(false);
        return;
    };
    let mut params = [pod];

    // Start INACTIVE so an idle desktop wakes the audio loop zero times until
    // the first sound triggers.
    let flags = pw::stream::StreamFlags::AUTOCONNECT
        | pw::stream::StreamFlags::MAP_BUFFERS
        | pw::stream::StreamFlags::INACTIVE;
    if stream
        .connect(spa::utils::Direction::Output, None, flags, &mut params)
        .is_err()
    {
        let _ = ready_tx.send(false);
        return;
    }

    let mainloop_weak = mainloop.downgrade();
    let stream_cmd = stream.clone();
    let mixer_cmd = mixer.clone();
    let _attached = rx.attach(mainloop.loop_(), move |cmd| match cmd {
        EngineCmd::Play {
            event,
            pcm,
            gain,
            triggered_at,
        } => {
            let triggered = mixer_cmd
                .lock()
                .map(|mut g| g.trigger(event, pcm, gain, triggered_at))
                .unwrap_or(false);
            // Only call `set_active(true)` once the stream has reached Paused;
            // if it is still Connecting, `state_changed` will activate it as
            // soon as format negotiation completes.
            if triggered && matches!(stream_cmd.state(), pw::stream::StreamState::Paused) {
                let _ = stream_cmd.set_active(true);
            }
        }
        EngineCmd::Stop => {
            if let Some(ml) = mainloop_weak.upgrade() {
                ml.quit();
            }
        }
    });

    let _ = ready_tx.send(true);
    mainloop.run();
}

/// Play one sound cue synchronously (used by `aurora-audio play <event>` for
/// login first-frame and systemd shutdown/reboot hooks).
///
/// Enforces a strict hard timeout capped at [`MAX_SHUTDOWN_TIMEOUT`] (1.2 s)
/// so a stalled or missing audio daemon can never delay shutdown or login.
pub fn play_blocking(
    event: SoundEvent,
    theme: SoundTheme,
    gain: f32,
    timeout: Duration,
) -> Result<()> {
    let budget = timeout.min(MAX_SHUTDOWN_TIMEOUT);
    if budget.is_zero() || gain <= 0.0 || theme == SoundTheme::Silent {
        return Ok(());
    }
    if env::var_os("AURORA_AUDIO_NO_PIPEWIRE").is_some() {
        return Ok(());
    }
    let bank = SoundBank::load(theme);
    let Some(pcm) = bank.get(event) else {
        return Ok(());
    };

    let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
    let (pw_tx, pw_rx) = pw::channel::channel::<()>();

    let _ = thread::Builder::new()
        .name("aurora-audio-oneshot".to_string())
        .spawn(move || {
            play_oneshot_pipewire(pcm, gain, pw_rx, done_tx);
        });

    if done_rx.recv_timeout(budget).is_err() {
        let _ = pw_tx.send(());
    }
    Ok(())
}

fn play_oneshot_pipewire(
    pcm: Arc<[f32]>,
    gain: f32,
    stop_rx: pw::channel::Receiver<()>,
    done_tx: mpsc::SyncSender<()>,
) {
    pw::init();
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        let _ = done_tx.send(());
        return;
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        let _ = done_tx.send(());
        return;
    };
    let Ok(core) = context.connect_rc(None) else {
        let _ = done_tx.send(());
        return;
    };
    let Ok(stream) = pw::stream::StreamRc::new(
        core,
        "aurora-system-sounds-oneshot",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Notification",
            *pw::keys::NODE_NAME => "aurora-system-sounds",
            *pw::keys::NODE_LATENCY => "512/48000",
        },
    ) else {
        let _ = done_tx.send(());
        return;
    };

    struct OneshotState {
        pcm: Arc<[f32]>,
        cursor: usize,
        gain: f32,
        tail_frames: usize,
    }

    let mainloop_done = mainloop.downgrade();
    let done_cb = done_tx.clone();
    let Ok(_listener) = stream
        .add_local_listener_with_user_data(OneshotState {
            pcm,
            cursor: 0,
            gain: gain.clamp(0.0, 1.0),
            tail_frames: 0,
        })
        .process(move |stream, st| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let stride = (CHANNELS * std::mem::size_of::<f32>()) as i32;
            let Some(bytes) = datas[0].data() else {
                return;
            };
            let max_frames = (bytes.len() / stride as usize).min(512);
            let sample_count = max_frames * CHANNELS;
            let out_bytes = sample_count * std::mem::size_of::<f32>();
            let remaining = st.pcm.len().saturating_sub(st.cursor);
            let copy_samples = remaining.min(sample_count);

            for (i, chunk) in bytes[..out_bytes]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let val = if i < copy_samples {
                    st.pcm[st.cursor + i] * st.gain
                } else {
                    0.0
                };
                *chunk = val.to_le_bytes();
            }
            st.cursor += copy_samples;
            if st.cursor >= st.pcm.len() {
                st.tail_frames += max_frames;
            }

            let chunk = datas[0].chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride;
            *chunk.size_mut() = out_bytes as u32;

            // Allow ~40 ms of silence tail for hardware buffer drain before exiting.
            if st.cursor >= st.pcm.len() && st.tail_frames >= (SAMPLE_RATE as usize / 25) {
                let _ = done_cb.send(());
                if let Some(ml) = mainloop_done.upgrade() {
                    ml.quit();
                }
            }
        })
        .register()
    else {
        let _ = done_tx.send(());
        return;
    };

    let Ok(pod_bytes) = build_audio_format_pod() else {
        let _ = done_tx.send(());
        return;
    };
    let Some(pod) = spa::pod::Pod::from_bytes(&pod_bytes) else {
        let _ = done_tx.send(());
        return;
    };
    let mut params = [pod];
    let flags = pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS;
    if stream
        .connect(spa::utils::Direction::Output, None, flags, &mut params)
        .is_err()
    {
        let _ = done_tx.send(());
        return;
    }

    let mainloop_stop = mainloop.downgrade();
    let _stop = stop_rx.attach(mainloop.loop_(), move |()| {
        if let Some(ml) = mainloop_stop.upgrade() {
            ml.quit();
        }
    });

    mainloop.run();
    let _ = done_tx.send(());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_aurora_and_minimal_ogg_assets_into_memory() {
        let aurora = SoundBank::load(SoundTheme::Aurora);
        assert_eq!(aurora.len(), SoundEvent::ALL.len());
        for event in SoundEvent::ALL {
            let pcm = aurora.get(event).expect("aurora cue loaded");
            assert!(pcm.len() >= 256, "cue {event:?} decoded too short");
            assert_eq!(pcm.len() % CHANNELS, 0, "stereo interleaved");
        }
        let minimal = SoundBank::load(SoundTheme::Minimal);
        assert_eq!(minimal.len(), SoundEvent::ALL.len());
        let silent = SoundBank::load(SoundTheme::Silent);
        assert!(silent.is_empty());
    }

    #[test]
    fn mixer_caps_concurrency_at_four_and_debounces_micro_interactions() {
        let mut mixer = MixerCore::new();
        let t0 = Instant::now();
        let tone: Arc<[f32]> = Arc::from(vec![0.4f32; 400]);

        // Duplicate micro-interaction within 50 ms is debounced.
        assert!(mixer.trigger(SoundEvent::ButtonClick, tone.clone(), 0.5, t0));
        assert!(!mixer.trigger(
            SoundEvent::ButtonClick,
            tone.clone(),
            0.5,
            t0 + Duration::from_millis(20),
        ));
        assert!(mixer.trigger(
            SoundEvent::ButtonClick,
            tone.clone(),
            0.5,
            t0 + Duration::from_millis(55),
        ));

        // Up to MAX_VOICES (4) active; 5th steals oldest without growing.
        assert!(mixer.trigger(SoundEvent::Notification, tone.clone(), 0.5, t0));
        assert!(mixer.trigger(SoundEvent::TrashMove, tone.clone(), 0.5, t0));
        assert!(mixer.trigger(SoundEvent::Screenshot, tone.clone(), 0.5, t0));
        assert_eq!(mixer.active_voices(), MAX_VOICES);

        let mut out = vec![0.0f32; 512];
        let remaining = mixer.mix_into(&mut out, t0 + Duration::from_millis(2));
        assert_eq!(remaining, 0);
        // Soft limiter keeps mixed output strictly within [-1.0, 1.0].
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        assert!(mixer.last_latency_micros() <= 15_000);
    }

    #[test]
    fn mixer_enters_idle_suspend_after_drain_tail() {
        let mut mixer = MixerCore::new();
        let t0 = Instant::now();
        let tone: Arc<[f32]> = Arc::from(vec![0.25f32; 128]);
        assert!(mixer.trigger(SoundEvent::TabSwitch, tone, 0.8, t0));
        let mut buf = vec![0.0f32; 512 * CHANNELS];
        mixer.mix_into(&mut buf, t0);
        assert!(!mixer.should_suspend_idle());
        // After ~300 ms of silence frames, mixer requests stream deactivation.
        for _ in 0..30 {
            mixer.mix_into(&mut buf, t0);
        }
        assert!(mixer.should_suspend_idle());
    }

    #[test]
    fn blocking_shutdown_sound_respects_hard_timeout_without_pipewire() {
        let start = Instant::now();
        let result = play_blocking(
            SoundEvent::DesktopLogout,
            SoundTheme::Aurora,
            0.8,
            Duration::from_millis(120),
        );
        assert!(result.is_ok());
        assert!(
            start.elapsed() < Duration::from_millis(800),
            "play_blocking exceeded bounded shutdown timeout: {:?}",
            start.elapsed()
        );
    }
}
