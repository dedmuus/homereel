//! The app: one `App` on the interface thread, and everything that happens to it.

mod browse;
mod drops;
mod floating;
mod flow;
mod menus;
mod mirrors;
mod playback;
mod popout;
mod shortcuts;
mod thumbs;
mod trimming;
mod updating;
mod wiring;
mod wrapped;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use homereel::error::{AppError, Result};
use homereel::library::drives::WindowsDrives;
use homereel::library::scanner::{Kind, holds};
use homereel::library::videos::{Source, State};
use homereel::library::{Library, LibraryEvent, Overview, home};
use homereel::media::{MediaJobs, Prepare, Prepared};
use homereel::paths::{AppPaths, find_ffmpeg};
use homereel::platform::{self, hotkeys, opening};
use homereel::player::queue::QueueItem;
use homereel::settings::Settings;
use slint::wgpu_30::WGPUConfiguration;
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{
    ComponentHandle, GraphicsAPI, Model, RenderingState, SharedString, Timer, TimerMode, VecModel,
};

use crate::ui::{
    DialogKind, FolderSetting, Hub, MainWindow, Popup, RowSetting, SideItem, Theme, View,
};
use drops::Target;
pub use wiring::wire;

const HISTORY: usize = 50;
const NOTICE_TIME: Duration = Duration::from_secs(4);
/// In fullscreen, the pointer hides after this long without movement. While playing, the
/// controls do too.
const IDLE_HIDE: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(200);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Set while a small control window is being made.
    pub static FLOATING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` on the app. If the app is busy, because Windows called back during one of our own
/// calls, `f` runs right after.
pub fn with(f: impl FnOnce(&mut App) + 'static) {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(app) = app.as_mut() {
                f(app);
            }
        }
        Err(_) => Timer::single_shot(Duration::ZERO, move || with(f)),
    });
}

/// For callbacks that need an answer at once. `None` while the app is busy.
fn try_now<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Runs `f` on the interface thread, from any thread.
pub fn send(f: impl FnOnce(&mut App) + Send + 'static) {
    // This only fails when the app is closing.
    let _ = slint::invoke_from_event_loop(move || with(f));
}

/// What happens when a dialog is accepted.
type Answer = Box<dyn FnOnce(&mut App)>;

#[derive(Clone, PartialEq)]
pub enum Page {
    Home,
    Library(Source, Option<Kind>),
    Player,
    Settings,
}

pub struct Place {
    pub page: Page,
    pub search: String,
    pub scroll: f32,
}

impl Place {
    fn new(page: Page) -> Self {
        Self {
            page,
            search: String::new(),
            scroll: 0.0,
        }
    }
}

pub struct App {
    pub main: MainWindow,
    pub paths: AppPaths,
    pub library: Library,
    pub jobs: MediaJobs,
    pub settings: Settings,
    pub settings_changed: bool,
    pub overview: Overview,
    pub thumbs: thumbs::Thumbs,
    pub grid: browse::Grid,
    pub home: browse::Home,
    pub flow: flow::Flow,
    pub player: playback::Player,
    pub trimming: trimming::Trimming,
    pub updating: updating::Updating,
    /// An update is in place, so the app opens again after it closes.
    pub restart: bool,
    pub floating: floating::Floating,
    drops: drops::Drops,
    /// The player's own window, while it has one. The player's page is not open then.
    pop: Option<popout::Popout>,
    mirrors: mirrors::Mirrors,
    /// The owner last clicked or typed there.
    used_pop: bool,
    /// The open question is there.
    dialog_pop: bool,
    pub wrapped: wrapped::State,
    pub place: Place,
    history: Vec<Place>,
    /// The pages left with Back, for going forward again. Opening another page clears them.
    future: Vec<Place>,
    pub queue_open: bool,
    /// Nothing plays, and the queue still holds what the owner added.
    queue_waiting: bool,
    pub fullscreen: bool,
    pub animations: bool,
    menu: menus::Actions,
    answer: Option<Answer>,
    notice_until: Option<Instant>,
    pointer_at: Instant,
    pointer_hidden: bool,
    /// Files found by the scan that is running.
    scanning: Option<usize>,
    preparing: browse::Loading,
    outputs_asked: bool,
    side: Rc<VecModel<SideItem>>,
    folder_rows: Rc<VecModel<FolderSetting>>,
    home_rows: Rc<VecModel<RowSetting>>,
}

/// Replaces a list only when it differs, so it does not flicker or lose its place.
fn replace<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    if !model.iter().eq(items.iter().cloned()) {
        model.set_vec(items);
    }
}

/// A length in milliseconds as "4:05" or "1:02:03".
pub fn clock(ms: i64) -> String {
    let all = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn name_of(file: &Path) -> String {
    let name = file.file_name().unwrap_or(file.as_os_str());
    name.to_string_lossy().into_owned()
}

fn window_error(e: impl std::fmt::Display) -> AppError {
    AppError::Window(e.to_string())
}

/// For test runs: `HOMEREEL_AT=-1700,150` opens the windows there and leaves the keyboard with the
/// program in use.
fn test_place() -> Option<PhysicalPosition<i32>> {
    let place = std::env::var("HOMEREEL_AT").ok()?;
    let (x, y) = place.split_once(',')?;
    Some(PhysicalPosition::new(x.parse().ok()?, y.parse().ok()?))
}

fn choose_backend(graphics: JoinHandle<WGPUConfiguration>) -> Result<()> {
    let graphics = graphics
        .join()
        .map_err(|_| window_error("graphics could not start"))?;
    let place = test_place();
    slint::BackendSelector::new()
        .require_wgpu_30(graphics)
        .with_winit_window_attributes_hook(move |attributes| {
            let mut attributes = attributes.with_corner_preference(CornerPreference::Round);
            if let Some(place) = place {
                attributes = attributes.with_position(place).with_active(false);
            }
            if FLOATING.get() {
                attributes.with_active(false).with_skip_taskbar(true)
            } else {
                attributes.with_undecorated_shadow(true)
            }
        })
        .select()
        .map_err(window_error)
}

/// True if the app should open again.
pub fn run(
    paths: AppPaths,
    started: Instant,
    graphics: JoinHandle<WGPUConfiguration>,
) -> Result<bool> {
    choose_backend(graphics)?;
    log::info!("graphics ready in {:?}", started.elapsed());
    let main = MainWindow::new().map_err(window_error)?;
    let library = Library::start(paths.clone(), Arc::new(WindowsDrives), |event| {
        send(move |a| a.library_event(event));
    })?;
    let (read, settings) = mpsc::channel();
    library.run(move |store| {
        let _ = read.send(store.settings().and_then(|settings| {
            let (items, played) = &settings.queue;
            let mut queue = (Vec::new(), 0);
            for (n, item) in items.iter().enumerate() {
                let entry = match item {
                    QueueItem::Library(id) => store.video(*id)?.as_ref().map(playback::entry),
                    QueueItem::File(file) => Some(playback::file_entry(file.clone())),
                };
                // A video may have left the library since.
                if let Some(entry) = entry {
                    queue.0.push(entry);
                    queue.1 += (n < *played) as usize;
                }
            }
            Ok((settings, queue))
        }));
        Ok(())
    });
    let (settings, (queue, played)) = settings
        .recv()
        .map_err(|e| AppError::Database(e.to_string()))??;
    let jobs = MediaJobs::start(paths.clone(), find_ffmpeg(&settings.ffmpeg_dir), |done| {
        send(move |a| a.job_done(done));
    });
    let thumbs = thumbs::Thumbs::new(paths.clone(), |video, version, pixels| {
        send(move |a| {
            a.thumbs.add(video, version, pixels);
            a.show_all_cards();
        });
    });
    let weak = main.as_weak();
    let flow = flow::Flow::new(move || {
        let _ = weak.upgrade_in_event_loop(|w| w.window().request_redraw());
    });
    let animations = platform::animations_on();
    if !animations {
        main.global::<Theme>().set_quick(0);
    }
    wire(&main.global::<Hub>());
    watch_window(main.window(), false);
    watch_drawing(&main, started)?;

    let mut app = App {
        main: main.clone_strong(),
        paths,
        library,
        jobs,
        settings,
        settings_changed: false,
        overview: Overview::default(),
        thumbs,
        grid: browse::Grid::default(),
        home: browse::Home::default(),
        flow,
        player: playback::Player::new(),
        trimming: trimming::Trimming::default(),
        updating: updating::Updating::default(),
        restart: false,
        floating: floating::Floating::new(),
        drops: drops::Drops::default(),
        pop: None,
        mirrors: mirrors::Mirrors::default(),
        used_pop: false,
        dialog_pop: false,
        wrapped: wrapped::State::new(),
        place: Place::new(Page::Home),
        history: Vec::new(),
        future: Vec::new(),
        queue_open: false,
        queue_waiting: false,
        fullscreen: false,
        animations,
        menu: menus::Actions::default(),
        answer: None,
        notice_until: None,
        pointer_at: Instant::now(),
        pointer_hidden: false,
        scanning: None,
        preparing: browse::Loading::default(),
        outputs_asked: false,
        side: Rc::default(),
        folder_rows: Rc::default(),
        home_rows: Rc::default(),
    };
    app.player.queue.restore(queue, played);
    app.set_up();
    APP.set(Some(app));

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, TICK, || with(App::tick));
    if let Err(e) = hotkeys::on_unpin_shortcut(|| send(App::unpin_all)) {
        with(move |a| a.notice(e));
    }
    with(|a| {
        a.library.refresh();
        a.start_player();
        a.take_opened();
    });
    main.show().map_err(window_error)?;
    log::info!("interface made in {:?}", started.elapsed());
    let result = slint::run_event_loop().map_err(window_error);
    timer.stop();
    // Dropped here, while the windows and GStreamer can still be closed properly.
    let restart = APP.take().is_some_and(|app| app.restart);
    result.map(|()| restart)
}

/// Takes the newest page, passing over the player if nothing is open in it any more.
fn last_place(places: &mut Vec<Place>, open: bool) -> Option<Place> {
    loop {
        let place = places.pop()?;
        if open || place.page != Page::Player {
            return Some(place);
        }
    }
}

/// The main window, or the player's own.
fn watch_window(window: &slint::Window, pop: bool) {
    let mut pointer = (i32::MIN, i32::MIN);
    let mut files = drops::watch(if pop { Target::Pop } else { Target::Main });
    window.on_winit_window_event(move |_, event| {
        let used = match event {
            WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
            WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
            WindowEvent::MouseWheel { .. } | WindowEvent::DroppedFile(_) => true,
            _ => false,
        };
        if used {
            with(move |a| a.use_window(pop));
        }
        match event {
            WindowEvent::CloseRequested => {
                with(if pop { App::dismiss_pop } else { App::exit });
                return EventResult::PreventDefault;
            }
            WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => with(move |a| a.window_changed(pop)),
            WindowEvent::CursorMoved { position, .. } => {
                let now = (position.x as i32, position.y as i32);
                // Windows also reports a move when only the content under the pointer changes.
                if now != std::mem::replace(&mut pointer, now) {
                    with(move |a| {
                        if a.pop.is_some() == pop {
                            a.pointer_moved();
                        }
                    });
                }
            }
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Back | MouseButton::Forward),
                ..
            } => {
                if *state == ElementState::Pressed && !pop {
                    let forward = *button == MouseButton::Forward;
                    with(move |a| a.side_button(forward));
                }
                return EventResult::PreventDefault;
            }
            _ => files(event),
        }
        EventResult::Propagate
    });
}

/// For the other windows that show the video. It is drawn just before they are.
fn watch_video_drawing(window: &slint::Window) -> Result<()> {
    let draw = |state, api: &GraphicsAPI<'_>| {
        if let (RenderingState::BeforeRendering, GraphicsAPI::WGPU30 { device, queue, .. }) =
            (state, api)
        {
            try_now(|a| a.draw_video(device, queue));
        }
    };
    window.set_rendering_notifier(draw).map_err(window_error)
}

/// The video and Cover Flow are drawn just before the window is.
fn watch_drawing(main: &MainWindow, started: Instant) -> Result<()> {
    let weak = main.as_weak();
    let (mut again, mut logged) = (false, false);
    main.window()
        .set_rendering_notifier(move |state, api| match state {
            RenderingState::BeforeRendering => {
                if let GraphicsAPI::WGPU30 { device, queue, .. } = api {
                    again = try_now(|a| {
                        a.draw_video(device, queue);
                        a.draw_covers(device, queue)
                    })
                    .unwrap_or(false);
                }
            }
            RenderingState::AfterRendering => {
                if again && let Some(main) = weak.upgrade() {
                    main.window().request_redraw();
                }
                if !logged && try_now(|a| a.home.loaded) == Some(true) {
                    logged = true;
                    log::info!("homepage shown in {:?}", started.elapsed());
                }
            }
            _ => {}
        })
        .map_err(window_error)
}

impl App {
    fn set_up(&mut self) {
        self.wire_browse();
        let hub = self.main.global::<Hub>();
        hub.set_side(self.side.clone().into());
        hub.set_folders(self.folder_rows.clone().into());
        hub.set_row_settings(self.home_rows.clone().into());
        hub.set_sidebar_visible(self.settings.sidebar_visible);
        self.sync_volume();
        let left_out = self.settings.random_left_out.clone();
        self.player.queue.set_left_out(left_out);
        self.sync_queue();
        self.settings_changed = false;
        self.show_ffmpeg();
        self.show_page();
        self.set_up_updates();
        self.show_opening();
    }

    // ---- pages ----

    pub fn go(&mut self, page: Page) {
        if self.place.page == page {
            return;
        }
        if self.place.page == Page::Player {
            self.leave_player();
        }
        self.future.clear();
        let left = self.leave_for(Place::new(page));
        self.history.push(left);
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        self.show_page();
    }

    /// Changes the page, and returns the old one with its scroll position.
    fn leave_for(&mut self, place: Place) -> Place {
        if matches!(self.place.page, Page::Library(..)) {
            self.place.scroll = -self.main.global::<Hub>().get_grid_scroll();
        }
        std::mem::replace(&mut self.place, place)
    }

    pub fn back(&mut self) {
        let open = self.player_page_open();
        let found = last_place(&mut self.history, open);
        let in_player = self.place.page == Page::Player;
        let Some(place) = found.or_else(|| in_player.then(|| Place::new(Page::Home))) else {
            return;
        };
        if in_player {
            self.leave_player();
        }
        let left = self.leave_for(place);
        self.future.push(left);
        self.show_page();
    }

    /// Whether going back or forward may stop at the player.
    fn player_page_open(&self) -> bool {
        self.player.media.is_some() && self.pop.is_none()
    }

    pub fn forward(&mut self) {
        let open = self.player_page_open();
        let Some(place) = last_place(&mut self.future, open) else {
            return;
        };
        if self.place.page == Page::Player {
            self.leave_player();
        }
        let left = self.leave_for(place);
        self.history.push(left);
        self.show_page();
    }

    /// The side buttons of the mouse, as in a browser. An open menu is only closed.
    fn side_button(&mut self, forward: bool) {
        let hub = self.main.global::<Hub>();
        if hub.get_dialog() != DialogKind::None || hub.get_wrapped_card() {
            return;
        }
        if hub.get_wrapped_open() {
            self.step_wrapped(if forward { 1 } else { -1 });
        } else if hub.get_popup() != Popup::None {
            self.close_popup();
        } else if forward {
            self.forward();
        } else {
            self.back();
        }
    }

    /// Media keeps playing in the small bar.
    fn leave_player(&mut self) {
        self.set_fullscreen(false);
        self.set_pinned(false);
        self.set_opacity(100);
    }

    /// Forgets pages for something that no longer exists.
    fn drop_pages(&mut self, gone: impl Fn(&Page) -> bool) {
        self.history.retain(|p| !gone(&p.page));
        self.future.retain(|p| !gone(&p.page));
        if gone(&self.place.page) {
            self.place = Place::new(Page::Home);
            self.show_page();
        }
    }

    fn show_page(&mut self) {
        let hub = self.main.global::<Hub>();
        hub.set_view(match self.place.page {
            Page::Home => View::Home,
            Page::Library(..) => View::Library,
            Page::Player => View::Player,
            Page::Settings => View::Settings,
        });
        self.close_wrapped();
        let hub = self.main.global::<Hub>();
        let open = self.player_page_open();
        hub.set_can_go_back(self.history.iter().any(|p| open || p.page != Page::Player));
        let source = match &self.place.page {
            Page::Library(source, _) => Some(source),
            _ => None,
        };
        hub.set_is_folder(matches!(source, Some(Source::Folder(..))));
        hub.set_is_playlist(matches!(source, Some(Source::Playlist(_))));
        hub.set_search(self.place.search.as_str().into());
        hub.set_grouped(self.settings.grouped);
        hub.set_wheel(self.settings.wheel);
        hub.set_cover_flow(self.settings.cover_flow);
        hub.set_sort_name(menus::sort_name(self.settings.sort).into());
        if source.is_some() {
            hub.set_grid_scroll(-self.place.scroll);
            self.grid.view.top = self.place.scroll;
        }
        hub.set_drop_visible(false);
        self.update_page_title();
        self.update_title();
        self.update_side();
        self.close_popup();
        self.focus_keys();
        if self.pop.is_none() {
            self.pointer_moved();
        }
        if self.place.page != Page::Player {
            self.reload();
        }
        if self.place.page == Page::Home {
            self.check_wrapped();
        }
    }

    fn page_title(&self) -> String {
        let Page::Library(source, kind) = &self.place.page else {
            return String::new();
        };
        match source {
            Source::All => match kind {
                Some(Kind::Image) => "Images".into(),
                Some(Kind::Gif) => "GIFs".into(),
                _ => "All Videos".into(),
            },
            Source::Folder(drive, path) => {
                let mut folders = self.overview.folders.iter();
                let selected =
                    folders.find(|f| f.drive == *drive && f.path.eq_ignore_ascii_case(path));
                let last = path.rsplit('\\').next().unwrap_or_default();
                selected.map_or_else(|| last.to_string(), |f| f.title.clone())
            }
            Source::Playlist(id) => {
                let mut playlists = self.overview.playlists.iter();
                let found = playlists.find(|p| p.id == *id);
                found.map(|p| p.name.clone()).unwrap_or_default()
            }
        }
    }

    fn update_page_title(&self) {
        let hub = self.main.global::<Hub>();
        hub.set_page_title(self.page_title().into());
    }

    /// The window's title.
    pub fn update_title(&self) {
        let media = self.player.media.as_ref();
        let media = media.filter(|_| self.place.page == Page::Player);
        let title = media.map_or("Homereel", |m| &m.name);
        self.main.global::<Hub>().set_title(title.into());
    }

    pub fn update_side(&self) {
        let page = &self.place.page;
        let item = |kind, id: i64, title: &str, dim, selected| SideItem {
            kind,
            id: id as i32,
            title: title.into(),
            dim,
            selected,
        };
        let all = |k: Kind| matches!(page, Page::Library(Source::All, Some(kind)) if *kind == k);
        let mut items = vec![
            item(0, 0, "Home", false, *page == Page::Home),
            item(1, 0, "All Videos", false, all(Kind::Video)),
            item(2, 0, "Images", false, all(Kind::Image)),
            item(3, 0, "GIFs", false, all(Kind::Gif)),
        ];
        if self.queue_waiting {
            items.push(item(7, 0, "Your queue", false, false));
        }
        if let Some(year) = self.wrapped.sidebar {
            items.push(item(6, 0, &format!("{year} Wrapped"), false, false));
        }
        items.push(item(9, 0, "Folders", false, false));
        // A subfolder's page selects the selected folder it is in.
        let chosen = match page {
            Page::Library(Source::Folder(drive, path), _) => self
                .overview
                .folders
                .iter()
                .filter(|f| {
                    f.drive == *drive && (f.path.eq_ignore_ascii_case(path) || holds(&f.path, path))
                })
                .max_by_key(|f| f.path.len())
                .map(|f| f.id),
            _ => None,
        };
        items.extend(self.overview.folders.iter().map(|f| {
            let dim = f.state != State::Available;
            item(4, f.id, &f.title, dim, chosen == Some(f.id))
        }));
        items.push(item(9, 1, "Playlists", false, false));
        items.extend(self.overview.playlists.iter().map(|p| {
            let selected = matches!(page, Page::Library(Source::Playlist(id), _) if *id == p.id);
            item(5, p.id, &p.name, false, selected)
        }));
        replace(&self.side, items);
    }

    pub fn side_open(&mut self, kind: i32, id: i64) {
        let all = |kind| Page::Library(Source::All, Some(kind));
        let page = match kind {
            0 => Page::Home,
            1 => all(Kind::Video),
            2 => all(Kind::Image),
            3 => all(Kind::Gif),
            4 => match self.overview.folders.iter().find(|f| f.id == id) {
                Some(f) => {
                    let source = Source::Folder(f.drive, f.path.clone());
                    Page::Library(source, Some(Kind::Video))
                }
                None => return,
            },
            5 => Page::Library(Source::Playlist(id), None),
            6 => return self.open_wrapped(),
            7 => return self.resume_queue(),
            _ => return,
        };
        self.go(page);
    }

    pub fn reload_overview(&mut self) {
        self.library.run(|store| {
            let overview = store.overview()?;
            send(move |a| a.show_overview(overview));
            Ok(())
        });
    }

    fn show_overview(&mut self, overview: Overview) {
        self.overview = overview;
        let folders = self.overview.folders.iter().map(|f| FolderSetting {
            id: f.id as i32,
            title: f.title.as_str().into(),
            path: f.shown.as_str().into(),
            note: match f.state {
                State::Available => "",
                State::Offline => "drive not connected",
                State::Missing => "not found",
            }
            .into(),
        });
        replace(&self.folder_rows, folders.collect());
        let rows = self.overview.rows.iter().map(|r| RowSetting {
            id: r.id as i32,
            title: r.title.as_str().into(),
            hidden: r.hidden,
            removable: matches!(r.kind, home::RowKind::Folder(..)),
        });
        replace(&self.home_rows, rows.collect());
        self.main
            .global::<Hub>()
            .set_has_folders(!self.overview.folders.is_empty());
        self.update_page_title();
        self.update_side();
    }

    // ---- the library page's choices ----

    /// Shows the grid from its top, after the search, order, tab, or grouping changed.
    fn show_from_top(&mut self) {
        self.place.scroll = 0.0;
        self.reload_grid();
    }

    pub fn set_search(&mut self, search: &str) {
        if matches!(self.place.page, Page::Library(..)) && self.place.search != search {
            self.place.search = search.into();
            self.show_from_top();
        }
    }

    pub fn set_kind(&mut self, index: i32) {
        let Some(kind) = Kind::ALL.get(index.max(0) as usize).copied() else {
            return;
        };
        let Page::Library(_, current) = &mut self.place.page else {
            return;
        };
        *current = Some(kind);
        self.update_page_title();
        self.update_side();
        self.show_from_top();
    }

    pub fn toggle_grouped(&mut self) {
        self.settings.grouped = !self.settings.grouped;
        self.settings_changed = true;
        let hub = self.main.global::<Hub>();
        hub.set_grouped(self.settings.grouped);
        self.show_from_top();
    }

    /// A wheel at the side of long pages, or the A to Z bar.
    pub fn set_wheel(&mut self, on: bool) {
        self.settings.wheel = on;
        self.settings_changed = true;
        self.main.global::<Hub>().set_wheel(on);
    }

    pub fn set_cover_flow(&mut self, on: bool) {
        self.settings.cover_flow = on;
        self.settings_changed = true;
        self.main.global::<Hub>().set_cover_flow(on);
        self.show_cards();
        self.main.window().request_redraw();
    }

    pub fn toggle_sidebar(&mut self) {
        self.settings.sidebar_visible = !self.settings.sidebar_visible;
        self.settings_changed = true;
        let hub = self.main.global::<Hub>();
        hub.set_sidebar_visible(self.settings.sidebar_visible);
    }

    // ---- folders ----

    pub fn add_folder(&mut self) {
        let dialog = self.dialog().set_title("Add a folder");
        self.pick(
            move || dialog.pick_folder(),
            |a, folder| a.offer_folder(folder),
        );
    }

    pub fn offer_folder(&mut self, folder: PathBuf) {
        let text = format!(
            "{}\n\nIts videos, images, and GIFs will be shown. Your files are not changed.",
            folder.display()
        );
        let toggle = ("Show on homepage", true);
        self.ask_toggle("Add this folder?", &text, "Add", toggle, move |a, on| {
            a.library.run(move |store| {
                let (drive, path) = store.add_folder(&folder)?;
                if on {
                    store.add_folder_row(drive, &path)?;
                }
                send(|a| {
                    a.library.refresh();
                    a.reload();
                });
                Ok(())
            });
        });
    }

    pub fn remove_folder(&mut self, id: i64) {
        let Some(folder) = self.overview.folders.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        self.library.run(move |store| {
            let lost = store.folder_loss(id)?;
            send(move |a| {
                let text = format!(
                    "Videos that will be hidden: {lost}. No files are deleted, and adding the \
                     folder again brings back their positions and playlists."
                );
                let title = format!("Remove {}?", folder.title);
                a.ask(&title, &text, "Remove", move |a, _| {
                    a.library.change(move |store| store.remove_folder(id));
                    a.drop_pages(|page| {
                        matches!(page, Page::Library(Source::Folder(drive, path), _)
                            if *drive == folder.drive
                                && (folder.path.eq_ignore_ascii_case(path)
                                    || holds(&folder.path, path)))
                    });
                });
            });
            Ok(())
        });
    }

    pub fn show_folder_row(&mut self, id: i64) {
        let Some(folder) = self.overview.folders.iter().find(|f| f.id == id) else {
            return;
        };
        let (drive, path) = (folder.drive, folder.path.clone());
        self.add_to_homepage(drive, path);
    }

    fn add_to_homepage(&mut self, drive: i64, path: String) {
        self.library
            .change(move |store| store.add_folder_row(drive, &path));
        self.notice("Shown on the homepage");
    }

    // ---- FFmpeg ----

    fn show_ffmpeg(&self) {
        let found = self.jobs.ffmpeg();
        let hub = self.main.global::<Hub>();
        hub.set_ffmpeg_found(found.is_ok());
        hub.set_ffmpeg_note(match found {
            Ok(f) => f.ffmpeg.display().to_string().into(),
            Err(_) => "Choose the folder that holds ffmpeg.exe and ffprobe.exe.".into(),
        });
    }

    pub fn choose_ffmpeg(&mut self) {
        let dialog = self.dialog().set_title("Choose the FFmpeg folder");
        self.pick(
            move || dialog.pick_folder(),
            |a, folder| {
                let chosen = folder.to_string_lossy().into_owned();
                // The search also looks in PATH, which would hide a wrong choice.
                let found = find_ffmpeg(&chosen).filter(|f| f.ffmpeg.starts_with(&folder));
                let Some(found) = found else {
                    return a.notice("ffmpeg.exe and ffprobe.exe are not in that folder");
                };
                a.settings.ffmpeg_dir = chosen;
                a.settings_changed = true;
                a.jobs.set_ffmpeg(Some(found));
                a.show_ffmpeg();
                a.prepare_videos();
            },
        );
    }

    // ---- opening videos from Windows ----

    fn show_opening(&self) {
        let on =
            std::env::current_exe().is_ok_and(|app| opening::is_registered(opening::BASE, &app));
        self.main.global::<Hub>().set_opens_videos(on);
    }

    /// Puts the app in Windows' list, and opens the page where the owner makes it the default.
    pub fn set_up_opening(&mut self) {
        let app = std::env::current_exe().map_err(AppError::from);
        if let Err(e) = app.and_then(|app| opening::register(opening::BASE, &app)) {
            return self.notice(e);
        }
        self.show_opening();
        // It would open on the main monitor.
        if test_place().is_none() {
            opening::show_windows_settings();
        }
    }

    pub fn stop_opening(&mut self) {
        match opening::unregister(opening::BASE) {
            Ok(()) => self.notice("Removed from Windows' list of video players"),
            Err(e) => self.notice(e),
        }
        self.show_opening();
    }

    // ---- thumbnails and details ----

    /// Gives the job list every video that still needs details or a thumbnail.
    pub fn prepare_videos(&mut self) {
        if !self.preparing.start() {
            return;
        }
        self.library.run(|store| {
            let videos = store.unprepared();
            send(move |a| {
                if a.preparing.done() {
                    a.prepare_videos();
                }
                match videos {
                    Ok(videos) => {
                        let jobs = videos.into_iter().filter_map(|v| {
                            Some(Prepare {
                                video: v.id,
                                file: v.file?,
                                duration: v.duration,
                                thumbnails: !v.custom_image,
                            })
                        });
                        a.jobs.set_waiting(jobs.collect());
                    }
                    Err(e) => a.notice(e),
                }
            });
            Ok(())
        });
    }

    fn job_done(&mut self, done: Prepared) {
        let Prepared {
            video,
            details,
            result,
        } = done;
        let failed = !matches!(
            result,
            Ok(()) | Err(AppError::FfmpegMissing | AppError::Cancelled)
        );
        self.library.run(move |store| {
            if let Some(details) = &details {
                store.save_details(video, details)?;
            }
            if failed {
                store.thumbnail_failed(video)?;
            }
            send(move |a| {
                if let Some(details) = details {
                    a.edit_shown(video, |v| {
                        v.duration = Some(details.duration.unwrap_or(0));
                        (v.width, v.height) = (details.width, details.height);
                        v.video_codec.clone_from(&details.video_codec);
                        v.audio_codec.clone_from(&details.audio_codec);
                    });
                }
                a.thumbnail_changed(video);
            });
            Ok(())
        });
    }

    fn library_event(&mut self, event: LibraryEvent) {
        match event {
            LibraryEvent::VideosChanged => {
                self.reload();
                self.prepare_videos();
            }
            LibraryEvent::DrivesChanged => {
                self.reload();
                self.prepare_videos();
                self.refresh_queue();
            }
            LibraryEvent::ScanProgress(count) => self.scanning = Some(count),
            LibraryEvent::ScanDone => {
                self.scanning = None;
                self.refresh_queue();
            }
            LibraryEvent::Removed(videos) => {
                for video in videos {
                    self.jobs.cancel(video);
                    self.paths.remove_images(video);
                    self.thumbs.changed(video);
                }
            }
            LibraryEvent::Error(e) => self.notice(e),
        }
    }

    // ---- files and dialogs ----

    /// A system file window with the window in use as its owner.
    pub fn dialog(&self) -> rfd::FileDialog {
        let owned = self
            .used()
            .with_winit_window(|w| rfd::FileDialog::new().set_parent(w));
        owned.unwrap_or_default()
    }

    /// Shows a system file window on its own thread, then gives the choice to `then`.
    pub fn pick<T: Send + 'static>(
        &self,
        open: impl FnOnce() -> Option<T> + Send + 'static,
        then: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        std::thread::spawn(move || {
            if let Some(chosen) = open() {
                send(move |a| then(a, chosen));
            }
        });
    }

    pub fn open_files(&mut self, add: bool) {
        let dialog = self.dialog().set_title("Open files");
        self.pick(
            move || dialog.pick_files(),
            move |a, files| a.use_files(files, add),
        );
    }

    fn open_dialog(&mut self, kind: DialogKind, title: &str, text: &str, ok: &str) {
        self.close_wrapped();
        self.close_popup();
        self.hubs(|h| h.set_dialog(DialogKind::None));
        self.dialog_pop = self.in_pop();
        let hub = self.dialog_hub();
        hub.set_dialog_title(title.into());
        hub.set_dialog_text(text.into());
        hub.set_dialog_ok(ok.into());
        hub.set_dialog_toggle(SharedString::new());
        hub.set_dialog_lines(Default::default());
        hub.set_dialog(kind);
        self.answer = None;
    }

    pub fn ask(
        &mut self,
        title: &str,
        text: &str,
        ok: &str,
        then: impl FnOnce(&mut App, bool) + 'static,
    ) {
        self.ask_toggle(title, text, ok, ("", false), then);
    }

    /// A question with a switch. `then` is told whether it was on.
    pub fn ask_toggle(
        &mut self,
        title: &str,
        text: &str,
        ok: &str,
        (label, on): (&str, bool),
        then: impl FnOnce(&mut App, bool) + 'static,
    ) {
        self.open_dialog(DialogKind::Confirm, title, text, ok);
        let hub = self.dialog_hub();
        hub.set_dialog_toggle(label.into());
        hub.set_dialog_toggled(on);
        self.answer = Some(Box::new(move |a| {
            let on = a.dialog_hub().get_dialog_toggled();
            then(a, on);
        }));
        self.focus_keys();
    }

    pub fn ask_name(
        &mut self,
        title: &str,
        initial: &str,
        ok: &str,
        then: impl FnOnce(&mut App, String) + 'static,
    ) {
        self.used_hub().set_dialog_input(initial.into());
        // The text box takes the keyboard by itself.
        self.open_dialog(DialogKind::Name, title, "", ok);
        self.answer = Some(Box::new(move |a| {
            let name = a.dialog_hub().get_dialog_input();
            if !name.trim().is_empty() {
                then(a, name.trim().to_string());
            }
        }));
    }

    pub fn show_info(&mut self, title: &str, lines: Vec<(&str, String)>) {
        self.open_dialog(DialogKind::Info, title, "", "Close");
        let lines = lines.into_iter().map(|(label, value)| crate::ui::InfoLine {
            label: label.into(),
            value: value.into(),
        });
        let lines = Rc::new(VecModel::from_iter(lines));
        self.dialog_hub().set_dialog_lines(lines.into());
        self.focus_keys();
    }

    pub fn dialog_done(&mut self, accept: bool) {
        let answer = self.answer.take();
        self.hubs(|h| h.set_dialog(DialogKind::None));
        self.focus_keys();
        if accept && let Some(answer) = answer {
            answer(self);
        }
    }

    /// Makes typing go to the shortcuts again.
    pub fn focus_keys(&self) {
        let hub = self.used_hub();
        hub.set_focus_tick(hub.get_focus_tick().wrapping_add(1));
    }

    // ---- window ----

    pub fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        self.floating.since = Instant::now();
        self.close_popup();
        // First, because Windows asks for the size of the picture during the change.
        if let Some(overlay) = self.overlay() {
            overlay.set_fullscreen(on);
        }
        self.screen().set_fullscreen(on);
        self.player_hubs(|h| h.set_fullscreen(on));
        self.pointer_moved();
        self.place_windows();
    }

    pub fn toggle_fullscreen(&mut self) {
        if self.place.page == Page::Player || self.in_pop() {
            self.set_fullscreen(!self.fullscreen);
        }
    }

    fn window_changed(&mut self, pop: bool) {
        if !pop {
            let maximized = self.main.window().is_maximized();
            self.main.global::<Hub>().set_maximized(maximized);
        } else if self.pop.is_some() {
            let maximized = self.screen().is_maximized();
            self.screen_hub().set_maximized(maximized);
            self.note_pop_place();
        }
        self.place_windows();
    }

    pub fn pointer_moved(&mut self) {
        self.pointer_at = Instant::now();
        self.hide_pointer(false);
        let visible = !self.only_pill();
        self.screen_hub().set_bars_visible(visible);
    }

    /// Slint changes the pointer only when the mouse does something, and a still one does not.
    fn hide_pointer(&mut self, hide: bool) {
        if std::mem::replace(&mut self.pointer_hidden, hide) != hide {
            let window = self.screen();
            window.with_winit_window(|w| w.set_cursor_visible(!hide));
        }
    }

    pub fn toggle_queue(&mut self) {
        self.queue_open = !self.queue_open;
        let open = self.queue_open;
        self.hubs(|h| h.set_queue_open(open));
        self.sync_queue();
        self.place_windows();
    }

    pub fn come_forward(&mut self) {
        let window = self.main.window();
        window.set_minimized(false);
        if test_place().is_none() {
            window.with_winit_window(|w| w.focus_window());
        }
    }

    /// Shows a short message.
    pub fn notice(&mut self, text: impl ToString) {
        // A message in the other window goes at once.
        self.hubs(|h| h.set_notice_shown(false));
        let hub = self.used_hub();
        hub.set_notice(text.to_string().into());
        hub.set_notice_shown(true);
        self.notice_until = Some(Instant::now() + NOTICE_TIME);
    }

    /// Called five times a second.
    fn tick(&mut self) {
        self.player_tick();
        self.tick_wrapped();
        self.tick_mirrors();
        self.run_home();
        if self
            .notice_until
            .is_some_and(|until| Instant::now() > until)
        {
            self.notice_until = None;
            self.hubs(|h| h.set_notice_shown(false));
        }
        let hub = self.screen_hub();
        let still = self.fullscreen
            && hub.get_popup() == Popup::None
            && hub.get_dialog() == DialogKind::None
            && self.pointer_at.elapsed() > IDLE_HIDE;
        hub.set_bars_visible(!(still && self.player.playing || self.only_pill()));
        // When pinned, the pointer belongs to the app below.
        self.hide_pointer(still && !self.floating.pinned);
        if self.fullscreen
            && let Some(overlay) = self.overlay()
        {
            overlay.cover_screen();
        }
        let hub = self.main.global::<Hub>();
        let left = self.jobs.remaining();
        hub.set_busy(match self.scanning {
            Some(count) => format!("Scanning… {count} files").into(),
            None if left > 0 && self.jobs.ffmpeg().is_ok() => {
                format!("Making thumbnails: {left} left").into()
            }
            None => SharedString::new(),
        });
        self.note_queue();
        if self.settings_changed {
            self.save_settings();
        }
        if self.floating.pinned {
            self.note_queue_place();
            self.place_windows();
        }
    }

    fn save_settings(&mut self) {
        self.settings_changed = false;
        let settings = self.settings.clone();
        self.library
            .run(move |store| store.save_settings(&settings));
    }

    pub fn exit(&mut self) {
        self.save_position();
        self.end_save();
        self.note_queue();
        self.save_settings();
        self.jobs.close();
        self.library.finish();
        if let Err(e) = slint::quit_event_loop() {
            log::error!("{e}");
        }
    }
}
