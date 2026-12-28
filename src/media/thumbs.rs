use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use image::{DynamicImage, ImageDecoder, ImageReader};

use super::{TIME_LIMIT, run};
use crate::error::{AppError, Result};
use crate::paths::{AppPaths, Ffmpeg, LARGE, SMALL};

/// Pictures with a lower average brightness, out of 255, count as nearly black.
const NEARLY_BLACK: f64 = 16.0;

/// Makes both sizes. Takes the first picture that is not nearly black, or else the brightest.
pub fn make(
    ffmpeg: &Ffmpeg,
    file: &Path,
    duration: i64,
    paths: &AppPaths,
    video: i64,
    cancel: &AtomicBool,
) -> Result<()> {
    let seconds = duration as f64 / 1000.0;
    let times = if duration > 0 {
        vec![
            seconds * 0.1,
            seconds * 0.2,
            seconds * 0.35,
            seconds * 0.5,
            0.0,
        ]
    } else {
        vec![10.0, 0.0]
    };
    let part = paths.thumb(video, LARGE).with_extension("part");
    let mut best: Option<(f64, DynamicImage)> = None;
    let mut problem = AppError::FfmpegFailed("no picture could be read".into());
    for time in times {
        // The very start is only for files where nothing else worked.
        if time == 0.0 && best.is_some() {
            break;
        }
        let picture = grab(ffmpeg, file, time, &part, cancel).and_then(|()| open(&part));
        let _ = std::fs::remove_file(&part);
        match picture {
            Ok(picture) => {
                let light = brightness(&picture);
                if best.as_ref().is_none_or(|(b, _)| light > *b) {
                    best = Some((light, picture));
                }
                if light >= NEARLY_BLACK {
                    break;
                }
            }
            Err(AppError::Cancelled) => return Err(AppError::Cancelled),
            Err(e) => problem = e,
        }
    }
    let (_, picture) = best.ok_or(problem)?;
    save(&picture, paths, video)
}

fn grab(ffmpeg: &Ffmpeg, file: &Path, time: f64, to: &Path, cancel: &AtomicBool) -> Result<()> {
    run(
        Command::new(&ffmpeg.ffmpeg)
            .args(["-v", "error", "-y", "-protocol_whitelist", "file"])
            .args(["-ss", &format!("{time:.3}"), "-i"])
            .arg(file)
            .args(["-map", "0:V:0", "-frames:v", "1", "-vf"])
            // The first step undoes pixels that are not square.
            .arg(format!(
                "scale=iw*sar:ih,scale='min({LARGE},iw)':'min({LARGE},ih)':force_original_aspect_ratio=decrease"
            ))
            .args(["-q:v", "3", "-c:v", "mjpeg", "-f", "image2", "-update", "1"])
            .arg(to),
        Some(TIME_LIMIT),
        cancel,
        |_| {},
    )?;
    Ok(())
}

/// Opens a picture by what it holds, whatever its name says, and turns it the right way up.
pub fn open(file: &Path) -> Result<DynamicImage> {
    let problem = |e| AppError::Io(format!("{}: {e}", file.display()));
    let mut reader = ImageReader::open(file)?
        .with_guessed_format()?
        .into_decoder()
        .map_err(problem)?;
    let turned = reader.orientation().map_err(problem)?;
    let mut picture = DynamicImage::from_decoder(reader).map_err(problem)?;
    picture.apply_orientation(turned);
    Ok(picture)
}

fn brightness(picture: &DynamicImage) -> f64 {
    let small = picture.thumbnail(64, 64).to_luma8();
    small.pixels().map(|p| p.0[0] as f64).sum::<f64>() / small.pixels().len().max(1) as f64
}

/// Writes both sizes.
pub fn save(picture: &DynamicImage, paths: &AppPaths, video: i64) -> Result<()> {
    write(picture, LARGE, &paths.thumb(video, LARGE))?;
    write(picture, SMALL, &paths.thumb(video, SMALL))
}

/// Writes beside the final name first, so a half-written picture is never shown.
fn write(picture: &DynamicImage, longest: u32, to: &Path) -> Result<()> {
    let picture = if picture.width().max(picture.height()) > longest {
        picture.thumbnail(longest, longest)
    } else {
        picture.clone()
    };
    let part = to.with_extension("tmp");
    let mut data = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 88)
        .encode_image(&picture.to_rgb8())
        .map_err(|e| AppError::Io(e.to_string()))?;
    std::fs::write(&part, data.into_inner())?;
    std::fs::rename(part, to)?;
    Ok(())
}

/// Copies the owner's picture into the app's folder and uses it for both sizes.
pub fn set_custom(paths: &AppPaths, video: i64, from: &Path) -> Result<()> {
    let picture = open(from)?;
    write(&picture, LARGE, &paths.custom(video))?;
    save(&picture, paths, video)
}

/// Uses the picture at `time`, in seconds, as the owner's own thumbnail.
pub fn set_custom_frame(
    ffmpeg: &Ffmpeg,
    paths: &AppPaths,
    video: i64,
    file: &Path,
    time: f64,
) -> Result<()> {
    let part = paths.custom(video).with_extension("part");
    let result = grab(ffmpeg, file, time, &part, &AtomicBool::new(false))
        .and_then(|()| set_custom(paths, video, &part));
    let _ = std::fs::remove_file(part);
    result
}

pub fn clear_custom(paths: &AppPaths, video: i64) {
    let _ = std::fs::remove_file(paths.custom(video));
    paths.remove_images(video);
}
