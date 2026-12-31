//! The keyboard screen: every key, and what it does.

use std::rc::Rc;

use slint::VecModel;
use slint::platform::Key;

use super::App;
use crate::ui::{DialogKind, KeyCap, KeyUse};

/// Where a shortcut works.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Everywhere,
    Player,
    Library,
}
use Place::{Everywhere, Library, Player};

/// The key, what is held with it, where it works, the words on the key, and all of it.
type Shortcut = (
    &'static str,
    &'static str,
    Place,
    &'static str,
    &'static str,
);

#[rustfmt::skip]
const SHORTCUTS: &[Shortcut] = &[
    ("Space", "", Everywhere, "Play or pause", "Play or pause"),
    ("N", "", Everywhere, "Next", "Next"),
    ("P", "", Everywhere, "Previous", "Previous"),
    ("P", "Ctrl", Everywhere, "Settings", "Settings"),
    ("P", "Ctrl+Alt", Everywhere, "Unpin", "Unpin, and make copies clickable, from any app"),
    ("F", "", Player, "Full screen", "Fullscreen"),
    ("F11", "", Everywhere, "Full screen", "Fullscreen"),
    ("Esc", "", Everywhere, "Close", "Leave fullscreen, or close"),
    ("Left", "", Library, "Move", "Choose the video to the left"),
    ("Left", "Shift", Everywhere, "", "Back 3 seconds"),
    ("Left", "Alt", Everywhere, "", "Back 10 seconds"),
    ("Left", "Ctrl", Everywhere, "", "Back 1 minute"),
    ("Left", "Ctrl+Alt", Everywhere, "", "Back 5 minutes"),
    ("Right", "", Library, "Move", "Choose the video to the right"),
    ("Right", "Shift", Everywhere, "", "Forward 3 seconds"),
    ("Right", "Alt", Everywhere, "", "Forward 10 seconds"),
    ("Right", "Ctrl", Everywhere, "", "Forward 1 minute"),
    ("Right", "Ctrl+Alt", Everywhere, "", "Forward 5 minutes"),
    ("Up", "", Player, "Volume up", "Volume up"),
    ("Up", "", Library, "", "Choose the video above"),
    ("Up", "Ctrl", Everywhere, "", "Volume up"),
    ("Down", "", Player, "Volume down", "Volume down"),
    ("Down", "", Library, "", "Choose the video below"),
    ("Down", "Ctrl", Everywhere, "", "Volume down"),
    ("Enter", "", Library, "Play", "Play the chosen video"),
    ("M", "", Everywhere, "Mute", "Mute"),
    ("=", "", Everywhere, "Normal speed", "Normal speed"),
    ("=", "Shift", Everywhere, "", "Faster"),
    ("-", "", Everywhere, "Slower", "Slower"),
    ("[", "", Everywhere, "Slightly slower", "A little slower"),
    ("]", "", Everywhere, "Slightly faster", "A little faster"),
    ("E", "", Everywhere, "Next frame", "Next frame"),
    ("S", "", Everywhere, "Stop", "Stop"),
    ("T", "", Everywhere, "Show time", "Show the time"),
    ("B", "", Everywhere, "Audio track", "Next audio track"),
    ("V", "", Everywhere, "Subtitle track", "Next subtitle track"),
    ("V", "Alt", Everywhere, "", "Previous subtitle track"),
    ("V", "Shift", Everywhere, "", "Subtitles on or off"),
    ("J", "", Everywhere, "Sound earlier", "Sound earlier"),
    ("K", "", Everywhere, "Sound later", "Sound later"),
    ("G", "", Everywhere, "Subtitle earlier", "Subtitles earlier"),
    ("H", "", Everywhere, "Subtitle later", "Subtitles later"),
    ("A", "", Player, "Fit or fill", "Fit or fill the window"),
    ("A", "Shift", Everywhere, "", "Next speaker"),
    ("C", "", Player, "Fit or fill", "Fit or fill the window"),
    ("R", "", Everywhere, "Random", "Random on or off"),
    ("X", "", Everywhere, "Random", "Random on or off"),
    ("X", "", Library, "", "Play the page in random order"),
    ("L", "", Everywhere, "Repeat", "Repeat the video, the queue, or nothing"),
    ("L", "Ctrl", Player, "", "Queue"),
    ("Y", "", Everywhere, "Like", "Like"),
    ("O", "Ctrl", Everywhere, "Open file", "Open file"),
    ("I", "Ctrl", Everywhere, "File details", "File details"),
    ("Q", "Ctrl", Everywhere, "Exit", "Exit"),
    ("Menu", "", Everywhere, "Menu", "Main menu"),
];

/// Where a row starts, its distance from the top, and its keys with their widths. The unit is
/// one letter key. A key without a name is a gap.
type Row = (f32, f32, &'static [(&'static str, f32)]);

#[rustfmt::skip]
const ROWS: &[Row] = &[
    (0.0, 0.0, &[
        ("Esc", 1.0), ("", 1.0), ("F1", 1.0), ("F2", 1.0), ("F3", 1.0), ("F4", 1.0), ("", 0.5),
        ("F5", 1.0), ("F6", 1.0), ("F7", 1.0), ("F8", 1.0), ("", 0.5),
        ("F9", 1.0), ("F10", 1.0), ("F11", 1.0), ("F12", 1.0),
    ]),
    (0.0, 1.25, &[
        ("`", 1.0), ("1", 1.0), ("2", 1.0), ("3", 1.0), ("4", 1.0), ("5", 1.0), ("6", 1.0),
        ("7", 1.0), ("8", 1.0), ("9", 1.0), ("0", 1.0), ("-", 1.0), ("=", 1.0),
        ("Backspace", 2.0), ("", 0.25), ("Insert", 1.0), ("Home", 1.0), ("Page up", 1.0),
    ]),
    (0.0, 2.25, &[
        ("Tab", 1.5), ("Q", 1.0), ("W", 1.0), ("E", 1.0), ("R", 1.0), ("T", 1.0), ("Y", 1.0),
        ("U", 1.0), ("I", 1.0), ("O", 1.0), ("P", 1.0), ("[", 1.0), ("]", 1.0), ("\\", 1.5),
        ("", 0.25), ("Delete", 1.0), ("End", 1.0), ("Page down", 1.0),
    ]),
    (0.0, 3.25, &[
        ("Caps lock", 1.75), ("A", 1.0), ("S", 1.0), ("D", 1.0), ("F", 1.0), ("G", 1.0),
        ("H", 1.0), ("J", 1.0), ("K", 1.0), ("L", 1.0), (";", 1.0), ("'", 1.0), ("Enter", 2.25),
    ]),
    (0.0, 4.25, &[
        ("Shift", 2.25), ("Z", 1.0), ("X", 1.0), ("C", 1.0), ("V", 1.0), ("B", 1.0), ("N", 1.0),
        ("M", 1.0), (",", 1.0), (".", 1.0), ("/", 1.0), ("Shift", 2.75), ("", 1.25), ("Up", 1.0),
    ]),
    (0.0, 5.25, &[
        ("Ctrl", 1.25), ("Win", 1.25), ("Alt", 1.25), ("Space", 6.25), ("Alt", 1.25),
        ("Win", 1.25), ("Menu", 1.25), ("Ctrl", 1.25), ("", 0.25),
        ("Left", 1.0), ("Down", 1.0), ("Right", 1.0),
    ]),
];

/// What a key does by itself comes first. Ctrl, Shift, and Alt list everything they are held for.
fn uses(name: &str) -> Vec<&'static Shortcut> {
    let mut found: Vec<_> = SHORTCUTS
        .iter()
        .filter(|(key, held, ..)| *key == name || held.split('+').any(|h| h == name))
        .collect();
    found.sort_by_key(|(_, held, ..)| !held.is_empty());
    found
}

fn cap(name: &'static str, (x, y, w): (f32, f32, f32)) -> KeyCap {
    let uses = uses(name);
    // A key that is only held has no color of its own.
    let own: Vec<_> = uses.iter().filter(|u| u.0 == name).collect();
    let alone = own.iter().filter(|u| u.1.is_empty());
    let mut places: Vec<_> = alone.map(|u| u.2).collect();
    let held = places.is_empty();
    if held {
        places.extend(own.first().map(|u| u.2));
    }
    let place = |i: usize| places.get(i).map_or(-1, |p| *p as i32);
    let words = own.first().map_or(String::new(), |u| match u.1 {
        "" => u.3.into(),
        held => format!("{held}: {}", u.3),
    });
    let lines = uses.iter().map(|(key, held, place, _, text)| KeyUse {
        keys: match *held {
            "" => (*key).into(),
            held => format!("{held}+{key}").into(),
        },
        text: (*text).into(),
        place: *place as i32,
    });
    KeyCap {
        x,
        y,
        w,
        name: name.into(),
        words: words.into(),
        place: place(0),
        other: place(1),
        held: held && !own.is_empty(),
        uses: Rc::new(VecModel::from_iter(lines)).into(),
    }
}

/// Every key with its place and width.
fn keys() -> impl Iterator<Item = (&'static str, (f32, f32, f32))> {
    ROWS.iter().flat_map(|(start, y, row)| {
        let mut x = *start;
        row.iter().filter_map(move |(name, w)| {
            let at = (x, *y, *w);
            x += w;
            (!name.is_empty()).then_some((*name, at))
        })
    })
}

/// The name on the key that was pressed.
fn pressed(text: &str) -> Option<String> {
    let key = text.chars().next()?;
    let named = [
        (Key::Return, "Enter"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::F11, "F11"),
        (Key::Menu, "Menu"),
        (Key::Control, "Ctrl"),
        (Key::Shift, "Shift"),
        (Key::Alt, "Alt"),
    ];
    if let Some((_, name)) = named.iter().find(|(k, _)| char::from(*k) == key) {
        return Some((*name).into());
    }
    Some(match key {
        ' ' => "Space".into(),
        '+' => "=".into(),
        '_' => "-".into(),
        '{' => "[".into(),
        '}' => "]".into(),
        key => key.to_uppercase().collect(),
    })
}

impl App {
    pub fn show_shortcuts(&mut self) {
        self.open_dialog(DialogKind::Keys, "Keyboard shortcuts", "", "Close");
        let caps: Vec<_> = keys().map(|(name, at)| cap(name, at)).collect();
        let hub = self.dialog_hub();
        hub.set_key_caps(Rc::new(VecModel::from(caps)).into());
        self.choose_key(" ");
        self.focus_keys();
    }

    /// Shows what a pressed key does, instead of doing it.
    pub fn choose_key(&self, text: &str) {
        let name = pressed(text).unwrap_or_default();
        let at = keys().position(|(key, _)| key == name);
        if let Some(at) = at {
            self.dialog_hub().set_key_chosen(at as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_is_on_the_keyboard() {
        for (key, held, ..) in SHORTCUTS {
            let held = held.split('+').filter(|h| !h.is_empty());
            for name in held.chain([*key]) {
                assert!(keys().any(|(k, _)| k == name), "{name}");
            }
        }
        // The details have room for this many.
        assert!(keys().all(|(name, _)| uses(name).len() <= 14));
    }

    #[test]
    fn the_rows_end_together() {
        let ends = |name: &str| {
            let (_, (x, _, w)) = keys().filter(|(k, _)| *k == name).last().unwrap();
            x + w
        };
        for name in ["F12", "Backspace", "\\", "Enter", "Shift", "Ctrl"] {
            assert_eq!(ends(name), 15.0, "{name}");
        }
        for name in ["Page up", "Page down", "Right"] {
            assert_eq!(ends(name), 18.25, "{name}");
        }
        assert_eq!(ends("Up"), ends("Down"));
    }

    #[test]
    fn a_typed_sign_finds_its_key() {
        assert_eq!(pressed("+").as_deref(), Some("="));
        assert_eq!(pressed("v").as_deref(), Some("V"));
        assert_eq!(pressed(" ").as_deref(), Some("Space"));
    }
}
