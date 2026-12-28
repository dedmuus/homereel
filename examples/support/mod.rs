//! Shared by the test windows.

use std::path::PathBuf;

use gstreamer::ClockTime;
use slint::wgpu_30::{WGPUConfiguration, WGPUSettings, wgpu};
use video_hub::player::video_sink::Frame;

/// The full path, without Windows' \\?\ prefix, which is not valid in a file address.
pub fn video_file(arg: &str) -> std::io::Result<PathBuf> {
    let full = PathBuf::from(arg).canonicalize()?;
    Ok(PathBuf::from(
        full.to_string_lossy().trim_start_matches(r"\\?\"),
    ))
}

pub fn choose_drawing() -> Result<(), slint::PlatformError> {
    let mut settings = WGPUSettings::default();
    settings.backends = wgpu::Backends::DX12;
    slint::BackendSelector::new()
        .require_wgpu_30(WGPUConfiguration::Automatic(settings))
        .select()
}

#[derive(Default)]
pub struct PlaybackStats {
    /// Frame waiting to be drawn: when it was due, and its place in the file.
    pending: Option<(ClockTime, ClockTime)>,
    first: Option<ClockTime>,
    last: ClockTime,
    shown: u64,
    /// Positive means the picture is later than the sound.
    late_ms: Vec<f32>,
    pub ended: Option<String>,
    /// Width, height, and frames per second.
    format: (u32, u32, f64),
}

impl PlaybackStats {
    pub fn received(&mut self, frame: &Frame) {
        self.format = (frame.width, frame.height, frame.rate);
        if !frame.preroll {
            self.pending = Some((frame.running_time, frame.pts));
        }
    }

    /// `now` is the sound clock when the window was drawn.
    pub fn shown(&mut self, now: Option<ClockTime>) {
        let (Some((due, pts)), Some(now)) = (self.pending.take(), now) else {
            return;
        };
        self.late_ms
            .push((now.nseconds() as f64 - due.nseconds() as f64) as f32 / 1e6);
        self.first.get_or_insert(pts);
        self.last = pts;
        self.shown += 1;
    }

    pub fn print(&self, decoders: &[String]) {
        println!(
            "ended: {}",
            self.ended.as_deref().unwrap_or("time limit or Esc")
        );
        println!("decoders: {}", decoders.join(", "));
        let Some(first) = self.first else {
            println!("no picture was shown");
            return;
        };
        let (width, height, rate) = self.format;
        let played = (self.last.nseconds() - first.nseconds()) as f64 / 1e9;
        let expected = (played * rate).round() as u64 + 1;
        let dropped = expected.saturating_sub(self.shown);
        // The first second includes starting up, so it is reported apart.
        let steady = self.late_ms.get(rate as usize..).unwrap_or_default();
        let mut lateness: Vec<f32> = steady.iter().map(|ms| ms.abs()).collect();
        lateness.sort_by(f32::total_cmp);
        let startup = self
            .late_ms
            .iter()
            .take(rate as usize)
            .fold(0.0f32, |a, b| a.max(b.abs()));
        println!("size and rate: {width} x {height} at {rate:.3} fps, {played:.1} s played");
        println!(
            "frames: {} shown of {expected}, {dropped} dropped ({:.2}%)",
            self.shown,
            dropped as f64 * 100.0 / expected as f64
        );
        println!(
            "picture against sound: middle {:.1} ms, 99% within {:.1} ms, worst {:.1} ms (first second {startup:.1} ms)",
            percentile(&lateness, 0.5),
            percentile(&lateness, 0.99),
            percentile(&lateness, 1.0)
        );
    }
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    match sorted.len() {
        0 => 0.0,
        n => sorted[((n - 1) as f32 * p) as usize],
    }
}
