//! Unified "About & Updates" settings page (UF30), composed with
//! `aurora_ui::flex` (`taffy`) and pure GPU `aurora_scene::Node` trees.
//!
//! Geometry and tokens follow `Aurora_Design/aurora-studio/settings.html`
//! selectors `.about-hero`, `.about-card`, `.about-hw-row`, `.about-disk-bar`,
//! `.about-legal-card`, and `.subview-back`.

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use aurora_common::{settings::TextSize, theme::Theme};
use aurora_scene::{
    CursorHint, Fill, GradientStop, Image as SceneImage, Node as SceneNode, Rect as SceneRect,
    Semantics,
};
use aurora_text::{
    InputRect, InputStyle, TextColor, TextInput, TextRenderer, TextStyle, WEIGHT_BODY,
    WEIGHT_LABEL, WEIGHT_MEDIUM, WEIGHT_TITLE,
};
use aurora_ui::{
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    ime::TextInputSession,
    scene::{GpuPainter, IdGen},
};

use crate::{
    AboutSubpage, Action, DisplayInfo, UpdateInfo, format_refresh, layout::Rect, machine::Machine,
    power_profile, system_storage, tr,
};

/// Input snapshot for rendering the unified About & Updates overview.
pub(crate) struct AboutData<'a> {
    pub device_name: &'a str,
    pub renaming: bool,
    pub machine: &'a Machine,
    pub display: Option<&'a DisplayInfo>,
    pub update: &'a UpdateInfo,
    pub storage: &'a [system_storage::Entry],
    pub advanced_open: bool,
    pub copied: bool,
    pub compact: bool,
    pub text_size: TextSize,
    pub output_scale: f32,
}

/// Rendered layout result: GPU scene root, interactive control rects, optional
/// inline rename input rect, and total content height.
pub(crate) struct AboutLayout {
    pub node: SceneNode,
    pub controls: Vec<(Rect, Action)>,
    pub rename_field: Option<Rect>,
    pub height: i32,
    pub dump_rects: Vec<(String, SceneRect)>,
}

fn emblem_image() -> Option<SceneImage> {
    static EMBLEM: OnceLock<Option<SceneImage>> = OnceLock::new();
    EMBLEM
        .get_or_init(|| {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Some(dir) = std::env::var_os("AURORA_ICON_DIR") {
                let d = PathBuf::from(dir);
                candidates.push(d.join("ai-128.png"));
                candidates.push(d.join("128x128/apps/ai.png"));
            }
            candidates.push(PathBuf::from("/usr/share/icons/Aurora/128x128/apps/ai.png"));
            candidates.push(PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../resources/assets/icons/png/apps/ai-128.png"
            )));
            for path in candidates {
                if let Ok(img) = image::open(&path) {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    return Some(SceneImage::Rgba {
                        width: w,
                        height: h,
                        pixels: Arc::from(rgba.into_raw()),
                    });
                }
            }
            None
        })
        .clone()
}

/// Resolve the display device name from settings override, `/etc/hostname`, or
/// the localized default.
pub(crate) fn resolve_device_name(configured: Option<&str>) -> String {
    if let Some(name) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_owned();
    }
    if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = host.trim();
        if !trimmed.is_empty() && trimmed != "localhost" && trimmed != "localhost.localdomain" {
            return trimmed.to_owned();
        }
    }
    tr::t(tr::Key::AboutDeviceDefault)
}

// publish.sh exports the same tag to Cargo and the OCI label. Older images
// inherited Fedora's numeric bootc version. Only Aurora release tags follow
// scripts/check-release.sh and may override the packaged release.
pub(crate) fn release_version(current: Option<&str>) -> Option<String> {
    resolve_release(current, option_env!("AURORA_RELEASE_VERSION")).map(str::to_owned)
}

pub(crate) fn available_release_version(available: Option<&str>) -> Option<String> {
    parse_release_tag(available?).map(str::to_owned)
}

fn parse_release_tag(tag: &str) -> Option<&str> {
    fn number(value: &str) -> bool {
        !value.is_empty()
            && (value == "0" || !value.starts_with('0'))
            && value.bytes().all(|b| b.is_ascii_digit())
    }
    let version = tag.trim().strip_prefix('v')?;
    let core = match version.split_once("-beta.") {
        Some((core, beta)) if number(beta) => core,
        Some(_) => return None,
        None => version,
    };
    let mut parts = core.split('.');
    ([parts.next()?, parts.next()?, parts.next()?]
        .into_iter()
        .all(number)
        && parts.next().is_none())
    .then_some(version)
}

fn resolve_release<'a>(current: Option<&'a str>, packaged: Option<&'a str>) -> Option<&'a str> {
    [current, packaged]
        .into_iter()
        .flatten()
        .find_map(parse_release_tag)
}

fn release_label(update: &UpdateInfo, machine: &Machine) -> String {
    let version = update.display_version();
    match &machine.fedora_version {
        Some(base) => tr::two(tr::Key::AboutReleaseFedora, version, base),
        None => tr::one(tr::Key::AboutRelease, version),
    }
}

/// Format a clean plain-text diagnostic summary for the "Copy system info"
/// clipboard button.
pub(crate) fn format_system_info(
    device_name: &str,
    update: &UpdateInfo,
    machine: &Machine,
    display: Option<&DisplayInfo>,
    storage: &[system_storage::Entry],
) -> String {
    let [(_, kernel), (_, cpu), (_, memory), (_, graphics)] = machine.rows();
    let screen = display_summary(display);
    let mut lines = vec![
        format!("Device: {device_name}"),
        format!("OS: {}", release_label(update, machine)),
        format!("Kernel: {kernel}"),
        format!("CPU: {cpu}"),
        format!("Memory: {memory}"),
        format!("Graphics: {graphics}"),
        format!("Display: {screen}"),
    ];
    if let Some(root) = storage.first() {
        let used = root.total.saturating_sub(root.available);
        lines.push(format!(
            "Storage ({}): {} / {} ({} free)",
            root.mountpoint,
            aurora_i18n::format_bytes_binary_current(used),
            aurora_i18n::format_bytes_binary_current(root.total),
            aurora_i18n::format_bytes_binary_current(root.available),
        ));
    }
    lines.join("\n")
}

fn display_summary(display: Option<&DisplayInfo>) -> String {
    let Some(out) = display else {
        return tr::t(tr::Key::Unavailable);
    };
    if let Some((w, h, refresh_mhz)) = out.mode {
        format!("{w} × {h} · {}", format_refresh(refresh_mhz))
    } else if let Some((w, h)) = out.logical {
        format!("{w} × {h}")
    } else {
        tr::t(tr::Key::Unavailable)
    }
}

fn s(px: f32, factor: f32) -> f32 {
    (px * factor).round()
}

fn text_style(size: f32, line: f32, factor: f32) -> TextStyle {
    TextStyle::new(size * factor, (line * factor).round().max(1.0), "Inter")
}

fn pill_badge(label: impl Into<String>, bg: [u8; 4], fg: [u8; 4], factor: f32) -> Element {
    Element::row()
        .px(s(6.0, factor))
        .py(s(3.0, factor))
        .radius(5.0)
        .bg(bg)
        .align_items(LayoutAlignItems::CENTER)
        .child(
            Element::text(label, text_style(8.0, 11.0, factor).weight(WEIGHT_TITLE))
                .text_color(fg)
                .single_line(),
        )
}

fn action_button(
    name: &str,
    label: impl Into<String>,
    primary: bool,
    disabled: bool,
    theme: &Theme,
    factor: f32,
) -> Element {
    let bg = if primary { theme.accent } else { theme.card() };
    let fg = if primary {
        theme.on_accent
    } else {
        theme.text_2
    };
    let mut el = Element::row()
        .name(name)
        .h(s(27.0, factor))
        .px(s(10.0, factor))
        .radius(6.0)
        .bg(bg)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .independent_width()
        .interactive()
        .cursor(if disabled {
            CursorHint::Default
        } else {
            CursorHint::Pointer
        })
        .semantics(Semantics {
            role: "button".into(),
            label: name.into(),
            disabled,
        })
        .child(
            Element::text(
                label,
                text_style(9.0, 13.0, factor).weight(if primary {
                    WEIGHT_TITLE
                } else {
                    WEIGHT_MEDIUM
                }),
            )
            .text_color(fg)
            .single_line(),
        );
    if !primary {
        el = el.border(theme.hairline, 1.0);
    }
    if disabled {
        el = el.opacity(0.45);
    }
    el
}

fn small_button(name: &str, label: impl Into<String>, theme: &Theme, factor: f32) -> Element {
    Element::row()
        .name(name)
        .h(s(24.0, factor))
        .px(s(9.0, factor))
        .radius(6.0)
        .bg(theme.card())
        .border(theme.hairline, 1.0)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::CENTER)
        .independent_width()
        .interactive()
        .cursor(CursorHint::Pointer)
        .semantics(Semantics {
            role: "button".into(),
            label: name.into(),
            disabled: false,
        })
        .child(
            Element::text(label, text_style(9.0, 13.0, factor).weight(WEIGHT_MEDIUM))
                .text_color(theme.text_2)
                .single_line(),
        )
}

fn badge_tone(color: [u8; 4], alpha: u8) -> [u8; 4] {
    [color[0], color[1], color[2], alpha]
}

fn subtle_hairline(theme: &Theme) -> [u8; 4] {
    if theme.high_contrast {
        theme.hairline
    } else {
        [
            theme.hairline[0],
            theme.hairline[1],
            theme.hairline[2],
            (theme.hairline[3] / 2).max(12),
        ]
    }
}

fn to_rect(r: SceneRect, dx: i32, dy: i32) -> Rect {
    Rect {
        x: r.left + dx,
        y: r.top + dy,
        width: r.width(),
        height: r.height(),
    }
}

fn update_detail(
    info: &UpdateInfo,
    is_available: bool,
    is_downloading: bool,
    is_staged: bool,
    is_error: bool,
    detail: &str,
) -> String {
    let current = tr::one(tr::Key::CurrentImageIs, info.display_version());
    if is_available
        && !is_error
        && let Some(version) = &info.available
    {
        return format!(
            "{current} · {}",
            tr::one(tr::Key::AvailableVersionIs, version)
        );
    }
    if (is_downloading || is_staged) && !detail.is_empty() && !is_error {
        format!("{current} · {detail}")
    } else {
        current
    }
}

/// Build the unified About & Updates overview page (UF30).
pub(crate) fn build_overview(
    data: &AboutData<'_>,
    theme: &Theme,
    fonts: &TextRenderer,
    bounds: Rect,
) -> AboutLayout {
    let f = data.text_size.factor();
    let [(_, kernel), (_, cpu), (_, memory), (_, graphics)] = data.machine.rows();
    let screen = display_summary(data.display);
    let summary_line = format!("{cpu} · {memory} · {graphics}");

    // ---- 1. Hero System Card (.about-hero) ---------------------------------
    let emblem_size = s(64.0, f);
    let emblem = if let Some(img) = emblem_image() {
        Element::image(img)
            .name("about.emblem")
            .size(emblem_size, emblem_size)
            .radius(s(16.0, f))
            .clip()
    } else {
        Element::box_()
            .name("about.emblem")
            .size(emblem_size, emblem_size)
            .radius(s(16.0, f))
            .fill(Fill::LinearGradient {
                angle_deg: 135.0,
                stops: vec![
                    GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 0xFF]),
                    GradientStop::new(0.5, [0x8B, 0x5C, 0xF6, 0xFF]),
                    GradientStop::new(1.0, [0x3D, 0xDB, 0xA0, 0xFF]),
                ],
            })
    };

    let device_row = if data.renaming {
        Element::row()
            .gap(s(8.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .wrap()
            .child(
                Element::box_()
                    .name("about.device_input")
                    .size(s(220.0, f), s(28.0, f))
                    .radius(7.0)
                    .bg(theme.surface)
                    .border(theme.accent, 1.5)
                    .interactive()
                    .cursor(CursorHint::Text),
            )
            .child(action_button(
                "about.rename_save",
                tr::t(tr::Key::AboutSave),
                true,
                false,
                theme,
                f,
            ))
            .child(small_button(
                "about.rename_cancel",
                tr::t(tr::Key::AccountCancel),
                theme,
                f,
            ))
    } else {
        Element::row()
            .gap(s(8.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .child(
                Element::text(
                    data.device_name,
                    text_style(18.0, 24.0, f)
                        .weight(WEIGHT_TITLE)
                        .tracking(-0.01),
                )
                .name("about.device_name")
                .text_color(theme.text)
                .single_line(),
            )
            .child(small_button(
                "about.rename",
                tr::t(tr::Key::AboutRename),
                theme,
                f,
            ))
    };

    let version_row = Element::row()
        .gap(s(8.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .wrap()
        .child(
            Element::text(
                release_label(data.update, data.machine),
                text_style(11.5, 16.0, f).weight(WEIGHT_LABEL),
            )
            .text_color(theme.text_2)
            .single_line(),
        )
        .child(pill_badge(
            tr::t(tr::Key::AboutSignedImmutable),
            badge_tone(theme.accent, 32),
            theme.accent,
            f,
        ));

    let hero_meta = Element::column()
        .flex_1()
        .min_w(0.0)
        .gap(s(4.0, f))
        .child(device_row)
        .child(version_row)
        .child(
            Element::text(summary_line, text_style(10.0, 14.0, f))
                .text_color(theme.text_3)
                .single_line(),
        );

    let hero_tint = [theme.accent[0], theme.accent[1], theme.accent[2], 20];
    let hero_card = Element::row()
        .name("about.hero")
        .w_full()
        .padding(s(18.0, f), s(20.0, f), s(18.0, f), s(20.0, f))
        .gap(s(18.0, f))
        .radius(14.0)
        .fill(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, hero_tint),
                GradientStop::new(0.58, theme.card()),
            ],
        })
        .border(theme.hairline, 1.0)
        .align_items(LayoutAlignItems::CENTER)
        .child(emblem)
        .child(hero_meta);

    // ---- 2. System image updates (.about-card) ----------------
    let info = data.update;
    let phase = info.phase.as_str();
    let is_downloading = phase == "downloading";
    let is_checking = matches!(phase, "checking" | "rebooting");
    let is_staged = phase == "staged";
    let is_error = !info.error.is_empty() || matches!(phase, "unknown" | "failed");
    let is_available = info.update_available && phase == "idle" && !is_error;
    let (headline, detail) = info.headline();
    let detail = update_detail(
        info,
        is_available,
        is_downloading,
        is_staged,
        is_error,
        &detail,
    );
    let (dot_color, badge_text, badge_bg, badge_fg) = if is_downloading {
        (
            theme.info,
            info.transfer_badge(),
            badge_tone(theme.info, 32),
            theme.info,
        )
    } else if is_staged {
        (
            theme.warning,
            tr::t(tr::Key::AboutStatusStaged),
            badge_tone(theme.warning, 32),
            theme.warning,
        )
    } else if is_checking || (info.unchecked && !is_available && !is_error) {
        let label = match phase {
            "checking" => tr::Key::Checking,
            "rebooting" => tr::Key::Rebooting,
            _ => tr::Key::AboutUnchecked,
        };
        (
            theme.info,
            tr::t(label),
            badge_tone(theme.info, 32),
            theme.info,
        )
    } else if is_available {
        (
            theme.info,
            tr::t(tr::Key::AboutStatusAvailable),
            badge_tone(theme.info, 32),
            theme.info,
        )
    } else if is_error {
        (
            theme.danger,
            tr::t(tr::Key::AboutStatusError),
            badge_tone(theme.danger, 28),
            theme.danger,
        )
    } else {
        (
            theme.accent,
            tr::t(tr::Key::AboutStatusCurrent),
            badge_tone(theme.accent, 32),
            theme.accent,
        )
    };

    let mut update_actions = Element::row()
        .gap(s(7.0, f))
        .align_items(LayoutAlignItems::CENTER);
    if is_staged {
        update_actions = update_actions.child(action_button(
            "about.update_apply",
            tr::t(tr::Key::UpdateRestart),
            true,
            false,
            theme,
            f,
        ));
    } else if is_available {
        update_actions = update_actions
            .child(action_button(
                "about.update_download",
                tr::t(tr::Key::Download),
                true,
                false,
                theme,
                f,
            ))
            .child(action_button(
                "about.update_check",
                tr::t(tr::Key::CheckUpdates),
                false,
                is_checking,
                theme,
                f,
            ));
    } else if is_downloading {
        update_actions = update_actions.child(action_button(
            "about.update_check",
            tr::t(tr::Key::UpdateWorking),
            false,
            true,
            theme,
            f,
        ));
    } else {
        update_actions = update_actions.child(action_button(
            "about.update_check",
            tr::t(tr::Key::CheckUpdates),
            true,
            is_checking,
            theme,
            f,
        ));
    }

    let update_main = Element::row()
        .w_full()
        .py(s(6.0, f))
        .gap(s(12.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .child(
            Element::box_()
                .size(s(10.0, f), s(10.0, f))
                .radius(s(5.0, f))
                .bg(dot_color),
        )
        .child(
            Element::column()
                .flex_1()
                .min_w(0.0)
                .gap(s(2.0, f))
                .child(
                    Element::text(headline, text_style(11.5, 16.0, f).weight(WEIGHT_LABEL))
                        .text_color(theme.text)
                        .single_line(),
                )
                .child(
                    Element::text(detail, text_style(9.0, 14.0, f))
                        .text_color(theme.text_3)
                        .max_lines(2),
                ),
        )
        .child(update_actions);

    let progress_el = info.transfer_fraction().map(|fraction| {
        let pct = fraction as f32;
        Element::row()
            .name("about.transfer")
            .w_full()
            .h(s(6.0, f))
            .radius(3.0)
            .bg(theme.hairline)
            .clip()
            .child(
                Element::box_()
                    .name("about.transferred")
                    .width_fraction(pct)
                    .h_full()
                    .radius(3.0)
                    .bg(theme.accent),
            )
    });

    // #aboutAppUpdatesCard uses the same .card-h and .about-update-main
    // as the image card. Only application state can affect its controls.
    let apps = &info.apps;
    let busy = apps.checking || apps.applying;
    let partial = apps.failed && apps.total > 0 && !busy;
    let (summary, label, tone) = if apps.checking {
        (
            tr::t(tr::Key::AppsChecking),
            tr::t(tr::Key::Checking),
            theme.info,
        )
    } else if apps.applying {
        (
            tr::t(tr::Key::ApplyingApps),
            tr::t(tr::Key::AppsUpdating),
            theme.info,
        )
    } else if apps.total > 0 {
        let summary = if apps.components > 0 {
            tr::two(
                tr::Key::FlatpakBreakdown,
                apps.total.saturating_sub(apps.components),
                apps.components,
            )
        } else {
            tr::one(tr::Key::AboutFlatpakCount, apps.total)
        };
        if partial {
            (summary, tr::t(tr::Key::AppsPartial), theme.warning)
        } else {
            (
                summary,
                tr::one(tr::Key::FlatpakItems, apps.total),
                theme.info,
            )
        }
    } else if apps.failed {
        (
            tr::t(tr::Key::AppsUnavailable),
            tr::t(tr::Key::AboutStatusError),
            theme.danger,
        )
    } else if !apps.checked {
        (
            tr::t(tr::Key::AppsUnchecked),
            tr::t(tr::Key::AboutUnchecked),
            theme.info,
        )
    } else {
        (
            tr::t(tr::Key::AboutFlatpakNone),
            tr::t(tr::Key::AboutStatusCurrent),
            theme.accent,
        )
    };
    let apps_row = Element::row()
        .w_full()
        .py(s(6.0, f))
        .gap(s(12.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .child(
            Element::box_()
                .size(s(10.0, f), s(10.0, f))
                .radius(s(5.0, f))
                .bg(tone),
        )
        .child(
            Element::column()
                .flex_1()
                .min_w(0.0)
                .gap(s(2.0, f))
                .child(
                    Element::text(summary, text_style(11.5, 16.0, f).weight(WEIGHT_LABEL))
                        .text_color(theme.text)
                        .max_lines(2),
                )
                .maybe_child(partial.then(|| {
                    Element::text(tr::t(tr::Key::AppsCheckFailed), text_style(9.0, 14.0, f))
                        .text_color(theme.text_3)
                        .max_lines(2)
                })),
        )
        .child(
            Element::row()
                .gap(s(7.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(action_button(
                    "about.apps_check",
                    if busy {
                        label.clone()
                    } else {
                        tr::t(tr::Key::CheckUpdates)
                    },
                    false,
                    busy,
                    theme,
                    f,
                ))
                .child(action_button(
                    "about.flatpak_store",
                    tr::t(tr::Key::AboutOpenStore),
                    false,
                    false,
                    theme,
                    f,
                )),
        );

    let adv_chevron = if data.advanced_open { "⌃" } else { "⌄" };
    let adv_toggle = Element::row()
        .name("about.advanced_toggle")
        .w_full()
        .padding(s(9.0, f), 0.0, s(2.0, f), 0.0)
        .align_items(LayoutAlignItems::CENTER)
        .justify_content(LayoutJustify::SPACE_BETWEEN)
        .interactive()
        .cursor(CursorHint::Pointer)
        .semantics(Semantics {
            role: "button".into(),
            label: "about.advanced_toggle".into(),
            disabled: false,
        })
        .child(
            Element::text(
                tr::t(tr::Key::AboutAdvancedToggle),
                text_style(10.0, 14.0, f).weight(WEIGHT_MEDIUM),
            )
            .text_color(theme.text_2)
            .single_line(),
        )
        .child(
            Element::text(adv_chevron, text_style(12.0, 14.0, f).weight(WEIGHT_MEDIUM))
                .text_color(theme.text_3)
                .single_line(),
        );

    let adv_panel = data.advanced_open.then(|| {
        Element::column()
            .name("about.advanced.drawer")
            .w_full()
            .gap(s(4.0, f))
            .padding(s(4.0, f), 0.0, 0.0, 0.0)
            .child(divider(theme))
            .child(
                Element::row()
                    .w_full()
                    .py(s(7.0, f))
                    .gap(s(12.0, f))
                    .align_items(LayoutAlignItems::CENTER)
                    .child(
                        Element::column()
                            .flex_1()
                            .min_w(0.0)
                            .gap(s(1.0, f))
                            .child(
                                Element::text(
                                    tr::t(tr::Key::ReleaseChannel),
                                    text_style(10.5, 14.0, f).weight(WEIGHT_LABEL),
                                )
                                .text_color(theme.text)
                                .single_line(),
                            )
                            .child(
                                Element::text(
                                    tr::t(tr::Key::StableChannelDetail),
                                    text_style(8.5, 12.5, f),
                                )
                                .text_color(theme.text_3)
                                .single_line(),
                            ),
                    )
                    .child(pill_badge(
                        tr::t(tr::Key::Stable),
                        theme.card(),
                        theme.text_2,
                        f,
                    )),
            )
            .child(divider(theme))
            .child(
                Element::row()
                    .w_full()
                    .py(s(7.0, f))
                    .gap(s(12.0, f))
                    .align_items(LayoutAlignItems::CENTER)
                    .child(
                        Element::column()
                            .flex_1()
                            .min_w(0.0)
                            .gap(s(1.0, f))
                            .child(
                                Element::text(
                                    tr::t(tr::Key::Rollback),
                                    text_style(10.5, 14.0, f).weight(WEIGHT_LABEL),
                                )
                                .text_color(theme.text)
                                .single_line(),
                            )
                            .child(
                                Element::text(
                                    tr::t(tr::Key::RollbackDetail),
                                    text_style(8.5, 12.5, f),
                                )
                                .text_color(theme.text_3)
                                .single_line(),
                            ),
                    )
                    .child(action_button(
                        "about.update_rollback",
                        tr::t(tr::Key::Rollback),
                        false,
                        is_checking || is_downloading,
                        theme,
                        f,
                    )),
            )
    });

    let update_card = |name, title, badge| {
        Element::column()
            .name(name)
            .w_full()
            .padding(s(16.0, f), s(18.0, f), s(16.0, f), s(18.0, f))
            .radius(14.0)
            .bg(theme.card())
            .border(subtle_hairline(theme), 1.0)
            .gap(s(4.0, f))
            .child(
                Element::row()
                    .w_full()
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::SPACE_BETWEEN)
                    .padding(0.0, 0.0, s(4.0, f), 0.0)
                    .child(
                        Element::text(tr::t(title), text_style(11.5, 16.0, f).weight(WEIGHT_TITLE))
                            .text_color(theme.text)
                            .single_line(),
                    )
                    .child(badge),
            )
    };
    let apps_card = update_card(
        "about.apps",
        tr::Key::AboutFlatpakTitle,
        pill_badge(
            label,
            badge_tone(tone, if tone == theme.danger { 28 } else { 32 }),
            tone,
            f,
        ),
    )
    .child(apps_row);
    let updates_card = update_card(
        "about.updates",
        tr::Key::AboutUpdatesCard,
        pill_badge(badge_text, badge_bg, badge_fg, f),
    )
    .child(update_main)
    .maybe_child(progress_el)
    .child(divider(theme))
    .child(adv_toggle)
    .maybe_child(adv_panel);

    // ---- 3. Hardware & Storage Card (.about-card) --------------------------
    let copy_label = if data.copied {
        tr::t(tr::Key::AboutCopied)
    } else {
        tr::t(tr::Key::AboutCopyInfo)
    };
    let key_w = s(if data.compact { 84.0 } else { 104.0 }, f);
    let hw_row = |k: String, v: String, link: Option<(&str, String)>| {
        Element::row()
            .w_full()
            .min_h(s(34.0, f))
            .py(s(6.0, f))
            .gap(s(12.0, f))
            .align_items(LayoutAlignItems::CENTER)
            .child(
                Element::text(k, text_style(10.0, 14.0, f))
                    .w(key_w)
                    .flex_shrink(0.0)
                    .text_color(theme.text_3)
                    .single_line(),
            )
            .child(
                Element::text(v, text_style(10.5, 15.0, f).weight(WEIGHT_MEDIUM))
                    .flex_1()
                    .min_w(0.0)
                    .text_color(theme.text)
                    .single_line(),
            )
            .maybe_child(link.map(|(nm, lbl)| small_button(nm, lbl, theme, f)))
    };

    let (disk_text, disk_ratio) = if let Some(root) = data.storage.first() {
        let used = root.total.saturating_sub(root.available);
        let ratio = if root.total > 0 {
            (used as f64 / root.total as f64).clamp(0.02, 1.0) as f32
        } else {
            0.0
        };
        (
            tr::three(
                tr::Key::AboutStorageUsage,
                aurora_i18n::format_bytes_binary_current(used),
                aurora_i18n::format_bytes_binary_current(root.total),
                aurora_i18n::format_bytes_binary_current(root.available),
            ),
            ratio,
        )
    } else {
        (tr::t(tr::Key::Unavailable), 0.0)
    };

    let disk_block = Element::column()
        .w_full()
        .padding(s(10.0, f), 0.0, s(2.0, f), 0.0)
        .gap(s(7.0, f))
        .child(
            Element::row()
                .w_full()
                .gap(s(10.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    Element::text(tr::t(tr::Key::AboutStorageRow), text_style(10.0, 14.0, f))
                        .w(key_w)
                        .flex_shrink(0.0)
                        .text_color(theme.text_3)
                        .single_line(),
                )
                .child(
                    Element::text(disk_text, text_style(10.0, 14.0, f))
                        .flex_1()
                        .min_w(0.0)
                        .text_color(theme.text_2)
                        .single_line(),
                )
                .child(small_button(
                    "about.storage_link",
                    tr::t(tr::Key::AboutStorageLink),
                    theme,
                    f,
                )),
        )
        .child(
            Element::row()
                .name("about.storage_bar")
                .w_full()
                .h(s(7.0, f))
                .radius(4.0)
                .bg(theme.hairline)
                .clip()
                .maybe_child((disk_ratio > 0.0).then(|| {
                    Element::box_()
                        .width_fraction(disk_ratio)
                        .h_full()
                        .radius(4.0)
                        .bg(theme.accent)
                })),
        );

    let hardware_card = Element::column()
        .name("about.hardware")
        .w_full()
        .padding(s(16.0, f), s(18.0, f), s(16.0, f), s(18.0, f))
        .radius(14.0)
        .bg(theme.card())
        .border(subtle_hairline(theme), 1.0)
        .child(
            Element::row()
                .w_full()
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::SPACE_BETWEEN)
                .padding(0.0, 0.0, s(6.0, f), 0.0)
                .child(
                    Element::text(
                        tr::t(tr::Key::AboutHardwareCard),
                        text_style(11.5, 16.0, f).weight(WEIGHT_TITLE),
                    )
                    .text_color(theme.text)
                    .single_line(),
                )
                .child(action_button(
                    "about.copy",
                    copy_label,
                    false,
                    false,
                    theme,
                    f,
                )),
        )
        .child(hw_row(tr::t(tr::Key::AboutChip), cpu, None))
        .child(divider(theme))
        .child(hw_row(tr::t(tr::Key::Memory), memory, None))
        .child(divider(theme))
        .child(hw_row(
            tr::t(tr::Key::AboutGraphicsDrivers),
            graphics,
            Some(("about.drivers_link", tr::t(tr::Key::AboutDriversLink))),
        ))
        .child(divider(theme))
        .child(hw_row(tr::t(tr::Key::AboutDisplayRow), screen, None))
        .child(divider(theme))
        .child(hw_row(tr::t(tr::Key::Kernel), kernel, None))
        .child(divider(theme))
        .child(disk_block);

    // ---- 4. Open-Source Licenses & Legal Card (.about-legal-card) ----------
    let legal_card = Element::row()
        .name("about.legal")
        .w_full()
        .padding(s(12.0, f), s(18.0, f), s(12.0, f), s(18.0, f))
        .radius(14.0)
        .bg(theme.card())
        .border(subtle_hairline(theme), 1.0)
        .gap(s(12.0, f))
        .align_items(LayoutAlignItems::CENTER)
        .child(
            Element::column()
                .flex_1()
                .min_w(0.0)
                .gap(s(2.0, f))
                .child(
                    Element::text(
                        tr::t(tr::Key::AboutLegalRow),
                        text_style(10.5, 14.0, f).weight(WEIGHT_LABEL),
                    )
                    .text_color(theme.text)
                    .single_line(),
                )
                .child(
                    Element::text(tr::t(tr::Key::AboutLegalSummary), text_style(8.5, 12.5, f))
                        .text_color(theme.text_3)
                        .max_lines(2),
                ),
        )
        .child(small_button(
            "about.licenses_link",
            tr::t(tr::Key::AboutLegalLink),
            theme,
            f,
        ));

    let root = Element::column()
        .w(bounds.width.max(1) as f32)
        .gap(s(14.0, f))
        .child(hero_card)
        .child(updates_card)
        .child(apps_card)
        .child(hardware_card)
        .child(legal_card);

    let mut ids = IdGen::new(800_000);
    let out = layout_at_scale(
        root,
        bounds.width.max(1),
        4000,
        Some(fonts),
        &mut ids,
        data.output_scale.max(1.0),
    );

    let dx = bounds.x;
    let dy = bounds.y;
    let mut controls = Vec::new();
    let mut bind = |name: &str, action: Action| {
        if let Some(r) = out.rect(name) {
            controls.push((to_rect(r, dx, dy), action));
        }
    };
    if data.renaming {
        bind("about.device_input", Action::AboutRenameFocus);
        bind("about.rename_save", Action::AboutRenameSave);
        bind("about.rename_cancel", Action::AboutRenameCancel);
    } else {
        bind("about.rename", Action::AboutRenameStart);
    }
    if is_staged {
        bind("about.update_apply", Action::UpdateApply);
    } else if is_available {
        bind("about.update_download", Action::UpdateDownload);
        bind("about.update_check", Action::UpdateCheck);
    } else if !is_downloading && !is_checking {
        bind("about.update_check", Action::UpdateCheck);
    }
    if !busy {
        bind("about.apps_check", Action::AboutCheckApps);
    }
    bind("about.flatpak_store", Action::AboutOpenStore);
    bind("about.advanced_toggle", Action::AboutToggleAdvanced);
    if data.advanced_open && !is_checking && !is_downloading {
        bind("about.update_rollback", Action::UpdateRollback);
    }
    bind("about.copy", Action::AboutCopyInfo);
    bind(
        "about.drivers_link",
        Action::AboutSubpage(AboutSubpage::Drivers),
    );
    bind(
        "about.storage_link",
        Action::AboutSubpage(AboutSubpage::Storage),
    );
    bind(
        "about.licenses_link",
        Action::AboutSubpage(AboutSubpage::Licenses),
    );

    let rename_field = out.rect("about.device_input").map(|r| to_rect(r, dx, dy));
    let mut dump_rects: Vec<(String, SceneRect)> = out
        .rects
        .into_iter()
        .map(|(k, r)| {
            (
                k,
                SceneRect::xywh(r.left + dx, r.top + dy, r.width(), r.height()),
            )
        })
        .collect();
    dump_rects.sort_by(|a, b| a.0.cmp(&b.0));

    let mut positioned = out.root;
    positioned.bounds = SceneRect::xywh(dx, dy, bounds.width.max(1), out.content_size.1.max(1));

    AboutLayout {
        node: positioned,
        controls,
        rename_field,
        height: out.content_size.1,
        dump_rects,
    }
}

/// Build the Open-Source Licenses & Legal Info sub-view (UF30).
pub(crate) fn build_licenses(
    theme: &Theme,
    fonts: &TextRenderer,
    bounds: Rect,
    text_size: TextSize,
    output_scale: f32,
) -> AboutLayout {
    let f = text_size.factor();
    let back_bar = Element::row().w_full().child(small_button(
        "about.back",
        tr::t(tr::Key::AboutBackOverview),
        theme,
        f,
    ));

    let mut list = Element::column()
        .w_full()
        .padding(s(14.0, f), s(16.0, f), s(14.0, f), s(16.0, f))
        .radius(14.0)
        .bg(theme.card())
        .border(subtle_hairline(theme), 1.0)
        .child(
            Element::text(
                tr::t(tr::Key::AboutLicensesTitle),
                text_style(11.5, 16.0, f).weight(WEIGHT_TITLE),
            )
            .text_color(theme.text)
            .padding(0.0, 0.0, s(6.0, f), 0.0),
        );

    for (idx, (name, spdx, summary)) in power_profile::OPEN_SOURCE_LICENSES.iter().enumerate() {
        if idx > 0 {
            list = list.child(divider(theme));
        }
        list = list.child(
            Element::row()
                .w_full()
                .py(s(8.0, f))
                .gap(s(12.0, f))
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    Element::column()
                        .flex_1()
                        .min_w(0.0)
                        .gap(s(1.0, f))
                        .child(
                            Element::text(*name, text_style(10.5, 14.0, f).weight(WEIGHT_LABEL))
                                .text_color(theme.text)
                                .single_line(),
                        )
                        .child(
                            Element::text(*summary, text_style(8.5, 12.5, f))
                                .text_color(theme.text_3)
                                .max_lines(2),
                        ),
                )
                .child(pill_badge(*spdx, theme.card(), theme.text_2, f)),
        );
    }

    let root = Element::column()
        .w(bounds.width.max(1) as f32)
        .gap(s(12.0, f))
        .child(back_bar)
        .child(list)
        .child(
            Element::text(tr::t(tr::Key::AboutLicensesNote), text_style(8.5, 13.0, f))
                .text_color(theme.text_3),
        );

    let mut ids = IdGen::new(820_000);
    let out = layout_at_scale(
        root,
        bounds.width.max(1),
        4000,
        Some(fonts),
        &mut ids,
        output_scale.max(1.0),
    );
    let dx = bounds.x;
    let dy = bounds.y;
    let mut controls = Vec::new();
    if let Some(r) = out.rect("about.back") {
        controls.push((
            to_rect(r, dx, dy),
            Action::AboutSubpage(AboutSubpage::Overview),
        ));
    }
    let mut positioned = out.root;
    positioned.bounds = SceneRect::xywh(dx, dy, bounds.width.max(1), out.content_size.1.max(1));
    AboutLayout {
        node: positioned,
        controls,
        rename_field: None,
        height: out.content_size.1,
        dump_rects: Vec::new(),
    }
}

/// Paint the inline device rename `TextInput` inside its `taffy`-computed rect.
pub(crate) fn paint_rename_input(
    canvas: &mut GpuPainter,
    fonts: &TextRenderer,
    input: &mut TextInput,
    ime: &TextInputSession,
    field: Rect,
    theme: &Theme,
    text_size: TextSize,
) {
    let f = text_size.factor();
    let style = InputStyle {
        font_size: 13.0 * f,
        line_height: (18.0 * f).round(),
        family: "Inter",
        text: TextColor::rgba(theme.text[0], theme.text[1], theme.text[2], theme.text[3]),
        placeholder: TextColor::rgba(
            theme.text_3[0],
            theme.text_3[1],
            theme.text_3[2],
            theme.text_3[3],
        ),
        background: TextColor::rgba(0, 0, 0, 0),
        border: TextColor::rgba(0, 0, 0, 0),
        accent: TextColor::rgba(
            theme.accent[0],
            theme.accent[1],
            theme.accent[2],
            theme.accent[3],
        ),
        radius: 0.0,
        padding: 0.0,
    };
    let inner = InputRect::new(
        field.x + s(9.0, f) as i32,
        field.y + ((field.height - style.line_height as i32) / 2).max(0),
        (field.width - s(18.0, f) as i32).max(1),
        style.line_height as i32,
    );
    ime.draw_field_gpu(
        canvas,
        fonts,
        input,
        inner,
        &style,
        true,
        true,
        &tr::t(tr::Key::AboutDeviceDefault),
    );
}

fn divider(theme: &Theme) -> Element {
    Element::box_().w_full().h(1.0).bg(subtle_hairline(theme))
}

/// Build the segmented sub-tab bar (`.page-tabs`) for merged UF29 pages.
pub(crate) fn build_sub_tabs(
    tabs: &[crate::Tab],
    active: crate::Tab,
    theme: &Theme,
    fonts: &TextRenderer,
    area: Rect,
    text_size: TextSize,
    output_scale: f32,
) -> (SceneNode, Vec<(Rect, Action)>, i32) {
    let (x, y, max_width) = (area.x, area.y, area.width);
    let f = text_size.factor();
    let mut bar = Element::row()
        .gap(s(2.0, f))
        .p(s(3.0, f))
        .radius(9.0)
        .bg(theme.card())
        .border(subtle_hairline(theme), 1.0)
        .align_items(LayoutAlignItems::CENTER)
        .wrap();

    for (idx, &tab) in tabs.iter().enumerate() {
        let on = tab == active;
        let label = sub_tab_label(tab);
        let name = format!("subtab.{idx}");
        let mut pill = Element::row()
            .name(&name)
            .h(s(24.0, f))
            .px(s(12.0, f))
            .radius(6.0)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .independent_width()
            .interactive()
            .cursor(CursorHint::Pointer)
            .semantics(Semantics {
                role: "tab".into(),
                label: name,
                disabled: false,
            })
            .child(
                Element::text(
                    label,
                    text_style(10.0, 14.0, f).weight(if on { WEIGHT_LABEL } else { WEIGHT_BODY }),
                )
                .text_color(if on { theme.text } else { theme.text_2 })
                .single_line(),
            );
        if on {
            pill = pill.bg(theme.surface).border(subtle_hairline(theme), 1.0);
        }
        bar = bar.child(pill);
    }

    let wrapper = Element::row().w(max_width.max(1) as f32).child(bar);
    let mut ids = IdGen::new(790_000);
    let out = layout_at_scale(
        wrapper,
        max_width.max(1),
        200,
        Some(fonts),
        &mut ids,
        output_scale.max(1.0),
    );
    let mut controls = Vec::new();
    for (idx, &tab) in tabs.iter().enumerate() {
        if let Some(r) = out.rect(&format!("subtab.{idx}")) {
            controls.push((to_rect(r, x, y), Action::Tab(tab)));
        }
    }
    let mut node = out.root;
    node.bounds = SceneRect::xywh(x, y, max_width.max(1), out.content_size.1.max(1));
    (node, controls, out.content_size.1)
}

fn sub_tab_label(tab: crate::Tab) -> String {
    use crate::Tab;
    match tab {
        Tab::Appearance => tr::t(tr::Key::TabAppearance),
        Tab::Wallpaper => aurora_i18n::page_label(aurora_common::pages::PageId::Wallpaper),
        Tab::Lock => tr::t(tr::Key::TabLock),
        Tab::Accounts => aurora_i18n::page_label(aurora_common::pages::PageId::Accounts),
        Tab::Pointer => tr::t(tr::Key::TabMouse),
        Tab::Keyboard => aurora_i18n::page_label(aurora_common::pages::PageId::Keyboard),
        Tab::Bluetooth => tr::t(tr::Key::TabBluetooth),
        Tab::Printers => aurora_i18n::page_label(aurora_common::pages::PageId::Printers),
        Tab::Language => tr::t(tr::Key::TabLanguage),
        Tab::InputMethod => aurora_i18n::page_label(aurora_common::pages::PageId::InputMethod),
        Tab::Permissions => tr::t(tr::Key::TabPermissions),
        Tab::Defaults => aurora_i18n::page_label(aurora_common::pages::PageId::Defaults),
        Tab::Startup => aurora_i18n::page_label(aurora_common::pages::PageId::Startup),
        other => aurora_i18n::page_label(crate::layout::page_id_for(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_uses_the_booted_tag_or_packaged_tag_never_the_fedora_base() {
        let packaged = Some("v1.2.3-beta.10");
        assert_eq!(resolve_release(Some("v2.0.0"), packaged), Some("2.0.0"));
        for current in [
            None,
            Some("44.20261227.0"),
            Some("v1.2.3-beta."),
            Some("v1.2.3.4"),
        ] {
            assert_eq!(resolve_release(current, packaged), Some("1.2.3-beta.10"));
            assert_eq!(resolve_release(current, None), None);
        }
        assert_eq!(
            available_release_version(Some("v0.0.5-beta.12")),
            Some("0.0.5-beta.12".into())
        );
        assert_eq!(available_release_version(Some("44.20261227.0")), None);
        assert_eq!(available_release_version(None), None);
    }

    #[test]
    fn available_update_detail_shows_the_available_system_version() {
        let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
        aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
        let mut update = UpdateInfo::empty();
        update.phase = "idle".into();
        update.current = release_version(Some("v0.0.5-beta.11"));
        update.available = available_release_version(Some("v0.0.5-beta.12"));
        update.update_available = true;
        let (_, headline_detail) = update.headline();
        assert_eq!(headline_detail, "可用版本：0.0.5-beta.12");
        assert_eq!(
            update_detail(&update, true, false, false, false, &headline_detail),
            "当前镜像：0.0.5-beta.11 · 可用版本：0.0.5-beta.12"
        );
        update.available = None;
        let (_, fallback_detail) = update.headline();
        assert_eq!(fallback_detail, "当前镜像：0.0.5-beta.11");
        assert_eq!(
            update_detail(&update, true, false, false, false, &fallback_detail),
            "当前镜像：0.0.5-beta.11"
        );
    }

    #[test]
    fn unified_about_layout_renders_all_five_cards_and_controls() {
        let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
        aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
        let settings = aurora_common::settings::Settings::default();
        let theme = Theme::from(&settings);
        let fonts = TextRenderer::new();
        let machine = Machine {
            fedora_version: Some("44".into()),
            ..Machine::default()
        };
        let mut update = UpdateInfo::empty();
        update.current = release_version(Some("v1.2.3-beta.10"));
        update.phase = "idle".into();
        assert!(update.headline().1.contains("1.2.3-beta.10"));
        let info = format_system_info("Aurora", &update, &machine, None, &[]);
        assert!(
            info.contains("OS: Aurora Linux 1.2.3-beta.10（基于 Fedora 44）"),
            "{info}"
        );
        assert_eq!(
            release_label(&update, &Machine::default()),
            "Aurora Linux 1.2.3-beta.10"
        );
        let storage = vec![system_storage::Entry {
            name: "/dev/nvme0n1p2".into(),
            mountpoint: "/".into(),
            filesystem: "xfs".into(),
            total: 100 * 1024 * 1024 * 1024,
            available: 58 * 1024 * 1024 * 1024,
        }];
        let data = AboutData {
            device_name: "Aurora Workstation",
            renaming: false,
            machine: &machine,
            display: None,
            update: &update,
            storage: &storage,
            advanced_open: false,
            copied: false,
            compact: false,
            text_size: TextSize::Normal,
            output_scale: 1.0,
        };
        let bounds = Rect {
            x: 28,
            y: 93,
            width: 822,
            height: 0,
        };
        let layout = build_overview(&data, &theme, &fonts, bounds);
        assert!(layout.height > 400, "height={}", layout.height);
        for key in [
            "about.hero",
            "about.emblem",
            "about.updates",
            "about.apps",
            "about.apps_check",
            "about.hardware",
            "about.legal",
            "about.copy",
            "about.drivers_link",
            "about.storage_link",
            "about.licenses_link",
        ] {
            assert!(
                layout.dump_rects.iter().any(|(k, _)| k == key),
                "missing named rect {key}"
            );
        }
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, a)| *a == Action::AboutRenameStart)
        );
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, a)| *a == Action::AboutCopyInfo)
        );
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Drivers))
        );
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Storage))
        );
        assert!(
            layout
                .controls
                .iter()
                .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Licenses))
        );
    }

    #[test]
    fn sub_tab_bar_lays_out_merged_tabs_without_overlap() {
        let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
        let settings = aurora_common::settings::Settings::default();
        let theme = Theme::from(&settings);
        let fonts = TextRenderer::new();
        let tabs = crate::layout::sub_tabs(crate::Tab::Permissions);
        assert_eq!(tabs.len(), 3);
        let (_node, controls, h) = build_sub_tabs(
            tabs,
            crate::Tab::Defaults,
            &theme,
            &fonts,
            Rect {
                x: 28,
                y: 80,
                width: 820,
                height: 0,
            },
            TextSize::Normal,
            1.0,
        );
        assert_eq!(controls.len(), 3);
        assert!(h >= 30);
        assert!(controls[0].0.x + controls[0].0.width <= controls[1].0.x);
        assert!(controls[1].0.x + controls[1].0.width <= controls[2].0.x);
    }
}
