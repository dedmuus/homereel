//! Wrapped in the app: checking whether it is time, the card, and the slides.

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, VecModel};
use video_hub::library::dates::Date;
use video_hub::library::views::Wrapped;
use video_hub::media::thumbs;
use video_hub::paths::{LARGE, SMALL};
use video_hub::wrapped::{self, Check, MIN_VIEWS};

use super::{App, Page, send};
use crate::ui::{
    DialogKind, Hub, InfoLine, Popup, WrappedBar, WrappedDay, WrappedSlide, WrappedVideo,
};

const CHECK_EVERY: Duration = Duration::from_secs(60);
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

pub struct State {
    /// The year in the sidebar.
    pub sidebar: Option<i32>,
    checked: Instant,
    /// Goes up when the slides open or close, so late results are ignored.
    request: u64,
}

impl State {
    pub fn new() -> Self {
        Self {
            sidebar: None,
            checked: Instant::now(),
            request: 0,
        }
    }
}

impl App {
    pub fn tick_wrapped(&mut self) {
        if self.wrapped.checked.elapsed() >= CHECK_EVERY {
            self.check_wrapped();
        }
    }

    /// Looks at today's date. The card only pops up on the homepage with nothing open.
    pub fn check_wrapped(&mut self) {
        self.wrapped.checked = Instant::now();
        let day = self.settings.wrapped_day.clone();
        let shown = self.settings.wrapped_shown.clone();
        self.library.run(move |store| {
            let today = store.today()?;
            let mut check = wrapped::check(today, &day, &shown, wrapped::random_seed());
            if let Some(year) = check.due
                && store.wrapped(year)?.views < MIN_VIEWS
            {
                check.due = None;
            }
            send(move |a| a.wrapped_checked(today, &shown, check));
            Ok(())
        });
    }

    fn wrapped_checked(&mut self, today: Date, shown: &str, check: Check) {
        // It popped up while this check was running.
        if self.settings.wrapped_shown != shown {
            return;
        }
        if let Some(day) = check.chosen {
            self.settings.wrapped_day = day.to_string();
            self.settings_changed = true;
        }
        let mut sidebar = check.sidebar;
        let hub = self.main.global::<Hub>();
        let free = self.place.page == Page::Home
            && hub.get_popup() == Popup::None
            && hub.get_dialog() == DialogKind::None
            && !hub.get_wrapped_card()
            && !hub.get_wrapped_open()
            && self.player.media.is_none()
            && !self.floating.pinned;
        if let Some(year) = check.due.filter(|_| free) {
            self.settings.wrapped_shown = today.to_string();
            self.settings_changed = true;
            sidebar = Some(year);
            hub.set_wrapped_year(year);
            hub.set_wrapped_card(true);
            self.focus_keys();
        }
        if self.wrapped.sidebar != sidebar {
            self.wrapped.sidebar = sidebar;
            self.update_side();
        }
    }

    /// Opens the slides of the year in the sidebar, and pauses what is playing.
    pub fn open_wrapped(&mut self) {
        let Some(year) = self.wrapped.sidebar else {
            return;
        };
        self.close_wrapped();
        self.close_popup();
        if self.player.playing && self.player.media.is_some() {
            self.play_pause();
        }
        let request = self.wrapped.request;
        self.library.run(move |store| {
            let data = store.wrapped(year)?;
            send(move |a| {
                if a.wrapped.request == request {
                    a.show_wrapped(&data);
                }
            });
            Ok(())
        });
    }

    /// Closes the card or the slides.
    pub fn close_wrapped(&mut self) {
        self.wrapped.request += 1;
        let hub = self.main.global::<Hub>();
        hub.set_wrapped_card(false);
        hub.set_wrapped_open(false);
    }

    pub fn step_wrapped(&mut self, by: i32) {
        let hub = self.main.global::<Hub>();
        let last = hub.get_wrapped_slides().row_count() as i32 - 1;
        hub.set_wrapped_slide((hub.get_wrapped_slide() + by).clamp(0, last.max(0)));
    }

    fn show_wrapped(&mut self, data: &Wrapped) {
        let hub = self.main.global::<Hub>();
        let slides = wrapped::slides(data).into_iter().map(|s| WrappedSlide {
            kind: s.kind as i32,
            heading: s.heading.into(),
            big: s.big.into(),
            unit: s.unit.into(),
            line: s.line.into(),
            note: s.note.into(),
        });
        hub.set_wrapped_slides(Rc::new(VecModel::from_iter(slides)).into());
        hub.set_wrapped_slide(0);
        hub.set_wrapped_year(data.year);

        let top = data.top.iter().map(|v| WrappedVideo {
            name: v.name.as_str().into(),
            detail: format!(
                "{}, {}",
                wrapped::plural(v.times as i64, "time"),
                wrapped::amount(v.watched)
            )
            .into(),
            ..Default::default()
        });
        let top = Rc::new(VecModel::from_iter(top));
        hub.set_wrapped_top(top.into());
        hub.set_wrapped_picture(Image::default());
        self.load_wrapped_pictures(data);

        let hub = self.main.global::<Hub>();
        let most = data.weekdays.iter().copied().max().unwrap_or(0).max(1);
        let weekdays = data
            .weekdays
            .iter()
            .zip(WEEKDAYS)
            .map(|(watched, name)| bar(&name[..3], name, *watched, most));
        hub.set_wrapped_weekdays(Rc::new(VecModel::from_iter(weekdays)).into());
        let most = data.hours.iter().copied().max().unwrap_or(0).max(1);
        let hours = data.hours.iter().enumerate().map(|(hour, watched)| {
            let label = if hour % 6 == 0 {
                format!("{hour:02}")
            } else {
                String::new()
            };
            bar(&label, &format!("{hour:02}:00"), *watched, most)
        });
        hub.set_wrapped_hours(Rc::new(VecModel::from_iter(hours)).into());

        let start = data.first_day();
        let first = start.weekday() as i64;
        let count = Date::new(data.year + 1, 1, 1).number() - start.number();
        let most = data.days.iter().map(|d| d.1).max().unwrap_or(0).max(1);
        let days = (0..count).map(|day| {
            let date = start.add_days(day);
            let watched = data.days.iter().find(|d| d.0 == date).map(|d| d.1);
            WrappedDay {
                week: ((day + first) / 7) as i32,
                weekday: ((day + first) % 7) as i32,
                level: watched.map_or(0, |w| ((w * 4 + most - 1) / most).clamp(1, 4) as i32),
            }
        });
        hub.set_wrapped_days(Rc::new(VecModel::from_iter(days)).into());
        hub.set_wrapped_weeks(((count - 1 + first) / 7 + 1) as i32);

        let summary = wrapped::summary(data)
            .into_iter()
            .map(|(label, value)| InfoLine {
                label: label.into(),
                value: value.into(),
            });
        hub.set_wrapped_summary(Rc::new(VecModel::from_iter(summary)).into());
        hub.set_wrapped_open(true);
        self.focus_keys();
    }

    /// Reads the thumbnails on another thread. A video that is gone keeps the plain icon.
    fn load_wrapped_pictures(&self, data: &Wrapped) {
        let ids: Vec<Option<i64>> = data.top.iter().map(|v| v.id).collect();
        let (paths, request) = (self.paths.clone(), self.wrapped.request);
        std::thread::spawn(move || {
            let load = |file: std::path::PathBuf| {
                let picture = thumbs::open(&file).ok()?.to_rgba8();
                Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    picture.as_raw(),
                    picture.width(),
                    picture.height(),
                ))
            };
            let large = ids.first().copied().flatten();
            let large = large.and_then(|id| load(paths.thumb(id, LARGE)));
            let small: Vec<_> = ids
                .iter()
                .map(|id| id.and_then(|id| load(paths.thumb(id, SMALL))))
                .collect();
            send(move |a| {
                if a.wrapped.request != request {
                    return;
                }
                let hub = a.main.global::<Hub>();
                if let Some(pixels) = large {
                    hub.set_wrapped_picture(Image::from_rgba8(pixels));
                }
                let top = hub.get_wrapped_top();
                for (row, pixels) in small.into_iter().enumerate() {
                    if let (Some(mut video), Some(pixels)) = (top.row_data(row), pixels) {
                        video.image = Image::from_rgba8(pixels);
                        video.has_image = true;
                        top.set_row_data(row, video);
                    }
                }
            });
        });
    }
}

fn bar(label: &str, name: &str, watched: i64, most: i64) -> WrappedBar {
    WrappedBar {
        label: label.into(),
        name: format!("{name}: {}", wrapped::amount(watched)).into(),
        share: watched as f32 / most as f32,
        strongest: watched == most,
    }
}
