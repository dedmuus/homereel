use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use serde::Deserialize;

use super::{TIME_LIMIT, run};
use crate::error::{AppError, Result};
use crate::paths::Ffmpeg;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// In milliseconds.
    pub duration: Option<i64>,
    /// Some files do not begin at time zero. In seconds.
    pub start_time: f64,
    /// As shown, after any rotation.
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub kind: TrackKind,
    pub codec: String,
    /// In seconds.
    pub start_time: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
    /// Cover art, attached fonts, time codes, and so on.
    Other,
}

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
    start_time: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    start_time: Option<String>,
    duration: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    attached_pic: i64,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<f64>,
}

pub fn details(ffmpeg: &Ffmpeg, file: &Path, cancel: &AtomicBool) -> Result<Details> {
    let text = run(
        Command::new(&ffmpeg.ffprobe)
            .args(["-v", "error", "-protocol_whitelist", "file"])
            .args(["-show_format", "-show_streams", "-of", "json"])
            .arg(file),
        Some(TIME_LIMIT),
        cancel,
        |_| {},
    )?;
    let output: Output =
        serde_json::from_str(&text).map_err(|e| AppError::FfmpegFailed(e.to_string()))?;
    read(output)
}

fn seconds(text: &Option<String>) -> Option<f64> {
    text.as_ref()?.parse().ok()
}

fn read(output: Output) -> Result<Details> {
    let mut found = Details::default();
    for s in &output.streams {
        let kind = match s.codec_type.as_deref() {
            Some("video") if s.disposition.attached_pic == 0 => TrackKind::Video,
            Some("audio") => TrackKind::Audio,
            Some("subtitle") => TrackKind::Subtitle,
            _ => TrackKind::Other,
        };
        let name = s.codec_name.clone().or(s.codec_type.clone());
        let codec = name.unwrap_or_else(|| "unknown".into());
        if kind == TrackKind::Video && found.video_codec.is_none() {
            let turned = s
                .side_data_list
                .iter()
                .filter_map(|d| d.rotation)
                .any(|r| (r.abs() / 90.0).round() as i64 % 2 == 1);
            (found.width, found.height) = if turned {
                (s.height, s.width)
            } else {
                (s.width, s.height)
            };
            found.video_codec = Some(codec.clone());
            found.duration = seconds(&s.duration).map(|d| (d * 1000.0) as i64);
        }
        if kind == TrackKind::Audio && found.audio_codec.is_none() {
            found.audio_codec = Some(codec.clone());
        }
        found.tracks.push(Track {
            kind,
            codec,
            start_time: seconds(&s.start_time),
        });
    }
    if found.video_codec.is_none() {
        return Err(AppError::FfmpegFailed("there is no video in it".into()));
    }
    if let Some(format) = output.format {
        let whole = seconds(&format.duration).map(|d| (d * 1000.0) as i64);
        found.duration = whole.or(found.duration);
        found.start_time = seconds(&format.start_time).unwrap_or(0.0);
    }
    found.duration = found.duration.filter(|d| *d > 0);
    Ok(found)
}
