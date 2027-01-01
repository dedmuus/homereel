//! The homepage and the Library page: what they show, and where each card goes.

use std::rc::Rc;
use std::time::{Duration, Instant};

use homereel::library::home::{self, RowKind};
use homereel::library::scanner::Kind;
use homereel::library::videos::{FoundFolder, Page as Listing, Query, Source, State, Video};
use homereel::library::watch_state;
use homereel::settings::Sort;
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};

use super::{App, Page, clock, send, with};
use crate::ui::{Card, DialogKind, FolderTile, Header, HomeRow, Hub, Jump, JumpLetter, Popup};

const SIDE: f32 = 20.0;
const GAP: f32 = 18.0;
/// The narrowest a grid card gets.
const CARD: f32 = 236.0;
/// The name under a picture.
const NAME: f32 = 32.0;
/// A section's title.
const HEADER: f32 = 44.0;
/// A folder that a search found, with the space below it.
const TILE: f32 = 62.0;

const SHELF_CARD: f32 = 240.0;
const SHELF_TITLE: f32 = 34.0;
const SHELF: f32 = SHELF_TITLE + 8.0 + SHELF_CARD * 9.0 / 16.0 + NAME + 12.0;

/// From one card of a homepage row to the next.
const STEP: f32 = SHELF_CARD + GAP;
/// How far a homepage row moves by itself in a second.
const DRIFT: f32 = 5.0;
const FRAME: Duration = Duration::from_millis(16);
/// Keeps the cards left of the page inside the strip they are on.
const LEFT: f32 = STEP * 2.0;

/// The part of a page that is on screen, in the page's own units.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct View {
    pub width: f32,
    pub height: f32,
    pub top: f32,
}

/// One line of cards in the grid.
struct Line {
    y: f32,
    first: usize,
    count: usize,
}

pub struct Section {
    pub title: String,
    pub folder: Option<String>,
    pub first: usize,
    pub count: usize,
}

/// Keeps one request running at a time. Changes during it lead to one more.
#[derive(Default)]
pub struct Loading {
    running: bool,
    again: bool,
}

impl Loading {
    pub fn start(&mut self) -> bool {
        self.again = self.running;
        !std::mem::replace(&mut self.running, true)
    }

    pub fn done(&mut self) -> bool {
        self.running = false;
        std::mem::take(&mut self.again)
    }
}

#[derive(Default)]
pub struct Grid {
    pub videos: Vec<Video>,
    pub sections: Vec<Section>,
    pub kind: Option<Kind>,
    pub counts: [usize; 3],
    pub selected: Option<usize>,
    pub view: View,
    lines: Vec<Line>,
    columns: usize,
    card: (f32, f32),
    content: f32,
    /// What the list on screen came from.
    shown: Option<Query>,
    loading: Loading,
    /// The folders the search found, above the sections.
    pub folders: Vec<FoundFolder>,
    tiles: Rc<VecModel<FolderTile>>,
    /// How far down the page each place at its side is.
    jumps: Vec<f32>,
    /// The place the owner chose, and how far that scrolled the page. The end of a page can be
    /// too short to bring the place to the top.
    jumped: Option<(usize, f32)>,
    cards: Rc<VecModel<Card>>,
    headers: Rc<VecModel<Header>>,
    /// Where a dragged card would go.
    drop: Option<usize>,
}

struct Shelf {
    row: home::HomeRow,
    cards: Rc<VecModel<Card>>,
    /// At 0 the first card is at the left. Goes down to minus the length of the row.
    scroll: f32,
    /// How fast it moves by itself, from 0 to 1.
    pace: f32,
    /// How far it still has to go after the owner moved it.
    push: f32,
    /// The first place that has a card. Places go on past both ends of the row.
    first: i32,
}

impl Shelf {
    fn length(&self) -> f32 {
        self.row.videos.len() as f32 * STEP
    }

    /// A row that is longer than the page goes round.
    fn moves(&self, width: f32) -> bool {
        self.length() > width - SIDE * 2.0 + GAP
    }

    fn first_place(&self, width: f32) -> i32 {
        if self.moves(width) {
            ((-self.scroll - SIDE) / STEP).floor() as i32
        } else {
            0
        }
    }

    /// Moves by this much, and round to the other end when it passes one.
    fn shift(&mut self, by: f32, width: f32) {
        self.scroll = if self.moves(width) {
            let past = (self.scroll + by).rem_euclid(self.length());
            if past == 0.0 {
                0.0
            } else {
                past - self.length()
            }
        } else {
            0.0
        };
    }
}

#[derive(Default)]
pub struct Home {
    shelves: Vec<Shelf>,
    view: View,
    loading: Loading,
    pub loaded: bool,
    selected: Option<(usize, usize)>,
    rows: Rc<VecModel<HomeRow>>,
    shifts: Rc<VecModel<f32>>,
    /// How far down the page's visible part the mouse is.
    pointer: Option<f32>,
    /// The row that the arrow keys are in. It stands still until the mouse moves.
    keys_in: Option<usize>,
    /// Runs while the rows move.
    clock: Timer,
    moved_at: Option<Instant>,
}

/// Gives each item in a sliding range a fixed place, so scrolling changes as few as possible.
pub fn place<T: Clone + PartialEq + Default + 'static>(
    model: &VecModel<T>,
    first: usize,
    items: Vec<T>,
) {
    let count = items.len();
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
    while model.row_count() < count {
        model.push(T::default());
    }
    for (n, item) in items.into_iter().enumerate() {
        let slot = (first + n) % count;
        if model.row_data(slot).as_ref() != Some(&item) {
            model.set_row_data(slot, item);
        }
    }
}

fn card(video: &Video, index: usize) -> Card {
    let length = video.duration.unwrap_or(0);
    let progress = match video.position {
        Some(at) if length > 0 && watch_state::can_continue(at, length) => {
            at as f32 / length as f32
        }
        _ => 0.0,
    };
    Card {
        id: video.id as i32,
        index: index as i32,
        name: video.name.as_str().into(),
        length: if video.kind() == Kind::Video && length > 0 {
            clock(length).into()
        } else {
            Default::default()
        },
        progress,
        state: match video.state {
            State::Available => 0,
            State::Offline => 1,
            State::Missing => 2,
        },
        kind: video.kind() as i32,
        ..Default::default()
    }
}

impl App {
    pub fn wire_browse(&mut self) {
        let hub = self.main.global::<Hub>();
        hub.set_cards(self.grid.cards.clone().into());
        hub.set_headers(self.grid.headers.clone().into());
        hub.set_found_folders(self.grid.tiles.clone().into());
        hub.set_rows(self.home.rows.clone().into());
        hub.set_home_shifts(self.home.shifts.clone().into());
    }

    /// Reads whatever the current page shows again.
    pub fn reload(&mut self) {
        match self.place.page {
            Page::Library(..) => self.reload_grid(),
            _ => self.reload_home(),
        }
        self.reload_overview();
        self.check_like();
    }

    // ---- library page ----

    pub fn query(&self) -> Option<Query> {
        let Page::Library(source, kind) = &self.place.page else {
            return None;
        };
        Some(Query {
            source: source.clone(),
            kind: *kind,
            sort: self.settings.sort,
            search: self.place.search.clone(),
            grouped: self.settings.grouped,
        })
    }

    pub fn reload_grid(&mut self) {
        let Some(query) = self.query() else { return };
        if !self.grid.loading.start() {
            return;
        }
        self.library.run(move |store| {
            let page = store.page(&query);
            send(move |a| {
                if a.grid.loading.done() {
                    a.reload_grid();
                }
                match page {
                    Ok(page) if a.query().as_ref() == Some(&query) => a.show_listing(query, page),
                    Ok(_) => {}
                    Err(e) => a.notice(e),
                }
            });
            Ok(())
        });
    }

    fn show_listing(&mut self, query: Query, listing: Listing) {
        let grid = &mut self.grid;
        let same = grid.shown.as_ref() == Some(&query);
        let ids = |videos: &[Video]| -> Vec<(i64, Option<i64>)> {
            videos.iter().map(|v| (v.id, v.item)).collect()
        };
        let before = ids(&grid.videos);
        let chosen = grid.selected.and_then(|i| before.get(i).copied());
        grid.videos.clear();
        grid.sections.clear();
        for section in listing.sections {
            grid.sections.push(Section {
                title: section.title,
                folder: section.folder,
                first: grid.videos.len(),
                count: section.videos.len(),
            });
            grid.videos.extend(section.videos);
        }
        grid.folders = listing.folders;
        (grid.kind, grid.counts) = (listing.kind, listing.counts);
        let after = ids(&grid.videos);
        grid.selected = chosen
            .filter(|_| same)
            .and_then(|c| after.iter().position(|a| *a == c));
        grid.shown = Some(query.clone());
        if !same || before != after {
            let count = after.len();
            let from = if same { self.flow.selected() } else { 0 };
            let kept = before
                .get(from)
                .and_then(|c| after.iter().position(|a| a == c));
            self.flow.set_list(count, kept.unwrap_or(from));
        }

        let grid = &self.grid;
        let hub = self.main.global::<Hub>();
        hub.set_page_kind(grid.kind.map_or(-1, |k| k as i32));
        hub.set_kind_counts(Rc::new(VecModel::from_iter(grid.counts.map(|c| c as i32))).into());
        let count = grid.videos.len();
        hub.set_page_detail(if grid.kind.is_none() && count > 0 {
            count.to_string().into()
        } else {
            Default::default()
        });
        hub.set_page_empty(if count > 0 || !grid.folders.is_empty() {
            Default::default()
        } else if !query.search.trim().is_empty() {
            format!("Nothing here matches \"{}\"", query.search.trim()).into()
        } else {
            match query.source {
                Source::Playlist(_) => {
                    "This playlist is empty. Right-click a video to add it.".into()
                }
                Source::All if self.overview.folders.is_empty() => {
                    "Add a folder to see its videos here.".into()
                }
                _ => "Nothing here yet".into(),
            }
        });
        if count == 0 {
            // Found folders can be shown without any covers below them.
            hub.set_covers(Default::default());
            hub.set_cover_name(Default::default());
            hub.set_cover_detail(Default::default());
        }
        self.lay_out_grid();
        if !same {
            let top = std::mem::take(&mut self.place.scroll);
            self.main.global::<Hub>().set_grid_scroll(-top);
            self.grid.view.top = top;
        }
        self.show_cards();
        self.update_side();
        self.main.window().request_redraw();
    }

    pub fn grid_view(&mut self, width: f32, height: f32, top: f32) {
        let view = View { width, height, top };
        let resized = view.width != self.grid.view.width;
        if view == std::mem::replace(&mut self.grid.view, view) {
            return;
        }
        if resized {
            self.lay_out_grid();
        } else {
            self.show_jump();
        }
        self.show_cards();
    }

    fn lay_out_grid(&mut self) {
        let grid = &mut self.grid;
        let room = (grid.view.width - SIDE * 2.0 - 8.0).max(CARD);
        let columns = ((room + GAP) / (CARD + GAP)).floor().max(1.0);
        let width = ((room + GAP) / columns - GAP).floor();
        grid.columns = columns as usize;
        grid.card = (width, (width * 9.0 / 16.0).round() + NAME);
        grid.lines.clear();
        let mut headers = Vec::new();
        let mut y = 10.0;
        if !grid.folders.is_empty() {
            y += grid.folders.len().div_ceil(grid.columns) as f32 * TILE + 8.0;
        }
        let sections_at = y;
        for (n, section) in grid.sections.iter().enumerate() {
            if !section.title.is_empty() {
                headers.push(Header {
                    title: section.title.as_str().into(),
                    detail: section.count.to_string().into(),
                    index: n as i32,
                    opens: section.folder.is_some(),
                    y,
                });
                y += HEADER;
            }
            let end = section.first + section.count;
            for first in (section.first..end).step_by(grid.columns) {
                let count = grid.columns.min(end - first);
                grid.lines.push(Line { y, first, count });
                y += grid.card.1 + GAP;
            }
            y += 6.0;
        }
        grid.content = y;
        grid.headers.set_vec(headers);
        self.main.global::<Hub>().set_grid_content(y);
        self.list_jumps(sections_at);
    }

    /// The places for the A to Z bar or the wheel: the folders, or the letters of one long list.
    fn list_jumps(&mut self, sections_at: f32) {
        let grid = &mut self.grid;
        grid.jumps.clear();
        grid.jumped = None;
        let mut jumps = Vec::new();
        let playlist = matches!(
            self.place.page,
            Page::Library(Source::Playlist(_), _) | Page::Home
        );
        if grid.sections.len() > 1 {
            let mut heads = grid.headers.iter();
            for section in &grid.sections {
                let loose = section.title.is_empty();
                let title = if loose {
                    "Not in a folder"
                } else {
                    &section.title
                };
                let at = if loose {
                    None
                } else {
                    heads.next().map(|h| h.y)
                };
                grid.jumps.push(at.unwrap_or(sections_at) - 10.0);
                jumps.push(Jump {
                    title: title.into(),
                    detail: section.count.to_string().into(),
                    letter: if loose {
                        "•".into()
                    } else {
                        letter(title).to_string().as_str().into()
                    },
                });
            }
        } else if self.settings.sort == Sort::Name && !playlist {
            for (letter, first, count) in initials(grid.videos.iter().map(|v| v.name.as_str())) {
                let line = grid.lines.partition_point(|l| l.first <= first) - 1;
                grid.jumps.push(grid.lines[line].y - 10.0);
                let letter = letter.to_string();
                jumps.push(Jump {
                    title: letter.as_str().into(),
                    detail: count.to_string().into(),
                    letter: letter.as_str().into(),
                });
            }
        }
        // One place is no choice.
        if jumps.len() < 2 {
            grid.jumps.clear();
            jumps.clear();
        }
        let mut letters: Vec<JumpLetter> = Vec::new();
        for (n, jump) in jumps.iter().enumerate() {
            match letters.last_mut() {
                Some(last) if last.letter == jump.letter => last.count += 1,
                _ => letters.push(JumpLetter {
                    letter: jump.letter.clone(),
                    first: n as i32,
                    count: 1,
                }),
            }
        }
        let hub = self.main.global::<Hub>();
        hub.set_jumps(Rc::new(VecModel::from(jumps)).into());
        hub.set_jump_letters(Rc::new(VecModel::from(letters)).into());
        self.show_jump();
    }

    /// Marks the place at the top of the page, or just below it.
    fn show_jump(&self) {
        let grid = &self.grid;
        let now = match grid.jumped {
            Some((index, top)) if (top - grid.view.top).abs() < 1.0 => index,
            _ => grid
                .jumps
                .partition_point(|at| *at <= grid.view.top + HEADER)
                .saturating_sub(1),
        };
        self.main.global::<Hub>().set_jump_now(now as i32);
    }

    /// Scrolls to a place from the A to Z bar or the wheel.
    pub fn jump_to(&mut self, index: usize) {
        let grid = &mut self.grid;
        let Some(at) = grid.jumps.get(index) else {
            return;
        };
        let top = at.min(grid.content - grid.view.height).max(0.0);
        grid.view.top = top;
        grid.jumped = Some((index, top));
        self.main.global::<Hub>().set_grid_scroll(-top);
        self.show_jump();
        self.show_cards();
    }

    /// Puts the found folders that are on screen into the model.
    fn show_tiles(&mut self) {
        let grid = &self.grid;
        let View { height, top, .. } = grid.view;
        let (from, to) = if self.settings.cover_flow {
            // Above the covers there is room for one line.
            (0, 1)
        } else {
            let line = |y: f32| (y / TILE).floor().max(0.0) as usize;
            (line(top - TILE), line(top + height) + 1)
        };
        let count = grid.folders.len();
        let (from, to) = (
            (from * grid.columns).min(count),
            (to * grid.columns).min(count),
        );
        let tiles = (from..to).map(|n| {
            let found = &grid.folders[n];
            FolderTile {
                title: found.name.as_str().into(),
                detail: if found.inside.is_empty() {
                    found.count.to_string().into()
                } else {
                    format!("{} in {}", found.count, found.inside).into()
                },
                index: n as i32,
                x: SIDE + (n % grid.columns) as f32 * (grid.card.0 + GAP),
                y: 10.0 + (n / grid.columns) as f32 * TILE,
                w: grid.card.0,
            }
        });
        place(&grid.tiles, from, tiles.collect());
    }

    /// Opens a folder that the search found.
    pub fn open_found(&mut self, index: usize) {
        if let Some(found) = self.grid.folders.get(index) {
            let source = Source::Folder(found.drive, found.path.clone());
            self.go(Page::Library(source, self.grid.kind));
        }
    }

    /// Puts the cards that are on screen, and a line more on each side, into the model.
    pub fn show_cards(&mut self) {
        if !matches!(self.place.page, Page::Library(..)) {
            return;
        }
        self.show_tiles();
        if self.settings.cover_flow {
            return;
        }
        let grid = &mut self.grid;
        let (width, height) = grid.card;
        let line = height + GAP;
        let (from, to) = (
            grid.view.top - line,
            grid.view.top + grid.view.height + line,
        );
        let start = grid.lines.partition_point(|l| l.y + height < from);
        let end = grid.lines.partition_point(|l| l.y < to).max(start);
        let mut cards = Vec::new();
        let mut missing = Vec::new();
        for line in &grid.lines[start..end] {
            for n in 0..line.count {
                let index = line.first + n;
                let video = &grid.videos[index];
                let image = self.thumbs.get(video.id);
                if image.is_none() {
                    missing.push(video.id);
                }
                cards.push(Card {
                    x: SIDE + n as f32 * (width + GAP),
                    y: line.y,
                    w: width,
                    h: height,
                    selected: grid.selected == Some(index),
                    has_image: image.is_some(),
                    image: image.unwrap_or_default(),
                    ..card(video, index)
                });
            }
        }
        place(
            &grid.cards,
            grid.lines.get(start).map_or(0, |l| l.first),
            cards,
        );
        self.jobs.first(&missing);
        self.thumbs.want(missing);
    }

    /// The videos to queue when one is played: its section, or the whole page in Cover Flow.
    pub fn play_from_page(&mut self, index: usize) {
        let Some(video) = self.grid.videos.get(index) else {
            return;
        };
        if !video.is_playable() {
            return self.explain_unavailable(video.state);
        }
        self.grid.selected = Some(index);
        let section = self.grid.sections.iter();
        let section = section
            .filter(|_| !self.settings.cover_flow)
            .find(|s| (s.first..s.first + s.count).contains(&index));
        let (first, count) = section.map_or((0, self.grid.videos.len()), |s| (s.first, s.count));
        let videos = self.grid.videos[first..first + count].to_vec();
        self.play_list(&videos, index - first);
    }

    pub fn explain_unavailable(&mut self, state: State) {
        self.notice(if state == State::Offline {
            "Connect this video's drive to play it."
        } else {
            "This file was not found. It may have been moved or deleted."
        });
    }

    pub fn open_section(&mut self, index: usize) {
        if let Some((drive, folder)) = self.section_folder(index) {
            self.go(Page::Library(Source::Folder(drive, folder), self.grid.kind));
        }
    }

    pub fn section_folder(&self, index: usize) -> Option<(i64, String)> {
        let folder = self.grid.sections.get(index)?.folder.clone()?;
        match &self.place.page {
            Page::Library(Source::Folder(drive, _), _) => Some((*drive, folder)),
            _ => None,
        }
    }

    pub fn drag_card(&mut self, index: usize, x: f32, y: f32) {
        if !self.place.search.trim().is_empty() || self.grid.lines.is_empty() {
            return;
        }
        let grid = &mut self.grid;
        let (width, height) = grid.card;
        let line = grid.lines.partition_point(|l| l.y <= y).saturating_sub(1);
        let line = &grid.lines[line];
        let column = ((x - SIDE) / (width + GAP))
            .round()
            .clamp(0.0, line.count as f32) as usize;
        // Counted after the card is taken out of its old place.
        let to = line.first + column;
        grid.drop = Some(if to > index { to - 1 } else { to });
        let hub = self.main.global::<Hub>();
        hub.set_drop_x(SIDE + column as f32 * (width + GAP) - GAP / 2.0);
        hub.set_drop_y(line.y);
        hub.set_drop_h(height);
        hub.set_drop_visible(true);
    }

    pub fn drop_card(&mut self, index: usize) {
        self.main.global::<Hub>().set_drop_visible(false);
        let Some(to) = self.grid.drop.take().filter(|to| *to != index) else {
            return;
        };
        let item = self.grid.videos.get(index).and_then(|v| v.item);
        if let (Some(item), Page::Library(Source::Playlist(id), _)) = (item, &self.place.page) {
            let id = *id;
            self.library
                .change(move |store| store.move_in_playlist(id, item, to));
        }
    }

    // ---- homepage ----

    pub fn reload_home(&mut self) {
        if !self.home.loading.start() {
            return;
        }
        self.library.run(|store| {
            let rows = store.home_rows();
            send(move |a| {
                if a.home.loading.done() {
                    a.reload_home();
                }
                match rows {
                    Ok(rows) => a.show_home(rows),
                    Err(e) => a.notice(e),
                }
            });
            Ok(())
        });
    }

    fn show_home(&mut self, rows: Vec<home::HomeRow>) {
        let mut old = std::mem::take(&mut self.home.shelves);
        self.home.shelves = rows
            .into_iter()
            .map(|row| match old.iter().position(|s| s.row.id == row.id) {
                Some(i) => Shelf {
                    row,
                    ..old.swap_remove(i)
                },
                None => Shelf {
                    row,
                    cards: Rc::default(),
                    scroll: 0.0,
                    pace: 0.0,
                    push: 0.0,
                    first: 0,
                },
            })
            .collect();
        if let Some((row, column)) = self.home.selected
            && self
                .home
                .shelves
                .get(row)
                .is_none_or(|s| column >= s.row.videos.len())
        {
            self.home.selected = None;
        }
        let content = self.home.shelves.len() as f32 * SHELF + 24.0;
        self.main.global::<Hub>().set_home_content(content);
        self.home.loaded = true;
        self.show_shelves();
        self.run_home();
        self.main.window().request_redraw();
    }

    pub fn home_view(&mut self, width: f32, height: f32, top: f32) {
        let view = View { width, height, top };
        if view != std::mem::replace(&mut self.home.view, view) {
            self.show_shelves();
        }
    }

    /// Moves one row by pages, for the buttons at its sides.
    pub fn page_shelf(&mut self, index: usize, way: i32) {
        let page = ((self.home.view.width - SIDE * 2.0) / STEP)
            .floor()
            .max(1.0)
            * STEP;
        self.push_shelf(index, -page * way as f32);
    }

    /// Moves one row sideways. It slides there, unless animations are off.
    pub fn push_shelf(&mut self, index: usize, by: f32) {
        let width = self.home.view.width;
        let Some(shelf) = self.home.shelves.get_mut(index) else {
            return;
        };
        if self.animations {
            shelf.push += by;
            self.run_home();
        } else {
            shelf.shift(by, width);
            self.show_shelves();
        }
    }

    pub fn point_home(&mut self, y: Option<f32>) {
        self.home.pointer = y;
        self.home.keys_in = None;
    }

    /// Starts the clock that moves the rows, if they are on screen.
    pub fn run_home(&mut self) {
        let shown = self.place.page == Page::Home && !self.main.window().is_minimized();
        if self.animations && shown && !self.home.clock.running() {
            self.home.moved_at = None;
            let step = || with(App::move_shelves);
            self.home.clock.start(TimerMode::Repeated, FRAME, step);
        } else if !shown {
            self.home.clock.stop();
        }
    }

    /// One step of the rows' slow movement. The row under the mouse stands still.
    fn move_shelves(&mut self) {
        let now = Instant::now();
        let past = self.home.moved_at.replace(now).unwrap_or(now);
        // After a pause, go on from the same place.
        let past = (now - past).as_secs_f32().min(0.1);
        let hub = self.main.global::<Hub>();
        let covered = hub.get_popup() != Popup::None
            || hub.get_dialog() != DialogKind::None
            || hub.get_wrapped_card()
            || hub.get_wrapped_open();
        let home = &mut self.home;
        let view = home.view;
        let row_at = |y: f32| ((y + view.top - 12.0) / SHELF).floor().max(0.0) as usize;
        let still = home.pointer.map(row_at);
        let mut changed = false;
        for (index, shelf) in home.shelves.iter_mut().enumerate() {
            if covered || still == Some(index) || home.keys_in == Some(index) {
                shelf.pace = 0.0;
            } else {
                shelf.pace = (shelf.pace + past).min(1.0);
            }
            // Every other row goes the other way.
            let way = if index % 2 == 0 { -1.0 } else { 1.0 };
            let mut by = way * DRIFT * shelf.pace * past;
            if shelf.push != 0.0 {
                let slide = if shelf.push.abs() < 0.5 {
                    shelf.push
                } else {
                    shelf.push * (1.0 - (-past / 0.09).exp())
                };
                shelf.push -= slide;
                by += slide;
            }
            let y = 12.0 + index as f32 * SHELF - view.top;
            if by == 0.0 || !shelf.moves(view.width) {
                shelf.push = 0.0;
                continue;
            }
            shelf.shift(by, view.width);
            if y < view.height && y + SHELF > 0.0 {
                changed |= shelf.first_place(view.width) != shelf.first;
                if !changed {
                    home.shifts.set_row_data(index, shelf.scroll - LEFT);
                }
            }
        }
        if changed {
            self.show_shelves();
        }
    }

    pub fn show_shelves(&mut self) {
        if self.place.page != Page::Home {
            return;
        }
        let View { width, height, top } = self.home.view;
        let count = self.home.shelves.len();
        let start = (((top - 12.0) / SHELF).floor().max(0.0) as usize).min(count);
        let end = (((top + height) / SHELF).ceil().max(0.0) as usize + 1).clamp(start, count);
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        let places = (width / STEP).ceil() as i32 + 2;
        for (index, shelf) in self.home.shelves.iter_mut().enumerate() {
            // The page may have become wider, or the row shorter.
            shelf.shift(0.0, width);
            let shift = shelf.scroll - LEFT;
            if index >= self.home.shifts.row_count() {
                self.home.shifts.push(shift);
            } else if self.home.shifts.row_data(index) != Some(shift) {
                self.home.shifts.set_row_data(index, shift);
            }
            if !(start..end).contains(&index) {
                continue;
            }
            let videos = &shelf.row.videos;
            let count = videos.len() as i32;
            let moves = shelf.moves(width);
            shelf.first = shelf.first_place(width);
            let shown = if moves { places } else { count };
            let mut cards = Vec::new();
            for at in shelf.first..shelf.first + shown {
                let n = at.rem_euclid(count) as usize;
                let video = &videos[n];
                let image = self.thumbs.get(video.id);
                if image.is_none() {
                    missing.push(video.id);
                }
                cards.push(Card {
                    x: LEFT + SIDE + at as f32 * STEP,
                    y: 8.0,
                    w: SHELF_CARD,
                    h: SHELF_CARD * 9.0 / 16.0 + NAME,
                    selected: self.home.selected == Some((index, n)),
                    has_image: image.is_some(),
                    image: image.unwrap_or_default(),
                    ..card(video, n)
                });
            }
            if moves {
                // The pictures that come next on each side, one page of them.
                let (from, to) = (shelf.first - places, shelf.first + shown * 2);
                let next = (shelf.first + shown..to).chain(from..shelf.first);
                let next = next.map(|at| videos[at.rem_euclid(count) as usize].id);
                missing.extend(next.filter(|id| self.thumbs.get(*id).is_none()));
            }
            let first = shelf.first.rem_euclid(shown.max(1)) as usize;
            place(&shelf.cards, first, cards);
            rows.push(HomeRow {
                title: shelf.row.title.as_str().into(),
                detail: videos.len().to_string().into(),
                opens: matches!(shelf.row.kind, RowKind::Folder(..) | RowKind::Playlist(_)),
                index: index as i32,
                y: 12.0 + index as f32 * SHELF,
                h: SHELF,
                moves,
                cards: shelf.cards.clone().into(),
            });
        }
        place(&self.home.rows, start, rows);
        self.jobs.first(&missing);
        self.thumbs.want(missing);
    }

    pub fn open_shelf(&mut self, index: usize) {
        let page = match self.home.shelves.get(index).map(|s| &s.row.kind) {
            Some(RowKind::Folder(drive, path)) => {
                Page::Library(Source::Folder(*drive, path.clone()), Some(Kind::Video))
            }
            Some(RowKind::Playlist(id)) => Page::Library(Source::Playlist(*id), None),
            _ => return,
        };
        self.go(page);
    }

    pub fn shelf_video(&self, row: usize, column: usize) -> Option<Video> {
        self.home.shelves.get(row)?.row.videos.get(column).cloned()
    }

    pub fn play_from_shelf(&mut self, row: usize, column: usize) {
        let Some(video) = self.shelf_video(row, column) else {
            return;
        };
        if !video.is_playable() {
            return self.explain_unavailable(video.state);
        }
        self.home.selected = Some((row, column));
        let videos = self.home.shelves[row].row.videos.clone();
        self.play_list(&videos, column);
    }

    // ---- keyboard ----

    /// Moves the selection. `x` and `y` are -1, 0, or 1.
    pub fn move_selection(&mut self, x: i32, y: i32) {
        match self.place.page {
            Page::Library(..) if self.settings.cover_flow => self.flow_step(x + y),
            Page::Library(..) => self.move_in_grid(x, y),
            Page::Home => self.move_in_home(x, y),
            _ => {}
        }
    }

    fn move_in_grid(&mut self, x: i32, y: i32) {
        let grid = &mut self.grid;
        if grid.lines.is_empty() {
            return;
        }
        let next = match grid.selected {
            None => 0,
            Some(at) if y == 0 => at
                .saturating_add_signed(x as isize)
                .min(grid.videos.len() - 1),
            Some(at) => {
                let line = grid.lines.partition_point(|l| l.first <= at) - 1;
                let column = at - grid.lines[line].first;
                let to = line
                    .saturating_add_signed(y as isize)
                    .min(grid.lines.len() - 1);
                if to == line {
                    at
                } else {
                    grid.lines[to].first + column.min(grid.lines[to].count - 1)
                }
            }
        };
        grid.selected = Some(next);
        let line = &grid.lines[grid.lines.partition_point(|l| l.first <= next) - 1];
        // The first line also brings back the title above it.
        let above = if line.first == 0 { line.y } else { HEADER };
        let least = line.y + grid.card.1 + GAP - grid.view.height;
        let top = grid.view.top.min(line.y - above).max(least).max(0.0);
        if top != grid.view.top {
            grid.view.top = top;
            self.main.global::<Hub>().set_grid_scroll(-top);
        }
        self.show_cards();
    }

    fn move_in_home(&mut self, x: i32, y: i32) {
        if self.home.shelves.is_empty() {
            return;
        }
        let (row, column) = match self.home.selected {
            None => (0, 0),
            Some((row, column)) => {
                let row = row
                    .saturating_add_signed(y as isize)
                    .min(self.home.shelves.len() - 1);
                (row, column.saturating_add_signed(x as isize))
            }
        };
        let column = column.min(self.home.shelves[row].row.videos.len() - 1);
        self.home.selected = Some((row, column));
        self.home.keys_in = Some(row);
        let width = self.home.view.width;
        let shelf = &self.home.shelves[row];
        if shelf.moves(width) {
            // The row goes round, so take the nearest of the places this card comes by.
            let at = SIDE + column as f32 * STEP + shelf.scroll + shelf.push;
            let middle = (width - SHELF_CARD) / 2.0;
            let at = at - ((at - middle) / shelf.length()).round() * shelf.length();
            let by = at.min(width - SIDE - SHELF_CARD).max(SIDE) - at;
            self.push_shelf(row, by);
        }
        let (from, view) = (row as f32 * SHELF, self.home.view);
        let top = view
            .top
            .min(from)
            .max(from + SHELF + 24.0 - view.height)
            .max(0.0);
        if top != view.top {
            self.home.view.top = top;
            self.main.global::<Hub>().set_home_scroll(-top);
        }
        self.show_shelves();
    }

    pub fn play_selected(&mut self) {
        match self.place.page {
            Page::Library(..) if self.settings.cover_flow => {
                self.play_from_page(self.flow.selected());
            }
            Page::Library(..) => {
                if let Some(index) = self.grid.selected {
                    self.play_from_page(index);
                }
            }
            Page::Home => {
                if let Some((row, column)) = self.home.selected {
                    self.play_from_shelf(row, column);
                }
            }
            _ => {}
        }
    }

    // ---- changes to single videos ----

    /// Updates a video on the lists without reading them again.
    pub fn edit_shown(&mut self, id: i64, change: impl Fn(&mut Video)) {
        let shelves = self
            .home
            .shelves
            .iter_mut()
            .flat_map(|s| s.row.videos.iter_mut());
        let all = self.grid.videos.iter_mut().chain(shelves);
        all.filter(|v| v.id == id).for_each(change);
    }

    /// Shows a new thumbnail everywhere.
    pub fn thumbnail_changed(&mut self, id: i64) {
        self.thumbs.changed(id);
        let covers = self.grid.videos.iter().enumerate();
        for (index, _) in covers.filter(|(_, v)| v.id == id) {
            self.flow.forget(index);
        }
        self.show_all_cards();
        self.main.window().request_redraw();
    }

    pub fn show_all_cards(&mut self) {
        self.show_cards();
        self.show_shelves();
    }
}

/// The letter a name is listed under. `#` is for digits and signs. Windows sorts É with E.
fn letter(name: &str) -> char {
    let first = name.chars().next().unwrap_or('#');
    match first.to_uppercase().next().unwrap_or(first) {
        'À'..='Å' => 'A',
        'Ç' => 'C',
        'È'..='Ë' => 'E',
        'Ì'..='Ï' => 'I',
        'Ñ' => 'N',
        'Ò'..='Ö' | 'Ø' => 'O',
        'Ù'..='Ü' => 'U',
        'Ý' => 'Y',
        c if c.is_alphabetic() => c,
        _ => '#',
    }
}

/// Each first letter in a sorted list, where it starts, and how many names it has.
fn initials<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(char, usize, usize)> {
    let mut found: Vec<(char, usize, usize)> = Vec::new();
    for (n, name) in names.enumerate() {
        let letter = letter(name);
        match found.last_mut() {
            Some((last, _, count)) if letter == *last => *count += 1,
            _ => found.push((letter, n, 1)),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn a_sorted_list_has_one_place_per_letter() {
        let names = [
            "(1)", "2", "apple", "Árbol", "Axe", "boat", "Éclair", "edit", "я",
        ];
        assert_eq!(
            initials(names.into_iter()),
            [
                ('#', 0, 2),
                ('A', 2, 3),
                ('B', 5, 1),
                ('E', 6, 2),
                ('Я', 8, 1)
            ]
        );
    }
}
