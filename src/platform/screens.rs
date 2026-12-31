//! The monitors, with names the owner can recognize.

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

/// Left, top, width, and height, in pixels across all monitors.
pub type Area = (i32, i32, i32, i32);

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Such as "Monitor 2 (left)".
    pub name: String,
    pub area: Area,
}

/// The main monitor first, then the others from left to right.
pub fn screens() -> Vec<Screen> {
    if let Ok(pretend) = std::env::var("HOMEREEL_SCREENS") {
        return named(pretend.split(';').filter_map(read).collect());
    }
    // A test run must stay where it was put.
    if std::env::var_os("HOMEREEL_AT").is_some() {
        return Vec::new();
    }
    let mut found: Vec<(bool, Area)> = Vec::new();
    // SAFETY: the callback gets the pointer to `found`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut found as isize)) };
    found.sort_by_key(|(main, area)| (!main, *area));
    named(found.into_iter().map(|(_, area)| area).collect())
}

/// For test runs: "x,y,width,height" of one pretend monitor.
fn read(text: &str) -> Option<Area> {
    let mut parts = text.split(',').map(|n| n.trim().parse().ok());
    Some((
        parts.next()??,
        parts.next()??,
        parts.next()??,
        parts.next()??,
    ))
}

unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, to: LPARAM) -> BOOL {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `to` is the list from `screens`, which nothing else uses during the call.
    unsafe {
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcMonitor;
            let area = (r.left, r.top, r.right - r.left, r.bottom - r.top);
            let main = info.dwFlags & MONITORINFOF_PRIMARY != 0;
            (*(to.0 as *mut Vec<(bool, Area)>)).push((main, area));
        }
    }
    BOOL(1)
}

fn named(areas: Vec<Area>) -> Vec<Screen> {
    let main = areas.first().copied();
    let name = |(index, area): (usize, Area)| {
        let place = match main {
            Some(main) if index > 0 => side(main, area),
            _ => "main",
        };
        Screen {
            name: format!("Monitor {} ({place})", index + 1),
            area,
        }
    };
    areas.into_iter().enumerate().map(name).collect()
}

/// Where `other` is, seen from the main monitor.
fn side(main: Area, other: Area) -> &'static str {
    let middle = |a: Area| (a.0 + a.2 / 2, a.1 + a.3 / 2);
    let (from, to) = (middle(main), middle(other));
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    // Compared with the monitor's shape, so a wide one is not always "left" or "right".
    if i64::from(x.abs()) * i64::from(main.3) >= i64::from(y.abs()) * i64::from(main.2) {
        if x < 0 { "left" } else { "right" }
    } else if y < 0 {
        "above"
    } else {
        "below"
    }
}

/// The monitor that this point is on.
pub fn at(screens: &[Screen], (x, y): (i32, i32)) -> Option<&Screen> {
    screens.iter().find(|s| {
        let (left, top, width, height) = s.area;
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_are_named_by_their_place() {
        let areas = vec![
            (0, 0, 2560, 1440),
            (-1920, 200, 1920, 1080),
            (300, -1080, 1920, 1080),
            (2560, 0, 1080, 1920),
        ];
        let screens = named(areas);
        let names: Vec<_> = screens.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Monitor 1 (main)",
                "Monitor 2 (left)",
                "Monitor 3 (above)",
                "Monitor 4 (right)"
            ]
        );
        assert_eq!(at(&screens, (-1, 500)), Some(&screens[1]));
        assert_eq!(at(&screens, (0, 0)), Some(&screens[0]));
        assert_eq!(at(&screens, (0, 5000)), None);
    }
}
