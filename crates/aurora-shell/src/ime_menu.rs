//! Ribbon IME indicator state (`.ime-ribbon-pill`) and dropdown menu
//! (`aurora-ime-menu`), laid out with `taffy` (`aurora_ui::flex`) and rendered
//! natively via `aurora_scene::Node`.
//!
//! Geometry and colours follow `Aurora_Design/aurora-studio/ime-v2.css`:
//! - `.ime-ribbon-pill`: height 22, padding 0 8, gap 5, radius 6, 11 px / 600,
//!   margin-right 4 (6 px total with `.c-right` gap 2).
//! - `.ime-menu`: min-width 196s, padding 5s, radius 11, item height 30s,
//!   radius 7, 11.5s / 500, anchored under the ribbon pill at y = 36.

use std::{
    collections::HashMap, env, fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration,
};

use aurora_scene::{Label as SceneLabel, TextAlign};
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
use zbus::{
    blocking::{Proxy, connection::Builder},
    zvariant::{OwnedValue, Str},
};

use super::*;

const MENU_TOP: i32 = 36;
const MENU_EDGE_MARGIN: i32 = 8;
const MENU_MIN_WIDTH: f32 = 196.0;
const MENU_PAD: f32 = 5.0;
const MENU_ROW_H: f32 = 30.0;
const MENU_ROW_GAP: f32 = 2.0;
const MENU_SEP_H: f32 = 7.0;

/// Live IME state shown in the top ribbon pill and IME dropdown menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ImeStatus {
    pub lang_label: String,
    pub chinese_active: bool,
    pub current_im: String,
    pub punct_chinese: bool,
    pub traditional: bool,
    pub net_active: bool,
}

impl ImeStatus {
    pub fn default_for(language: i18n::Language) -> Self {
        Self {
            lang_label: aurora_i18n::common::text(language, aurora_i18n::common::Key::ImeLangZh),
            chinese_active: true,
            current_im: "rime".to_string(),
            punct_chinese: true,
            traditional: false,
            net_active: false,
        }
    }
}

fn ime_status_path() -> Option<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("aurora-ime-status.json"))
}

fn ime_bus_path() -> Option<PathBuf> {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    if !dir.is_absolute() {
        return None;
    }
    let sock = dir.join("aurora-ime.bus");
    sock.exists().then_some(sock)
}

/// Read `$XDG_RUNTIME_DIR/aurora-ime-status.json`, falling back cleanly when
/// the IME daemon has not published a status file yet.
pub(super) fn read_ime_status(language: i18n::Language) -> ImeStatus {
    let mut status = ImeStatus::default_for(language);
    let Some(path) = ime_status_path() else {
        return status;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return status;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return status;
    };
    if let Some(net) = v.get("net_active").and_then(|x| x.as_bool()) {
        status.net_active = net;
    }
    if let Some(im) = v.get("current_im").and_then(|x| x.as_str())
        && !im.is_empty()
    {
        status.current_im = im.to_string();
    }
    if let Some(ch) = v.get("chinese_active").and_then(|x| x.as_bool()) {
        status.chinese_active = ch;
    } else if let Some(lbl) = v.get("lang_label").and_then(|x| x.as_str()) {
        status.chinese_active = !matches!(lbl.to_ascii_uppercase().as_str(), "EN" | "US");
    }
    if let Some(punct) = v.get("punct_chinese").and_then(|x| x.as_bool()) {
        status.punct_chinese = punct;
    }
    if let Some(trad) = v.get("traditional").and_then(|x| x.as_bool()) {
        status.traditional = trad;
    }
    status.lang_label = aurora_i18n::common::text(
        language,
        if status.chinese_active {
            aurora_i18n::common::Key::ImeLangZh
        } else {
            aurora_i18n::common::Key::ImeLangEn
        },
    );
    status
}

/// Update `$XDG_RUNTIME_DIR/aurora-ime-status.json` immediately after a user
/// menu action so the ribbon and floating capsule stay consistent even if
/// Fcitx5 is offline or slow to emit a signal.
fn write_ime_status(status: &ImeStatus) {
    let Some(path) = ime_status_path() else {
        return;
    };
    let mut obj = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok()
        })
        .unwrap_or_default();
    obj.insert("lang_label".into(), status.lang_label.clone().into());
    obj.insert("chinese_active".into(), status.chinese_active.into());
    obj.insert("current_im".into(), status.current_im.clone().into());
    obj.insert("punct_chinese".into(), status.punct_chinese.into());
    obj.insert("traditional".into(), status.traditional.into());
    obj.insert("net_active".into(), status.net_active.into());
    let Ok(text) = serde_json::to_string(&serde_json::Value::Object(obj)) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, format!("{text}\n")).is_ok() {
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        let _ = fs::rename(&tmp, &path);
    }
}

fn connect_fcitx() -> Option<Proxy<'static>> {
    let sock = ime_bus_path()?;
    let addr = format!("unix:path={}", sock.display());
    let conn = Builder::address(addr.as_str())
        .ok()?
        .method_timeout(Duration::from_millis(180))
        .build()
        .ok()?;
    Proxy::new_owned(
        conn,
        "org.fcitx.Fcitx5",
        "/controller",
        "org.fcitx.Fcitx.Controller1",
    )
    .ok()
}

type FcitxGroup = (String, Vec<(String, String)>);
type FcitxMap = HashMap<String, OwnedValue>;
type FcitxSchema = Vec<(String, Vec<(String, String, String, OwnedValue, FcitxMap)>)>;

fn query_fcitx_methods(fallback_current: &str) -> (Vec<String>, String) {
    let fallback = vec![
        "keyboard-us".to_string(),
        "rime".to_string(),
        "pinyin".to_string(),
    ];
    let Some(proxy) = connect_fcitx() else {
        let current = if fallback_current.is_empty() {
            "rime".to_string()
        } else {
            fallback_current.to_string()
        };
        return (fallback, current);
    };
    let current = proxy
        .call::<_, _, String>("CurrentInputMethod", &())
        .unwrap_or_else(|_| fallback_current.to_string());
    let methods = proxy
        .call::<_, _, String>("CurrentInputMethodGroup", &())
        .ok()
        .and_then(|group| {
            proxy
                .call::<_, _, FcitxGroup>("InputMethodGroupInfo", &(&group,))
                .ok()
        })
        .map(|(_, items)| {
            items
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|list| !list.is_empty())
        .unwrap_or(fallback);
    (methods, current)
}

fn fcitx_set_current_im(im: &str) {
    if let Some(proxy) = connect_fcitx() {
        let _ = proxy.call::<_, _, ()>("SetCurrentIM", &(im,));
    }
}

fn fcitx_set_punctuation(enabled: bool) {
    const PATH: &str = "fcitx://config/addon/punctuation";
    let Some(proxy) = connect_fcitx() else {
        return;
    };
    let Ok((value, _)) = proxy.call::<_, _, (OwnedValue, FcitxSchema)>("GetConfig", &(PATH,))
    else {
        return;
    };
    let Ok(mut map) = FcitxMap::try_from(value) else {
        return;
    };
    map.insert(
        "Enabled".to_string(),
        Str::from(if enabled { "True" } else { "False" }.to_owned()).into(),
    );
    let _ = proxy.call::<_, _, ()>("SetConfig", &(PATH, OwnedValue::from(map)));
}

fn fcitx_set_traditional(enabled: bool) {
    const PATH: &str = "fcitx://config/addon/chttrans";
    let Some(proxy) = connect_fcitx() else {
        return;
    };
    let Ok((value, _)) = proxy.call::<_, _, (OwnedValue, FcitxSchema)>("GetConfig", &(PATH,))
    else {
        return;
    };
    let Ok(mut map) = FcitxMap::try_from(value) else {
        return;
    };
    let mut ids = FcitxMap::new();
    if enabled {
        ids.insert("0".into(), Str::from("rime".to_owned()).into());
        ids.insert("1".into(), Str::from("pinyin".to_owned()).into());
        ids.insert("2".into(), Str::from("shuangpin".to_owned()).into());
    }
    map.insert("EnabledIM".to_string(), OwnedValue::from(ids));
    let _ = proxy.call::<_, _, ()>("SetConfig", &(PATH, OwnedValue::from(map)));
}

fn im_display_name(id: &str, language: i18n::Language) -> String {
    match id {
        "keyboard-us" => l10n::text(language, l10n::Key::ImeMenuEnglish),
        "rime" => l10n::text(language, l10n::Key::ImeMenuRime),
        "pinyin" => l10n::text(language, l10n::Key::ImeMenuPinyin),
        "shuangpin" => l10n::text(language, l10n::Key::ImeMenuShuangpin),
        other => other.to_string(),
    }
}

fn is_english_im(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower.starts_with("keyboard-") || matches!(lower.as_str(), "en" | "us" | "english")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ImeMenuItem {
    SelectIm(String),
    TogglePunct,
    ToggleTrad,
    OpenSettings,
    Separator,
}

#[derive(Clone, Debug)]
struct ImeMenuEntry {
    item: ImeMenuItem,
    label: String,
    active: bool,
}

fn build_ime_menu_entries(
    methods: Vec<String>,
    status: &ImeStatus,
    lang: i18n::Language,
) -> Vec<ImeMenuEntry> {
    let mut entries = Vec::new();
    for im in methods {
        let active = im == status.current_im;
        entries.push(ImeMenuEntry {
            label: im_display_name(&im, lang),
            item: ImeMenuItem::SelectIm(im),
            active,
        });
    }
    if status.chinese_active {
        entries.push(ImeMenuEntry {
            item: ImeMenuItem::Separator,
            label: String::new(),
            active: false,
        });
        entries.push(ImeMenuEntry {
            item: ImeMenuItem::TogglePunct,
            label: l10n::text(
                lang,
                if status.punct_chinese {
                    l10n::Key::ImeMenuPunctZh
                } else {
                    l10n::Key::ImeMenuPunctEn
                },
            ),
            active: status.punct_chinese,
        });
        entries.push(ImeMenuEntry {
            item: ImeMenuItem::ToggleTrad,
            label: l10n::text(
                lang,
                if status.traditional {
                    l10n::Key::ImeMenuTradTrad
                } else {
                    l10n::Key::ImeMenuTradSim
                },
            ),
            active: status.traditional,
        });
    }
    entries.push(ImeMenuEntry {
        item: ImeMenuItem::Separator,
        label: String::new(),
        active: false,
    });
    entries.push(ImeMenuEntry {
        item: ImeMenuItem::OpenSettings,
        label: l10n::text(lang, l10n::Key::ImeMenuSettings),
        active: false,
    });
    entries
}

pub(super) struct ImePopup {
    surface: LayerSurface,
    pool: SlotPool,
    acrylic: Option<OrgAuroraAcrylicV1>,
    anim: Option<OrgAuroraSurfaceAnimV1>,
    anchor_norm: (f64, f64),
    pub(super) closing: bool,
    anchor_right_x: i32,
    size: (u32, u32),
    scale: f32,
    card: Region,
    entries: Vec<ImeMenuEntry>,
    row_rects: Vec<(usize, Region)>,
    selected: Option<usize>,
    keyboard_focus: bool,
    configured: bool,
}

impl ImePopup {
    fn selectable_indices(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.item != ImeMenuItem::Separator)
            .map(|(i, _)| i)
            .collect()
    }

    fn hit_row(&self, x: f64, y: f64) -> Option<usize> {
        self.row_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(idx, _)| *idx)
    }
}

impl Shell {
    pub(super) fn ime_menu_matches(&self, surface: &wl_surface::WlSurface) -> bool {
        self.ime_popup
            .as_ref()
            .is_some_and(|p| p.surface.wl_surface() == surface)
    }

    pub(super) fn close_ime_menu(&mut self) {
        let reduce = self.settings.reduce_motion;
        if let Some(popup) = self.ime_popup.as_mut()
            && !reduce
            && !popup.closing
            && let Some(a) = popup.anim.as_ref()
        {
            popup.closing = true;
            popup
                .surface
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            a.animate_transform(
                0.0,
                -4.0,
                0.94,
                0.94,
                popup.anchor_norm.0,
                popup.anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(0.0, AnimCurve::EaseStandard, 120);
            popup.surface.commit();
            self.dirty = true;
            return;
        }
        self.drop_ime_menu_immediate();
    }

    pub(super) fn drop_ime_menu_immediate(&mut self) {
        if let Some(popup) = self.ime_popup.take() {
            Self::destroy_overlay_acrylic(popup.acrylic);
            Self::destroy_surface_anim(popup.anim);
            self.dirty = true;
        }
    }

    pub(super) fn toggle_ime_menu(
        &mut self,
        output: &wl_output::WlOutput,
        anchor_right_x: i32,
        qh: &QueueHandle<Self>,
    ) -> Result<()> {
        if self.ime_popup.as_ref().is_some_and(|p| !p.closing) {
            self.close_ime_menu();
            return Ok(());
        }
        self.drop_ime_menu_immediate();
        self.close_tray_menu();
        self.close_app_menu();
        self.close_dock_windows();
        self.close_calendar();
        self.close_session_menu();
        self.close_workspace_popup();

        let lang = self.settings.language;
        self.ime_status = read_ime_status(lang);
        let (methods, current_im) = query_fcitx_methods(&self.ime_status.current_im);
        if !current_im.is_empty() {
            self.ime_status.current_im = current_im.clone();
            self.ime_status.chinese_active = !is_english_im(&current_im);
            self.ime_status.lang_label = aurora_i18n::common::text(
                lang,
                if self.ime_status.chinese_active {
                    aurora_i18n::common::Key::ImeLangZh
                } else {
                    aurora_i18n::common::Key::ImeLangEn
                },
            );
        }

        let entries = build_ime_menu_entries(methods, &self.ime_status, lang);

        let size = self
            .docks
            .iter()
            .find(|dock| &dock.output == output)
            .map_or(self.screen_size, |dock| dock.size);
        let scale = self.settings.text_size.factor();
        let card = self.measure_ime_menu_card(&entries, anchor_right_x, size, scale);
        let pool = SlotPool::new((size.0 * size.1 * 4).max(4) as usize, &self.shm)
            .context("creating IME menu shm pool")?;
        let surface =
            self.create_layer_surface(qh, Layer::Overlay, Some("aurora-ime-menu"), Some(output));
        surface.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        surface.set_size(0, 0);
        surface.set_exclusive_zone(-1);
        surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let acrylic = self.create_acrylic(
            surface.wl_surface(),
            qh,
            card.x,
            card.y,
            card.width,
            card.height,
            11.0,
        );
        let anchor_norm = (
            (f64::from(anchor_right_x) / f64::from(size.0.max(1))).clamp(0.0, 1.0),
            (card.y / f64::from(size.1.max(1))).clamp(0.0, 1.0),
        );
        let anim = (!self.settings.reduce_motion)
            .then(|| self.create_surface_anim(surface.wl_surface(), AnimTarget::ImePopup, qh))
            .flatten();
        if let Some(a) = anim.as_ref() {
            a.set_from_transform(0.0, -4.0, 0.94, 0.94, anchor_norm.0, anchor_norm.1);
            a.set_from_opacity(0.0);
            a.animate_transform(
                0.0,
                0.0,
                1.0,
                1.0,
                anchor_norm.0,
                anchor_norm.1,
                AnimCurve::SpringSnappy,
                0,
            );
            a.animate_opacity(1.0, AnimCurve::EaseStandard, 120);
        }
        surface.commit();

        self.ime_popup = Some(ImePopup {
            surface,
            pool,
            acrylic,
            anim,
            anchor_norm,
            closing: false,
            anchor_right_x,
            size,
            scale,
            card,
            entries,
            row_rects: Vec::new(),
            selected: None,
            keyboard_focus: false,
            configured: false,
        });
        self.dirty = true;
        Ok(())
    }

    fn measure_ime_menu_card(
        &mut self,
        entries: &[ImeMenuEntry],
        anchor_right_x: i32,
        screen: (u32, u32),
        scale: f32,
    ) -> Region {
        let style =
            TextStyle::new(11.5 * scale, 16.0 * scale, "Inter").weight(aurora_text::WEIGHT_MEDIUM);
        let pad = (MENU_PAD * scale).round() as i32;
        let row_h = (MENU_ROW_H * scale).round() as i32;
        let gap = MENU_ROW_GAP.round() as i32;
        let sep_h = MENU_SEP_H.round() as i32;

        let max_label = entries
            .iter()
            .filter(|e| e.item != ImeMenuItem::Separator)
            .map(|e| {
                self.ribbon_text
                    .engine()
                    .measure_styled(&e.label, style)
                    .ceil() as i32
            })
            .max()
            .unwrap_or(0);
        let min_w = (MENU_MIN_WIDTH * scale).round() as i32;
        let w = (max_label + pad * 2 + 36).clamp(min_w, (screen.0 as i32 - 16).max(min_w));

        let mut h = pad * 2;
        for (i, entry) in entries.iter().enumerate() {
            if i > 0 {
                h += gap;
            }
            h += if entry.item == ImeMenuItem::Separator {
                sep_h
            } else {
                row_h
            };
        }

        let max_x = (screen.0 as i32 - w - MENU_EDGE_MARGIN).max(MENU_EDGE_MARGIN);
        let x = (anchor_right_x - w).clamp(MENU_EDGE_MARGIN, max_x);
        let max_y = (screen.1 as i32 - h - MENU_EDGE_MARGIN).max(MENU_TOP);
        let y = MENU_TOP.min(max_y);
        Region::new(x, y, w, h)
    }

    pub(super) fn configure_ime_menu(
        &mut self,
        surface: &wl_surface::WlSurface,
        new_size: (u32, u32),
    ) -> bool {
        let Some(popup) = self.ime_popup.as_mut() else {
            return false;
        };
        if popup.surface.wl_surface() != surface {
            return false;
        }
        if new_size.0 > 0 && new_size.1 > 0 {
            popup.size = new_size;
        }
        let entries = popup.entries.clone();
        let anchor_right_x = popup.anchor_right_x;
        let size = popup.size;
        let scale = popup.scale;
        let card = self.measure_ime_menu_card(&entries, anchor_right_x, size, scale);
        if let Some(popup) = self.ime_popup.as_mut() {
            popup.card = card;
            popup.configured = true;
        }
        if let Err(err) = self.draw_ime_menu() {
            eprintln!("IME menu draw failed: {err:?}");
        }
        true
    }

    pub(super) fn draw_ime_menu(&mut self) -> Result<()> {
        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let Some(popup) = self.ime_popup.as_ref().filter(|p| p.configured) else {
            return Ok(());
        };
        let card = popup.card;
        let (x, y, w, h) = (
            card.x as i32,
            card.y as i32,
            card.width as i32,
            card.height as i32,
        );
        let scale = popup.scale;
        let size = (popup.size.0 as i32, popup.size.1 as i32);
        let entries = popup.entries.clone();
        let selected_idx = popup.selected;
        let keyboard_focus = popup.keyboard_focus;

        let pad = (MENU_PAD * scale).round();
        let row_h = (MENU_ROW_H * scale).round();
        let style =
            TextStyle::new(11.5 * scale, 16.0 * scale, "Inter").weight(aurora_text::WEIGHT_MEDIUM);

        let mut menu_col = E::column()
            .name("ime.menu")
            .size(w as f32, h as f32)
            .p(pad)
            .gap(MENU_ROW_GAP)
            .radius(11.0)
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(Some(y as f32), None, None, Some(x as f32));

        let accent = palette.accent.as_rgba();
        for (index, entry) in entries.iter().enumerate() {
            if entry.item == ImeMenuItem::Separator {
                menu_col = menu_col.child(
                    E::column()
                        .name(format!("sep.{index}"))
                        .w_full()
                        .h(MENU_SEP_H)
                        .px(6.0)
                        .justify_content(LayoutJustify::CENTER)
                        .child(E::box_().w_full().h(1.0).bg(palette.hairline.as_rgba())),
                );
                continue;
            }
            let is_selected = selected_idx == Some(index);
            let ink = if is_selected || entry.active {
                accent
            } else {
                palette.text.as_rgba()
            };
            let dot_color = if entry.active { accent } else { [0, 0, 0, 0] };
            let mut row_el = E::row()
                .name(format!("row.{index}"))
                .w_full()
                .h(row_h)
                .px((9.0 * scale).round())
                .gap(8.0)
                .radius(7.0)
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    E::box_()
                        .size(5.0, 5.0)
                        .radius(2.5)
                        .bg(dot_color)
                        .flex_shrink(0.0),
                )
                .child(
                    E::label(
                        SceneLabel::new(entry.label.clone(), style)
                            .color(ink)
                            .align(TextAlign::Left)
                            .single_line()
                            .vertical_center(),
                    )
                    .flex_1()
                    .min_w(1.0)
                    .h(row_h),
                );
            if is_selected {
                row_el = row_el.bg([accent[0], accent[1], accent[2], 36]);
                if keyboard_focus {
                    row_el = row_el.border(theme.focus, 2.0);
                }
            }
            menu_col = menu_col.child(row_el);
        }

        let root = E::box_()
            .size(size.0 as f32, size.1 as f32)
            .relative()
            .semantics(aurora_scene::Semantics::new("menu", "ime-menu"))
            .child(menu_col);
        let laid_out = layout_to_scene(root, size.0, size.1, Some(self.ribbon_text.engine()));

        let mut row_rects = Vec::new();
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!("layout name=ime.menu x={x} y={y} w={w} h={h}");
        }
        for (index, entry) in entries.iter().enumerate() {
            if entry.item == ImeMenuItem::Separator {
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some()
                    && let Some(r) = laid_out.rect(&format!("sep.{index}"))
                {
                    eprintln!(
                        "layout name=ime.menu.sep.{index} x={} y={} w={} h={}",
                        r.left,
                        r.top,
                        r.width(),
                        r.height()
                    );
                }
                continue;
            }
            if let Some(r) = laid_out.rect(&format!("row.{index}")) {
                let reg = Region::new(r.left, r.top, r.width(), r.height());
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!(
                        "layout name=ime.menu.row.{index} x={} y={} w={} h={}",
                        r.left,
                        r.top,
                        r.width(),
                        r.height()
                    );
                }
                row_rects.push((index, reg));
            }
        }

        let opaque = self.settings.opaque_panels();
        let popup = self.ime_popup.as_mut().expect("IME popup exists");
        popup.row_rects = row_rects;
        if let Some(acrylic) = &popup.acrylic {
            acrylic.set_enabled(i32::from(!opaque));
        }
        dock::submit_scene(
            &popup.surface,
            &mut popup.pool,
            self.ribbon_text.engine(),
            &theme,
            &laid_out.root,
            size,
            1.0,
        )
    }

    pub(super) fn ime_menu_pointer(&mut self, event: &PointerEvent) {
        let Some(popup) = self.ime_popup.as_mut().filter(|p| !p.closing) else {
            return;
        };
        let (x, y) = event.position;
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let next = popup.hit_row(x, y);
                if popup.selected != next || popup.keyboard_focus {
                    popup.selected = next;
                    popup.keyboard_focus = false;
                    let _ = self.draw_ime_menu();
                }
            }
            PointerEventKind::Leave { .. } => {
                if popup.selected.is_some() && !popup.keyboard_focus {
                    popup.selected = None;
                    let _ = self.draw_ime_menu();
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(index) = popup.hit_row(x, y) {
                    let item = popup.entries[index].item.clone();
                    self.activate_ime_menu_item(item);
                } else {
                    self.close_ime_menu();
                }
            }
            PointerEventKind::Press { .. } => self.close_ime_menu(),
            _ => {}
        }
    }

    pub(super) fn ime_menu_key(&mut self, keysym: Keysym) -> bool {
        let Some(popup) = self.ime_popup.as_mut().filter(|p| !p.closing) else {
            return false;
        };
        match keysym {
            Keysym::Escape => {
                self.close_ime_menu();
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let target = popup
                    .selected
                    .or_else(|| popup.selectable_indices().first().copied());
                if let Some(idx) = target {
                    let item = popup.entries[idx].item.clone();
                    self.activate_ime_menu_item(item);
                } else {
                    self.close_ime_menu();
                }
            }
            Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                let selectable = popup.selectable_indices();
                if !selectable.is_empty() {
                    let reverse = matches!(keysym, Keysym::Up | Keysym::ISO_Left_Tab)
                        || (keysym == Keysym::Tab && self.modifiers.shift);
                    let pos = popup
                        .selected
                        .and_then(|cur| selectable.iter().position(|&i| i == cur));
                    let next_pos = match pos {
                        Some(p) if reverse => (p + selectable.len() - 1) % selectable.len(),
                        Some(p) => (p + 1) % selectable.len(),
                        None if reverse => selectable.len() - 1,
                        None => 0,
                    };
                    popup.selected = Some(selectable[next_pos]);
                    popup.keyboard_focus = true;
                    let _ = self.draw_ime_menu();
                }
            }
            Keysym::Home => {
                if let Some(&first) = popup.selectable_indices().first() {
                    popup.selected = Some(first);
                    popup.keyboard_focus = true;
                    let _ = self.draw_ime_menu();
                }
            }
            Keysym::End => {
                if let Some(&last) = popup.selectable_indices().last() {
                    popup.selected = Some(last);
                    popup.keyboard_focus = true;
                    let _ = self.draw_ime_menu();
                }
            }
            _ => {}
        }
        true
    }

    fn activate_ime_menu_item(&mut self, item: ImeMenuItem) {
        let lang = self.settings.language;
        match item {
            ImeMenuItem::SelectIm(im) => {
                fcitx_set_current_im(&im);
                self.ime_status.current_im = im.clone();
                self.ime_status.chinese_active = !is_english_im(&im);
                self.ime_status.lang_label = aurora_i18n::common::text(
                    lang,
                    if self.ime_status.chinese_active {
                        aurora_i18n::common::Key::ImeLangZh
                    } else {
                        aurora_i18n::common::Key::ImeLangEn
                    },
                );
                write_ime_status(&self.ime_status);
                eprintln!("ime menu: selected {im}");
            }
            ImeMenuItem::TogglePunct => {
                self.ime_status.punct_chinese = !self.ime_status.punct_chinese;
                fcitx_set_punctuation(self.ime_status.punct_chinese);
                write_ime_status(&self.ime_status);
                eprintln!(
                    "ime menu: punctuation chinese={}",
                    self.ime_status.punct_chinese
                );
            }
            ImeMenuItem::ToggleTrad => {
                self.ime_status.traditional = !self.ime_status.traditional;
                fcitx_set_traditional(self.ime_status.traditional);
                write_ime_status(&self.ime_status);
                eprintln!("ime menu: traditional={}", self.ime_status.traditional);
            }
            ImeMenuItem::OpenSettings => {
                self.open_settings(Some("input-method"));
            }
            ImeMenuItem::Separator => {}
        }
        self.close_ime_menu();
        self.dirty = true;
    }

    /// Refresh cached IME status from `$XDG_RUNTIME_DIR/aurora-ime-status.json`.
    /// Returns true if the visible ribbon state changed.
    pub(super) fn refresh_ime_status(&mut self) -> bool {
        let next = read_ime_status(self.settings.language);
        if next != self.ime_status {
            self.ime_status = next;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_ime_menu_hides_chinese_punctuation_and_script_toggles() {
        let methods = vec![
            "keyboard-us".to_string(),
            "rime".to_string(),
            "pinyin".to_string(),
        ];
        let mut status = ImeStatus::default_for(i18n::Language::ZhCn);
        let zh_entries = build_ime_menu_entries(methods.clone(), &status, i18n::Language::ZhCn);
        assert!(
            zh_entries
                .iter()
                .any(|e| e.item == ImeMenuItem::TogglePunct)
        );
        assert!(zh_entries.iter().any(|e| e.item == ImeMenuItem::ToggleTrad));
        assert_eq!(
            zh_entries
                .iter()
                .filter(|e| e.item == ImeMenuItem::Separator)
                .count(),
            2
        );

        status.current_im = "keyboard-us".to_string();
        status.chinese_active = false;
        let en_entries = build_ime_menu_entries(methods, &status, i18n::Language::ZhCn);
        assert!(
            !en_entries
                .iter()
                .any(|e| matches!(e.item, ImeMenuItem::TogglePunct | ImeMenuItem::ToggleTrad))
        );
        assert_eq!(
            en_entries
                .iter()
                .filter(|e| e.item == ImeMenuItem::Separator)
                .count(),
            1
        );
        assert_eq!(
            en_entries.last().map(|e| &e.item),
            Some(&ImeMenuItem::OpenSettings)
        );
        assert!(
            en_entries
                .iter()
                .any(|e| e.item == ImeMenuItem::SelectIm("keyboard-us".into()) && e.active)
        );
    }
}
