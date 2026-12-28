use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;

use super::tracks::{Output, Streams, Track, TrackKind};
use super::video_sink::VideoSink;
use super::{PlayerEvent, playback};
use crate::error::Result;

/// Must be called once, before any sink or pipeline is made.
pub fn init() -> Result<()> {
    // Windows wakes timers only every 15.6 ms by default, which delivers 60 fps video in uneven
    // pairs and loses frames. SAFETY: only changes this app's timer rate, until it exits.
    unsafe { windows::Win32::Media::timeBeginPeriod(1) };
    gst::init().map_err(playback)?;
    block_network();
    Ok(())
}

pub struct Pipeline {
    playbin: gst::Element,
    volume: gst::Element,
    streams: Arc<Mutex<Streams>>,
}

impl Pipeline {
    /// `on_event` is called on a GStreamer thread.
    pub fn new(
        sink: &VideoSink,
        on_event: impl Fn(PlayerEvent) + Send + Sync + 'static,
    ) -> Result<Self> {
        let (filter, volume) = audio_filter()?;
        let playbin = gst::ElementFactory::make("playbin3")
            .property("video-sink", &sink.element)
            .property("audio-filter", &filter)
            .build()
            .map_err(playback)?;
        let streams = Arc::new(Mutex::new(Streams::default()));
        let bus = playbin.bus().expect("playbin3 always has a bus");
        let found = streams.clone();
        bus.set_sync_handler(move |_, msg| {
            match msg.view() {
                gst::MessageView::AsyncDone(_) => on_event(PlayerEvent::Ready),
                gst::MessageView::Eos(_) => on_event(PlayerEvent::Ended),
                gst::MessageView::ClockLost(_) => on_event(PlayerEvent::ClockLost),
                gst::MessageView::StreamCollection(m) => {
                    found.lock().unwrap().all = m.stream_collection().iter().collect();
                    on_event(PlayerEvent::Tracks);
                }
                gst::MessageView::StreamsSelected(m) => {
                    let ids = m.streams().filter_map(|s| Some(s.stream_id()?.to_string()));
                    found.lock().unwrap().selected = ids.collect();
                    on_event(PlayerEvent::Tracks);
                }
                gst::MessageView::Error(e) => {
                    log::warn!("playback error: {} ({:?})", e.error(), e.debug());
                    let error = e.error();
                    let why = if error.matches(gst::CoreError::MissingPlugin) {
                        "This kind of file isn't supported.".into()
                    } else {
                        error.to_string()
                    };
                    on_event(PlayerEvent::Failed(why));
                }
                _ => {}
            }
            gst::BusSyncReply::Drop
        });
        if silent() {
            let nowhere = gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()
                .map_err(playback)?;
            playbin.set_property("audio-sink", &nowhere);
        }
        Ok(Self {
            playbin,
            volume,
            streams,
        })
    }

    /// Loads the file and stops at its first frame. `PlayerEvent::Ready` follows.
    pub fn open(&self, file: &Path) -> Result<()> {
        self.open_with(file, None)
    }

    /// Like `open`, with a subtitle file. GStreamer can only add one while opening.
    pub fn open_with(&self, file: &Path, subtitles: Option<&Path>) -> Result<()> {
        let uri = |f: &Path| gst::glib::filename_to_uri(f, None).map_err(playback);
        self.set_state(gst::State::Null)?;
        *self.streams.lock().unwrap() = Streams::default();
        self.hide_subtitles(false);
        self.playbin.set_property("uri", uri(file)?.as_str());
        let subtitles = subtitles.map(uri).transpose()?;
        self.playbin
            .set_property("suburi", subtitles.as_ref().map(|s| s.as_str()));
        self.set_state(gst::State::Paused)
    }

    pub fn play(&self) -> Result<()> {
        self.set_state(gst::State::Playing)
    }

    pub fn pause(&self) -> Result<()> {
        self.set_state(gst::State::Paused)
    }

    /// `exact` lands on the very frame. Without it, the nearest keyframe is used, which is faster.
    /// `PlayerEvent::Ready` follows.
    pub fn seek(&self, to: Duration, speed: f64, exact: bool) -> Result<()> {
        let how = if exact {
            gst::SeekFlags::ACCURATE
        } else {
            gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_NEAREST
        };
        self.playbin
            .seek(
                speed,
                gst::SeekFlags::FLUSH | how,
                gst::SeekType::Set,
                gst::ClockTime::try_from(to).unwrap_or_default(),
                gst::SeekType::None,
                gst::ClockTime::NONE,
            )
            .map_err(playback)
    }

    /// Shows the next frame. Only works while paused. `PlayerEvent::Ready` follows.
    pub fn next_frame(&self) -> bool {
        let one = gst::format::Buffers::from_u64(1);
        self.playbin
            .send_event(gst::event::Step::new(one, 1.0, true, false))
    }

    pub fn position(&self) -> Option<Duration> {
        Some(self.playbin.query_position::<gst::ClockTime>()?.into())
    }

    /// Zero or missing when the file does not say.
    pub fn duration(&self) -> Option<Duration> {
        Some(self.playbin.query_duration::<gst::ClockTime>()?.into())
    }

    /// 100 leaves the sound as it is in the file, and 200 doubles it.
    pub fn set_volume(&self, percent: u32) {
        self.volume.set_property("volume", percent as f64 / 100.0);
    }

    pub fn set_muted(&self, muted: bool) {
        self.volume.set_property("mute", muted);
    }

    /// Positive plays the sound later.
    pub fn set_audio_delay(&self, ms: i64) {
        self.playbin.set_property("av-offset", ms * 1_000_000);
    }

    /// Positive shows subtitles later.
    pub fn set_subtitle_delay(&self, ms: i64) {
        self.playbin.set_property("text-offset", ms * 1_000_000);
    }

    /// `None` follows the Windows default. Takes effect the next time a file is opened.
    pub fn set_output(&self, output: Option<&Output>) -> Result<()> {
        if silent() {
            return Ok(());
        }
        let sink = output
            .map(|o| o.device.create_element(None))
            .transpose()
            .map_err(playback)?;
        self.stop()?;
        self.playbin.set_property("audio-sink", sink);
        Ok(())
    }

    pub fn tracks(&self, kind: TrackKind) -> Vec<Track> {
        self.streams.lock().unwrap().list(kind)
    }

    /// `None` turns subtitles off. `PlayerEvent::Tracks` follows when a different track is used.
    pub fn select(&self, kind: TrackKind, track: Option<&str>) -> bool {
        if kind == TrackKind::Subtitle {
            self.hide_subtitles(track.is_none());
            // Removing the track from a playing video sometimes freezes GStreamer 1.28, so the
            // subtitles are only hidden.
            if track.is_none() {
                return true;
            }
        }
        // Remembered at once, so a second choice made before GStreamer answers keeps this one.
        let wanted = {
            let mut streams = self.streams.lock().unwrap();
            let wanted = streams.with(kind, track);
            if track.is_some_and(|id| streams.selected.iter().any(|s| s == id)) {
                return true;
            }
            streams.selected = wanted.clone();
            wanted
        };
        let ids = wanted.iter().map(String::as_str);
        self.playbin.send_event(gst::event::SelectStreams::new(ids))
    }

    fn hide_subtitles(&self, hidden: bool) {
        self.streams.lock().unwrap().subtitles_hidden = hidden;
        let bin = self.playbin.downcast_ref::<gst::Bin>();
        let elements = bin.into_iter().flat_map(|b| b.iterate_recurse()).flatten();
        for element in elements {
            if element
                .factory()
                .is_some_and(|f| f.name() == "subtitleoverlay")
            {
                element.set_property("silent", hidden);
            }
        }
    }

    pub fn stop(&self) -> Result<()> {
        self.set_state(gst::State::Null)
    }

    /// The sound clock's time since playback started, on the same scale as a frame's running time.
    pub fn running_time(&self) -> Option<gst::ClockTime> {
        self.playbin.current_running_time()
    }

    /// Names of the decoders in use, such as "nvh265dec0".
    pub fn decoders(&self) -> Vec<String> {
        let Some(bin) = self.playbin.downcast_ref::<gst::Bin>() else {
            return Vec::new();
        };
        bin.iterate_recurse()
            .into_iter()
            .flatten()
            .filter(|e| {
                e.factory()
                    .is_some_and(|f| f.has_type(gst::ElementFactoryType::DECODER))
            })
            .map(|e| e.name().to_string())
            .collect()
    }

    fn set_state(&self, state: gst::State) -> Result<()> {
        self.playbin.set_state(state).map(|_| ()).map_err(playback)
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Keeps the pitch at other speeds, and sets the volume. The app has its own volume step because
/// the Windows sound output stops at 100%.
/// For test runs: with `VIDEO_HUB_SILENT` set, nothing is ever sent to the speakers, whatever the
/// volume, mute, or chosen output.
fn silent() -> bool {
    std::env::var_os("VIDEO_HUB_SILENT").is_some()
}

fn audio_filter() -> Result<(gst::Bin, gst::Element)> {
    let make = |name| gst::ElementFactory::make(name).build().map_err(playback);
    let (convert, tempo, volume) = (make("audioconvert")?, make("scaletempo")?, make("volume")?);
    let bin = gst::Bin::new();
    let elements = [&convert, &tempo, &volume];
    bin.add_many(elements).map_err(playback)?;
    gst::Element::link_many(elements).map_err(playback)?;
    for (element, name) in [(&convert, "sink"), (&volume, "src")] {
        let pad = element.static_pad(name).expect("audio steps have both");
        let ghost = gst::GhostPad::with_target(&pad).map_err(playback)?;
        bin.add_pad(&ghost).map_err(playback)?;
    }
    Ok((bin, volume))
}

/// Removes every element that can go online, for this run only.
/// Without it, a video file that is really a playlist could make GStreamer go online.
fn block_network() {
    let registry = gst::Registry::get();
    for factory in
        gst::ElementFactory::factories_with_type(gst::ElementFactoryType::ANY, gst::Rank::NONE)
    {
        let opens_addresses = factory.uri_type() == gst::URIType::Src
            && !factory.uri_protocols().iter().any(|p| p == "file");
        // Streaming playlist readers download by themselves, without a source element.
        let kind = factory.metadata("klass").unwrap_or_default();
        if opens_addresses || kind.contains("Adaptive") || kind.contains("Network") {
            registry.remove_feature(&factory);
        }
    }
}
