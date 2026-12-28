//! Wrapped: when it appears, and what its slides say.

use std::hash::{BuildHasher, RandomState};

use crate::library::dates::Date;
use crate::library::views::{FIRST_YEAR, Wrapped};

/// With fewer views than this that count, Wrapped waits.
pub const MIN_VIEWS: usize = 5;
/// The days of December it can first appear on.
const FIRST_DAY: u32 = 10;
const LAST_DAY: u32 = 31;

/// What today means for Wrapped.
#[derive(Debug, PartialEq)]
pub struct Check {
    /// A day just chosen for this December, to be saved.
    pub chosen: Option<Date>,
    /// The year whose Wrapped may pop up now.
    pub due: Option<i32>,
    /// The year whose Wrapped is in the sidebar.
    pub sidebar: Option<i32>,
}

/// December belongs to its own year, and January still to the year before.
fn year_of(day: Date) -> Option<i32> {
    match day.month {
        12 => Some(day.year),
        1 => Some(day.year - 1),
        _ => None,
    }
}

pub fn random_seed() -> u64 {
    RandomState::new().hash_one(0)
}

/// `day` and `shown` are the saved settings, empty before there is anything to save.
pub fn check(today: Date, day: &str, shown: &str, seed: u64) -> Check {
    let mut day = Date::parse(day);
    let shown = Date::parse(shown);
    // In January the day chosen for last December still matters.
    let chosen =
        (today.month != 1 && today.year >= FIRST_YEAR && day.is_none_or(|d| d.year != today.year))
            .then(|| {
                let pick = FIRST_DAY + (seed % u64::from(LAST_DAY - FIRST_DAY + 1)) as u32;
                Date::new(today.year, 12, pick)
            });
    day = chosen.or(day);

    let due = year_of(today).filter(|y| *y >= FIRST_YEAR).filter(|year| {
        let done = shown.and_then(year_of) == Some(*year);
        // In January it is late, whether or not a day was ever chosen.
        !done && (today.month == 1 || day.is_some_and(|d| today >= d))
    });
    let sidebar = shown.and_then(|shown| {
        let year = year_of(shown)?;
        let until = Date::new(year, 12, 31).max(shown.add_days(7));
        (shown <= today && today <= until).then_some(year)
    });
    Check {
        chosen,
        due,
        sidebar,
    }
}

/// "1 time", "2 times".
pub fn plural(count: i64, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

/// A length in words, such as "3 hours 20 minutes".
pub fn amount(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    match (hours, minutes) {
        (0, 0) => plural(seconds, "second"),
        (0, _) => plural(minutes, "minute"),
        (_, 0) => plural(hours, "hour"),
        _ => format!("{} {}", plural(hours, "hour"), plural(minutes, "minute")),
    }
}

/// The order is the number the interface knows each slide by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideKind {
    Intro = 1,
    Time,
    Views,
    MostPlayed,
    TopFive,
    BestDay,
    Streak,
    Hour,
    Folder,
    Summary,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub kind: SlideKind,
    pub heading: String,
    /// The large numbers, and the words beside them.
    pub big: String,
    pub unit: String,
    pub line: String,
    pub note: String,
}

fn slide(kind: SlideKind, heading: &str) -> Slide {
    Slide {
        kind,
        heading: heading.into(),
        big: String::new(),
        unit: String::new(),
        line: String::new(),
        note: String::new(),
    }
}

fn unit(count: i64, word: &str) -> String {
    format!("{word}{}", if count == 1 { "" } else { "s" })
}

/// The hour watched most, as the one it starts at.
pub fn best_hour(hours: &[i64; 24]) -> Option<usize> {
    let most = hours.iter().copied().max().filter(|m| *m > 0)?;
    hours.iter().position(|h| *h == most)
}

/// The slides that have something to show.
pub fn slides(w: &Wrapped) -> Vec<Slide> {
    let mut all = Vec::new();

    let mut intro = slide(SlideKind::Intro, "");
    intro.line = format!("Your {} in Video Hub", w.year);
    if let Some(from) = w.counting_from.filter(|d| *d != Date::new(w.year, 1, 1)) {
        intro.note = format!("Counting started on {} {}.", from.words(), from.year);
    }
    all.push(intro);

    if w.watched > 0 {
        let mut time = slide(SlideKind::Time, "Time watched");
        let (minutes, hours) = (w.watched / 60_000, w.watched / 3_600_000);
        if hours < 2 {
            time.big = minutes.to_string();
            time.unit = unit(minutes, "minute");
        } else {
            time.big = hours.to_string();
            time.unit = unit(hours, "hour");
        }
        time.line = "of video watched".into();
        if hours > 24 {
            let (days, rest) = (hours / 24, hours % 24);
            time.note = match rest {
                0 => format!("That is {}.", plural(days, "day")),
                _ => format!(
                    "That is {} and {}.",
                    plural(days, "day"),
                    plural(rest, "hour")
                ),
            };
        }
        all.push(time);
    }

    if w.views > 0 {
        let mut views = slide(SlideKind::Views, "Views");
        views.big = w.views.to_string();
        views.unit = unit(w.views as i64, "view");
        views.line = format!("of {}", plural(w.videos as i64, "different video"));
        all.push(views);
    }

    if let Some(first) = w.top.first() {
        let mut most = slide(SlideKind::MostPlayed, "Most played");
        most.big = first.times.to_string();
        most.unit = unit(first.times as i64, "time");
        most.line = first.name.clone();
        if let Some(record) = w.record.as_ref().filter(|r| r.times >= 3) {
            most.note = format!(
                "Most in one day: {}, {} on {}.",
                record.name,
                plural(record.times as i64, "time"),
                record.date.words()
            );
        }
        all.push(most);
    }

    if w.top.len() >= 2 {
        let heading = if w.top.len() == 5 {
            "Your top five"
        } else {
            "Your most played"
        };
        all.push(slide(SlideKind::TopFive, heading));
    }

    if let Some(best) = w.best_day {
        let mut day = slide(SlideKind::BestDay, "Most active day");
        day.big = best.date.words();
        day.line = format!(
            "{} and {}",
            amount(best.watched),
            plural(best.views as i64, "view")
        );
        day.note = "Time watched on each day of the week".into();
        all.push(day);
    }

    if let Some(run) = w.streak.filter(|s| s.length >= 2) {
        let mut streak = slide(SlideKind::Streak, "Longest streak");
        streak.big = run.length.to_string();
        streak.unit = "days in a row".into();
        streak.line = format!("{} to {}", run.first.words(), run.last.words());
        all.push(streak);
    }

    if let Some(hour) = best_hour(&w.hours) {
        let mut time = slide(SlideKind::Hour, "Time of day");
        time.big = format!("{hour:02}:00");
        time.line = format!(
            "You watched most between {hour:02}:00 and {:02}:00.",
            (hour + 1) % 24
        );
        all.push(time);
    }

    if let Some((name, watched)) = &w.folder {
        let mut folder = slide(SlideKind::Folder, "Top folder");
        folder.big = name.clone();
        folder.line = format!("{} watched", amount(*watched));
        all.push(folder);
    }

    all.push(slide(SlideKind::Summary, &format!("{} in short", w.year)));
    all
}

/// The key numbers for the last slide, as names and values.
pub fn summary(w: &Wrapped) -> Vec<(&'static str, String)> {
    let mut lines = vec![
        ("Time watched", amount(w.watched)),
        ("Views", w.views.to_string()),
        ("Different videos", w.videos.to_string()),
    ];
    if let Some(first) = w.top.first() {
        lines.push(("Most played", first.name.clone()));
    }
    if let Some(best) = w.best_day {
        lines.push(("Most active day", best.date.words()));
    }
    if let Some(run) = w.streak.filter(|s| s.length >= 2) {
        lines.push(("Longest streak", plural(run.length as i64, "day")));
    }
    if let Some((name, _)) = &w.folder {
        lines.push(("Top folder", name.clone()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    fn at(today: &str, day: &str, shown: &str) -> Check {
        check(date(today), day, shown, 0)
    }

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(date("1970-01-01").number(), 0);
        assert_eq!(date("2024-02-28").add_days(1), date("2024-02-29"));
        assert_eq!(date("2026-12-31").add_days(1), date("2027-01-01"));
        assert_eq!(date("2026-12-28").weekday(), 0);
        assert_eq!(Date::parse("2026-02-29"), None);
        assert_eq!(date("2026-09-03").words(), "3 September");
    }

    #[test]
    fn a_day_from_10_to_31_december_is_chosen_once_a_year() {
        for seed in 0..100 {
            let chosen = check(date("2027-05-01"), "", "", seed).chosen.unwrap();
            assert_eq!((chosen.year, chosen.month), (2027, 12));
            assert!((10..=31).contains(&chosen.day));
        }
        assert_eq!(at("2027-06-01", "2027-12-15", "").chosen, None);
        assert_eq!(
            at("2028-03-01", "2027-12-15", "").chosen,
            Some(date("2028-12-10"))
        );
    }

    #[test]
    fn it_is_due_from_the_chosen_day_and_pops_once() {
        assert_eq!(at("2027-12-14", "2027-12-15", "").due, None);
        assert_eq!(at("2027-12-15", "2027-12-15", "").due, Some(2027));
        assert_eq!(at("2028-01-31", "2027-12-15", "").due, Some(2027));
        assert_eq!(at("2028-02-01", "2027-12-15", "").due, None);
        assert_eq!(at("2027-12-16", "2027-12-15", "2027-12-15").due, None);
        assert_eq!(at("2028-01-03", "2027-12-15", "2027-12-15").due, None);
        // The year after, it comes again.
        assert_eq!(at("2028-12-20", "2028-12-15", "2027-12-15").due, Some(2028));
    }

    #[test]
    fn january_catches_up_without_a_chosen_day() {
        let check = at("2028-01-05", "", "");
        assert_eq!((check.chosen, check.due), (None, Some(2027)));
        assert_eq!(at("2028-01-05", "2026-12-20", "").due, Some(2027));
    }

    #[test]
    fn the_sidebar_keeps_it_until_the_end_of_december_or_for_a_week() {
        let sidebar = |today: &str, shown: &str| at(today, "2027-12-10", shown).sidebar;
        assert_eq!(sidebar("2027-12-11", ""), None);
        assert_eq!(sidebar("2027-12-31", "2027-12-11"), Some(2027));
        assert_eq!(sidebar("2028-01-01", "2027-12-11"), None);
        assert_eq!(sidebar("2028-01-04", "2027-12-28"), Some(2027));
        assert_eq!(sidebar("2028-01-05", "2027-12-28"), None);
        assert_eq!(sidebar("2028-01-12", "2028-01-05"), Some(2027));
        assert_eq!(sidebar("2028-01-13", "2028-01-05"), None);
    }

    #[test]
    fn words_count_one_and_many() {
        assert_eq!(amount(3_660_000), "1 hour 1 minute");
        assert_eq!(amount(7_200_000), "2 hours");
        assert_eq!(amount(1_000), "1 second");
        assert_eq!(plural(2, "time"), "2 times");
    }

    #[test]
    fn slides_without_data_are_left_out() {
        let empty = Wrapped {
            year: 2027,
            ..Default::default()
        };
        let kinds: Vec<_> = slides(&empty).iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [SlideKind::Intro, SlideKind::Summary]);
        let long = Wrapped {
            year: 2027,
            watched: 25 * 3_600_000,
            ..Default::default()
        };
        assert_eq!(slides(&long)[1].note, "That is 1 day and 1 hour.");
    }

    #[test]
    fn there_is_none_before_the_first_year() {
        for today in ["2026-12-28", "2026-12-31", "2027-01-05"] {
            let nothing = Check {
                chosen: None,
                due: None,
                sidebar: None,
            };
            assert_eq!(at(today, "", ""), nothing);
        }
    }
}
