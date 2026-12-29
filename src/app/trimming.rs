//! Saving part of a video as a new file.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use homereel::error::AppError;
use homereel::media::trim::{self, Cut, Failure, Trim};
use slint::ComponentHandle;

use super::{App, clock, send};
use crate::ui::Hub;

#[derive(Default)]
pub struct Trimming {
    pub open: bool,
    /// In milliseconds.
    start: Option<i64>,
    end: Option<i64>,
    cut: Option<Cut>,
    /// Goes up with each new start, so a late answer for an old one is ignored.
    search: u64,
    save: Option<Save>,
}

struct Save {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl App {
    pub fn open_trim(&mut self) {
        self.trimming.open = true;
        self.clear_trim_points();
    }

    /// Hides the controls. A copy being saved goes on.
    pub fn close_trim(&mut self) {
        self.trimming.open = false;
        self.clear_trim_points();
    }

    fn clear_trim_points(&mut self) {
        let trimming = &mut self.trimming;
        (trimming.start, trimming.end, trimming.cut) = (None, None, None);
        trimming.search += 1;
        self.sync_trim();
    }

    pub fn cancel_trim(&mut self) {
        match &self.trimming.save {
            Some(save) => save.cancel.store(true, Ordering::Relaxed),
            None => self.close_trim(),
        }
    }

    pub fn trim_start(&mut self) {
        let start = self.player.position.as_millis() as i64;
        let Some(media) = self.player.media.clone() else {
            return;
        };
        let ffmpeg = match self.jobs.ffmpeg() {
            Ok(ffmpeg) => ffmpeg,
            Err(e) => return self.notice(e),
        };
        let trimming = &mut self.trimming;
        trimming.start = Some(start);
        trimming.cut = None;
        if trimming.end.is_some_and(|end| end <= start) {
            trimming.end = None;
        }
        trimming.search += 1;
        let search = trimming.search;
        self.sync_trim();
        std::thread::spawn(move || {
            let cut = trim::find_cut(&ffmpeg, &media.file, start, &AtomicBool::new(false));
            send(move |a| {
                if a.trimming.search != search {
                    return;
                }
                match cut {
                    Ok(cut) => a.trimming.cut = Some(cut),
                    Err(e) => {
                        a.trimming.start = None;
                        a.notice(e);
                    }
                }
                a.sync_trim();
            });
        });
    }

    pub fn trim_end(&mut self) {
        let end = self.player.position.as_millis() as i64;
        if self.trimming.start.is_some_and(|start| end <= start) {
            return self.notice("The end must be after the start.");
        }
        self.trimming.end = Some(end);
        self.sync_trim();
    }

    fn sync_trim(&self) {
        let trimming = &self.trimming;
        let length = self.player.duration.as_millis().max(1) as f32;
        let share = |at: Option<i64>| at.map_or(-1.0, |at| at as f32 / length);
        let text = |at: Option<i64>| at.map(clock).unwrap_or_default().into();
        let hub = self.main.global::<Hub>();
        hub.set_trimming(trimming.open);
        hub.set_trim_start(share(trimming.start));
        hub.set_trim_end(share(trimming.end));
        hub.set_trim_start_text(text(trimming.start));
        hub.set_trim_end_text(text(trimming.end));
        hub.set_trim_cut_text(match (trimming.start, trimming.cut) {
            (Some(_), None) => "Checking…".into(),
            (_, cut) => text(cut.map(|c| c.at)),
        });
        hub.set_trim_ready(trimming.cut.is_some() && trimming.end.is_some());
        if trimming.save.is_none() {
            hub.set_trim_progress(-1);
        }
    }

    pub fn save_trim(&mut self) {
        let (Some(media), Some(cut), Some(end)) = (
            self.player.media.clone(),
            self.trimming.cut,
            self.trimming.end,
        ) else {
            return;
        };
        let suggested = trim::default_name(&media.file);
        let kind = suggested.extension().unwrap_or_default().to_string_lossy();
        let kind = kind.into_owned();
        let dialog = self
            .dialog()
            .set_title("Save the trimmed copy")
            .set_directory(suggested.parent().unwrap_or(&suggested))
            .set_file_name(suggested.file_name().unwrap_or_default().to_string_lossy())
            .add_filter("Video", &[&kind]);
        self.pick(
            move || dialog.save_file(),
            move |a, destination| {
                // Copying keeps the file type, so another ending would not match what is inside.
                let named = destination
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(&kind));
                let destination = if named {
                    destination
                } else {
                    let mut name = destination.into_os_string();
                    name.push(format!(".{kind}"));
                    PathBuf::from(name)
                };
                a.start_save(Trim {
                    file: media.file,
                    cut,
                    end,
                    destination,
                    leave_out_others: false,
                });
            },
        );
    }

    fn start_save(&mut self, job: Trim) {
        let ffmpeg = match self.jobs.ffmpeg() {
            Ok(ffmpeg) => ffmpeg,
            Err(e) => return self.notice(e),
        };
        if self.trimming.save.is_some() {
            return self.notice("Another copy is still being saved.");
        }
        let (cancel, done) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        self.trimming.save = Some(Save {
            cancel: cancel.clone(),
            done: done.clone(),
        });
        self.main.global::<Hub>().set_trim_progress(0);
        std::thread::spawn(move || {
            let mut last = 0;
            let result = trim::trim(&ffmpeg, &job, &cancel, |percent| {
                if percent != last {
                    last = percent;
                    send(move |a| a.main.global::<Hub>().set_trim_progress(percent as i32));
                }
            });
            done.store(true, Ordering::Relaxed);
            send(move |a| a.trim_saved(job, result));
        });
    }

    fn trim_saved(&mut self, job: Trim, result: Result<PathBuf, Failure>) {
        self.trimming.save = None;
        self.sync_trim();
        match result {
            Ok(file) => {
                self.close_trim();
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                self.notice(format!("Saved {name}"));
                self.library.run(move |store| {
                    if store.add_file(&file)?.is_some() {
                        send(|a| {
                            a.reload();
                            a.prepare_videos();
                        });
                    }
                    Ok(())
                });
            }
            Err(Failure::Other(AppError::Cancelled)) => self.notice("Nothing was saved"),
            Err(Failure::Other(e)) => self.notice(e),
            Err(Failure::Tracks { names, reason }) => {
                let text = format!(
                    "These extra tracks could not be copied: {}. {reason}\n\nSave without them?",
                    names.join(", ")
                );
                self.ask("Save without some tracks?", &text, "Save", move |a, _| {
                    a.start_save(Trim {
                        leave_out_others: true,
                        ..job
                    });
                });
            }
        }
    }

    /// Stops a copy when the app closes, and waits until its unfinished file is deleted.
    pub fn is_saving(&self) -> bool {
        self.trimming.save.is_some()
    }

    pub fn end_save(&mut self) {
        let Some(save) = self.trimming.save.take() else {
            return;
        };
        save.cancel.store(true, Ordering::Relaxed);
        let started = Instant::now();
        while !save.done.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
