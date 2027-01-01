//! Connects the interface's callbacks and the keyboard to the app.

use homereel::player::tracks::TrackKind;
use slint::platform::Key;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::ResizeDirection;

use super::{App, Page, try_now, with};
use crate::ui::{DialogKind, Hub, Popup};

/// How much further a homepage row goes than the sideways wheel says.
const WHEEL: f32 = 2.0;

/// In the order the interface numbers the edges and corners.
const EDGES: [ResizeDirection; 8] = [
    ResizeDirection::North,
    ResizeDirection::South,
    ResizeDirection::West,
    ResizeDirection::East,
    ResizeDirection::NorthWest,
    ResizeDirection::NorthEast,
    ResizeDirection::SouthWest,
    ResizeDirection::SouthEast,
];

/// Used for the main window and each small window.
pub fn wire(hub: &Hub<'_>) {
    wire_window(hub);
    wire_browsing(hub);
    wire_player(hub);
    wire_menus(hub);
    wire_wrapped(hub);
}

fn wire_wrapped(hub: &Hub<'_>) {
    hub.on_wrapped_play(|| with(App::open_wrapped));
    hub.on_wrapped_close(|| with(App::close_wrapped));
    hub.on_wrapped_step(|by| with(move |a| a.step_wrapped(by)));
}

fn wire_window(hub: &Hub<'_>) {
    hub.on_key(|text, ctrl, shift, alt| {
        try_now(|a| a.key(&text, ctrl, shift, alt)).unwrap_or(false)
    });
    hub.on_go_back(|| with(App::back));
    hub.on_toggle_sidebar(|| with(App::toggle_sidebar));
    hub.on_open_file(|| with(|a| a.open_files(false)));
    hub.on_window_drag(|| {
        with(|a| {
            a.used().with_winit_window(|w| w.drag_window());
        });
    });
    hub.on_window_resize(|side| {
        with(move |a| {
            if let Some(edge) = EDGES.get(side.max(0) as usize) {
                a.used().with_winit_window(|w| w.drag_resize_window(*edge));
            }
        });
    });
    hub.on_minimize(|| with(|a| a.used().set_minimized(true)));
    hub.on_toggle_maximize(|| {
        with(|a| {
            let window = a.used();
            window.set_maximized(!window.is_maximized());
        });
    });
    hub.on_toggle_fullscreen(|| with(App::toggle_fullscreen));
    hub.on_close_window(|| {
        with(|a| {
            if a.in_pop() {
                a.dismiss_pop();
            } else {
                a.exit();
            }
        });
    });
    hub.on_toggle_pin(|| with(|a| a.set_pinned(!a.floating.pinned)));
    hub.on_change_opacity(|how| with(move |a| a.change_opacity(how)));
}

fn wire_browsing(hub: &Hub<'_>) {
    hub.on_side_open(|kind, id| with(move |a| a.side_open(kind, id.into())));
    hub.on_side_menu(|kind, id, x, y| with(move |a| a.side_menu(kind, id.into(), x, y)));
    hub.on_open_settings(|| with(|a| a.go(Page::Settings)));
    hub.on_new_playlist(|| with(|a| a.new_playlist(None)));

    hub.on_home_view(|w, h, top| with(move |a| a.home_view(w, h, top)));
    hub.on_home_row_page(|row, way| with(move |a| a.page_shelf(row as usize, way)));
    hub.on_home_row_scroll(|row, by| with(move |a| a.push_shelf(row as usize, by * WHEEL)));
    hub.on_home_pointer(|on, y| with(move |a| a.point_home(on.then_some(y))));
    hub.on_home_row_open(|row| with(move |a| a.open_shelf(row as usize)));
    hub.on_home_card_open(|row, column| {
        with(move |a| a.play_from_shelf(row as usize, column as usize));
    });
    hub.on_home_card_menu(|row, column, x, y| {
        with(move |a| a.shelf_menu(row as usize, column as usize, x, y));
    });
    hub.on_add_folder(|| with(App::add_folder));

    hub.on_grid_view(|w, h, top| with(move |a| a.grid_view(w, h, top)));
    hub.on_card_open(|index| with(move |a| a.play_from_page(index as usize)));
    hub.on_card_menu(|index, x, y| with(move |a| a.grid_menu(index as usize, x, y)));
    hub.on_card_drag(|index, x, y| with(move |a| a.drag_card(index as usize, x, y)));
    hub.on_card_drop(|index| with(move |a| a.drop_card(index as usize)));
    hub.on_card_remove(|index| with(move |a| a.remove_card(index as usize)));
    hub.on_folder_open(|index| with(move |a| a.open_found(index as usize)));
    hub.on_folder_menu(|index, x, y| with(move |a| a.found_menu(index as usize, x, y)));
    hub.on_jump_to(|index| with(move |a| a.jump_to(index as usize)));
    hub.on_header_menu(|index, x, y| with(move |a| a.header_menu(index as usize, x, y)));
    hub.on_header_open(|index| with(move |a| a.open_section(index as usize)));
    hub.on_set_kind(|kind| with(move |a| a.set_kind(kind)));
    hub.on_set_search(|search| with(move |a| a.set_search(&search)));
    hub.on_set_cover_flow(|on| with(move |a| a.set_cover_flow(on)));
    hub.on_set_wheel(|on| with(move |a| a.set_wheel(on)));
    hub.on_toggle_grouped(|| with(App::toggle_grouped));
    hub.on_play_all(|| with(App::play_all));
    hub.on_play_random(|| with(App::play_random_page));
    hub.on_flow_size(|w, h| with(move |a| a.flow_size(w, h)));
    hub.on_flow_press(|| with(App::flow_press));
    hub.on_flow_drag(|distance| with(move |a| a.flow_drag(distance)));
    hub.on_flow_release(|| with(App::flow_release));
    hub.on_flow_click(|x| with(move |a| a.flow_click(x)));
    hub.on_flow_scroll(|by| with(move |a| a.flow_scroll(by)));
    hub.on_flow_menu(|x, y| with(move |a| a.flow_menu(x, y)));

    hub.on_remove_folder(|id| with(move |a| a.remove_folder(id.into())));
    hub.on_show_folder_row(|id| with(move |a| a.show_folder_row(id.into())));
    hub.on_refresh(|| with(|a| a.library.refresh()));
    hub.on_choose_ffmpeg(|| with(App::choose_ffmpeg));
    hub.on_set_up_opening(|| with(App::set_up_opening));
    hub.on_stop_opening(|| with(App::stop_opening));
    hub.on_update(|| with(App::update));
    hub.on_set_update_at_start(|on| with(move |a| a.set_update_at_start(on)));
    hub.on_move_row(|id, by| {
        with(move |a| a.library.change(move |s| s.move_row(id.into(), by)));
    });
    hub.on_hide_row(|id, hidden| {
        with(move |a| a.library.change(move |s| s.hide_row(id.into(), hidden)));
    });
    hub.on_remove_row(|id| {
        with(move |a| a.library.change(move |s| s.remove_folder_row(id.into())));
    });
}

fn wire_player(hub: &Hub<'_>) {
    hub.on_play_pause(|| with(App::play_pause));
    hub.on_previous(|| with(App::play_previous));
    hub.on_next(|| with(App::play_next));
    hub.on_seek(|share, finished| with(move |a| a.seek_share(share, finished)));
    hub.on_set_volume(|percent| with(move |a| a.set_volume(percent)));
    hub.on_step_volume(|by| with(move |a| a.step_volume(by)));
    hub.on_jump(|seconds| with(move |a| a.jump(seconds.into())));
    hub.on_toggle_mute(|| with(App::toggle_mute));
    hub.on_toggle_random(|| with(App::toggle_random));
    hub.on_cycle_repeat(|| with(App::cycle_repeat));
    hub.on_toggle_like(|| with(App::toggle_like));
    hub.on_open_player(|| with(App::open_player));
    hub.on_pop_in(|| with(App::pop_in));
    hub.on_stop(|| with(App::stop_player));

    hub.on_queue_view(|height, top| with(move |a| a.queue_view(height, top)));
    hub.on_toggle_queue(|| with(App::toggle_queue));
    hub.on_queue_play(|id| with(move |a| a.play_queue_row(id as u64)));
    hub.on_queue_remove(|id| {
        with(move |a| {
            a.player.queue.remove(id as u64);
            a.sync_queue();
        });
    });
    hub.on_queue_move(|id, to| {
        with(move |a| {
            a.player.queue.move_to(id as u64, to.max(0) as usize);
            a.sync_queue();
        });
    });
    hub.on_queue_sort(|| with(App::sort_queue));
    hub.on_queue_clear(|| with(App::clear_queue));
    hub.on_queue_add(|| with(|a| a.open_files(true)));

    hub.on_trim_set_start(|| with(App::trim_start));
    hub.on_trim_set_end(|| with(App::trim_end));
    hub.on_trim_save(|| with(App::save_trim));
    hub.on_trim_cancel(|| with(App::cancel_trim));
}

fn wire_menus(hub: &Hub<'_>) {
    hub.on_open_popup(|popup, x, y| with(move |a| a.open_popup(popup, x, y)));
    hub.on_close_popup(|| with(App::close_popup));
    hub.on_menu_choose(|id| with(move |a| a.menu_choose(id)));
    hub.on_menu_step(|id, by| with(move |a| a.menu_step(id, by)));
    hub.on_dialog_done(|accept| with(move |a| a.dialog_done(accept)));
}

impl App {
    /// A key that nothing else used. True if it did something.
    fn key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let Some(key) = text.chars().next() else {
            return false;
        };
        let is = |wanted: Key| key == char::from(wanted);
        let hub = self.used_hub();
        if hub.get_dialog() == DialogKind::Keys && !is(Key::Escape) {
            self.choose_key(text);
            return true;
        }
        if hub.get_dialog() != DialogKind::None {
            let used = is(Key::Escape) || is(Key::Return);
            if used {
                self.dialog_done(is(Key::Return));
            }
            return used;
        }
        if hub.get_wrapped_card() {
            if is(Key::Escape) {
                self.close_wrapped();
            } else if is(Key::Return) {
                self.open_wrapped();
            }
            return true;
        }
        // While the slides are open, the other shortcuts do nothing.
        if hub.get_wrapped_open() {
            if is(Key::Escape) {
                self.close_wrapped();
            } else if is(Key::LeftArrow) {
                self.step_wrapped(-1);
            } else if is(Key::RightArrow) || is(Key::Return) || key == ' ' {
                self.step_wrapped(1);
            }
            return true;
        }
        let pop = self.in_pop();
        let player = pop || self.place.page == Page::Player;
        if is(Key::Escape) {
            if hub.get_popup() != Popup::None {
                self.close_popup();
            } else if self.fullscreen && player {
                self.set_fullscreen(false);
            } else {
                return false;
            }
            return true;
        }
        let browsing = !pop && matches!(self.place.page, Page::Home | Page::Library(..));
        let way = if is(Key::LeftArrow) || is(Key::UpArrow) {
            -1
        } else {
            1
        };
        if is(Key::LeftArrow) || is(Key::RightArrow) {
            let seconds = if ctrl && alt {
                300
            } else if ctrl {
                60
            } else if alt {
                10
            } else if shift {
                3
            } else {
                0
            };
            if seconds > 0 {
                self.jump(seconds * i64::from(way));
            } else if browsing {
                self.move_selection(way, 0);
            } else {
                return false;
            }
            return true;
        }
        if is(Key::UpArrow) || is(Key::DownArrow) {
            if ctrl || player {
                self.step_volume(-5 * way);
            } else if browsing {
                self.move_selection(0, way);
            } else {
                return false;
            }
            return true;
        }
        if is(Key::Return) {
            if browsing {
                self.play_selected();
            }
            return browsing;
        }
        if is(Key::F11) {
            self.toggle_fullscreen();
            return true;
        }
        if is(Key::Menu) {
            self.open_popup(Popup::Main, 40.0, 40.0);
            return true;
        }
        if ctrl && !alt {
            match key.to_ascii_lowercase() {
                'o' => self.open_files(false),
                'l' if player => self.toggle_queue(),
                'p' if !pop => self.go(Page::Settings),
                'i' if self.player.media.is_some() => self.media_details(),
                'q' => self.exit(),
                _ => return false,
            }
            return true;
        }
        if alt {
            let previous = !ctrl && key.eq_ignore_ascii_case(&'v');
            if previous {
                self.cycle_track(TrackKind::Subtitle, true);
            }
            return previous;
        }
        if shift && self.player.media.is_some() {
            match key.to_ascii_lowercase() {
                'v' => {
                    self.toggle_subtitles();
                    return true;
                }
                'a' => {
                    self.next_output();
                    return true;
                }
                _ => {}
            }
        }
        match key.to_ascii_lowercase() {
            ' ' => self.play_pause(),
            'n' => self.play_next(),
            'p' => self.play_previous(),
            'f' if player => self.toggle_fullscreen(),
            'm' => self.toggle_mute(),
            '+' => self.step_speed(1),
            '-' => self.step_speed(-1),
            '=' => self.set_speed(1.0),
            'e' => self.next_frame(),
            '[' => self.set_speed((self.player.speed * 10.0 - 1.0).round().max(2.5) / 10.0),
            ']' => self.set_speed((self.player.speed * 10.0 + 1.0).round().min(40.0) / 10.0),
            's' if self.player.media.is_some() => self.stop_player(),
            't' if self.player.media.is_some() => self.tell_time(),
            'a' | 'c' if player => self.set_fill(!self.player.fill),
            'b' => self.cycle_track(TrackKind::Audio, false),
            'v' => self.cycle_track(TrackKind::Subtitle, false),
            'j' => self.step_delay(TrackKind::Audio, -1),
            'k' => self.step_delay(TrackKind::Audio, 1),
            'g' => self.step_delay(TrackKind::Subtitle, -1),
            'h' => self.step_delay(TrackKind::Subtitle, 1),
            'r' => self.toggle_random(),
            'l' => self.cycle_repeat(),
            'x' if !pop && matches!(self.place.page, Page::Library(..)) => self.play_random_page(),
            'x' => self.toggle_random(),
            'y' if self.player.media.is_some() => self.toggle_like(),
            _ => return false,
        }
        true
    }
}
