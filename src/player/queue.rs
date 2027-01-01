use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::library::scanner::holds;
use crate::settings::Place;

/// Previous restarts the video after this much of it has played.
const RESTART_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The owner put it in the queue. It stays until they take it out or clear the queue.
    pub added: bool,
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

    /// Plays `start` and replaces the list around it. The videos the owner added stay: the
    /// ones that still have to play come right after it. In random mode, the rest is mixed.
    pub fn set(&mut self, mut entries: Vec<Entry>, start: usize) {
        let shuffled = self.original.take().is_some();
        self.held.clear();
        if start >= entries.len() {
            return self.clear_keeping(shuffled, true);
        }
        let (mut done, mut rest) = self.take_added(true);
        // The chosen video may be one of them. Then the queue goes on from there.
        let chosen = entries[start].item.clone();
        let same = |e: &Entry| e.item == chosen;
        let own = if let Some(n) = rest.iter().position(same) {
            let after = rest.split_off(n + 1);
            let own = rest.pop();
            done.append(&mut rest);
            rest = after;
            own
        } else if let Some(n) = done.iter().rposition(same) {
            let mut after = done.split_off(n + 1);
            after.append(&mut rest);
            rest = after;
            done.pop()
        } else {
            None
        };
        let mut after = entries.split_off(start + 1);
        let current = self.with_id(entries.remove(start));
        let current = own.unwrap_or(current);
        // A video the owner added does not play a second time as part of the list.
        for list in [&mut entries, &mut after] {
            let added = |e: &Entry| done.iter().chain(&rest).any(|own| own.item == e.item);
            list.retain(|e| e.item != chosen && !added(e));
        }
        self.current = Some(current.id);
        for entry in entries {
            let entry = self.with_id(entry);
            self.entries.push(entry);
        }
        self.entries.append(&mut done);
        self.entries.push(current);
        self.entries.append(&mut rest);
        for entry in after {
            let entry = self.with_id(entry);
            self.entries.push(entry);
        }
        self.place = self.position().unwrap_or(0);
        if shuffled {
            self.start_random(true);
        }
    }

    /// Turns random mode on and plays the available entries, starting with any of them.
    /// Turning it off gives the order they came in.
    pub fn set_random(&mut self, mut entries: Vec<Entry>) {
        entries.retain(|e| e.available);
        let kept: Vec<usize> = (0..entries.len())
            .filter(|n| !self.leaves_out(&entries[*n]))
            .collect();
        let any = random(&mut seed()) as usize;
        let start = match kept.len() {
            0 => any % entries.len().max(1),
            count => kept[any % count],
        };
        self.original = Some(Vec::new());
        self.set(entries, start);
    }

    /// Adds what the owner chose. It plays after the current video and after what they added
    /// before it. Gives the first new entry.
    pub fn add(&mut self, entries: Vec<Entry>) -> Option<u64> {
        let from = self.after_current(true);
        let own = self.entries[from..].iter().take_while(|e| e.added).count();
        let first = self.last_id + 1;
        for (at, entry) in (from + own..).zip(entries) {
            let mut entry = self.with_id(entry);
            entry.added = true;
            if let Some(original) = &mut self.original {
                let before = at.checked_sub(1).map(|n| self.entries[n].id);
                let place = original.iter().position(|id| Some(*id) == before);
                original.insert(place.map_or(0, |p| p + 1), entry.id);
            }
            self.entries.insert(at, entry);
        }
        (self.last_id >= first).then_some(first)
    }

    /// Empties it, also of what the owner added. What plays goes on.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.clear_keeping(self.is_shuffled(), true);
    }

    /// Nothing plays any more. Only what the owner added stays. The one that played comes next,
    /// unless it was finished.
    pub fn stop(&mut self, finished: bool) {
        self.clear_keeping(self.is_shuffled(), finished);
    }

    /// What the owner added, and how many of those played already, as `stop` would leave it.
    pub fn added(&self, finished: bool) -> (Vec<QueueItem>, usize) {
        let next = self.after_current(finished);
        let added = |entries: &[Entry]| entries.iter().filter(|e| e.added).count();
        let items = self.entries.iter().filter(|e| e.added);
        (
            items.map(|e| e.item.clone()).collect(),
            added(&self.entries[..next]),
        )
    }

    /// Puts back what the owner added the last time the app was open.
    pub fn restore(&mut self, entries: Vec<Entry>, played: usize) {
        self.place = 0;
        self.add(entries);
        self.place = played.min(self.entries.len());
    }

    /// What plays when the owner goes on with the queue after nothing played.
    pub fn resume(&self) -> Option<u64> {
        let first = || self.entries.iter().find(|e| e.available).map(|e| e.id);
        self.next().or_else(first)
    }

    fn clear_keeping(&mut self, shuffled: bool, finished: bool) {
        let (mut done, mut rest) = self.take_added(finished);
        self.held.clear();
        self.place = done.len();
        self.entries.append(&mut done);
        self.entries.append(&mut rest);
        self.current = None;
        self.original = shuffled.then(|| self.ids());
    }

    /// Where the videos begin that still have to play.
    fn after_current(&self, finished: bool) -> usize {
        let next = self
            .position()
            .map_or(self.place, |p| p + finished as usize);
        next.min(self.entries.len())
    }

    /// Empties the list, and gives what the owner added: what played already, and the others.
    fn take_added(&mut self, finished: bool) -> (Vec<Entry>, Vec<Entry>) {
        let next = self.after_current(finished);
        let mut rest = self.entries.split_off(next);
        let mut done = std::mem::take(&mut self.entries);
        done.retain(|e| e.added);
        rest.retain(|e| e.added);
        (done, rest)
    }

    fn with_id(&mut self, mut entry: Entry) -> Entry {
        self.last_id += 1;
        entry.id = self.last_id;
        entry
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
            self.start_random(false);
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

    /// The current entry stays first. With `keep_added`, what the owner added keeps its order
    /// around it. If every other entry is in a folder that is left out, that folder was chosen
    /// on purpose, so all of them play.
    fn start_random(&mut self, keep_added: bool) {
        self.original = Some(self.ids());
        let current = self.current;
        let stays = |e: &mut Entry| Some(e.id) == current || keep_added && e.added;
        let front: Vec<Entry> = self.entries.extract_if(.., stays).collect();
        let mut listed = self.entries.iter().chain(&front).filter(|e| !e.added);
        if !listed.all(|e| self.leaves_out(e)) {
            let all = std::mem::take(&mut self.entries);
            (self.held, self.entries) = all.into_iter().partition(|e| self.leaves_out(e));
        }
        self.mix(0);
        self.entries.splice(0..0, front);
        self.place = self.position().unwrap_or(0);
    }

    /// Random mode never leaves out what the owner added.
    fn leaves_out(&self, entry: &Entry) -> bool {
        !entry.added
            && entry.place.as_ref().is_some_and(|(drive, path)| {
                let mut folders = self.left_out.iter();
                folders.any(|(d, folder)| d == drive && holds(folder, path))
            })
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
