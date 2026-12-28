use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, MOVE_FILE_FLAGS, MoveFileExW};
use windows::core::HSTRING;

use super::probe::{self, TrackKind};
use super::{TIME_LIMIT, run};
use crate::error::{AppError, Result};
use crate::paths::Ffmpeg;

/// FFmpeg's name for each file type that can be trimmed.
fn format_of(file: &Path) -> Option<&'static str> {
    Some(
        match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "mp4" | "m4v" => "mp4",
            "mov" => "mov",
            "3gp" => "3gp",
            "mkv" => "matroska",
            "webm" => "webm",
            "avi" => "avi",
            "flv" => "flv",
            _ => return None,
        },
    )
}

pub fn can_trim(file: &Path) -> Result<()> {
    match format_of(file) {
        Some(_) => Ok(()),
        None => Err(AppError::CannotTrim(
            "This file type can't be trimmed yet.".into(),
        )),
    }
}

/// Where a copy has to start, because only a keyframe is a complete picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// In milliseconds from the start of the video.
    pub at: i64,
    /// Seconds to add when seeking, so FFmpeg does not pick the keyframe before.
    nudge: f64,
}

/// Finds the last keyframe at or before `start`, in milliseconds.
pub fn find_cut(ffmpeg: &Ffmpeg, file: &Path, start: i64, cancel: &AtomicBool) -> Result<Cut> {
    can_trim(file)?;
    let offset = probe::details(ffmpeg, file, cancel)?.start_time;
    // Times are rounded to a millisecond, so a keyframe exactly at the start still counts.
    let start = start as f64 / 1000.0 + offset + 0.001;
    let near = keyframes(ffmpeg, file, Some(start - 20.0), start + 1.0, cancel)?;
    let near = if near.iter().any(|k| *k <= start) {
        near
    } else {
        keyframes(ffmpeg, file, None, start + 1.0, cancel)?
    };
    let before = near.iter().copied().filter(|k| *k <= start);
    let cut = before
        .fold(None, |a: Option<f64>, k| Some(a.map_or(k, |a| a.max(k))))
        .or(near.first().copied())
        .ok_or_else(|| AppError::CannotTrim("No place to start the copy was found.".into()))?;
    let next = near.iter().copied().filter(|k| *k > cut);
    let gap = next.fold(f64::INFINITY, f64::min) - cut;
    Ok(Cut {
        at: ((cut - offset).max(0.0) * 1000.0).round() as i64,
        nudge: (gap / 2.0).min(0.15),
    })
}

fn keyframes(
    ffmpeg: &Ffmpeg,
    file: &Path,
    from: Option<f64>,
    to: f64,
    cancel: &AtomicBool,
) -> Result<Vec<f64>> {
    let from = from.filter(|f| *f > 0.0);
    let from = from.map_or(String::new(), |f| format!("{f:.3}"));
    let text = run(
        Command::new(&ffmpeg.ffprobe)
            .args(["-v", "error", "-protocol_whitelist", "file"])
            .args(["-select_streams", "v:0", "-read_intervals"])
            .arg(format!("{from}%{to:.3}"))
            .args(["-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"])
            .arg(file),
        Some(TIME_LIMIT),
        cancel,
        |_| {},
    )?;
    let mut times: Vec<f64> = text
        .lines()
        .filter_map(|line| line.split_once(','))
        .filter(|(_, flags)| flags.contains('K'))
        .filter_map(|(time, _)| time.parse().ok())
        .collect();
    times.sort_by(f64::total_cmp);
    Ok(times)
}

#[derive(Clone, Debug)]
pub struct Trim {
    pub file: PathBuf,
    pub cut: Cut,
    /// In milliseconds from the start of the video.
    pub end: i64,
    pub destination: PathBuf,
    /// Keep only picture, sound, and subtitles. Used after `Failure::Tracks`.
    pub leave_out_others: bool,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// These tracks may be the reason. Trying again without them can work.
    Tracks {
        names: Vec<String>,
        reason: String,
    },
    Other(AppError),
}

impl From<AppError> for Failure {
    fn from(e: AppError) -> Self {
        Self::Other(e)
    }
}

/// `<name> trimmed.<ext>` beside the original.
pub fn default_name(file: &Path) -> PathBuf {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let kind = file.extension().unwrap_or_default().to_string_lossy();
    file.with_file_name(format!("{name} trimmed.{kind}"))
}

/// Copies part of a video to a new file and gives its final name. The original is only read.
/// `progress` gets 0 to 100.
pub fn trim(
    ffmpeg: &Ffmpeg,
    job: &Trim,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u32) + Send,
) -> std::result::Result<PathBuf, Failure> {
    let format = format_of(&job.destination).filter(|_| can_trim(&job.file).is_ok());
    let format = format
        .ok_or_else(|| AppError::CannotTrim("This file type can't be trimmed yet.".to_string()))?;
    if job.end <= job.cut.at {
        return Err(AppError::CannotTrim("The end must be after the start.".into()).into());
    }
    let details = probe::details(ffmpeg, &job.file, cancel)?;
    let wanted = (job.end - job.cut.at) as f64 / 1000.0;
    let share = match details.duration {
        Some(whole) => (wanted * 1000.0 / whole as f64).min(1.0),
        None => 1.0,
    };
    let size = std::fs::metadata(&job.file).map_err(AppError::from)?.len();
    if free_space(&job.destination)? < (size as f64 * share * 1.05) as u64 + 10_000_000 {
        return Err(AppError::NotEnoughSpace.into());
    }

    let mut part = job.destination.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(&part);
    let seek = job.cut.at as f64 / 1000.0 + job.cut.nudge;
    let mut command = Command::new(&ffmpeg.ffmpeg);
    command
        .args(["-v", "error", "-n", "-protocol_whitelist", "file"])
        .args(["-progress", "pipe:1", "-nostats"])
        .args(["-ss", &format!("{seek:.6}"), "-i"])
        .arg(&job.file)
        .args(["-t", &format!("{:.6}", job.end as f64 / 1000.0 - seek)]);
    let maps: &[&str] = if job.leave_out_others {
        &["0:V", "0:a?", "0:s?"]
    } else {
        &["0"]
    };
    for map in maps {
        command.args(["-map", map]);
    }
    command
        .args([
            "-c",
            "copy",
            "-avoid_negative_ts",
            "make_zero",
            "-f",
            format,
        ])
        .arg(&part);
    let copied = run(&mut command, None, cancel, |line| {
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.parse::<f64>().ok())
        {
            progress((us / 1e4 / wanted).clamp(0.0, 100.0) as u32);
        }
    });
    let result = copied
        .and_then(|_| check(ffmpeg, &part, wanted, cancel))
        .and_then(|()| finish(&part, &job.destination));
    result.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        let others: Vec<String> = details
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Other)
            .map(|t| t.codec.clone())
            .collect();
        match e {
            AppError::FfmpegFailed(reason) if !job.leave_out_others && !others.is_empty() => {
                Failure::Tracks {
                    names: others,
                    reason,
                }
            }
            e => Failure::Other(e),
        }
    })
}

/// The length alone does not catch every bad copy, so the tracks' starts are compared too.
fn check(ffmpeg: &Ffmpeg, file: &Path, wanted: f64, cancel: &AtomicBool) -> Result<()> {
    let bad = |why: String| {
        Err(AppError::CannotTrim(format!(
            "The copy was not right: {why}"
        )))
    };
    let new = probe::details(ffmpeg, file, cancel)?;
    let length = new.duration.unwrap_or(0) as f64 / 1000.0;
    if (length - wanted).abs() > 1.0 {
        return bad(format!("it is {length:.1} s long instead of {wanted:.1} s"));
    }
    let start = |kind| new.tracks.iter().find(|t| t.kind == kind)?.start_time;
    if let (Some(picture), Some(sound)) = (start(TrackKind::Video), start(TrackKind::Audio))
        && (picture - sound).abs() > 0.5
    {
        return bad("the picture and sound do not start together".into());
    }
    Ok(())
}

/// Gives the copy its final name. Adds a number if a file with that name exists.
fn finish(part: &Path, wanted: &Path) -> Result<PathBuf> {
    let name = wanted.file_stem().unwrap_or_default().to_string_lossy();
    let kind = wanted.extension().unwrap_or_default().to_string_lossy();
    for n in 1.. {
        let to = match n {
            1 => wanted.to_path_buf(),
            n => wanted.with_file_name(format!("{name} ({n}).{kind}")),
        };
        if to.exists() {
            continue;
        }
        // Without the replace flag, Windows refuses if the name was taken meanwhile.
        // SAFETY: both names live through the call.
        let moved = unsafe {
            MoveFileExW(
                &HSTRING::from(part),
                &HSTRING::from(to.as_path()),
                MOVE_FILE_FLAGS(0),
            )
        };
        match moved {
            Ok(()) => return Ok(to),
            Err(_) if to.exists() => continue,
            Err(e) => return Err(AppError::Io(e.message())),
        }
    }
    unreachable!("the numbers do not run out")
}

fn free_space(file: &Path) -> Result<u64> {
    let folder = file.parent().unwrap_or(Path::new("."));
    let mut free = 0u64;
    // SAFETY: free is valid for the call.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }
        .map_err(|e| AppError::Io(e.message()))?;
    Ok(free)
}
