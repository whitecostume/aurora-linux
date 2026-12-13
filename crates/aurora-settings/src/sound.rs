use std::{
    fs,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// One ALSA card from `/proc/asound/cards`.
#[derive(PartialEq, Eq)]
pub struct SoundCard {
    pub index: String,
    pub name: String,
}

#[derive(Default, PartialEq, Eq)]
struct Snapshot {
    cards: Vec<SoundCard>,
    sink: Option<(String, u8, bool)>,
}

impl Snapshot {
    fn read() -> Self {
        let cards = fs::read_to_string("/proc/asound/cards")
            .map(|text| text.lines().filter_map(parse_card).collect())
            .unwrap_or_default();
        let audio = aurora_audio::Audio::new();
        let sink = audio
            .status()
            .ok()
            .and_then(|level| Some((audio.sink_name().ok()?, level.volume, level.muted)));
        Self { cards, sink }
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

    pub fn refresh(&mut self) {
        // Use one worker so an unresponsive audio service cannot stall input
        // or accumulate a new wpctl process on every poll.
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
