//! The same video on other monitors. There is one player, and every window shows its newest
//! frame, so the copies cannot drift apart.

use std::time::{Duration, Instant};

use homereel::platform::screens::{self, Area, Screen};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Image, PlatformError, Timer};

use super::floating::{Small, make};
use super::{App, IDLE_HIDE, watch_video_drawing};
use crate::ui::{Hub, MirrorWindow, Popup};

/// One press of plus or minus.
const STEP: i32 = 10;

pub struct Mirror {
    area: Area,
    small: Small<MirrorWindow>,
    pub opacity: i32,
    /// The mouse goes to the programs below.
    pub through: bool,
    pointer: (i32, i32),
    pointer_at: Instant,
    pointer_hidden: bool,
}

impl Mirror {
    pub fn hub(&self) -> Hub<'_> {
        self.small.window.global()
    }

    pub fn redraw(&self) {
        self.small.window.window().request_redraw();
    }

    fn hide_pointer(&mut self, hide: bool) {
        if std::mem::replace(&mut self.pointer_hidden, hide) != hide {
            let window = self.small.window.window();
            window.with_winit_window(|w| w.set_cursor_visible(!hide));
        }
    }
}

#[derive(Default)]
pub struct Mirrors {
    pub open: Vec<Mirror>,
    /// Asked for, but Windows has not made their windows yet.
    making: Vec<Area>,
    /// The one with an open menu.
    pub menu: Option<Area>,
}

fn new_window() -> Result<MirrorWindow, PlatformError> {
    let window = MirrorWindow::new()?;
    if let Err(e) = watch_video_drawing(window.window()) {
        log::error!("{e}");
    }
    Ok(window)
}

impl App {
    /// The monitors that do not have the player itself.
    pub fn other_screens(&self) -> Vec<Screen> {
        let mut found = screens::screens();
        let here = self.screen_area(&found);
        found.retain(|s| Some(s.area) != here);
        found
    }

    /// The monitor with the player.
    fn screen_area(&self, found: &[Screen]) -> Option<Area> {
        let window = self.screen();
        let (at, size) = (window.position(), window.size());
        let middle = (at.x + size.width as i32 / 2, at.y + size.height as i32 / 2);
        screens::at(found, middle).map(|s| s.area)
    }

    pub fn mirror(&self, area: Area) -> Option<&Mirror> {
        self.mirrors.open.iter().find(|m| m.area == area)
    }

    fn mirror_mut(&mut self, area: Area) -> Option<&mut Mirror> {
        self.mirrors.open.iter_mut().find(|m| m.area == area)
    }

    pub fn toggle_mirror(&mut self, area: Area) {
        if self.mirror(area).is_some() {
            self.close_mirrors(|a| a == area);
        } else {
            self.open_mirror(area);
        }
    }

    /// Fills the other monitors, or clears them if they are all in use.
    pub fn toggle_all_mirrors(&mut self) {
        let screens = self.other_screens();
        if screens.iter().all(|s| self.mirror(s.area).is_some()) {
            return self.close_mirrors(|_| true);
        }
        for screen in screens {
            if self.mirror(screen.area).is_none() {
                self.open_mirror(screen.area);
            }
        }
    }

    fn open_mirror(&mut self, area: Area) {
        if self.player.media.is_none() || self.mirrors.making.contains(&area) {
            return;
        }
        self.mirrors.making.push(area);
        let made = slint::spawn_local(async move {
            let made = make(new_window).await;
            super::with(move |a| a.mirror_made(area, made));
        });
        if let Err(e) = made {
            log::error!("{e}");
        }
    }

    fn mirror_made(&mut self, area: Area, made: Option<Small<MirrorWindow>>) {
        let wanted = self.mirrors.making.iter().position(|a| *a == area);
        let Some(small) = made else {
            self.mirrors.making.retain(|a| *a != area);
            return self.notice("The video could not be shown on that monitor");
        };
        // Stopped while the window was being made.
        let Some(place) = wanted else {
            return drop_later(small);
        };
        self.mirrors.making.remove(place);
        super::wire(&small.window.global::<Hub>());
        small
            .window
            .on_menu(move |x, y| super::with(move |a| a.mirror_menu(area, x, y)));
        small
            .window
            .window()
            .on_winit_window_event(move |_, event| {
                match event {
                    WindowEvent::CloseRequested => {
                        super::with(move |a| a.close_mirrors(|m| m == area));
                        return EventResult::PreventDefault;
                    }
                    WindowEvent::CursorMoved { position, .. } => {
                        let now = (position.x as i32, position.y as i32);
                        super::with(move |a| a.mirror_pointer(area, now));
                    }
                    _ => {}
                }
                EventResult::Propagate
            });
        let hub = small.window.global::<Hub>();
        hub.set_frame(self.screen_hub().get_frame());
        hub.set_backdrop(self.screen_hub().get_backdrop());
        hub.set_side_by_side(self.screen_hub().get_side_by_side());
        hub.set_fill(self.player.fill);
        small.overlay.set_fullscreen(true);
        small.overlay.cover(area);
        let mirror = Mirror {
            area,
            small,
            opacity: 100,
            through: false,
            pointer: (i32::MIN, i32::MIN),
            pointer_at: Instant::now(),
            pointer_hidden: false,
        };
        mirror.redraw();
        self.mirrors.open.push(mirror);
    }

    pub fn close_mirrors(&mut self, which: impl Fn(Area) -> bool) {
        self.mirrors.making.retain(|a| !which(*a));
        if self.mirrors.menu.is_some_and(&which) {
            self.close_popup();
        }
        let gone: Vec<_> = self
            .mirrors
            .open
            .extract_if(.., |m| which(m.area))
            .collect();
        for mirror in gone {
            mirror.small.overlay.hide();
            drop_later(mirror.small);
        }
    }

    pub fn step_mirror_opacity(&mut self, area: Area, by: i32) {
        let Some(mirror) = self.mirror_mut(area) else {
            return;
        };
        mirror.opacity = (mirror.opacity + by * STEP).clamp(STEP, 100);
        let changed = mirror.small.overlay.set_opacity(mirror.opacity as u8);
        if let Err(e) = changed {
            self.notice(e);
        }
        self.refresh_mirror_menu();
    }

    pub fn toggle_mirror_through(&mut self, area: Area) {
        let Some(mirror) = self.mirror_mut(area) else {
            return;
        };
        mirror.through = !mirror.through;
        let on = mirror.through;
        mirror.hide_pointer(false);
        match mirror.small.overlay.set_click_through(on) {
            Err(e) => self.notice(e),
            Ok(()) if on => {
                self.notice("Clicks go through that copy. Ctrl+Alt+P undoes it.");
            }
            Ok(()) => {}
        }
    }

    /// Ctrl+Alt+P: every window can be clicked again.
    pub fn unpin_all(&mut self) {
        self.set_pinned(false);
        let through = self.mirrors.open.iter().filter(|m| m.through);
        for area in through.map(|m| m.area).collect::<Vec<_>>() {
            self.toggle_mirror_through(area);
        }
    }

    /// Shows the new value in the menu that is open.
    fn refresh_mirror_menu(&mut self) {
        if let Some(area) = self.mirrors.menu {
            if let Some(mirror) = self.mirror(area) {
                let hub = mirror.hub();
                let (x, y) = (hub.get_popup_x(), hub.get_popup_y());
                self.mirror_menu(area, x, y);
            }
            return;
        }
        let hub = self.used_hub();
        if hub.get_popup() == Popup::Main {
            let (x, y) = (hub.get_popup_x(), hub.get_popup_y());
            self.open_popup(Popup::Main, x, y);
        }
    }

    fn mirror_pointer(&mut self, area: Area, now: (i32, i32)) {
        if let Some(mirror) = self.mirror_mut(area)
            && std::mem::replace(&mut mirror.pointer, now) != now
        {
            mirror.pointer_at = Instant::now();
            mirror.hide_pointer(false);
        }
    }

    /// Called five times a second.
    pub fn tick_mirrors(&mut self) {
        if self.mirrors.open.is_empty() {
            return;
        }
        let found = screens::screens();
        // The player may have been moved to a monitor with a copy, which would cover it.
        let here = if self.screen().is_minimized() {
            None
        } else {
            self.screen_area(&found)
        };
        self.close_mirrors(|a| Some(a) == here || !found.iter().any(|s| s.area == a));
        let menu = self.mirrors.menu;
        for mirror in &mut self.mirrors.open {
            // Windows resizes a window that comes to a monitor with another scale.
            mirror.small.overlay.cover(mirror.area);
            let still = mirror.pointer_at.elapsed() > IDLE_HIDE;
            mirror.hide_pointer(still && !mirror.through && menu != Some(mirror.area));
        }
    }

    /// Shows a frame in the player and in every copy.
    pub fn show_frame(&mut self, frame: Image) {
        let on = self.settings.blur_sides;
        let drawing = self.player.backdrop.as_mut().filter(|_| on);
        let drawn = drawing.map_or(Ok(None), |b| b.draw(&frame));
        let backdrop = drawn.unwrap_or_else(|e| {
            log::warn!("{e}");
            None
        });
        let backdrop = backdrop.unwrap_or_default();
        let side_by_side = self.settings.side_by_side && self.player.is_video();
        for mirror in &self.mirrors.open {
            let hub = mirror.hub();
            hub.set_frame(frame.clone());
            hub.set_backdrop(backdrop.clone());
            hub.set_side_by_side(side_by_side);
        }
        let hub = self.screen_hub();
        hub.set_frame(frame);
        hub.set_backdrop(backdrop);
        hub.set_side_by_side(side_by_side);
    }

    /// A new frame is waiting. The first window to draw brings it to all of them, so the copies
    /// go on while the main window is minimized.
    pub fn frame_ready(&mut self) {
        self.screen().request_redraw();
        for mirror in &self.mirrors.open {
            mirror.redraw();
        }
    }
}

/// This may be running inside one of the window's own callbacks.
fn drop_later(small: Small<MirrorWindow>) {
    Timer::single_shot(Duration::ZERO, move || {
        if let Err(e) = small.window.hide() {
            log::warn!("{e}");
        }
    });
}
