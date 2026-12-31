#![windows_subsystem = "windows"]

mod app;

/// Everything Slint made from `ui/`.
mod ui {
    slint::include_modules!();
}

use std::path::{Path, PathBuf};
use std::time::Instant;

use homereel::error::{AppError, Result};
use homereel::library::db;
use homereel::paths::{AppPaths, own_folder};
use homereel::platform::single::SingleCopy;
use homereel::platform::{graphics, opening};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use simplelog::{ConfigBuilder, LevelFilter, WriteLogger};

/// Used when the app was not put here by its installer, such as during development.
const GSTREAMER: &str = r"C:\gstreamer\bin";

/// The log starts again after it reaches this size.
const LOG_LIMIT: u64 = 2_000_000;

fn main() {
    let started = Instant::now();
    // Asked first, because an update renames this file while it runs.
    let app = std::env::current_exe();
    let result = find_gstreamer()
        .and_then(|()| start(started))
        .and_then(|again| if again { open_again(&app?) } else { Ok(()) });
    if let Err(e) = result {
        log::error!("{e}");
        MessageDialog::new()
            .set_level(MessageLevel::Error)
            .set_title("Homereel")
            .set_description(e.to_string())
            .show();
    }
}

/// Starts the version that an update put in place. This one has let go of the library by now.
fn open_again(app: &Path) -> Result<()> {
    std::process::Command::new(app).spawn()?;
    Ok(())
}

/// The app must also start where PATH does not have GStreamer, such as from a desktop shortcut
/// before Windows has been restarted. Its own helper programs get the same PATH.
fn find_gstreamer() -> Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let own = own_folder().map(|f| f.join(r"gstreamer\bin"));
    let mut folders: Vec<_> = own.into_iter().chain([PathBuf::from(GSTREAMER)]).collect();
    folders.extend(std::env::split_paths(&path));
    if !folders
        .iter()
        .any(|f| f.join("gstreamer-1.0-0.dll").is_file())
    {
        return Err(AppError::GStreamerMissing);
    }
    if let Ok(path) = std::env::join_paths(folders) {
        // SAFETY: nothing else runs yet.
        unsafe { std::env::set_var("PATH", path) };
    }
    Ok(())
}

/// True if the app should open again.
fn start(started: Instant) -> Result<bool> {
    let paths = AppPaths::from_environment()?;
    // Left where the running copy finds them, which may be this one.
    opening::leave(&paths.opening(), &asked_files())?;
    let Some(_copy) = SingleCopy::claim(paths.root(), || app::send(|a| a.asked_again()))? else {
        return Ok(false);
    };
    start_log(&paths)?;
    // The slowest part of starting, so it goes on beside the rest.
    let graphics = std::thread::spawn(graphics::shared_device);
    if let Err(e) = db::open(&paths) {
        offer_restore(&paths, e)?;
    }
    app::run(paths, started, graphics)
}

/// The files the app was started with, such as a video that was double-clicked.
fn asked_files() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        .filter_map(|f| std::path::absolute(f).ok())
        .filter(|f| f.is_file())
        .collect()
}

fn start_log(paths: &AppPaths) -> Result<()> {
    let file = paths.log();
    let full = std::fs::metadata(&file).is_ok_and(|m| m.len() > LOG_LIMIT);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(file)?;
    // Only this app's own lines, not those of the libraries it uses.
    let config = ConfigBuilder::new()
        .add_filter_allow_str("homereel")
        .build();
    let _ = WriteLogger::init(LevelFilter::Info, config, file);
    std::panic::set_hook(Box::new(|info| log::error!("the app stopped: {info}")));
    Ok(())
}

/// Asks before replacing a damaged library with its latest backup.
fn offer_restore(paths: &AppPaths, problem: AppError) -> Result<()> {
    if problem == AppError::DatabaseTooNew || db::backups(paths).is_empty() {
        return Err(problem);
    }
    let answer = MessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title("Homereel")
        .set_description(format!(
            "{problem}\n\nRestore the latest backup? The damaged library is kept as library-damaged.db."
        ))
        .set_buttons(MessageButtons::YesNo)
        .show();
    if answer != MessageDialogResult::Yes {
        return Err(problem);
    }
    db::restore(paths)
}
