use gstreamer as gst;
use gstreamer::prelude::*;

/// An audio or subtitle track inside the open file, or beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Audio,
    Subtitle,
}

impl TrackKind {
    fn matches(self, kind: gst::StreamType) -> bool {
        kind.contains(match self {
            Self::Audio => gst::StreamType::AUDIO,
            Self::Subtitle => gst::StreamType::TEXT,
        })
    }
}

/// The tracks GStreamer reported for the open file.
#[derive(Default)]
pub(super) struct Streams {
    pub all: Vec<gst::Stream>,
    pub selected: Vec<String>,
    pub subtitles_hidden: bool,
}

impl Streams {
    pub fn list(&self, kind: TrackKind) -> Vec<Track> {
        let hidden = kind == TrackKind::Subtitle && self.subtitles_hidden;
        self.all
            .iter()
            .filter(|s| kind.matches(s.stream_type()))
            .enumerate()
            .filter_map(|(n, s)| {
                let id = s.stream_id()?.to_string();
                Some(Track {
                    label: label(s, n + 1),
                    selected: !hidden && self.selected.contains(&id),
                    id,
                })
            })
            .collect()
    }

    /// The streams to ask for so that `wanted` replaces the current track of that kind.
    pub fn with(&self, kind: TrackKind, wanted: Option<&str>) -> Vec<String> {
        let is_kind = |id: &String| {
            self.all.iter().any(|s| {
                s.stream_id().is_some_and(|i| i == id.as_str()) && kind.matches(s.stream_type())
            })
        };
        let others = self.selected.iter().filter(|id| !is_kind(id)).cloned();
        others.chain(wanted.map(String::from)).collect()
    }
}

fn label(stream: &gst::Stream, number: usize) -> String {
    let tags = stream.tags();
    let title = tags
        .as_ref()
        .and_then(|t| Some(t.get::<gst::tags::Title>()?.get().to_string()));
    let language = tags.as_ref().and_then(|t| {
        if let Some(name) = t.get::<gst::tags::LanguageName>() {
            return Some(name.get().to_string());
        }
        Some(t.get::<gst::tags::LanguageCode>()?.get().to_string())
    });
    match (title, language) {
        (Some(title), Some(language)) => format!("{title} ({language})"),
        (Some(one), None) | (None, Some(one)) => format!("Track {number}: {one}"),
        (None, None) => format!("Track {number}"),
    }
}

/// A speaker, headphone, or other place sound can go.
#[derive(Clone, Debug)]
pub struct Output {
    pub name: String,
    pub(super) device: gst::Device,
}

/// Asks Windows, which can take a moment, so do not call it on the interface thread.
pub fn outputs() -> Vec<Output> {
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some("Audio/Sink"), None);
    if monitor.start().is_err() {
        return Vec::new();
    }
    let mut found: Vec<Output> = Vec::new();
    for device in monitor.devices() {
        let name = device.display_name().to_string();
        if !found.iter().any(|o| o.name == name) {
            found.push(Output { name, device });
        }
    }
    monitor.stop();
    found
}
