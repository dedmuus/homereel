//! Build step 2: does Cover Flow meet its speed target, alone and while a video plays?
//!
//! cargo run --release --example cover_flow_test -- ["<file>"] [--measure SECONDS] [--draw WxH]
//!
//! Drag, scroll, use the arrow keys, Home and End. X maximizes and Esc exits.
//! --measure moves the covers by itself with fake mouse input, then prints the results.
//! --draw sets the size the covers are drawn at, to measure 3840x2160 on a smaller display.
//! The video is silent.

#[path = "support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, GraphicsAPI, LogicalPosition, RenderingState, Timer, TimerMode};
use support::PlaybackStats;
use video_hub::cover_flow::CoverFlow;
use video_hub::cover_flow::loader::Loader;
use video_hub::cover_flow::renderer::{
    CoverImage, CoverRenderer, FrameTimes, UPLOADS_PER_FRAME, drag_distance,
};
use video_hub::player::PlayerEvent;
use video_hub::player::pipeline::{self, Pipeline};
use video_hub::player::video_sink::{FrameImporter, VideoSink};

const COVERS: usize = 200;
const BACKGROUND: [u8; 3] = [0x2B, 0x2A, 0x29];

slint::slint! {
    #[edition = "1.19"]
    export component FlowWindow inherits Window {
        in property <image> covers;
        in property <image> video;
        in property <bool> playing;
        in property <string> name;
        callback pressed();
        callback dragged(length);
        callback released();
        callback scrolled(length);
        callback key(string);
        title: "Video Hub Cover Flow test";
        background: #2b2a29;
        preferred-width: 1280px;
        preferred-height: 720px;
        forward-focus: keys;
        Image { width: 100%; height: 100%; source: root.covers; image-fit: fill; }
        Text {
            y: root.height * 0.82;
            width: 100%;
            horizontal-alignment: center;
            text: root.name;
            color: #b4b4b4;
            font-size: 18px;
        }
        if root.playing: Image {
            x: root.width - self.width - 16px;
            y: root.height - self.height - 16px;
            width: 320px;
            height: 180px;
            source: root.video;
        }
        TouchArea {
            pointer-event(e) => {
                if e.button == PointerEventButton.left && e.kind == PointerEventKind.down { root.pressed(); }
                if e.button == PointerEventButton.left && e.kind == PointerEventKind.up { root.released(); }
            }
            moved => { root.dragged(self.pressed-x - self.mouse-x); }
            scroll-event(e) => { root.scrolled(e.delta-y + e.delta-x); accept }
        }
        keys := FocusScope {
            key-pressed(e) => { root.key(e.text); accept }
        }
    }
}

/// A colored picture with its number, in one of four shapes.
fn sample_cover(index: usize) -> CoverImage {
    let (w, h) =
        [(1280, 720), (720, 1280), (1280, 536), (1280, 1280)][[0, 0, 1, 0, 2, 0, 3][index % 7]];
    let hue = |shift: f32| {
        let a = (index as f32 * 0.618 + shift) * std::f32::consts::TAU;
        [a.sin(), (a + 2.1).sin(), (a + 4.2).sin()].map(|c| 128.0 + 90.0 * c)
    };
    let (top, bottom) = (hue(0.0), hue(0.22));
    let mut rgba = Vec::with_capacity(w * h * 4);
    let size = w.min(h) / 12;
    let text = (index + 1).to_string();
    let left = (w as i64 - (text.len() * size * 4 - size) as i64) / 2;
    for y in 0..h {
        let t = y as f32 / h as f32;
        for x in 0..w {
            let stripe = if (x + y) / 40 % 2 == 0 { 1.0 } else { 0.9 };
            let (cx, cy) = (x as i64 - left, y as i64 - (h as i64 - 5 * size as i64) / 2);
            let lit = cx >= 0 && cy >= 0 && {
                let (col, row) = (cx as usize / size, cy as usize / size);
                text.as_bytes().get(col / 4).is_some_and(|d| {
                    const DIGITS: [u16; 10] = [
                        0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111,
                        0o75757, 0o75717,
                    ];
                    row < 5
                        && col % 4 < 3
                        && DIGITS[(d - b'0') as usize] >> (14 - row * 3 - col % 4) & 1 == 1
                })
            };
            for c in 0..3 {
                let color = (top[c] * (1.0 - t) + bottom[c] * t) * stripe;
                rgba.push(if lit { 245 } else { color as u8 });
            }
            rgba.push(255);
        }
    }
    CoverImage::new(w as u32, h as u32, rgba)
}

struct State {
    flow: CoverFlow,
    renderer: Option<CoverRenderer>,
    loader: Loader<usize>,
    times: FrameTimes,
    last_frame: Option<Instant>,
    /// Slowest time spent preparing one frame on the processor.
    worst_work: Duration,
    /// Frames drawn while the picture of the middle cover was not ready.
    blank_middle: usize,
    drawn: usize,
}

impl State {
    fn draw(
        &mut self,
        app: &FlowWindow,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
    ) -> video_hub::error::Result<()> {
        let now = Instant::now();
        if self.flow.is_moving() {
            let last = self.last_frame.replace(now).unwrap_or(now);
            self.flow.advance(now - last);
            self.times.frame(now);
        }
        // Forget the time once it stops, or the next movement would start with a jump.
        if !self.flow.is_moving() {
            self.last_frame = None;
            self.times.pause();
        }
        let renderer = self
            .renderer
            .get_or_insert_with(|| CoverRenderer::new(device, queue, BACKGROUND));
        let position = self.flow.position();
        let mut wanted = CoverRenderer::wanted(position, COVERS);
        let mut uploads = 0;
        while uploads < UPLOADS_PER_FRAME {
            let Some((index, image)) = self.loader.take_ready() else {
                break;
            };
            if let (Some(image), true) = (image, wanted.contains(&index)) {
                renderer.add(device, queue, index, &image);
                uploads += 1;
            }
        }
        self.drawn += 1;
        self.blank_middle += !renderer.has(position.round() as usize) as usize;
        wanted.retain(|i| !renderer.has(*i));
        self.loader.want(wanted.into_iter().map(|i| (i, i)));
        if let Some(image) = renderer.render(device, queue, size, position, COVERS)? {
            app.set_covers(image);
        }
        self.worst_work = self.worst_work.max(now.elapsed());
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).cloned()
    };
    let file = args.first().filter(|a| !a.starts_with("--"));
    let file = file.map(|f| support::video_file(f)).transpose()?;
    let measure: Option<u64> = option("--measure").map(|s| s.parse()).transpose()?;
    let draw_size = option("--draw").and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    });

    pipeline::init()?;
    support::choose_drawing()?;
    let app = FlowWindow::new()?;
    let redraw = {
        let weak = app.as_weak();
        move || {
            let _ = weak.upgrade_in_event_loop(|app| app.window().request_redraw());
        }
    };
    let mut flow = CoverFlow::default();
    flow.reset(COVERS, COVERS / 2);
    let state = Rc::new(RefCell::new(State {
        flow,
        renderer: None,
        loader: Loader::new(|i| Some(sample_cover(i)), redraw.clone()),
        times: FrameTimes::default(),
        last_frame: None,
        worst_work: Duration::ZERO,
        blank_middle: 0,
        drawn: 0,
    }));

    let stats = Rc::new(RefCell::new(PlaybackStats::default()));
    let sink = VideoSink::new(redraw)?;
    let (events, player_events) = mpsc::channel();
    let pipeline = Rc::new(Pipeline::new(&sink, move |e| {
        let _ = events.send(e);
    })?);
    pipeline.set_muted(true);
    if let Some(file) = &file {
        app.set_playing(true);
        pipeline.open(file)?;
    }

    app.window().set_rendering_notifier({
        let (state, stats, sink, pipeline) =
            (state.clone(), stats.clone(), sink.clone(), pipeline.clone());
        let weak = app.as_weak();
        let mut importer = FrameImporter::default();
        move |phase, api| {
            let Some(app) = weak.upgrade() else { return };
            match phase {
                RenderingState::BeforeRendering => {
                    let GraphicsAPI::WGPU30 { device, queue, .. } = api else {
                        return;
                    };
                    let window = app.window().size();
                    let size = draw_size.unwrap_or((window.width, window.height));
                    let mut result = state.borrow_mut().draw(&app, device, queue, size);
                    app.set_name(
                        format!("Sample video {}", state.borrow().flow.selected() + 1).into(),
                    );
                    if let Some(frame) = sink.take_latest() {
                        stats.borrow_mut().received(&frame);
                        result = result.and_then(|_| {
                            app.set_video(importer.import(frame, device, queue)?);
                            Ok(())
                        });
                    }
                    if let Err(e) = result {
                        stats.borrow_mut().ended = Some(format!("FAILED: {e}"));
                        let _ = slint::quit_event_loop();
                    }
                }
                RenderingState::AfterRendering => {
                    stats.borrow_mut().shown(pipeline.running_time());
                    if state.borrow().flow.is_moving() {
                        app.window().request_redraw();
                    }
                }
                _ => {}
            }
        }
    })?;

    // Each input changes the movement and asks for a frame.
    let act = {
        let (state, weak) = (state.clone(), app.as_weak());
        move |change: &dyn Fn(&mut CoverFlow, f32)| {
            let Some(app) = weak.upgrade() else { return };
            let height = app.window().size().height as f32 / app.window().scale_factor();
            change(&mut state.borrow_mut().flow, height);
            app.window().request_redraw();
        }
    };
    let input = act.clone();
    app.on_pressed(move || input(&|f, _| f.press()));
    let input = act.clone();
    app.on_dragged(move |x| {
        input(&|f, height| f.drag((x / drag_distance(height)) as f64, Instant::now()))
    });
    let input = act.clone();
    app.on_released(move || input(&|f, _| f.release(Instant::now())));
    let input = act.clone();
    app.on_scrolled(move |by| input(&|f, _| step(f, if by > 0.0 { -1 } else { 1 })));
    let (input, weak) = (act.clone(), app.as_weak());
    app.on_key(move |key| {
        use slint::platform::Key;
        let is = |k: Key| key == slint::SharedString::from(k);
        if is(Key::Escape) {
            let _ = slint::quit_event_loop();
        } else if key.eq_ignore_ascii_case("x") {
            let app = weak.unwrap();
            app.window().set_maximized(!app.window().is_maximized());
        }
        input(&|f, _| match () {
            _ if is(Key::LeftArrow) => step(f, -1),
            _ if is(Key::RightArrow) => step(f, 1),
            _ if is(Key::Home) => f.go_to(0),
            _ if is(Key::End) => f.go_to(COVERS - 1),
            _ => {}
        });
    });

    app.show()?;

    let failures = Rc::new(RefCell::new(0));
    let started = Instant::now();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(8), {
        let (state, stats, pipeline, failures) = (
            state.clone(),
            stats.clone(),
            pipeline.clone(),
            failures.clone(),
        );
        let weak = app.as_weak();
        let mut playing = false;
        let mut script = Script::default();
        move || {
            let Some(app) = weak.upgrade() else { return };
            while let Ok(event) = player_events.try_recv() {
                match event {
                    PlayerEvent::Ready if !playing => {
                        playing = true;
                        let _ = pipeline.play();
                    }
                    PlayerEvent::Ready | PlayerEvent::Tracks | PlayerEvent::ClockLost => {}
                    PlayerEvent::Ended => stats.borrow_mut().ended = Some("reached the end".into()),
                    PlayerEvent::Failed(why) => {
                        stats.borrow_mut().ended = Some(format!("FAILED: {why}"))
                    }
                }
            }
            let Some(seconds) = measure else { return };
            // Two seconds to open and maximize, then the script runs.
            let Some(at) = started.elapsed().checked_sub(Duration::from_secs(2)) else {
                app.window().set_maximized(true);
                state.borrow_mut().times = FrameTimes::default();
                state.borrow_mut().worst_work = Duration::ZERO;
                state.borrow_mut().blank_middle = 0;
                state.borrow_mut().drawn = 0;
                return;
            };
            if at.as_secs() >= seconds {
                let _ = slint::quit_event_loop();
                return;
            }
            let position = state.borrow().flow.position();
            if let Some(problem) = script.run(app.window(), at, position) {
                println!("{problem}");
                *failures.borrow_mut() += problem.starts_with("FAIL") as usize;
            }
        }
    });

    slint::run_event_loop()?;
    let decoders = pipeline.decoders();
    pipeline.stop()?;
    let state = state.borrow();
    let size = app.window().size();
    println!(
        "window {}x{}, covers drawn at {:?}",
        size.width,
        size.height,
        draw_size.unwrap_or((size.width, size.height))
    );
    if let Some((average, slowest)) = state.times.rates() {
        println!(
            "covers moving: {} frames, average {average:.1} fps, slowest 1% {slowest:.1} fps, longest preparation {:.1} ms",
            state.times.count(),
            state.worst_work.as_secs_f64() * 1000.0
        );
        println!(
            "middle cover not loaded in {} of {} frames",
            state.blank_middle, state.drawn
        );
    }
    if file.is_some() {
        stats.borrow().print(&decoders);
    }
    if measure.is_some() {
        println!("grab checks failed: {}", failures.borrow());
    }
    Ok(())
}

fn step(flow: &mut CoverFlow, by: i64) {
    let to = flow.selected() as i64 + by;
    flow.go_to(to.max(0) as usize);
}

/// Repeats flicks, catches, and key presses through real window events.
#[derive(Default)]
struct Script {
    cycle: u64,
    phase: usize,
    caught: f64,
}

impl Script {
    /// Returns a line to print after each check that grabbing stops the covers.
    fn run(&mut self, window: &slint::Window, at: Duration, position: f64) -> Option<String> {
        const CYCLE: u64 = 3200;
        let ms = at.as_millis() as u64;
        if ms / CYCLE != self.cycle {
            (self.cycle, self.phase) = (ms / CYCLE, 0);
        }
        let t = ms % CYCLE;
        let size = window.size().to_logical(window.scale_factor());
        // Five cycles to the right, then five back.
        let way = if (self.cycle / 5).is_multiple_of(2) {
            -1.0
        } else {
            1.0
        };
        let spot = |x: f32| LogicalPosition::new(size.width * x, size.height * 0.5);
        let button = PointerEventButton::Left;
        let send = |event| {
            let _ = window.dispatch_event_with_result(event);
        };
        match (self.phase, t) {
            (0, _) => {
                send(WindowEvent::PointerPressed {
                    position: spot(0.5),
                    button,
                });
                self.phase = 1;
            }
            // A fast flick over 90 ms.
            (1, 0..90) => send(WindowEvent::PointerMoved {
                position: spot(0.5 + way * 0.4 * t as f32 / 90.0),
            }),
            (1, _) => {
                send(WindowEvent::PointerReleased {
                    position: spot(0.5 + way * 0.4),
                    button,
                });
                self.phase = 2;
            }
            // Catch it in the middle of the glide.
            (2, 300..) => {
                send(WindowEvent::PointerPressed {
                    position: spot(0.5),
                    button,
                });
                self.caught = position;
                self.phase = 3;
            }
            (3, 450..) => {
                self.phase = 4;
                let moved = (position - self.caught).abs();
                let ok = moved < 0.35;
                return Some(format!(
                    "{} caught at {:.2}, moved {moved:.2} after the press",
                    if ok { "PASS" } else { "FAIL" },
                    self.caught
                ));
            }
            // Drag slowly while held, then let go and flick again.
            (4, 450..1100) => send(WindowEvent::PointerMoved {
                position: spot(0.5 + way * 0.25 * (t - 450) as f32 / 650.0),
            }),
            (4, _) => {
                send(WindowEvent::PointerReleased {
                    position: spot(0.5 + way * 0.25),
                    button,
                });
                self.phase = 5;
            }
            // Then five scroll steps.
            (n @ 5..10, _) if t >= 1800 + (n as u64 - 5) * 120 => {
                send(WindowEvent::PointerScrolled {
                    position: spot(0.5),
                    delta_x: 0.0,
                    delta_y: way * 60.0,
                });
                self.phase += 1;
            }
            _ => {}
        }
        None
    }
}
