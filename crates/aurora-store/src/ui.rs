//! Native Store layout from Aurora Studio's `store-v2.html`. Coordinates are
//! client-relative: the compositor paints the 34 px titlebar and frame.

use super::*;
use aurora_text::{WEIGHT_MEDIUM, layout::Edges};
use library::Target;
use text::Key;

// store-v2.html `.sidebar`, `.toolbar`, `.page`, `.nav-item`, `.hero`,
// `.app-card`, `.list-row`, `.detail-head`, `.gallery` and the 900 px media query.
const SIDEBAR: f32 = 192.0;
const NARROW_SIDEBAR: f32 = 154.0;
const GUTTER: f32 = 32.0;
const NARROW_GUTTER: f32 = 20.0;
const PAGE_TOP: f32 = 24.0;
const HEADER: f32 = 80.0;
const DETAIL_HEADER: f32 = 58.0;
const NAV_HEIGHT: f32 = 42.0;
const NAV_PITCH: f32 = 47.0;
const HERO_HEIGHT: f32 = 228.0;
const CARD_HEIGHT: f32 = 72.0;
const ROW_HEIGHT: f32 = 66.0;
const LIST_GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 34.0;
const DETAIL_ICON: f32 = 76.0;
const GALLERY_WIDTH: f32 = 724.0;
const GALLERY_GAP: f32 = 12.0;
const SECTION: f32 = 20.0;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, y, w.max(0.0), h.max(0.0))
}
fn col(rgba: [u8; 4]) -> TextColor {
    TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3])
}
fn alpha(rgba: [u8; 4], opacity: u8) -> TextColor {
    TextColor::rgba(rgba[0], rgba[1], rgba[2], opacity)
}
fn palette_line(theme: Theme, strong: bool) -> TextColor {
    let opacity = match (theme.dark, strong) {
        (true, false) => 22,
        (true, true) => 36,
        (false, false) => 25,
        (false, true) => 49,
    };
    alpha(theme.text, opacity)
}
fn panel_fill(theme: Theme, hover: bool) -> TextColor {
    // `.app-card` and `.search` share the panel token of the Store prototype.
    col(match (theme.dark, hover) {
        (true, false) => [19, 29, 33, 255],
        (true, true) => [24, 37, 41, 255],
        (false, false) => [246, 249, 248, 255],
        (false, true) => [236, 244, 240, 255],
    })
}
fn readable_accent(theme: Theme) -> TextColor {
    let [r, g, b, _] = theme.accent;
    let surface = [theme.surface[0], theme.surface[1], theme.surface[2]];
    let target = if theme.dark { 255 } else { 0 };
    let mut rgb = [r, g, b];
    for _ in 0..16 {
        if aurora_common::theme::contrast_ratio(rgb, surface) >= 4.8 {
            break;
        }
        rgb = rgb.map(|value| ((u16::from(value) * 7 + target) / 8) as u8);
    }
    TextColor::rgb(rgb[0], rgb[1], rgb[2])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Explore,
    Installed,
    Updates,
    Queue,
}

impl Page {
    fn label(self) -> Key {
        match self {
            Self::Explore => Key::Explore,
            Self::Installed => Key::Installed,
            Self::Updates => Key::Updates,
            Self::Queue => Key::CategoryQueue,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Explore => "grid",
            Self::Installed => "download",
            Self::Updates => "refresh",
            Self::Queue => "clock",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection {
    id: String,
    target: Option<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Control {
    Page(Page),
    Category(&'static str),
    Scope(Option<Scope>),
    Search,
    Back,
    Detail(Selection),
    ClearSearch,
    Install(String),
    Remove(Selection),
    ConfirmRemove,
    CancelRemove,
    Cancel(String),
    Log(String),
    Open(store::InstalledApp),
    Update(Target),
    UpdateAll,
    Check,
    Shot(usize),
    CloseGallery,
    MoveShot(isize),
}

#[derive(Default)]
pub(super) struct State {
    page: Page,
    category: &'static str,
    scope: Option<Scope>,
    selection: Option<Selection>,
    removal: Option<Selection>,
    requested_remove: Option<String>,
    shot: Option<usize>,
    scroll: f32,
    back_scroll: f32,
    extent: f32,
    top: f32,
    controls: Vec<(Rect, Control)>,
    focus_controls: Vec<(Rect, Control)>,
    fixed_controls: usize,
    focus: Option<Control>,
    hover_fixture: Option<Control>,
    pointer: Option<(f64, f64)>,
    search: Rect,
    bootstrapped: bool,
    update_hook: bool,
    opened_updates: bool,
    pub(super) output_scale: f32,
    glyphs: HashMap<(&'static str, bool), Option<image::RgbaImage>>,
    route_transition: aurora_ui::widgets::motion::ViewTransition<String>,
    hovered_card_id: Option<String>,
    card_lifts: HashMap<String, f32>,
    smooth_progress: HashMap<usize, f32>,
    progress_slot: usize,
}

impl State {
    pub(super) fn exploring(&self) -> bool {
        self.page == Page::Explore
    }

    pub(super) fn from_args() -> Self {
        let mut args = env::args().skip(1);
        let first = args.next();
        if first.as_deref() == Some("--updates") {
            return Self {
                page: Page::Updates,
                opened_updates: true,
                ..Self::default()
            };
        }
        if first.as_deref() == Some("--remove-ref") {
            return Self {
                page: Page::Installed,
                requested_remove: args.next(),
                ..Self::default()
            };
        }
        Self::default()
    }

    pub fn search_changed(&mut self) {
        self.selection = None;
        self.shot = None;
        self.scroll = 0.0;
        self.focus = None;
    }
}

#[derive(Clone)]
struct Entry {
    app: StoreApp,
    installed: Option<store::InstalledApp>,
}

impl Entry {
    fn selection(&self) -> Selection {
        Selection {
            id: self.app.id.clone(),
            target: self.installed.as_ref().map(Target::from),
        }
    }

    fn target(&self) -> Option<Target> {
        self.installed.as_ref().map(Target::from)
    }

    fn name(&self) -> &str {
        self.app.name_in(i18n::language().code())
    }
    fn summary(&self) -> &str {
        self.app.summary_in(i18n::language().code())
    }
}

fn scope_name(scope: Scope) -> String {
    text::t(if scope == Scope::User {
        Key::CurrentAccount
    } else {
        Key::SystemWide
    })
}

fn matches_category(app: &StoreApp, category: &str) -> bool {
    category.is_empty()
        || app.categories.iter().any(|value| {
            let value = value.to_ascii_lowercase();
            match category {
                "Network" => matches!(value.as_str(), "network" | "internet"),
                "Graphics" => matches!(value.as_str(), "graphics" | "design" | "photography"),
                "Productivity" => matches!(
                    value.as_str(),
                    "productivity" | "office" | "utilities" | "utility" | "development"
                ),
                "Audio & Video" => matches!(
                    value.as_str(),
                    "audio & video"
                        | "audio and video"
                        | "audiovideo"
                        | "audio"
                        | "video"
                        | "music"
                ),
                _ => false,
            }
        })
}

fn list_height(count: usize, height: f32) -> f32 {
    count as f32 * (height + LIST_GAP) - LIST_GAP
}

fn contains(rect: Rect, (x, y): (f64, f64)) -> bool {
    aurora_ui::Region::from(rect).contains(x, y)
}

fn fill(canvas: &mut GpuPainter, r: Rect, color: TextColor) {
    canvas.fill_rect(
        r.x.round() as i32,
        r.y.round() as i32,
        r.width.round() as i32,
        r.height.round() as i32,
        color,
    );
}

fn box_at(
    canvas: &mut GpuPainter,
    r: Rect,
    radius: f32,
    color: TextColor,
    border: Option<TextColor>,
) {
    canvas.fill_rounded_rect(r.x, r.y, r.width, r.height, radius, color);
    if let Some(color) = border {
        canvas.stroke_rounded_rect(r.x, r.y, r.width, r.height, radius, color);
    }
}

pub(super) fn contain_image(canvas: &mut GpuPainter, image: &image::RgbaImage, r: Rect) {
    let w = r.width.round() as u32;
    let h = r.height.round() as u32;
    if w == 0 || h == 0 {
        return;
    }
    let (sw, sh) = image.dimensions();
    let scale = (w as f32 / sw as f32).min(h as f32 / sh as f32);
    let (dw, dh) = (
        ((sw as f32 * scale).round() as u32).max(1),
        ((sh as f32 * scale).round() as u32).max(1),
    );
    let x = (r.center_x() - dw as f32 * 0.5).round() as i32;
    let y = (r.center_y() - dh as f32 * 0.5).round() as i32;
    canvas.blend_rgba_scaled(image.as_raw(), (sw, sh), (x, y), (dw, dh));
}

impl App {
    // store-v2.html :root[data-text-size] uses shared scale for type and rows,
    // while the sidebar and page margins stay in logical pixels.
    fn px(&self, value: f32) -> f32 {
        value * self.text_size.factor()
    }

    fn store_style(&self, size: f32, height: f32, weight: TextWeight) -> TextStyle {
        TextStyle::new(self.px(size), self.px(height), "Inter").weight(weight)
    }

    pub(super) fn reset_text_scroll(&mut self) {
        self.ui.scroll = 0.0;
    }

    pub(super) fn show_running_queue(&mut self) {
        if self.queue_counts() != (0, 0) {
            self.ui.page = Page::Queue;
        }
    }

    fn bootstrap_store(&mut self) {
        if self.ui.bootstrapped || !self.hooks_applied {
            return;
        }
        self.ui.bootstrapped = true;
        if cfg!(debug_assertions) {
            self.ui.page = match env::var("AURORA_STORE_VIEW").as_deref() {
                Ok("installed") => Page::Installed,
                Ok("updates") => Page::Updates,
                Ok("queue") => Page::Queue,
                _ if self.category == "Queue" => Page::Queue,
                _ => self.ui.page,
            };
            let translate = |focus: &Focus| match focus {
                Focus::Row(index) => self.catalog()?.apps.get(*index).map(|app| {
                    Control::Detail(Selection {
                        id: app.id.clone(),
                        target: None,
                    })
                }),
                Focus::Category(category) => match category.as_str() {
                    "Graphics" => Some(Control::Category("Graphics")),
                    "Network" => Some(Control::Category("Network")),
                    "Productivity" => Some(Control::Category("Productivity")),
                    "Audio & Video" => Some(Control::Category("Audio & Video")),
                    _ => None,
                },
            };
            let hover = self.hover.as_ref().and_then(translate);
            let focus = self.focus.as_ref().and_then(translate);
            self.ui.hover_fixture = hover;
            self.ui.focus = focus;
        }
        self.ui.category = match self.category.as_str() {
            "Network" => "Network",
            "Graphics" => "Graphics",
            "Productivity" => "Productivity",
            "Audio & Video" => "Audio & Video",
            _ => "",
        };
        if self.ui.page != Page::Queue
            && let Ok(id) = env::var("AURORA_STORE_SELECT")
            && self
                .catalog()
                .is_some_and(|catalog| catalog.get(&id).is_some())
        {
            self.ui.selection = Some(Selection { id, target: None });
        }
    }

    pub(super) fn run_update_hook(&mut self) {
        if !cfg!(debug_assertions)
            || self.ui.update_hook
            || !self.library.loaded
            || self.library.checking()
            || self.library.updating()
        {
            return;
        }
        let Ok(value) = env::var("AURORA_STORE_UPDATE") else {
            return;
        };
        self.ui.update_hook = true;
        let targets = self
            .library
            .updates
            .iter()
            .filter(|target| {
                value == "all" || target.reference.split('/').nth(1) == Some(value.as_str())
            })
            .cloned()
            .collect();
        self.library.update(targets);
    }

    fn entry(&self, selection: &Selection) -> Option<Entry> {
        let installed = self.library.installed.iter().find(|app| {
            selection
                .target
                .as_ref()
                .map_or(app.id == selection.id, |target| {
                    *target == Target::from(*app)
                })
        });
        let source = self.catalogue_app(&selection.id).or_else(|| {
            self.jobs
                .iter()
                .map(|job| &job.app)
                .chain(self.queued.iter().map(|job| &job.app))
                .find(|app| app.id == selection.id)
                .or_else(|| self.failures.get(&selection.id).map(|failure| &failure.app))
        });
        if source.is_none() && installed.is_none() {
            return None;
        }
        let source = source.filter(|_| {
            !installed.is_some_and(|app| store::appimage_stem(&app.reference).is_some())
        });
        let app = source.cloned().unwrap_or_else(|| {
            let app = installed.expect("entry has an installed record");
            StoreApp {
                id: app.id.clone(),
                name: app.name.clone(),
                remote: Some(app.origin.clone()),
                ..StoreApp::default()
            }
        });
        Some(Entry {
            app,
            installed: installed.cloned(),
        })
    }

    fn installed_entries(&self, only_updates: bool) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .library
            .installed
            .iter()
            .filter(|app| {
                if only_updates {
                    self.library.updates.contains(&Target::from(*app))
                } else {
                    self.ui.scope.is_none_or(|scope| scope == app.scope)
                }
            })
            .filter_map(|app| {
                self.entry(&Selection {
                    id: app.id.clone(),
                    target: Some(Target::from(app)),
                })
            })
            .collect();
        let query = self.search.text().trim().to_lowercase();
        entries.retain(|entry| query.is_empty() || entry.app.search_haystack().contains(&query));
        entries.sort_by_cached_key(|entry| {
            (
                entry.name().to_lowercase(),
                entry.target().map(|target| target.reference),
            )
        });
        entries
    }

    fn target_version(&mut self, entry: &Entry) -> Option<String> {
        let installed = entry.installed.as_ref()?;
        let branch = installed.reference.rsplit('/').next()?;
        if branch != "stable" || installed.origin != entry.app.remote() {
            return None;
        }
        let version = entry
            .app
            .version
            .clone()
            .or_else(|| self.media.version(&entry.app))?;
        (version != installed.version).then_some(version)
    }

    fn glyph(&mut self, canvas: &mut GpuPainter, name: &'static str, r: Rect) {
        let dark = self.theme.dark;
        let glyph = self.ui.glyphs.entry((name, dark)).or_insert_with(|| {
            let mode = if dark { "dark" } else { "light" };
            let filename = format!("{name}-16.png");
            let theme_path = aurora_apps::icon_for_size(
                &format!("aurora-{mode}-{name}"),
                &aurora_apps::data_dirs(),
                16,
            );
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../resources/assets/icons/png/system")
                .join(mode)
                .join(filename);
            theme_path
                .into_iter()
                .chain([source])
                .find_map(|path| image::open(path).ok())
                .map(image::DynamicImage::into_rgba8)
        });
        if let Some(glyph) = glyph {
            contain_image(canvas, glyph, r);
        }
    }

    fn add_control(&mut self, r: Rect, action: Control) {
        if self.text_size != TextSize::Normal && r.width <= 0.0 {
            return;
        }
        self.ui.controls.push((r, action));
    }

    fn is_hovered(&self, r: Rect) -> bool {
        self.ui.pointer.is_some_and(|pointer| contains(r, pointer))
    }

    fn ring(&self, canvas: &mut GpuPainter, rect: Rect, action: &Control) {
        if self.keyboard_focused && self.ui.focus.as_ref() == Some(action) {
            let ink = readable_accent(self.theme);
            canvas.stroke_rounded_rect(rect.x, rect.y, rect.width, rect.height, 8.0, ink);
            canvas.stroke_rounded_rect(
                rect.x + 1.0,
                rect.y + 1.0,
                rect.width - 2.0,
                rect.height - 2.0,
                7.0,
                ink,
            );
        }
    }

    fn button_width(&mut self, label: &str) -> f32 {
        self.text
            .measure_styled(label, self.store_style(12.0, 18.0, WEIGHT_TITLE))
            .ceil()
            + 26.0
    }

    fn store_button(
        &mut self,
        canvas: &mut GpuPainter,
        r: Rect,
        label: &str,
        action: Option<Control>,
        primary: bool,
    ) {
        let color = if primary && action.is_some() {
            col(self.theme.accent)
        } else {
            panel_fill(self.theme, action.is_some() && self.is_hovered(r))
        };
        let ink = if action.is_none() {
            col(self.theme.text_2)
        } else if primary {
            // The Store `.button.primary` uses dark ink for all four fills.
            let dark = [4, 20, 13];
            let [r, g, b, _] = self.theme.accent;
            if aurora_common::theme::contrast_ratio(dark, [r, g, b]) >= 4.5 {
                TextColor::rgb(dark[0], dark[1], dark[2])
            } else {
                col(self.theme.on_accent)
            }
        } else {
            col(self.theme.text)
        };
        box_at(
            canvas,
            r,
            8.0,
            color,
            (!primary).then(|| palette_line(self.theme, true)),
        );
        let label_rect = if action == Some(Control::Check) {
            self.glyph(
                canvas,
                "refresh",
                rect(r.x + 12.0, r.center_y() - 8.0, 16.0, 16.0),
            );
            rect(r.x + 23.0, r.y, r.width - 23.0, r.height)
        } else {
            r
        };
        self.store_centered(
            canvas,
            label,
            label_rect,
            self.store_style(12.0, 18.0, WEIGHT_TITLE),
            ink,
        );
        if let Some(action) = action {
            self.ring(canvas, r, &action);
            self.add_control(r, action);
        }
    }

    fn store_line(
        &mut self,
        canvas: &mut GpuPainter,
        value: &str,
        r: Rect,
        style: TextStyle,
        color: TextColor,
    ) {
        if r.width <= 0.0 {
            return;
        }
        self.draw_line(
            canvas,
            value,
            r.x.round() as i32,
            r.y.round() as i32,
            r.width,
            style,
            color,
        );
    }

    fn store_centered(
        &mut self,
        canvas: &mut GpuPainter,
        value: &str,
        r: Rect,
        style: TextStyle,
        color: TextColor,
    ) {
        let width = (self.text.measure_styled(value, style).ceil() + 3.0).min(r.width);
        self.store_line(
            canvas,
            value,
            rect(
                r.center_x() - width / 2.0,
                r.center_y() - style.line_height / 2.0,
                width,
                r.height,
            ),
            style,
            color,
        );
    }

    fn frame_head(
        &mut self,
        canvas: &mut GpuPainter,
        ime: &aurora_ui::ime::TextInputSession,
        side: f32,
        gutter: f32,
        header: f32,
        detail: bool,
    ) {
        fill(
            canvas,
            rect(side, 0.0, self.width as f32 - side, header),
            col(self.theme.surface),
        );
        fill(
            canvas,
            rect(side, header - 1.0, self.width as f32 - side, 1.0),
            palette_line(self.theme, false),
        );
        let x = side + gutter;
        let end = self.width as f32 - gutter;
        let search_width = (end - x) * 0.55;
        let search_width = search_width.min(286.0);
        let search_height = self.px(38.0);
        let search = rect(
            end - search_width,
            (header - search_height) / 2.0,
            search_width,
            search_height,
        );
        self.ui.search = search;
        let query = self.search.text().trim();
        let (title, subtitle, placeholder) = match self.ui.page {
            Page::Explore => (
                text::t(if query.is_empty() {
                    Key::ExploreApps
                } else {
                    Key::SearchResults
                }),
                if self
                    .loaded
                    .as_ref()
                    .is_some_and(|loaded| loaded.error.is_some())
                    || self.loaded.is_none()
                {
                    self.catalogue_line()
                } else {
                    text::t(Key::BrowseFlathub).to_string()
                },
                Key::SearchApplications,
            ),
            Page::Installed => (
                text::t(Key::InstalledApps),
                text::one(Key::InstalledCount, self.library.installed.len()),
                Key::SearchInstalled,
            ),
            Page::Updates => (
                text::t(Key::AppUpdates),
                if self.library.runtime_count() > 0 {
                    let components = self.library.runtime_count();
                    text::two(
                        Key::FlatpakBreakdown,
                        self.library.updates.len() - components,
                        components,
                    )
                } else if self.library.updates.is_empty() {
                    text::t(Key::UpdatesEmptyBody).to_string()
                } else {
                    text::one(Key::UpdateCount, self.library.updates.len())
                },
                Key::SearchUpdates,
            ),
            Page::Queue => {
                let (active, waiting) = self.queue_counts();
                (
                    text::t(Key::CategoryQueue),
                    text::two(Key::QueueCounts, active, waiting),
                    Key::SearchApplications,
                )
            }
        };
        if detail {
            let label = format!("←  {}", text::t(self.ui.page.label()));
            let r = rect(
                x - 8.0,
                12.0,
                (search.x - x - 12.0).min(self.button_width(&label)),
                34.0,
            );
            if self.is_hovered(r) {
                box_at(canvas, r, 7.0, panel_fill(self.theme, true), None);
            }
            self.store_line(
                canvas,
                &label,
                rect(r.x + 8.0, r.y + 7.0, r.width - 16.0, 18.0),
                self.store_style(12.0, 18.0, WEIGHT_MEDIUM),
                col(self.theme.text_2),
            );
            self.ring(canvas, r, &Control::Back);
            self.add_control(r, Control::Back);
        } else {
            let width = search.x - x - 12.0;
            self.store_line(
                canvas,
                &title,
                rect(x, 12.0, width, 36.0),
                self.store_style(28.0, 36.0, WEIGHT_TITLE).tracking(-0.025),
                col(self.theme.text),
            );
            self.store_line(
                canvas,
                &subtitle,
                rect(x, 12.0 + self.px(37.0), width, self.px(18.0)),
                self.store_style(12.0, 18.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
        }
        box_at(
            canvas,
            search,
            8.0,
            panel_fill(self.theme, false),
            Some(if self.search_focused {
                readable_accent(self.theme)
            } else {
                palette_line(self.theme, false)
            }),
        );
        self.glyph(
            canvas,
            "search",
            rect(search.x + 10.0, search.center_y() - 8.0, 16.0, 16.0),
        );
        if self.text_size == TextSize::Normal {
            let hint = rect(search.right() - 49.0, search.y + 9.0, 40.0, 20.0);
            box_at(
                canvas,
                hint,
                4.0,
                panel_fill(self.theme, false),
                Some(palette_line(self.theme, true)),
            );
            self.store_centered(
                canvas,
                "Ctrl K",
                hint,
                self.store_style(10.0, 16.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
        }
        let reserve = if self.text_size == TextSize::Normal {
            91.0
        } else {
            47.0
        };
        let input = InputRect::new(
            (search.x + 35.0) as i32,
            search.y as i32,
            (search.width - reserve).max(1.0) as i32,
            search.height.round() as i32,
        );
        let font_size = self.px(12.0);
        let line_height = self.px(18.0);
        let style = InputStyle {
            font_size,
            line_height,
            family: "Inter",
            text: col(self.theme.text),
            placeholder: col(self.theme.text_2),
            background: TextColor::rgba(0, 0, 0, 0),
            border: TextColor::rgba(0, 0, 0, 0),
            accent: readable_accent(self.theme),
            radius: 0.0,
            padding: 0.0,
        };
        let (caret, _) = ime.draw_field_gpu(
            canvas,
            &self.text,
            &mut self.search,
            input,
            &style,
            self.search_focused,
            self.search_focused,
            &text::t(placeholder),
        );
        if self.search_focused {
            self.ime_cursor = Some((caret, input.y, input.height));
        }
        self.add_control(search, Control::Search);
    }

    fn sidebar(&mut self, canvas: &mut GpuPainter, side: f32) {
        fill(
            canvas,
            rect(0.0, 0.0, side, self.height as f32),
            col(if self.theme.dark {
                self.theme.sidebar
            } else {
                self.theme.titlebar
            }),
        );
        fill(
            canvas,
            rect(side - 1.0, 0.0, 1.0, self.height as f32),
            palette_line(self.theme, false),
        );
        let mut pages = vec![Page::Explore, Page::Installed, Page::Updates];
        let (running, waiting) = self.queue_counts();
        if running + waiting > 0 || self.ui.page == Page::Queue {
            pages.push(Page::Queue);
        }
        for (index, page) in pages.into_iter().enumerate() {
            let r = rect(
                12.0,
                PAGE_TOP + index as f32 * self.px(NAV_PITCH),
                side - 24.0,
                self.px(NAV_HEIGHT),
            );
            let active = page == self.ui.page;
            if active {
                box_at(
                    canvas,
                    r,
                    8.0,
                    alpha(self.theme.accent, 31),
                    Some(alpha(self.theme.accent, 54)),
                );
            } else if self.is_hovered(r) {
                box_at(canvas, r, 8.0, panel_fill(self.theme, true), None);
            }
            self.glyph(
                canvas,
                page.icon(),
                rect(r.x + 11.0, r.y + 13.0, 16.0, 16.0),
            );
            let count = match page {
                Page::Updates => self.library.updates.len(),
                Page::Queue => running + waiting,
                _ => 0,
            };
            let right = if count > 0 {
                let badge = rect(r.right() - 32.0, r.y + 12.0, 20.0, 18.0);
                box_at(canvas, badge, 6.0, alpha(self.theme.accent, 36), None);
                self.store_centered(
                    canvas,
                    &count.to_string(),
                    badge,
                    self.store_style(11.0, 14.0, WEIGHT_TITLE),
                    readable_accent(self.theme),
                );
                badge.x - 6.0
            } else {
                r.right() - 10.0
            };
            self.store_line(
                canvas,
                &text::t(page.label()),
                rect(r.x + 37.0, r.y + 12.0, right - r.x - 37.0, 18.0),
                self.store_style(
                    13.0,
                    18.0,
                    if active { WEIGHT_TITLE } else { WEIGHT_MEDIUM },
                ),
                if active {
                    readable_accent(self.theme)
                } else {
                    col(self.theme.text_2)
                },
            );
            let control = Control::Page(page);
            self.ring(canvas, r, &control);
            self.add_control(r, control);
        }
    }

    fn filters<S: AsRef<str>>(
        &mut self,
        canvas: &mut GpuPainter,
        area: Rect,
        choices: &[(S, Control, bool)],
        right: bool,
    ) -> f32 {
        let widths: Vec<_> = choices
            .iter()
            .map(|(label, _, _)| {
                self.text
                    .measure_styled(label.as_ref(), self.store_style(12.0, 18.0, WEIGHT_LABEL))
                    .ceil()
                    + 20.0
            })
            .collect();
        let mut x = if right {
            area.right() - widths.iter().sum::<f32>() - (widths.len() - 1) as f32 * 5.0
        } else {
            area.x
        };
        x = x.max(area.x);
        let mut y = area.y;
        let height = self.px(28.0);
        for ((label, action, selected), width) in choices.iter().zip(widths) {
            if self.text_size != TextSize::Normal && x > area.x && x + width > area.right() {
                x = area.x;
                y += height + 5.0;
            }
            let r = rect(x, y, width.min(area.right() - x), height);
            if r.width < 12.0 {
                break;
            }
            if *selected || self.is_hovered(r) || self.ui.hover_fixture.as_ref() == Some(action) {
                box_at(
                    canvas,
                    r,
                    8.0,
                    panel_fill(self.theme, !selected),
                    selected.then(|| palette_line(self.theme, false)),
                );
            }
            self.store_centered(
                canvas,
                label.as_ref(),
                r,
                self.store_style(12.0, 18.0, WEIGHT_LABEL),
                col(if *selected {
                    self.theme.text
                } else {
                    self.theme.text_2
                }),
            );
            self.ring(canvas, r, action);
            self.add_control(r, action.clone());
            x += width + 5.0;
        }
        y + height
    }

    fn hero(&mut self, canvas: &mut GpuPainter, r: Rect, entry: &Entry) {
        let backdrop = self.media.hero();
        if backdrop.is_some() {
            aurora_text::LayoutDump::from_env().rect("store.wallpaper", r);
        }
        // `.hero::before` composites the Studio wallpaper toward the figure.
        let base = TextColor::rgb(15, 39, 33);
        if let Some(image) = backdrop {
            canvas.with_rounded_clip(r, 12., |c| {
                c.blend_rgba_scaled(
                    image.as_raw(),
                    image.dimensions(),
                    (r.x.round() as i32, r.y.round() as i32),
                    (r.width.round() as u32, r.height.round() as u32),
                );
                c.fill_linear_gradient_css(
                    r,
                    0.,
                    1.,
                    [
                        (0., base),
                        (0.35, base),
                        (1., TextColor::rgba(15, 39, 33, 6)),
                    ],
                );
            });
        } else {
            canvas.fill_rounded_rect(r.x, r.y, r.width, r.height, 12., base);
        }
        canvas.stroke_rounded_rect(
            r.x,
            r.y,
            r.width,
            r.height,
            12.0,
            TextColor::rgba(138, 194, 181, 57),
        );
        let left = r.x + 26.0;
        let max = r.width * 0.49 - 26.0;
        let y = r.center_y() - self.px(70.0);
        let pale = TextColor::rgb(227, 244, 237);
        self.store_line(
            canvas,
            &text::t(Key::FeaturedApp),
            rect(left, y, max, 16.0),
            self.store_style(11.0, 16.0, WEIGHT_TITLE),
            TextColor::rgb(163, 221, 201),
        );
        self.store_line(
            canvas,
            entry.name(),
            rect(left, y + self.px(24.0), max, 38.0),
            self.store_style(34.0, 38.0, WEIGHT_TITLE).tracking(-0.035),
            pale,
        );
        self.store_line(
            canvas,
            entry.summary(),
            rect(left, y + self.px(68.0), max, 18.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            TextColor::rgb(199, 225, 216),
        );
        let label = text::t(Key::ViewDetails);
        let button = rect(
            left,
            y + self.px(102.0),
            self.button_width(&label),
            self.px(BUTTON_HEIGHT),
        );
        let action = Control::Detail(entry.selection());
        box_at(canvas, button, 8.0, pale, None);
        self.store_centered(
            canvas,
            &label,
            button,
            self.store_style(12.0, 18.0, WEIGHT_TITLE),
            TextColor::rgb(9, 37, 27),
        );
        self.ring(canvas, button, &action);
        self.add_control(button, action);
        let details = self.media.get(&entry.app.id);
        let figure_width = (r.width * 0.48 - 24.0).min(342.0);
        let figure = rect(
            r.right() - r.width * 0.24 - 12.0 - figure_width / 2.0,
            r.y + 22.0,
            figure_width,
            r.height - 23.0,
        );
        if let Some(shot) = details.shots.first() {
            box_at(
                canvas,
                figure,
                8.0,
                TextColor::rgb(21, 25, 28),
                Some(TextColor::rgba(255, 255, 255, 55)),
            );
            contain_image(canvas, &shot.image, figure.inset(Edges::all(8.0)));
        } else {
            let size = 128.0_f32.min(figure.width);
            self.draw_app_icon(
                canvas,
                &entry.app,
                entry.name(),
                rect(
                    figure.center_x() - size / 2.0,
                    r.center_y() - size / 2.0,
                    size,
                    size,
                ),
            );
        }
    }

    fn app_copy(
        &mut self,
        canvas: &mut GpuPainter,
        r: Rect,
        entry: &Entry,
        subtitle: &str,
        limit: f32,
        update: bool,
    ) {
        self.draw_app_icon(
            canvas,
            &entry.app,
            entry.name(),
            rect(r.x + 12.0, r.center_y() - 21.0, 42.0, 42.0),
        );
        let x = r.x + 66.0;
        self.store_line(
            canvas,
            entry.name(),
            rect(x, r.center_y() - self.px(17.0), limit - x, 19.0),
            self.store_style(13.0, 19.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        self.store_line(
            canvas,
            subtitle,
            rect(x, r.center_y() + self.px(2.0), limit - x, 16.0),
            self.store_style(if update { 12.0 } else { 11.0 }, 16.0, WEIGHT_BODY),
            col(self.theme.text_2),
        );
    }

    fn quiet(
        &mut self,
        canvas: &mut GpuPainter,
        r: Rect,
        title: Key,
        note: Key,
        glyph: &'static str,
        button: Option<(Key, Control)>,
    ) {
        box_at(
            canvas,
            r,
            10.0,
            panel_fill(self.theme, false),
            Some(palette_line(self.theme, false)),
        );
        let center = r.center_y() - if button.is_some() { 18.0 } else { 0.0 };
        self.glyph(
            canvas,
            glyph,
            rect(r.center_x() - 12.0, center - 39.0, 24.0, 24.0),
        );
        self.store_centered(
            canvas,
            &text::t(title),
            rect(r.x + 20.0, center - 8.0, r.width - 40.0, 24.0),
            self.store_style(16.0, 24.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        self.store_centered(
            canvas,
            &text::t(note),
            rect(r.x + 20.0, center + 22.0, r.width - 40.0, 18.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            col(self.theme.text_2),
        );
        if let Some((label, action)) = button {
            let w = self.button_width(&text::t(label));
            self.store_button(
                canvas,
                rect(
                    r.center_x() - w / 2.0,
                    center + 48.0,
                    w,
                    self.px(BUTTON_HEIGHT),
                ),
                &text::t(label),
                Some(action),
                true,
            );
        }
    }

    fn discover_view(
        &mut self,
        canvas: &mut GpuPainter,
        body: Rect,
        dump: &mut Vec<String>,
    ) -> f32 {
        let query = self.search.text().trim().to_lowercase();
        let browsing = query.is_empty();
        let mut y = body.y;
        let mut ranked = self
            .catalog()
            .map(|catalog| {
                let mut entries = catalog.featured_apps();
                entries.extend(
                    catalog
                        .apps
                        .iter()
                        .filter(|app| !catalog.featured.contains(&app.id)),
                );
                entries
                    .into_iter()
                    .filter(|app| {
                        if browsing {
                            matches_category(app, self.ui.category)
                        } else {
                            app.search_haystack().contains(&query)
                        }
                    })
                    .map(|app| Entry {
                        app: app.clone(),
                        installed: None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !browsing && self.flathub_search.query == self.search.text().trim() {
            for app in &self.flathub_search.results {
                if !ranked.iter().any(|entry| entry.app.id == app.id) {
                    ranked.push(Entry {
                        app: app.clone(),
                        installed: None,
                    });
                }
            }
        }
        if self.show_skeleton() {
            self.draw_skeleton(canvas, body.y as i32, body.width as i32);
            dump.push("state=loading".into());
            return y + 235.0;
        }
        if browsing
            && self.ui.category.is_empty()
            && let Some(featured) = ranked.first()
        {
            self.media.request(&featured.app);
            let hero = rect(
                body.x,
                y,
                body.width,
                if self.width <= 900 {
                    self.px(190.0)
                } else {
                    self.px(HERO_HEIGHT)
                },
            );
            self.hero(canvas, hero, featured);
            dump.push(format!("hero={}x{}", hero.width, hero.height));
            y = hero.bottom() + SECTION;
        }
        let filters = [
            ("", Key::CategoryAll),
            ("Network", Key::CategoryNetwork),
            ("Graphics", Key::CategoryGraphics),
            ("Productivity", Key::CategoryProductivity),
            ("Audio & Video", Key::CategoryAudioVideo),
        ];
        let choices: Vec<_> = filters
            .into_iter()
            .map(|(id, key)| (text::t(key), Control::Category(id), id == self.ui.category))
            .collect();
        let filter_w: f32 = choices
            .iter()
            .map(|(label, _, _)| self.button_width(label) - 1.0)
            .sum();
        let stacked = browsing && filter_w + self.px(160.0) > body.width;
        self.store_line(
            canvas,
            &text::t(Key::BrowseApps),
            rect(
                body.x,
                y + 2.0,
                if stacked || !browsing {
                    body.width
                } else {
                    body.width - filter_w
                },
                24.0,
            ),
            self.store_style(16.0, 24.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        if browsing {
            if stacked {
                y += self.px(29.0);
            }
            let bottom = self.filters(
                canvas,
                rect(body.x, y, body.width, 28.0),
                &choices,
                !stacked,
            );
            y = bottom - self.px(28.0);
        }
        y += self.px(38.0);
        if ranked.is_empty() {
            let title = if self.loaded.is_none() {
                Key::CatalogueCouldNotLoad
            } else {
                Key::NoSearchResultsTitle
            };
            self.quiet(
                canvas,
                rect(body.x, y, body.width, 235.0),
                title,
                Key::NoSearchBody,
                "search",
                Some((Key::BrowseCategories, Control::ClearSearch)),
            );
            dump.push("state=empty".into());
            return y + 235.0;
        }
        let columns = if self.text_size != TextSize::Normal && self.width <= 900 {
            1
        } else {
            2
        };
        let width = (body.width - (columns - 1) as f32 * LIST_GAP) / columns as f32;
        let card_h = self.px(CARD_HEIGHT);
        let mut visible = 0;
        for (i, entry) in ranked.iter().enumerate() {
            let r = rect(
                body.x + (i % columns) as f32 * (width + LIST_GAP),
                y + (i / columns) as f32 * (card_h + LIST_GAP),
                width,
                card_h,
            );
            if r.bottom() <= self.ui.top || r.y >= self.height as f32 {
                if self.text_size != TextSize::Normal {
                    self.add_control(r, Control::Detail(entry.selection()));
                }
                continue;
            }
            visible += 1;
            let action = Control::Detail(entry.selection());
            let hovered = self.is_hovered(r) || self.ui.hover_fixture.as_ref() == Some(&action);
            if hovered {
                self.ui.hovered_card_id = Some(entry.app.id.clone());
            }
            let lift = self
                .ui
                .card_lifts
                .get(&entry.app.id)
                .copied()
                .unwrap_or(0.0);
            let draw_r = if lift.abs() > 0.01 {
                rect(r.x, r.y - 2.5 * lift, r.width, r.height)
            } else {
                r
            };
            box_at(
                canvas,
                draw_r,
                10.0,
                panel_fill(self.theme, hovered),
                Some(if lift > 0.15 {
                    alpha(self.theme.accent, (64.0 * lift).round() as u8)
                } else {
                    palette_line(self.theme, false)
                }),
            );
            self.app_copy(
                canvas,
                draw_r,
                entry,
                entry.summary(),
                draw_r.right() - 36.0,
                false,
            );
            self.glyph(
                canvas,
                "arrow-right",
                rect(draw_r.right() - 24.0, draw_r.center_y() - 6.5, 13.0, 13.0),
            );
            self.ring(canvas, r, &action);
            self.add_control(r, action);
        }
        let source = match self.loaded.as_ref().map(|loaded| loaded.source) {
            Some(Source::Network) => "network",
            Some(Source::Cache { .. }) => "cache",
            Some(Source::Builtin) => "builtin",
            None => "none",
        };
        let rows = ranked.len().div_ceil(columns);
        dump.push(format!("state=grid grid_y={} card_h={card_h} columns={columns} rows={rows} visible={visible} apps={} source={source}", y+self.ui.scroll, ranked.len()));
        y + list_height(rows, card_h)
    }

    fn progress(&mut self, canvas: &mut GpuPainter, r: Rect, progress: Option<u8>) {
        let slot = self.ui.progress_slot;
        self.ui.progress_slot += 1;
        let bar = rect(r.x, r.center_y() - 2.0, 84.0, 4.0);
        box_at(canvas, bar, 2.0, palette_line(self.theme, true), None);
        let target_frac = progress.map_or(0.28, |percent| percent as f32 / 100.0);
        let smooth_frac = self
            .ui
            .smooth_progress
            .get(&slot)
            .copied()
            .unwrap_or(target_frac)
            .clamp(0.0, 1.0);
        self.ui.smooth_progress.insert(slot, target_frac);
        let width = bar.width * smooth_frac;
        if width > 0.0 {
            box_at(
                canvas,
                rect(bar.x, bar.y, width, bar.height),
                2.0,
                col(self.theme.accent),
                None,
            );
        }
        if let Some(percent) = progress {
            self.store_line(
                canvas,
                &format!("{percent}%"),
                rect(bar.right() + 8.0, r.center_y() - 8.0, r.width - 92.0, 16.0),
                self.store_style(11.0, 16.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
        }
    }

    fn notice(&mut self, canvas: &mut GpuPainter, r: Rect, message: &str, error: bool) {
        let color = if error {
            self.theme.danger
        } else {
            self.theme.accent
        };
        box_at(canvas, r, 8.0, panel_fill(self.theme, false), None);
        if error {
            box_at(canvas, r, 8.0, alpha(color, 18), Some(alpha(color, 102)));
        }
        self.glyph(
            canvas,
            if error { "info" } else { "check" },
            rect(r.x + 12.0, r.center_y() - 8.0, 16.0, 16.0),
        );
        self.store_line(
            canvas,
            message,
            rect(r.x + 38.0, r.center_y() - 9.0, r.width - 50.0, 18.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            col(if error {
                self.theme.danger
            } else {
                self.theme.text
            }),
        );
    }

    fn inventory_view(
        &mut self,
        canvas: &mut GpuPainter,
        body: Rect,
        updates: bool,
        dump: &mut Vec<String>,
    ) -> f32 {
        let mut y = body.y;
        let mut entries = self.installed_entries(updates);
        let query = self.search.text().trim().to_lowercase();
        let components: Vec<_> = self
            .library
            .updates
            .iter()
            .filter(|t| updates && t.runtime() && t.reference.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let active = self.library.updating() || !self.jobs.is_empty() || !self.queued.is_empty();
        let checking = self.library.checking();
        if updates {
            let mut right = body.right();
            if !self.library.updates.is_empty() {
                let label = text::t(Key::UpdateAll);
                let w = self.button_width(&label);
                self.store_button(
                    canvas,
                    rect(right - w, y, w, self.px(BUTTON_HEIGHT)),
                    &label,
                    (!active && !checking).then_some(Control::UpdateAll),
                    true,
                );
                right -= w + 8.0;
            }
            let label = text::t(if checking {
                Key::Checking
            } else {
                Key::CheckUpdates
            });
            let w = self.button_width(&label) + if !active && !checking { 23.0 } else { 0.0 };
            self.store_button(
                canvas,
                rect(right - w, y, w, self.px(BUTTON_HEIGHT)),
                &label,
                (!active && !checking).then_some(Control::Check),
                false,
            );
            y += self.px(BUTTON_HEIGHT) + 12.0;
            let message = self
                .library
                .check_error
                .as_ref()
                .map(|error| text::one(Key::CheckFailed, error))
                .or_else(|| {
                    entries.iter().find_map(|entry| {
                        let failure = self.library.failures.get(&entry.target()?)?;
                        Some(text::two(Key::UpdateFailed, entry.name(), failure))
                    })
                });
            let message = message.or_else(|| {
                components.iter().find_map(|target| {
                    let reason = self.library.failures.get(target)?;
                    Some(text::two(
                        Key::UpdateFailed,
                        target.reference.split('/').nth(1)?,
                        reason,
                    ))
                })
            });
            if let Some(message) = message {
                self.notice(canvas, rect(body.x, y, body.width, 40.0), &message, true);
                y += 52.0;
            } else if self.library.checked {
                self.notice(
                    canvas,
                    rect(body.x, y, body.width, 40.0),
                    &text::t(Key::Checked),
                    false,
                );
                y += 52.0;
            }
        } else if !self.library.installed.is_empty() {
            let choices = [
                (None, Key::CategoryAll),
                (Some(Scope::User), Key::CurrentAccount),
                (Some(Scope::System), Key::SystemWide),
            ];
            let choices: Vec<_> = choices
                .into_iter()
                .map(|(scope, key)| (text::t(key), Control::Scope(scope), scope == self.ui.scope))
                .collect();
            self.filters(canvas, rect(body.x, y, body.width, 28.0), &choices, false);
            y += 40.0;
        }
        dump.push(format!(
            "state={} list_y={} row_h={} rows={} pending={} active={} failed={}",
            if updates { "updates" } else { "installed" },
            y + self.ui.scroll,
            self.px(ROW_HEIGHT),
            entries.len(),
            self.library.updates.len(),
            self.library.active.len(),
            self.library.failures.len()
        ));
        if entries.is_empty() && components.is_empty() {
            let (title, note, glyph, button) = if !self.library.loaded || checking {
                (
                    Key::CatalogueLoading,
                    Key::CatalogueLoadingNote,
                    "clock",
                    None,
                )
            } else if updates && self.library.updates.is_empty() {
                if self.library.check_error.is_some() {
                    return y;
                }
                (Key::AllCurrent, Key::UpdatesEmptyBody, "check", None)
            } else if !updates && self.library.installed.is_empty() {
                (
                    Key::NoInstalled,
                    Key::NoInstalledBody,
                    "download",
                    Some((Key::ExploreApps, Control::Page(Page::Explore))),
                )
            } else {
                (
                    Key::NoSearchResultsTitle,
                    Key::NoSearchBody,
                    "search",
                    Some((Key::BrowseCategories, Control::ClearSearch)),
                )
            };
            self.quiet(
                canvas,
                rect(body.x, y, body.width, 235.0),
                title,
                note,
                glyph,
                button,
            );
            return y + 235.0;
        }
        let count = entries.len();
        for (i, entry) in entries.drain(..).enumerate() {
            let r = rect(
                body.x,
                y + i as f32 * (self.px(ROW_HEIGHT) + LIST_GAP),
                body.width,
                self.px(ROW_HEIGHT),
            );
            let outside = r.bottom() <= self.ui.top || r.y >= self.height as f32;
            if outside && self.text_size == TextSize::Normal {
                continue;
            }
            let installed = entry.installed.as_ref().expect("inventory row");
            let target = Target::from(installed);
            let pending = self.library.updates.contains(&target);
            let running = self.library.active.get(&target).copied();
            let failed = self.library.failures.contains_key(&target);
            let button_key = if !updates {
                Key::Open
            } else if running.is_some() {
                Key::Updating
            } else if failed {
                Key::Retry
            } else {
                Key::Update
            };
            let btn_width = self.button_width(&text::t(button_key));
            let btn = rect(
                r.right() - 12.0 - btn_width,
                r.center_y() - self.px(BUTTON_HEIGHT) / 2.0,
                btn_width,
                self.px(BUTTON_HEIGHT),
            );
            let action = if !updates {
                Some(Control::Open(installed.clone()))
            } else {
                (!checking && !active).then_some(Control::Update(target.clone()))
            };
            if outside {
                if let Some(action) = action {
                    self.add_control(btn, action);
                }
                let mut right = btn.x;
                if !updates && store::can_remove(installed) {
                    let width = self.button_width(&text::t(Key::Remove));
                    right -= width + 12.0;
                    if !self.jobs.iter().any(|job| job.id == entry.app.id)
                        && !self.queued.iter().any(|job| job.app.id == entry.app.id)
                    {
                        self.add_control(
                            rect(right, btn.y, width, btn.height),
                            Control::Remove(entry.selection()),
                        );
                    }
                }
                self.add_control(
                    rect(r.x, r.y, right - r.x, r.height),
                    Control::Detail(entry.selection()),
                );
                continue;
            }
            box_at(
                canvas,
                r,
                10.0,
                panel_fill(self.theme, self.is_hovered(r)),
                Some(palette_line(self.theme, false)),
            );
            self.store_button(canvas, btn, &text::t(button_key), action, false);
            let mut action_left = btn.x;
            if !updates && store::can_remove(installed) {
                let label = text::t(Key::Remove);
                let width = self.button_width(&label);
                action_left -= width + 12.0;
                self.store_button(
                    canvas,
                    rect(action_left, btn.y, width, self.px(BUTTON_HEIGHT)),
                    &label,
                    (!self.jobs.iter().any(|job| job.id == entry.app.id)
                        && !self.queued.iter().any(|job| job.app.id == entry.app.id))
                    .then(|| Control::Remove(entry.selection())),
                    false,
                );
                dump.push(format!("removable={}", target.reference));
            }
            let mut limit = action_left - 10.0;
            let summary = if updates {
                let version = self.target_version(&entry);
                let versions = version.as_ref().map_or_else(
                    || installed.version.clone(),
                    |version| format!("{} → {version}", installed.version),
                );
                if versions.is_empty() {
                    scope_name(installed.scope).to_string()
                } else {
                    format!("{versions} · {}", scope_name(installed.scope))
                }
            } else {
                if pending {
                    let label = text::t(Key::UpdateAvailable);
                    let w = self.button_width(&label) - 12.0;
                    self.store_line(
                        canvas,
                        &label,
                        rect(limit - w, r.center_y() - 9.0, w, 18.0),
                        self.store_style(11.0, 18.0, WEIGHT_TITLE),
                        readable_accent(self.theme),
                    );
                    limit -= w + 10.0;
                }
                if !installed.version.is_empty() {
                    let w = self
                        .text
                        .measure_styled(
                            &installed.version,
                            self.store_style(11.0, 16.0, WEIGHT_BODY),
                        )
                        .ceil()
                        + 4.0;
                    self.store_line(
                        canvas,
                        &installed.version,
                        rect(limit - w, r.center_y() - 8.0, w, 16.0),
                        self.store_style(11.0, 16.0, WEIGHT_BODY),
                        col(self.theme.text_2),
                    );
                    limit -= w + 10.0;
                }
                if installed.origin.is_empty() {
                    scope_name(installed.scope).to_string()
                } else {
                    format!(
                        "{} · {}",
                        remote_label(&installed.origin),
                        scope_name(installed.scope)
                    )
                }
            };
            if let Some(progress) = running {
                limit -= 120.0;
                self.progress(canvas, rect(limit, r.y, 120.0, r.height), progress);
                dump.push(format!(
                    "ref={} percent={}",
                    target.reference,
                    progress.map_or_else(|| "none".into(), |n| n.to_string())
                ));
            }
            self.app_copy(canvas, r, &entry, &summary, limit, updates);
            let hit = rect(r.x, r.y, action_left - r.x - 4.0, r.height);
            let detail = Control::Detail(entry.selection());
            self.ring(canvas, hit, &detail);
            self.add_control(hit, detail);
        }
        if count > 0 {
            y += list_height(count, self.px(ROW_HEIGHT));
        }
        if !components.is_empty() {
            if count > 0 {
                y += 2.0 * LIST_GAP;
            }
            dump.push(format!("runtime_rows={}", components.len()));
            y += self.runtime_group(
                canvas,
                rect(body.x, y, body.width, body.height),
                &components,
                !active && !checking,
            );
        }
        y
    }

    // store-v2.html .runtime-title, .runtime-row and .row-controls. Components
    // are not launchable apps. Only the explicit transaction button is a hit.
    fn runtime_group(
        &mut self,
        canvas: &mut GpuPainter,
        area: Rect,
        targets: &[Target],
        enabled: bool,
    ) -> f32 {
        use aurora_ui::flex::{Element, LayoutAlignItems, layout_at_scale};
        let mut group = Element::column()
            .w_full()
            .gap(LIST_GAP)
            .child(Element::box_().name("heading").h(self.px(20.0)).w_full());
        let mut rows = Vec::new();
        for (i, target) in targets.iter().enumerate() {
            let running = self.library.active.get(target).copied();
            let key = if running.is_some() {
                Key::Updating
            } else if self.library.failures.contains_key(target) {
                Key::Retry
            } else {
                Key::Update
            };
            let label = text::t(key);
            let row = Element::row()
                .name(format!("row{i}"))
                .w_full()
                .h(self.px(ROW_HEIGHT))
                .align_items(LayoutAlignItems::CENTER)
                .padding(0.0, 13.0, 0.0, 17.0)
                .gap(12.0)
                .child(
                    Element::column()
                        .flex_1()
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            Element::box_()
                                .name(format!("name{i}"))
                                .w_full()
                                .h(self.px(18.0)),
                        )
                        .child(
                            Element::box_()
                                .name(format!("scope{i}"))
                                .w_full()
                                .h(self.px(16.0)),
                        ),
                )
                .maybe_child(running.map(|_| {
                    Element::box_()
                        .name(format!("progress{i}"))
                        .size(120.0, self.px(ROW_HEIGHT))
                }))
                .child(
                    Element::box_()
                        .name(format!("update{i}"))
                        .flex_shrink(0.0)
                        .size(self.button_width(&label), self.px(BUTTON_HEIGHT)),
                );
            group = group.child(row);
            rows.push((target, label, running));
        }
        let layout = layout_at_scale(
            group,
            area.width as i32,
            0,
            Some(&self.text),
            &mut canvas.ids,
            self.ui.output_scale.max(1.0),
        );
        let at = |name: &str| {
            let r = layout.rect(name).expect("runtime group control");
            rect(
                area.x + r.left as f32,
                area.y + r.top as f32,
                r.width() as f32,
                r.height() as f32,
            )
        };
        self.store_line(
            canvas,
            &text::t(Key::RuntimeGroup),
            at("heading"),
            self.store_style(13.0, 20.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        for (i, (target, label, running)) in rows.into_iter().enumerate() {
            let r = at(&format!("row{i}"));
            let btn = at(&format!("update{i}"));
            let action = enabled.then(|| Control::Update(target.clone()));
            if r.bottom() <= self.ui.top || r.y >= self.height as f32 {
                if let Some(action) = action {
                    self.add_control(btn, action);
                }
                continue;
            }
            box_at(
                canvas,
                r,
                10.0,
                panel_fill(self.theme, false),
                Some(palette_line(self.theme, false)),
            );
            let mut parts = target.reference.split('/');
            let name = parts.nth(1).unwrap_or_default();
            let branch = parts.nth(1).unwrap_or_default();
            self.store_line(
                canvas,
                name,
                at(&format!("name{i}")),
                self.store_style(13.0, 18.0, WEIGHT_TITLE),
                col(self.theme.text),
            );
            self.store_line(
                canvas,
                &format!("{branch} · {}", scope_name(target.scope)),
                at(&format!("scope{i}")),
                self.store_style(11.0, 16.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
            if let Some(value) = running {
                self.progress(canvas, at(&format!("progress{i}")), value);
            }
            self.store_button(canvas, btn, &label, action, false);
        }
        layout.content_size.1 as f32
    }

    fn queue_counts(&self) -> (usize, usize) {
        (self.jobs.len(), self.queued.len())
    }

    fn queue_view(&mut self, canvas: &mut GpuPainter, body: Rect, dump: &mut Vec<String>) -> f32 {
        let (active, waiting) = self.queue_counts();
        let query = self.search.text().trim().to_lowercase();
        let rows: Vec<_> = self
            .jobs
            .iter()
            .map(|job| {
                (
                    job.app.clone(),
                    self.job_progress_label(job),
                    (job.kind == JobKind::Install).then_some(job.percent),
                    job.cancelling,
                )
            })
            .chain(self.queued.iter().map(|job| {
                (
                    job.app.clone(),
                    job.kind.queued_label().to_string(),
                    None,
                    false,
                )
            }))
            .filter(|(app, ..)| query.is_empty() || app.search_haystack().contains(&query))
            .collect();
        dump.push(format!(
            "state=queue active={active} waiting={waiting} rows={} list_y={} row_h={}",
            rows.len(),
            body.y + self.ui.scroll,
            self.px(ROW_HEIGHT),
        ));
        if rows.is_empty() {
            let (title, note, icon, button) = if active + waiting == 0 {
                (
                    Key::QueueEmpty,
                    Key::BrowseFlathub,
                    "clock",
                    Some((Key::ExploreApps, Control::Page(Page::Explore))),
                )
            } else {
                (
                    Key::NoSearchResultsTitle,
                    Key::NoSearchBody,
                    "search",
                    Some((Key::BrowseCategories, Control::ClearSearch)),
                )
            };
            self.quiet(
                canvas,
                rect(body.x, body.y, body.width, 235.0),
                title,
                note,
                icon,
                button,
            );
            return body.y + 235.0;
        }

        // desktop-followup.html `.store-list` and `.store-row` share the
        // inventory's 8 px gap and 66 px row, including removal jobs.
        let count = rows.len();
        for (index, (app, status, progress, cancelling)) in rows.into_iter().enumerate() {
            let r = rect(
                body.x,
                body.y + index as f32 * (self.px(ROW_HEIGHT) + LIST_GAP),
                body.width,
                self.px(ROW_HEIGHT),
            );
            let outside = r.bottom() <= self.ui.top || r.y >= self.height as f32;
            if outside && self.text_size == TextSize::Normal {
                continue;
            }
            box_at(
                canvas,
                r,
                10.0,
                panel_fill(self.theme, self.is_hovered(r)),
                Some(palette_line(self.theme, false)),
            );
            let label = text::t(if cancelling {
                Key::Cancelling
            } else {
                Key::Cancel
            });
            let width = self.button_width(&label);
            let btn = rect(
                r.right() - 12.0 - width,
                r.center_y() - self.px(BUTTON_HEIGHT) / 2.0,
                width,
                self.px(BUTTON_HEIGHT),
            );
            if outside {
                if !cancelling {
                    self.add_control(btn, Control::Cancel(app.id.clone()));
                }
                self.add_control(
                    rect(r.x, r.y, btn.x - r.x, r.height),
                    Control::Detail(
                        Entry {
                            app,
                            installed: None,
                        }
                        .selection(),
                    ),
                );
                continue;
            }
            self.store_button(
                canvas,
                btn,
                &label,
                (!cancelling).then(|| Control::Cancel(app.id.clone())),
                false,
            );
            let mut limit = btn.x - 10.0;
            if let Some(progress) = progress {
                limit -= 120.0;
                self.progress(canvas, rect(limit, r.y, 120.0, r.height), progress);
                limit -= 10.0;
            }
            let entry = Entry {
                app,
                installed: None,
            };
            self.app_copy(canvas, r, &entry, &status, limit, true);
            let row = rect(r.x, r.y, limit - r.x, r.height);
            let detail = Control::Detail(entry.selection());
            self.ring(canvas, row, &detail);
            self.add_control(row, detail);
        }
        body.y + list_height(count, self.px(ROW_HEIGHT))
    }

    fn detail_view(
        &mut self,
        canvas: &mut GpuPainter,
        body: Rect,
        entry: &Entry,
        dump: &mut Vec<String>,
    ) -> f32 {
        self.media.request(&entry.app);
        let details = self.media.get(&entry.app.id);
        let icon = rect(body.x, body.y, DETAIL_ICON, DETAIL_ICON);
        self.draw_app_icon(canvas, &entry.app, entry.name(), icon);
        let x = icon.right() + 16.0;
        let active = self
            .jobs
            .iter()
            .find(|job| job.id == entry.app.id)
            .map(|job| (job.percent, self.job_progress_label(job), job.cancelling));
        let queued = self
            .queued
            .iter()
            .find(|job| job.app.id == entry.app.id)
            .map(|job| job.kind);
        let target = entry.target();
        let update_active = target
            .as_ref()
            .and_then(|target| self.library.active.get(target))
            .copied();
        let pending = target
            .as_ref()
            .is_some_and(|target| self.library.updates.contains(target));
        let failure = target
            .as_ref()
            .and_then(|target| self.library.failures.get(target))
            .cloned();
        let install_failure = self
            .failures
            .get(&entry.app.id)
            .map(|failure| failure.line.clone());
        let mut buttons = Vec::new();
        if active.is_some() || queued.is_some() {
            buttons.push((
                Key::Cancel,
                Some(Control::Cancel(entry.app.id.clone())),
                false,
            ));
        } else if let Some(installed) = &entry.installed {
            if pending {
                buttons.push((Key::Open, Some(Control::Open(installed.clone())), false));
                let action = (!self.library.checking()
                    && !self.library.updating()
                    && self.jobs.is_empty()
                    && self.queued.is_empty())
                .then(|| Control::Update(Target::from(installed)));
                buttons.push((
                    if update_active.is_some() {
                        Key::Updating
                    } else if failure.is_some() {
                        Key::Retry
                    } else {
                        Key::Update
                    },
                    action,
                    true,
                ));
            } else {
                if installed.scope == Scope::User {
                    buttons.push((
                        Key::Remove,
                        self.library
                            .active
                            .is_empty()
                            .then(|| Control::Remove(entry.selection())),
                        false,
                    ));
                }
                buttons.push((Key::Open, Some(Control::Open(installed.clone())), true));
            }
        } else if install_failure.is_some() {
            buttons.push((
                Key::ViewLog,
                Some(Control::Log(entry.app.id.clone())),
                false,
            ));
            buttons.push((
                Key::Retry,
                self.library
                    .active
                    .is_empty()
                    .then(|| Control::Install(entry.app.id.clone())),
                true,
            ));
        } else {
            buttons.push((
                Key::Install,
                self.library
                    .active
                    .is_empty()
                    .then(|| Control::Install(entry.app.id.clone())),
                true,
            ));
        }
        let stacked = self.text_size != TextSize::Normal && self.width <= 900;
        let mut right = body.right();
        let button_y = body.y
            + if stacked {
                self.px(84.0)
            } else {
                self.px(21.0)
            };
        let mut left = x;
        if !stacked {
            buttons.reverse();
        }
        for (label, action, primary) in buttons {
            let w = self
                .button_width(&text::t(label))
                .max(if primary { 82.0 } else { 0.0 });
            let button_x = if stacked { left } else { right - w };
            self.store_button(
                canvas,
                rect(button_x, button_y, w, self.px(BUTTON_HEIGHT)),
                &text::t(label),
                action,
                primary,
            );
            right -= w + 8.0;
            left += w + 8.0;
        }
        let remote = entry
            .installed
            .as_ref()
            .map(|app| app.origin.as_str())
            .filter(|origin| !origin.is_empty())
            .unwrap_or_else(|| entry.app.remote());
        let mut meta = [
            entry.app.developer.as_deref().unwrap_or_default(),
            remote_label(remote),
        ]
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
        if let Some(installed) = &entry.installed {
            meta.push(scope_name(installed.scope));
        }
        let width = ((if stacked { body.right() } else { right }) - x - 8.0).max(0.0);
        self.store_line(
            canvas,
            entry.name(),
            rect(x, body.y, width, 36.0),
            self.store_style(28.0, 36.0, WEIGHT_TITLE).tracking(-0.025),
            col(self.theme.text),
        );
        self.store_line(
            canvas,
            &meta.join(" · "),
            rect(x, body.y + self.px(36.0), width, 18.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            col(self.theme.text_2),
        );
        self.store_line(
            canvas,
            entry.summary(),
            rect(x, body.y + self.px(59.0), width, 18.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            col(self.theme.text_2),
        );
        let mut y = if stacked {
            button_y + self.px(BUTTON_HEIGHT) + 20.0
        } else {
            body.y + self.px(DETAIL_ICON) + 20.0
        };
        fill(
            canvas,
            rect(body.x, y, body.width, 1.0),
            palette_line(self.theme, false),
        );
        if install_failure.is_some() {
            dump.push("install_failed=true".into());
        }
        if let Some(error) = failure.or(install_failure) {
            y += 13.0;
            let label = if pending {
                text::two(Key::UpdateFailed, entry.name(), &error)
            } else {
                text::two(Key::InstallFailed, entry.name(), &error)
            };
            self.notice(canvas, rect(body.x, y, body.width, 40.0), &label, true);
            y += 40.0;
        } else if let Some((progress, label)) = active
            .map(|(percent, label, _)| (percent, label))
            .or_else(|| update_active.map(|p| (p, text::t(Key::Updating).to_string())))
        {
            y += 13.0;
            self.notice(canvas, rect(body.x, y, body.width, 40.0), &label, false);
            self.progress(canvas, rect(body.right() - 135.0, y, 123.0, 40.0), progress);
            dump.push(format!(
                "progress={}",
                progress.map_or_else(|| "none".into(), |n| n.to_string())
            ));
            y += 40.0;
        } else if let Some(kind) = queued {
            y += 13.0;
            self.notice(
                canvas,
                rect(body.x, y, body.width, 40.0),
                &kind.queued_label(),
                false,
            );
            y += 40.0;
        }
        y += SECTION;
        let gallery_width = body.width.min(GALLERY_WIDTH);
        let shots = details.shots.len();
        if shots > 0 {
            self.store_line(
                canvas,
                &text::t(Key::Screenshots),
                rect(body.x, y, gallery_width - 80.0, 24.0),
                self.store_style(16.0, 24.0, WEIGHT_TITLE),
                col(self.theme.text),
            );
            let count = text::one(Key::ScreenshotCount, shots);
            let w = self
                .text
                .measure_styled(&count, self.store_style(11.0, 16.0, WEIGHT_BODY))
                .ceil()
                + 3.0;
            self.store_line(
                canvas,
                &count,
                rect(body.x + gallery_width - w, y + 4.0, w, 16.0),
                self.store_style(11.0, 16.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
            y += 34.0;
            let shot_w = (gallery_width - GALLERY_GAP) / 2.0;
            let shot_h = shot_w * 9.0 / 16.0;
            for (i, shot) in details.shots.iter().take(2).enumerate() {
                let r = rect(
                    body.x + i as f32 * (shot_w + GALLERY_GAP),
                    y,
                    shot_w,
                    shot_h,
                );
                self.screenshot(canvas, r, shot, true);
                let control = Control::Shot(i);
                self.ring(canvas, r, &control);
                self.add_control(r, control);
            }
            dump.push(format!(
                "gallery_y={} tile={}x{}",
                y + self.ui.scroll,
                shot_w,
                shot_h
            ));
            y += shot_h + SECTION;
        }
        let about_y = y + self.ui.scroll;
        let about = entry.app.description_in(i18n::language().code());
        let about = if about.is_empty() {
            entry.summary()
        } else {
            about
        };
        let width = body.width.min(750.0);
        self.store_line(
            canvas,
            &text::t(Key::AboutApp),
            rect(body.x, y, width, 24.0),
            self.store_style(16.0, 24.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        y += 30.0;
        if !about.is_empty() {
            let style = TextStyle::new(13.0, 21.45, "Inter");
            let lines =
                self.wrap_centered(about, self.store_style(13.0, 21.45, WEIGHT_BODY), width, 12);
            let h = self
                .text
                .measure_wrapped_styled(about, style, width)
                .min((lines.len().max(1) as f32 * 21.45).ceil() as i32);
            canvas.draw_styled_in(
                about,
                body.x as i32,
                y as i32,
                width.ceil().max(1.0) as i32,
                h.max(22),
                style,
                col(self.theme.text_2),
                TextAlign::Left,
                false,
                false,
            );
            y += h as f32;
        }
        y += 16.0;
        fill(
            canvas,
            rect(body.x, y, width, 1.0),
            palette_line(self.theme, false),
        );
        y += 12.0;
        let version = entry
            .installed
            .as_ref()
            .map(|app| app.version.clone())
            .filter(|value| !value.is_empty())
            .or(entry.app.version.clone())
            .or(details.version);
        let facts = [
            (
                if entry.installed.is_some() {
                    Key::InstalledVersion
                } else {
                    Key::Version
                },
                version,
            ),
            (
                Key::AvailableVersion,
                if pending {
                    self.target_version(entry)
                } else {
                    None
                },
            ),
            (
                Key::Category,
                entry
                    .app
                    .categories
                    .first()
                    .map(|category| category_label(category)),
            ),
            (Key::License, entry.app.license.clone()),
        ];
        let mut fx = body.x;
        for (key, value) in facts
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
        {
            let label = text::t(key);
            let cell = (self
                .text
                .measure_styled(&label, self.store_style(11.0, 16.0, WEIGHT_BODY))
                .ceil()
                + 4.0)
                .clamp(100.0, 180.0);
            if fx > body.x && fx + cell > body.x + width {
                fx = body.x;
                y += 48.0;
            }
            self.store_line(
                canvas,
                &label,
                rect(fx, y, cell, 16.0),
                self.store_style(11.0, 16.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
            self.store_line(
                canvas,
                &value,
                rect(fx, y + 18.0, cell, 18.0),
                self.store_style(12.0, 18.0, WEIGHT_MEDIUM),
                col(self.theme.text),
            );
            fx += cell + 24.0;
        }
        dump.push(format!(
            "state=detail id={} shots={shots} about_y={about_y} installed={}",
            entry.app.id,
            entry.installed.is_some()
        ));
        y + 36.0
    }

    fn screenshot(
        &mut self,
        canvas: &mut GpuPainter,
        r: Rect,
        shot: &media::Shot,
        thumbnail: bool,
    ) {
        box_at(canvas, r, 8.0, panel_fill(self.theme, false), None);
        contain_image(canvas, &shot.image, r.inset(Edges::all(1.0)));
        box_outline(canvas, r, 8.0, palette_line(self.theme, true));
        if thumbnail {
            let button = rect(r.right() - 36.0, r.bottom() - 36.0, 28.0, 28.0);
            box_at(
                canvas,
                button,
                6.0,
                col(self.theme.titlebar),
                Some(palette_line(self.theme, false)),
            );
            self.glyph(
                canvas,
                "expand",
                rect(button.x + 6.0, button.y + 6.0, 16.0, 16.0),
            );
        }
    }

    fn gallery(&mut self, canvas: &mut GpuPainter, entry: &Entry, index: usize) {
        let details = self.media.get(&entry.app.id);
        let Some(image) = details.shots.get(index) else {
            self.ui.shot = None;
            return;
        };
        self.ui.controls.clear();
        fill(
            canvas,
            rect(0.0, 0.0, self.width as f32, self.height as f32),
            alpha(self.theme.ink, 217),
        );
        let width = (self.width as f32 - 32.0).min(820.0);
        let height = (self.height as f32 - 32.0).min(width * 0.68 + 88.0);
        let r = rect(
            (self.width as f32 - width) / 2.0,
            (self.height as f32 - height) / 2.0,
            width,
            height,
        );
        box_at(
            canvas,
            r,
            10.0,
            col(self.theme.surface),
            Some(palette_line(self.theme, true)),
        );
        let title = if image.caption.is_empty() {
            entry.name().to_string()
        } else {
            format!("{} · {}", entry.name(), image.caption)
        };
        self.store_line(
            canvas,
            &title,
            rect(r.x + 14.0, r.y + 20.0, r.width - 100.0, 23.0),
            self.store_style(15.0, 23.0, WEIGHT_TITLE),
            col(self.theme.text),
        );
        self.store_button(
            canvas,
            rect(r.right() - 48.0, r.y + 14.0, 34.0, 34.0),
            "×",
            Some(Control::CloseGallery),
            false,
        );
        self.screenshot(
            canvas,
            rect(r.x + 14.0, r.y + 58.0, r.width - 28.0, r.height - 116.0),
            image,
            false,
        );
        let prev = text::t(Key::PreviousImage);
        let next = text::t(Key::NextImage);
        let w = self.button_width(&prev);
        self.store_button(
            canvas,
            rect(r.x + 14.0, r.bottom() - 48.0, w, 34.0),
            &prev,
            (details.shots.len() > 1).then_some(Control::MoveShot(-1)),
            false,
        );
        let w = self.button_width(&next);
        self.store_button(
            canvas,
            rect(r.right() - 14.0 - w, r.bottom() - 48.0, w, 34.0),
            &next,
            (details.shots.len() > 1).then_some(Control::MoveShot(1)),
            false,
        );
        self.store_centered(
            canvas,
            &format!("{} / {}", index + 1, details.shots.len()),
            rect(r.x, r.bottom() - 47.0, r.width, 34.0),
            self.store_style(12.0, 18.0, WEIGHT_BODY),
            col(self.theme.text_2),
        );
    }

    pub(super) fn draw_store(
        &mut self,
        feedback: &mut aurora_ui::Feedback,
        ime: &aurora_ui::ime::TextInputSession,
        animator: &mut aurora_ui::anim::Animator,
    ) -> SceneNode {
        // UF36: advance TACTILE hover micro-lifts for cards and SMOOTH progress bars.
        let hovered_id = self.ui.hovered_card_id.take();
        if let Some(id) = hovered_id.as_deref() {
            self.ui.card_lifts.entry(id.to_owned()).or_insert(0.0);
        }
        let lift_keys: Vec<String> = self.ui.card_lifts.keys().cloned().collect();
        for id in lift_keys {
            let target = if hovered_id.as_deref() == Some(id.as_str()) {
                1.0
            } else {
                0.0
            };
            let v = animator.spring(
                format!("store.card.lift.{id}"),
                target,
                aurora_ui::anim::SpringConfig::TACTILE,
            );
            if target == 0.0 && v.abs() < 0.002 {
                self.ui.card_lifts.remove(&id);
            } else {
                self.ui.card_lifts.insert(id, v);
            }
        }
        let prev_targets: Vec<(usize, f32)> = self.ui.smooth_progress.drain().collect();
        for (slot, target) in prev_targets {
            let v = animator.spring(
                format!("store.progress.{slot}"),
                target,
                aurora_ui::anim::SpringConfig::SMOOTH,
            );
            self.ui.smooth_progress.insert(slot, v);
        }
        self.ui.progress_slot = 0;
        if self.library.loaded
            && let Some(reference) = self.ui.requested_remove.take()
            && let Some(app) = self
                .library
                .installed
                .iter()
                .find(|app| app.reference == reference && store::can_remove(app))
        {
            self.ui.removal = Some(Selection {
                id: app.id.clone(),
                target: Some(Target::from(app)),
            });
            self.ui.focus = Some(Control::CancelRemove);
        }
        self.bootstrap_store();
        let w = self.width as f32;
        let h = self.height as f32;
        let (side, gutter) = if self.width <= 900 {
            (NARROW_SIDEBAR, NARROW_GUTTER)
        } else {
            (SIDEBAR, GUTTER)
        };
        let detail = self
            .ui
            .selection
            .as_ref()
            .and_then(|selection| self.entry(selection));
        let top = if detail.is_some() {
            self.px(DETAIL_HEADER)
        } else {
            self.px(HEADER)
        };
        self.ui.top = top;
        let mut corrected = false;
        let (mut canvas, body, mut dump) = loop {
            let mut canvas = GpuPainter::new(self.width as i32, self.height as i32);
            fill(&mut canvas, rect(0.0, 0.0, w, h), col(self.theme.surface));
            let body = rect(
                side + gutter,
                top + PAGE_TOP - self.ui.scroll,
                w - side - 2.0 * gutter,
                h - top,
            );
            self.ui.controls.clear();
            let mut dump = vec![format!(
                "window={}x{} page={:?} sidebar={side} toolbar={top}",
                self.width, self.height, self.ui.page,
            )];
            if self.text_size != TextSize::Normal {
                dump.push(format!("text_size={}", u16::from(self.text_size)));
            }
            let end = if let Some(entry) = &detail {
                self.detail_view(&mut canvas, body, entry, &mut dump)
            } else {
                match self.ui.page {
                    Page::Explore => self.discover_view(&mut canvas, body, &mut dump),
                    Page::Installed => self.inventory_view(&mut canvas, body, false, &mut dump),
                    Page::Updates => self.inventory_view(&mut canvas, body, true, &mut dump),
                    Page::Queue => self.queue_view(&mut canvas, body, &mut dump),
                }
            };
            // A larger viewport can put the old scroll position past the new
            // bottom. Correct it once. The measured extent can differ by a
            // fraction of a pixel after moving the origin, so it must not
            // trigger an unbounded series of paints.
            if !corrected {
                self.ui.extent = (end + self.ui.scroll + 32.0 - h).max(0.0);
                if self.ui.scroll > self.ui.extent {
                    self.ui.scroll = self.ui.extent;
                    corrected = true;
                    continue;
                }
            }
            break (canvas, body, dump);
        };
        if self.ui.scroll > 0.0 {
            dump.push(format!("scroll={}", self.ui.scroll));
        }
        if self.text_size != TextSize::Normal && self.keyboard_focused {
            let visible = self.ui.focus.as_ref().is_some_and(|focus| {
                self.ui.controls.iter().any(|(bounds, action)| {
                    action == focus && bounds.bottom() > top && bounds.y < h
                })
            });
            dump.push(format!("focus-visible={visible}"));
        }
        let content_focus = (self.text_size != TextSize::Normal).then(|| self.ui.controls.clone());
        self.ui.controls.retain_mut(|(r, _)| {
            let bottom = r.bottom().min(h);
            r.y = r.y.max(top);
            r.height = bottom - r.y;
            r.height > 0.0
        });
        let content_controls = std::mem::take(&mut self.ui.controls);
        self.sidebar(&mut canvas, side);
        self.frame_head(&mut canvas, ime, side, gutter, top, detail.is_some());
        if let Some(content_focus) = content_focus {
            self.ui.focus_controls.clone_from(&self.ui.controls);
            self.ui.fixed_controls = self.ui.controls.len();
            self.ui.focus_controls.extend(content_focus);
        }
        self.ui.controls.extend(content_controls);
        if let Some(index) = self.ui.shot
            && let Some(entry) = &detail
        {
            self.gallery(&mut canvas, entry, index);
            dump.push(format!("viewer={}", index + 1));
        } else if let Some(status) = &self.status {
            let same_install_failure = matches!(status,Status::InstallFailed{id,..} if detail.as_ref().is_some_and(|entry|&entry.app.id==id));
            if !same_install_failure {
                let label = status.text();
                let error = status.is_error();
                let width = (self.button_width(&label) + 36.0).min(body.width);
                self.notice(
                    &mut canvas,
                    rect(body.right() - width, h - 56.0, width, 40.0),
                    &label,
                    error,
                );
            }
        }
        if let Some(selection) = self.ui.removal.as_ref()
            && let Some(entry) = self.entry(selection)
            && entry.installed.as_ref().is_some_and(store::can_remove)
        {
            self.ui.controls.clear();
            fill(
                &mut canvas,
                rect(0.0, 0.0, w, h),
                TextColor::rgba(4, 9, 11, 217),
            );
            // store-v2.html #remove-dialog: 400 px with 20 px padding.
            let panel = rect((w - 400.0) / 2.0, (h - 146.0 - 34.0) / 2.0, 400.0, 146.0);
            box_at(
                &mut canvas,
                panel,
                12.0,
                panel_fill(self.theme, false),
                Some(palette_line(self.theme, false)),
            );
            self.store_line(
                &mut canvas,
                &text::one(Key::RemoveTitle, entry.name()),
                rect(panel.x + 20.0, panel.y + 20.0, 360.0, 24.0),
                self.store_style(18.0, 24.0, WEIGHT_TITLE),
                col(self.theme.text),
            );
            self.store_line(
                &mut canvas,
                &text::t(Key::RemoveKeepsData),
                rect(panel.x + 20.0, panel.y + 52.0, 360.0, 18.0),
                self.store_style(12.0, 18.0, WEIGHT_BODY),
                col(self.theme.text_2),
            );
            let mut right = panel.right() - 20.0;
            for (key, control) in [
                (Key::Remove, Control::ConfirmRemove),
                (Key::Cancel, Control::CancelRemove),
            ] {
                let label = text::t(key);
                let width = self.button_width(&label);
                right -= width;
                self.store_button(
                    &mut canvas,
                    rect(right, panel.y + 90.0, width, self.px(BUTTON_HEIGHT)),
                    &label,
                    Some(control),
                    false,
                );
                right -= 12.0;
            }
            dump.push(format!("confirm-remove={}", entry.app.id));
        } else {
            self.ui.removal = None;
        }
        if env::var_os("AURORA_STORE_STATE_DUMP").is_some()
            || env::var_os("AURORA_LAYOUT_DUMP").is_some()
        {
            let signature = dump.join(" ");
            if signature != self.last_state_dump {
                self.last_state_dump = signature.clone();
                self.pending_state_dump = Some(signature);
            }
        }
        let controls = self
            .ui
            .controls
            .iter()
            .rev()
            .filter(|(_, action)| *action != Control::Search)
            .map(|(r, action)| {
                let r = aurora_ui::Region::from(*r);
                match action {
                    Control::Detail(_) | Control::Page(_) => r.custom(),
                    _ => r.rounded(6.),
                }
            });
        let fx = feedback.paint_nodes(&mut canvas.ids, &self.theme, controls);
        canvas.extend(fx);
        let mut root = canvas.into_node();
        // UF36: in-place content-only cross-fade when switching tabs/categories/detail
        // (sidebar and header stay stationary with zero vertical jump).
        let route_key = format!(
            "{:?}:{}:{}",
            self.ui.page,
            self.ui.category,
            self.ui.selection.as_ref().map_or("", |s| s.id.as_str())
        );
        let (route_gen, _) = self.ui.route_transition.observe(route_key, 0);
        let content_x = side.round() as i32 + 1;
        let content_y = top.round() as i32;
        aurora_ui::widgets::motion::apply_content_crossfade(
            &mut root,
            animator,
            "store.route",
            route_gen,
            aurora_ui::scene::SceneRect::xywh(
                content_x,
                content_y,
                (self.width as i32 - content_x).max(0),
                (self.height as i32 - content_y).max(0),
            ),
            self.theme.surface,
        );
        root
    }

    fn fire_store(&mut self, action: Control) {
        match action {
            Control::Page(page) => {
                self.ui.page = page;
                self.search.set_text("");
                self.ui.search_changed();
                self.ui.focus = Some(Control::Page(page));
                if page == Page::Installed {
                    self.library.check(false);
                }
                if page == Page::Updates && !self.ui.opened_updates {
                    self.ui.opened_updates = true;
                    self.library.check(true);
                }
            }
            Control::Category(category) => {
                self.ui.category = category;
                self.ui.scroll = 0.0;
            }
            Control::Scope(scope) => {
                self.ui.scope = scope;
                self.ui.scroll = 0.0;
            }
            Control::Search => self.set_search_focus(true),
            Control::Back => {
                self.ui.focus = self.ui.selection.take().map(Control::Detail);
                self.ui.scroll = self.ui.back_scroll;
                self.ui.shot = None;
            }
            Control::Detail(selection) => {
                self.ui.back_scroll = self.ui.scroll;
                self.ui.selection = Some(selection);
                self.ui.scroll = 0.0;
                self.ui.focus = Some(Control::Back);
            }
            Control::ClearSearch => {
                self.search.set_text("");
                self.ui.category = "";
                self.ui.scope = None;
                self.ui.search_changed();
            }
            Control::Install(id) => self.run_job(JobKind::Install, &id),
            Control::Remove(selection) => {
                self.set_search_focus(false);
                self.ui.removal = Some(selection);
                self.ui.focus = Some(Control::CancelRemove);
            }
            Control::CancelRemove => {
                self.ui.focus = self.ui.removal.take().map(Control::Remove);
            }
            Control::ConfirmRemove => {
                let Some(selection) = self.ui.removal.take() else {
                    return;
                };
                if let Some(entry) = self.entry(&selection)
                    && let Some(target) = entry.target()
                    && entry.installed.as_ref().is_some_and(store::can_remove)
                {
                    self.enqueue(JobKind::Remove, entry.app, Some(target));
                }
            }
            Control::Log(id) => self.open_log(&id),
            Control::Cancel(id) => self.cancel_job(&id),
            Control::Open(installed) => self.open_installed(&installed),
            Control::Update(target) => self.library.update(vec![target]),
            Control::UpdateAll => self.library.update(self.library.updates.clone()),
            Control::Check => self.library.check(true),
            Control::Shot(index) => {
                self.ui.shot = Some(index);
                self.ui.focus = Some(Control::CloseGallery);
            }
            Control::CloseGallery => self.ui.focus = self.ui.shot.take().map(Control::Shot),
            Control::MoveShot(delta) => {
                if let (Some(index), Some(selection)) = (self.ui.shot, &self.ui.selection) {
                    let count = self.media.get(&selection.id).shots.len() as isize;
                    if count > 0 {
                        self.ui.shot = Some((index as isize + delta).rem_euclid(count) as usize);
                    }
                }
            }
        }
    }

    fn open_installed(&mut self, installed: &store::InstalledApp) {
        let launcher = env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-appd")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-appd"));
        let mut command = Command::new(launcher);
        if store::appimage_stem(&installed.reference).is_some() {
            command.args(["app-image", "--id", &installed.id]);
        } else {
            command.args(["flatpak", "--id", &installed.id]);
            command.arg(installed.scope.flag());
            let mut parts = installed.reference.split('/').skip(2);
            if let (Some(arch), Some(branch)) = (parts.next(), parts.next()) {
                command.args(["--arch", arch, "--branch", branch]);
            }
        }
        match command.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(error) => self.status = Some(Status::CouldNotOpenApp(error.to_string())),
        }
    }

    pub(super) fn redraw_store_pointer(&mut self, event: &PointerInput) -> bool {
        let point = (event.x, event.y);
        match &event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let old = self.ui.pointer.and_then(|point| {
                    self.ui
                        .controls
                        .iter()
                        .find(|(r, _)| contains(*r, point))
                        .map(|(_, control)| control)
                });
                let new = self
                    .ui
                    .controls
                    .iter()
                    .find(|(r, _)| contains(*r, point))
                    .map(|(_, control)| control);
                let changed = old != new;
                self.ui.pointer = Some(point);
                changed
            }
            PointerEventKind::Leave { .. } => self.ui.pointer.take().is_some(),
            PointerEventKind::Press { button: 0x110, .. } => {
                self.ui.pointer = Some(point);
                let action = self
                    .ui
                    .controls
                    .iter()
                    .rev()
                    .find(|(r, _)| contains(*r, point))
                    .map(|(_, action)| action.clone());
                self.set_search_focus(action == Some(Control::Search));
                self.ui.focus = action.clone();
                if let Some(action) = action {
                    if action == Control::Search {
                        let metrics = self.text.measure_input(
                            self.search.text(),
                            self.px(12.0),
                            self.px(18.0),
                            "Inter",
                            self.ui.search.width
                                - if self.text_size == TextSize::Normal {
                                    91.0
                                } else {
                                    47.0
                                },
                        );
                        let offset =
                            (point.0 as f32 - self.ui.search.x - 35.0) + self.search.scroll();
                        if let Some((index, _)) =
                            metrics.caret_x.iter().enumerate().min_by(|(_, a), (_, b)| {
                                (*a - offset).abs().total_cmp(&(*b - offset).abs())
                            })
                        {
                            self.search.set_cursor(index);
                        }
                    }
                    if action != Control::Search {
                        aurora_common::ipc::emit_sound_event(
                            aurora_common::ipc::SoundEvent::ButtonClick,
                            None,
                        );
                    }
                    self.fire_store(action);
                }
                true
            }
            PointerEventKind::Axis { vertical, .. } if self.ui.shot.is_none() => {
                let offset = if vertical.absolute != 0.0 {
                    vertical.absolute as f32
                } else {
                    vertical.discrete as f32 * 48.0
                };
                self.scroll_store(offset)
            }
            _ => false,
        }
    }

    fn scroll_store(&mut self, offset: f32) -> bool {
        let old = self.ui.scroll;
        self.ui.scroll = (self.ui.scroll + offset).clamp(0.0, self.ui.extent);
        self.ui.scroll != old
    }

    pub(super) fn store_key(&mut self, event: KeyInput) {
        if self.ui.removal.is_some() {
            match event.keysym {
                Keysym::Escape => self.fire_store(Control::CancelRemove),
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.tab_store(event.keysym == Keysym::ISO_Left_Tab)
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => self.fire_focused(),
                _ => {}
            }
            return;
        }
        if self.ui.shot.is_some() {
            match event.keysym {
                Keysym::Escape => self.fire_store(Control::CloseGallery),
                Keysym::Left => self.fire_store(Control::MoveShot(-1)),
                Keysym::Right => self.fire_store(Control::MoveShot(1)),
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.tab_store(event.keysym == Keysym::ISO_Left_Tab)
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => self.fire_focused(),
                _ => {}
            }
            return;
        }
        match event.keysym {
            Keysym::k | Keysym::K if self.modifiers.ctrl => {
                self.ui.focus = Some(Control::Search);
                self.set_search_focus(true);
            }
            Keysym::Escape if self.search_focused => self.set_search_focus(false),
            Keysym::Escape if self.ui.selection.is_some() => self.fire_store(Control::Back),
            Keysym::Escape => self.request_exit(),
            Keysym::F5 if self.ui.page == Page::Updates => self.library.check(true),
            Keysym::F5 => {
                self.refresh();
                self.library.check(false);
            }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.tab_store(event.keysym == Keysym::ISO_Left_Tab)
            }
            Keysym::Up | Keysym::Down | Keysym::Page_Up | Keysym::Page_Down => {
                let offset = match event.keysym {
                    Keysym::Up => -48.0,
                    Keysym::Down => 48.0,
                    Keysym::Page_Up => -(self.height as f32) * 0.8,
                    _ => self.height as f32 * 0.8,
                };
                self.scroll_store(offset);
            }
            Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End if self.search_focused => {
                let motion = match event.keysym {
                    Keysym::Left => Movement::Left,
                    Keysym::Right => Movement::Right,
                    Keysym::Home => Movement::Home,
                    _ => Movement::End,
                };
                self.search.move_caret(motion, self.modifiers.shift);
            }
            Keysym::BackSpace if self.search_focused => {
                if self.search.backspace() {
                    self.search_changed();
                }
            }
            Keysym::Delete if self.search_focused => {
                if self.search.delete_forward() {
                    self.search_changed();
                }
            }
            Keysym::Return | Keysym::KP_Enter if !self.search_focused => self.fire_focused(),
            Keysym::space if !self.search_focused && self.ui.focus.is_some() => self.fire_focused(),
            _ => {
                if !self.modifiers.ctrl
                    && !self.modifiers.alt
                    && let Some(value) = event.utf8.as_deref()
                    && !value.chars().any(char::is_control)
                    && self.search.insert_str(value)
                {
                    self.search_changed();
                    self.set_search_focus(true);
                }
            }
        }
    }

    fn fire_focused(&mut self) {
        if let Some(action) = self.ui.focus.clone()
            && self
                .ui
                .controls
                .iter()
                .any(|(_, control)| *control == action)
        {
            self.fire_store(action);
        }
    }

    fn tab_store(&mut self, reverse: bool) {
        let reveal = self.text_size != TextSize::Normal
            && self.ui.removal.is_none()
            && self.ui.shot.is_none();
        let controls = if reveal {
            &self.ui.focus_controls
        } else {
            &self.ui.controls
        };
        let total = controls.len();
        if total == 0 {
            return;
        }
        let index = self
            .ui
            .focus
            .as_ref()
            .and_then(|focus| controls.iter().position(|(_, action)| action == focus));
        let next = match (index, reverse || self.modifiers.shift) {
            (Some(i), true) => (i + total - 1) % total,
            (Some(i), false) => (i + 1) % total,
            (None, true) => total - 1,
            (None, false) => 0,
        };
        let (bounds, action) = controls[next].clone();
        if reveal && next >= self.ui.fixed_controls {
            let bottom = self.height as f32 - 4.0;
            let top = self.ui.top + 4.0;
            if bounds.y < top {
                self.scroll_store(bounds.y - top);
            } else if bounds.bottom() > bottom {
                self.scroll_store(bounds.bottom() - bottom);
            }
        }
        self.set_search_focus(action == Control::Search);
        self.ui.focus = Some(action);
    }
}

fn remote_label(remote: &str) -> &str {
    if remote == "flathub" {
        "Flathub"
    } else {
        remote
    }
}

fn box_outline(canvas: &mut GpuPainter, r: Rect, radius: f32, color: TextColor) {
    canvas.stroke_rounded_rect(r.x, r.y, r.width, r.height, radius, color);
}
