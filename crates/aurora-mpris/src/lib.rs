//! A blocking MPRIS client for the shell and the lock screen.
//!
//! MPRIS is the only media interface a Linux desktop can rely on: a player
//! owns `org.mpris.MediaPlayer2.<name>` on the session bus and exposes
//! `Identity` on the root interface plus `PlaybackStatus`, `Metadata` and the
//! `Can*` capability flags on `org.mpris.MediaPlayer2.Player`. This crate reads
//! that shape, picks the player a person would expect to see, and sends the
//! three transport commands.
//!
//! Two rules come from the design and are enforced here rather than in the
//! shell:
//!
//! - **One card, not one per player.** Several players can be running; the
//!   card shows a `Playing` player before a `Paused` one before a `Stopped`
//!   one, deterministically by bus name inside a status. An aggregator such as
//!   `playerctld` would otherwise appear next to the player it mirrors.
//! - **No metadata, no card.** A player that publishes an empty `Metadata`
//!   dictionary (or no title) is a proxy, not something to paint; skipping it
//!   is what keeps `playerctld` from duplicating the real player's track.
//!
//! Every call is synchronous. The shell and the lock screen run [`spawn_watch`]
//! on a background thread so a slow or hung player can never stall a frame or
//! PAM input.

use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use zbus::{blocking::Connection, zvariant::OwnedValue};

/// Well-known bus-name prefix every MPRIS player owns.
pub const PLAYER_PREFIX: &str = "org.mpris.MediaPlayer2.";
/// The root interface, which carries `Identity`.
pub const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
/// The player interface, which carries playback state and transport methods.
pub const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
/// Every player publishes the same object path.
pub const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";

const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_INTERFACE: &str = "org.freedesktop.DBus";

/// `xesam:title`: the line the card shows first.
pub const METADATA_TITLE: &str = "xesam:title";
/// `xesam:artist`: an array of strings; some players return one string.
pub const METADATA_ARTIST: &str = "xesam:artist";
/// `xesam:album`: the design's second-line detail.
pub const METADATA_ALBUM: &str = "xesam:album";
/// `mpris:artUrl`: a local `file://` URL for the cover.
pub const METADATA_ART_URL: &str = "mpris:artUrl";
/// `m:length`: track length in microseconds.
pub const METADATA_LENGTH: &str = "m:length";

/// What the player says it is doing.
///
/// The order is the selection priority: `Playing` wins over `Paused`, which
/// wins over `Stopped`. Unknown strings (a broken or future player) read as
/// `Stopped`; the card can still show the track and offer transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

impl PlaybackStatus {
    /// Parse the freedesktop string. Case-sensitive by specification.
    pub fn parse(value: &str) -> Self {
        match value {
            "Playing" => Self::Playing,
            "Paused" => Self::Paused,
            _ => Self::Stopped,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
        }
    }
}

/// A transport command the card's three buttons send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    PlayPause,
    Next,
    Previous,
}

impl Control {
    /// The MPRIS method name.
    pub fn method(self) -> &'static str {
        match self {
            Self::PlayPause => "PlayPause",
            Self::Next => "Next",
            Self::Previous => "Previous",
        }
    }

    /// The lowercase name the tests and debug logs use.
    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "play-pause",
            Self::Next => "next",
            Self::Previous => "previous",
        }
    }
}

/// One player's state, flattened to what the 54 px card paints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSnapshot {
    /// The well-known bus name, and the destination transport calls go to.
    pub player: String,
    /// `Identity` from the root interface, or the bus name's suffix when the
    /// player does not publish one.
    pub identity: String,
    pub status: PlaybackStatus,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    /// Raw `mpris:artUrl`. The shell turns a `file://` URL into a path and
    /// decodes it; the lock screen has no cover in the design and ignores it.
    pub art_url: Option<String>,
    /// `m:length` in microseconds.
    pub length_us: Option<u64>,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_raise: bool,
}

impl MediaSnapshot {
    /// The design's second line: artists, then the album after the same `·`
    /// separator the rest of the shell uses. An empty string means the card
    /// draws only the title.
    pub fn subtitle(&self) -> String {
        let artists = self.artists.join(", ");
        match (artists.is_empty(), self.album.as_deref()) {
            // The mockup's two lines are "Glass Horizon" / "Aurora Sessions";
            // when a player reports the same value for artist and album,
            // repeating it would read as a bug rather than information.
            (false, Some(album)) if artists.eq_ignore_ascii_case(album) => album.to_string(),
            (false, Some(album)) => format!("{artists} · {album}"),
            (false, None) => artists,
            (true, Some(album)) => album.to_string(),
            (true, None) => String::new(),
        }
    }

    /// Whether the centre button can toggle playback.
    ///
    /// The capability that matters depends on the state: a playing player
    /// needs `CanPause`, anything else needs `CanPlay`. Asking for both would
    /// leave the button dead on players that only advertise the one they can
    /// do right now.
    pub fn can_play_pause(&self) -> bool {
        if self.status == PlaybackStatus::Playing {
            self.can_pause
        } else {
            self.can_play
        }
    }

    /// Whether `action` is currently allowed by the player's `Can*` flags.
    pub fn allows(&self, action: Control) -> bool {
        match action {
            Control::PlayPause => self.can_play_pause(),
            Control::Next => self.can_go_next,
            Control::Previous => self.can_go_previous,
        }
    }
}

/// A connection to the session bus.
///
/// Kept separate from [`spawn_watch`] so a caller that only needs a one-shot
/// snapshot (and the unit tests) does not start a thread.
pub struct MprisClient {
    connection: Connection,
}

impl MprisClient {
    /// Connect to `address`, or to `AURORA_MPRIS_BUS`, or to the session bus.
    ///
    /// The environment fallback mirrors `aurora-bt`: an integration test owns
    /// a private bus, and the shell spawned by the test inherits the address
    /// rather than needing a command-line flag the production session never
    /// passes.
    pub fn connect(address: Option<&str>) -> Result<Self> {
        let configured = address
            .map(str::to_string)
            .or_else(|| std::env::var("AURORA_MPRIS_BUS").ok());
        let connection = match configured {
            Some(address) => zbus::blocking::connection::Builder::address(address.as_str())
                .with_context(|| format!("invalid bus address {address}"))?
                .build()
                .with_context(|| format!("connecting to {address}"))?,
            None => Connection::session().context("connecting to the session bus")?,
        };
        Ok(Self { connection })
    }

    /// The player the card should show, or `None` when no player qualifies.
    ///
    /// "Qualifies" means it owns an MPRIS name, is not the `playerctld`
    /// aggregator, and publishes a non-empty title. Individual player errors
    /// are skipped: a player can exit between `ListNames` and `GetAll`, and
    /// that must not hide the other players on the bus.
    pub fn snapshot(&self) -> Result<Option<MediaSnapshot>> {
        let mut candidates = Vec::new();
        for name in self.player_names()? {
            if is_aggregator(&name) {
                continue;
            }
            let Ok(properties) = self.get_all(&name, PLAYER_INTERFACE) else {
                continue;
            };
            if let Some(snapshot) = snapshot_from_properties(&name, &properties) {
                candidates.push(snapshot);
            }
        }
        let Some(mut best) = best_player(candidates) else {
            return Ok(None);
        };
        // Identity lives on the root interface, which only the winner needs.
        // A player that omits it keeps the bus-name suffix as its name.
        if let Ok(properties) = self.get_all(&best.player, ROOT_INTERFACE) {
            if let Some(identity) = text(&properties, "Identity") {
                best.identity = identity;
            }
            best.can_raise = flag(&properties, "CanRaise");
        }
        Ok(Some(best))
    }

    /// Ask the player to raise/show its main window via `org.mpris.MediaPlayer2.Raise`.
    pub fn raise(&self, player: &str) -> Result<()> {
        if !player.starts_with(PLAYER_PREFIX) {
            bail!("{player} is not an MPRIS player name");
        }
        self.connection
            .call_method(
                Some(player),
                PLAYER_PATH,
                Some(ROOT_INTERFACE),
                "Raise",
                &(),
            )
            .with_context(|| format!("calling Raise on {player}"))?;
        Ok(())
    }

    /// Send one transport command. D-Bus errors are returned, never panics:
    /// the card is decorative and a player that vanished mid-click must not
    /// take the shell down with it.
    pub fn control(&self, player: &str, action: Control) -> Result<()> {
        if !player.starts_with(PLAYER_PREFIX) {
            bail!("{player} is not an MPRIS player name");
        }
        self.connection
            .call_method(
                Some(player),
                PLAYER_PATH,
                Some(PLAYER_INTERFACE),
                action.method(),
                &(),
            )
            .with_context(|| format!("calling {} on {player}", action.method()))?;
        Ok(())
    }

    /// Every well-known name under `org.mpris.MediaPlayer2.`.
    fn player_names(&self) -> Result<Vec<String>> {
        let reply = self
            .connection
            .call_method(
                Some(DBUS_NAME),
                DBUS_PATH,
                Some(DBUS_INTERFACE),
                "ListNames",
                &(),
            )
            .context("calling ListNames")?;
        let names: Vec<String> = reply.body().deserialize().context("decoding ListNames")?;
        let mut players: Vec<String> = names
            .into_iter()
            .filter(|name| name.starts_with(PLAYER_PREFIX))
            .collect();
        players.sort();
        players.dedup();
        Ok(players)
    }

    /// `Properties.GetAll` for one interface on the standard player object.
    fn get_all(&self, destination: &str, interface: &str) -> Result<HashMap<String, OwnedValue>> {
        let reply = self
            .connection
            .call_method(
                Some(destination),
                PLAYER_PATH,
                Some(PROPERTIES_INTERFACE),
                "GetAll",
                &(interface,),
            )
            .with_context(|| format!("reading {interface} from {destination}"))?;
        reply
            .body()
            .deserialize()
            .with_context(|| format!("decoding {interface} from {destination}"))
    }
}

/// Build a snapshot from a player's `GetAll` dictionary.
///
/// `None` means "not a card": no metadata dictionary, or a dictionary without
/// a title. That is the aggregator filter, and it is also what keeps a paused
/// browser tab with no media from blanking a real player's title.
fn snapshot_from_properties(
    bus_name: &str,
    properties: &HashMap<String, OwnedValue>,
) -> Option<MediaSnapshot> {
    let metadata: HashMap<String, OwnedValue> = properties
        .get("Metadata")
        .and_then(|value| HashMap::<String, OwnedValue>::try_from(value.clone()).ok())
        .unwrap_or_default();
    let title = metadata
        .get(METADATA_TITLE)
        .and_then(|value| String::try_from(value.clone()).ok())
        .filter(|title| !title.trim().is_empty())?;

    let artists = metadata
        .get(METADATA_ARTIST)
        .map(string_list)
        .unwrap_or_default();
    let album = metadata
        .get(METADATA_ALBUM)
        .and_then(|value| String::try_from(value.clone()).ok())
        .filter(|album| !album.trim().is_empty());
    let art_url = [METADATA_ART_URL, "artUrl"]
        .iter()
        .find_map(|key| metadata.get(*key))
        .and_then(|value| String::try_from(value.clone()).ok())
        .filter(|url| !url.trim().is_empty());
    let length_us = metadata.get(METADATA_LENGTH).and_then(microseconds);

    let can_control = properties
        .get("CanControl")
        .map(boolean_value)
        .unwrap_or(true);
    let status = properties
        .get("PlaybackStatus")
        .and_then(|value| String::try_from(value.clone()).ok())
        .map(|value| PlaybackStatus::parse(&value))
        .unwrap_or(PlaybackStatus::Stopped);

    Some(MediaSnapshot {
        player: bus_name.to_string(),
        identity: display_name(bus_name),
        status,
        title,
        artists,
        album,
        art_url,
        length_us,
        can_play: can_control && flag(properties, "CanPlay"),
        can_pause: can_control && flag(properties, "CanPause"),
        can_go_next: can_control && flag(properties, "CanGoNext"),
        can_go_previous: can_control && flag(properties, "CanGoPrevious"),
        can_raise: false,
    })
}

/// Pick the card's player: Playing, then Paused, then Stopped; bus name breaks
/// ties so the choice does not flicker with `ListNames` order.
fn best_player(candidates: Vec<MediaSnapshot>) -> Option<MediaSnapshot> {
    candidates.into_iter().min_by(|a, b| {
        a.status
            .cmp(&b.status)
            .then_with(|| a.player.cmp(&b.player))
    })
}

/// `playerctld` mirrors whichever player is active; showing both would paint
/// the same track twice, so its aggregate entry is never eligible.
fn is_aggregator(bus_name: &str) -> bool {
    bus_name == "org.mpris.MediaPlayer2.playerctld"
}

/// The bus name with the MPRIS prefix removed, used when `Identity` is absent.
fn display_name(bus_name: &str) -> String {
    bus_name
        .strip_prefix(PLAYER_PREFIX)
        .unwrap_or(bus_name)
        .to_string()
}

fn flag(properties: &HashMap<String, OwnedValue>, name: &str) -> bool {
    properties.get(name).map(boolean_value).unwrap_or(false)
}

fn boolean_value(value: &OwnedValue) -> bool {
    bool::try_from(value.clone()).unwrap_or(false)
}

fn text(properties: &HashMap<String, OwnedValue>, name: &str) -> Option<String> {
    properties
        .get(name)
        .and_then(|value| String::try_from(value.clone()).ok())
        .filter(|text| !text.trim().is_empty())
}

/// `xesam:artist` is specified as `as`, but several web players publish a
/// single string. Accept both; an unusable value yields an empty list.
fn string_list(value: &OwnedValue) -> Vec<String> {
    if let Ok(list) = Vec::<String>::try_from(value.clone()) {
        return list
            .into_iter()
            .filter(|artist| !artist.trim().is_empty())
            .collect();
    }
    if let Ok(single) = String::try_from(value.clone())
        && !single.trim().is_empty()
    {
        return vec![single];
    }
    Vec::new()
}

/// `m:length` is specified as `x` (int64 microseconds). Accept the unsigned
/// and 32-bit spellings some players use; a negative value is not a length.
fn microseconds(value: &OwnedValue) -> Option<u64> {
    u64::try_from(value.clone())
        .ok()
        .or_else(|| {
            i64::try_from(value.clone())
                .ok()
                .and_then(|length| u64::try_from(length).ok())
        })
        .or_else(|| u32::try_from(value.clone()).ok().map(u64::from))
        .or_else(|| {
            i32::try_from(value.clone())
                .ok()
                .and_then(|length| u64::try_from(length).ok())
        })
}

/// An action queued to the MPRIS poller thread.
enum WatchCommand {
    Control(String, Control),
    Raise(String),
}

/// A handle to the poller's transport queue.
pub struct WatchHandle {
    control: std::sync::mpsc::Sender<WatchCommand>,
}

impl WatchHandle {
    /// Queue a transport command. It runs on the poller thread, so the UI
    /// thread never waits on a player. A stopped poller is an error rather
    /// than a panic.
    pub fn control(&self, player: &str, action: Control) -> Result<()> {
        self.control
            .send(WatchCommand::Control(player.to_string(), action))
            .map_err(|_| anyhow::anyhow!("the MPRIS poller has stopped"))
    }

    /// Queue `org.mpris.MediaPlayer2.Raise()` for `player`.
    pub fn raise(&self, player: &str) -> Result<()> {
        self.control
            .send(WatchCommand::Raise(player.to_string()))
            .map_err(|_| anyhow::anyhow!("the MPRIS poller has stopped"))
    }
}

/// Poll the session bus on a background thread and report changes.
///
/// `report` runs on the poller thread with the full snapshot (or `None` when
/// there is no eligible player) and only when the answer changes. The shell
/// uses that thread to decode album art as well, which is why the callback is
/// not restricted to a channel.
///
/// Transport commands arrive through [`WatchHandle::control`] and are handled
/// between polls, so a click never blocks and never opens a second bus
/// connection.
pub fn spawn_watch<F>(interval: Duration, mut report: F) -> Result<WatchHandle>
where
    F: FnMut(Option<MediaSnapshot>) + Send + 'static,
{
    let interval = interval.max(Duration::from_millis(100));
    let (control, receiver) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("aurora-mpris".to_string())
        .spawn(move || watch_loop(interval, &mut report, receiver))
        .context("starting the MPRIS poller")?;
    Ok(WatchHandle { control })
}

fn watch_loop(
    interval: Duration,
    report: &mut impl FnMut(Option<MediaSnapshot>),
    receiver: std::sync::mpsc::Receiver<WatchCommand>,
) {
    let mut client: Option<MprisClient> = None;
    let mut connect_error_logged = false;
    let mut last: Option<Option<MediaSnapshot>> = None;
    let mut next_poll = Instant::now();

    loop {
        let mut control_received = false;
        loop {
            match receiver.try_recv() {
                Ok(WatchCommand::Control(player, action)) => {
                    control_received = true;
                    if let Some(client) = client.as_ref()
                        && let Err(err) = client.control(&player, action)
                    {
                        eprintln!("MPRIS {} failed: {err:#}", action.label());
                    }
                }
                Ok(WatchCommand::Raise(player)) => {
                    control_received = true;
                    if let Some(client) = client.as_ref()
                        && let Err(err) = client.raise(&player)
                    {
                        eprintln!("MPRIS raise failed: {err:#}");
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }
        // A click should show its result on the next frame, not after the rest
        // of the one-second interval.
        if control_received {
            next_poll = Instant::now();
        }

        if Instant::now() >= next_poll {
            if client.is_none() {
                match MprisClient::connect(None) {
                    Ok(connected) => {
                        client = Some(connected);
                        connect_error_logged = false;
                    }
                    Err(err) => {
                        if !connect_error_logged {
                            eprintln!("MPRIS unavailable: {err:#}");
                            connect_error_logged = true;
                        }
                    }
                }
            }
            let polled = client.as_ref().map(MprisClient::snapshot);
            match polled {
                Some(Ok(snapshot)) => {
                    if last.as_ref() != Some(&snapshot) {
                        report(snapshot.clone());
                        last = Some(snapshot);
                    }
                }
                Some(Err(err)) => {
                    // A bus that went away is not a player that stopped: drop
                    // the connection so the next tick retries, and clear the
                    // card instead of leaving a stale track on screen.
                    eprintln!("MPRIS poll failed: {err:#}");
                    client = None;
                    if last.as_ref() != Some(&None) {
                        report(None);
                        last = Some(None);
                    }
                }
                None => {
                    if last.as_ref() != Some(&None) {
                        report(None);
                        last = Some(None);
                    }
                }
            }
            // Active players poll at the caller's cadence; an idle desktop with
            // no player backs off to 2 s so the background thread does not wake
            // the CPU 40 times per second while idle.
            let idle_period = if last.as_ref().and_then(|s| s.as_ref()).is_some() {
                interval
            } else {
                interval.max(Duration::from_secs(2))
            };
            next_poll = Instant::now() + idle_period;
        }

        let wait = next_poll.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(wait) {
            Ok(WatchCommand::Control(player, action)) => {
                if let Some(client) = client.as_ref()
                    && let Err(err) = client.control(&player, action)
                {
                    eprintln!("MPRIS {} failed: {err:#}", action.label());
                }
                next_poll = Instant::now();
            }
            Ok(WatchCommand::Raise(player)) => {
                if let Some(client) = client.as_ref()
                    && let Err(err) = client.raise(&player)
                {
                    eprintln!("MPRIS raise failed: {err:#}");
                }
                next_poll = Instant::now();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn owned(value: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(value).expect("a value")
    }

    fn text_value(value: &str) -> OwnedValue {
        owned(Value::from(value.to_string()))
    }

    fn bool_value(value: bool) -> OwnedValue {
        owned(Value::from(value))
    }

    /// The `{sv}` dictionary `Metadata` carries, in the spelling the bus uses.
    fn metadata(entries: Vec<(&'static str, Value<'static>)>) -> OwnedValue {
        let map: HashMap<String, Value<'static>> = entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        owned(Value::from(map))
    }

    /// The `GetAll` dictionary a player publishes for the properties these
    /// tests exercise.
    fn properties(
        status: &str,
        metadata: OwnedValue,
        can: [bool; 4],
    ) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        map.insert("PlaybackStatus".to_string(), text_value(status));
        map.insert("Metadata".to_string(), metadata);
        map.insert("CanPlay".to_string(), bool_value(can[0]));
        map.insert("CanPause".to_string(), bool_value(can[1]));
        map.insert("CanGoNext".to_string(), bool_value(can[2]));
        map.insert("CanGoPrevious".to_string(), bool_value(can[3]));
        map.insert("CanControl".to_string(), bool_value(true));
        map
    }

    #[test]
    fn metadata_is_decoded_into_the_card_fields() {
        let map = properties(
            "Playing",
            metadata(vec![
                (METADATA_TITLE, Value::from("Glass Horizon".to_string())),
                (
                    METADATA_ARTIST,
                    Value::from(vec![
                        "Aurora Sessions".to_string(),
                        "The Studio".to_string(),
                    ]),
                ),
                (METADATA_ALBUM, Value::from("Aurora Sessions".to_string())),
                (
                    METADATA_ART_URL,
                    Value::from("file:///tmp/cover.png".to_string()),
                ),
                (METADATA_LENGTH, Value::from(215_000_000i64)),
            ]),
            [true, true, true, false],
        );
        let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.mock", &map)
            .expect("a player with a title is eligible");
        assert_eq!(snapshot.title, "Glass Horizon");
        assert_eq!(snapshot.artists, ["Aurora Sessions", "The Studio"]);
        assert_eq!(snapshot.album.as_deref(), Some("Aurora Sessions"));
        assert_eq!(snapshot.art_url.as_deref(), Some("file:///tmp/cover.png"));
        assert_eq!(snapshot.length_us, Some(215_000_000));
        assert_eq!(snapshot.status, PlaybackStatus::Playing);
        assert!(snapshot.can_play && snapshot.can_pause && snapshot.can_go_next);
        assert!(!snapshot.can_go_previous);
        assert_eq!(snapshot.identity, "mock");
        assert_eq!(
            snapshot.subtitle(),
            "Aurora Sessions, The Studio · Aurora Sessions"
        );
    }

    #[test]
    fn a_single_string_artist_is_accepted() {
        let map = properties(
            "Paused",
            metadata(vec![
                (METADATA_TITLE, Value::from("Night Drive".to_string())),
                (METADATA_ARTIST, Value::from("Aurora Sessions".to_string())),
            ]),
            [true, true, false, false],
        );
        let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.web", &map)
            .expect("a string artist is still metadata");
        assert_eq!(snapshot.artists, ["Aurora Sessions"]);
        assert_eq!(snapshot.subtitle(), "Aurora Sessions");
    }

    #[test]
    fn an_artist_equal_to_the_album_is_not_repeated() {
        let map = properties(
            "Playing",
            metadata(vec![
                (METADATA_TITLE, Value::from("Glass Horizon".to_string())),
                (METADATA_ARTIST, Value::from("Aurora Sessions".to_string())),
                (METADATA_ALBUM, Value::from("Aurora Sessions".to_string())),
            ]),
            [true, true, false, false],
        );
        let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.mock", &map)
            .expect("a title is present");
        assert_eq!(snapshot.subtitle(), "Aurora Sessions");
    }

    #[test]
    fn missing_optional_fields_leave_the_card_usable() {
        let map = properties(
            "Stopped",
            metadata(vec![(METADATA_TITLE, Value::from("Untitled".to_string()))]),
            [true, false, false, false],
        );
        let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.min", &map)
            .expect("a title is the only required metadata");
        assert!(snapshot.artists.is_empty());
        assert_eq!(snapshot.album, None);
        assert_eq!(snapshot.art_url, None);
        assert_eq!(snapshot.length_us, None);
        assert_eq!(snapshot.subtitle(), "");
    }

    #[test]
    fn a_player_without_metadata_is_not_a_card() {
        // `playerctld` mirrors another player; its aggregate entry is either
        // empty or a duplicate and must never be selected.
        let map = properties("Playing", metadata(Vec::new()), [true, true, true, true]);
        assert!(snapshot_from_properties("org.mpris.MediaPlayer2.playerctld", &map).is_none());
        // The same empty dictionary under a normal name is also skipped.
        assert!(snapshot_from_properties("org.mpris.MediaPlayer2.empty", &map).is_none());
    }

    #[test]
    fn an_empty_title_is_not_a_card() {
        let map = properties(
            "Playing",
            metadata(vec![(METADATA_TITLE, Value::from("   ".to_string()))]),
            [true, true, true, true],
        );
        assert!(snapshot_from_properties("org.mpris.MediaPlayer2.blank", &map).is_none());
    }

    #[test]
    fn selection_prefers_playing_then_paused_then_stopped() {
        let snapshot = |name: &str, status: PlaybackStatus| MediaSnapshot {
            player: name.to_string(),
            identity: name.to_string(),
            status,
            title: name.to_string(),
            artists: Vec::new(),
            album: None,
            art_url: None,
            length_us: None,
            can_play: true,
            can_pause: true,
            can_go_next: true,
            can_go_previous: true,
            can_raise: false,
        };
        let playing = snapshot("org.mpris.MediaPlayer2.b", PlaybackStatus::Playing);
        let paused = snapshot("org.mpris.MediaPlayer2.a", PlaybackStatus::Paused);
        let stopped = snapshot("org.mpris.MediaPlayer2.0", PlaybackStatus::Stopped);
        let chosen = best_player(vec![stopped.clone(), paused.clone(), playing.clone()])
            .expect("three candidates");
        assert_eq!(chosen.player, playing.player);

        let chosen = best_player(vec![stopped.clone(), paused.clone()]).expect("two candidates");
        assert_eq!(chosen.player, paused.player);
    }

    #[test]
    fn a_status_tie_is_broken_by_bus_name_not_list_order() {
        let snapshot = |name: &str| MediaSnapshot {
            player: name.to_string(),
            identity: name.to_string(),
            status: PlaybackStatus::Playing,
            title: name.to_string(),
            artists: Vec::new(),
            album: None,
            art_url: None,
            length_us: None,
            can_play: true,
            can_pause: true,
            can_go_next: false,
            can_go_previous: false,
            can_raise: false,
        };
        let chosen = best_player(vec![
            snapshot("org.mpris.MediaPlayer2.zeta"),
            snapshot("org.mpris.MediaPlayer2.alpha"),
        ])
        .expect("two players");
        assert_eq!(chosen.player, "org.mpris.MediaPlayer2.alpha");
    }

    #[test]
    fn no_players_is_none_not_an_error() {
        assert_eq!(best_player(Vec::new()), None);
    }

    #[test]
    fn the_play_pause_capability_follows_the_state() {
        let mut snapshot = MediaSnapshot {
            player: "org.mpris.MediaPlayer2.mock".to_string(),
            identity: "mock".to_string(),
            status: PlaybackStatus::Playing,
            title: "Glass Horizon".to_string(),
            artists: Vec::new(),
            album: None,
            art_url: None,
            length_us: None,
            can_play: false,
            can_pause: true,
            can_go_next: false,
            can_go_previous: false,
            can_raise: false,
        };
        assert!(snapshot.allows(Control::PlayPause));
        snapshot.status = PlaybackStatus::Paused;
        assert!(!snapshot.allows(Control::PlayPause));
        snapshot.can_play = true;
        assert!(snapshot.allows(Control::PlayPause));
        assert!(!snapshot.allows(Control::Next));
    }

    #[test]
    fn can_control_false_disables_every_transport_button() {
        let mut map = properties(
            "Playing",
            metadata(vec![(
                METADATA_TITLE,
                Value::from("Glass Horizon".to_string()),
            )]),
            [true, true, true, true],
        );
        map.insert("CanControl".to_string(), bool_value(false));
        let snapshot = snapshot_from_properties("org.mpris.MediaPlayer2.locked", &map)
            .expect("metadata is still painted");
        assert!(!snapshot.can_play);
        assert!(!snapshot.can_pause);
        assert!(!snapshot.can_go_next);
        assert!(!snapshot.can_go_previous);
    }

    #[test]
    fn unknown_status_is_stopped() {
        assert_eq!(PlaybackStatus::parse("Buffering"), PlaybackStatus::Stopped);
        assert_eq!(PlaybackStatus::parse("Playing"), PlaybackStatus::Playing);
    }

    #[test]
    fn lengths_in_the_spellings_players_use_are_accepted() {
        assert_eq!(microseconds(&owned(Value::from(1_000i64))), Some(1_000));
        assert_eq!(microseconds(&owned(Value::from(2_000u64))), Some(2_000));
        assert_eq!(microseconds(&owned(Value::from(3_000i32))), Some(3_000));
        assert_eq!(microseconds(&owned(Value::from(4_000u32))), Some(4_000));
        assert_eq!(microseconds(&owned(Value::from(-1i64))), None);
        assert_eq!(microseconds(&text_value("long")), None);
    }

    #[test]
    fn aggregator_detection_is_specific_to_playerctld() {
        assert!(is_aggregator("org.mpris.MediaPlayer2.playerctld"));
        assert!(!is_aggregator("org.mpris.MediaPlayer2.playerctld-extra"));
        assert!(!is_aggregator("org.mpris.MediaPlayer2.mock"));
    }

    #[test]
    fn the_display_name_falls_back_to_the_bus_suffix() {
        assert_eq!(display_name("org.mpris.MediaPlayer2.vlc"), "vlc");
        assert_eq!(display_name("unexpected"), "unexpected");
    }
}
