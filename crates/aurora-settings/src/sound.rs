//! Sound settings state, PipeWire device/stream polling, and action controls
//! (UF41).

use std::{
    fs,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use aurora_audio::{AppStream, Audio, AudioDevice, AudioState};
use aurora_common::{ipc::SoundEvent, settings::SoundTheme};

/// One ALSA card from `/proc/asound/cards` (fallback readout when PipeWire is down).
#[derive(Clone, PartialEq, Eq)]
pub struct SoundCard {
    pub index: String,
    pub name: String,
}

/// Interactive controls emitted by `sound_view.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    SelectOutput(u32),
    OutputMute,
    OutputVolumeSlider,
    OutputVolumeStep(i8),
    TestOutput,
    SelectInput(u32),
    MicMute,
    MicVolumeSlider,
    MicVolumeStep(i8),
    StreamMute(u32),
    StreamVolumeSlider(u32),
    StreamVolumeStep(u32, i8),
    ToggleEnabled,
    SetTheme(SoundTheme),
    EffectsVolumeSlider,
    EffectsVolumeStep(i8),
    ToggleStartup,
    ToggleShutdown,
    ToggleInteraction,
    ToggleNotifications,
    ToggleSystemEvents,
    ToggleRichAnimations,
    Preview(SoundEvent),
}

/// Which slider is currently being dragged with the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderTarget {
    Output,
    Mic,
    Effects,
    Stream(u32),
}

#[derive(Default, PartialEq, Eq)]
struct Snapshot {
    cards: Vec<SoundCard>,
    audio: Option<AudioState>,
    sink: Option<(String, u8, bool)>,
}

impl Snapshot {
    fn read() -> Self {
        let cards = fs::read_to_string("/proc/asound/cards")
            .map(|text| text.lines().filter_map(parse_card).collect())
            .unwrap_or_default();
        let audio_ctl = Audio::new();
        let audio = audio_ctl.full_state().ok();
        let sink = audio
            .as_ref()
            .and_then(|state| state.default_sink())
            .map(|s| (s.description.clone(), s.volume, s.muted))
            .or_else(|| {
                let level = audio_ctl.status().ok()?;
                Some((audio_ctl.sink_name().ok()?, level.volume, level.muted))
            });
        Self { cards, audio, sink }
    }
}

fn parse_card(line: &str) -> Option<SoundCard> {
    // " 0 [PCH            ]: HDA-Intel - HDA Intel PCH"
    let (index, rest) = line.split_once('[')?;
    let index = index.trim();
    if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (_, rest) = rest.split_once(']')?;
    let name = rest
        .split_once(':')
        .and_then(|(_, tail)| tail.split_once(" - "))
        .map_or_else(|| rest.trim(), |(_, model)| model.trim());
    Some(SoundCard {
        index: index.to_owned(),
        name: name.to_owned(),
    })
}

#[derive(Default)]
pub struct Page {
    snapshot: Snapshot,
    worker: Option<JoinHandle<Snapshot>>,
    last_read: Option<Instant>,
}

impl Page {
    pub fn cards(&self) -> &[SoundCard] {
        &self.snapshot.cards
    }

    pub fn sink(&self) -> Option<&(String, u8, bool)> {
        self.snapshot.sink.as_ref()
    }

    pub fn sinks(&self) -> &[AudioDevice] {
        self.snapshot
            .audio
            .as_ref()
            .map_or(&[], |a| a.sinks.as_slice())
    }

    pub fn sources(&self) -> &[AudioDevice] {
        self.snapshot
            .audio
            .as_ref()
            .map_or(&[], |a| a.sources.as_slice())
    }

    pub fn streams(&self) -> &[AppStream] {
        self.snapshot
            .audio
            .as_ref()
            .map_or(&[], |a| a.streams.as_slice())
    }

    pub fn active_mic_apps(&self) -> &[String] {
        self.snapshot
            .audio
            .as_ref()
            .map_or(&[], |a| a.active_mic_apps.as_slice())
    }

    pub fn default_source(&self) -> Option<&AudioDevice> {
        self.snapshot
            .audio
            .as_ref()
            .and_then(|a| a.default_source())
    }

    pub fn set_output_device(&mut self, id: u32) {
        if let Some(audio) = self.snapshot.audio.as_mut() {
            for sink in &mut audio.sinks {
                sink.is_default = sink.id == id;
            }
            if let Some(sel) = audio.sinks.iter().find(|s| s.id == id) {
                self.snapshot.sink = Some((sel.description.clone(), sel.volume, sel.muted));
            }
        }
        thread::spawn(move || {
            let _ = Audio::new().set_default_node(id);
        });
        self.last_read = None;
    }

    pub fn set_input_device(&mut self, id: u32) {
        if let Some(audio) = self.snapshot.audio.as_mut() {
            for src in &mut audio.sources {
                src.is_default = src.id == id;
            }
        }
        thread::spawn(move || {
            let _ = Audio::new().set_default_node(id);
        });
        self.last_read = None;
    }

    pub fn set_output_volume(&mut self, percent: u8) {
        let pct = percent.min(100);
        if let Some(sink) = self.snapshot.sink.as_mut() {
            sink.1 = pct;
        }
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(sink) = audio.sinks.iter_mut().find(|s| s.is_default)
        {
            sink.volume = pct;
        }
        thread::spawn(move || {
            let _ = Audio::new().set_volume(pct);
        });
    }

    pub fn toggle_output_mute(&mut self) {
        if let Some(sink) = self.snapshot.sink.as_mut() {
            sink.2 = !sink.2;
        }
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(sink) = audio.sinks.iter_mut().find(|s| s.is_default)
        {
            sink.muted = !sink.muted;
        }
        thread::spawn(|| {
            let _ = Audio::new().toggle_mute();
        });
    }

    pub fn set_mic_volume(&mut self, percent: u8) {
        let pct = percent.min(100);
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(src) = audio.sources.iter_mut().find(|s| s.is_default)
        {
            src.volume = pct;
        }
        thread::spawn(move || {
            let _ = Audio::new().set_source_volume(pct);
        });
    }

    pub fn toggle_mic_mute(&mut self) {
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(src) = audio.sources.iter_mut().find(|s| s.is_default)
        {
            src.muted = !src.muted;
        }
        thread::spawn(|| {
            let _ = Audio::new().toggle_source_mute();
        });
    }

    pub fn set_stream_volume(&mut self, id: u32, percent: u8) {
        let pct = percent.min(100);
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(stream) = audio.streams.iter_mut().find(|s| s.id == id)
        {
            stream.volume = pct;
        }
        thread::spawn(move || {
            let _ = Audio::new().set_node_volume(id, pct);
        });
    }

    pub fn toggle_stream_mute(&mut self, id: u32) {
        if let Some(audio) = self.snapshot.audio.as_mut()
            && let Some(stream) = audio.streams.iter_mut().find(|s| s.id == id)
        {
            stream.muted = !stream.muted;
        }
        thread::spawn(move || {
            let _ = Audio::new().toggle_node_mute(id);
        });
    }

    pub fn refresh(&mut self) {
        // Use one worker so an unresponsive audio service cannot stall input
        // or accumulate processes on every poll.
        if self.worker.is_none() {
            self.last_read = Some(Instant::now());
            self.worker = Some(thread::spawn(Snapshot::read));
        }
    }

    pub fn poll(&mut self, visible: bool) -> bool {
        let mut changed = false;
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(worker) = self.worker.take()
            && let Ok(snapshot) = worker.join()
            && snapshot != self.snapshot
        {
            self.snapshot = snapshot;
            changed = true;
        }
        if visible
            && self
                .last_read
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            self.refresh();
        }
        changed
    }
}
