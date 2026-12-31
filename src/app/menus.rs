//! The popup menus, and what their choices do.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use homereel::error::{AppError, Result};
use homereel::library::home::RowKind;
use homereel::library::scanner::{Kind, holds};
use homereel::library::videos::{Query, Source, State, Video};
use homereel::media::{probe, thumbs, trim};
use homereel::paths::AppPaths;
use homereel::platform::recycle::recycle;
use homereel::platform::screens::Area;
use homereel::player::pipeline;
use homereel::player::queue::Repeat;
use homereel::player::tracks::{self, TrackKind};
use homereel::settings::Sort;
use slint::{ComponentHandle, VecModel};

use super::playback::{SPEEDS, entry};
use super::{App, Page, clock, name_of, send};
use crate::ui::{Hub, MenuItem, Popup};

type Action = Rc<dyn Fn(&mut App, i32)>;
/// The open menu's actions, by item id.
pub type Actions = Vec<Option<Action>>;

#[derive(Default)]
struct Menu {
    items: Vec<MenuItem>,
    actions: Actions,
}

impl Menu {
    fn add(&mut self, kind: i32, text: &str, value: &str, action: Option<Action>) -> &mut MenuItem {
        self.items.push(MenuItem {
            kind,
            id: self.items.len() as i32,
            text: text.into(),
            value: value.into(),
            checked: false,
            enabled: true,
        });
        self.actions.push(action);
        let last = self.items.len() - 1;
        &mut self.items[last]
    }

    fn heading(&mut self, text: &str) {
        self.add(2, text, "", None);
    }

    fn divider(&mut self) {
        self.add(1, "", "", None);
    }

    fn choice(&mut self, text: &str, action: impl Fn(&mut App) + 'static) -> &mut MenuItem {
        self.add(0, text, "", Some(Rc::new(move |a, _| action(a))))
    }

    /// A value with minus and plus. `action` gets -1 or 1.
    fn stepper(&mut self, text: &str, value: &str, action: impl Fn(&mut App, i32) + 'static) {
        self.add(3, text, value, Some(Rc::new(action)));
    }
}

pub fn sort_name(sort: Sort) -> &'static str {
    match sort {
        Sort::Name => "Name",
        Sort::Added => "Date added",
        Sort::Modified => "Date modified",
        Sort::Length => "Length",
        Sort::Size => "Size",
    }
}

fn size_text(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1_048_576.0;
    if megabytes >= 1024.0 {
        format!("{:.2} GB", megabytes / 1024.0)
    } else if megabytes >= 1.0 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// The lines of the file details dialog. Zero and empty mean unknown.
fn details_lines(
    file: &Path,
    bytes: u64,
    length: Option<i64>,
    picture: (Option<i64>, Option<i64>),
    codecs: (Option<String>, Option<String>),
) -> Vec<(&'static str, String)> {
    let unknown = || "Unknown".to_string();
    let folder = file.parent().map(|f| f.display().to_string());
    let picture = picture.0.zip(picture.1);
    vec![
        ("Name", name_of(file)),
        ("Folder", folder.unwrap_or_else(unknown)),
        ("Size", size_text(bytes)),
        (
            "Length",
            length.filter(|l| *l > 0).map_or_else(unknown, clock),
        ),
        (
            "Picture size",
            picture.map_or_else(unknown, |(w, h)| format!("{w} x {h}")),
        ),
        ("Video codec", codecs.0.unwrap_or_else(unknown)),
        ("Audio codec", codecs.1.unwrap_or_else(unknown)),
    ]
}

impl App {
    fn show_menu(&mut self, popup: Popup, x: f32, y: f32, menu: Menu) {
        self.menu = menu.actions;
        fill_popup(&self.used_hub(), popup, x, y, menu.items);
    }

    /// The menu of a copy on another monitor.
    pub fn mirror_menu(&mut self, area: Area, x: f32, y: f32) {
        self.close_popup();
        let Some(mirror) = self.mirror(area) else {
            return;
        };
        let mut menu = Menu::default();
        mirror_choices(&mut menu, area, mirror.opacity, mirror.through);
        menu.divider();
        self.side_choices(&mut menu);
        menu.choice("Stop playing here", move |a| a.close_mirrors(|m| m == area));
        if self.mirrors.open.len() > 1 {
            menu.choice("Stop on all other monitors", |a| a.close_mirrors(|_| true));
        }
        self.menu = menu.actions;
        self.mirrors.menu = Some(area);
        if let Some(mirror) = self.mirror(area) {
            fill_popup(&mirror.hub(), Popup::Main, x, y, menu.items);
        }
    }

    /// What to do with the space beside the picture, the same in every window.
    fn side_choices(&self, menu: &mut Menu) {
        let fill = self.player.fill;
        menu.choice("Blur the sides of vertical videos", App::toggle_blur_sides)
            .checked = self.settings.blur_sides && !fill;
        menu.choice(
            "Show vertical videos side by side",
            App::toggle_side_by_side,
        )
        .checked = self.settings.side_by_side && !fill;
        menu.choice("Zoom in to fill the window", move |a| a.set_fill(!fill))
            .checked = fill;
        menu.divider();
    }

    /// Where else the video plays, with the settings of each copy.
    fn screen_choices(&self, menu: &mut Menu) {
        let screens = self.other_screens();
        if screens.is_empty() {
            return;
        }
        menu.heading("Also play on");
        for screen in &screens {
            let area = screen.area;
            let mirror = self.mirror(area);
            menu.choice(&screen.name, move |a| a.toggle_mirror(area))
                .checked = mirror.is_some();
            if let Some(mirror) = mirror {
                mirror_choices(menu, area, mirror.opacity, mirror.through);
            }
        }
        if screens.len() > 1 {
            let all = screens.iter().all(|s| self.mirror(s.area).is_some());
            menu.choice("All monitors", App::toggle_all_mirrors).checked = all;
        }
        menu.divider();
    }

    pub fn close_popup(&mut self) {
        self.menu.clear();
        self.mirrors.menu = None;
        self.hubs(|h| h.set_popup(Popup::None));
    }

    fn action(&self, id: i32) -> Option<Action> {
        self.menu.get(usize::try_from(id).ok()?)?.clone()
    }

    pub fn menu_choose(&mut self, id: i32) {
        let action = self.action(id);
        self.close_popup();
        if let Some(action) = action {
            action(self, 0);
        }
    }

    /// Unlike a choice, the menu stays open.
    pub fn menu_step(&mut self, id: i32, by: i32) {
        if let Some(action) = self.action(id) {
            action(self, by);
        }
    }

    pub fn open_popup(&mut self, popup: Popup, x: f32, y: f32) {
        self.close_wrapped();
        let menu = match popup {
            Popup::Main => self.main_menu(),
            Popup::Audio => self.audio_menu(),
            Popup::Subtitles => self.subtitle_menu(),
            Popup::Playback => self.playback_menu(),
            Popup::Sort => self.sort_menu(),
            Popup::AddToPlaylist => match self.player.media.as_ref().and_then(|m| m.video) {
                Some(video) => self.add_menu(video),
                None => return,
            },
            Popup::Playlist => match &self.place.page {
                Page::Library(Source::Folder(drive, path), _) => {
                    self.folder_menu(*drive, path.clone())
                }
                Page::Library(Source::Playlist(id), _) => self.playlist_menu(*id),
                _ => return,
            },
            Popup::Card | Popup::None => return,
        };
        self.show_menu(popup, x, y, menu);
    }

    /// Builds an open player menu again, after something it shows changed.
    pub fn refresh_menu(&mut self) {
        let hub = self.used_hub();
        let popup = hub.get_popup();
        if matches!(popup, Popup::Audio | Popup::Subtitles | Popup::Playback) {
            let (x, y) = (hub.get_popup_x(), hub.get_popup_y());
            self.open_popup(popup, x, y);
        }
    }

    // ---- the menus ----

    fn main_menu(&self) -> Menu {
        let mut menu = Menu::default();
        if self.in_pop() {
            menu.choice("Put back in the main window", App::pop_in);
            menu.divider();
        } else if self.place.page == Page::Player && self.player.media.is_some() {
            menu.choice("Pop out", App::pop_out);
            menu.divider();
        }
        let player = self.in_pop() || self.place.page == Page::Player;
        if self.player.media.is_some() && (player || !self.mirrors.open.is_empty()) {
            self.screen_choices(&mut menu);
            self.side_choices(&mut menu);
        }
        menu.choice("Open file…", |a| a.open_files(false));
        // These belong to the main window.
        if !self.in_pop() {
            menu.choice("Settings", |a| a.go(Page::Settings));
            menu.choice("Refresh library", |a| a.library.refresh());
        }
        menu.divider();
        menu.choice("Keyboard shortcuts", App::show_shortcuts);
        menu.choice("About", App::show_about);
        menu.divider();
        menu.choice("Exit", App::exit);
        menu
    }

    fn show_shortcuts(&mut self) {
        let lines = [
            ("Space", "Play or pause"),
            ("N, P", "Next, previous"),
            ("F, F11, double-click", "Fullscreen"),
            ("Esc", "Leave fullscreen, or close"),
            ("Shift + Left or Right", "Jump 3 seconds"),
            ("Alt + Left or Right", "Jump 10 seconds"),
            ("Ctrl + Left or Right", "Jump 1 minute"),
            ("Ctrl + Alt + Left or Right", "Jump 5 minutes"),
            ("Up or Down, mouse wheel", "Volume, in the player"),
            ("Ctrl + Up or Down", "Volume, anywhere"),
            ("M", "Mute"),
            ("+, -, =", "Faster, slower, normal speed"),
            ("[, ]", "A little slower, faster"),
            ("E, S, T", "Next frame, stop, show the time"),
            ("B, V, Alt + V", "Audio, next and previous subtitles"),
            ("Shift + V, Shift + A", "Subtitles on or off, next speaker"),
            ("J, K", "Sound earlier, later"),
            ("G, H", "Subtitles earlier, later"),
            ("A or C", "Fit or fill the window"),
            ("R or X", "Random on or off"),
            ("L", "Repeat this video, the queue, or nothing"),
            ("X in the library", "Play the page in random order"),
            ("Y", "Like"),
            (
                "Ctrl + O, L, P, I, Q",
                "Open, queue, settings, details, exit",
            ),
            ("Arrows, Enter", "Choose and play in the library"),
            ("Mouse side buttons", "Back, forward"),
            (
                "Ctrl + Alt + P",
                "Unpin, and make every copy clickable, from any app",
            ),
        ];
        let lines = lines.map(|(keys, what)| (keys, what.to_string()));
        self.show_info("Keyboard shortcuts", lines.to_vec());
    }

    fn show_about(&mut self) {
        let lines = [
            ("Version", env!("CARGO_PKG_VERSION")),
            (
                "Look",
                "Based on the VLC theme by Juxtopposed, used under CC BY 4.0",
            ),
            ("Interface", "Slint"),
            ("Playback", "GStreamer"),
            ("Thumbnails and trimming", "FFmpeg"),
            ("Font", "Roboto Slab"),
        ];
        let lines = lines.map(|(label, value)| (label, value.to_string()));
        self.show_info("About Homereel", lines.to_vec());
    }

    fn audio_menu(&mut self) -> Menu {
        self.ask_for_outputs();
        let mut menu = Menu::default();
        menu.heading("Audio track");
        for track in self.player.tracks(TrackKind::Audio) {
            let id = track.id;
            menu.choice(&track.label, move |a| {
                a.choose_track(TrackKind::Audio, Some(&id));
            })
            .checked = track.selected;
        }
        menu.heading("Output device");
        menu.choice("Default", |a| a.choose_output(None)).checked = self.player.output.is_none();
        for output in &self.player.outputs {
            let name = output.name.clone();
            let chosen = self.player.output.as_ref() == Some(&name);
            menu.choice(&output.name, move |a| a.choose_output(Some(name.clone())))
                .checked = chosen;
        }
        menu.divider();
        let delay = format!("{} ms", self.player.audio_delay);
        menu.stepper("Sound delay", &delay, |a, by| {
            a.step_delay(TrackKind::Audio, by);
        });
        menu
    }

    /// Listing the devices is slow, so it happens once, on another thread.
    pub fn ask_for_outputs(&mut self) {
        if std::mem::replace(&mut self.outputs_asked, true) {
            return;
        }
        std::thread::spawn(|| {
            if let Err(e) = pipeline::init() {
                return log::warn!("{e}");
            }
            let outputs = tracks::outputs();
            send(move |a| {
                a.player.outputs = outputs;
                a.refresh_menu();
            });
        });
    }

    fn subtitle_menu(&self) -> Menu {
        let mut menu = Menu::default();
        let tracks = self.player.tracks(TrackKind::Subtitle);
        menu.heading("Subtitles");
        menu.choice("Off", |a| a.choose_track(TrackKind::Subtitle, None))
            .checked = !tracks.iter().any(|t| t.selected);
        for track in tracks {
            let id = track.id;
            menu.choice(&track.label, move |a| {
                a.choose_track(TrackKind::Subtitle, Some(&id));
            })
            .checked = track.selected;
        }
        menu.choice("Load subtitle file…", |a| {
            let dialog = a
                .dialog()
                .add_filter("Subtitles", &["srt", "ass", "ssa", "vtt"]);
            a.pick(move || dialog.pick_file(), |a, file| a.load_subtitles(file));
        })
        .enabled = self.player.is_video();
        let delay = format!("{} ms", self.player.subtitle_delay);
        menu.stepper("Subtitle delay", &delay, |a, by| {
            a.step_delay(TrackKind::Subtitle, by);
        });
        menu.divider();
        menu.heading("Picture");
        for (text, fill) in [("Fit the window", false), ("Fill the window", true)] {
            menu.choice(text, move |a| {
                a.set_fill(fill);
            })
            .checked = self.player.fill == fill;
        }
        menu
    }

    fn playback_menu(&self) -> Menu {
        let mut menu = Menu::default();
        menu.heading("Speed");
        for speed in SPEEDS {
            menu.choice(&format!("{speed}x"), move |a| a.set_speed(speed))
                .checked = self.player.speed == speed;
        }
        menu.divider();
        let repeating = self.player.queue.repeat == Repeat::One;
        let repeat = if repeating { Repeat::Off } else { Repeat::One };
        menu.choice("Repeat this video", move |a| a.set_repeat(repeat))
            .checked = repeating;
        let video = self.player.is_video();
        let media = self.player.media.as_ref();
        menu.choice("Trim…", |a| {
            let Some(media) = &a.player.media else {
                return;
            };
            match trim::can_trim(&media.file) {
                Ok(()) => a.open_trim(),
                Err(e) => a.notice(e),
            }
        })
        .enabled = video;
        let library = media.and_then(|m| m.video).filter(|_| video);
        menu.choice("Use this frame as thumbnail", move |a| {
            if let Some(id) = library {
                a.thumbnail_from_frame(id);
            }
        })
        .enabled = library.is_some();
        menu.choice("Choose image as thumbnail…", move |a| {
            if let Some(id) = library {
                a.choose_thumbnail(id);
            }
        })
        .enabled = library.is_some();
        menu.choice("File details", App::media_details).enabled = media.is_some();
        menu
    }

    fn sort_menu(&self) -> Menu {
        let mut menu = Menu::default();
        menu.heading("Sort by");
        for sort in Sort::ALL {
            menu.choice(sort_name(sort), move |a| {
                a.settings.sort = sort;
                a.settings_changed = true;
                a.main.global::<Hub>().set_sort_name(sort_name(sort).into());
                a.show_from_top();
            })
            .checked = self.settings.sort == sort;
        }
        menu
    }

    fn folder_menu(&self, drive: i64, path: String) -> Menu {
        let mut menu = Menu::default();
        let shown = self.overview.rows.iter().any(|r| {
            !r.hidden
                && matches!(&r.kind, RowKind::Folder(d, p)
                    if *d == drive && p.eq_ignore_ascii_case(&path))
        });
        let mut folders = self.overview.folders.iter();
        let selected = folders
            .find(|f| f.drive == drive && f.path.eq_ignore_ascii_case(&path))
            .map(|f| f.id);
        let folder = path.clone();
        menu.choice("Play random", move |a| {
            a.play_folder_random(drive, folder.clone());
        });
        let folder = path.clone();
        let left_out = &self.settings.random_left_out;
        let by_parent = left_out
            .iter()
            .any(|p| p.0 == drive && holds(&p.1, &path) && !same_place(p, drive, &path));
        let choice = menu.choice("Leave out of random", move |a| {
            a.leave_out_of_random(drive, &folder);
        });
        choice.checked = by_parent || left_out.iter().any(|p| same_place(p, drive, &path));
        // The folder above decides.
        choice.enabled = !by_parent;
        menu.choice("Show on homepage", move |a| {
            a.add_to_homepage(drive, path.clone());
        })
        .checked = shown;
        if let Some(id) = selected {
            menu.choice("Remove folder…", move |a| a.remove_folder(id));
        }
        menu
    }

    /// Leaves a folder out of random mode, or puts it back.
    fn leave_out_of_random(&mut self, drive: i64, path: &str) {
        let folders = &mut self.settings.random_left_out;
        let before = folders.len();
        folders.retain(|p| !same_place(p, drive, path));
        let out = folders.len() == before;
        if out {
            folders.push((drive, path.to_string()));
        }
        let folders = folders.clone();
        self.settings_changed = true;
        self.player.queue.set_left_out(folders);
        self.scroll_queue();
        self.sync_queue();
        let name = match path.rsplit('\\').next() {
            Some(name) if !name.is_empty() => name,
            _ => "The drive",
        };
        self.notice(if out {
            format!("{name} is left out of random")
        } else {
            format!("{name} is in random again")
        });
    }

    /// The menu of a category's heading.
    pub fn header_menu(&mut self, index: usize, x: f32, y: f32) {
        if let Some((drive, path)) = self.section_folder(index) {
            let menu = self.folder_menu(drive, path);
            self.show_menu(Popup::Playlist, x, y, menu);
        }
    }

    fn playlist_menu(&self, id: i64) -> Menu {
        let mut menu = Menu::default();
        menu.choice("Play", move |a| a.play_playlist(id));
        menu.choice("Rename…", move |a| a.rename_playlist(id));
        menu.choice("Delete…", move |a| a.delete_playlist(id));
        menu
    }

    pub fn side_menu(&mut self, kind: i32, id: i64, x: f32, y: f32) {
        let menu = match kind {
            4 => match self.overview.folders.iter().find(|f| f.id == id) {
                Some(f) => self.folder_menu(f.drive, f.path.clone()),
                None => return,
            },
            5 => self.playlist_menu(id),
            _ => return,
        };
        self.show_menu(Popup::Playlist, x, y, menu);
    }

    // ---- cards ----

    pub fn grid_menu(&mut self, index: usize, x: f32, y: f32) {
        let Some(video) = self.grid.videos.get(index).cloned() else {
            return;
        };
        self.grid.selected = Some(index);
        self.show_cards();
        let mut menu = Menu::default();
        menu.choice("Play", move |a| a.play_from_page(index));
        self.card_choices(&mut menu, &video, (x, y));
        // Only a video in a playlist has one.
        if let Some(item) = video.item {
            menu.choice("Remove from playlist", move |a| a.remove_item(item));
        }
        self.show_menu(Popup::Card, x, y, menu);
    }

    /// The X on a card in a playlist.
    pub fn remove_card(&mut self, index: usize) {
        if let Some(item) = self.grid.videos.get(index).and_then(|v| v.item) {
            self.remove_item(item);
        }
    }

    /// The file and the library stay as they are.
    fn remove_item(&mut self, item: i64) {
        self.library.change(move |store| {
            store.remove_from_playlist(item)?;
            send(|a| {
                a.check_like();
                a.notice("Removed from the playlist");
            });
            Ok(())
        });
    }

    pub fn flow_menu(&mut self, x: f32, y: f32) {
        self.grid_menu(self.flow.selected(), x, y);
    }

    pub fn shelf_menu(&mut self, row: usize, column: usize, x: f32, y: f32) {
        let Some(video) = self.shelf_video(row, column) else {
            return;
        };
        let mut menu = Menu::default();
        menu.choice("Play", move |a| a.play_from_shelf(row, column));
        self.card_choices(&mut menu, &video, (x, y));
        self.show_menu(Popup::Card, x, y, menu);
    }

    /// What every card's menu has, after Play.
    fn card_choices(&self, menu: &mut Menu, video: &Video, at: (f32, f32)) {
        let id = video.id;
        let queued = entry(video);
        menu.choice("Add to queue", move |a| {
            a.add_to_queue(vec![queued.clone()]);
        })
        .enabled = video.is_playable();
        menu.choice("Add to playlist…", move |a| a.playlist_choices(id, at));
        if video.position.is_some() {
            menu.choice("Remove from Continue Watching", move |a| {
                a.library.change(move |store| store.forget_position(id));
            });
        }
        menu.divider();
        menu.choice("Choose thumbnail image…", move |a| a.choose_thumbnail(id));
        if video.custom_image {
            menu.choice("Use automatic thumbnail", move |a| {
                a.set_thumbnail(id, false, move |paths| {
                    thumbs::clear_custom(paths, id);
                    Ok(())
                });
            });
        }
        let details = video.clone();
        menu.choice("File details", move |a| a.video_details(&details));
        menu.divider();
        let video = video.clone();
        let there = video.is_playable();
        menu.choice("Move to Recycle Bin…", move |a| a.recycle_video(&video))
            .enabled = there;
    }

    fn recycle_video(&mut self, video: &Video) {
        let Some(file) = video.file.clone() else {
            return;
        };
        let id = video.id;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let text =
            format!("\"{name}\" leaves its folder. You can restore it from the Recycle Bin.");
        self.ask("Move to Recycle Bin?", &text, "Move", move |a, _| {
            // Windows can't move a file that is still open.
            a.jobs.cancel(id);
            if a.player.media.as_ref().is_some_and(|m| m.file == file) {
                a.stop_player();
            }
            std::thread::spawn(move || {
                let mut result = recycle(&file);
                for _ in 0..4 {
                    if !matches!(result, Err(AppError::NotRecycled(_))) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    result = recycle(&file);
                }
                send(move |a| match result {
                    Ok(_) => {
                        a.library.change(move |store| store.mark_missing(id));
                        // A scan that was already running may have seen the file.
                        a.library.refresh();
                        a.refresh_queue();
                        a.notice("Moved to the Recycle Bin");
                    }
                    Err(e) => a.notice(e),
                });
            });
        });
    }

    fn playlist_choices(&mut self, video: i64, (x, y): (f32, f32)) {
        let menu = self.add_menu(video);
        self.show_menu(Popup::Card, x, y, menu);
    }

    fn add_menu(&self, video: i64) -> Menu {
        let mut menu = Menu::default();
        menu.heading("Add to playlist");
        for playlist in &self.overview.playlists {
            let id = playlist.id;
            menu.choice(&playlist.name, move |a| {
                a.library
                    .change(move |store| store.add_to_playlist(id, &[video]));
                a.notice("Added to the playlist");
            });
        }
        menu.divider();
        menu.choice("New playlist…", move |a| a.new_playlist(Some(video)));
        menu
    }

    // ---- playlists ----

    /// `video` is added to the new playlist.
    pub fn new_playlist(&mut self, video: Option<i64>) {
        self.ask_name("New playlist", "", "Create", move |a, name| {
            a.library.change(move |store| {
                let id = store.create_playlist(&name)?;
                if let Some(video) = video {
                    store.add_to_playlist(id, &[video])?;
                }
                Ok(())
            });
        });
    }

    /// The playlist on screen, from its first video that can be played.
    pub fn play_all(&mut self) {
        if let Page::Library(Source::Playlist(id), _) = self.place.page {
            self.play_playlist(id);
        }
    }

    fn play_playlist(&mut self, id: i64) {
        self.library.run(move |store| {
            let videos = store.list(&Query::new(Source::Playlist(id)))?;
            send(move |a| match videos.iter().position(Video::is_playable) {
                Some(first) => a.play_list(&videos, first),
                None => a.notice("Nothing in this playlist can be played"),
            });
            Ok(())
        });
    }

    /// Everything the Library page lists now, in random order.
    pub fn play_random_page(&mut self) {
        if let Some(query) = self.query() {
            self.play_random_query(query, None);
        }
    }

    /// The videos in a folder and below it, in random order.
    fn play_folder_random(&mut self, drive: i64, path: String) {
        let mut query = Query::new(Source::Folder(drive, path));
        query.kind = Some(Kind::Video);
        query.grouped = false;
        // A folder with no videos would otherwise list another kind.
        self.play_random_query(query, Some(Kind::Video));
    }

    fn play_random_query(&mut self, query: Query, only: Option<Kind>) {
        self.library.run(move |store| {
            let mut videos = store.list(&query)?;
            videos.retain(|v| only.is_none_or(|kind| v.kind() == kind));
            send(move |a| a.play_random(&videos));
            Ok(())
        });
    }

    fn playlist_name(&self, id: i64) -> Option<String> {
        let found = self.overview.playlists.iter().find(|p| p.id == id);
        found.map(|p| p.name.clone())
    }

    fn rename_playlist(&mut self, id: i64) {
        let Some(name) = self.playlist_name(id) else {
            return;
        };
        self.ask_name("Rename playlist", &name, "Rename", move |a, name| {
            a.library
                .change(move |store| store.rename_playlist(id, &name));
        });
    }

    fn delete_playlist(&mut self, id: i64) {
        let Some(name) = self.playlist_name(id) else {
            return;
        };
        let text = format!("\"{name}\" is deleted. Its videos stay in the library.");
        self.ask("Delete playlist?", &text, "Delete", move |a, _| {
            a.library.change(move |store| store.delete_playlist(id));
            a.drop_pages(
                |page| matches!(page, Page::Library(Source::Playlist(shown), _) if *shown == id),
            );
        });
    }

    // ---- thumbnails ----

    fn choose_thumbnail(&mut self, id: i64) {
        let types = ["jpg", "jpeg", "png", "webp", "bmp", "gif"];
        let dialog = self.dialog().add_filter("Pictures", &types);
        self.pick(
            move || dialog.pick_file(),
            move |a, file: PathBuf| {
                a.set_thumbnail(id, true, move |paths| thumbs::set_custom(paths, id, &file));
            },
        );
    }

    fn thumbnail_from_frame(&mut self, id: i64) {
        let Some(media) = self.player.media.as_ref().filter(|m| m.video == Some(id)) else {
            return;
        };
        let file = media.file.clone();
        let time = self.player.position.as_secs_f64();
        let ffmpeg = match self.jobs.ffmpeg() {
            Ok(ffmpeg) => ffmpeg,
            Err(e) => return self.notice(e),
        };
        self.set_thumbnail(id, true, move |paths| {
            thumbs::set_custom_frame(&ffmpeg, paths, id, &file, time)
        });
    }

    /// Does the picture work on another thread, then remembers whether the image is the owner's.
    fn set_thumbnail(
        &mut self,
        id: i64,
        custom: bool,
        work: impl FnOnce(&AppPaths) -> Result<()> + Send + 'static,
    ) {
        // A job still running would write over the new picture.
        self.jobs.cancel(id);
        let paths = self.paths.clone();
        std::thread::spawn(move || {
            let result = work(&paths);
            send(move |a| {
                if let Err(e) = result {
                    a.notice(e);
                    return a.prepare_videos();
                }
                a.library.run(move |store| {
                    store.set_custom_image(id, custom)?;
                    send(move |a| {
                        a.edit_shown(id, |v| v.custom_image = custom);
                        a.thumbnail_changed(id);
                        if !custom {
                            a.prepare_videos();
                        }
                    });
                    Ok(())
                });
            });
        });
    }

    // ---- file details ----

    fn video_details(&mut self, video: &Video) {
        let file = video.file.clone();
        let file = file.unwrap_or_else(|| PathBuf::from(&video.path));
        let mut lines = details_lines(
            &file,
            video.size.max(0) as u64,
            video.duration.filter(|_| video.kind() == Kind::Video),
            (video.width, video.height),
            (video.video_codec.clone(), video.audio_codec.clone()),
        );
        if video.state != State::Available {
            let why = if video.state == State::Offline {
                "Its drive is not connected"
            } else {
                "The file was not found"
            };
            lines.push(("Note", why.to_string()));
        }
        self.show_info("File details", lines);
    }

    /// Details of what is in the player, which may not be in the library.
    pub fn media_details(&mut self) {
        let Some(media) = self.player.media.clone() else {
            return;
        };
        if let Some(id) = media.video {
            return self.library.run(move |store| {
                if let Some(video) = store.video(id)? {
                    send(move |a| a.video_details(&video));
                }
                Ok(())
            });
        }
        let ffmpeg = self.jobs.ffmpeg().ok();
        std::thread::spawn(move || {
            let bytes = std::fs::metadata(&media.file).map_or(0, |m| m.len());
            let found = ffmpeg
                .and_then(|f| {
                    probe::details(&f, &media.file, &AtomicBool::new(false))
                        .inspect_err(|e| log::warn!("{e}"))
                        .ok()
                })
                .unwrap_or_default();
            let lines = details_lines(
                &media.file,
                bytes,
                found.duration.filter(|_| media.kind == Kind::Video),
                (found.width, found.height),
                (found.video_codec, found.audio_codec),
            );
            send(move |a| a.show_info("File details", lines));
        });
    }
}

/// What can be set for one copy.
fn mirror_choices(menu: &mut Menu, area: Area, opacity: i32, through: bool) {
    menu.stepper("Opacity", &format!("{opacity}%"), move |a, by| {
        a.step_mirror_opacity(area, by);
    });
    menu.choice("Let clicks through", move |a| a.toggle_mirror_through(area))
        .checked = through;
}

fn fill_popup(hub: &Hub<'_>, popup: Popup, x: f32, y: f32, items: Vec<MenuItem>) {
    hub.set_menu(Rc::new(VecModel::from(items)).into());
    hub.set_popup_x(x);
    hub.set_popup_y(y);
    hub.set_popup(popup);
}

fn same_place(place: &(i64, String), drive: i64, path: &str) -> bool {
    place.0 == drive && place.1.eq_ignore_ascii_case(path)
}
