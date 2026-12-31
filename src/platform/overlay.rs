use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IsIconic,
    LWA_ALPHA, STYLESTRUCT, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WM_NCCALCSIZE, WM_NCDESTROY, WM_STYLECHANGING, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use super::screens::Area;
use crate::error::{AppError, Result};

const SUBCLASS_ID: usize = 1;

/// The styles this window must keep, whatever the window library writes.
#[derive(Default)]
struct Wanted {
    layered: AtomicBool,
    click_through: AtomicBool,
    /// Never takes the focus, and has no taskbar button.
    floating: AtomicBool,
    /// The picture fills the window, with no part of it left to Windows.
    fullscreen: AtomicBool,
}

impl Wanted {
    fn apply(&self, style: u32) -> u32 {
        let mut style = style & !(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0);
        let click_through = self.click_through.load(Ordering::Relaxed);
        // Windows only lets clicks through to other apps when the window is layered too.
        if self.layered.load(Ordering::Relaxed) || click_through {
            style |= WS_EX_LAYERED.0;
        }
        if click_through {
            style |= WS_EX_TRANSPARENT.0;
        }
        if self.floating.load(Ordering::Relaxed) {
            style |= WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        }
        style
    }
}

/// Makes one window see-through and lets clicks pass through it.
pub struct Overlay {
    hwnd: HWND,
    // Owned by the subclass, which frees it when the window is destroyed.
    wanted: *const Wanted,
    percent: u8,
}

impl Overlay {
    /// Must be called on the thread that owns the window, and used only while it exists.
    pub fn attach(hwnd: HWND) -> Result<Self> {
        let wanted = Box::into_raw(Box::new(Wanted::default()));
        // SAFETY: hwnd belongs to this thread, and wanted lives until WM_NCDESTROY.
        if !unsafe { SetWindowSubclass(hwnd, Some(style_guard), SUBCLASS_ID, wanted as usize) }
            .as_bool()
        {
            // SAFETY: the subclass was not installed, so nothing else holds the pointer.
            drop(unsafe { Box::from_raw(wanted) });
            return Err(AppError::Window("the style guard was refused".into()));
        }
        Ok(Self {
            hwnd,
            wanted,
            percent: 100,
        })
    }

    pub fn set_opacity(&mut self, percent: u8) -> Result<()> {
        self.percent = percent.clamp(10, 100);
        self.wanted()
            .layered
            .store(self.percent < 100, Ordering::Relaxed);
        self.refresh()
    }

    pub fn set_click_through(&mut self, on: bool) -> Result<()> {
        self.wanted().click_through.store(on, Ordering::Relaxed);
        self.refresh()
    }

    /// Makes a small control window that never takes the focus.
    pub fn set_floating(&mut self) -> Result<()> {
        self.wanted().floating.store(true, Ordering::Relaxed);
        self.refresh()
    }

    /// While on, the picture fills the whole window. The window library keeps the top line for
    /// the shadow, and the wallpaper shows through it.
    pub fn set_fullscreen(&self, on: bool) {
        self.wanted().fullscreen.store(on, Ordering::Relaxed);
    }

    /// Makes the picture cover its screen exactly, if it does not already.
    pub fn cover_screen(&self) {
        // SAFETY: hwnd is a live window owned by this thread, and the structs outlive the calls.
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                return;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let (mut size, mut corner) = (RECT::default(), POINT::default());
            if !GetMonitorInfoW(monitor, &mut info).as_bool()
                || GetClientRect(self.hwnd, &mut size).is_err()
                || !ClientToScreen(self.hwnd, &mut corner).as_bool()
            {
                return;
            }
            let screen = info.rcMonitor;
            let (width, height) = (screen.right - screen.left, screen.bottom - screen.top);
            if (corner.x, corner.y, size.right, size.bottom)
                == (screen.left, screen.top, width, height)
            {
                return;
            }
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED;
            let _ = SetWindowPos(
                self.hwnd,
                None,
                screen.left,
                screen.top,
                width,
                height,
                flags,
            );
        }
    }

    /// Fills this part of the desktop, above all other windows, without taking the focus.
    pub fn cover(&self, (x, y, width, height): Area) {
        let mut now = RECT::default();
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED;
        // SAFETY: hwnd is a live window owned by this thread, and `now` outlives the call.
        unsafe {
            let known = GetWindowRect(self.hwnd, &mut now).is_ok();
            if known
                && (now.left, now.top) == (x, y)
                && (now.right, now.bottom) == (x + width, y + height)
            {
                return;
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, width, height, flags);
        }
    }

    /// Shows the window above all others without taking the focus. The place is in pixels.
    pub fn show_at(&self, x: i32, y: i32) {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW;
        // SAFETY: hwnd is a live window owned by this thread.
        let _ = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, 0, 0, flags) };
    }

    pub fn hide(&self) {
        // SAFETY: hwnd is a live window owned by this thread.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }

    /// (layered, click-through) as Windows sees them now.
    pub fn styles(&self) -> (bool, bool) {
        // SAFETY: reads a value from a live window.
        let style = unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32;
        (
            style & WS_EX_LAYERED.0 != 0,
            style & WS_EX_TRANSPARENT.0 != 0,
        )
    }

    fn wanted(&self) -> &Wanted {
        // SAFETY: valid until the window is destroyed, which attach requires callers to respect.
        unsafe { &*self.wanted }
    }

    fn refresh(&self) -> Result<()> {
        // SAFETY: hwnd is a live window owned by this thread.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let wanted = self.wanted().apply(style);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, wanted as isize);
            if wanted & WS_EX_LAYERED.0 != 0 {
                let alpha = (u16::from(self.percent) * 255 / 100) as u8;
                SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA)
                    .map_err(|e| AppError::Window(e.message()))?;
            }
        }
        Ok(())
    }
}

/// The window library rebuilds the styles whenever the window is pinned, maximized, or made
/// fullscreen. This puts ours back before Windows applies the change.
unsafe extern "system" fn style_guard(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let wanted = data as *mut Wanted;
    if msg == WM_STYLECHANGING && wparam.0 as i32 == GWL_EXSTYLE.0 {
        // SAFETY: for WM_STYLECHANGING, lparam points to the STYLESTRUCT being applied.
        let change = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
        // SAFETY: wanted is freed only at WM_NCDESTROY below.
        change.styleNew = unsafe { &*wanted }.apply(change.styleNew);
    } else if msg == WM_NCCALCSIZE && wparam.0 != 0 {
        // SAFETY: as above. Leaving the rectangle as it is makes all of it the picture.
        if unsafe { &*wanted }.fullscreen.load(Ordering::Relaxed) {
            return LRESULT(0);
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: the last message this window gets, so nothing uses wanted afterwards.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(style_guard), SUBCLASS_ID);
            drop(Box::from_raw(wanted));
        }
    }
    // SAFETY: hands the message on to the window's own procedure.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The nearest place where a window of this size is whole on one screen: the one its middle is
/// on, or the closest one if that screen is gone. Everything is in pixels.
pub fn on_screen(at: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    let middle = POINT {
        x: at.0.saturating_add(size.0 / 2),
        y: at.1.saturating_add(size.1 / 2),
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct outlives the call, and its size is set.
    let found = unsafe {
        let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    if !found {
        return at;
    }
    let screen = info.rcMonitor;
    (
        at.0.clamp(screen.left, (screen.right - size.0).max(screen.left)),
        at.1.clamp(screen.top, (screen.bottom - size.1).max(screen.top)),
    )
}
