//! The player in its own window, while the main window shows the library.

use std::time::Duration;

use homereel::platform::overlay::{Overlay, on_screen};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, PhysicalPosition, PhysicalSize, Timer, Window};

use super::{App, Page, watch_video_drawing, watch_window, window_error};
use crate::ui::{DialogKind, Hub, PopWindow, Theme, View};

/// How far from the main window's corner it first opens, in pixels.
const START: i32 = 80;

pub struct Popout {
    pub window: PopWindow,
    pub overlay: Option<Overlay>,
}

/// Gives a new window's copy the values another one has now.
macro_rules! copy {
    ($from:expr, $to:expr, $($get:ident $set:ident),+ $(,)?) => {
        $($to.$set($from.$get());)+
    };
}

impl App {
    // ---- which window ----

    /// The window that has the video in it.
    pub fn screen(&self) -> &Window {
        match &self.pop {
            Some(pop) => pop.window.window(),
            None => self.main.window(),
        }
    }

    pub fn screen_hub(&self) -> Hub<'_> {
        match &self.pop {
            Some(pop) => pop.window.global(),
            None => self.main.global(),
        }
    }

    /// Whether the owner last clicked or typed in the player's own window. Menus, questions, and
    /// messages go there then.
    pub fn in_pop(&self) -> bool {
        self.used_pop && self.pop.is_some()
    }

    pub fn used(&self) -> &Window {
        if self.in_pop() {
            self.screen()
        } else {
            self.main.window()
        }
    }

    pub fn used_hub(&self) -> Hub<'_> {
        if self.in_pop() {
            self.screen_hub()
        } else {
            self.main.global()
        }
    }

    /// The window with the open question.
    pub fn dialog_hub(&self) -> Hub<'_> {
        if self.dialog_pop {
            self.screen_hub()
        } else {
            self.main.global()
        }
    }

    pub fn use_window(&mut self, pop: bool) {
        if self.used_pop != pop || self.mirrors.menu.is_some() {
            self.close_popup();
            self.used_pop = pop;
        }
    }

    // ---- out and back ----

    /// Moves the player to its own window, and shows the page from before it in the main one.
    pub fn pop_out(&mut self) {
        if self.pop.is_some() || self.place.page != Page::Player || self.player.media.is_none() {
            return;
        }
        self.leave_player();
        let window = match PopWindow::new() {
            Ok(window) => window,
            Err(e) => return self.notice(format!("The video could not be popped out. {e}")),
        };
        self.set_up_pop(&window);
        if let Err(e) =
            watch_video_drawing(window.window()).and_then(|()| window.show().map_err(window_error))
        {
            return self.notice(format!("The video could not be popped out. {e}"));
        }
        self.pop = Some(Popout {
            window,
            overlay: None,
        });
        self.main.global::<Hub>().set_frame(Image::default());
        self.main.global::<Hub>().set_backdrop(Image::default());
        self.hubs(|h| h.set_popped(true));
        self.pointer_moved();
        self.back();
        self.used_pop = true;
    }

    fn set_up_pop(&self, window: &PopWindow) {
        if !self.animations {
            window.global::<Theme>().set_quick(0);
        }
        let (from, to) = (self.main.global::<Hub>(), window.global::<Hub>());
        copy!(
            from, to,
            get_frame set_frame,
            get_backdrop set_backdrop,
            get_side_by_side set_side_by_side,
            get_has_media set_has_media,
            get_media_name set_media_name,
            get_media_kind set_media_kind,
            get_playing set_playing,
            get_loading set_loading,
            get_fill set_fill,
            get_position set_position,
            get_elapsed set_elapsed,
            get_total set_total,
            get_volume set_volume,
            get_muted set_muted,
            get_random set_random,
            get_repeat set_repeat,
            get_in_library set_in_library,
            get_liked set_liked,
            get_queue_open set_queue_open,
            get_queue set_queue,
            get_queue_count set_queue_count,
            get_queue_scroll set_queue_scroll,
            get_trimming set_trimming,
            get_trim_start set_trim_start,
            get_trim_end set_trim_end,
            get_trim_start_text set_trim_start_text,
            get_trim_end_text set_trim_end_text,
            get_trim_cut_text set_trim_cut_text,
            get_trim_ready set_trim_ready,
            get_trim_progress set_trim_progress,
        );
        to.set_view(View::Player);
        super::wire(&to);
        watch_window(window.window(), true);

        let main = self.main.window();
        let (at, scale) = (main.position(), main.scale_factor());
        let first = (
            at.x + START,
            at.y + START,
            (960.0 * scale) as u32,
            (620.0 * scale) as u32,
        );
        let (x, y, width, height) = self.settings.pop_at.unwrap_or(first);
        let (x, y) = on_screen((x, y), (width as i32, height as i32));
        let window = window.window();
        window.set_size(PhysicalSize::new(width, height));
        window.set_position(PhysicalPosition::new(x, y));
    }

    /// Shows the player in the main window again.
    pub fn pop_in(&mut self) {
        if self.close_pop() {
            self.go(Page::Player);
            self.come_forward();
        }
    }

    /// Its close button. The video waits in the small bar, so nothing is lost by a wrong click.
    pub fn dismiss_pop(&mut self) {
        if self.player.playing {
            self.play_pause();
        }
        self.close_pop();
    }

    /// Closes the player's own window. True if there was one.
    pub fn close_pop(&mut self) -> bool {
        if self.pop.is_none() {
            return false;
        }
        if self.dialog_pop && self.dialog_hub().get_dialog() != DialogKind::None {
            self.dialog_done(false);
        }
        if let Some(overlay) = self.overlay() {
            overlay.hide();
        }
        self.leave_player();
        self.close_popup();
        let frame = self.screen_hub().get_frame();
        let backdrop = self.screen_hub().get_backdrop();
        let side_by_side = self.screen_hub().get_side_by_side();
        let Some(pop) = self.pop.take() else {
            return false;
        };
        (self.used_pop, self.dialog_pop) = (false, false);
        self.main.global::<Hub>().set_frame(frame);
        self.main.global::<Hub>().set_backdrop(backdrop);
        self.main.global::<Hub>().set_side_by_side(side_by_side);
        self.hubs(|h| h.set_popped(false));
        if let Err(e) = pop.window.hide() {
            log::warn!("{e}");
        }
        // This may be running inside one of the window's own callbacks.
        Timer::single_shot(Duration::ZERO, move || drop(pop));
        true
    }

    /// Opens the player's page, unless the player has its own window.
    pub fn show_player(&mut self) {
        match &self.pop {
            Some(pop) => pop.window.window().set_minimized(false),
            None => self.go(Page::Player),
        }
    }

    /// The name in the small bar.
    pub fn open_player(&mut self) {
        self.show_player();
        if self.pop.is_some() {
            self.screen().with_winit_window(|w| w.focus_window());
        }
    }

    /// Remembers where the owner put the window.
    pub fn note_pop_place(&mut self) {
        let window = self.screen();
        if self.pop.is_none() || self.fullscreen || window.is_maximized() || window.is_minimized() {
            return;
        }
        let (at, size) = (window.position(), window.size());
        let place = Some((at.x, at.y, size.width, size.height));
        if size.width > 0 && self.settings.pop_at != place {
            self.settings.pop_at = place;
            self.settings_changed = true;
        }
    }
}
