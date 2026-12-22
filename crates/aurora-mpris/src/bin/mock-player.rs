//! A fake MPRIS player for the integration test.
//!
//! The test owns a private session bus and starts one or two of these. The
//! real [`MprisClient`] runs its actual D-Bus code against them: `ListNames`,
//! `GetAll`, metadata decoding, player selection and transport calls.
//!
//! Configuration (all optional):
//!
//! | variable | default | meaning |
//! |---|---|---|
//! | `AURORA_MPRIS_MOCK_NAME` | `mock` | bus-name suffix |
//! | `AURORA_MPRIS_MOCK_TITLE` | `Glass Horizon` | first track title |
//! | `AURORA_MPRIS_MOCK_ARTIST` | `Aurora Sessions` | artist |
//! | `AURORA_MPRIS_MOCK_ALBUM` | `Aurora Sessions` | album |
//! | `AURORA_MPRIS_MOCK_STATUS` | `Playing` | initial playback state |
//! | `AURORA_MPRIS_MOCK_ART` | — | `mpris:artUrl` to publish |
//!
//! Every transport call prints a line (`control play-pause status=Paused
//! title=...`) so the test can prove the click reached the player.

use std::{
    collections::HashMap,
    io::Write as _,
    sync::{Arc, Mutex},
};

use aurora_mpris::{PLAYER_PATH, PlaybackStatus};
use zbus::{
    interface,
    zvariant::{OwnedValue, Value},
};

#[derive(Clone)]
struct Track {
    title: String,
    artist: String,
    album: String,
    length_us: i64,
}

struct State {
    identity: String,
    status: PlaybackStatus,
    tracks: Vec<Track>,
    index: usize,
    art_url: Option<String>,
}

type Shared = Arc<Mutex<State>>;

fn text(value: String) -> OwnedValue {
    OwnedValue::try_from(Value::from(value)).expect("a string is a value")
}

fn number(value: i64) -> OwnedValue {
    OwnedValue::try_from(Value::from(value)).expect("an integer is a value")
}

/// The `Metadata` dictionary in the shape the specification names.
fn metadata(state: &State) -> HashMap<String, OwnedValue> {
    let track = &state.tracks[state.index];
    let mut metadata = HashMap::new();
    metadata.insert("xesam:title".to_string(), text(track.title.clone()));
    metadata.insert(
        "xesam:artist".to_string(),
        OwnedValue::try_from(Value::from(vec![track.artist.clone()]))
            .expect("an artist array is a value"),
    );
    metadata.insert("xesam:album".to_string(), text(track.album.clone()));
    metadata.insert("m:length".to_string(), number(track.length_us));
    if let Some(art) = &state.art_url {
        metadata.insert("mpris:artUrl".to_string(), text(art.clone()));
    }
    metadata
}

struct Root(Shared);

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        self.0.lock().unwrap().identity.clone()
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    fn raise(&self) {
        println!("raised");
    }
}

struct PlayerObject(Shared);

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerObject {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.lock().unwrap().status.as_str().to_string()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        metadata(&self.0.lock().unwrap())
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }

    fn play_pause(&self) {
        let mut state = self.0.lock().unwrap();
        state.status = match state.status {
            PlaybackStatus::Playing => PlaybackStatus::Paused,
            _ => PlaybackStatus::Playing,
        };
        let track = &state.tracks[state.index];
        println!(
            "control play-pause status={} title={}",
            state.status.as_str(),
            track.title
        );
        let _ = std::io::stdout().flush();
    }

    fn next(&self) {
        let mut state = self.0.lock().unwrap();
        state.index = (state.index + 1) % state.tracks.len();
        let track = &state.tracks[state.index];
        println!(
            "control next status={} title={}",
            state.status.as_str(),
            track.title
        );
        let _ = std::io::stdout().flush();
    }

    fn previous(&self) {
        let mut state = self.0.lock().unwrap();
        state.index = if state.index == 0 {
            state.tracks.len() - 1
        } else {
            state.index - 1
        };
        let track = &state.tracks[state.index];
        println!(
            "control previous status={} title={}",
            state.status.as_str(),
            track.title
        );
        let _ = std::io::stdout().flush();
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

fn main() -> anyhow::Result<()> {
    let address = std::env::args()
        .nth(1)
        .or_else(|| std::env::var("AURORA_MPRIS_BUS").ok())
        .unwrap_or_else(|| "unix:path=/nonexistent".to_string());
    let suffix = env_or("AURORA_MPRIS_MOCK_NAME", "mock");
    let bus_name = format!("org.mpris.MediaPlayer2.{suffix}");
    let title = env_or("AURORA_MPRIS_MOCK_TITLE", "Glass Horizon");
    let artist = env_or("AURORA_MPRIS_MOCK_ARTIST", "Aurora Sessions");
    let album = env_or("AURORA_MPRIS_MOCK_ALBUM", "Aurora Sessions");
    let status = PlaybackStatus::parse(&env_or("AURORA_MPRIS_MOCK_STATUS", "Playing"));
    let art_url = std::env::var("AURORA_MPRIS_MOCK_ART").ok();

    let connection = zbus::blocking::connection::Builder::address(address.as_str())?
        .name(bus_name.as_str())?
        .build()?;

    // Three tracks so `Next` visibly changes the card; the test's second
    // player is `Stopped` and exists only to prove selection.
    let tracks = vec![
        Track {
            title: title.clone(),
            artist: artist.clone(),
            album: album.clone(),
            length_us: 215_000_000,
        },
        Track {
            title: "Night Drive".to_string(),
            artist: artist.clone(),
            album: album.clone(),
            length_us: 198_000_000,
        },
        Track {
            title: "Deep Field".to_string(),
            artist,
            album,
            length_us: 241_000_000,
        },
    ];
    let shared: Shared = Arc::new(Mutex::new(State {
        identity: format!("Aurora {suffix}"),
        status,
        tracks,
        index: 0,
        art_url,
    }));

    let server = connection.object_server();
    server.at(PLAYER_PATH, Root(shared.clone()))?;
    server.at(PLAYER_PATH, PlayerObject(shared.clone()))?;

    println!(
        "ready name={bus_name} status={} title={title}",
        status.as_str()
    );
    let _ = std::io::stdout().flush();

    // The bus keeps the process alive; no explicit dispatch loop is needed
    // because zbus runs the object server on its internal executor.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
