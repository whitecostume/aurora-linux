//! Aurora's first shell process.
//!
//! A wlr-layer-shell panel with the Aurora wordmark, taskbar buttons and a
//! clock. It talks to the compositor over a small JSON socket so a shell crash
//! cannot take down the compositor or the applications.

mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_shell.rs"));
}

mod ai_client;
mod ai_session;
mod apps;
mod calendar;
mod calendar_flyout;
mod capture;
mod chrome;
mod clipboard;
mod clipboard_watch;
mod desktop;
mod dock;
mod dock_state;
mod dock_windows;
mod drawer;
mod drawer_state;
mod fullscreen;
mod icons;
mod ime_menu;
mod input;
mod launcher;
mod launcher_state;
mod media;
mod menu_scene;
mod notifications;
mod overlays;
mod pacing;
mod probe;
mod quick_settings;
mod ribbon;
mod ribbon_text;
mod search_ime;
mod session_menu;
mod surface_scale;
mod tray;
mod workspace_menu;
use ai_session::*;
use apps::*;
use calendar_flyout::*;
use clipboard::*;
use dock_state::*;
use drawer_state::*;
use fullscreen::*;
use icons::*;
use launcher_state::*;
use notifications::*;
use ribbon::*;

use aurora_ai_proto::{AiAction, AiHistoryEntry, AiPlan, AiRequest, AiResponse};
use aurora_mpris::Control as MediaControl;
use chrome::{Region, TOOLTIP_SPACE};
use chrono::Datelike;
// The launcher's chips are the registry's categories: the shell paints them and
// `aurora-apps` decides what they contain, so both name the same enum.
use aurora_apps::launcher::Category;

/// Aurora's private acrylic-backdrop protocol (client side).
mod acrylic_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_client;
    #[allow(unused_imports)]
    use wayland_client::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-acrylic-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../resources/protocols/aurora-acrylic-v1.xml");
}

use acrylic_protocol::org_aurora_acrylic_manager_v1::OrgAuroraAcrylicManagerV1;
use acrylic_protocol::org_aurora_acrylic_v1::OrgAuroraAcrylicV1;

mod anim_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-anim-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../resources/protocols/aurora-anim-v1.xml");
}

use anim_protocol::org_aurora_anim_manager_v1::OrgAuroraAnimManagerV1;
use anim_protocol::org_aurora_surface_anim_v1::{
    Curve as AnimCurve, Event as SurfaceAnimEvent, OrgAuroraSurfaceAnimV1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnimTarget {
    Launcher,
    Drawer,
    Veil,
    DockPanel,
    DesktopMenu,
    Calendar,
    AppMenu,
    TrayPopup,
    ImePopup,
    WorkspacePopup,
    Clipboard,
    Ribbon,
}

use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_common::{
    i18n,
    ipc::{SHELL_SOCKET_NAME, ShellCommand, ShellEvent, WindowInfo, WorkArea},
    pages,
    settings::Settings,
    theme::METRICS,
};
use aurora_motion::{Spring, SpringConfig};
use aurora_text::{
    InputRect, InputStyle, TextColor, TextInput, TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_LABEL,
    WEIGHT_STRONG, WEIGHT_TITLE,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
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

/// Fallback size for the ribbon before the compositor's first configure. The
/// surface is anchored left+right, so the real width is the output's.
const RIBBON_FALLBACK_WIDTH: u32 = 1440;

struct ShellPalette {
    accent: TextColor,
    panel_bg: TextColor,
    launcher_bg: TextColor,
    text: TextColor,
    secondary: TextColor,
    tertiary: TextColor,
    on_accent: TextColor,
    hairline: TextColor,
    glass_border: TextColor,
    /// Opaque base under the glass, so the Dock reads as a surface over a
    /// dark wallpaper whether or not the compositor granted a blur.
    pill_base: TextColor,
    button: TextColor,
    button_dim: TextColor,
    card: TextColor,
    search_bg: TextColor,
    danger: TextColor,
    /// `--win`: the surface colour under a window. The media card's play
    /// button inverts text and surface, exactly as `.mctrl .play` does.
    win: TextColor,
}

/// Move through a one-dimensional list; left/right do nothing.
fn list_neighbour(index: usize, count: usize, delta_y: i32) -> usize {
    if delta_y < 0 {
        index.saturating_sub(delta_y.unsigned_abs() as usize)
    } else if delta_y > 0 {
        (index + delta_y as usize).min(count.saturating_sub(1))
    } else {
        index
    }
}

fn dump_region(name: &str, region: Region) {
    aurora_text::layout::dump_rect(
        name,
        aurora_text::layout::Rect::new(
            region.x as f32,
            region.y as f32,
            region.width as f32,
            region.height as f32,
        ),
    );
}

/// Acrylic material tint. The compositor mixes this into the blurred backdrop;
/// the shell's own background stays translucent on top.
fn acrylic_tint(settings: &Settings) -> (f64, f64, f64, f64) {
    if settings.dark {
        (0.10, 0.12, 0.17, 0.38)
    } else {
        (0.96, 0.97, 1.0, 0.38)
    }
}

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments
        .iter()
        .any(|argument| argument == "--probe-screencopy")
    {
        return probe::run_screencopy(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control")
    {
        return probe::run_data_control(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control-read")
    {
        return probe::run_data_control_read(&arguments);
    }
    if arguments
        .iter()
        .any(|argument| argument == "--probe-data-control-hold")
    {
        return probe::run_data_control_hold(&arguments);
    }

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<Shell> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let layer_shell = LayerShell::bind(&globals, &qh).context("wlr-layer-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // Optional: an older compositor may not offer the acrylic extension.
    let acrylic_manager = globals
        .bind::<OrgAuroraAcrylicManagerV1, _, _>(&qh, 1..=2, ())
        .map_err(|err| eprintln!("acrylic manager unavailable: {err}"))
        .ok();
    // Optional: compositor-driven surface animation channel (3.1).
    let anim_manager = globals
        .bind::<OrgAuroraAnimManagerV1, _, _>(&qh, 1..=2, ())
        .map_err(|err| eprintln!("surface animation manager unavailable: {err}"))
        .ok();

    // Two persistent surfaces, one per design band.
    //
    // The ribbon is anchored to the top *and both sides*, so the compositor
    // assigns it the whole output width; it declares a 32 px exclusive zone so
    // the work area the compositor derives on its own already excludes it.
    // Dock anchors and reserved space follow the per-session preferences.
    // Only explicit keyboard navigation gives the Dock focus.
    // Ribbons are created per output in `new_output`; see `add_ribbon`.

    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let settings = Settings::load();
    // The shell renders every string from this process-wide language; the
    // settings file poll below switches it live.
    i18n::set_language(settings.language);
    let cursor_shape = aurora_ui::cursor::CursorShapeClient::bind(&globals, &qh);
    let initial_ime_status = ime_menu::read_ime_status(settings.language);
    let initial_sound_theme = settings.sound.theme;
    let scale_globals = surface_scale::ShellScaleGlobals::bind(&globals, &qh);
    let capture_tx = capture::setup_channel(&event_loop, &qh)?;
    let mut shell = Shell {
        pacing: pacing::Pacing::new(&event_loop)?,
        registry_state: RegistryState::new(&globals),
        wayland: conn.clone(),
        compositor_state: compositor,
        output_state,
        seat_state,
        search_ime: search_ime::SearchIme::new(&globals, &qh),
        layer_shell,
        scale_globals,
        shm,
        capture: None,
        recording: None,
        capture_tx,
        transfer: desktop::transfer::Transfer::new(&event_loop, &globals, &qh)?,
        globals,
        desktop: None,
        desktop_previews: desktop::previews(&event_loop)?,
        desktop_wallpaper: desktop::wallpapers(&event_loop, &qh)?,
        ribbons: Vec::new(),
        docks: Vec::new(),
        dock_apps: chrome::PINNED_APPS
            .iter()
            .map(|(id, _, _)| (*id).to_owned())
            .collect(),
        app_menu: None,
        dock_windows: None,
        dock_hover_at: None,
        dock_drag: None,
        fullscreen_outputs: BTreeMap::new(),
        maximized_outputs: Vec::new(),
        dock_edge: None,
        dock_corridor: None,
        ribbon_edge: None,
        ribbon_corridor: None,
        calendar: None,
        clipboard: if settings.clipboard_history {
            aurora_clipboard::History::load()
        } else {
            aurora_clipboard::History::default()
        },
        clip_popover: None,
        session_menu: None,
        pending_app_crashes: Default::default(),
        clip_restore: None,
        clip_status: None,
        clip_locked: true,
        clip_generation: 0,
        drawer: None,
        veil: None,
        history: aurora_common::notifications::History::load(),
        dnd: settings.dnd,
        dnd_switch: aurora_ui::Switches::default(),
        chrome_input_enabled: Vec::new(),
        acrylic_manager,
        anim_manager,
        configured: false,
        exit: false,
        ribbon_text: ribbon_text::RibbonText::new(),
        clock: clock_string(),
        last_tick: Instant::now(),
        socket: None,
        socket_tx: Vec::new(),
        socket_rx: Vec::new(),
        windows: Vec::new(),
        active: None,
        workspace: 0,
        workspace_count: 1,
        workspace_names: Vec::new(),
        output_workspaces: Vec::new(),
        work_areas: Vec::new(),
        published_work_areas: Vec::new(),
        dock_targets: Vec::new(),
        dirty: false,
        dock_icons: DockIconCache::default(),
        status_icons: DockIconCache::default(),
        cursor_shape,
        pointer: None,
        scroll_steps: Default::default(),
        key_repeat: Default::default(),
        keyboard: None,
        modifiers: Modifiers::default(),
        launcher: None,
        apps: aurora_apps::Registry::load(),
        icon_cache: std::collections::HashMap::new(),
        screen_size: (1280, 800),
        toasts: Vec::new(),
        osd: None,
        overlay_request: None,
        overlay_output: None,
        drawer_request: None,
        settings,
        launches: aurora_common::settings::data::launches(),
        settings_mtime: Settings::mtime(),
        quick_settings: quick_settings::Snapshot::default(),
        quick_settings_tx: None,
        quick_switch_pending: false,
        volume_cache: VolumeCache::default(),
        sound_engine: aurora_audio::SoundEngine::start(initial_sound_theme),
        startup_sound_played: false,
        prev_bt_connected: None,
        prev_sink_count: None,
        prev_charging: None,
        low_battery_warned: false,
        brightness_cache: BrightnessCache::default(),
        slider_drag: None,
        data_dirs: aurora_apps::data_dirs(),
        recent_items: Vec::new(),
        ai: AiUi::new(),
        media: media::MediaCache::default(),
        tray: tray::TrayState::default(),
        ime_status: initial_ime_status,
        ime_popup: None,
        workspace_popup: None,
    };

    // The Wayland clipboard connection and transfers run off the paint loop.
    let (clip_tx, clip_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    shell.clip_restore = clipboard_watch::spawn(clip_tx)
        .inspect_err(|err| eprintln!("clipboard watcher not started: {err:#}"))
        .ok();
    let _clip_source = event_loop.handle().insert_source(clip_channel, {
        let qh = qh.clone();
        move |event, _, shell: &mut Shell| {
            if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) = event {
                shell.clipboard_event(event, &qh);
            }
        }
    });

    // The AI service is a separate trusted process. The reader thread turns
    // its JSON lines into calloop channel messages so the panel never blocks
    // on a plan or an execution.
    let (ai_tx, ai_channel) =
        smithay_client_toolkit::reexports::calloop::channel::channel::<ai_client::Event>();
    let _ai_source =
        event_loop
            .handle()
            .insert_source(ai_channel, |event, _, shell: &mut Shell| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) =
                    event
                {
                    shell.handle_ai_event(event, &qh);
                }
            });
    match ai_client::Client::connect(ai_tx) {
        Ok(client) => shell.ai.client = Some(client),
        Err(error) => {
            eprintln!("aurora-ai unavailable: {error:#}");
            shell.ai.error = Some(aurora_i18n::error(
                l10n::t(l10n::Key::AiServiceUnavailable),
                error,
            ));
        }
    }

    // MPRIS on its own thread: `GetAll` is a blocking round-trip per player,
    // and a hung player must never delay a frame. The thread also decodes the
    // 34 px cover, so a large JPEG is not decoded inside `draw`.
    let (media_tx, media_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let _media_source =
        event_loop
            .handle()
            .insert_source(media_channel, |event, _, shell: &mut Shell| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) =
                    event
                {
                    shell.handle_media_event(event);
                }
            });
    match media::spawn(media_tx) {
        Ok(handle) => shell.media.set_handle(handle),
        Err(error) => eprintln!("MPRIS poller not started: {error:#}"),
    }

    // Third-party StatusNotifierItem tray watcher on its own thread.
    let (sni_tx, sni_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let _sni_source =
        event_loop
            .handle()
            .insert_source(sni_channel, |event, _, shell: &mut Shell| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(items) =
                    event
                {
                    shell.handle_sni_items(items);
                }
            });
    match aurora_sni::spawn_watch(Duration::from_millis(500), move |items| {
        let _ = sni_tx.send(items);
    }) {
        Ok(handle) => shell.tray.handle = Some(handle),
        Err(error) => eprintln!("SNI watcher not started: {error:#}"),
    }

    // Refresh the Dock immediately when a tracked background child exits.
    let (proc_tx, proc_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let _ = PROCESS_CHANGE_TX.set(proc_tx);
    let _proc_source =
        event_loop
            .handle()
            .insert_source(proc_channel, |event, _, shell: &mut Shell| {
                if matches!(
                    event,
                    smithay_client_toolkit::reexports::calloop::channel::Event::Msg(())
                ) {
                    if let Err(err) = shell.refresh_dock() {
                        eprintln!("dock refresh after process exit failed: {err:?}");
                    }
                    shell.dirty = true;
                }
            });

    let (quick_tx, quick_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let quick_qh = qh.clone();
    event_loop
        .handle()
        .insert_source(quick_channel, move |event, _, shell: &mut Shell| {
            if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(event) = event {
                shell.update_quick_settings(event, &quick_qh);
            }
        })
        .map_err(|err| anyhow::anyhow!("registering quick settings: {err}"))?;
    match quick_settings::spawn(quick_tx) {
        Ok(sender) => shell.quick_settings_tx = Some(sender),
        Err(err) => eprintln!("quick settings worker not started: {err}"),
    }

    // Development-only scene hooks for the AI tab. They are compiled out of
    // the release shell; the headless tests use them because they cannot click
    // a drawer tab before the first frame.
    #[cfg(debug_assertions)]
    {
        if std::env::var_os("AURORA_AI_TAB").is_some() {
            shell.drawer_request = Some(chrome::DrawerTab::Ai);
        }
        // The other two panes have no keyboard shortcut, so a scene test can
        // only reach them before the first frame through this hook.
        if let Ok(tab) = std::env::var("AURORA_DRAWER_TAB") {
            shell.drawer_request = Some(match tab.as_str() {
                "notifications" => chrome::DrawerTab::Notifications,
                "quick" => chrome::DrawerTab::Quick,
                _ => chrome::DrawerTab::Ai,
            });
        }
    }
    #[cfg(debug_assertions)]
    let mut debug_ai_prompt_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_allow_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_cancel_run_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_background_sent = false;
    #[cfg(debug_assertions)]
    let mut debug_ai_undo_sent = false;

    let mut open_calendar_fixture = std::env::var_os("AURORA_CALENDAR_OPEN").is_some();
    let mut open_clipboard_fixture = std::env::var_os("AURORA_CLIPBOARD_OPEN").is_some();
    while !shell.exit {
        let animating = shell.launcher.as_ref().is_some_and(|launcher| {
            (launcher.anim.is_none() && !launcher.appear.is_settled())
                || (launcher.stagger_active && !shell.settings.reduce_motion)
        }) || shell.toasts.iter().any(|toast| {
            !toast.appear.is_settled()
                || !toast.appear_geo.is_settled()
                || !toast.slot_bottom.is_settled()
        }) || shell.drawer_animating()
            || shell.fullscreen_animating()
            || shell
                .osd
                .as_ref()
                .is_some_and(|o| !o.appear.is_settled() || !o.display_value.is_settled())
            || shell
                .feedback_surfaces()
                .any(|(_, feedback)| feedback.animating())
            || shell.clipboard_animating()
            || shell.session_menu_animating()
            || shell.calendar_animating()
            || shell.ribbons.iter().any(Ribbon::capsule_animating)
            || shell.docks.iter().any(|dock| {
                !dock.reveal.is_settled() || dock.motion.animating(shell.settings.reduce_motion)
            });
        let timeout = shell.next_dispatch(animating, &qh);
        let timeout = shell
            .dock_windows
            .as_ref()
            .and_then(|menu| menu.leave_delay(Instant::now()))
            .into_iter()
            .chain(
                shell
                    .dock_hover_at
                    .as_ref()
                    .map(|(at, ..)| at.saturating_duration_since(Instant::now())),
            )
            .chain(shell.transfer.dock_raise_delay(Instant::now()))
            .chain(shell.capture_countdown_timeout())
            .chain(shell.tray_pending_delay())
            .chain(shell.recording.as_ref().map(|_| Duration::from_secs(1)))
            .min()
            .map_or(timeout, |delay| timeout.min(delay));
        event_loop.dispatch(shell.key_repeat.timeout(timeout), &mut shell)?;
        shell.poll_tray_menu();
        if let Some((_, event)) = shell.key_repeat.due() {
            shell.handle_key(&qh, event);
        }
        shell.pacing.drain()?;
        shell.poll_ipc(&qh);
        // Handle input and IPC immediately, but do not advance the springs
        // more often than the compositor grants animation frames.
        if animating && shell.pacing.waiting() && !shell.dirty {
            continue;
        }

        let now = Instant::now();
        // A newly opened surface must not inherit the preceding idle wait.
        let dt = (now - shell.last_tick).as_secs_f32();
        let dt = if animating { dt } else { dt.min(1. / 60.) };
        shell.last_tick = now;
        let mut launcher_animating = shell
            .launcher
            .as_ref()
            .is_some_and(|l| l.feedback.animating());
        let mut launcher_finished = false;
        if let Some(launcher) = shell.launcher.as_mut() {
            if launcher.stagger_active {
                if shell.settings.reduce_motion {
                    launcher.stagger_active = false;
                } else {
                    launcher.stagger_elapsed += dt;
                    if launcher.stagger_elapsed >= launcher_state::LAUNCHER_STAGGER_TOTAL_SECS {
                        launcher.stagger_active = false;
                    }
                    launcher_animating = true;
                }
            }
            if launcher.anim.is_none() {
                if !launcher.appear.is_settled() {
                    launcher.appear.step(dt);
                    launcher_animating = true;
                }
                if launcher.closing && launcher.appear.is_settled() {
                    launcher_finished = true;
                }
            }
        }
        if launcher_finished && let Some(launcher) = shell.launcher.take() {
            Shell::destroy_overlay_acrylic(launcher.acrylic);
            Shell::destroy_surface_anim(launcher.anim);
            eprintln!("launcher closed");
        }

        let reduce_motion = shell.settings.reduce_motion;
        // Toasts advance as a stack: springs, expiry (frozen while hovered),
        // the countdown bar and the eviction of finished cards.
        let toast_redraw = shell.tick_toasts(dt, reduce_motion);

        let mut osd_animating = false;
        let mut osd_finished = false;
        if let Some(osd) = shell.osd.as_mut() {
            if !osd.closing && Instant::now() >= osd.expires {
                osd.closing = true;
                osd.appear.set_target(0.0);
                if reduce_motion {
                    osd.appear.snap_to(0.0);
                }
            }
            if !osd.appear.is_settled() {
                osd.appear.step(dt);
                osd_animating = true;
            }
            if !osd.display_value.is_settled() {
                if reduce_motion {
                    let t = osd.display_value.target();
                    osd.display_value.snap_to(t);
                } else {
                    osd.display_value.step(dt);
                }
                osd_animating = true;
            }
            if osd.closing && osd.appear.is_settled() {
                osd_finished = true;
            }
        }
        if osd_finished && let Some(osd) = shell.osd.take() {
            Shell::destroy_overlay_acrylic(osd.acrylic);
            eprintln!("osd hidden");
        }

        let apps_changed = shell.pacing.apps_dirty && shell.reload_apps();
        shell.tick_session_menu(&qh);
        shell.show_pending_app_crash(&qh);
        let data_changed = shell.pacing.data.changed();
        let settings_mtime = if shell.pacing.settings_changed() {
            Settings::mtime()
        } else {
            shell.settings_mtime
        };
        let settings_mtime_changed = settings_mtime != shell.settings_mtime;
        if data_changed || settings_mtime_changed {
            shell.launches = aurora_common::settings::data::launches();
        }
        if settings_mtime_changed {
            let was_enabled = shell.settings.clipboard_history;
            if let Some(d) = &mut shell.desktop {
                d.popup = None;
                d.reflow = true;
                d.dirty = true;
            }
            let old_dock = shell.settings.dock.clone();
            shell.settings = Settings::load();
            if old_dock != shell.settings.dock {
                shell.close_dock_windows();
                shell.close_app_menu();
                for output in shell.output_state.outputs().collect::<Vec<_>>() {
                    shell.remember_output(&output, &qh);
                }
            }
            shell.dnd = shell.settings.dnd;
            shell.sound_engine.set_theme(shell.settings.sound.theme);
            shell.settings_mtime = settings_mtime;
            i18n::set_language(shell.settings.language);
            shell.refresh_ime_status();
            shell.update_acrylic();
            shell.redraw_session_menu(&qh);
            if was_enabled != shell.settings.clipboard_history {
                shell.update_clipboard_capture();
            }
            for chip in shell
                .fullscreen_outputs
                .values_mut()
                .filter_map(|output| output.chip.as_mut())
                .filter(|chip| chip.summoned)
            {
                chip.dirty = true;
            }
            shell.dirty = true;
        }
        if shell.pacing.ime_status_changed() && shell.refresh_ime_status() {
            shell.dirty = true;
        }
        shell.update_desktop();
        if let Some(mode) = shell.overlay_request.take() {
            let output_idx = shell.overlay_output.take();
            let target_output = output_idx.and_then(|idx| {
                shell
                    .docks
                    .get(idx as usize)
                    .map(|dock| dock.output.clone())
                    .or_else(|| shell.ribbons.get(idx as usize).map(|r| r.output.clone()))
            });
            let res = match target_output {
                Some(output) => shell.toggle_launcher_on(mode, Some(output), &qh),
                None => shell.toggle_launcher(mode, &qh),
            };
            if let Err(err) = res {
                eprintln!("overlay toggle failed: {err:?}");
            }
        }
        // `AURORA_CALENDAR_OPEN=1` opens the flyout before the first frame,
        // which is how the scene test captures it: the ribbon's clock is a
        // pointer target, and a headless compositor has no pointer to press.
        if open_calendar_fixture && shell.configured && !shell.clip_locked {
            open_calendar_fixture = false;
            if let Err(err) = shell.open_calendar(&qh) {
                eprintln!("calendar open failed: {err:?}");
            }
        }
        // `AURORA_CLIPBOARD_OPEN=1` opens the popover before the first frame.
        // A headless compositor has no Super+V, so this is how the scene test
        // captures the panel.
        if open_clipboard_fixture && shell.configured && !shell.clip_locked {
            open_clipboard_fixture = false;
            if let Err(err) = shell.toggle_clipboard(&qh) {
                eprintln!("clipboard open failed: {err:?}");
            }
        }
        if let Some(tab) = shell.drawer_request.take() {
            // A second press of the same shortcut closes the drawer, which is
            // what makes Super+A a toggle rather than an "open only".
            let already = shell
                .drawer
                .as_ref()
                .is_some_and(|drawer| drawer.tab == tab && !drawer.closing);
            if already {
                shell.close_drawer();
            } else if let Err(err) = shell.open_drawer(tab, &qh) {
                eprintln!("drawer open failed: {err:?}");
            }
        }
        #[cfg(debug_assertions)]
        {
            if !debug_ai_prompt_sent
                && shell.drawer.is_some()
                && let Some(prompt) = std::env::var_os("AURORA_AI_PROMPT")
            {
                shell.submit_ai(prompt.to_string_lossy().into_owned());
                debug_ai_prompt_sent = true;
            }
            if !debug_ai_allow_sent
                && shell.ai.modal.is_some()
                && std::env::var_os("AURORA_AI_ALLOW").is_some()
            {
                shell.allow_ai();
                debug_ai_allow_sent = true;
            }
            // The progress card's two buttons and the history row's undo are
            // pointer targets; a headless scene test has no pointer, so these
            // hooks call exactly what a click does, at the first frame where
            // the control exists.
            if !debug_ai_cancel_run_sent
                && shell
                    .ai
                    .run
                    .as_ref()
                    .is_some_and(|run| !run.background && run.done > 0)
                && std::env::var_os("AURORA_AI_CANCEL_RUN").is_some()
            {
                shell.cancel_ai_run();
                debug_ai_cancel_run_sent = true;
            }
            if !debug_ai_background_sent
                && shell.ai.run.as_ref().is_some_and(|run| !run.background)
                && std::env::var_os("AURORA_AI_BACKGROUND").is_some()
            {
                shell.background_ai_run();
                debug_ai_background_sent = true;
            }
            if !debug_ai_undo_sent
                && shell.ai_undo_row().is_some()
                && std::env::var_os("AURORA_AI_UNDO").is_some()
            {
                shell.undo_ai();
                debug_ai_undo_sent = true;
            }
        }
        shell.tick_dock_windows(now, &qh)?;
        shell.tick_dock_drop_raise(now);
        shell.tick_capture();
        if shell.recording.is_some() {
            shell.dirty = true;
        }
        // Advance the fullscreen chrome fade. The target is set where the
        // compositor's FullscreenChanged arrives; this only drives the spring.
        // The input regions are not touched here: they flip when fullscreen is
        // entered or left, not when the animation happens to finish.
        let mut chrome_animating = shell.tick_dock_reveal(now, dt);
        chrome_animating |= shell.tick_ribbon_reveal(now);
        chrome_animating |= shell.tick_fullscreen(dt);
        let clock = clock_string();
        let clock_changed = clock != shell.clock;
        if clock_changed {
            shell.clock = clock;
        }
        if shell
            .session_menu
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.redraw_session_menu(&qh);
        }
        if shell
            .app_menu
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.draw_app_menu()?;
        }
        if shell
            .ai
            .modal
            .as_ref()
            .is_some_and(|p| p.feedback.animating())
        {
            shell.draw_ai_modal()?;
        }
        let mut ribbon_capsule_moved = false;
        for ribbon in &mut shell.ribbons {
            ribbon_capsule_moved |= ribbon.tick_capsule(dt, reduce_motion);
        }
        shell.dirty |= ribbon_capsule_moved
            || shell.docks.iter().any(|p| {
                p.feedback.animating() || p.motion.animating(shell.settings.reduce_motion)
            })
            || shell.ribbons.iter().any(|p| p.feedback.animating());
        if shell.configured && (shell.dirty || clock_changed || chrome_animating) {
            shell.dirty = false;
            if let Err(err) = shell.draw(&qh) {
                eprintln!("chrome draw failed: {err:?}");
                shell.exit = true;
            }
        }
        // The smart centre's own animation. It is separate from the chrome fade
        // because the drawer slides and fades independently of fullscreen.
        if shell.drawer_animating() {
            shell.tick_drawer(dt);
            if let Err(err) = shell.draw_veil() {
                eprintln!("veil draw failed: {err:?}");
            }
            if let Err(err) = shell.draw_drawer() {
                eprintln!("drawer animation draw failed: {err:?}");
            }
        } else if shell.drawer.is_some() {
            // The spring can be settled on the very first frame (reduce_motion,
            // or a re-open) while the surface has not painted its final buffer
            // yet. Draw once more so the drawer is never left invisible.
            if let Err(err) = shell.draw_drawer() {
                eprintln!("drawer draw failed: {err:?}");
            }
        }
        // The calendar flyout's own fade-and-drop. A closing flyout draws its
        // last frame at alpha 0 and is then dropped; an opening one settles and
        // stays. Both paths need a paint, or the popover would be committed
        // once and never show its animation.
        if shell.calendar_animating() {
            shell.tick_calendar(dt);
            if let Err(err) = shell.draw_calendar() {
                eprintln!("calendar animation draw failed: {err:?}");
            }
        } else if shell.calendar.is_some()
            && let Err(err) = shell.draw_calendar()
        {
            eprintln!("calendar draw failed: {err:?}");
        }
        // The clipboard popover's fade. A closing popover paints its last
        // frame and is then dropped; an opening one settles and stays.
        if shell.clipboard_animating() {
            shell.tick_clipboard(dt);
            if let Err(err) = shell.draw_clipboard() {
                eprintln!("clipboard animation draw failed: {err:?}");
            }
        } else if shell.clip_popover.is_some()
            && let Err(err) = shell.draw_clipboard()
        {
            eprintln!("clipboard draw failed: {err:?}");
        }
        if (launcher_animating || settings_mtime_changed || data_changed || apps_changed)
            && shell.launcher.is_some()
            && let Err(err) = shell.draw_launcher()
        {
            eprintln!("launcher draw failed: {err:?}");
        }
        if shell.capture.as_ref().is_some_and(|c| c.dirty)
            && let Err(err) = shell.draw_capture()
        {
            eprintln!("capture draw failed: {err:?}");
        }
        for index in toast_redraw {
            if let Err(err) = shell.draw_toast(index) {
                eprintln!("toast draw failed: {err:?}");
            }
        }
        if osd_animating && let Err(err) = shell.draw_osd() {
            eprintln!("osd animation draw failed: {err:?}");
        }
    }

    Ok(())
}

struct Shell {
    registry_state: RegistryState,
    /// The Wayland connection, so a surface redraw outside the calloop
    /// dispatch (an AI progress repaint) can flush its commit immediately.
    wayland: Connection,
    /// Kept alive for the layer surfaces.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    search_ime: search_ime::SearchIme,
    layer_shell: LayerShell,
    scale_globals: surface_scale::ShellScaleGlobals,
    shm: Shm,
    capture: Option<capture::CaptureOverlay>,
    recording: Option<capture::ActiveRecording>,
    capture_tx: smithay_client_toolkit::reexports::calloop::channel::Sender<capture::CaptureEvent>,

    /// One 32 px ribbon per output, in the compositor's output order.
    ribbons: Vec<Ribbon>,
    globals: wayland_client::globals::GlobalList,
    transfer: desktop::transfer::Transfer,
    desktop: Option<desktop::Desktop>,
    desktop_previews: std::sync::mpsc::Sender<desktop::Preview>,
    desktop_wallpaper: std::sync::mpsc::SyncSender<PathBuf>,

    docks: Vec<Dock>,
    dock_apps: Vec<String>,
    app_menu: Option<AppMenu>,
    dock_windows: Option<dock_windows::DockWindows>,
    dock_hover_at: Option<(Instant, wl_output::WlOutput, DockAction, Region)>,
    dock_drag: Option<dock_state::DockDrag>,

    /// Connector names also identify the Wayland layer surfaces. A detached
    /// output must not close the capsule on a surviving output that takes its index.
    fullscreen_outputs: BTreeMap<String, FullscreenOutput>,
    maximized_outputs: Vec<u32>,
    dock_edge: Option<(u32, i32)>,
    dock_corridor: Option<u32>,
    ribbon_edge: Option<u32>,
    ribbon_corridor: Option<u32>,
    /// The calendar flyout under the ribbon's clock, when it is open.
    calendar: Option<CalendarFlyout>,
    /// The clipboard history, loaded at startup and written when it changes.
    clipboard: aurora_clipboard::History,
    /// The clipboard popover, when it is open.
    clip_popover: Option<ClipPopover>,
    session_menu: Option<session_menu::SessionMenu>,
    pending_app_crashes: std::collections::VecDeque<aurora_common::ipc::AppCrash>,
    clip_restore: Option<
        smithay_client_toolkit::reexports::calloop::channel::Sender<clipboard_watch::Command>,
    >,
    clip_status: Option<l10n::Key>,
    clip_locked: bool,
    clip_generation: u64,
    /// The smart centre drawer, when it is open.
    drawer: Option<SmartCentre>,
    /// The dimming veil behind the drawer. It is a separate surface because
    /// the design dims the *whole desktop* while the drawer covers only the
    /// right 402 px, and a click anywhere on it closes the drawer.
    veil: Option<Veil>,
    /// Notification history, loaded at startup and written when it changes.
    history: aurora_common::notifications::History,
    /// Do not disturb, mirrored from `settings.dnd` so the drawer can toggle
    /// it without reloading the settings file on every frame.
    dnd: bool,
    dnd_switch: aurora_ui::Switches<()>,
    /// Which outputs currently accept chrome input, indexed like `ribbons`.
    /// Tracked so regions are only rewritten when a state actually changes.
    chrome_input_enabled: Vec<bool>,
    acrylic_manager: Option<OrgAuroraAcrylicManagerV1>,
    anim_manager: Option<OrgAuroraAnimManagerV1>,
    /// True once both surfaces have been configured at least once.
    configured: bool,
    exit: bool,
    ribbon_text: ribbon_text::RibbonText,
    clock: String,
    last_tick: Instant,

    socket: Option<UnixStream>,
    socket_tx: Vec<u8>,
    socket_rx: Vec<u8>,

    windows: Vec<WindowInfo>,
    active: Option<u64>,
    workspace: u32,
    workspace_count: u32,
    workspace_names: Vec<String>,
    output_workspaces: Vec<u32>,
    /// The usable area of each output, published to the compositor because
    /// only the shell knows the ribbon and Dock geometry.
    work_areas: Vec<aurora_common::ipc::WorkArea>,
    /// The areas last handed to the compositor, so an unchanged set is not
    /// re-sent on every output event.
    published_work_areas: Vec<aurora_common::ipc::WorkArea>,
    dock_targets: Vec<aurora_common::ipc::DockTarget>,
    dirty: bool,

    /// Dock icons, decoded once per size. A miss is cached too, so a missing
    /// icon is not looked up on every frame.
    dock_icons: DockIconCache,
    /// Media/status glyphs. Kept separate from `dock_icons` because the media
    /// card must resolve `music`, `prev`, `play` … in the theme's `status`
    /// directory, never in `apps` (`music` is also the pink Music app icon).
    status_icons: DockIconCache,
    cursor_shape: aurora_ui::cursor::CursorShapeClient,
    pointer: Option<wl_pointer::WlPointer>,
    scroll_steps: aurora_ui::app::ScrollSteps,
    key_repeat: aurora_ui::app::KeyRepeat,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    launcher: Option<Launcher>,
    apps: aurora_apps::Registry,
    pacing: pacing::Pacing,
    /// Decoded launcher icons, keyed by desktop id.
    icon_cache: std::collections::HashMap<(String, i32), Option<IconImage>>,
    /// Logical size of the output the shell is on. The launcher and overview
    /// are fullscreen overlays, so they need the real screen size.
    screen_size: (u32, u32),
    /// The toast stack, oldest first. The design caps it at three: a fourth
    /// notification evicts the oldest card instead of growing past the corner.
    toasts: Vec<Toast>,
    osd: Option<Osd>,
    overlay_request: Option<OverlayMode>,
    overlay_output: Option<u32>,
    /// A drawer tab to open once the event queue has drained. The IPC handler
    /// cannot open a surface itself (it has no `QueueHandle`), so it records
    /// the request and the main loop acts on it.
    drawer_request: Option<chrome::DrawerTab>,
    settings: Settings,
    launches: std::collections::HashMap<String, u32>,
    settings_mtime: Option<std::time::SystemTime>,
    quick_settings: quick_settings::Snapshot,
    quick_settings_tx: Option<std::sync::mpsc::Sender<quick_settings::Control>>,
    quick_switch_pending: bool,
    /// The default sink's level, shown and changed by the quick-settings slider.
    volume_cache: VolumeCache,
    /// Resident low-latency PipeWire mixer for system sound effects (UF39).
    sound_engine: aurora_audio::SoundEngine,
    startup_sound_played: bool,
    prev_bt_connected: Option<usize>,
    prev_sink_count: Option<usize>,
    prev_charging: Option<bool>,
    low_battery_warned: bool,
    /// The panel's backlight, shown and changed by the same pane.
    brightness_cache: BrightnessCache,
    /// A slider drag in progress: which one, and the last level committed.
    ///
    /// Dragging commits on every step *change* rather than per motion event:
    /// a `wpctl` or logind call per pixel would be hundreds of processes per
    /// drag. One call per whole percent is still finer than the eye can see.
    slider_drag: Option<SliderDrag>,
    /// XDG data directories, captured once. The Dock resolves status icons
    /// itself rather than through the app registry, which indexes desktop
    /// entries and would not find `wifi` or `battery`.
    data_dirs: Vec<PathBuf>,
    /// Recent files as of the last launcher open. Read once per open rather
    /// than per frame: `recently-used.xbel` is a whole file and the list only
    /// changes when something opens a document.
    recent_items: Vec<aurora_apps::launcher::RecentItem>,
    ai: AiUi,
    /// The MPRIS player on the quick-settings card, its decoded cover and the
    /// background poller behind both.
    media: media::MediaCache,
    /// Third-party SNI system tray watcher state and dropdown menus.
    tray: tray::TrayState,
    /// Cached runtime IME status for `.ime-ribbon-pill` and dropdown menu.
    ime_status: ime_menu::ImeStatus,
    ime_popup: Option<ime_menu::ImePopup>,
    workspace_popup: Option<workspace_menu::WorkspacePopup>,
}

impl Shell {
    /// Play a semantic system sound through the resident PipeWire mixer after
    /// evaluating `SoundSettings`, system mute, DND and fullscreen suppression.
    pub(crate) fn play_sound(
        &self,
        event: aurora_common::ipc::SoundEvent,
        volume_hint: Option<u8>,
    ) {
        let system_muted = self
            .volume_cache
            .level
            .is_some_and(|snapshot| snapshot.muted)
            || self
                .quick_settings
                .audio
                .as_ref()
                .and_then(|a| a.default_sink())
                .is_some_and(|sink| sink.muted);
        let fullscreen = self
            .fullscreen_outputs
            .values()
            .any(|output| output.window.is_some());
        let ctx = aurora_audio::SoundContext {
            system_muted,
            dnd: self.dnd || self.settings.dnd,
            fullscreen,
        };
        if let Some(gain) =
            aurora_audio::evaluate_sound_policy(&self.settings.sound, ctx, event, volume_hint)
        {
            self.sound_engine.play(event, gain);
        }
    }

    // Keep animation state on the owning surface. A closed flyout or a
    // disconnected output takes its pending pointer feedback with it.
    fn feedback_surfaces(
        &mut self,
    ) -> impl Iterator<Item = (&wl_surface::WlSurface, &mut aurora_ui::Feedback)> {
        [
            self.launcher
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.drawer
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.calendar
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.clip_popover
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.ai
                .modal
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.session_menu
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
            self.app_menu
                .as_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        ]
        .into_iter()
        .flatten()
        .chain(
            self.fullscreen_outputs
                .values_mut()
                .filter_map(|output| output.chip.as_mut())
                .map(|chip| (chip.surface.wl_surface(), &mut chip.feedback)),
        )
        .chain(
            self.docks
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
        .chain(
            self.ribbons
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
        .chain(
            self.toasts
                .iter_mut()
                .map(|p| (p.surface.wl_surface(), &mut p.feedback)),
        )
    }

    /// Drop a launcher/toast surface and its acrylic object together.
    fn destroy_overlay_acrylic(acrylic: Option<OrgAuroraAcrylicV1>) {
        if let Some(acrylic) = acrylic {
            acrylic.destroy();
        }
    }

    fn destroy_surface_anim(anim: Option<OrgAuroraSurfaceAnimV1>) {
        if let Some(anim) = anim {
            anim.destroy();
        }
    }

    fn create_layer_surface(
        &self,
        qh: &QueueHandle<Self>,
        layer: Layer,
        namespace: Option<&str>,
        output: Option<&wl_output::WlOutput>,
    ) -> LayerSurface {
        let surface = self.compositor_state.create_surface(qh);
        let layer_surface = self
            .layer_shell
            .create_layer_surface(qh, surface, layer, namespace, output);
        let int_scale = output
            .and_then(|o| self.output_state.info(o))
            .or_else(|| {
                self.output_state
                    .outputs()
                    .next()
                    .and_then(|o| self.output_state.info(&o))
            })
            .map_or(1, |info| info.scale_factor.max(1));
        surface_scale::attach(
            &self.scale_globals,
            layer_surface.wl_surface(),
            int_scale,
            qh,
        );
        layer_surface
    }

    fn create_surface_anim(
        &self,
        surface: &wl_surface::WlSurface,
        target: AnimTarget,
        qh: &QueueHandle<Self>,
    ) -> Option<OrgAuroraSurfaceAnimV1> {
        let manager = self.anim_manager.as_ref()?;
        Some(manager.get_animation(surface, qh, target))
    }

    /// Move the ribbon's blur region to the width the compositor assigned.
    ///
    /// The surface is created before the first configure, when only the
    /// fallback width is known; without this the blur would stop at 1440 on a
    /// wider output.
    fn resize_ribbon_acrylic(&self, index: usize) {
        let Some(ribbon) = self.ribbons.get(index) else {
            return;
        };
        if let Some(acrylic) = ribbon.acrylic.as_ref() {
            acrylic.set_region(0.0, 0.0, ribbon.width as f64, METRICS.topbar_h as f64);
        }
    }

    /// Ask the compositor for a live blur behind a rounded region of `surface`.
    #[allow(clippy::too_many_arguments)]
    fn create_acrylic(
        &self,
        surface: &wl_surface::WlSurface,
        qh: &QueueHandle<Self>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        radius: f64,
    ) -> Option<OrgAuroraAcrylicV1> {
        let manager = self.acrylic_manager.as_ref()?;
        let acrylic = manager.get_acrylic(surface, qh, ());
        acrylic.set_region(x, y, width, height);
        acrylic.set_corner_radius(radius);
        let (r, g, b, a) = acrylic_tint(&self.settings);
        acrylic.set_tint(r, g, b, a);
        acrylic.set_enabled(if self.settings.opaque_panels() { 0 } else { 1 });
        Some(acrylic)
    }

    /// Re-apply the material tint after the appearance settings changed.
    fn update_acrylic(&self) {
        let (r, g, b, a) = acrylic_tint(&self.settings);
        let enabled = if self.settings.opaque_panels() { 0 } else { 1 };
        let surfaces = self
            .ribbons
            .iter()
            .filter_map(|ribbon| ribbon.acrylic.as_ref())
            .chain(self.docks.iter().filter_map(|dock| dock.acrylic.as_ref()))
            .chain(
                self.launcher
                    .as_ref()
                    .and_then(|launcher| launcher.acrylic.as_ref()),
            )
            .chain(
                self.toasts
                    .iter()
                    .filter_map(|toast| toast.acrylic.as_ref()),
            );
        for acrylic in surfaces {
            acrylic.set_tint(r, g, b, a);
            acrylic.set_enabled(enabled);
        }
        // The chrome's own blur follows the fullscreen fade, not the
        // transparency preference: a faded surface must not leave its blurred
        // backdrop behind, which is what a screenshot caught.
        self.set_chrome_acrylic_enabled();
    }

    /// Enable or disable the ribbon's and Dock's blur together.
    ///
    /// The acrylic backdrop is a separate quad the *compositor* draws; fading
    /// the surface's own buffer does not touch it. Without this a fullscreen
    /// app still showed a blurred Dock-shaped rectangle over its content.
    fn set_chrome_acrylic_enabled(&self) {
        for ribbon in &self.ribbons {
            if let Some(acrylic) = &ribbon.acrylic {
                acrylic.set_enabled(i32::from(
                    !self.settings.opaque_panels()
                        && !self.output_is_fullscreen(&ribbon.output)
                        && (!ribbon.auto_hidden || ribbon.revealed),
                ));
            }
        }
        for dock in &self.docks {
            if let Some(acrylic) = &dock.acrylic {
                acrylic.set_enabled(i32::from(
                    !self.settings.opaque_panels()
                        && !self.output_is_fullscreen(&dock.output)
                        && !self
                            .dock_windows
                            .as_ref()
                            .is_some_and(|m| m.exposing(&dock.output))
                        && (!dock.auto_hidden || dock.reveal.target() > 0.0),
                ));
            }
        }
    }

    fn palette(&self) -> ShellPalette {
        // P0: the ribbon, Dock, launcher and panels all paint from the shared
        // token table. `reduce_transparency` arrives already folded into the
        // glass alpha by `Theme::from`, so there is no second switch here.
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let color = |c: [u8; 4]| TextColor::rgba(c[0], c[1], c[2], c[3]);
        // Overlay tints are the hairline colour at different strengths: dark
        // panels lift with white, light panels sink with ink, and the result
        // stays neutral so only real state uses the accent.
        let overlay = |alpha: u8| {
            if theme.high_contrast {
                return color(theme.card());
            }
            TextColor::rgba(
                theme.hairline[0],
                theme.hairline[1],
                theme.hairline[2],
                alpha,
            )
        };
        ShellPalette {
            accent: color(theme.accent),
            panel_bg: color(theme.glass),
            launcher_bg: color(theme.glass_strong),
            text: color(theme.text),
            secondary: color(theme.text_2),
            tertiary: color(theme.text_3),
            on_accent: color(theme.on_accent),
            hairline: color(theme.hairline),
            glass_border: color(theme.hairline),
            // A dark theme's pill base is deep ink; a light theme's is its own
            // surface. Semi-transparent so the glass hue still dominates — an
            // opaque base turned the pill almost black over a dark wallpaper.
            pill_base: if theme.high_contrast {
                color(theme.sidebar)
            } else if theme.dark {
                color([0x04, 0x07, 0x0A, 0x66])
            } else {
                color([0xF2, 0xF6, 0xF4, 0x66])
            },
            button: overlay(20),
            button_dim: overlay(10),
            card: overlay(14),
            search_bg: overlay(14),
            danger: color(theme.danger),
            win: color(theme.surface),
        }
    }

    fn socket_path() -> Option<std::path::PathBuf> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join(SHELL_SOCKET_NAME))
    }

    fn connect_if_needed(&mut self) {
        if self.socket.is_some() {
            return;
        }
        let Some(path) = Self::socket_path() else {
            return;
        };
        if let Ok(stream) = UnixStream::connect(path) {
            let _ = stream.set_nonblocking(true);
            if self.pacing.peers.register(&stream).is_err() {
                return;
            }
            self.socket = Some(stream);
            self.dock_targets.clear();
            self.dirty = true;
        }
    }

    fn poll_ipc(&mut self, qh: &QueueHandle<Self>) {
        self.connect_if_needed();

        if let Some(stream) = self.socket.as_mut() {
            let mut buffer = [0u8; 4096];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        self.socket = None;
                        self.windows.clear();
                        self.active = None;
                        self.dirty = true;
                        break;
                    }
                    Ok(n) => self.socket_rx.extend_from_slice(&buffer[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.socket = None;
                        break;
                    }
                }
            }
        }

        while let Some(position) = self.socket_rx.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.socket_rx.drain(..=position).collect();
            match serde_json::from_slice::<ShellEvent>(&line[..line.len() - 1]) {
                Ok(ShellEvent::Snapshot {
                    windows,
                    active,
                    workspace,
                    workspace_count,
                    output_workspaces,
                    maximized_outputs,
                    workspace_names,
                }) => {
                    let windows_changed = windows != self.windows;
                    let changed = maximized_outputs != self.maximized_outputs
                        || output_workspaces != self.output_workspaces
                        || windows_changed
                        || active != self.active
                        || workspace != self.workspace
                        || workspace_count != self.workspace_count
                        || workspace_names != self.workspace_names;
                    if changed {
                        let minimized = windows.iter().filter(|window| window.minimized).count();
                        eprintln!(
                            "snapshot windows={} active={:?} workspace={} count={} names={:?} minimized={} output_workspaces={:?}",
                            windows.len(),
                            active,
                            workspace,
                            workspace_count,
                            workspace_names,
                            minimized,
                            output_workspaces
                        );
                        if windows_changed {
                            self.invalidate_dock_window_rows();
                        }
                        self.windows = windows;
                        self.active = active;
                        self.workspace = workspace;
                        self.workspace_count = workspace_count;
                        self.workspace_names = workspace_names;
                        self.output_workspaces = output_workspaces;
                        self.maximized_outputs = maximized_outputs;
                        self.dirty = true;
                    }
                }
                Ok(ShellEvent::DockEdge { edge, corridor }) => {
                    self.dock_edge = edge;
                    self.dock_corridor = corridor;
                    for dock in &mut self.docks {
                        // A leave and re-entry can arrive in the same dispatch.
                        if !dock.at_reveal_edge(edge) {
                            dock.reveal_at = None;
                        }
                    }
                }
                Ok(ShellEvent::RibbonEdge { edge, corridor }) => {
                    self.ribbon_edge = edge;
                    self.ribbon_corridor = corridor;
                    for ribbon in &mut self.ribbons {
                        if edge != Some(ribbon.output_index) {
                            ribbon.reveal_at = None;
                        }
                    }
                }
                Ok(ShellEvent::ToggleLauncher) => {
                    self.overlay_request = Some(OverlayMode::Apps);
                    self.overlay_output = None;
                }
                Ok(ShellEvent::ToggleLauncherOn { output }) => {
                    self.overlay_request = Some(OverlayMode::Apps);
                    self.overlay_output = Some(output);
                }
                Ok(ShellEvent::ToggleSwitcher) => {
                    self.overlay_request = Some(OverlayMode::Windows);
                }
                Ok(ShellEvent::Lock) => {
                    self.dismiss_desktop();
                    // The compositor already stopped routing input to us.
                    self.defer_app_crash();
                    self.close_session_menu();
                    self.close_app_menu();
                    self.close_ime_menu();
                    self.close_workspace_popup();
                    self.close_dock_windows();
                    self.calendar = None;
                    self.clip_popover = None;
                    self.clip_locked = true;
                    self.update_clipboard_capture();
                    if let Some(launcher) = self.launcher.take() {
                        Shell::destroy_overlay_acrylic(launcher.acrylic);
                    }
                    self.clear_toasts();
                    self.play_sound(aurora_common::ipc::SoundEvent::ScreenLock, None);
                }
                Ok(ShellEvent::Unlock) => {
                    self.clip_locked = false;
                    self.update_clipboard_capture();
                    self.play_sound(aurora_common::ipc::SoundEvent::ScreenUnlock, None);
                }
                Ok(ShellEvent::Osd { kind, value }) => {
                    if kind == "volume" {
                        self.play_sound(
                            aurora_common::ipc::SoundEvent::VolumeFeedback,
                            Some(value),
                        );
                    }
                    self.show_osd(kind, value, qh);
                }
                Ok(ShellEvent::Sound { event, volume_hint }) => {
                    self.play_sound(event, volume_hint);
                }
                Ok(ShellEvent::ToggleControlCentre) => {
                    // Super+A now means the smart centre's quick settings, the
                    // surface whose tiles these are. The launcher's old control
                    // centre remains reachable but is no longer the default.
                    self.drawer_request = Some(chrome::DrawerTab::Quick);
                }
                Ok(ShellEvent::ToggleSmartCentre) => {
                    self.drawer_request = Some(chrome::DrawerTab::Notifications);
                }
                Ok(ShellEvent::ToggleClipboard) => {
                    if let Err(err) = self.toggle_clipboard(qh) {
                        eprintln!("clipboard toggle failed: {err:?}");
                    }
                }
                Ok(ShellEvent::OpenCapture { output }) => {
                    if let Err(err) = self.toggle_capture(output, qh) {
                        eprintln!("capture toggle failed: {err:?}");
                    }
                }
                Ok(ShellEvent::DismissCalendar) => self.close_calendar(),
                Ok(ShellEvent::ToggleCalendar) => {
                    if self.calendar.as_ref().is_some_and(|panel| !panel.closing) {
                        self.close_calendar();
                    } else if let Err(err) = self.open_calendar(qh) {
                        eprintln!("calendar open failed: {err:?}");
                    }
                }
                Ok(ShellEvent::FocusDock { output }) => self.focus_dock(output, None),
                Ok(ShellEvent::ToggleAppExpose { output, app_id }) => {
                    self.toggle_app_expose_for_gesture(output, &app_id, qh);
                }
                Ok(ShellEvent::DismissDockWindows) => self.close_dock_windows(),
                Ok(ShellEvent::DismissOverlays) => {
                    self.dismiss_desktop();
                    self.overlay_request = None;
                    self.close_app_menu();
                    self.close_ime_menu();
                    self.close_workspace_popup();
                    self.close_dock_windows();
                    if !self.showing_app_crash() {
                        self.close_session_menu();
                    }
                    self.close_launcher();
                    self.close_capture();
                    self.close_drawer();
                    self.close_calendar();
                    self.close_clipboard();
                }
                Ok(ShellEvent::MediaKey { key }) => {
                    self.handle_media_key(key, qh);
                }
                Ok(ShellEvent::FullscreenEdge { output_name }) => {
                    // The compositor reports the edge crossing; the design only
                    // reveals the capsule on approaching the top, and hides it
                    // on stillness rather than on leaving, so the other half is
                    // the 3 s timer in `tick_fullscreen`.
                    self.summon_chip(&output_name);
                }
                Ok(ShellEvent::AppCrashed { report }) => {
                    self.play_sound(aurora_common::ipc::SoundEvent::Error, None);
                    self.queue_app_crash(report);
                }
                Ok(ShellEvent::Notification {
                    title,
                    body,
                    app_id,
                    icon,
                    notification_id,
                    actions,
                }) => {
                    let source = if app_id.is_empty() {
                        "Aurora".to_string()
                    } else {
                        chrome::app_display_name(&app_id)
                    };
                    let previous_count = self.history.notices.len();
                    self.history.push(aurora_common::notifications::Notice::now(
                        &source,
                        title.clone(),
                        body.clone(),
                    ));
                    let dropped = (previous_count + 1).saturating_sub(self.history.notices.len());
                    if dropped > 0
                        && let Some(drawer) = self.drawer.as_mut()
                    {
                        drawer.focus = match drawer.focus {
                            Some(DrawerAction::Notice(index)) => Some(
                                index
                                    .checked_sub(dropped)
                                    .map_or(DrawerAction::Dnd, DrawerAction::Notice),
                            ),
                            Some(DrawerAction::DismissNotice(index)) => Some(
                                index
                                    .checked_sub(dropped)
                                    .map_or(DrawerAction::Dnd, DrawerAction::DismissNotice),
                            ),
                            focus => focus,
                        };
                    }
                    self.history.save();
                    self.dirty = true;
                    eprintln!(
                        "notification recorded ({} unread): {title}",
                        self.history.unread()
                    );
                    if self.dnd {
                        eprintln!("do not disturb: toast suppressed");
                    } else if self
                        .fullscreen_outputs
                        .values()
                        .any(|output| output.window.is_some())
                    {
                        eprintln!("fullscreen: toast suppressed");
                    } else {
                        let sound = if app_id.contains("aurora-ai")
                            || actions.iter().any(|a| a.id == "approve" || a.id == "deny")
                        {
                            aurora_common::ipc::SoundEvent::AiApproval
                        } else if app_id == "org.aurora.Updated"
                            || icon.contains("warning")
                            || icon.contains("urgent")
                        {
                            aurora_common::ipc::SoundEvent::NotificationUrgent
                        } else {
                            aurora_common::ipc::SoundEvent::Notification
                        };
                        self.play_sound(sound, None);
                        self.show_rich_notification(
                            title,
                            body,
                            app_id,
                            icon,
                            notification_id,
                            actions,
                            qh,
                        );
                    }
                    if self.drawer.is_some()
                        && let Err(err) = self.draw_drawer()
                    {
                        eprintln!("drawer redraw failed: {err:?}");
                    }
                }
                Ok(ShellEvent::FullscreenChanged {
                    output_name,
                    output,
                    id,
                    active,
                    app_id,
                    title,
                }) => {
                    eprintln!(
                        "fullscreen output={output} active={active} app={app_id} title={title:?}"
                    );
                    self.set_fullscreen(
                        output_name,
                        active.then_some(FullscreenWindow { id, app_id, title }),
                        qh,
                    );
                    self.dirty = true;
                }
                Ok(ShellEvent::WorkspaceChanged { index, count }) => {
                    if index != self.workspace || count != self.workspace_count {
                        let switched = index != self.workspace;
                        self.workspace = index;
                        self.workspace_count = count;
                        self.dirty = true;
                        if switched {
                            self.play_sound(aurora_common::ipc::SoundEvent::WindowAnimation, None);
                        }
                    }
                }
                Err(_) => {}
            }
        }

        if self.socket.is_none() && !self.clip_locked {
            self.clip_locked = true;
            self.defer_app_crash();
            self.clip_popover = None;
            self.update_clipboard_capture();
        }
        self.flush_tx();
    }

    fn flush_tx(&mut self) {
        let Some(stream) = self.socket.as_mut() else {
            return;
        };
        while !self.socket_tx.is_empty() {
            match stream.write(&self.socket_tx) {
                Ok(n) => {
                    self.socket_tx.drain(..n);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.socket = None;
                    self.socket_tx.clear();
                    break;
                }
            }
        }
    }

    fn queue_command(&mut self, command: ShellCommand) {
        if let Ok(mut bytes) = serde_json::to_vec(&command) {
            bytes.push(b'\n');
            self.socket_tx.extend_from_slice(&bytes);
        }
        self.flush_tx();
    }

    fn start_lock_client(&mut self) {
        self.queue_command(ShellCommand::LockSession);
    }

    /// Record an output's logical size; the app grid sizes itself from it.
    ///
    /// This is also where the shell publishes the work area. It is the only
    /// component that knows the ribbon is 32 px and the Dock band 88 px, and
    /// the compositor needs both to keep maximised windows off them.
    fn remember_output(&mut self, output: &wl_output::WlOutput, qh: &QueueHandle<Self>) {
        let Some(info) = self.output_state.info(output) else {
            return;
        };
        let Some((width, height)) = info.logical_size else {
            return;
        };
        if width <= 0 || height <= 0 {
            return;
        }
        let index = self.output_index(output);
        // The primary is output 0 in the compositor's announcement order,
        // which is also the one the Dock lives on. The launcher and overview
        // size themselves from the primary's geometry.
        if index == 0 {
            self.screen_size = (width as u32, height as u32);
            if let Err(err) = self.ensure_desktop(output, qh) {
                eprintln!("desktop unavailable: {err:#}");
            }
        }
        let area = aurora_common::ipc::WorkArea::with_dock(
            index,
            info.location.0,
            info.location.1,
            width,
            height,
            Some(&self.settings.dock),
        );
        // Remembered per output, then re-sent for all of them whenever one
        // changes: a display mode change moves the right and bottom edges, and
        // a stale area would clip maximised windows to the old size.
        while self.work_areas.len() <= index as usize {
            self.work_areas.push(area);
        }
        if self.work_areas[index as usize] != area {
            self.work_areas[index as usize] = area;
        }
        self.publish_work_areas();
        self.ensure_ribbon(output, qh);
        let size = (width as u32, height as u32);
        if let Some(dock) = self.docks.iter_mut().find(|dock| &dock.output == output) {
            if dock.size != size {
                dock.size = size;
                self.dirty = true;
            }
        } else if let Err(error) = self.add_dock(output, index, size, qh) {
            eprintln!("could not create the Dock for output {index}: {error:?}");
        }
        if let Some(name) = info.name.as_deref() {
            // The IPC event may have arrived before Wayland announced its output.
            self.ensure_chip(name, qh);
        }
        self.apply_chrome_input_regions();
        self.set_chrome_acrylic_enabled();
    }

    /// Send the compositor the work areas that changed.
    ///
    /// The command carries one area, so a desktop with two screens needs two
    /// commands. Only entries that actually differ are sent: re-sending every
    /// output's area on each `new_output`/`update_output` pair floods the
    /// control socket and makes the compositor re-lay-out windows that did not
    /// move.
    fn publish_work_areas(&mut self) {
        while self.published_work_areas.len() < self.work_areas.len() {
            self.published_work_areas.push(WorkArea::default());
        }
        let changed: Vec<WorkArea> = self
            .work_areas
            .iter()
            .zip(self.published_work_areas.iter())
            .filter(|(current, published)| current != published)
            .map(|(current, _)| *current)
            .collect();
        if changed.is_empty() {
            return;
        }
        self.published_work_areas = self.work_areas.clone();
        for area in changed {
            self.queue_command(aurora_common::ipc::ShellCommand::SetWorkArea(area));
        }
    }

    /// The index the compositor uses for this output.
    ///
    /// The wire protocol identifies outputs by a number, and the compositor
    /// assigns them in the order it announces them — the same order
    /// `OutputState` stores them in, so the position in its list is the index.
    fn output_index(&self, output: &wl_output::WlOutput) -> u32 {
        self.output_state
            .outputs()
            .position(|candidate| &candidate == output)
            .unwrap_or(0) as u32
    }

    fn workspace_on(&self, output: u32) -> u32 {
        self.output_workspaces
            .get(output as usize)
            .copied()
            .unwrap_or(self.workspace)
    }

    /// Paint every chrome surface that has been configured.
    ///
    /// The compositor sends one configure per surface, so a frame is drawn as
    /// soon as its own surface is ready; the others keep their old buffers
    /// until their configure arrives. `configured` is only true once the
    /// primary ribbon and the Dock have, which is what the main loop waits for
    /// before requesting redraws.
    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        aurora_common::profile_scope!("shell.draw");
        let indices: Vec<usize> = self
            .ribbons
            .iter()
            .enumerate()
            .filter(|(_, ribbon)| ribbon.configured)
            .map(|(index, _)| index)
            .collect();
        for index in indices {
            self.draw_ribbon(index)?;
        }
        self.refresh_dock()?;
        self.draw_dock_windows()?;
        for index in 0..self.docks.len() {
            if self.docks[index].configured {
                self.draw_dock(index)?;
            }
        }
        Ok(())
    }

    fn edit_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        match Settings::edit(|settings| {
            change(settings);
            Ok(settings.clone())
        }) {
            Ok(settings) => self.settings = settings,
            Err(err) => eprintln!("could not edit preferences: {err}"),
        }
    }

    /// The current user's display name, for the avatar initial.
    ///
    /// `$USER` is what the session unit sets; the gecos field would be nicer,
    /// but reading `/etc/passwd` for a one-letter avatar is more machinery
    /// than the surface is worth. Falls back to "A" so the disc is never
    /// empty.
    fn user_name(&self) -> String {
        env::var("USER")
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "A".to_string())
    }
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(d) = &mut self.desktop
            && d.popup.as_ref().is_some_and(|p| p.layer == *layer)
        {
            d.dirty = true;
            d.popup = None;
            return;
        }
        if self.desktop.as_ref().is_some_and(|d| d.layer == *layer) {
            self.desktop = None;
            return;
        }
        if self.capture.as_ref().is_some_and(|c| c.surface == *layer) {
            self.capture = None;
            return;
        }
        // Losing the chrome is fatal: without the ribbon and Dock there is no
        // way to reach anything, so exit and let the session manager restart
        // the shell rather than running blind.
        if self
            .ribbons
            .iter()
            .any(|ribbon| ribbon.surface.wl_surface() == layer.wl_surface())
            || self
                .docks
                .iter()
                .any(|dock| dock.surface.wl_surface() == layer.wl_surface())
        {
            // A ribbon is not optional: without it there is no workspace
            // switcher or clock on that screen. Treat it like the Dock.
            self.exit = true;
        } else if self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.surface.wl_surface() == layer.wl_surface())
        {
            self.launcher = None;
        } else if self
            .app_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.close_app_menu();
        } else if self.tray_menu_matches(layer.wl_surface()) {
            self.close_tray_menu();
        } else if self.ime_menu_matches(layer.wl_surface()) {
            self.close_ime_menu();
        } else if self.workspace_popup_matches(layer.wl_surface()) {
            self.close_workspace_popup();
        } else if self
            .dock_windows
            .as_ref()
            .is_some_and(|menu| menu.matches(layer.wl_surface()))
        {
            self.close_dock_windows();
        } else if let Some(index) = self
            .toasts
            .iter()
            .position(|toast| toast.surface.wl_surface() == layer.wl_surface())
        {
            // A toast is disposable: it is a notification that already landed
            // in the history. Dropping it must not leave a hole in the stack
            // that the next card then overlaps, hence the reflow.
            self.toasts.remove(index);
            self.reflow_toasts();
        } else if let Some(output) = self.fullscreen_outputs.values_mut().find(|output| {
            output
                .chip
                .as_ref()
                .is_some_and(|chip| chip.surface.wl_surface() == layer.wl_surface())
        }) {
            // The capsule is disposable: the app is still fullscreen and Esc
            // and F11 both work, so losing it is not worth exiting over.
            output.chip = None;
        } else if self
            .session_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.defer_app_crash();
            self.close_session_menu();
        } else if self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| popover.surface.wl_surface() == layer.wl_surface())
        {
            self.clip_popover = None;
        } else if self
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.surface.wl_surface() == layer.wl_surface())
        {
            self.calendar = None;
        } else if self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.surface.wl_surface() == layer.wl_surface())
        {
            self.drawer = None;
        } else if self
            .veil
            .as_ref()
            .is_some_and(|veil| veil.surface.wl_surface() == layer.wl_surface())
        {
            self.veil = None;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if let Some(c) = self.capture.as_mut()
            && c.surface == *layer
        {
            dock::mark_needs_commit(c.surface.wl_surface());
            if configure.new_size.0 > 0 {
                c.width = configure.new_size.0;
            }
            if configure.new_size.1 > 0 {
                c.height = configure.new_size.1;
            }
            c.configured = true;
            c.dirty = true;
            if let Err(err) = self.draw_capture() {
                eprintln!("capture draw failed: {err:?}");
            }
            return;
        }
        if let Some(p) = self
            .desktop
            .as_mut()
            .and_then(|d| d.popup.as_mut())
            .filter(|p| p.layer == *layer)
        {
            p.ready = true;
            p.dirty = true;
            return;
        }
        if let Some(d) = &mut self.desktop
            && d.layer == *layer
        {
            let size = (configure.new_size.0 as i32, configure.new_size.1 as i32);
            if d.size != size {
                d.popup = None;
            }
            d.reflow |= d.size != size;
            d.size = size;
            d.scene.invalidate();
            d.dirty = true;
            return;
        }
        dock::mark_needs_commit(layer.wl_surface());
        let configured_ribbon = self
            .ribbons
            .iter()
            .position(|ribbon| ribbon.surface.wl_surface() == layer.wl_surface());
        if let Some(index) = configured_ribbon {
            // The ribbon is anchored left+right, so the compositor assigns the
            // output width; a zero keeps the fallback.
            if configure.new_size.0 > 0 {
                self.ribbons[index].width = configure.new_size.0;
                self.resize_ribbon_acrylic(index);
            }
            self.ribbons[index].configured = true;
            let primary_ready = self
                .ribbons
                .iter()
                .find(|ribbon| ribbon.output_index == 0)
                .is_some_and(|ribbon| ribbon.configured);
            self.configured = primary_ready
                && self
                    .docks
                    .iter()
                    .any(|dock| dock.output_index == 0 && dock.configured);
            if let Err(err) = self.draw_ribbon(index) {
                eprintln!("ribbon draw failed: {err:?}");
                self.exit = true;
            }
            // The blur object needs the surface, which only exists now.
            if self.ribbons[index].acrylic.is_none() {
                let acrylic = self.create_acrylic(
                    self.ribbons[index].surface.wl_surface(),
                    qh,
                    0.0,
                    0.0,
                    self.ribbons[index].width as f64,
                    METRICS.topbar_h as f64,
                    0.0,
                );
                self.ribbons[index].acrylic = acrylic;
            }
            return;
        }

        if self.configure_dock_windows(layer.wl_surface()) {
            return;
        }
        if self.configure_tray_menu(layer.wl_surface(), configure.new_size) {
            return;
        }
        if self.configure_ime_menu(layer.wl_surface(), configure.new_size) {
            return;
        }
        if self.configure_workspace_popup(layer.wl_surface(), configure.new_size) {
            return;
        }

        if let Some(menu) = self.app_menu.as_mut()
            && menu.surface.wl_surface() == layer.wl_surface()
        {
            if configure.new_size.0 > 0 && configure.new_size.1 > 0 {
                menu.size = configure.new_size;
            }
            menu.configured = true;
            if let Err(error) = self.draw_app_menu() {
                eprintln!("app menu draw failed: {error:?}");
            }
            return;
        }

        if let Some(index) = self
            .docks
            .iter()
            .position(|dock| dock.surface.wl_surface() == layer.wl_surface())
        {
            self.docks[index].configured = true;
            self.configured = self
                .ribbons
                .iter()
                .any(|ribbon| ribbon.output_index == 0 && ribbon.configured)
                && self
                    .docks
                    .iter()
                    .any(|dock| dock.output_index == 0 && dock.configured);
            if self.docks[index].acrylic.is_none() {
                let dock = &self.docks[index];
                self.docks[index].acrylic = self.create_acrylic(
                    dock.surface.wl_surface(),
                    qh,
                    dock.layout.pill.x,
                    dock.layout.pill.y,
                    dock.layout.pill.width,
                    dock.layout.pill.height,
                    f64::from(20. * dock.layout.ratio),
                );
                self.set_chrome_acrylic_enabled();
            }
            if let Err(err) = self.draw_dock(index) {
                eprintln!("dock draw failed: {err:?}");
                self.exit = true;
            }
            return;
        }

        let is_launcher = self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.surface.wl_surface() == layer.wl_surface());
        if is_launcher {
            if let Some(launcher) = self.launcher.as_mut() {
                let mut resized = false;
                if configure.new_size.0 > 0 && configure.new_size.0 != launcher.width {
                    launcher.width = configure.new_size.0;
                    resized = true;
                }
                if configure.new_size.1 > 0 && configure.new_size.1 != launcher.height {
                    launcher.height = configure.new_size.1;
                    resized = true;
                }
                if resized {
                    let _ = launcher
                        .pool
                        .resize((launcher.width as usize * launcher.height as usize * 4).max(1));
                    launcher.scene_cache = None;
                    if let Some(acrylic) = &launcher.acrylic {
                        acrylic.set_region(
                            0.0,
                            0.0,
                            f64::from(launcher.width),
                            f64::from(launcher.height),
                        );
                    }
                }
            }
            if let Err(err) = self.draw_launcher() {
                eprintln!("launcher draw failed: {err:?}");
            }
            return;
        }

        let toast_index = self
            .toasts
            .iter()
            .position(|toast| toast.surface.wl_surface() == layer.wl_surface());
        if let Some(index) = toast_index {
            if let Some(toast) = self.toasts.get_mut(index) {
                if configure.new_size.0 > 0 {
                    toast.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    toast.height = configure.new_size.1;
                }
                toast.configured = true;
            }
            // The blur object needs a configured surface; this is the first
            // moment the card has one. The card's geometry is the shadow-free
            // rect inside the surface, which `draw_toast` keeps in sync.
            if self.toasts[index].acrylic.is_none() {
                let card_height = self.toasts[index].card_height;
                let acrylic = self.create_acrylic(
                    self.toasts[index].surface.wl_surface(),
                    qh,
                    TOAST_SHADOW as f64,
                    TOAST_SHADOW as f64,
                    chrome::TOAST_W as f64,
                    card_height as f64,
                    chrome::TOAST_RADIUS as f64,
                );
                self.toasts[index].acrylic = acrylic;
            }
            if let Err(err) = self.draw_toast(index) {
                eprintln!("toast draw failed: {err:?}");
            }
            return;
        }

        let is_drawer = self
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.surface.wl_surface() == layer.wl_surface());
        if is_drawer {
            if let Some(drawer) = self.drawer.as_mut() {
                if configure.new_size.0 > 0 {
                    drawer.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    drawer.height = configure.new_size.1;
                }
                drawer.configured = true;
            }
            if let Err(err) = self.draw_drawer() {
                eprintln!("drawer draw failed: {err:?}");
            }
            return;
        }

        let is_ai_modal = self
            .ai
            .modal
            .as_ref()
            .is_some_and(|modal| modal.surface.wl_surface() == layer.wl_surface());
        if is_ai_modal {
            if let Some(modal) = self.ai.modal.as_mut() {
                if configure.new_size.0 > 0 {
                    modal.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    modal.height = configure.new_size.1;
                }
                modal.configured = true;
                // Recenter if the compositor forced a different size.
                let card_height = 187 + 34 * modal.plan.steps.len().max(1) as i32;
                modal.card = Region::new(
                    (modal.width as i32 - 520) / 2,
                    (modal.height as i32 - card_height) / 2,
                    520,
                    card_height,
                );
            }
            if let Err(error) = self.draw_ai_modal() {
                eprintln!("AI modal draw failed: {error:?}");
            }
            return;
        }

        let is_veil = self
            .veil
            .as_ref()
            .is_some_and(|veil| veil.surface.wl_surface() == layer.wl_surface());
        if is_veil {
            if let Some(veil) = self.veil.as_mut() {
                if configure.new_size.0 > 0 {
                    veil.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    veil.height = configure.new_size.1;
                }
                veil.configured = true;
            }
            if let Err(err) = self.draw_veil() {
                eprintln!("veil draw failed: {err:?}");
            }
            return;
        }

        if self
            .session_menu
            .as_ref()
            .is_some_and(|menu| menu.surface.wl_surface() == layer.wl_surface())
        {
            self.configure_session_menu(configure.new_size, qh);
            return;
        }

        let is_clipboard = self
            .clip_popover
            .as_ref()
            .is_some_and(|popover| popover.surface.wl_surface() == layer.wl_surface());
        if is_clipboard {
            if let Some(popover) = self.clip_popover.as_mut() {
                if configure.new_size.0 > 0 {
                    popover.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    popover.height = configure.new_size.1;
                }
                popover.configured = true;
            }
            if let Err(err) = self.draw_clipboard() {
                eprintln!("clipboard draw failed: {err:?}");
            }
            return;
        }

        let is_calendar = self
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.surface.wl_surface() == layer.wl_surface());
        if is_calendar {
            if let Some(calendar) = self.calendar.as_mut() {
                if configure.new_size.0 > 0 {
                    calendar.width = configure.new_size.0;
                }
                if configure.new_size.1 > 0 {
                    calendar.height = configure.new_size.1;
                }
                calendar.configured = true;
            }
            if let Err(err) = self.draw_calendar() {
                eprintln!("calendar draw failed: {err:?}");
            }
            return;
        }

        if let Some(chip) = self
            .fullscreen_outputs
            .values_mut()
            .filter_map(|output| output.chip.as_mut())
            .find(|chip| chip.surface.wl_surface() == layer.wl_surface())
        {
            if configure.new_size.0 > 0 {
                chip.width = configure.new_size.0;
            }
            if configure.new_size.1 > 0 {
                chip.height = configure.new_size.1;
            }
            chip.configured = true;
            chip.dirty = true;
        }
    }
}

impl CompositorHandler for Shell {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if let Some(d) = &mut self.desktop
            && d.layer.wl_surface() == surface
        {
            d.dirty |= d.scene.set_integer_scale(factor);
        }
        if let Some(p) = self
            .desktop
            .as_mut()
            .and_then(|d| d.popup.as_mut())
            .filter(|p| p.layer.wl_surface() == surface)
        {
            p.dirty |= p.scene.set_integer_scale(factor);
        }
        if surface_scale::set_integer_scale(surface, factor) {
            dock::mark_needs_commit(surface);
            if let Some(launcher) = &mut self.launcher
                && launcher.surface.wl_surface() == surface
            {
                launcher.scene_cache = None;
            }
            for output in self.fullscreen_outputs.values_mut() {
                if let Some(chip) = &mut output.chip
                    && chip.surface.wl_surface() == surface
                {
                    chip.dirty = true;
                }
            }
            self.dirty = true;
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self
            .pacing
            .pending
            .as_ref()
            .is_some_and(|(s, _)| s == surface)
        {
            self.pacing.pending = None;
        }
    }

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

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.remember_output(&output, qh);
    }

    fn update_output(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.remember_output(&output, qh);
    }
    fn output_destroyed(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // OutputState calls this before removing the proxy, so its index is
        // still the one the compositor had before compacting its layout.
        let removed = self.output_index(&output);
        if removed == 0 {
            self.desktop = None;
            if let Some(next) = self.output_state.outputs().find(|o| *o != output) {
                let _ = self.ensure_desktop(&next, qh);
            }
        }
        if let Some(name) = self.output_state.info(&output).and_then(|info| info.name) {
            self.fullscreen_outputs.remove(&name);
        }
        if let Some(index) = self
            .ribbons
            .iter()
            .position(|ribbon| ribbon.output == output)
        {
            let mut ribbon = self.ribbons.remove(index);
            Self::destroy_overlay_acrylic(ribbon.acrylic.take());
            self.chrome_input_enabled.remove(index);
        }
        if let Some(index) = self.docks.iter().position(|dock| dock.output == output) {
            let mut dock = self.docks.remove(index);
            Self::destroy_overlay_acrylic(dock.acrylic.take());
        }
        for ribbon in &mut self.ribbons {
            if ribbon.output_index > removed {
                ribbon.output_index -= 1;
            }
        }
        for dock in &mut self.docks {
            if dock.output_index > removed {
                dock.output_index -= 1;
            }
            if dock.output_index == 0 {
                self.screen_size = dock.size;
            }
        }
        if (removed as usize) < self.work_areas.len() {
            self.work_areas.remove(removed as usize);
            for (index, area) in self.work_areas.iter_mut().enumerate() {
                area.output = index as u32;
            }
        }
        self.published_work_areas.clear();
        self.publish_work_areas();
        self.dirty = true;
    }
}

impl SeatHandler for Shell {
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
        self.transfer
            .attach(&mut self.seat_state, qh, &seat, capability);
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if self.keyboard.is_some() {
                self.search_ime.bind(&seat, qh);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Touch {
            self.transfer.touch = None;
            self.cancel_touch();
        }
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            self.search_ime.unbind();
            self.key_repeat = Default::default();
            keyboard.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.transfer.detach(&seat);
        self.cancel_touch();
    }
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

/// The default sink's level, cached the same way.
///
/// A `wpctl` spawn per frame would be a process per 16 ms; two seconds is fast
/// enough that a change made by another client (a volume key on the keyboard
/// before the shell handled it, or `pavucontrol`) shows up while the drawer is
/// open, and slow enough to be invisible in the profile.
#[derive(Default)]
struct VolumeCache {
    level: Option<aurora_audio::Snapshot>,
    last_read: Option<Instant>,
}

impl VolumeCache {
    fn state(&mut self) -> Option<aurora_audio::Snapshot> {
        if self
            .last_read
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            self.last_read = Some(Instant::now());
            // A host with no PipeWire keeps its `None`, so the slider reads as
            // unavailable instead of as a silent 0 %.
            self.level = aurora_audio::Audio::new().status().ok();
        }
        self.level
    }

    /// Record a level the shell just set, so the next paint shows the new
    /// value without waiting for the cache to expire.
    fn store(&mut self, level: aurora_audio::Snapshot) {
        self.level = Some(level);
        self.last_read = Some(Instant::now());
    }
}

/// The panel brightness, cached and refreshed the same way.
///
/// Reading is a couple of sysfs files, so this could be uncached — but the
/// device list is a directory scan, and a drawer repaint must not do that per
/// frame. The cache also gives the drag something to draw against.
#[derive(Default)]
struct BrightnessCache {
    device: Option<aurora_common::backlight::Backlight>,
    last_read: Option<Instant>,
}

impl BrightnessCache {
    fn state(&mut self) -> Option<&aurora_common::backlight::Backlight> {
        if self
            .last_read
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            self.last_read = Some(Instant::now());
            self.device = aurora_common::backlight::current();
        }
        self.device.as_ref()
    }

    /// Record a level the shell just requested. The sysfs file is only written
    /// by logind a moment later, so without this the slider would snap back to
    /// the old value for a frame or two after every drag.
    fn store(&mut self, current: u32) {
        if let Some(device) = self.device.as_mut() {
            device.current = current.min(device.max);
        }
        self.last_read = Some(Instant::now());
    }
}

/// The sysfs fallback: an interface with operstate `up` wins; otherwise the
/// first wireless interface is reported as present but down.
fn sysfs_network_state() -> String {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return "Offline".to_string();
    };
    let mut wireless = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "lo" {
            continue;
        }
        let path = entry.path();
        if path.join("wireless").exists() {
            wireless = Some(name.clone());
        }
        let state = fs::read_to_string(path.join("operstate"))
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        if state == "up" {
            return if path.join("wireless").exists() {
                format!("Wi-Fi · {name}")
            } else {
                format!("Wired · {name}")
            };
        }
    }
    wireless
        .map(|name| format!("Wi-Fi · {name} (off)"))
        .unwrap_or_else(|| "Offline".to_string())
}

fn clock_string() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

delegate_compositor!(Shell);
delegate_output!(Shell);
delegate_seat!(Shell);
delegate_keyboard!(Shell);
delegate_pointer!(Shell);
wayland_client::delegate_noop!(
    Shell: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1
);
wayland_client::delegate_noop!(
    Shell: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1
);
delegate_shm!(Shell);
delegate_layer!(Shell);
delegate_registry!(Shell);

impl Dispatch<OrgAuroraAcrylicManagerV1, ()> for Shell {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAcrylicManagerV1,
        _event: acrylic_protocol::org_aurora_acrylic_manager_v1::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraAcrylicV1, ()> for Shell {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAcrylicV1,
        _event: acrylic_protocol::org_aurora_acrylic_v1::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraAnimManagerV1, ()> for Shell {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAnimManagerV1,
        _event: anim_protocol::org_aurora_anim_manager_v1::Event,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraSurfaceAnimV1, AnimTarget> for Shell {
    fn event(
        state: &mut Self,
        _proxy: &OrgAuroraSurfaceAnimV1,
        event: SurfaceAnimEvent,
        target: &AnimTarget,
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
        let SurfaceAnimEvent::Settled { .. } = event;
        match target {
            AnimTarget::Launcher => {
                if state.launcher.as_ref().is_some_and(|l| l.closing)
                    && let Some(launcher) = state.launcher.take()
                {
                    Shell::destroy_overlay_acrylic(launcher.acrylic);
                    Shell::destroy_surface_anim(launcher.anim);
                    eprintln!("launcher closed");
                }
            }
            AnimTarget::Drawer => {
                if state.drawer.as_ref().is_some_and(|d| d.closing)
                    && let Some(drawer) = state.drawer.take()
                {
                    Shell::destroy_overlay_acrylic(drawer.acrylic);
                    Shell::destroy_surface_anim(drawer.anim);
                    eprintln!("smart centre closed");
                }
            }
            AnimTarget::Veil => {
                if state.veil.as_ref().is_some_and(|v| v.closing)
                    && let Some(veil) = state.veil.take()
                {
                    Shell::destroy_surface_anim(veil.anim);
                }
            }
            AnimTarget::DockPanel | AnimTarget::DesktopMenu | AnimTarget::Ribbon => {}
            AnimTarget::Calendar => {
                if state.calendar.as_ref().is_some_and(|c| c.closing) {
                    state.calendar = None;
                    eprintln!("calendar closed");
                }
            }
            AnimTarget::AppMenu => {
                if state.app_menu.as_ref().is_some_and(|m| m.closing)
                    && let Some(menu) = state.app_menu.take()
                {
                    Shell::destroy_overlay_acrylic(menu.acrylic);
                    Shell::destroy_surface_anim(menu.anim);
                    state.dirty = true;
                }
            }
            AnimTarget::TrayPopup => {
                if state.tray.popup.as_ref().is_some_and(|p| p.closing) {
                    state.drop_tray_popup_immediate();
                }
            }
            AnimTarget::ImePopup => {
                if state.ime_popup.as_ref().is_some_and(|p| p.closing) {
                    state.drop_ime_menu_immediate();
                }
            }
            AnimTarget::WorkspacePopup => {
                if state.workspace_popup.as_ref().is_some_and(|p| p.closing) {
                    state.drop_workspace_popup_immediate();
                }
            }
            AnimTarget::Clipboard => {
                if state.clip_popover.as_ref().is_some_and(|p| p.closing) {
                    state.clip_popover = None;
                    eprintln!("clipboard closed");
                }
            }
        }
    }
}

#[cfg(test)]
mod week_order_tests {
    use super::*;

    #[test]
    fn english_japanese_and_portuguese_start_on_sunday() {
        use i18n::Language;
        assert!(week_starts_sunday(Language::En));
        assert!(week_starts_sunday(Language::Ja));
        assert!(week_starts_sunday(Language::PtBr));
        for language in [
            Language::ZhCn,
            Language::It,
            Language::De,
            Language::Fr,
            Language::Es,
            Language::Ru,
        ] {
            assert!(!week_starts_sunday(language), "{language:?}");
        }
    }

    #[test]
    fn the_sunday_first_grid_moves_the_leading_blanks() {
        use i18n::Language;
        // 2026-12-01 is a Tuesday: Monday-first has one blank, Sunday-first
        // has two, and the grid stays a whole number of weeks.
        i18n::set_language(Language::ZhCn);
        let monday = calendar_month_grid(2026, 12, None, &[]);
        assert_eq!(monday.days[0].day, None);
        assert_eq!(monday.days[1].day, Some(1));
        i18n::set_language(Language::En);
        let sunday = calendar_month_grid(2026, 12, None, &[]);
        assert_eq!(sunday.days[0].day, None);
        assert_eq!(sunday.days[1].day, None);
        assert_eq!(sunday.days[2].day, Some(1));
        assert_eq!(sunday.days.len() % 7, 0);
        // 2026-11-01 is a Sunday: it is the first cell, and the six Monday-
        // first blanks move to the end.
        let november = calendar_month_grid(2026, 11, None, &[]);
        assert_eq!(november.days[0].day, Some(1));
        assert_eq!(november.days.len() % 7, 0);
        // A 28-day February starting on Monday has no trailing blank in a
        // Monday-first grid; rebuilding must not drop a day.
        let february = calendar_month_grid(2027, 2, None, &[]);
        assert_eq!(february.days[0].day, None, "Sunday is blank");
        assert_eq!(february.days[1].day, Some(1), "Monday is the 1st");
        assert_eq!(february.days.len(), 35);
        assert_eq!(
            february.days.iter().filter(|day| day.day.is_some()).count(),
            28
        );
        i18n::set_language(Language::ZhCn);
    }
}

#[cfg(test)]
mod ai_scope_tests {
    use super::*;
    use aurora_ai_proto::{DisplayAction, SettingKey};

    fn one_action(action: AiAction) -> AiPlan {
        AiPlan {
            id: "test-plan".to_string(),
            prompt: "test".to_string(),
            summary: "test".to_string(),
            actions: vec![action],
            steps: Vec::new(),
            writes: Vec::new(),
            network: false,
            undo: None,
            created: 0,
        }
    }

    #[test]
    fn file_plans_promise_the_real_folders_not_the_app_space() {
        let moving = one_action(AiAction::MoveFiles {
            items: vec![PathBuf::from("/home/aurora/下载/设计笔记.md")],
            destination: PathBuf::from("/home/aurora/文稿/项目"),
        });
        assert_eq!(ai_modal_scope_key(&moving), l10n::Key::AiModalScopeFiles);
        let renaming = one_action(AiAction::RenameFile {
            path: PathBuf::from("/home/aurora/下载/路线图.txt"),
            name: "路线图-最终.txt".to_string(),
        });
        assert_eq!(ai_modal_scope_key(&renaming), l10n::Key::AiModalScopeFiles);
    }

    #[test]
    fn settings_and_read_only_plans_keep_the_app_space_line() {
        let setting = one_action(AiAction::ToggleSetting {
            key: SettingKey::Dark,
            value: false,
        });
        assert_eq!(ai_modal_scope_key(&setting), l10n::Key::AiModalScope);
        let display = one_action(AiAction::Display {
            action: DisplayAction::EnableSecond,
        });
        assert_eq!(ai_modal_scope_key(&display), l10n::Key::AiModalScope);
    }

    #[test]
    fn shell_count_messages_follow_cldr_plural_rules() {
        use aurora_common::i18n::Language;
        // English: 1 -> one, 0/2/5/21 -> other
        assert_eq!(l10n::launcher_app_count_for(Language::En, 0), "0 apps");
        assert_eq!(l10n::launcher_app_count_for(Language::En, 1), "1 app");
        assert_eq!(l10n::launcher_app_count_for(Language::En, 2), "2 apps");
        assert_eq!(l10n::launcher_app_count_for(Language::En, 5), "5 apps");
        assert_eq!(l10n::launcher_app_count_for(Language::En, 21), "21 apps");

        // French: 0 and 1 -> one, 2/5/21 -> other
        assert_eq!(
            l10n::launcher_app_count_for(Language::Fr, 0),
            "0 application"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Fr, 1),
            "1 application"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Fr, 2),
            "2 applications"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Fr, 5),
            "5 applications"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Fr, 21),
            "21 applications"
        );

        // Russian: 1/21 -> one, 2 -> few, 0/5 -> many
        assert_eq!(
            l10n::launcher_app_count_for(Language::Ru, 0),
            "0 приложений"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Ru, 1),
            "1 приложение"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Ru, 2),
            "2 приложения"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Ru, 5),
            "5 приложений"
        );
        assert_eq!(
            l10n::launcher_app_count_for(Language::Ru, 21),
            "21 приложение"
        );
    }
}
