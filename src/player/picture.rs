use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, DynamicImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::error::{AppError, Result};
use crate::library::scanner::Kind;
use crate::media::thumbs;

/// The largest side a graphics card is sure to accept.
const LARGEST: u32 = 8192;
/// Browsers also slow down GIFs that ask for less than this.
const SHORTEST: Duration = Duration::from_millis(20);

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

#[derive(Default)]
struct Control {
    paused: bool,
    closed: bool,
}

/// An image or a GIF being shown. Dropping it stops the animation.
pub struct Picture {
    control: Arc<(Mutex<Control>, Condvar)>,
}

impl Picture {
    /// `show` gets every frame, on another thread. An image has one, and a GIF repeats.
    pub fn open(file: PathBuf, show: impl Fn(Result<Pixels>) + Send + 'static) -> Self {
        let control = Arc::<(Mutex<Control>, Condvar)>::default();
        let shared = control.clone();
        std::thread::spawn(move || {
            let result = if Kind::of(&file) == Some(Kind::Gif) {
                animate(&file, &shared, &show)
            } else {
                thumbs::open(&file).map(|p| show(Ok(pixels(p))))
            };
            if let Err(e) = result {
                show(Err(e));
            }
        });
        Self { control }
    }

    pub fn set_paused(&self, paused: bool) {
        self.control.0.lock().unwrap().paused = paused;
        self.control.1.notify_all();
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.control.0.lock().unwrap().closed = true;
        self.control.1.notify_all();
    }
}

fn pixels(picture: DynamicImage) -> Pixels {
    let picture = if picture.width().max(picture.height()) > LARGEST {
        picture.thumbnail(LARGEST, LARGEST)
    } else {
        picture
    };
    let rgba = picture.to_rgba8();
    SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height())
}

/// Reads one frame at a time, so a long GIF does not fill the memory.
fn animate(
    file: &Path,
    control: &(Mutex<Control>, Condvar),
    show: &impl Fn(Result<Pixels>),
) -> Result<()> {
    let problem = |e: image::ImageError| AppError::Playback(e.to_string());
    loop {
        let mut shown = 0;
        let decoder = GifDecoder::new(BufReader::new(File::open(file)?)).map_err(problem)?;
        for frame in decoder.into_frames() {
            let frame = match frame {
                Ok(frame) => frame,
                // A GIF that is cut short still plays up to there.
                Err(_) if shown > 0 => break,
                Err(e) => return Err(problem(e)),
            };
            let asked: Duration = frame.delay().into();
            let delay = if asked < SHORTEST {
                Duration::from_millis(100)
            } else {
                asked
            };
            show(Ok(pixels(frame.into_buffer().into())));
            shown += 1;
            if !wait(control, delay) {
                return Ok(());
            }
        }
        if shown < 2 {
            return Ok(());
        }
    }
}

/// False once the picture is closed.
fn wait(control: &(Mutex<Control>, Condvar), delay: Duration) -> bool {
    let until = Instant::now() + delay;
    let mut state = control.0.lock().unwrap();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if state.closed {
            return false;
        }
        state = if state.paused {
            control.1.wait(state).unwrap()
        } else if left.is_zero() {
            return true;
        } else {
            control.1.wait_timeout(state, left).unwrap().0
        };
    }
}
