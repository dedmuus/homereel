//! The player and its queue.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use homereel::error::Result;
use homereel::library::now_ms;
use homereel::library::scanner::Kind;
use homereel::library::videos::{Video, compare_names};
use homereel::platform::{keep_awake, opening};
use homereel::player::PlayerEvent;
use homereel::player::backdrop::Backdrop;
use homereel::player::picture::{Picture, Pixels};
use homereel::player::pipeline::{self, Pipeline};
use homereel::player::queue::{Back, Entry, Queue, QueueItem, Repeat};
use homereel::player::tracks::{Output, TrackKind};
use homereel::player::video_sink::{FrameImporter, VideoSink};
use slint::{ComponentHandle, Image, VecModel};

use super::{App, Page, clock, name_of, send};
use crate::ui::{Hub, QueueRow};

pub const SPEEDS: [f64; 9] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
/// Some files that are not videos open to nothing, and give no error.
const OPEN_LIMIT: Duration = Duration::from_secs(15);
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Files that Windows hands over within this time were chosen together.
const TOGETHER: Duration = Duration::from_secs(2);
/// One line in the queue panel.
const QUEUE_LINE: f32 = 30.0;
/// The most one step can add to the time watched, so sleep or a hang adds almost nothing.
const MAX_STEP: Duration = Duration::from_secs(1);

/// One opening of a library video, for Wrapped.
struct Viewing {
    video: i64,
    /// When it started, in milliseconds since 1970.
    started: i64,
    /// Real time with the picture moving.
    played: Duration,
    ticked: Instant,
    /// Whether the time since the last step counts.
    counting: bool,
    /// The choice it was opened for. After another one, nothing more counts.
    request: u64,
}

impl Viewing {
    /// Adds the time since the last step, then remembers whether the next step counts.
    fn step(&mut self, counting: bool) {
        let now = Instant::now();
        if self.counting {
            self.played += (now - self.ticked).min(MAX_STEP);
        }
        self.ticked = now;
        self.counting = counting;
    }
}

#[derive(Clone)]
pub struct Media {
    /// Its id, if it is in the library.
    pub video: Option<i64>,
    pub file: PathBuf,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Waiting for the first frame.
    Opening,
    /// Going to where playback starts.
    Starting,
    Running,
}

/// What to do once the player is ready.
struct Opening {
    media: Media,
    subtitles: Option<PathBuf>,
    start: Duration,
    /// The same opening again, so it stays one view.
    again: bool,
}

pub struct Player {
    pipeline: Option<Pipeline>,
    sink: Option<VideoSink>,
    importer: FrameImporter,
    /// Made with the first video frame.
    pub backdrop: Option<Backdrop>,
    /// Goes up with every file, so late messages about the last one are ignored.
    generation: Arc<AtomicU64>,
    /// Goes up with every choice, so only the last one opens.
    request: u64,
    waiting: Option<Opening>,
    pub queue: Queue,
    rows: Rc<VecModel<QueueRow>>,
    queue_view: (f32, f32),
    pub media: Option<Media>,
    picture: Option<Picture>,
    stage: Stage,
    opened: Instant,
    opened_from_windows: Option<Instant>,
    start: Duration,
    pub playing: bool,
    ended: bool,
    pub position: Duration,
    pub duration: Duration,
    seeking: bool,
    next_seek: Option<(Duration, bool)>,
    /// Where the video was before a step to the next frame.
    stepping: Option<Duration>,
    saved: Instant,
    viewing: Option<Viewing>,
    /// Files in a row that could not be played.
    failures: usize,
    pub speed: f64,
    pub audio_delay: i64,
    pub subtitle_delay: i64,
    pub fill: bool,
    pub subtitles: Option<PathBuf>,
    pub outputs: Vec<Output>,
    pub output: Option<String>,
}

impl Player {
    pub fn new() -> Self {
        Self {
            pipeline: None,
            sink: None,
            importer: FrameImporter::default(),
            backdrop: None,
            generation: Arc::default(),
            request: 0,
            waiting: None,
            queue: Queue::default(),
            rows: Rc::default(),
            queue_view: (0.0, 0.0),
            media: None,
            picture: None,
            stage: Stage::Opening,
            opened: Instant::now(),
            opened_from_windows: None,
            start: Duration::ZERO,
            playing: false,
            ended: false,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            seeking: false,
            next_seek: None,
            stepping: None,
            saved: Instant::now(),
            viewing: None,
            failures: 0,
            speed: 1.0,
            audio_delay: 0,
            subtitle_delay: 0,
            fill: false,
            subtitles: None,
            outputs: Vec::new(),
            output: None,
        }
    }

    pub fn is_video(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.kind == Kind::Video)
    }

    pub fn tracks(&self, kind: TrackKind) -> Vec<homereel::player::tracks::Track> {
        let pipeline = self.pipeline.as_ref().filter(|_| self.is_video());
        pipeline.map(|p| p.tracks(kind)).unwrap_or_default()
    }

    fn count_time(&mut self) {
        let moving = self.stage == Stage::Running && self.playing && !self.seeking && !self.ended;
        let request = self.request;
        if let Some(viewing) = &mut self.viewing {
            viewing.step(moving && viewing.request == request);
        }
    }

    /// Asks for a place in the video. A second request waits until the first is done.
    fn seek(&mut self, to: Duration, exact: bool) -> Result<()> {
        let Some(pipeline) = self
            .pipeline
            .as_ref()
            .filter(|_| self.stage == Stage::Running)
        else {
            return Ok(());
        };
        self.position = to;
        self.ended = false;
        self.stepping = None;
        if self.seeking {
            self.next_seek = Some((to, exact));
            return Ok(());
        }
        self.seeking = true;
        if let Some(viewing) = &mut self.viewing {
            viewing.step(false);
        }
        pipeline.seek(to, self.speed, exact)
    }
}

impl App {
    /// Loads GStreamer on its own thread, because it takes a moment.
    pub fn start_player(&mut self) {
        let generation = self.player.generation.clone();
        std::thread::spawn(move || {
            let made = pipeline::init().and_then(|()| {
                let sink = VideoSink::new(|| send(App::frame_ready))?;
                let pipeline = Pipeline::new(&sink, move |event| {
                    let about = generation.load(Ordering::SeqCst);
                    send(move |a| a.player_event(about, event));
                })?;
                Ok((sink, pipeline))
            });
            send(move |a| match made {
                Ok((sink, pipeline)) => {
                    pipeline.set_volume(a.settings.volume);
                    pipeline.set_muted(a.settings.muted);
                    (a.player.sink, a.player.pipeline) = (Some(sink), Some(pipeline));
                    if let Some(opening) = a.player.waiting.take() {
                        a.load(opening);
                    }
                }
                Err(e) => a.notice(format!("The player could not start. {e}")),
            });
        });
    }

    // ---- opening ----

    pub fn play_list(&mut self, videos: &[Video], index: usize) {
        self.player
            .queue
            .set(videos.iter().map(entry).collect(), index);
        self.start_queue();
    }

    /// Turns random mode on with these videos. Ones that can't be played are left out.
    pub fn play_random(&mut self, videos: &[Video]) {
        if !videos.iter().any(Video::is_playable) {
            return self.notice("Nothing here can be played");
        }
        self.player
            .queue
            .set_random(videos.iter().map(entry).collect());
        self.start_queue();
        self.notice("Random is on");
    }

    fn start_queue(&mut self) {
        self.player.failures = 0;
        self.player.playing = true;
        self.scroll_queue();
        self.open_current();
        self.show_player();
    }

    // ---- like ----

    /// Reads again whether the heart is filled.
    pub fn check_like(&mut self) {
        let video = self.player.media.as_ref().and_then(|m| m.video);
        self.hubs(|h| h.set_in_library(video.is_some()));
        let Some(id) = video else {
            return self.hubs(|h| h.set_liked(false));
        };
        self.library.run(move |store| {
            let liked = store.liked(id)?;
            send(move |a| {
                // Another video may have opened since.
                if a.player.media.as_ref().and_then(|m| m.video) == Some(id) {
                    a.hubs(|h| h.set_liked(liked));
                }
            });
            Ok(())
        });
    }

    pub fn toggle_like(&mut self) {
        let Some(id) = self.player.media.as_ref().and_then(|m| m.video) else {
            return;
        };
        self.library.change(move |store| {
            let (liked, name) = store.toggle_like(id)?;
            send(move |a| {
                a.notice(if liked {
                    format!("Added to {name}")
                } else {
                    format!("Removed from {name}")
                });
            });
            Ok(())
        });
    }

    pub fn add_to_queue(&mut self, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        // A file that is still being opened is in the queue already.
        if self.player.media.is_none() && self.player.queue.current().is_none() {
            if let Some(first) = self.player.queue.add(entries) {
                self.play_queue_row(first);
            }
            return;
        }
        let count = entries.len();
        self.player.queue.add(entries);
        self.sync_queue();
        self.notice(if count == 1 {
            "Added to the queue".to_string()
        } else {
            format!("Added {count} files to the queue")
        });
    }

    /// Files from the PC. The ones in the library keep their saved position.
    pub fn use_files(&mut self, files: Vec<PathBuf>, add: bool) {
        self.library.run(move |store| {
            let mut entries = Vec::new();
            for file in files.into_iter().filter(|f| Kind::of(f).is_some()) {
                // A file on a network drive has no place in the library, but still plays.
                let video = store.find_file(&file).ok().flatten();
                let video = video.map(|id| store.video(id)).transpose()?.flatten();
                entries.push(
                    video
                        .as_ref()
                        .map(entry)
                        .unwrap_or_else(|| file_entry(file)),
                );
            }
            send(move |a| {
                if entries.is_empty() {
                    a.notice("Homereel can't open that type of file");
                } else if add {
                    a.add_to_queue(entries);
                } else {
                    a.player.queue.set(entries, 0);
                    a.player.failures = 0;
                    a.player.playing = true;
                    a.scroll_queue();
                    a.open_current();
                    a.show_player();
                }
            });
            Ok(())
        });
    }

    /// Files that Windows asked the app to open. Several chosen together come one by one, so the
    /// first plays and the rest go to the queue.
    pub fn take_opened(&mut self) {
        let files = opening::collect(&self.paths.opening());
        if files.is_empty() {
            return;
        }
        let last = self.player.opened_from_windows.replace(Instant::now());
        self.use_files(files, last.is_some_and(|l| l.elapsed() < TOGETHER));
    }

    /// The app was started again while it was open.
    pub fn asked_again(&mut self) {
        self.come_forward();
        self.take_opened();
    }

    fn open_current(&mut self) {
        self.save_position();
        let Some(entry) = self.player.queue.current().cloned() else {
            return;
        };
        self.close_wrapped();
        self.player.request += 1;
        self.player.count_time();
        let request = self.player.request;
        self.sync_queue();
        match entry.item {
            QueueItem::File(file) => {
                let media = Media {
                    video: None,
                    kind: Kind::of(&file).unwrap_or(Kind::Video),
                    name: entry.name,
                    file,
                };
                self.find_subtitles(request, media, Duration::ZERO);
            }
            QueueItem::Library(id) => self.library.run(move |store| {
                let video = store.video(id)?;
                send(move |a| {
                    if a.player.request != request {
                        return;
                    }
                    match video {
                        Some(Video {
                            file: Some(file), ..
                        }) if !file.exists() => {
                            a.failed(&entry.name, "The file or its drive was not found.");
                        }
                        Some(video) if video.is_playable() => {
                            let media = Media {
                                video: Some(id),
                                kind: video.kind(),
                                name: video.name.clone(),
                                file: video.file.clone().unwrap_or_default(),
                            };
                            let start = Duration::from_millis(video.resume_at().max(0) as u64);
                            a.find_subtitles(request, media, start);
                        }
                        _ => a.failed(&entry.name, "The file or its drive was not found."),
                    }
                });
                Ok(())
            }),
        }
    }

    /// Looks beside the video, on another thread, because the drive may be asleep.
    fn find_subtitles(&mut self, request: u64, media: Media, start: Duration) {
        self.hubs(|h| {
            h.set_media_name(media.name.as_str().into());
            h.set_loading(true);
        });
        let (ffmpeg, to) = (self.jobs.ffmpeg().ok(), self.paths.subtitles());
        std::thread::spawn(move || {
            let subtitles = (media.kind == Kind::Video)
                .then(|| {
                    let mut beside = ["srt", "ass"].iter().map(|t| media.file.with_extension(t));
                    let found = beside.find(|f| f.is_file())?;
                    readable_subtitles(&found, ffmpeg.as_ref().map(|f| f.ffmpeg.as_path()), &to)
                })
                .flatten();
            send(move |a| {
                if a.player.request == request {
                    a.load(Opening {
                        media,
                        subtitles,
                        start,
                        again: false,
                    });
                }
            });
        });
    }

    fn load(&mut self, opening: Opening) {
        self.save_view();
        if !opening.again {
            self.player.viewing = None;
        }
        let player = &mut self.player;
        player.picture = None;
        let Some(pipeline) = &player.pipeline else {
            player.waiting = Some(opening);
            return;
        };
        let _ = pipeline.stop();
        let generation = player.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(sink) = &player.sink {
            sink.take_latest();
        }
        let Opening {
            media,
            subtitles,
            start,
            ..
        } = opening;
        player.stage = Stage::Opening;
        player.opened = Instant::now();
        player.saved = Instant::now();
        (player.start, player.position) = (start, start);
        player.duration = Duration::ZERO;
        (player.seeking, player.ended) = (false, false);
        (player.next_seek, player.stepping) = (None, None);
        player.subtitles = subtitles;
        let last = player.media.replace(media.clone());
        let other = last.and_then(|m| m.video) != media.video;

        let result = if media.kind == Kind::Video {
            pipeline.set_audio_delay(player.audio_delay);
            pipeline.set_subtitle_delay(player.subtitle_delay);
            // A file that is not a video at all fails here, and also sends its reason.
            pipeline.open_with(&media.file, player.subtitles.as_deref())
        } else {
            let show = move |frame| send(move |a| a.show_picture(generation, frame));
            player.picture = Some(Picture::open(media.file.clone(), show));
            Ok(())
        };
        if let Err(e) = result {
            log::warn!("{}: {e}", media.file.display());
        }
        self.show_frame(Image::default());
        self.hubs(|h| {
            h.set_media_name(media.name.as_str().into());
            h.set_media_kind(media.kind as i32);
            h.set_has_media(true);
            // The last video's heart must not show while this one's is read.
            if other {
                h.set_liked(false);
            }
        });
        self.close_trim();
        self.check_like();
        self.set_playing(self.player.playing);
        self.show_time();
        self.update_title();
    }

    /// Opens the same file again at the same place, for changes GStreamer only takes then.
    fn reopen(&mut self) {
        let player = &self.player;
        let Some(media) = player.media.clone().filter(|_| player.is_video()) else {
            return;
        };
        let (subtitles, start) = (player.subtitles.clone(), player.position);
        self.load(Opening {
            media,
            subtitles,
            start,
            again: true,
        });
    }

    fn show_picture(&mut self, generation: u64, frame: Result<Pixels>) {
        if self.player.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        match frame {
            Ok(pixels) => {
                self.player.failures = 0;
                self.player.stage = Stage::Running;
                self.hubs(|h| h.set_loading(false));
                self.show_frame(Image::from_rgba8(pixels));
            }
            Err(e) => {
                let name = self.player.media.as_ref().map(|m| m.name.clone());
                self.failed(&name.unwrap_or_default(), &e.to_string());
            }
        }
    }

    // ---- while playing ----

    fn player_event(&mut self, generation: u64, event: PlayerEvent) {
        if self.player.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let result = match event {
            PlayerEvent::Ready => self.player_ready(),
            PlayerEvent::Tracks => {
                self.refresh_menu();
                Ok(())
            }
            PlayerEvent::ClockLost if self.player.playing => {
                let pipeline = self.player.pipeline.as_ref();
                pipeline.map_or(Ok(()), |p| p.pause().and_then(|()| p.play()))
            }
            PlayerEvent::ClockLost => Ok(()),
            PlayerEvent::Ended => {
                self.video_ended();
                Ok(())
            }
            PlayerEvent::Failed(why) => {
                let name = self.player.media.as_ref().map(|m| m.name.clone());
                self.failed(&name.unwrap_or_default(), &why);
                Ok(())
            }
        };
        if let Err(e) = result {
            log::warn!("{e}");
        }
    }

    fn player_ready(&mut self) -> Result<()> {
        let player = &mut self.player;
        let Some(pipeline) = &player.pipeline else {
            return Ok(());
        };
        if let Some(duration) = pipeline.duration() {
            player.duration = duration;
        }
        match player.stage {
            Stage::Opening if player.start > Duration::ZERO || player.speed != 1.0 => {
                player.stage = Stage::Starting;
                return pipeline.seek(player.start, player.speed, true);
            }
            Stage::Opening | Stage::Starting => {
                player.stage = Stage::Running;
                player.failures = 0;
                if player.playing {
                    pipeline.play()?;
                }
                if self.player.viewing.is_none() {
                    self.start_view();
                } else {
                    self.player.count_time();
                }
                self.hubs(|h| h.set_loading(false));
                self.show_time();
            }
            Stage::Running => {
                player.seeking = false;
                if let Some((to, exact)) = player.next_seek.take() {
                    return player.seek(to, exact);
                }
                let now = pipeline.position().unwrap_or(player.position);
                // The first step after a seek shows the same frame again.
                if player.stepping.take() == Some(now) {
                    pipeline.next_frame();
                } else {
                    player.position = now;
                }
                self.show_time();
            }
        }
        Ok(())
    }

    fn video_ended(&mut self) {
        let player = &mut self.player;
        if player.duration > Duration::ZERO {
            player.position = player.duration;
        }
        self.save_position();
        // The next video would throw away the points chosen for this one.
        let stay = self.trimming.open;
        let player = &mut self.player;
        let next = if stay { None } else { player.queue.after_end() };
        match next {
            // Going back to the start is quicker than opening it again.
            Some(id) if player.queue.current().is_some_and(|e| e.id == id) => {
                self.start_view();
                let _ = self.player.seek(Duration::ZERO, true);
            }
            Some(id) => self.play_entry(id),
            None => {
                self.player.ended = true;
                self.set_playing(false);
                self.show_time();
            }
        }
    }

    /// Says why, then goes on with the queue.
    fn failed(&mut self, name: &str, why: &str) {
        log::warn!("{name}: {why}");
        self.save_position();
        if let Some(pipeline) = &self.player.pipeline {
            let _ = pipeline.stop();
        }
        self.player.generation.fetch_add(1, Ordering::SeqCst);
        self.player.stage = Stage::Opening;
        self.hubs(|h| h.set_loading(false));
        self.notice(format!("{name} can't be played. {why}"));
        self.player.failures += 1;
        match self.player.queue.next() {
            Some(id) if self.player.failures < self.player.queue.entries().len() => {
                self.play_entry(id);
            }
            _ => self.set_playing(false),
        }
    }

    pub fn play_entry(&mut self, id: u64) {
        self.player.queue.go_to(id);
        self.open_current();
    }

    pub fn play_queue_row(&mut self, id: u64) {
        self.player.playing = true;
        self.player.failures = 0;
        self.play_entry(id);
    }

    pub fn set_playing(&mut self, on: bool) {
        let changed = std::mem::replace(&mut self.player.playing, on) != on;
        self.player.count_time();
        self.hubs(|h| h.set_playing(on));
        let video = on && self.player.is_video();
        self.jobs.set_playing(video);
        keep_awake(video);
        // The next video starts without bringing back the hidden bar.
        if changed {
            self.pointer_moved();
        }
    }

    pub fn play_pause(&mut self) {
        if self.player.ended && self.player.is_video() {
            self.start_view();
        }
        let player = &mut self.player;
        match player.media.as_ref().map(|m| m.kind) {
            None | Some(Kind::Image) => return,
            Some(Kind::Gif) => {
                if let Some(picture) = &player.picture {
                    picture.set_paused(player.playing);
                }
            }
            Some(Kind::Video) => {
                if player.ended {
                    let _ = player.seek(Duration::ZERO, true);
                }
                if let Some(pipeline) = player.pipeline.as_ref()
                    && player.stage == Stage::Running
                {
                    let result = if player.playing {
                        pipeline.pause()
                    } else {
                        pipeline.play()
                    };
                    if let Err(e) = result {
                        self.notice(e);
                        return;
                    }
                }
            }
        }
        self.set_playing(!self.player.playing);
        if !self.player.playing {
            self.save_position();
        }
    }

    pub fn play_next(&mut self) {
        if let Some(id) = self.player.queue.next() {
            self.play_queue_row(id);
        }
    }

    pub fn play_previous(&mut self) {
        match self.player.queue.back(self.player.position) {
            Back::To(id) => self.play_queue_row(id),
            Back::Restart => self.seek_to(Duration::ZERO, true),
        }
    }

    pub fn seek_to(&mut self, to: Duration, exact: bool) {
        if !self.player.is_video() {
            return;
        }
        let end = self.player.duration;
        // The very end would count as finished before the pointer is let go.
        let to = if end > Duration::ZERO {
            to.min(end.saturating_sub(Duration::from_millis(100)))
        } else {
            to
        };
        if let Err(e) = self.player.seek(to, exact) {
            log::warn!("{e}");
        }
        self.show_time();
    }

    pub fn seek_share(&mut self, share: f32, finished: bool) {
        self.seek_to(
            self.player.duration.mul_f32(share.clamp(0.0, 1.0)),
            finished,
        );
    }

    pub fn jump(&mut self, seconds: i64) {
        let by = Duration::from_secs(seconds.unsigned_abs());
        let now = self.player.position;
        let to = if seconds < 0 {
            now.saturating_sub(by)
        } else {
            now + by
        };
        self.seek_to(to, true);
    }

    /// The first press pauses, as in VLC.
    pub fn next_frame(&mut self) {
        if self.player.playing {
            return self.play_pause();
        }
        let player = &mut self.player;
        if let Some(pipeline) = player.pipeline.as_ref()
            && player.is_video()
            && player.stage == Stage::Running
            && !player.seeking
        {
            player.stepping = Some(player.position);
            pipeline.next_frame();
        }
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.player.speed = speed;
        self.seek_to(self.player.position, true);
        self.notice(format!("Speed {speed}x"));
        self.refresh_menu();
    }

    pub fn step_speed(&mut self, by: i32) {
        let now = self.player.speed;
        let to = if by > 0 {
            SPEEDS.iter().find(|s| **s > now)
        } else {
            SPEEDS.iter().rev().find(|s| **s < now)
        };
        self.set_speed(*to.unwrap_or(&now));
    }

    pub fn step_volume(&mut self, by: i32) {
        self.set_volume(self.settings.volume as i32 + by);
        self.notice(format!("Volume {}%", self.settings.volume));
    }

    pub fn tell_time(&mut self) {
        let ms = |d: Duration| clock(d.as_millis() as i64);
        self.notice(format!(
            "{} / {}",
            ms(self.player.position),
            ms(self.player.duration)
        ));
    }

    /// Fills the window with the picture, cutting off its edges, or shows all of it.
    pub fn set_fill(&mut self, fill: bool) {
        self.player.fill = fill;
        self.hubs(|h| h.set_fill(fill));
        self.notice(if fill {
            "Fill the window"
        } else {
            "Fit the window"
        });
    }

    /// Shows a blurred copy of a vertical video beside it, in every window, or black.
    pub fn toggle_blur_sides(&mut self) {
        // A zoomed picture has no sides, so choosing this leaves the zoom.
        let on = self.player.fill || !self.settings.blur_sides;
        self.settings.blur_sides = on;
        self.settings_changed = true;
        if self.player.fill {
            self.set_fill(false);
        }
        // A paused video gets no new frame.
        self.show_frame(self.screen_hub().get_frame());
        self.notice(if on {
            "Blurred sides on vertical videos"
        } else {
            "Black sides on vertical videos"
        });
    }

    /// Shows a vertical video several times beside itself, in every window, or once.
    pub fn toggle_side_by_side(&mut self) {
        let on = self.player.fill || !self.settings.side_by_side;
        self.settings.side_by_side = on;
        self.settings_changed = true;
        if self.player.fill {
            self.set_fill(false);
        }
        self.show_frame(self.screen_hub().get_frame());
        self.notice(if on {
            "Vertical videos side by side"
        } else {
            "Vertical videos once"
        });
    }

    pub fn toggle_subtitles(&mut self) {
        let tracks = self.player.tracks(TrackKind::Subtitle);
        let Some(first) = tracks.first() else {
            return self.notice("Subtitles: none in this file");
        };
        let on = tracks.iter().any(|t| t.selected);
        self.choose_track(TrackKind::Subtitle, (!on).then_some(&first.id));
        self.notice(if on {
            "Subtitles: off"
        } else {
            "Subtitles: on"
        });
    }

    /// The next speaker or headphone. After the last one comes the Windows default.
    pub fn next_output(&mut self) {
        if self.player.outputs.is_empty() {
            self.ask_for_outputs();
            return self.notice("Looking for speakers. Press Shift+A again.");
        }
        let names = self.player.outputs.iter().map(|o| &o.name);
        let names: Vec<Option<String>> = std::iter::once(None)
            .chain(names.cloned().map(Some))
            .collect();
        let now = names.iter().position(|n| *n == self.player.output);
        let next = names[now.map_or(0, |n| (n + 1) % names.len())].clone();
        let text = next.clone().unwrap_or("Windows default".into());
        self.choose_output(next);
        self.notice(format!("Sound: {text}"));
    }

    pub fn set_volume(&mut self, percent: i32) {
        self.settings.volume = percent.clamp(0, 200) as u32;
        self.settings.muted = false;
        self.sync_volume();
    }

    pub fn toggle_mute(&mut self) {
        self.settings.muted = !self.settings.muted;
        self.sync_volume();
    }

    pub fn sync_volume(&mut self) {
        let (volume, muted) = (self.settings.volume, self.settings.muted);
        if let Some(pipeline) = &self.player.pipeline {
            pipeline.set_volume(volume);
            pipeline.set_muted(muted);
        }
        self.hubs(|h| {
            h.set_volume(volume as i32);
            h.set_muted(muted);
        });
        self.settings_changed = true;
    }

    pub fn step_delay(&mut self, kind: TrackKind, by: i32) {
        let Some(pipeline) = &self.player.pipeline else {
            return;
        };
        let by = by as i64 * 50;
        if kind == TrackKind::Audio {
            self.player.audio_delay += by;
            pipeline.set_audio_delay(self.player.audio_delay);
            self.notice(format!("Sound delay {} ms", self.player.audio_delay));
        } else {
            self.player.subtitle_delay += by;
            pipeline.set_subtitle_delay(self.player.subtitle_delay);
            self.notice(format!("Subtitle delay {} ms", self.player.subtitle_delay));
        }
        self.refresh_menu();
    }

    pub fn choose_track(&mut self, kind: TrackKind, id: Option<&str>) {
        if let Some(pipeline) = &self.player.pipeline {
            pipeline.select(kind, id);
        }
        self.refresh_menu();
    }

    /// The next track, or the previous one. Subtitles also have "off" between last and first.
    pub fn cycle_track(&mut self, kind: TrackKind, back: bool) {
        let tracks = self.player.tracks(kind);
        let mut places: Vec<_> = tracks.iter().map(Some).collect();
        if kind == TrackKind::Subtitle {
            places.push(None);
        }
        let now = places
            .iter()
            .position(|t| t.is_none_or(|t| t.selected))
            .unwrap_or(0);
        let count = places.len().max(1);
        let to = (now + if back { count - 1 } else { 1 }) % count;
        let next = places.get(to).copied().flatten();
        let what = match kind {
            TrackKind::Audio => "Audio",
            TrackKind::Subtitle => "Subtitles",
        };
        if tracks.is_empty() {
            return self.notice(format!("{what}: none in this file"));
        }
        self.choose_track(kind, next.map(|t| t.id.as_str()));
        self.notice(format!("{what}: {}", next.map_or("off", |t| &t.label)));
    }

    pub fn choose_output(&mut self, name: Option<String>) {
        let output = self.player.outputs.iter();
        let output = output.clone().find(|o| Some(&o.name) == name.as_ref());
        let result = self.player.pipeline.as_ref().map(|p| p.set_output(output));
        self.player.output = name;
        match result {
            Some(Err(e)) => self.notice(e),
            _ => self.reopen(),
        }
    }

    pub fn load_subtitles(&mut self, file: PathBuf) {
        let (ffmpeg, to) = (self.jobs.ffmpeg().ok(), self.paths.subtitles());
        let request = self.player.request;
        std::thread::spawn(move || {
            let ready = readable_subtitles(&file, ffmpeg.as_ref().map(|f| f.ffmpeg.as_path()), &to);
            send(move |a| match ready {
                Some(file) if a.player.request == request => {
                    a.player.subtitles = Some(file);
                    a.reopen();
                }
                Some(_) => {}
                None => a.notice("That subtitle file could not be read"),
            });
        });
    }

    /// Starts counting a new view of the library video that is open.
    fn start_view(&mut self) {
        self.save_view();
        let player = &mut self.player;
        let video = player.media.as_ref().filter(|m| m.kind == Kind::Video);
        player.viewing = video.and_then(|m| m.video).map(|video| Viewing {
            video,
            started: now_ms(),
            played: Duration::ZERO,
            ticked: Instant::now(),
            counting: false,
            request: player.request,
        });
        player.count_time();
    }

    /// Writes down how long the current view has played so far.
    fn save_view(&mut self) {
        self.player.count_time();
        let Some(viewing) = &self.player.viewing else {
            return;
        };
        if viewing.played.is_zero() {
            return;
        }
        let (video, started) = (viewing.video, viewing.started);
        let watched = viewing.played.as_millis() as i64;
        let length = self.player.duration.as_millis() as i64;
        self.library
            .run(move |store| store.record_view(video, started, watched, length));
    }

    /// Saves where the current video is. Images, GIFs, and opened files are not remembered.
    pub fn save_position(&mut self) {
        self.save_view();
        let player = &mut self.player;
        if player.stage != Stage::Running || !player.is_video() {
            return;
        }
        player.saved = Instant::now();
        let Some(id) = player.media.as_ref().and_then(|m| m.video) else {
            return;
        };
        let (at, length) = (
            player.position.as_millis() as i64,
            player.duration.as_millis() as i64,
        );
        self.library
            .run(move |store| store.save_position(id, at, length));
        self.edit_shown(id, |v| {
            v.position = Some(at);
            v.finished = length > 0 && at * 100 >= length * 95;
        });
    }

    pub fn stop_player(&mut self) {
        self.save_position();
        self.close_pop();
        self.close_mirrors(|_| true);
        let player = &mut self.player;
        player.request += 1;
        player.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(pipeline) = &player.pipeline {
            let _ = pipeline.stop();
        }
        (player.picture, player.media, player.waiting) = (None, None, None);
        player.viewing = None;
        player.stage = Stage::Opening;
        player.queue.stop(player.ended);
        self.sync_queue();
        self.check_like();
        self.close_trim();
        self.set_playing(false);
        self.hubs(|h| {
            h.set_has_media(false);
            h.set_loading(false);
        });
        self.show_frame(Image::default());
        self.update_title();
        if self.place.page == Page::Player {
            self.back();
        } else {
            self.reload();
        }
    }

    /// Called five times a second.
    pub fn player_tick(&mut self) {
        self.player.count_time();
        let player = &mut self.player;
        if !player.is_video() {
            return;
        }
        if player.stage != Stage::Running {
            let waited = player.opened.elapsed() > OPEN_LIMIT;
            if waited && self.main.global::<Hub>().get_loading() {
                let name = player.media.as_ref().map(|m| m.name.clone());
                self.failed(&name.unwrap_or_default(), "It took too long to open.");
            }
            return;
        }
        if player.playing && !player.seeking {
            let pipeline = player.pipeline.as_ref();
            if let Some(at) = pipeline.and_then(|p| p.position()) {
                player.position = at;
            }
            if player.duration.is_zero()
                && let Some(length) = pipeline.and_then(|p| p.duration())
            {
                player.duration = length;
            }
            if player.saved.elapsed() > SAVE_EVERY {
                self.save_position();
            }
            self.show_time();
        }
    }

    fn show_time(&self) {
        let player = &self.player;
        if !player.is_video() {
            return self.hubs(|h| {
                h.set_position(0.0);
                h.set_elapsed("-:--".into());
                h.set_total("-:--".into());
            });
        }
        let length = player.duration.as_secs_f32();
        let share = if length > 0.0 {
            player.position.as_secs_f32() / length
        } else {
            0.0
        };
        let elapsed = clock(player.position.as_millis() as i64);
        let total = if length > 0.0 {
            clock(player.duration.as_millis() as i64)
        } else {
            "-:--".into()
        };
        self.hubs(|h| {
            h.set_position(share.min(1.0));
            h.set_elapsed(elapsed.as_str().into());
            h.set_total(total.as_str().into());
        });
    }

    /// Called before each frame of a window that can show the video. Shows the newest video frame.
    pub fn draw_video(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let player = &mut self.player;
        let Some(frame) = player.sink.as_ref().and_then(|s| s.take_latest()) else {
            return;
        };
        if !player.is_video() || player.stage == Stage::Opening && player.start > Duration::ZERO {
            // The first frame would flash before the video goes to its saved place.
            return;
        }
        if player.backdrop.is_none() {
            player.backdrop = Some(Backdrop::new(device, queue));
        }
        match player.importer.import(frame, device, queue) {
            Ok(image) => self.show_frame(image),
            Err(e) => log::error!("{e}"),
        }
    }

    // ---- queue ----

    pub fn queue_view(&mut self, height: f32, top: f32) {
        self.player.queue_view = (height, top);
        self.sync_queue();
    }

    /// Brings the current video into view.
    pub fn scroll_queue(&mut self) {
        let queue = &self.player.queue;
        let current = queue.current().map(|e| e.id);
        let at = queue.entries().iter().position(|e| Some(e.id) == current);
        let top = at.unwrap_or(0).saturating_sub(2) as f32 * QUEUE_LINE;
        self.player.queue_view.1 = top;
        self.hubs(|h| {
            h.set_queue_count(self.player.queue.entries().len() as i32);
            h.set_queue_scroll(-top);
        });
    }

    pub fn sync_queue(&mut self) {
        let player = &self.player;
        let (height, top) = player.queue_view;
        let current = player.queue.current().map(|e| e.id);
        let entries = player.queue.entries();
        let first = ((top / QUEUE_LINE).max(0.0) as usize).min(entries.len());
        let count = (height / QUEUE_LINE) as usize + 2;
        let rows = entries.iter().enumerate().skip(first).take(count);
        let rows = rows.map(|(index, e)| QueueRow {
            id: e.id as i32,
            index: index as i32,
            name: e.name.as_str().into(),
            length: if e.length > 0 {
                clock(e.length).into()
            } else {
                Default::default()
            },
            current: Some(e.id) == current,
            available: e.available,
        });
        super::browse::place(&player.rows, first, rows.collect());
        let (random, repeat) = (player.queue.is_shuffled(), player.queue.repeat as i32);
        self.hubs(|h| {
            h.set_queue_count(entries.len() as i32);
            h.set_queue(player.rows.clone().into());
            h.set_random(random);
            h.set_repeat(repeat);
        });
    }

    pub fn toggle_random(&mut self) {
        let on = !self.player.queue.is_shuffled();
        self.player.queue.set_shuffled(on);
        self.scroll_queue();
        self.sync_queue();
        self.notice(if on { "Random is on" } else { "Random is off" });
    }

    pub fn cycle_repeat(&mut self) {
        self.set_repeat(self.player.queue.repeat.next());
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.player.queue.repeat = repeat;
        self.sync_queue();
    }

    /// Remembers what the owner added. The sidebar offers it while nothing plays.
    pub fn note_queue(&mut self) {
        let queue = self.player.queue.added(self.player.ended);
        let waiting = self.player.media.is_none() && !queue.0.is_empty();
        if queue != self.settings.queue {
            self.settings.queue = queue;
            self.settings_changed = true;
        }
        if waiting != self.queue_waiting {
            self.queue_waiting = waiting;
            self.update_side();
        }
    }

    /// Goes on with the queue after nothing played.
    pub fn resume_queue(&mut self) {
        let Some(id) = self.player.queue.resume() else {
            return self.notice("Nothing in the queue can be played");
        };
        self.play_queue_row(id);
        self.show_player();
        if !self.queue_open {
            self.toggle_queue();
        }
        self.scroll_queue();
        self.sync_queue();
    }

    pub fn clear_queue(&mut self) {
        self.player.queue.clear();
        self.scroll_queue();
        self.sync_queue();
    }

    pub fn sort_queue(&mut self) {
        self.player
            .queue
            .sort_by(|a, b| compare_names(&a.name, &b.name));
        self.sync_queue();
    }

    /// Checks which queued videos can still be played, after drives or files change.
    pub fn refresh_queue(&mut self) {
        let ids: Vec<i64> = self
            .player
            .queue
            .entries()
            .iter()
            .filter_map(|e| match e.item {
                QueueItem::Library(id) => Some(id),
                QueueItem::File(_) => None,
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        self.library.run(move |store| {
            let mut playable = std::collections::HashSet::new();
            for id in ids {
                if store.video(id)?.is_some_and(|v| v.is_playable()) {
                    playable.insert(id);
                }
            }
            send(move |a| {
                a.player.queue.update(|e| {
                    if let QueueItem::Library(id) = e.item {
                        e.available = playable.contains(&id);
                    }
                });
                a.sync_queue();
                let gone = a.player.media.as_ref().filter(|m| !m.file.exists());
                if let Some(name) = gone.map(|m| m.name.clone())
                    && a.player.playing
                {
                    a.failed(&name, "Its drive was disconnected.");
                }
            });
            Ok(())
        });
    }
}

/// A file that is not part of the library.
pub fn file_entry(file: PathBuf) -> Entry {
    Entry {
        id: 0,
        name: name_of(&file),
        item: QueueItem::File(file),
        length: 0,
        available: true,
        place: None,
        added: false,
    }
}

pub fn entry(video: &Video) -> Entry {
    Entry {
        id: 0,
        item: QueueItem::Library(video.id),
        name: video.name.clone(),
        length: if video.kind() == Kind::Video {
            video.duration.unwrap_or(0)
        } else {
            0
        },
        available: video.is_playable(),
        added: false,
        place: Some((video.drive, video.path.clone())),
    }
}

/// GStreamer reads `.srt` files by themselves, but not `.ass` files, so those are converted.
fn readable_subtitles(file: &Path, ffmpeg: Option<&Path>, folder: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let kind = file.extension()?.to_str()?.to_ascii_lowercase();
    if kind != "ass" && kind != "ssa" {
        return Some(file.to_path_buf());
    }
    let name = blake3::hash(file.to_string_lossy().as_bytes()).to_hex();
    let to = folder.join(format!("{}.srt", &name[..16]));
    let status = Command::new(ffmpeg?)
        .args(["-v", "error", "-y", "-protocol_whitelist", "file", "-i"])
        .arg(file)
        .arg(&to)
        .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
        .status();
    status.is_ok_and(|s| s.success()).then_some(to)
}
