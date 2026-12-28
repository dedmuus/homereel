pub mod probe;
pub mod thumbs;
pub mod trim;

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

use crate::error::{AppError, Result};
use crate::library::scanner::Kind;
use crate::paths::{AppPaths, Ffmpeg};
use probe::Details;

/// A damaged file can make FFmpeg run forever.
pub const TIME_LIMIT: Duration = Duration::from_secs(20);
const WORKERS: usize = 2;

/// Reads a video's details if they are not known, and makes its thumbnails.
#[derive(Clone, Debug)]
pub struct Prepare {
    pub video: i64,
    pub file: PathBuf,
    /// In milliseconds. `None` means the details have not been read. 0 means unknown.
    pub duration: Option<i64>,
    /// Off for a video with a custom image that only needs its details read.
    pub thumbnails: bool,
}

#[derive(Debug)]
pub struct Prepared {
    pub video: i64,
    pub details: Option<Details>,
    pub result: Result<()>,
}

struct Queue {
    waiting: VecDeque<Prepare>,
    running: HashMap<i64, Arc<AtomicBool>>,
    limit: usize,
    ffmpeg: Option<Ffmpeg>,
    closed: bool,
}

/// The shared job list. Trimming does not go through it, so it never waits behind thumbnails.
#[derive(Clone)]
pub struct MediaJobs {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl MediaJobs {
    /// `done` is called on a worker thread. A cancelled job is not reported.
    pub fn start(
        paths: AppPaths,
        ffmpeg: Option<Ffmpeg>,
        done: impl Fn(Prepared) + Clone + Send + 'static,
    ) -> Self {
        let shared = Arc::new((
            Mutex::new(Queue {
                waiting: VecDeque::new(),
                running: HashMap::new(),
                limit: WORKERS,
                ffmpeg,
                closed: false,
            }),
            Condvar::new(),
        ));
        for _ in 0..WORKERS {
            let (shared, paths, done) = (Arc::clone(&shared), paths.clone(), done.clone());
            std::thread::spawn(move || {
                while let Some((job, ffmpeg, cancel)) = next(&shared) {
                    let video = job.video;
                    let prepared = prepare(job, ffmpeg, &paths, &cancel);
                    shared.0.lock().unwrap().running.remove(&video);
                    shared.1.notify_all();
                    if !cancel.load(Ordering::Relaxed) {
                        done(prepared);
                    }
                }
            });
        }
        Self { shared }
    }

    /// Replaces the waiting jobs. Jobs already running continue.
    pub fn set_waiting(&self, jobs: Vec<Prepare>) {
        self.edit(|q| {
            q.waiting = jobs
                .into_iter()
                .filter(|j| !q.running.contains_key(&j.video))
                .collect();
        });
    }

    /// Moves jobs for videos on screen to the front, in this order.
    pub fn first(&self, videos: &[i64]) {
        self.edit(|q| {
            for id in videos.iter().rev() {
                if let Some(i) = q.waiting.iter().position(|j| j.video == *id) {
                    let job = q.waiting.remove(i).expect("just found");
                    q.waiting.push_front(job);
                }
            }
        });
    }

    pub fn cancel(&self, video: i64) {
        self.edit(|q| {
            q.waiting.retain(|j| j.video != video);
            if let Some(cancel) = q.running.get(&video) {
                cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    /// Only one job runs at a time while a video plays.
    pub fn set_playing(&self, playing: bool) {
        self.edit(|q| q.limit = if playing { 1 } else { WORKERS });
    }

    pub fn set_ffmpeg(&self, ffmpeg: Option<Ffmpeg>) {
        self.edit(|q| q.ffmpeg = ffmpeg);
    }

    pub fn ffmpeg(&self) -> Result<Ffmpeg> {
        self.shared
            .0
            .lock()
            .unwrap()
            .ffmpeg
            .clone()
            .ok_or(AppError::FfmpegMissing)
    }

    /// Jobs waiting and running.
    pub fn remaining(&self) -> usize {
        let q = self.shared.0.lock().unwrap();
        q.waiting.len() + q.running.len()
    }

    /// Stops everything, for when the app closes.
    pub fn close(&self) {
        self.edit(|q| {
            q.closed = true;
            q.waiting.clear();
            for cancel in q.running.values() {
                cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    fn edit(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.shared.0.lock().unwrap());
        self.shared.1.notify_all();
    }
}

fn next(shared: &(Mutex<Queue>, Condvar)) -> Option<(Prepare, Option<Ffmpeg>, Arc<AtomicBool>)> {
    let mut q = shared.0.lock().unwrap();
    loop {
        if q.closed {
            return None;
        }
        if q.running.len() < q.limit
            && let Some(place) = q
                .waiting
                .iter()
                .position(|j| q.ffmpeg.is_some() || is_picture(&j.file))
            && let Some(job) = q.waiting.remove(place)
        {
            let cancel = Arc::new(AtomicBool::new(false));
            q.running.insert(job.video, cancel.clone());
            return Some((job, q.ffmpeg.clone(), cancel));
        }
        q = shared.1.wait(q).unwrap();
    }
}

/// Images and GIFs are read without FFmpeg.
fn is_picture(file: &Path) -> bool {
    Kind::of(file).is_some_and(|k| k != Kind::Video)
}

fn prepare(
    job: Prepare,
    ffmpeg: Option<Ffmpeg>,
    paths: &AppPaths,
    cancel: &AtomicBool,
) -> Prepared {
    let mut details = None;
    let result = (|| {
        if is_picture(&job.file) {
            let picture = thumbs::open(&job.file)?;
            details = Some(Details {
                width: Some(picture.width().into()),
                height: Some(picture.height().into()),
                ..Default::default()
            });
            if job.thumbnails {
                thumbs::save(&picture, paths, job.video)?;
            }
            return Ok(());
        }
        let ffmpeg = &ffmpeg.ok_or(AppError::FfmpegMissing)?;
        let duration = match job.duration {
            Some(known) => known,
            None => {
                let found = probe::details(ffmpeg, &job.file, cancel)?;
                let duration = found.duration.unwrap_or(0);
                details = Some(found);
                duration
            }
        };
        if job.thumbnails {
            thumbs::make(ffmpeg, &job.file, duration, paths, job.video, cancel)?;
        }
        Ok(())
    })();
    if let Err(e) = &result {
        log::warn!("{}: {e}", job.file.display());
    }
    Prepared {
        video: job.video,
        details,
        result,
    }
}

/// Runs FFmpeg or FFprobe and gives what it printed. `on_line` also gets each line as it comes.
/// The program is ended when cancelled or out of time.
fn run(
    command: &mut Command,
    limit: Option<Duration>,
    cancel: &AtomicBool,
    mut on_line: impl FnMut(&str) + Send,
) -> Result<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).0)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AppError::FfmpegMissing,
            _ => e.into(),
        })?;
    let (out, mut err) = (
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let started = Instant::now();
    std::thread::scope(|threads| {
        let output = threads.spawn(move || {
            let mut text = String::new();
            for line in BufReader::new(out).lines().map_while(|l| l.ok()) {
                on_line(&line);
                text.push_str(&line);
                text.push('\n');
            }
            text
        });
        let problems = threads.spawn(move || {
            let mut text = Vec::new();
            let _ = err.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break Ok(status);
            }
            let late = limit.is_some_and(|l| started.elapsed() > l);
            if late || cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                break Err(if late {
                    AppError::FfmpegFailed("it took too long".into())
                } else {
                    AppError::Cancelled
                });
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let output = output.join().expect("only reads");
        let problems = problems.join().expect("only reads");
        if status?.success() {
            return Ok(output);
        }
        let reason = problems.lines().rev().find(|l| !l.trim().is_empty());
        Err(AppError::FfmpegFailed(
            reason.unwrap_or("no reason was given").trim().to_string(),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_never_ends_is_stopped() {
        let ffmpeg = crate::paths::find_ffmpeg("").expect("this test needs ffmpeg.exe in PATH");
        let endless = ["-re", "-f", "lavfi", "-i", "testsrc", "-f", "null", "-"];
        let started = Instant::now();
        let limit = Some(Duration::from_millis(300));
        let result = run(
            Command::new(ffmpeg.ffmpeg).args(endless),
            limit,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(
            result,
            Err(AppError::FfmpegFailed("it took too long".into()))
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
