use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::library::scanner::holds;
use crate::settings::Place;

/// Previous restarts the video after this much of it has played.
const RESTART_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueItem {
    Library(i64),
    /// Opened or dropped, and not part of the library.
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Identifies the entry, because a file can be in the queue twice.
    pub id: u64,
    pub item: QueueItem,
    pub name: String,
    /// In milliseconds. Zero if unknown.
    pub length: i64,
    pub available: bool,
    /// Its drive and path. `None` for a file outside the library.
    pub place: Option<Place>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::One,
            Self::One => Self::All,
            Self::All => Self::Off,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Back {
    Restart,
    To(u64),
}

/// What plays now and next. It is a copy, so changing it does not change a playlist.
#[derive(Default)]
pub struct Queue {
    entries: Vec<Entry>,
    current: Option<u64>,
    /// Where the current entry was, for when it is removed while it plays.
    place: usize,
    pub repeat: Repeat,
    /// The order before random mode. `None` when it is off.
    original: Option<Vec<u64>>,
    /// Folders that random mode leaves out.
    left_out: Vec<Place>,
    /// The entries from those folders, until random mode is off.
    held: Vec<Entry>,
    last_id: u64,
}

impl Queue {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.iter().find(|e| Some(e.id) == self.current)
    }

    pub fn is_shuffled(&self) -> bool {
        self.original.is_some()
    }

    /// Replaces the queue. In random mode, `start` comes first and the rest is mixed.
    pub fn set(&mut self, entries: Vec<Entry>, start: usize) {
        self.entries.clear();
        self.held.clear();
        let shuffled = self.original.take().is_some();
        self.add(entries);
        self.current = self.entries.get(start).map(|e| e.id);
        self.place = start;
        if shuffled {
            self.start_random();
        }
    }

    /// Turns random mode on and replaces the queue with the available entries, from any of
    /// them. Turning it off gives the order they came in.
    pub fn set_random(&mut self, mut entries: Vec<Entry>) {
        entries.retain(|e| e.available);
        self.original = None;
        self.entries.clear();
        self.held.clear();
        self.current = None;
        self.add(entries);
        self.start_random();
        self.current = self.entries.first().map(|e| e.id);
        self.place = 0;
    }

    pub fn add(&mut self, entries: Vec<Entry>) {
        for mut entry in entries {
            self.last_id += 1;
            entry.id = self.last_id;
            if let Some(original) = &mut self.original {
                original.push(entry.id);
            }
            self.entries.push(entry);
        }
    }

    pub fn clear(&mut self) {
        self.set(Vec::new(), 0);
    }

    pub fn go_to(&mut self, id: u64) {
        if let Some(place) = self.entries.iter().position(|e| e.id == id) {
            self.current = Some(id);
            self.place = place;
        }
    }

    /// What plays when the current video ends by itself.
    pub fn after_end(&self) -> Option<u64> {
        match self.repeat {
            Repeat::One if self.current().is_some_and(|e| e.available) => self.current,
            _ => self.next(),
        }
    }

    /// The next one that can be played, even when repeating one video.
    pub fn next(&self) -> Option<u64> {
        let from = match self.position() {
            Some(place) => place + 1,
            // The current one was removed, so the next one took its place.
            None => self.place,
        };
        let from = from.min(self.entries.len());
        let (before, after) = self.entries.split_at(from);
        let wrapped = if self.repeat == Repeat::All {
            before
        } else {
            &[]
        };
        after
            .iter()
            .chain(wrapped)
            .find(|e| e.available)
            .map(|e| e.id)
    }

    pub fn back(&self, played: Duration) -> Back {
        if played > RESTART_AFTER {
            return Back::Restart;
        }
        let from = self.position().unwrap_or(self.place);
        let before = self.entries[..from.min(self.entries.len())].iter().rev();
        match before.filter(|e| e.available).map(|e| e.id).next() {
            Some(id) => Back::To(id),
            None => Back::Restart,
        }
    }

    /// Random mode: puts the current video first and mixes all the others, so each plays once.
    /// Turning it off puts the original order back.
    pub fn set_shuffled(&mut self, on: bool) {
        if on == self.is_shuffled() {
            return;
        }
        if on {
            self.start_random();
        } else if let Some(original) = self.original.take() {
            self.entries.append(&mut self.held);
            self.entries
                .sort_by_key(|e| original.iter().position(|id| *id == e.id));
            self.place = self.position().unwrap_or(0);
        }
    }

    /// Changes which folders random mode leaves out, also in the list that plays now.
    pub fn set_left_out(&mut self, folders: Vec<Place>) {
        let on = self.is_shuffled();
        self.set_shuffled(false);
        self.left_out = folders;
        self.set_shuffled(on);
    }

    /// The current entry stays first. If every entry is in a folder that is left out, that
    /// folder was chosen on purpose, so all of them play.
    fn start_random(&mut self) {
        self.original = Some(self.ids());
        let current = self.position().map(|p| self.entries.remove(p));
        let left_out = |e: &Entry| {
            e.place.as_ref().is_some_and(|(drive, path)| {
                let mut folders = self.left_out.iter();
                folders.any(|(d, folder)| d == drive && holds(folder, path))
            })
        };
        if !self.entries.iter().chain(&current).all(left_out) {
            self.held = self.entries.extract_if(.., |e| left_out(e)).collect();
        }
        self.mix(0);
        self.entries.splice(0..0, current);
        self.place = 0;
    }

    pub fn remove(&mut self, id: u64) {
        if let Some(place) = self.entries.iter().position(|e| e.id == id) {
            self.entries.remove(place);
            if place < self.place {
                self.place -= 1;
            }
        }
    }

    /// Moves an entry to a place counted after it was taken out.
    pub fn move_to(&mut self, id: u64, to: usize) {
        if let Some(from) = self.entries.iter().position(|e| e.id == id) {
            let entry = self.entries.remove(from);
            self.entries.insert(to.min(self.entries.len()), entry);
            self.place = self.position().unwrap_or(self.place);
        }
    }

    pub fn sort_by(&mut self, order: impl FnMut(&Entry, &Entry) -> std::cmp::Ordering) {
        self.entries.sort_by(order);
        self.place = self.position().unwrap_or(0);
    }

    /// Updates every entry, for when drives or files change.
    pub fn update(&mut self, change: impl FnMut(&mut Entry)) {
        self.entries
            .iter_mut()
            .chain(&mut self.held)
            .for_each(change);
    }

    fn position(&self) -> Option<usize> {
        self.entries.iter().position(|e| Some(e.id) == self.current)
    }

    fn ids(&self) -> Vec<u64> {
        self.entries.iter().map(|e| e.id).collect()
    }

    fn mix(&mut self, from: usize) {
        let mut seed = seed();
        let rest = self.entries.get_mut(from..).unwrap_or_default();
        for i in (1..rest.len()).rev() {
            rest.swap(i, (random(&mut seed) % (i as u64 + 1)) as usize);
        }
    }
}

fn seed() -> u64 {
    let clock = SystemTime::now().duration_since(UNIX_EPOCH);
    clock.map_or(1, |d| d.as_nanos() as u64) | 1
}

/// xorshift64, which is random enough for this.
fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}
