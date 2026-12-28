use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use video_hub::media::thumbs;
use video_hub::paths::{AppPaths, SMALL};

/// About half a megabyte each.
const KEPT: usize = 240;
const THREADS: usize = 2;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

struct Kept {
    /// `None` when there is no thumbnail yet.
    image: Option<Image>,
    used: u64,
}

struct Request {
    video: i64,
    version: u32,
    file: PathBuf,
}

/// The small thumbnails in memory. The ones not used for the longest time are dropped first.
pub struct Thumbs {
    paths: AppPaths,
    kept: HashMap<i64, Kept>,
    /// Goes up when a thumbnail changes, so a late old picture is ignored.
    versions: HashMap<i64, u32>,
    clock: u64,
    waiting: Arc<(Mutex<Vec<Request>>, Condvar)>,
}

impl Thumbs {
    /// `ready` is called on a loading thread. Its values go to `add`.
    pub fn new(
        paths: AppPaths,
        ready: impl Fn(i64, u32, Option<Pixels>) + Clone + Send + 'static,
    ) -> Self {
        let waiting = Arc::<(Mutex<Vec<Request>>, Condvar)>::default();
        for _ in 0..THREADS {
            let (waiting, ready) = (waiting.clone(), ready.clone());
            std::thread::spawn(move || {
                loop {
                    let mut list = waiting.0.lock().unwrap();
                    while list.is_empty() {
                        list = waiting.1.wait(list).unwrap();
                    }
                    let next = list.remove(0);
                    drop(list);
                    ready(next.video, next.version, load(&next.file));
                }
            });
        }
        Self {
            paths,
            kept: HashMap::new(),
            versions: HashMap::new(),
            clock: 0,
            waiting,
        }
    }

    pub fn get(&mut self, video: i64) -> Option<Image> {
        self.clock += 1;
        let kept = self.kept.get_mut(&video)?;
        kept.used = self.clock;
        kept.image.clone()
    }

    /// Loads these and forgets earlier wishes. Give them in the order they matter.
    pub fn want(&self, videos: impl IntoIterator<Item = i64>) {
        let requests = videos
            .into_iter()
            .filter(|v| !self.kept.contains_key(v))
            .map(|video| Request {
                video,
                version: self.version(video),
                file: self.paths.thumb(video, SMALL),
            })
            .collect();
        *self.waiting.0.lock().unwrap() = requests;
        self.waiting.1.notify_all();
    }

    pub fn add(&mut self, video: i64, version: u32, pixels: Option<Pixels>) {
        if version != self.version(video) {
            return;
        }
        self.clock += 1;
        let (image, used) = (pixels.map(Image::from_rgba8), self.clock);
        self.kept.insert(video, Kept { image, used });
        if self.kept.len() > KEPT + KEPT / 4 {
            let mut times: Vec<u64> = self.kept.values().map(|k| k.used).collect();
            times.sort_unstable();
            let oldest = times[times.len() - KEPT];
            self.kept.retain(|_, k| k.used >= oldest);
        }
    }

    /// Call when a video's thumbnail was made or replaced.
    pub fn changed(&mut self, video: i64) {
        *self.versions.entry(video).or_default() += 1;
        self.kept.remove(&video);
    }

    fn version(&self, video: i64) -> u32 {
        self.versions.get(&video).copied().unwrap_or(0)
    }
}

fn load(file: &std::path::Path) -> Option<Pixels> {
    if !file.exists() {
        return None;
    }
    let picture = thumbs::open(file)
        .inspect_err(|e| log::warn!("{e}"))
        .ok()?
        .to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(
        picture.as_raw(),
        picture.width(),
        picture.height(),
    ))
}
