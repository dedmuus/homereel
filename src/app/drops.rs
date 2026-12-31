//! Files dragged in from Windows. A drop on the queue adds them, and anywhere else plays them.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use homereel::library::scanner::Kind;
use homereel::platform;
use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, Timer, TimerMode};

use super::{App, Page, with};

/// How long files are gathered, and how often the pointer is checked during a drag.
const SOON: Duration = Duration::from_millis(50);

/// The window that the files are over.
#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Main,
    Pop,
    /// The queue's own window, while the player is pinned.
    Queue,
}

#[derive(Default)]
pub struct Drops {
    /// Runs during a drag, because Windows does not report where the pointer is then.
    timer: Timer,
    /// The last drop was on the queue.
    add: bool,
}

/// Handles the events of one window.
pub fn watch(target: Target) -> impl FnMut(&WindowEvent) {
    let dropped = Rc::<RefCell<Vec<PathBuf>>>::default();
    move |event| match event {
        WindowEvent::HoveredFile(file) if Kind::of(file).is_some() => {
            with(move |a| a.files_over(target));
        }
        WindowEvent::HoveredFileCancelled => with(|a| a.files_gone()),
        WindowEvent::DroppedFile(file) => {
            // Each file comes on its own, so they are gathered first.
            let first = dropped.borrow().is_empty();
            dropped.borrow_mut().push(file.clone());
            if first {
                with(move |a| {
                    a.files_gone();
                    a.drops.add = a.over_queue(target);
                });
                let dropped = dropped.clone();
                Timer::single_shot(SOON, move || {
                    let files = dropped.take();
                    with(move |a| a.dropped(files));
                });
            }
        }
        _ => {}
    }
}

impl App {
    fn files_over(&mut self, target: Target) {
        let mark = move |a: &mut App| {
            let over = a.over_queue(target);
            a.hubs(|h| h.set_queue_drop(over));
        };
        mark(self);
        let again = move || with(mark);
        self.drops.timer.start(TimerMode::Repeated, SOON, again);
    }

    fn files_gone(&mut self) {
        self.drops.timer.stop();
        self.hubs(|h| h.set_queue_drop(false));
    }

    fn over_queue(&self, target: Target) -> bool {
        let window = match target {
            Target::Queue => return true,
            Target::Pop => self.screen(),
            Target::Main if self.place.page == Page::Player => self.main.window(),
            Target::Main => return false,
        };
        // The panel is 340 wide, and 10 from the edge in fullscreen.
        let width = if self.fullscreen { 350.0 } else { 340.0 };
        let right = window.position().x + window.size().width as i32;
        self.queue_open
            && !self.floating.pinned
            && platform::pointer().0 >= right - (width * window.scale_factor()) as i32
    }

    fn dropped(&mut self, files: Vec<PathBuf>) {
        let (folders, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.is_dir());
        if let Some(folder) = folders.into_iter().next() {
            self.offer_folder(folder);
        }
        if !files.is_empty() {
            self.use_files(files, self.drops.add);
        }
    }
}
