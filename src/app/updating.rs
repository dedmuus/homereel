//! Updates in settings. The app goes online only here: when the owner presses the button, or at
//! start if they turned that on.

use std::rc::Rc;

use homereel::update::{self, Notes, Release, Source};
use slint::{ComponentHandle, StyledText, VecModel};

use super::{App, send};
use crate::ui::{Hub, PatchNotes};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
pub struct Updating {
    found: Option<Release>,
    busy: bool,
}

impl App {
    /// At start.
    pub(super) fn set_up_updates(&mut self) {
        let hub = self.main.global::<Hub>();
        hub.set_update_at_start(self.settings.update_check);
        self.show_update("");
        std::thread::spawn(|| {
            if let Ok(app) = std::env::current_exe() {
                update::remove_old(&app);
            }
        });
        if self.settings.update_check {
            self.check_for_update(true);
        }
    }

    pub fn set_update_at_start(&mut self, on: bool) {
        self.settings.update_check = on;
        self.settings_changed = true;
    }

    fn show_update(&self, note: &str) {
        let hub = self.main.global::<Hub>();
        hub.set_version(VERSION.into());
        hub.set_update_note(note.into());
        hub.set_update_found(self.updating.found.is_some());
        hub.set_update_busy(self.updating.busy);
    }

    fn show_notes(&self, notes: Vec<Notes>) {
        let notes = notes.into_iter().map(|n| PatchNotes {
            version: n.version.into(),
            // Text with something Slint can't show, such as a picture, is shown as it is.
            changes: StyledText::from_markdown(&n.changes)
                .unwrap_or_else(|_| StyledText::from_plain_text(&n.changes)),
        });
        let notes = Rc::new(VecModel::from_iter(notes));
        self.main.global::<Hub>().set_update_notes(notes.into());
    }

    /// The button: looks for a new version, or installs the one that was found.
    pub fn update(&mut self) {
        if self.updating.busy {
            return;
        }
        match self.updating.found.clone() {
            Some(release) => self.install_update(release),
            None => self.check_for_update(false),
        }
    }

    fn check_for_update(&mut self, at_start: bool) {
        self.updating.busy = true;
        self.show_update("Checking…");
        std::thread::spawn(move || {
            let found = update::check(&Source::from_environment(), VERSION);
            send(move |a| {
                a.updating.busy = false;
                let found = match found {
                    Ok(found) => found,
                    Err(e) => return a.show_update(&e.to_string()),
                };
                a.show_notes(found.notes);
                match found.release {
                    None => a.show_update("This is the latest version."),
                    Some(release) => {
                        let ready = format!("Version {} is ready to install.", release.version);
                        if at_start {
                            a.notice(format!(
                                "Homereel {} is out. Update it in settings.",
                                release.version
                            ));
                        }
                        a.updating.found = Some(release);
                        a.show_update(&ready);
                    }
                }
            });
        });
    }

    fn install_update(&mut self, release: Release) {
        if self.is_saving() {
            return self.notice("Wait until the trimmed video is saved");
        }
        self.updating.busy = true;
        self.show_update("Downloading…");
        std::thread::spawn(move || {
            let done = std::env::current_exe().map_err(Into::into).and_then(|app| {
                update::install(&release, &app, |percent| {
                    send(move |a| a.show_update(&format!("Downloading… {percent}%")));
                })
            });
            send(move |a| match done {
                Ok(()) => {
                    log::info!("updated from {VERSION} to {}", release.version);
                    if a.is_saving() {
                        // The old version stays open until the owner closes it.
                        return a.show_update("The update is used the next time Homereel opens.");
                    }
                    a.restart = true;
                    a.exit();
                }
                Err(e) => {
                    log::warn!("{e}");
                    a.updating.busy = false;
                    // The release may have changed since, so the button looks again.
                    a.updating.found = None;
                    a.show_update(&e.to_string());
                }
            });
        });
    }
}
