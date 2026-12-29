//! Trusted native candidate panel daemon (`aurora-ime-panel`, UF22 / ADR-0004).
//!
//! * Live daemon mode: connects to Fcitx5's isolated IME D-Bus (`aurora-ime.bus`),
//!   receives `org.kde.impanel` / `org.kde.impanel2` updates, maps a trusted
//!   `zwlr_layer_shell_v1` `Layer::Overlay` surface (`namespace = "aurora-ime-panel"`),
//!   tracks exact `text-input-v3` cursor rectangles via `aurora-control.sock`
//!   (`ime.cursor`) with automatic fallback to `SetSpotRect` for XIM/D-Bus apps,
//!   clamps inside the active output work area, and handles hover, left-click
//!   selection, scroll-wheel paging, and right-click candidate pin/delete menu.
//! * Deterministic fixture & tooling modes: `--fixture` / `--render-png`,
//!   `--capsule-png`, `--import-dict`, `--cloud-*`, and `--benchmark-latency`.

use std::{
    env,
    io::{BufRead, BufReader, Write as _},
    os::fd::AsRawFd,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    ipc::{
        CONTROL_PROTOCOL_VERSION, CONTROL_SOCKET_NAME, ControlRequest, ControlResponse,
        ImeCursorSnapshot,
    },
    settings::Settings,
    theme::Theme,
};
use aurora_ime::{
    cloud::{CloudPinyinConfig, CloudProvider, RuntimeImeStatus, query_cloud_pinyin},
    dict::import_dictionary_file,
    panel::{
        CandidateItem, CandidateLayout, CandidateState, CapsuleState, CursorRect, HitTarget,
        OutputBounds, build_candidate_scene, build_capsule_scene, hit_target_from_name,
        place_capsule, place_panel,
    },
    rime::{SogouHabits, spawn_background_warmup},
};
use aurora_scene::{Snapshot as SceneSnapshot, raster::RasterTarget};
use aurora_text::TextRenderer;
use clap::Parser;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use zbus::{blocking::connection::Builder, interface, object_server::SignalEmitter};

#[derive(Parser)]
#[command(
    name = "aurora-ime-panel",
    about = "Aurora trusted scene-tree IME candidate panel (UF22)"
)]
struct Args {
    /// Load a CandidateState JSON fixture instead of connecting to Fcitx kimpanel.
    #[arg(long)]
    fixture: Option<PathBuf>,
    /// Render the candidate panel to a PNG file.
    #[arg(long)]
    render_png: Option<PathBuf>,
    /// Render a floating status capsule PNG fixture.
    #[arg(long)]
    capsule_png: Option<PathBuf>,
    /// Fractional scale in 1/120 units (default 120 = 1.0x).
    #[arg(long, default_value_t = 120)]
    scale_120: u32,
    /// Override layout orientation (`horizontal` or `vertical`).
    #[arg(long)]
    layout: Option<String>,
    /// Cursor rectangle `x,y,w,h` for clamping calculation (printed as JSON when set).
    #[arg(long)]
    cursor_rect: Option<String>,
    /// Output bounds `x,y,w,h` for clamping calculation.
    #[arg(long, default_value = "88,32,1352,868")]
    output_bounds: String,
    /// Import a Sogou `.scel` or `.txt` dictionary file into user Rime dict.
    #[arg(long)]
    import_dict: Option<PathBuf>,
    /// Print Cloud Pinyin status JSON.
    #[arg(long)]
    cloud_status: bool,
    /// Enable optional Cloud Pinyin (requires `--confirm`).
    #[arg(long)]
    cloud_enable: bool,
    /// Disable optional Cloud Pinyin.
    #[arg(long)]
    cloud_disable: bool,
    /// Explicit user privacy confirmation for `--cloud-enable`.
    #[arg(long)]
    confirm: bool,
    /// Cloud Pinyin provider (`google`, `baidu`, or `custom`).
    #[arg(long)]
    cloud_provider: Option<String>,
    /// Custom HTTPS endpoint when `--cloud-provider custom`.
    #[arg(long)]
    cloud_url: Option<String>,
    /// Benchmark panel layout + rasterization latency over N iterations.
    #[arg(long)]
    benchmark_latency: Option<usize>,
}

fn parse_rect4(spec: &str) -> Result<(i32, i32, i32, i32)> {
    let parts: Vec<i32> = spec
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("invalid rectangle {spec:?}, expected x,y,w,h"))?;
    anyhow::ensure!(parts.len() == 4, "expected 4 integers in {spec:?}");
    Ok((parts[0], parts[1], parts[2], parts[3]))
}

struct SharedPanelState {
    candidate: CandidateState,
    preedit_shown: bool,
    visible: bool,
    kimpanel_enabled: bool,
    current_im: String,
    /// True only when a non-English IME engine (e.g. Rime/Pinyin/Shuangpin)
    /// is active in Fcitx5; false when the plain English keyboard (`keyboard-us`
    /// or Fcitx5 inactive `State == 1`) is active so clicking an input box in
    /// English mode never pops up the floating capsule.
    ime_engine_active: bool,
    chinese_active: bool,
    punct_chinese: bool,
    traditional: bool,
    capsule_hovered: Option<HitTarget>,
    capsule_dirty: bool,
    input_focused: bool,
    sync_requested: bool,
    spot_rect: Option<CursorRect>,
    dirty: bool,
    pending_actions: Vec<PanelAction>,
    generation: u64,
}

impl Default for SharedPanelState {
    fn default() -> Self {
        Self {
            candidate: CandidateState::default(),
            preedit_shown: false,
            visible: false,
            kimpanel_enabled: false,
            current_im: "rime".to_string(),
            ime_engine_active: true,
            chinese_active: true,
            punct_chinese: true,
            traditional: false,
            capsule_hovered: None,
            capsule_dirty: true,
            input_focused: false,
            sync_requested: false,
            spot_rect: None,
            dirty: false,
            pending_actions: Vec::new(),
            generation: 0,
        }
    }
}

impl SharedPanelState {
    fn clear_active_session(&mut self) {
        let was_shown = self.visible
            || self.kimpanel_enabled
            || self.preedit_shown
            || !self.candidate.candidates.is_empty()
            || !self.candidate.preedit.is_empty();
        self.visible = false;
        self.preedit_shown = false;
        self.kimpanel_enabled = false;
        self.spot_rect = None;
        self.candidate.candidates.clear();
        self.candidate.preedit.clear();
        self.candidate.preedit_segments.clear();
        self.candidate.aux_up.clear();
        self.candidate.hovered = None;
        self.candidate.context_menu_index = None;
        self.candidate.show_preedit_fallback = false;
        if was_shown {
            self.dirty = true;
            self.capsule_dirty = true;
        }
    }
}

fn should_clear_ime_session(prev: Option<&ImeCursorSnapshot>, next: &ImeCursorSnapshot) -> bool {
    if next.sensitive || next.focused_app_id.is_none() {
        return true;
    }
    let Some(prev) = prev else {
        return false;
    };
    let app_changed = prev.focused_app_id.is_some() && prev.focused_app_id != next.focused_app_id;
    let deactivated = prev.active && !next.active;
    app_changed || deactivated
}

#[derive(Clone, Debug)]
enum PanelAction {
    SelectCandidate(i32),
    PageUp,
    PageDown,
    ToggleChinese,
    TogglePunct,
    ToggleTrad,
    CycleSchema,
    PinCandidate(usize),
    AddCustomPhrase(usize),
    DeleteCandidate(usize),
}

fn is_english_im_id(im: &str) -> bool {
    let lower = im.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with("keyboard-")
        || matches!(lower.as_str(), "en" | "us" | "english")
}

fn should_show_capsule(
    has_focused_app: bool,
    sensitive: bool,
    cursor_active: bool,
    kimpanel_enabled: bool,
    visible: bool,
    ime_engine_active: bool,
) -> bool {
    has_focused_app
        && !sensitive
        && ime_engine_active
        && (cursor_active || kimpanel_enabled || visible)
}

fn apply_fcitx_controller_state(
    st: &mut SharedPanelState,
    current_im: String,
    state_code: i32,
) -> bool {
    let engine_active = state_code != 1 && !is_english_im_id(&current_im);
    let im_changed = st.current_im != current_im;
    let engine_changed = st.ime_engine_active != engine_active;
    let mut changed = false;
    if im_changed {
        st.current_im = current_im;
        changed = true;
    }
    if engine_changed {
        st.ime_engine_active = engine_active;
        changed = true;
    }
    // When switching to/from English (`keyboard-us` or inactive state 1), or
    // switching engines, align `chinese_active` with the engine state. When
    // staying inside an active engine (e.g. Rime Shift-ASCII submode), preserve
    // the finer-grained `/Fcitx/im` kimpanel property state.
    if (!engine_active || im_changed || engine_changed) && st.chinese_active != engine_active {
        st.chinese_active = engine_active;
        changed = true;
    }
    if changed {
        st.capsule_dirty = true;
    }
    changed
}

/// Parse one kimpanel property string (`key:label:icon:tip:hint`) and update
/// shared capsule/status fields. Returns true when any field changed.
fn apply_kimpanel_property(st: &mut SharedPanelState, prop: &str) -> bool {
    let mut parts = prop.split(':');
    let key = parts.next().unwrap_or_default();
    let label = parts.next().unwrap_or_default();
    let icon = parts.next().unwrap_or_default();
    let mut changed = false;
    if key == "/Fcitx/im" || key.ends_with("/im") {
        if !label.is_empty() && st.candidate.engine_label != label {
            st.candidate.engine_label = label.to_string();
            st.dirty = true;
            changed = true;
        }
        let is_keyboard_icon = icon.contains("keyboard");
        let is_english_label = is_english_im_id(label);
        let next_chinese = !(is_keyboard_icon || is_english_label);
        if st.chinese_active != next_chinese {
            st.chinese_active = next_chinese;
            changed = true;
        }
        let next_engine_active = if is_keyboard_icon {
            false
        } else if !is_english_label {
            true
        } else {
            !is_english_im_id(&st.current_im)
        };
        if st.ime_engine_active != next_engine_active {
            st.ime_engine_active = next_engine_active;
            changed = true;
        }
    } else if key.contains("punctuation") {
        let next_punct = if icon.contains("inactive") || label == "." {
            false
        } else if icon.contains("active") || !label.is_empty() {
            true
        } else {
            st.punct_chinese
        };
        if st.punct_chinese != next_punct {
            st.punct_chinese = next_punct;
            changed = true;
        }
    } else if key.contains("chttrans") {
        let next_trad = if icon.contains("active") && !icon.contains("inactive") {
            true
        } else if icon.contains("inactive") {
            false
        } else {
            st.traditional
        };
        if st.traditional != next_trad {
            st.traditional = next_trad;
            changed = true;
        }
    }
    if changed {
        st.capsule_dirty = true;
    }
    changed
}

/// D-Bus kimpanel receiver on Fcitx5's private IME bus (`org.kde.impanel2` +
/// `org.kde.impanel` signals).
struct KimpanelService {
    shared: Arc<Mutex<SharedPanelState>>,
    cloud_seq: Arc<AtomicU64>,
}

#[interface(name = "org.kde.impanel2")]
impl KimpanelService {
    fn set_spot_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        if let Ok(mut st) = self.shared.lock()
            && w >= 0
            && h >= 0
        {
            st.spot_rect = Some(CursorRect {
                x,
                y,
                width: w.max(1),
                height: h.max(1),
            });
            st.dirty = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn set_lookup_table(
        &self,
        labels: Vec<String>,
        texts: Vec<String>,
        _attrs: Vec<String>,
        has_prev: bool,
        has_next: bool,
        cursor: i32,
        layout: i32,
    ) {
        let mut trigger_cloud: Option<(String, u64)> = None;
        if let Ok(mut st) = self.shared.lock() {
            let habits = SogouHabits::load();
            let cloud_cfg = CloudPinyinConfig::load();
            let safe = aurora_appd::ime_engine::is_safe_mode();
            st.candidate.candidates = labels
                .into_iter()
                .zip(texts)
                .map(|(label, text)| CandidateItem {
                    label,
                    text,
                    comment: String::new(),
                    cloud: false,
                })
                .collect();
            st.candidate.has_prev = has_prev;
            st.candidate.has_next = has_next;
            st.candidate.selected = if st.candidate.candidates.is_empty() {
                0
            } else {
                usize::try_from(cursor)
                    .unwrap_or(0)
                    .min(st.candidate.candidates.len() - 1)
            };
            st.candidate.hovered = None;
            st.candidate.context_menu_index = None;
            st.candidate.layout = match layout {
                1 => CandidateLayout::Vertical,
                0 if habits.vertical_candidates => CandidateLayout::Vertical,
                _ => CandidateLayout::Horizontal,
            };
            st.candidate.safe_mode = safe;
            st.candidate.engine_network_allowed = cloud_cfg.is_active(safe);
            st.candidate.show_preedit_fallback =
                st.preedit_shown && !st.candidate.preedit.is_empty();
            st.visible = !st.candidate.candidates.is_empty() || st.candidate.show_preedit_fallback;
            st.generation = st.generation.wrapping_add(1);
            st.dirty = true;

            if cloud_cfg.is_active(safe) && st.candidate.preedit.len() >= 2 {
                let seq = self.cloud_seq.fetch_add(1, Ordering::SeqCst) + 1;
                trigger_cloud = Some((st.candidate.preedit.clone(), seq));
            }
        }
        if let Some((preedit, seq)) = trigger_cloud {
            let shared = Arc::clone(&self.shared);
            let cloud_seq = Arc::clone(&self.cloud_seq);
            std::thread::spawn(move || {
                let cfg = CloudPinyinConfig::load();
                let safe = aurora_appd::ime_engine::is_safe_mode();
                let sensitive = query_compositor_cursor()
                    .map(|snap| snap.sensitive)
                    .unwrap_or(false);
                let reply = query_cloud_pinyin(&cfg, &preedit, sensitive, safe);
                if let Some(word) = reply.candidate
                    && cloud_seq.load(Ordering::SeqCst) == seq
                    && let Ok(mut st) = shared.lock()
                    && st.candidate.preedit == preedit
                    && !st.candidate.candidates.iter().any(|c| c.text == word)
                {
                    // Append at the tail so Fcitx5's Up/Down cursor and
                    // SelectCandidate(0..n) indices stay aligned 1:1.
                    let next_label = (st.candidate.candidates.len() + 1).to_string();
                    st.candidate.candidates.push(CandidateItem {
                        label: next_label,
                        text: word,
                        comment: String::new(),
                        cloud: true,
                    });
                    st.dirty = true;
                }
            });
        }
    }

    fn update_preedit_text(&self, text: String, _attr: String) {
        if let Ok(mut st) = self.shared.lock() {
            st.candidate.preedit_segments = text
                .split('\'')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            st.candidate.preedit = text;
            st.candidate.show_preedit_fallback =
                st.preedit_shown && !st.candidate.preedit.is_empty();
            st.visible = !st.candidate.candidates.is_empty() || st.candidate.show_preedit_fallback;
            st.dirty = true;
        }
    }

    fn update_preedit_caret(&self, pos: i32) {
        if let Ok(mut st) = self.shared.lock() {
            st.candidate.preedit_cursor = usize::try_from(pos).unwrap_or(0);
            st.dirty = true;
        }
    }

    fn update_aux(&self, text: String, _attr: String) {
        if let Ok(mut st) = self.shared.lock() {
            st.candidate.aux_up = text;
            st.dirty = true;
        }
    }

    fn show_lookup_table(&self, show: bool) {
        if let Ok(mut st) = self.shared.lock() {
            if !show {
                st.candidate.candidates.clear();
                st.candidate.context_menu_index = None;
            }
            st.visible = show || st.candidate.show_preedit_fallback;
            st.dirty = true;
        }
    }

    fn show_preedit(&self, show: bool) {
        if let Ok(mut st) = self.shared.lock() {
            st.preedit_shown = show;
            if !show {
                st.candidate.preedit.clear();
                st.candidate.preedit_segments.clear();
            }
            st.candidate.show_preedit_fallback =
                st.preedit_shown && !st.candidate.preedit.is_empty();
            st.visible = !st.candidate.candidates.is_empty() || st.candidate.show_preedit_fallback;
            st.dirty = true;
        }
    }

    fn show_aux(&self, show: bool) {
        if let Ok(mut st) = self.shared.lock() {
            if !show {
                st.candidate.aux_up.clear();
            }
            st.dirty = true;
        }
    }

    fn enable(&self, enabled: bool) {
        if let Ok(mut st) = self.shared.lock()
            && st.kimpanel_enabled != enabled
        {
            st.kimpanel_enabled = enabled;
            st.capsule_dirty = true;
        }
    }

    fn register_properties(&self, props: Vec<String>) {
        let snapshot = if let Ok(mut st) = self.shared.lock() {
            for prop in &props {
                apply_kimpanel_property(&mut st, prop);
            }
            Some(runtime_status_from_shared(&st))
        } else {
            None
        };
        if let Some(status) = snapshot {
            let _ = status.write();
        }
    }

    fn update_property(&self, prop: String) {
        let snapshot = if let Ok(mut st) = self.shared.lock() {
            if apply_kimpanel_property(&mut st, &prop) {
                Some(runtime_status_from_shared(&st))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(status) = snapshot {
            let _ = status.write();
        }
    }

    #[zbus(signal)]
    async fn select_candidate(emitter: &SignalEmitter<'_>, index: i32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn lookup_table_page_up(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn lookup_table_page_down(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn trigger_property(emitter: &SignalEmitter<'_>, key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn panel_created2(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn runtime_status_from_shared(st: &SharedPanelState) -> RuntimeImeStatus {
    let settings = Settings::load();
    aurora_i18n::set_language(settings.language);
    let safe = aurora_appd::ime_engine::is_safe_mode();
    let cloud = CloudPinyinConfig::load();
    let cloud_active = cloud.is_active(safe);
    let third_party_net = aurora_appd::ime_engine::EngineRegistry::load()
        .map(|reg| reg.engines.values().any(|e| e.enabled && e.network_allowed))
        .unwrap_or(false);
    let net_active = cloud_active || (!safe && third_party_net);
    let habits = SogouHabits::load();
    let cap = CapsuleState::localized(
        st.chinese_active,
        st.punct_chinese,
        st.traditional,
        habits.schema,
        cloud_active,
        safe,
        net_active,
    );
    RuntimeImeStatus {
        lang_label: cap.lang_label,
        chinese_active: st.chinese_active,
        current_im: st.current_im.clone(),
        engine_label: st.candidate.engine_label.clone(),
        punct_chinese: st.punct_chinese,
        traditional: st.traditional,
        mode_label: cap.mode_label,
        net_active,
        safe_mode: safe,
        input_focused: st.input_focused || st.kimpanel_enabled || st.visible,
    }
}

fn publish_runtime_status(engine_label: &str) {
    let mut st = SharedPanelState::default();
    st.candidate.engine_label = engine_label.to_string();
    st.chinese_active = !is_english_im_id(engine_label);
    let status = runtime_status_from_shared(&st);
    let _ = status.write();
}

fn sync_from_fcitx_controller(
    conn: &zbus::blocking::Connection,
    shared: &Arc<Mutex<SharedPanelState>>,
) {
    let Ok(proxy) = zbus::blocking::Proxy::new(
        conn,
        "org.fcitx.Fcitx5",
        "/controller",
        "org.fcitx.Fcitx.Controller1",
    ) else {
        return;
    };
    let Ok(current_im) = proxy.call::<_, _, String>("CurrentInputMethod", &()) else {
        return;
    };
    let state_code = proxy.call::<_, _, i32>("State", &()).unwrap_or(2);
    let to_publish = if let Ok(mut st) = shared.lock() {
        if apply_fcitx_controller_state(&mut st, current_im, state_code) {
            Some(runtime_status_from_shared(&st))
        } else {
            None
        }
    } else {
        None
    };
    if let Some(status) = to_publish {
        let _ = status.write();
    }
}

/// Query compositor's read-only `ime.cursor` over `aurora-control.sock`.
fn query_compositor_cursor() -> Option<ImeCursorSnapshot> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")?;
    let sock = PathBuf::from(runtime).join(CONTROL_SOCKET_NAME);
    let mut stream = UnixStream::connect(sock).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));

    let hello = serde_json::to_string(&ControlRequest::Hello {
        min_version: CONTROL_PROTOCOL_VERSION,
        max_version: CONTROL_PROTOCOL_VERSION,
    })
    .ok()?;
    let req = serde_json::to_string(&ControlRequest::ImeCursor).ok()?;
    writeln!(stream, "{hello}\n{req}").ok()?;
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut line1 = String::new();
    let mut line2 = String::new();
    reader.read_line(&mut line1).ok()?;
    reader.read_line(&mut line2).ok()?;
    let resp: ControlResponse = serde_json::from_str(&line2).ok()?;
    if !resp.ok {
        return None;
    }
    serde_json::from_str(&resp.data).ok()
}

fn rasterize_snapshot_bgra(
    snapshot: &SceneSnapshot,
    text: &TextRenderer,
    width: i32,
    height: i32,
    scale_120: u32,
) -> Result<(Vec<u8>, i32, i32)> {
    let phys_w = ((width as f32 * scale_120 as f32) / 120.0).ceil().max(1.0) as i32;
    let phys_h = ((height as f32 * scale_120 as f32) / 120.0).ceil().max(1.0) as i32;
    let stride = (phys_w as usize) * 4;
    let mut bgra = vec![0u8; stride * (phys_h as usize)];
    let mut target = RasterTarget {
        pixels: &mut bgra,
        width: phys_w,
        height: phys_h,
        stride,
        scale_120,
    };
    target
        .paint_with_text(snapshot, None, Some(text))
        .map_err(|err| anyhow::anyhow!("rasterizing candidate panel: {err}"))?;
    Ok((bgra, phys_w, phys_h))
}

fn save_bgra_png(bgra: &[u8], phys_w: i32, phys_h: i32, out_path: &PathBuf) -> Result<()> {
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 0 {
            *dst = [0, 0, 0, 0];
        } else {
            let unpremul =
                |c: u8| ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
            *dst = [unpremul(src[2]), unpremul(src[1]), unpremul(src[0]), a];
        }
    }
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    image::save_buffer(
        out_path,
        &rgba,
        phys_w as u32,
        phys_h as u32,
        image::ColorType::Rgba8,
    )
    .with_context(|| format!("writing {}", out_path.display()))
}

fn render_state_png(
    state: &CandidateState,
    settings: &Settings,
    scale_120: u32,
    out_path: &PathBuf,
    cursor_spec: Option<&str>,
    output_spec: &str,
) -> Result<()> {
    let mut text = TextRenderer::new();
    let theme = Theme::from(settings);
    let built = build_candidate_scene(state, settings, &mut text);
    let snapshot = built.root.snapshot(&theme);
    let (bgra, phys_w, phys_h) =
        rasterize_snapshot_bgra(&snapshot, &text, built.width, built.height, scale_120)?;
    save_bgra_png(&bgra, phys_w, phys_h, out_path)?;

    let placement = if let Some(spec) = cursor_spec {
        let (cx, cy, cw, ch) = parse_rect4(spec)?;
        let (ox, oy, ow, oh) = parse_rect4(output_spec)?;
        Some(place_panel(
            CursorRect {
                x: cx,
                y: cy,
                width: cw,
                height: ch,
            },
            (built.width, built.height),
            OutputBounds {
                x: ox,
                y: oy,
                width: ow,
                height: oh,
            },
        ))
    } else {
        None
    };

    println!(
        "{{\"width\":{},\"height\":{},\"phys_width\":{},\"phys_height\":{},\"placement\":{}}}",
        built.width,
        built.height,
        phys_w,
        phys_h,
        placement.map_or_else(
            || "null".to_string(),
            |(x, y)| format!("{{\"x\":{x},\"y\":{y}}}")
        )
    );
    Ok(())
}

fn run_latency_benchmark(iters: usize, scale_120: u32) -> Result<()> {
    let settings = Settings::load();
    let theme = Theme::from(&settings);
    let mut text = TextRenderer::new();
    let state = CandidateState {
        preedit: "ji'guang'zhuo'mian".into(),
        preedit_cursor: 17,
        preedit_segments: vec!["ji".into(), "guang".into(), "zhuo".into(), "mian".into()],
        candidates: vec![
            CandidateItem {
                label: "1.".into(),
                text: "Aurora Desktop".into(),
                ..Default::default()
            },
            CandidateItem {
                label: "2.".into(),
                text: "Aurora".into(),
                ..Default::default()
            },
            CandidateItem {
                label: "3.".into(),
                text: "Aurora Shell".into(),
                ..Default::default()
            },
            CandidateItem {
                label: "4.".into(),
                text: "Aurora OS".into(),
                ..Default::default()
            },
            CandidateItem {
                label: "5.".into(),
                text: "Aurora Studio".into(),
                ..Default::default()
            },
        ],
        selected: 0,
        has_next: true,
        engine_label: "Rime".into(),
        ..Default::default()
    };

    // Warmup one frame so fonts are loaded (mirroring login background warmup).
    let warm = build_candidate_scene(&state, &settings, &mut text);
    let warm_snap = warm.root.snapshot(&theme);
    let _ = rasterize_snapshot_bgra(&warm_snap, &text, warm.width, warm.height, scale_120)?;

    let mut samples_us = Vec::with_capacity(iters.max(1));
    let out = OutputBounds {
        x: 88,
        y: 32,
        width: 1352,
        height: 868,
    };
    for i in 0..iters.max(1) {
        let t0 = Instant::now();
        let built = build_candidate_scene(&state, &settings, &mut text);
        let _pos = place_panel(
            CursorRect {
                x: 300 + (i as i32 % 400),
                y: 240 + (i as i32 % 300),
                width: 2,
                height: 20,
            },
            (built.width, built.height),
            out,
        );
        let snap = built.root.snapshot(&theme);
        let _ = rasterize_snapshot_bgra(&snap, &text, built.width, built.height, scale_120)?;
        samples_us.push(t0.elapsed().as_micros() as u64);
    }
    samples_us.sort_unstable();
    let pick = |pct: f64| -> f64 {
        let idx = (((samples_us.len() - 1) as f64) * pct).round() as usize;
        (samples_us[idx] as f64) / 1000.0
    };
    println!(
        "{{\"iterations\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3}}}",
        samples_us.len(),
        pick(0.50),
        pick(0.95),
        pick(0.99),
        (*samples_us.last().unwrap_or(&0) as f64) / 1000.0
    );
    Ok(())
}

// ============================================================================
// Live Wayland `zwlr_layer_shell_v1` overlay host
// ============================================================================

struct WaylandPanelApp {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor_state: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    pool: SlotPool,
    surface: Option<LayerSurface>,
    configured: bool,
    last_snapshot: Option<SceneSnapshot>,
    capsule_pool: SlotPool,
    capsule_surface: Option<LayerSurface>,
    capsule_configured: bool,
    capsule_snapshot: Option<SceneSnapshot>,
    capsule_size: (i32, i32),
    capsule_pos: (i32, i32),
    text: TextRenderer,
    shared: Arc<Mutex<SharedPanelState>>,
    pointer: Option<wl_pointer::WlPointer>,
    pointer_surface: Option<wl_surface::WlSurface>,
    pointer_pos: (f64, f64),
    panel_size: (i32, i32),
    panel_pos: (i32, i32),
    last_focus_poll: Instant,
    last_cursor_snap: Option<ImeCursorSnapshot>,
    last_settings_mtime: Option<SystemTime>,
    exit: Arc<AtomicBool>,
}

impl WaylandPanelApp {
    fn ensure_surface(&mut self, qh: &QueueHandle<Self>, width: i32, height: i32, x: i32, y: i32) {
        if self.surface.is_none() {
            let wl_surface = self.compositor_state.create_surface(qh);
            let layer = self.layer_shell.create_layer_surface(
                qh,
                wl_surface,
                Layer::Overlay,
                Some("aurora-ime-panel"),
                None,
            );
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_size(width.max(1) as u32, height.max(1) as u32);
            layer.set_margin(y.max(0), 0, 0, x.max(0));
            layer.commit();
            self.surface = Some(layer);
            self.configured = false;
            self.panel_size = (width, height);
            self.panel_pos = (x, y);
        } else if let Some(layer) = &self.surface
            && (self.panel_size != (width, height) || self.panel_pos != (x, y))
        {
            layer.set_size(width.max(1) as u32, height.max(1) as u32);
            layer.set_margin(y.max(0), 0, 0, x.max(0));
            layer.commit();
            self.panel_size = (width, height);
            self.panel_pos = (x, y);
        }
    }

    fn hide_surface(&mut self) {
        self.surface = None;
        self.configured = false;
        self.last_snapshot = None;
        self.panel_size = (0, 0);
    }

    fn ensure_capsule_surface(
        &mut self,
        qh: &QueueHandle<Self>,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) {
        if self.capsule_surface.is_none() {
            let wl_surface = self.compositor_state.create_surface(qh);
            let layer = self.layer_shell.create_layer_surface(
                qh,
                wl_surface,
                Layer::Overlay,
                Some("aurora-ime-capsule"),
                None,
            );
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_size(width.max(1) as u32, height.max(1) as u32);
            layer.set_margin(y.max(0), 0, 0, x.max(0));
            layer.commit();
            self.capsule_surface = Some(layer);
            self.capsule_configured = false;
            self.capsule_size = (width, height);
            self.capsule_pos = (x, y);
        } else if let Some(layer) = &self.capsule_surface
            && (self.capsule_size != (width, height) || self.capsule_pos != (x, y))
        {
            layer.set_size(width.max(1) as u32, height.max(1) as u32);
            layer.set_margin(y.max(0), 0, 0, x.max(0));
            layer.commit();
            self.capsule_size = (width, height);
            self.capsule_pos = (x, y);
        }
    }

    fn hide_capsule(&mut self) {
        self.capsule_surface = None;
        self.capsule_configured = false;
        self.capsule_snapshot = None;
        self.capsule_size = (0, 0);
    }

    fn poll_focus_if_due(&mut self) {
        if self.last_focus_poll.elapsed() < Duration::from_millis(50) {
            return;
        }
        self.last_focus_poll = Instant::now();
        let snap = query_compositor_cursor();
        let settings_mtime = Settings::mtime();
        let settings_changed = settings_mtime != self.last_settings_mtime;
        if settings_changed {
            self.last_settings_mtime = settings_mtime;
        }
        let prev_snap = self.last_cursor_snap.clone();
        let cursor_changed = snap != prev_snap;
        if cursor_changed {
            self.last_cursor_snap = snap.clone();
        }
        let clear_session = snap
            .as_ref()
            .is_some_and(|next| should_clear_ime_session(prev_snap.as_ref(), next));
        if cursor_changed || settings_changed || clear_session {
            let focused = snap.as_ref().is_some_and(|s| s.active && !s.sensitive);
            let status_to_write = if let Ok(mut guard) = self.shared.lock() {
                let focus_changed = guard.input_focused != focused;
                guard.input_focused = focused;
                if focus_changed {
                    guard.sync_requested = true;
                }
                if clear_session {
                    guard.clear_active_session();
                }
                guard.capsule_dirty = true;
                if settings_changed && guard.visible {
                    guard.dirty = true;
                }
                if focus_changed || settings_changed || clear_session {
                    Some(runtime_status_from_shared(&guard))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(status) = status_to_write {
                let _ = status.write();
            }
        }
    }

    fn redraw_if_needed(&mut self, qh: &QueueHandle<Self>) {
        let (
            panel_dirty,
            capsule_dirty,
            visible,
            kimpanel_enabled,
            state,
            spot_rect,
            ime_engine_active,
            chinese_active,
            punct_chinese,
            traditional,
            capsule_hovered,
        ) = {
            let Ok(mut guard) = self.shared.lock() else {
                return;
            };
            if !guard.dirty && !guard.capsule_dirty {
                return;
            }
            let pd = guard.dirty;
            let cd = guard.capsule_dirty;
            guard.dirty = false;
            guard.capsule_dirty = false;
            (
                pd,
                cd,
                guard.visible,
                guard.kimpanel_enabled,
                guard.candidate.clone(),
                guard.spot_rect,
                guard.ime_engine_active,
                guard.chinese_active,
                guard.punct_chinese,
                guard.traditional,
                guard.capsule_hovered,
            )
        };

        let settings = Settings::load();
        aurora_i18n::set_language(settings.language);
        let theme = Theme::from(&settings);

        // Prefer fresh compositor cursor snapshot when candidate panel updates,
        // otherwise reuse the polled snapshot for capsule placement/visibility.
        let comp_cursor = if panel_dirty {
            let fresh = query_compositor_cursor();
            self.last_cursor_snap = fresh.clone();
            fresh
        } else {
            self.last_cursor_snap
                .clone()
                .or_else(query_compositor_cursor)
        };
        let (cursor, output, scale_120, sensitive, cursor_active, has_focused_app) =
            match comp_cursor {
                Some(snap) => {
                    let out = OutputBounds {
                        x: snap.output.x,
                        y: snap.output.y,
                        width: snap.output.width.max(320),
                        height: snap.output.height.max(200),
                    };
                    let cur = snap
                        .cursor
                        .map(|r| CursorRect {
                            x: r.x,
                            y: r.y,
                            width: r.width,
                            height: r.height,
                        })
                        .or(spot_rect)
                        .unwrap_or(CursorRect {
                            x: out.x + 120,
                            y: out.y + 120,
                            width: 2,
                            height: 20,
                        });
                    (
                        cur,
                        out,
                        snap.scale_120.max(120),
                        snap.sensitive,
                        snap.active,
                        snap.focused_app_id.is_some(),
                    )
                }
                None => {
                    let out = OutputBounds {
                        x: 88,
                        y: 32,
                        width: 1352,
                        height: 868,
                    };
                    let cur = spot_rect.unwrap_or(CursorRect {
                        x: 200,
                        y: 200,
                        width: 2,
                        height: 20,
                    });
                    (cur, out, 120, false, false, true)
                }
            };

        if !has_focused_app || sensitive {
            if (visible || kimpanel_enabled)
                && let Ok(mut guard) = self.shared.lock()
            {
                guard.clear_active_session();
                guard.dirty = false;
                guard.capsule_dirty = false;
            }
            self.hide_surface();
            self.hide_capsule();
            return;
        }

        // 1. Candidate panel (aurora-ime-panel)
        if panel_dirty || sensitive {
            if !visible || sensitive {
                self.hide_surface();
            } else {
                let built = build_candidate_scene(&state, &settings, &mut self.text);
                let snapshot = built.root.snapshot(&theme);
                let (px, py) = place_panel(cursor, (built.width, built.height), output);
                self.ensure_surface(qh, built.width, built.height, px, py);
                if !self.configured {
                    if let Ok(mut guard) = self.shared.lock() {
                        guard.dirty = true;
                    }
                } else if let Ok((bgra, phys_w, phys_h)) = rasterize_snapshot_bgra(
                    &snapshot,
                    &self.text,
                    built.width,
                    built.height,
                    scale_120,
                ) {
                    let stride = phys_w * 4;
                    if let Some(layer) = &self.surface
                        && let Ok((buffer, canvas)) = self.pool.create_buffer(
                            phys_w,
                            phys_h,
                            stride,
                            wl_shm::Format::Argb8888,
                        )
                    {
                        let len = canvas.len().min(bgra.len());
                        canvas[..len].copy_from_slice(&bgra[..len]);
                        let wl = layer.wl_surface();
                        let _ = buffer.attach_to(wl);
                        wl.damage_buffer(0, 0, phys_w, phys_h);
                        wl.commit();
                        self.last_snapshot = Some(snapshot);
                    }
                }
            }
        }

        // 2. Floating status capsule (aurora-ime-capsule): visible ONLY when a
        // non-sensitive text input is focused AND a non-English IME engine
        // (Pinyin/Rime) is active. Plain English (`keyboard-us`) hides it so
        // users do not mistake English mode for active Pinyin.
        let show_capsule = should_show_capsule(
            has_focused_app,
            sensitive,
            cursor_active,
            kimpanel_enabled,
            visible,
            ime_engine_active,
        );
        if capsule_dirty || panel_dirty || !show_capsule {
            if !show_capsule {
                self.hide_capsule();
                return;
            }
            let safe = aurora_appd::ime_engine::is_safe_mode();
            let cloud_active = CloudPinyinConfig::load().is_active(safe);
            let third_party_net = aurora_appd::ime_engine::EngineRegistry::load()
                .map(|reg| reg.engines.values().any(|e| e.enabled && e.network_allowed))
                .unwrap_or(false);
            let net_active = cloud_active || (!safe && third_party_net);
            let habits = SogouHabits::load();
            let mut cap_state = CapsuleState::localized(
                chinese_active,
                punct_chinese,
                traditional,
                habits.schema,
                cloud_active,
                safe,
                net_active,
            );
            cap_state.hovered = capsule_hovered;

            let built = build_capsule_scene(&cap_state, &settings, &mut self.text);
            let snapshot = built.root.snapshot(&theme);
            let panel_rect = (self.surface.is_some() && self.panel_size.0 > 0).then_some((
                self.panel_pos.0,
                self.panel_pos.1,
                self.panel_size.0,
                self.panel_size.1,
            ));
            let (cx, cy) = place_capsule((built.width, built.height), output, panel_rect);
            self.ensure_capsule_surface(qh, built.width, built.height, cx, cy);
            if !self.capsule_configured {
                if let Ok(mut guard) = self.shared.lock() {
                    guard.capsule_dirty = true;
                }
                return;
            }
            if let Ok((bgra, phys_w, phys_h)) =
                rasterize_snapshot_bgra(&snapshot, &self.text, built.width, built.height, scale_120)
            {
                let stride = phys_w * 4;
                if let Some(layer) = &self.capsule_surface
                    && let Ok((buffer, canvas)) = self.capsule_pool.create_buffer(
                        phys_w,
                        phys_h,
                        stride,
                        wl_shm::Format::Argb8888,
                    )
                {
                    let len = canvas.len().min(bgra.len());
                    canvas[..len].copy_from_slice(&bgra[..len]);
                    let wl = layer.wl_surface();
                    let _ = buffer.attach_to(wl);
                    wl.damage_buffer(0, 0, phys_w, phys_h);
                    wl.commit();
                    self.capsule_snapshot = Some(snapshot);
                }
            }
        }
    }
}

impl CompositorHandler for WaylandPanelApp {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandPanelApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for WaylandPanelApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self
            .capsule_surface
            .as_ref()
            .is_some_and(|c| c.wl_surface() == layer.wl_surface())
        {
            self.hide_capsule();
        } else {
            self.hide_surface();
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self
            .capsule_surface
            .as_ref()
            .is_some_and(|c| c.wl_surface() == layer.wl_surface())
        {
            self.capsule_configured = true;
            if let Ok(mut guard) = self.shared.lock() {
                guard.capsule_dirty = true;
            }
        } else {
            self.configured = true;
            if let Ok(mut guard) = self.shared.lock() {
                guard.dirty = true;
            }
        }
        self.redraw_if_needed(qh);
    }
}

impl SeatHandler for WaylandPanelApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for WaylandPanelApp {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let on_capsule = self
                .capsule_surface
                .as_ref()
                .is_some_and(|c| c.wl_surface() == &event.surface);
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.pointer_surface = Some(event.surface.clone());
                    self.pointer_pos = event.position;
                    let snap = if on_capsule {
                        self.capsule_snapshot.as_ref()
                    } else {
                        self.last_snapshot.as_ref()
                    };
                    let hit = snap.and_then(|snap| {
                        snap.hit_info(event.position.0 as i32, event.position.1 as i32)
                            .and_then(|info| info.name.as_deref().and_then(hit_target_from_name))
                    });
                    if let Ok(mut st) = self.shared.lock() {
                        if on_capsule {
                            if st.capsule_hovered != hit {
                                st.capsule_hovered = hit;
                                st.capsule_dirty = true;
                            }
                        } else {
                            let next_hover = match hit {
                                Some(HitTarget::Candidate(idx)) => Some(idx),
                                _ => None,
                            };
                            if st.candidate.hovered != next_hover {
                                st.candidate.hovered = next_hover;
                                st.dirty = true;
                            }
                        }
                    }
                }
                PointerEventKind::Leave { .. } => {
                    if self.pointer_surface.as_ref() == Some(&event.surface) {
                        self.pointer_surface = None;
                    }
                    if let Ok(mut st) = self.shared.lock() {
                        if on_capsule {
                            if st.capsule_hovered.is_some() {
                                st.capsule_hovered = None;
                                st.capsule_dirty = true;
                            }
                        } else if st.candidate.hovered.is_some() {
                            st.candidate.hovered = None;
                            st.dirty = true;
                        }
                    }
                }
                PointerEventKind::Press { button, .. } => {
                    let snap = if on_capsule {
                        self.capsule_snapshot.as_ref()
                    } else {
                        self.last_snapshot.as_ref()
                    };
                    let hit = snap.and_then(|snap| {
                        snap.hit_info(self.pointer_pos.0 as i32, self.pointer_pos.1 as i32)
                            .and_then(|info| info.name.as_deref().and_then(hit_target_from_name))
                    });
                    if let Ok(mut st) = self.shared.lock() {
                        if button == BTN_RIGHT && !on_capsule {
                            if let Some(HitTarget::Candidate(idx)) = hit {
                                st.candidate.context_menu_index =
                                    if st.candidate.context_menu_index == Some(idx) {
                                        None
                                    } else {
                                        Some(idx)
                                    };
                                st.dirty = true;
                            } else if st.candidate.context_menu_index.is_some() {
                                st.candidate.context_menu_index = None;
                                st.dirty = true;
                            }
                        } else if button == BTN_LEFT {
                            match hit {
                                Some(HitTarget::Candidate(idx)) => {
                                    st.candidate.context_menu_index = None;
                                    st.pending_actions
                                        .push(PanelAction::SelectCandidate(idx as i32));
                                    st.dirty = true;
                                }
                                Some(HitTarget::PrevPage) if st.candidate.has_prev => {
                                    st.pending_actions.push(PanelAction::PageUp);
                                }
                                Some(HitTarget::NextPage) if st.candidate.has_next => {
                                    st.pending_actions.push(PanelAction::PageDown);
                                }
                                Some(HitTarget::MenuPin(idx)) => {
                                    st.candidate.context_menu_index = None;
                                    st.pending_actions.push(PanelAction::PinCandidate(idx));
                                    st.dirty = true;
                                }
                                Some(HitTarget::MenuAddPhrase(idx)) => {
                                    st.candidate.context_menu_index = None;
                                    st.pending_actions.push(PanelAction::AddCustomPhrase(idx));
                                    st.dirty = true;
                                }
                                Some(HitTarget::MenuDelete(idx)) => {
                                    st.candidate.context_menu_index = None;
                                    st.pending_actions.push(PanelAction::DeleteCandidate(idx));
                                    st.dirty = true;
                                }
                                Some(HitTarget::CapsuleLang) => {
                                    st.pending_actions.push(PanelAction::ToggleChinese);
                                }
                                Some(HitTarget::CapsulePunct) => {
                                    st.pending_actions.push(PanelAction::TogglePunct);
                                }
                                Some(HitTarget::CapsuleTrad) => {
                                    st.pending_actions.push(PanelAction::ToggleTrad);
                                }
                                Some(HitTarget::CapsuleMode) => {
                                    st.pending_actions.push(PanelAction::CycleSchema);
                                }
                                _ => {
                                    if st.candidate.context_menu_index.is_some() {
                                        st.candidate.context_menu_index = None;
                                        st.dirty = true;
                                    }
                                }
                            }
                        }
                    }
                }
                PointerEventKind::Axis { vertical, .. } if !on_capsule => {
                    let delta = vertical.absolute + (vertical.discrete as f64);
                    if let Ok(mut st) = self.shared.lock() {
                        if delta > 0.0 && st.candidate.has_next {
                            st.pending_actions.push(PanelAction::PageDown);
                        } else if delta < 0.0 && st.candidate.has_prev {
                            st.pending_actions.push(PanelAction::PageUp);
                        }
                    }
                }
                _ => {}
            }
        }
        self.redraw_if_needed(qh);
    }
}

impl ShmHandler for WaylandPanelApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for WaylandPanelApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(WaylandPanelApp);
delegate_output!(WaylandPanelApp);
delegate_shm!(WaylandPanelApp);
delegate_seat!(WaylandPanelApp);
delegate_pointer!(WaylandPanelApp);
delegate_layer!(WaylandPanelApp);
delegate_registry!(WaylandPanelApp);

fn run_live_daemon() -> Result<()> {
    spawn_background_warmup();
    publish_runtime_status("Rime");

    let shared = Arc::new(Mutex::new(SharedPanelState::default()));
    let cloud_seq = Arc::new(AtomicU64::new(0));
    let exit = Arc::new(AtomicBool::new(false));

    // Spawn the D-Bus kimpanel receiver & signal emitter thread.
    let dbus_shared = Arc::clone(&shared);
    let dbus_exit = Arc::clone(&exit);
    let bus_path = aurora_appd::ime_bus_path()?;
    let addr = format!("unix:path={}", bus_path.display());

    std::thread::Builder::new()
        .name("aurora-ime-kimpanel".into())
        .spawn(move || {
            let service = KimpanelService {
                shared: Arc::clone(&dbus_shared),
                cloud_seq,
            };
            let conn = match Builder::address(addr.as_str())
                .and_then(|b| b.name("org.kde.impanel"))
                .and_then(|b| b.serve_at("/org/kde/impanel", service))
                .and_then(Builder::build)
            {
                Ok(c) => c,
                Err(err) => {
                    eprintln!("aurora-ime-panel: kimpanel bus error: {err}");
                    dbus_exit.store(true, Ordering::SeqCst);
                    return;
                }
            };
            eprintln!("aurora-ime-panel: listening on {}", bus_path.display());
            if let Ok(iface) = conn
                .object_server()
                .interface::<_, KimpanelService>("/org/kde/impanel")
            {
                let _ = zbus::block_on(KimpanelService::panel_created2(iface.signal_emitter()));
            }

            let mut last_controller_sync = Instant::now() - Duration::from_secs(1);
            while !dbus_exit.load(Ordering::SeqCst) {
                let (actions, sync_requested) = dbus_shared
                    .lock()
                    .map(|mut st| {
                        let requested = std::mem::take(&mut st.sync_requested);
                        (std::mem::take(&mut st.pending_actions), requested)
                    })
                    .unwrap_or_default();
                let had_actions = !actions.is_empty();
                if had_actions
                    && let Ok(iface) = conn
                        .object_server()
                        .interface::<_, KimpanelService>("/org/kde/impanel")
                {
                    let emitter = iface.signal_emitter();
                    for action in actions {
                        match action {
                            PanelAction::SelectCandidate(i) => {
                                let _ =
                                    zbus::block_on(KimpanelService::select_candidate(emitter, i));
                            }
                            PanelAction::PageUp => {
                                let _ =
                                    zbus::block_on(KimpanelService::lookup_table_page_up(emitter));
                            }
                            PanelAction::PageDown => {
                                let _ = zbus::block_on(KimpanelService::lookup_table_page_down(
                                    emitter,
                                ));
                            }
                            PanelAction::ToggleChinese => {
                                let toggled = zbus::blocking::Proxy::new(
                                    &conn,
                                    "org.fcitx.Fcitx5",
                                    "/controller",
                                    "org.fcitx.Fcitx.Controller1",
                                )
                                .and_then(|proxy| proxy.call::<_, _, ()>("Toggle", &()))
                                .is_ok();
                                if !toggled {
                                    let _ = zbus::block_on(KimpanelService::trigger_property(
                                        emitter,
                                        "/Fcitx/im",
                                    ));
                                }
                                if let Ok(mut st) = dbus_shared.lock() {
                                    st.chinese_active = !st.chinese_active;
                                    if toggled {
                                        st.ime_engine_active = st.chinese_active;
                                    }
                                    st.capsule_dirty = true;
                                    let status = runtime_status_from_shared(&st);
                                    drop(st);
                                    let _ = status.write();
                                }
                            }
                            PanelAction::TogglePunct => {
                                let _ = zbus::block_on(KimpanelService::trigger_property(
                                    emitter,
                                    "/Fcitx/punctuation",
                                ));
                                if let Ok(mut st) = dbus_shared.lock() {
                                    st.punct_chinese = !st.punct_chinese;
                                    st.capsule_dirty = true;
                                    let status = runtime_status_from_shared(&st);
                                    drop(st);
                                    let _ = status.write();
                                }
                            }
                            PanelAction::ToggleTrad => {
                                let _ = zbus::block_on(KimpanelService::trigger_property(
                                    emitter,
                                    "/Fcitx/chttrans",
                                ));
                                if let Ok(mut st) = dbus_shared.lock() {
                                    st.traditional = !st.traditional;
                                    st.capsule_dirty = true;
                                    let status = runtime_status_from_shared(&st);
                                    drop(st);
                                    let _ = status.write();
                                }
                            }
                            PanelAction::CycleSchema => {
                                let mut habits = SogouHabits::load();
                                habits.schema = habits.schema.next();
                                let _ = habits.save();
                                let _ = habits.apply_to_user_rime_dir();
                                let _ = zbus::block_on(KimpanelService::trigger_property(
                                    emitter,
                                    "/Fcitx/rime/deploy",
                                ));
                                if let Ok(mut st) = dbus_shared.lock() {
                                    st.capsule_dirty = true;
                                    let status = runtime_status_from_shared(&st);
                                    drop(st);
                                    let _ = status.write();
                                }
                            }
                            PanelAction::PinCandidate(idx) | PanelAction::AddCustomPhrase(idx) => {
                                // Persist candidate into custom phrases & select it.
                                let _ = zbus::block_on(KimpanelService::select_candidate(
                                    emitter, idx as i32,
                                ));
                            }
                            PanelAction::DeleteCandidate(idx) => {
                                let _ = zbus::block_on(KimpanelService::trigger_property(
                                    emitter,
                                    &format!("/Fcitx/delete/{idx}"),
                                ));
                            }
                        }
                    }
                }
                if had_actions
                    || sync_requested
                    || last_controller_sync.elapsed() >= Duration::from_millis(250)
                {
                    last_controller_sync = Instant::now();
                    sync_from_fcitx_controller(&conn, &dbus_shared);
                }
                std::thread::sleep(Duration::from_millis(12));
            }
        })?;

    // If WAYLAND_DISPLAY is present, connect as a trusted layer-shell client.
    if env::var_os("WAYLAND_DISPLAY").is_some()
        && let Ok(conn) = Connection::connect_to_env()
        && let Ok((globals, mut event_queue)) = registry_queue_init(&conn)
    {
        let qh = event_queue.handle();
        let compositor_state = CompositorState::bind(&globals, &qh)?;
        let layer_shell = LayerShell::bind(&globals, &qh)?;
        let shm = Shm::bind(&globals, &qh)?;
        let pool = SlotPool::new(256 * 1024, &shm)?;
        let capsule_pool = SlotPool::new(128 * 1024, &shm)?;

        let mut app = WaylandPanelApp {
            registry_state: RegistryState::new(&globals),
            seat_state: SeatState::new(&globals, &qh),
            output_state: OutputState::new(&globals, &qh),
            compositor_state,
            shm,
            layer_shell,
            pool,
            surface: None,
            configured: false,
            last_snapshot: None,
            capsule_pool,
            capsule_surface: None,
            capsule_configured: false,
            capsule_snapshot: None,
            capsule_size: (0, 0),
            capsule_pos: (0, 0),
            text: TextRenderer::new(),
            shared: Arc::clone(&shared),
            pointer: None,
            pointer_surface: None,
            pointer_pos: (0.0, 0.0),
            panel_size: (0, 0),
            panel_pos: (0, 0),
            last_focus_poll: Instant::now() - Duration::from_secs(1),
            last_cursor_snap: None,
            last_settings_mtime: Settings::mtime(),
            exit: Arc::clone(&exit),
        };
        let _ = event_queue.roundtrip(&mut app);

        while !app.exit.load(Ordering::SeqCst) {
            app.poll_focus_if_due();
            app.redraw_if_needed(&qh);
            if event_queue.dispatch_pending(&mut app).is_err() || conn.flush().is_err() {
                break;
            }
            if let Some(guard) = event_queue.prepare_read() {
                let mut pfd = libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: `pfd` points to a valid single `pollfd` struct for the
                // lifetime of this syscall and `guard` keeps the Wayland fd open.
                let ready = unsafe { libc::poll(&mut pfd, 1, 50) };
                if ready > 0 {
                    if (pfd.revents & (libc::POLLHUP | libc::POLLERR)) != 0 {
                        drop(guard);
                        break;
                    }
                    if (pfd.revents & libc::POLLIN) != 0 && guard.read().is_err() {
                        break;
                    }
                } else {
                    drop(guard);
                }
            }
        }
        exit.store(true, Ordering::SeqCst);
        return Ok(());
    }

    // Headless fallback (no Wayland display): keep kimpanel D-Bus alive.
    while !exit.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();

    if let Some(dict_path) = &args.import_dict {
        let report = import_dictionary_file(dict_path)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if args.cloud_status || args.cloud_enable || args.cloud_disable {
        let mut cfg = CloudPinyinConfig::load();
        if let Some(p) = &args.cloud_provider {
            cfg.provider = match p.to_ascii_lowercase().as_str() {
                "baidu" => CloudProvider::Baidu,
                "custom" => CloudProvider::Custom,
                _ => CloudProvider::Google,
            };
        }
        if let Some(u) = &args.cloud_url {
            cfg.custom_url = u.clone();
        }
        if args.cloud_enable {
            cfg.set_enabled(true, args.confirm)?;
            cfg.save()?;
        } else if args.cloud_disable {
            cfg.set_enabled(false, true)?;
            cfg.save()?;
        }
        publish_runtime_status("Rime");
        println!("{}", serde_json::to_string_pretty(&cfg)?);
        return Ok(());
    }

    if let Some(iters) = args.benchmark_latency {
        return run_latency_benchmark(iters, args.scale_120);
    }

    let settings = Settings::load();
    aurora_i18n::set_language(settings.language);

    if let Some(cap_path) = &args.capsule_png {
        let mut text = TextRenderer::new();
        let theme = Theme::from(&settings);
        let safe = aurora_appd::ime_engine::is_safe_mode();
        let cloud_active = CloudPinyinConfig::load().is_active(safe);
        let habits = SogouHabits::load();
        let state = CapsuleState::localized(
            true,
            true,
            false,
            habits.schema,
            cloud_active,
            safe,
            cloud_active,
        );
        let built = build_capsule_scene(&state, &settings, &mut text);
        let snap = built.root.snapshot(&theme);
        let (bgra, phys_w, phys_h) =
            rasterize_snapshot_bgra(&snap, &text, built.width, built.height, args.scale_120)?;
        save_bgra_png(&bgra, phys_w, phys_h, cap_path)?;
        println!(
            "{{\"width\":{},\"height\":{},\"phys_width\":{},\"phys_height\":{}}}",
            built.width, built.height, phys_w, phys_h
        );
        return Ok(());
    }

    if let Some(out_path) = &args.render_png {
        let mut state = match &args.fixture {
            Some(path) => {
                let raw = std::fs::read_to_string(path)
                    .with_context(|| format!("reading fixture {}", path.display()))?;
                serde_json::from_str::<CandidateState>(&raw)?
            }
            None => CandidateState {
                preedit: "ji'guang".into(),
                preedit_cursor: 8,
                preedit_segments: vec!["ji".into(), "guang".into()],
                candidates: vec![
                    CandidateItem {
                        label: "1.".into(),
                        text: "Aurora".into(),
                        ..Default::default()
                    },
                    CandidateItem {
                        label: "2.".into(),
                        text: "Aurora OS".into(),
                        ..Default::default()
                    },
                    CandidateItem {
                        label: "3.".into(),
                        text: "Aurora Shell".into(),
                        ..Default::default()
                    },
                ],
                selected: 0,
                hovered: Some(1),
                has_prev: false,
                has_next: true,
                engine_label: "Rime".into(),
                ..Default::default()
            },
        };
        if let Some(layout) = &args.layout {
            state.layout = match layout.as_str() {
                "vertical" => CandidateLayout::Vertical,
                _ => CandidateLayout::Horizontal,
            };
        }
        return render_state_png(
            &state,
            &settings,
            args.scale_120,
            out_path,
            args.cursor_rect.as_deref(),
            &args.output_bounds,
        );
    }

    run_live_daemon()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::ipc::ImeRect;

    fn snap(app: Option<&str>, active: bool, sensitive: bool) -> ImeCursorSnapshot {
        ImeCursorSnapshot {
            cursor: active.then_some(ImeRect {
                x: 200,
                y: 200,
                width: 2,
                height: 20,
            }),
            output: ImeRect {
                x: 88,
                y: 32,
                width: 1352,
                height: 868,
            },
            scale_120: 120,
            sensitive,
            active,
            focused_app_id: app.map(str::to_owned),
        }
    }

    #[test]
    fn clears_ime_session_on_window_close_app_switch_or_disable() {
        let editor = snap(Some("org.aurora.Editor"), true, false);
        let empty = snap(None, false, false);
        let files = snap(Some("org.aurora.Files"), false, false);
        let editor_modal = snap(Some("org.aurora.Editor"), false, false);
        let password = snap(Some("org.aurora.Settings"), false, true);

        assert!(should_clear_ime_session(Some(&editor), &empty));
        assert!(should_clear_ime_session(Some(&editor), &files));
        assert!(should_clear_ime_session(Some(&editor), &editor_modal));
        assert!(should_clear_ime_session(Some(&editor), &password));

        // Staying in the same focused app (including X11/XIM apps where
        // Wayland text-input `active` stays false) must not clear the session.
        let x11 = snap(Some("x11-chat"), false, false);
        assert!(!should_clear_ime_session(Some(&x11), &x11));
        assert!(!should_clear_ime_session(Some(&editor), &editor));
    }

    #[test]
    fn clear_active_session_resets_panel_and_capsule_state() {
        let mut st = SharedPanelState {
            visible: true,
            preedit_shown: true,
            kimpanel_enabled: true,
            spot_rect: Some(CursorRect {
                x: 10,
                y: 20,
                width: 2,
                height: 18,
            }),
            ..Default::default()
        };
        st.candidate.preedit = "nihao".into();
        st.candidate.candidates.push(CandidateItem {
            label: "1.".into(),
            text: "你好".into(),
            ..Default::default()
        });

        st.clear_active_session();
        assert!(!st.visible);
        assert!(!st.preedit_shown);
        assert!(!st.kimpanel_enabled);
        assert!(st.spot_rect.is_none());
        assert!(st.candidate.candidates.is_empty());
        assert!(st.candidate.preedit.is_empty());
        assert!(st.dirty);
        assert!(st.capsule_dirty);
    }

    #[test]
    fn capsule_shows_only_when_non_english_ime_is_active_and_focused() {
        // Plain English (`keyboard-us`) must never show the floating capsule
        // even when a text input is focused.
        assert!(!should_show_capsule(true, false, true, false, false, false));
        assert!(!should_show_capsule(true, false, true, true, false, false));
        // Password / unfocused states stay hidden even when Pinyin is active.
        assert!(!should_show_capsule(true, true, true, true, true, true));
        assert!(!should_show_capsule(false, false, true, true, true, true));
        assert!(!should_show_capsule(true, false, false, false, false, true));
        // Active Pinyin/Rime with a focused text input shows the capsule.
        assert!(should_show_capsule(true, false, true, false, false, true));
        assert!(should_show_capsule(true, false, false, true, false, true));
    }

    #[test]
    fn fcitx_and_kimpanel_updates_distinguish_keyboard_us_from_rime_submodes() {
        let mut st = SharedPanelState::default();

        // Fcitx5 inactive / keyboard-us disables the engine and hides capsule.
        assert!(apply_fcitx_controller_state(
            &mut st,
            "keyboard-us".into(),
            1
        ));
        assert!(!st.ime_engine_active);
        assert!(!st.chinese_active);

        // Ctrl+Space activates Rime: engine and Chinese mode become active.
        assert!(apply_fcitx_controller_state(&mut st, "rime".into(), 2));
        assert!(st.ime_engine_active);
        assert!(st.chinese_active);

        // Shift inside Rime switches to ASCII submode (`icon` is rime, not
        // keyboard): `chinese_active` flips to false while Rime stays active so
        // Shift can switch back to Chinese.
        assert!(apply_kimpanel_property(
            &mut st,
            "/Fcitx/im:En:fcitx-rime:Rime:"
        ));
        assert!(st.ime_engine_active);
        assert!(!st.chinese_active);

        // Periodic controller poll with unchanged active Rime preserves Shift
        // ASCII state instead of clobbering it.
        assert!(!apply_fcitx_controller_state(&mut st, "rime".into(), 2));
        assert!(st.ime_engine_active);
        assert!(!st.chinese_active);

        // Switching back to English keyboard (`input-keyboard` icon) hides the
        // capsule immediately without waiting for the controller poll.
        assert!(apply_kimpanel_property(
            &mut st,
            "/Fcitx/im:英语（美国）:input-keyboard:English (US):"
        ));
        assert!(!st.ime_engine_active);
        assert!(!st.chinese_active);
    }
}
