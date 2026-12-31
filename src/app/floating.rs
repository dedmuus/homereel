//! Watching while working: opacity, pinning, and the small windows that can still be clicked.

use std::time::Instant;

use homereel::error::Result;
use homereel::platform::overlay::{Overlay, on_screen};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::WindowLevel;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PhysicalPosition, Window};
use windows::Win32::Foundation::HWND;

use super::{App, FLOATING, IDLE_HIDE, Page, drops};
use crate::ui::{ControlsWindow, Hub, PillWindow, QueueWindow};

/// Left click goes through these and back to the first.
const STEPS: [i32; 7] = [100, 85, 70, 55, 40, 25, 15];
/// The "%" and pin buttons in the title bar, from the right and top of the window.
const CONTROLS: (f32, f32) = (234.0, 4.0);
const CONTROLS_SIZE: (f32, f32) = (82.0, 32.0);
const PILL_SIZE: (f32, f32) = (284.0, 40.0);
/// Where the pill starts, from the right and top of the screen, in pixels.
const PILL_START: (i32, i32) = (256, 56);
const QUEUE_SIZE: (f32, f32) = (340.0, 480.0);

pub struct Floating {
    /// For the main window.
    overlay: Option<Overlay>,
    windows: Option<Windows>,
    /// The small windows were asked for, but Windows has not made them yet.
    making: bool,
    pub pinned: bool,
    /// When it was pinned, or made fullscreen after that.
    pub since: Instant,
    opacity: i32,
    /// The queue window's place, once the owner has moved it.
    queue_at: Option<(i32, i32)>,
}

struct Windows {
    controls: Small<ControlsWindow>,
    pill: Small<PillWindow>,
    queue: Small<QueueWindow>,
}

pub struct Small<W> {
    pub window: W,
    pub overlay: Overlay,
    at: Option<(i32, i32)>,
}

/// Made once and then only hidden, because Slint would take the focus when showing it again.
pub async fn make<W: ComponentHandle + 'static>(
    new: fn() -> std::result::Result<W, slint::PlatformError>,
) -> Option<Small<W>> {
    FLOATING.set(true);
    let window = new().inspect(|w| {
        w.window();
    });
    FLOATING.set(false);
    let window = window.ok()?;
    window
        .window()
        .set_position(PhysicalPosition::new(-20000, -20000));
    window.show().ok()?;
    // The real window is only made once the event loop runs again.
    window.window().winit_window().await.ok()?;
    Small::new(window)
}

impl<W: ComponentHandle + 'static> Small<W> {
    fn new(window: W) -> Option<Self> {
        let mut overlay = Overlay::attach(hwnd(window.window())?).ok()?;
        overlay.set_floating().ok()?;
        overlay.hide();
        Some(Self {
            window,
            overlay,
            at: None,
        })
    }

    fn show(&mut self, at: (i32, i32)) {
        if self.at.replace(at) != Some(at) {
            self.overlay.show_at(at.0, at.1);
            self.window.window().request_redraw();
        }
    }

    fn hide(&mut self) {
        if self.at.take().is_some() {
            self.overlay.hide();
        }
    }
}

pub fn hwnd(window: &Window) -> Option<HWND> {
    window.with_winit_window(|w| match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    })?
}

impl Floating {
    pub fn new() -> Self {
        Self {
            overlay: None,
            windows: None,
            making: false,
            pinned: false,
            since: Instant::now(),
            opacity: 100,
            queue_at: None,
        }
    }
}

impl App {
    /// Changes the same value in every window, because each has its own copy.
    pub fn hubs(&self, change: impl Fn(&Hub<'_>)) {
        change(&self.main.global::<Hub>());
        if let Some(pop) = &self.pop {
            change(&pop.window.global::<Hub>());
        }
        for mirror in &self.mirrors.open {
            change(&mirror.hub());
        }
        self.small_hubs(change);
    }

    /// For what only the window with the video and its small windows show.
    pub fn player_hubs(&self, change: impl Fn(&Hub<'_>)) {
        change(&self.screen_hub());
        self.small_hubs(change);
    }

    fn small_hubs(&self, change: impl Fn(&Hub<'_>)) {
        if let Some(w) = &self.floating.windows {
            change(&w.controls.window.global::<Hub>());
            change(&w.pill.window.global::<Hub>());
            change(&w.queue.window.global::<Hub>());
        }
    }

    /// For the window with the video.
    pub fn overlay(&mut self) -> Option<&mut Overlay> {
        let (window, overlay) = match &mut self.pop {
            Some(pop) => (pop.window.window(), &mut pop.overlay),
            None => (self.main.window(), &mut self.floating.overlay),
        };
        if overlay.is_none() {
            let made = hwnd(window).map(Overlay::attach);
            *overlay = made.and_then(|o| o.inspect_err(|e| log::error!("{e}")).ok());
        }
        overlay.as_mut()
    }

    /// 0 steps down, 1 returns to 100%, 2 and 3 scroll up and down.
    pub fn change_opacity(&mut self, how: i32) {
        let now = self.floating.opacity;
        let next = match how {
            0 => STEPS.iter().copied().find(|s| *s < now).unwrap_or(100),
            2 => (now + 5).min(100),
            3 => (now - 5).max(10),
            _ => 100,
        };
        self.set_opacity(next);
    }

    pub fn set_opacity(&mut self, percent: i32) {
        self.floating.opacity = percent;
        let changed = self.overlay().map(|o| o.set_opacity(percent as u8));
        self.hubs(|h| h.set_opacity_percent(percent));
        self.report(changed);
    }

    fn report(&mut self, result: Option<Result<()>>) {
        if let Some(Err(e)) = result {
            self.notice(e);
        }
    }

    pub fn set_pinned(&mut self, on: bool) {
        if self.floating.pinned == on {
            return;
        }
        if on && self.floating.windows.is_none() {
            // Without its own controls there would be no way back, so those come first.
            return self.make_windows();
        }
        self.close_popup();
        self.floating.pinned = on;
        self.floating.since = Instant::now();
        let level = if on {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        let window = self.screen();
        window.with_winit_window(|w| w.set_window_level(level));
        let changed = self.overlay().map(|o| o.set_click_through(on));
        self.player_hubs(|h| h.set_pinned(on));
        self.report(changed);
        self.place_windows();
        self.pointer_moved();
    }

    fn make_windows(&mut self) {
        if std::mem::replace(&mut self.floating.making, true) {
            return;
        }
        let made = async {
            Some(Windows {
                controls: make(ControlsWindow::new).await?,
                pill: make(PillWindow::new).await?,
                queue: make(QueueWindow::new).await?,
            })
        };
        let _ = slint::spawn_local(async {
            let windows = made.await;
            super::with(|a| a.windows_made(windows));
        });
    }

    fn windows_made(&mut self, windows: Option<Windows>) {
        self.floating.making = false;
        let Some(windows) = windows else {
            log::error!("the small windows could not be made");
            return self.notice("The player could not be pinned");
        };
        super::wire(&windows.controls.window.global::<Hub>());
        super::wire(&windows.pill.window.global::<Hub>());
        super::wire(&windows.queue.window.global::<Hub>());
        windows
            .pill
            .window
            .on_dragged(|x, y| super::with(move |a| a.drag_pill(x, y)));
        windows
            .pill
            .window
            .on_drag_ended(|| super::with(|a| a.pill_dropped()));
        windows
            .queue
            .window
            .on_title_dragged(|| super::with(|a| a.drag_queue()));
        let mut files = drops::watch(drops::Target::Queue);
        let queue = windows.queue.window.window();
        queue.on_winit_window_event(move |_, event| {
            files(event);
            EventResult::Propagate
        });
        self.floating.windows = Some(windows);
        self.sync_volume();
        self.sync_queue();
        let (playing, open, opacity) =
            (self.player.playing, self.queue_open, self.floating.opacity);
        self.hubs(|h| {
            h.set_playing(playing);
            h.set_queue_open(open);
            h.set_opacity_percent(opacity);
        });
        if self.place.page == Page::Player || self.pop.is_some() {
            self.set_pinned(true);
        }
    }

    /// Shows the right small windows and keeps them on the main one.
    pub fn place_windows(&mut self) {
        let (pinned, fullscreen) = (self.floating.pinned, self.fullscreen);
        let window = self.screen();
        let hidden = window.is_minimized();
        let (at, size, scale) = (window.position(), window.size(), window.scale_factor());
        let screen = window.with_winit_window(|w| {
            let screen = w.current_monitor()?;
            Some((screen.position(), screen.size()))
        });
        let Some(windows) = &mut self.floating.windows else {
            return;
        };
        if !pinned || hidden {
            windows.controls.hide();
            windows.pill.hide();
            windows.queue.hide();
            return;
        }
        let px = |v: f32| (v * scale) as i32;
        let (from, room) = match screen.flatten() {
            Some((p, s)) => ((p.x, p.y), (s.width as i32, s.height as i32)),
            None => ((at.x, at.y), (size.width as i32, size.height as i32)),
        };
        // A window that would be outside the screen comes back to its edge.
        let inside = |(x, y): (i32, i32), (w, h): (f32, f32)| {
            (
                x.clamp(from.0, (from.0 + room.0 - px(w)).max(from.0)),
                y.clamp(from.1, (from.1 + room.1 - px(h)).max(from.1)),
            )
        };
        let right = at.x + size.width as i32;
        if fullscreen {
            windows.controls.hide();
            let start = (
                from.0 + room.0 - PILL_START.0 - px(PILL_SIZE.0),
                from.1 + PILL_START.1,
            );
            // It can be on another screen than the video.
            let (x, y) = self.settings.pill_at.unwrap_or(start);
            let size = windows.pill.window.window().size();
            let size = (size.width as i32, size.height as i32);
            windows.pill.show(on_screen((x, y), size));
        } else {
            windows.pill.hide();
            let spot = (right - px(CONTROLS.0), at.y + px(CONTROLS.1));
            windows.controls.show(inside(spot, CONTROLS_SIZE));
        }
        if self.queue_open {
            let beside = (right - px(QUEUE_SIZE.0 + 20.0), at.y + px(110.0));
            let spot = self.floating.queue_at.unwrap_or(beside);
            windows.queue.show(inside(spot, QUEUE_SIZE));
        } else {
            windows.queue.hide();
        }
    }

    fn drag_pill(&mut self, x: f32, y: f32) {
        let Some(windows) = &self.floating.windows else {
            return;
        };
        if let Some(at) = windows.pill.at {
            let scale = windows.pill.window.window().scale_factor();
            self.settings.pill_at = Some((at.0 + (x * scale) as i32, at.1 + (y * scale) as i32));
            self.place_windows();
        }
    }

    /// Remembers where it ended up, which is always on a screen.
    fn pill_dropped(&mut self) {
        let windows = self.floating.windows.as_ref();
        if let Some(at) = windows.and_then(|w| w.pill.at) {
            self.settings.pill_at = Some(at);
            self.settings_changed = true;
        }
    }

    /// Fullscreen and pinned for a while. The pill has the controls then, so the bars stay away.
    pub fn only_pill(&self) -> bool {
        self.fullscreen && self.floating.pinned && self.floating.since.elapsed() > IDLE_HIDE
    }

    fn drag_queue(&mut self) {
        if let Some(windows) = &self.floating.windows {
            let window = windows.queue.window.window();
            window.with_winit_window(|w| w.drag_window());
        }
    }

    /// Notes where the owner left the queue window.
    pub fn note_queue_place(&mut self) {
        let Some(windows) = &mut self.floating.windows else {
            return;
        };
        if let Some(last) = windows.queue.at {
            let now = windows.queue.window.window().position();
            if (now.x, now.y) != last {
                windows.queue.at = Some((now.x, now.y));
                self.floating.queue_at = windows.queue.at;
            }
        }
    }
}
