//! Cover Flow on the Library page.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use slint::ComponentHandle;
use video_hub::cover_flow::CoverFlow;
use video_hub::cover_flow::loader::Loader;
use video_hub::cover_flow::renderer::{
    CoverImage, CoverRenderer, FrameTimes, UPLOADS_PER_FRAME, drag_distance,
};
use video_hub::library::scanner::Kind;
use video_hub::media::thumbs;
use video_hub::paths::LARGE;

use super::{App, Page, clock};
use crate::ui::Hub;

/// The content panel's color.
const BACKGROUND: [u8; 3] = [0x2B, 0x2A, 0x29];
/// How far to scroll for one cover. One notch of a mouse wheel is 60.
const NOTCH: f32 = 60.0;
/// The middle cover's share of the height, from the renderer.
const COVER: f32 = 0.48;

pub struct Flow {
    covers: CoverFlow,
    renderer: Option<CoverRenderer>,
    loader: Loader<PathBuf>,
    /// Covers without a picture yet, so they are not asked for in every frame.
    without: HashSet<usize>,
    /// In the interface's units.
    size: (f32, f32),
    last_frame: Option<Instant>,
    times: FrameTimes,
    scrolled: f32,
}

impl Flow {
    pub fn new(redraw: impl Fn() + Clone + Send + 'static) -> Self {
        let load = |file: PathBuf| {
            if !file.exists() {
                return None;
            }
            let picture = thumbs::open(&file).ok()?.to_rgba8();
            let (width, height) = picture.dimensions();
            Some(CoverImage::new(width, height, picture.into_raw()))
        };
        Self {
            covers: CoverFlow::default(),
            renderer: None,
            loader: Loader::new(load, redraw),
            without: HashSet::new(),
            size: (0.0, 0.0),
            last_frame: None,
            times: FrameTimes::default(),
            scrolled: 0.0,
        }
    }

    pub fn selected(&self) -> usize {
        self.covers.selected()
    }

    pub fn set_list(&mut self, count: usize, selected: usize) {
        self.covers.reset(count, selected);
        self.loader.reset();
        self.without.clear();
        if let Some(renderer) = &mut self.renderer {
            renderer.clear();
        }
    }

    /// Loads one picture again.
    pub fn forget(&mut self, index: usize) {
        self.without.remove(&index);
        if let Some(renderer) = &mut self.renderer {
            renderer.remove(index);
        }
    }
}

impl App {
    fn flow_shown(&self) -> bool {
        self.settings.cover_flow
            && matches!(self.place.page, Page::Library(..))
            && !self.grid.videos.is_empty()
    }

    /// Called before each frame of the main window. True if another frame is needed.
    pub fn draw_covers(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        let scale = self.main.window().scale_factor();
        if !self.flow_shown() || self.flow.size.0 < 1.0 {
            return false;
        }
        let flow = &mut self.flow;
        let now = Instant::now();
        if flow.covers.is_moving() {
            let last = flow.last_frame.replace(now).unwrap_or(now);
            flow.covers.advance(now - last);
            flow.times.frame(now);
        }
        // Forget the time once it stops, or the next movement would start with a jump.
        if !flow.covers.is_moving() && flow.last_frame.take().is_some() {
            if let Some((average, slowest)) = flow.times.rates().filter(|_| flow.times.count() > 30)
            {
                log::info!("Cover Flow: average {average:.0} fps, slowest 1% {slowest:.0} fps");
            }
            flow.times = FrameTimes::default();
        }
        let renderer = flow
            .renderer
            .get_or_insert_with(|| CoverRenderer::new(device, queue, BACKGROUND));
        let count = flow.covers.count();
        let position = flow.covers.position();
        let mut wanted = CoverRenderer::wanted(position, count);
        let mut uploads = 0;
        while uploads < UPLOADS_PER_FRAME {
            let Some((index, image)) = flow.loader.take_ready() else {
                break;
            };
            match image {
                Some(image) if wanted.contains(&index) => {
                    renderer.add(device, queue, index, &image);
                    uploads += 1;
                }
                Some(_) => {}
                None => {
                    flow.without.insert(index);
                }
            }
        }
        wanted.retain(|i| !renderer.has(*i) && !flow.without.contains(i));
        let videos = &self.grid.videos;
        let paths = &self.paths;
        flow.loader.want(
            wanted
                .iter()
                .map(|i| (*i, paths.thumb(videos[*i].id, LARGE))),
        );
        let size = (
            (flow.size.0 * scale).round() as u32,
            (flow.size.1 * scale).round() as u32,
        );
        let hub = self.main.global::<Hub>();
        match renderer.render(device, queue, size, position, count) {
            Ok(Some(image)) => hub.set_covers(image),
            Ok(None) => {}
            Err(e) => log::error!("{e}"),
        }
        let index = flow.covers.selected();
        let video = &videos[index];
        hub.set_cover_name(video.name.as_str().into());
        hub.set_cover_dim(!video.is_playable());
        let mut detail = format!("{} of {count}", index + 1);
        if video.kind() == Kind::Video && video.duration.unwrap_or(0) > 0 {
            detail = format!("{}   {detail}", clock(video.duration.unwrap_or(0)));
        }
        hub.set_cover_detail(detail.into());
        flow.covers.is_moving() || uploads > 0
    }

    /// Thumbnails for the covers in view are made first.
    fn hurry_covers(&self) {
        let position = self.flow.covers.selected() as f64;
        let wanted = CoverRenderer::wanted(position, self.flow.covers.count());
        let videos = wanted.iter().filter_map(|i| self.grid.videos.get(*i));
        self.jobs.first(&videos.map(|v| v.id).collect::<Vec<_>>());
    }

    pub fn flow_size(&mut self, width: f32, height: f32) {
        self.flow.size = (width, height);
        self.hurry_covers();
        self.main.window().request_redraw();
    }

    pub fn flow_go_to(&mut self, index: usize) {
        if self.animations {
            self.flow.covers.go_to(index);
        } else {
            self.flow.covers.jump_to(index);
        }
        self.hurry_covers();
        self.main.window().request_redraw();
    }

    pub fn flow_step(&mut self, by: i32) {
        self.flow_go_to(self.flow.selected().saturating_add_signed(by as isize));
    }

    pub fn flow_press(&mut self) {
        self.flow.covers.press();
    }

    pub fn flow_drag(&mut self, distance: f32) {
        let covers = distance / drag_distance(self.flow.size.1.max(1.0));
        self.flow.covers.drag(covers as f64, Instant::now());
        self.main.window().request_redraw();
    }

    pub fn flow_release(&mut self) {
        self.flow.covers.release(Instant::now());
        self.hurry_covers();
        self.main.window().request_redraw();
    }

    /// The middle cover plays. A side cover comes to the middle.
    pub fn flow_click(&mut self, x: f32) {
        self.flow.covers.release(Instant::now());
        let (width, height) = self.flow.size;
        let from_middle = x - width / 2.0;
        let half = height * COVER * 16.0 / 9.0 / 2.0;
        if from_middle.abs() <= half {
            return self.play_from_page(self.flow.selected());
        }
        let covers = 1.0 + (from_middle.abs() - half) / drag_distance(height.max(1.0));
        self.flow_step((covers as i32) * from_middle.signum() as i32);
    }

    pub fn flow_scroll(&mut self, by: f32) {
        self.flow.scrolled += by;
        let steps = (self.flow.scrolled / NOTCH) as i32;
        if steps != 0 {
            self.flow.scrolled -= steps as f32 * NOTCH;
            self.flow_step(-steps);
        }
    }
}
