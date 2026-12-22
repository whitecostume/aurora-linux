use std::{
    collections::HashMap,
    env,
    io::Cursor,
    path::Path,
    process::Command,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use aurora_apps::store::StoreApp;
use image::{ImageReader, Limits, RgbaImage};
use serde::Deserialize;

const APPSTREAM: &str = "https://flathub.org/api/v2/appstream";
const MAX_SCREENSHOTS: usize = 8;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default, Clone)]
pub(super) struct Details {
    pub shots: Vec<Shot>,
    pub version: Option<String>,
}

#[derive(Clone)]
pub(super) struct Shot {
    pub caption: String,
    pub image: Arc<RgbaImage>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AppStream {
    screenshots: Vec<Screenshot>,
    releases: Vec<Release>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Screenshot {
    caption: Option<String>,
    sizes: Vec<Size>,
    default: Option<bool>,
}

#[derive(Deserialize)]
struct Size {
    src: String,
    width: String,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn download(url: &str) -> Option<Vec<u8>> {
    let protocol = if url.starts_with("https://") {
        "=https"
    } else if cfg!(debug_assertions)
        && env::var_os("AURORA_STORE_APPSTREAM_BASE").is_some()
        && url.starts_with("file://")
    {
        "=file"
    } else {
        return None;
    };
    let output = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            protocol,
            "--proto-redir",
            "=https",
            "--max-time",
            "8",
            "--connect-timeout",
            "4",
            "--max-filesize",
            "8388608",
            "--",
            url,
        ])
        .output()
        .ok()?;
    (output.status.success() && output.stdout.len() <= MAX_BYTES).then_some(output.stdout)
}

fn decode(url: &str, width: u32, height: u32) -> Option<RgbaImage> {
    let bytes = download(url)?;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    Some(
        image
            .resize(width, height, image::imageops::FilterType::Triangle)
            .into_rgba8(),
    )
}

fn appstream(app: &StoreApp) -> Option<AppStream> {
    if app.remote() == "flathub" {
        let base = if cfg!(debug_assertions) {
            env::var("AURORA_STORE_APPSTREAM_BASE").unwrap_or_else(|_| APPSTREAM.to_string())
        } else {
            APPSTREAM.to_string()
        };
        download(&format!("{base}/{}", app.id))
            .and_then(|bytes| serde_json::from_slice::<AppStream>(&bytes).ok())
    } else {
        None
    }
}

impl AppStream {
    fn stable_version(&self) -> Option<String> {
        self.releases
            .iter()
            .find(|release| release.kind.as_deref().is_none_or(|kind| kind == "stable"))
            .map(|release| release.version.clone())
    }
}

fn load(app: StoreApp) -> Details {
    let metadata = appstream(&app);
    let mut version = None;
    let mut candidates: Vec<_> = app
        .screenshots
        .into_iter()
        .take(MAX_SCREENSHOTS)
        .map(|url| (url, String::new()))
        .collect();
    if let Some(mut metadata) = metadata {
        version = metadata.stable_version();
        if candidates.is_empty() {
            metadata
                .screenshots
                .sort_by_key(|shot| shot.default != Some(true));
            candidates = metadata
                .screenshots
                .into_iter()
                .filter_map(|shot| {
                    let size = shot.sizes.into_iter().min_by_key(|size| {
                        size.width
                            .parse::<u32>()
                            .map_or(u32::MAX, |width| width.abs_diff(940))
                    })?;
                    Some((size.src, shot.caption.unwrap_or_default()))
                })
                .take(MAX_SCREENSHOTS)
                .collect();
        }
    }
    let shots = thread::scope(|scope| {
        candidates
            .chunks(3)
            .flat_map(|chunk| {
                let workers: Vec<_> = chunk
                    .iter()
                    .map(|(url, caption)| {
                        scope.spawn(move || {
                            decode(url, 1000, 680).map(|image| Shot {
                                caption: caption.clone(),
                                image: Arc::new(image),
                            })
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .filter_map(|worker| worker.join().ok().flatten())
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    Details { shots, version }
}

#[derive(Default)]
enum Hero {
    #[default]
    Idle,
    Loading(Receiver<Option<RgbaImage>>),
    Ready(RgbaImage),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Media {
    hero: Hero,
    loaded: HashMap<String, Details>,
    pending: HashMap<String, Receiver<Details>>,
    recent: Vec<String>,
    icons: HashMap<String, Option<Arc<RgbaImage>>>,
    icon_requests: HashMap<String, Receiver<Option<RgbaImage>>>,
    versions: HashMap<String, Option<String>>,
    version_requests: HashMap<String, Receiver<Option<String>>>,
}

impl Media {
    // Decode the large local wallpaper once, off the Wayland thread.
    // The existing solid backing remains visible when neither file exists.
    pub fn hero(&mut self) -> Option<&RgbaImage> {
        if matches!(self.hero, Hero::Idle) {
            let (tx, rx) = mpsc::channel();
            self.hero = match thread::Builder::new().spawn(move || {
                let _ = tx.send(load_hero());
            }) {
                Ok(_) => Hero::Loading(rx),
                Err(_) => Hero::Unavailable,
            };
        }
        match &self.hero {
            Hero::Ready(image) => Some(image),
            _ => None,
        }
    }

    pub fn get(&self, id: &str) -> Details {
        self.loaded.get(id).cloned().unwrap_or_default()
    }

    pub fn icon(&mut self, app: &StoreApp) -> Option<Arc<RgbaImage>> {
        let url = app
            .icon
            .as_ref()
            .filter(|url| url.starts_with("https://"))?;
        if let Some(icon) = self.icons.get(&app.id) {
            return icon.clone();
        }
        if self.icon_requests.len() < 4 && !self.icon_requests.contains_key(&app.id) {
            let url = url.clone();
            let (tx, rx) = mpsc::channel();
            self.icon_requests.insert(app.id.clone(), rx);
            thread::spawn(move || {
                let _ = tx.send(decode(&url, 128, 128));
            });
        }
        None
    }

    pub fn version(&mut self, app: &StoreApp) -> Option<String> {
        if let Some(details) = self.loaded.get(&app.id)
            && let Some(version) = &details.version
        {
            return Some(version.clone());
        }
        if let Some(version) = self.versions.get(&app.id) {
            return version.clone();
        }
        if app.remote() == "flathub"
            && self.version_requests.len() < 2
            && !self.version_requests.contains_key(&app.id)
            && !self.pending.contains_key(&app.id)
        {
            let app = app.clone();
            let (tx, rx) = mpsc::channel();
            self.version_requests.insert(app.id.clone(), rx);
            thread::spawn(move || {
                let _ = tx.send(appstream(&app).and_then(|metadata| metadata.stable_version()));
            });
        }
        None
    }

    pub fn request(&mut self, app: &StoreApp) {
        if self.loaded.contains_key(&app.id) {
            self.recent.retain(|id| id != &app.id);
            self.recent.push(app.id.clone());
            return;
        }
        if self.pending.len() >= 2 || self.pending.contains_key(&app.id) {
            return;
        }
        let app = app.clone();
        let (tx, rx) = mpsc::channel();
        self.pending.insert(app.id.clone(), rx);
        thread::spawn(move || {
            let _ = tx.send(load(app));
        });
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Hero::Loading(rx) = &self.hero {
            match rx.try_recv() {
                Ok(Some(image)) => {
                    self.hero = Hero::Ready(image);
                    changed = true;
                }
                Ok(None) | Err(TryRecvError::Disconnected) => self.hero = Hero::Unavailable,
                Err(TryRecvError::Empty) => {}
            }
        }
        changed |= collect(
            &mut self.icon_requests,
            &mut self.icons,
            |image| image.map(Arc::new),
            128,
        );
        changed |= collect(
            &mut self.version_requests,
            &mut self.versions,
            |version| version,
            128,
        );
        self.pending.retain(|id, rx| match rx.try_recv() {
            Ok(details) => {
                self.loaded.insert(id.clone(), details);
                self.recent.push(id.clone());
                changed = true;
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        while self.recent.len() > 6 {
            self.loaded.remove(&self.recent.remove(0));
        }
        changed
    }
}

fn load_hero() -> Option<RgbaImage> {
    let system = Path::new(aurora_common::wallpaper::SYSTEM_DIR).join("studio-dark-2560x1600.png");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../resources/assets/wallpapers/studio-dark-2560x1600.png");
    [system, source]
        .into_iter()
        .find_map(|path| image::open(path).ok())
        .map(|image| {
            image
                .resize(960, 600, image::imageops::FilterType::Triangle)
                // .hero uses the strip from 27% to 69% of the Studio wallpaper.
                .crop_imm(0, 162, 960, 252)
                .into_rgba8()
        })
}

fn collect<T, V>(
    requests: &mut HashMap<String, Receiver<T>>,
    cache: &mut HashMap<String, V>,
    convert: impl Fn(T) -> V,
    limit: usize,
) -> bool {
    let mut changed = false;
    requests.retain(|id, rx| match rx.try_recv() {
        Ok(value) => {
            if cache.len() >= limit
                && let Some(old) = cache.keys().next().cloned()
            {
                cache.remove(&old);
            }
            cache.insert(id.clone(), convert(value));
            changed = true;
            false
        }
        Err(TryRecvError::Empty) => true,
        Err(TryRecvError::Disconnected) => false,
    });
    changed
}
