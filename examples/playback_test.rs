//! Build step 1: does 4K video play inside a see-through, click-through Slint window?
//!
//! cargo run --release --example playback_test -- "<file>" [--seconds N] [--window-check] [--sound]
//!
//! Keys: O 60% opacity, T pin, F fullscreen, X maximize, Esc exit. Ctrl+Alt+P unpins.
//! It is silent unless --sound is given. The sound clock still runs, so timing is unaffected.
//! --window-check puts a plain window underneath and tests the pin and opacity by itself.

#[path = "support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::WindowLevel;
use slint::{ComponentHandle, GraphicsAPI, RenderingState, Timer, TimerMode};
use support::PlaybackStats;
use video_hub::platform::hotkeys;
use video_hub::platform::overlay::Overlay;
use video_hub::player::PlayerEvent;
use video_hub::player::pipeline::{self, Pipeline};
use video_hub::player::video_sink::{FrameImporter, VideoSink};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};

slint::slint! {
    #[edition = "1.19"]
    export component TestWindow inherits Window {
        in property <image> frame;
        callback key(string);
        title: "Video Hub playback test";
        background: black;
        preferred-width: 1280px;
        preferred-height: 720px;
        forward-focus: keys;
        keys := FocusScope {
            key-pressed(event) => { root.key(event.text); accept }
            Image {
                width: 100%;
                height: 100%;
                source: root.frame;
                image-fit: contain;
            }
        }
    }
    export component UnderWindow inherits Window {
        title: "Video Hub test: window underneath";
        background: #00c040;
        preferred-width: 1280px;
        preferred-height: 720px;
    }
}

struct Windowing {
    overlay: Overlay,
    opacity: u8,
    pinned: bool,
}

impl Windowing {
    fn pin(&mut self, app: &TestWindow, on: bool) {
        self.pinned = on;
        let level = if on {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        app.window()
            .with_winit_window(|w| w.set_window_level(level));
        report(self.overlay.set_click_through(on));
    }

    fn opacity(&mut self, percent: u8) {
        self.opacity = percent;
        report(self.overlay.set_opacity(percent));
    }
}

fn report(result: video_hub::error::Result<()>) {
    if let Err(e) = result {
        println!("{e}");
    }
}

fn hwnd(window: &slint::Window) -> Option<HWND> {
    window.with_winit_window(|w| match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    })?
}

/// The top-level window a click at the middle of `window` would reach.
fn click_target(window: &slint::Window) -> HWND {
    let (pos, size) = (window.position(), window.size());
    let middle = POINT {
        x: pos.x + size.width as i32 / 2,
        y: pos.y + size.height as i32 / 2,
    };
    // SAFETY: plain queries that accept any point or window.
    unsafe { GetAncestor(WindowFromPoint(middle), GA_ROOT) }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = support::video_file(args.first().ok_or("give a video file")?)?;
    let seconds = args
        .iter()
        .position(|a| a == "--seconds")
        .and_then(|i| args.get(i + 1))
        .map_or(Ok(300), |s| s.parse())?;
    let window_check = args.iter().any(|a| a == "--window-check");

    pipeline::init()?;
    support::choose_drawing()?;

    let app = TestWindow::new()?;
    let under = UnderWindow::new()?;
    let stats = Rc::new(RefCell::new(PlaybackStats::default()));
    let windowing: Rc<RefCell<Option<Windowing>>> = Rc::default();

    let weak = app.as_weak();
    let sink = VideoSink::new(move || {
        let _ = weak.upgrade_in_event_loop(|app| app.window().request_redraw());
    })?;
    let (ready, is_ready) = std::sync::mpsc::channel();
    let weak = app.as_weak();
    let ended = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let pipeline = Rc::new(Pipeline::new(&sink, {
        let ended = ended.clone();
        move |event| {
            let text = match event {
                PlayerEvent::Ready => {
                    let _ = ready.send(());
                    return;
                }
                PlayerEvent::Ended => "reached the end".to_string(),
                PlayerEvent::Failed(why) => format!("FAILED: {why}"),
                PlayerEvent::Tracks | PlayerEvent::ClockLost => return,
            };
            ended.lock().unwrap().get_or_insert(text);
            let _ = weak.upgrade_in_event_loop(|_| {
                let _ = slint::quit_event_loop();
            });
        }
    })?);

    pipeline.set_muted(!args.iter().any(|a| a == "--sound"));

    app.window().set_rendering_notifier({
        let (stats, sink, pipeline) = (stats.clone(), sink.clone(), pipeline.clone());
        let weak = app.as_weak();
        let mut importer = FrameImporter::default();
        move |state, api| match state {
            RenderingState::BeforeRendering => {
                let GraphicsAPI::WGPU30 { device, queue, .. } = api else {
                    return;
                };
                let (Some(frame), Some(app)) = (sink.take_latest(), weak.upgrade()) else {
                    return;
                };
                let mut stats = stats.borrow_mut();
                stats.received(&frame);
                match importer.import(frame, device, queue) {
                    Ok(image) => app.set_frame(image),
                    Err(e) => {
                        stats.ended = Some(format!("FAILED: {e}"));
                        let _ = slint::quit_event_loop();
                    }
                }
            }
            RenderingState::AfterRendering => {
                stats.borrow_mut().shown(pipeline.running_time());
            }
            _ => {}
        }
    })?;

    app.on_key({
        let (windowing, weak) = (windowing.clone(), app.as_weak());
        move |key| {
            let (Some(app), mut slot) = (weak.upgrade(), windowing.borrow_mut()) else {
                return;
            };
            let Some(w) = slot.as_mut() else { return };
            match key.to_lowercase().as_str() {
                "o" => {
                    let next = if w.opacity == 100 { 60 } else { 100 };
                    w.opacity(next);
                }
                "t" => w.pin(&app, true),
                "f" => app.window().set_fullscreen(!app.window().is_fullscreen()),
                "x" => app.window().set_maximized(!app.window().is_maximized()),
                "\u{1b}" => {
                    let _ = slint::quit_event_loop();
                }
                _ => {}
            }
        }
    });

    let (unpin, unpin_asked) = std::sync::mpsc::channel();
    let shortcut = hotkeys::on_unpin_shortcut(move || {
        let _ = unpin.send(());
    });
    if let Err(e) = &shortcut {
        println!("{e}");
    }

    if window_check {
        under.show()?;
    }
    app.show()?;

    // Runs about ten times a second: attaches to the window once it exists, then drives the test.
    let started = Instant::now();
    let timer = Timer::default();
    let failures = Rc::new(RefCell::new(0));
    timer.start(TimerMode::Repeated, Duration::from_millis(100), {
        let (windowing, pipeline, failures) =
            (windowing.clone(), pipeline.clone(), failures.clone());
        let (weak, under) = (app.as_weak(), under.as_weak());
        let mut playing = false;
        let mut step = 0;
        let mut wait_until = Duration::from_secs(3);
        move || {
            let (Some(app), Some(under)) = (weak.upgrade(), under.upgrade()) else {
                return;
            };
            let mut slot = windowing.borrow_mut();
            if slot.is_none() {
                let Some(handle) = hwnd(app.window()) else {
                    return;
                };
                match Overlay::attach(handle) {
                    Ok(overlay) => {
                        *slot = Some(Windowing {
                            overlay,
                            opacity: 100,
                            pinned: false,
                        })
                    }
                    Err(e) => println!("{e}"),
                }
                report(pipeline.open(&file));
                return;
            }
            if is_ready.try_recv().is_ok() && !std::mem::replace(&mut playing, true) {
                report(pipeline.play());
            }
            let w = slot.as_mut().expect("attached above");
            if unpin_asked.try_recv().is_ok() {
                w.pin(&app, false);
                println!("unpinned with Ctrl+Alt+P");
            }
            if started.elapsed() > Duration::from_secs(seconds) {
                let _ = slint::quit_event_loop();
            }
            if !window_check || started.elapsed() < wait_until {
                return;
            }
            // Each entry changes something, then the next tick after the pause checks the result.
            wait_until = started.elapsed() + Duration::from_millis(1500);
            let window = app.window();
            let check = |name: &str, layered: bool, through: bool| {
                let styles = w.overlay.styles();
                let target = click_target(window);
                let reaches_under = Some(target) == hwnd(under.window());
                let reaches_self = Some(target) == hwnd(window);
                let ok = styles == (layered, through)
                    && if through { !reaches_self } else { reaches_self };
                if !ok {
                    *failures.borrow_mut() += 1;
                }
                println!(
                    "{} {name}: layered={} click-through={} click reaches {}",
                    if ok { "PASS" } else { "FAIL" },
                    styles.0,
                    styles.1,
                    if reaches_self {
                        "the player"
                    } else if reaches_under {
                        "the window underneath"
                    } else {
                        "another window"
                    },
                );
            };
            match step {
                0 => {
                    under.window().set_position(window.position());
                    under.window().set_size(window.size());
                    window.with_winit_window(|w| w.focus_window());
                }
                1 => {
                    check("start", false, false);
                    w.opacity(60);
                }
                2 => {
                    check("60% opacity", true, false);
                    w.pin(&app, true);
                }
                3 => {
                    check("pinned", true, true);
                    window.set_maximized(true);
                }
                4 => {
                    check("pinned, maximized", true, true);
                    window.set_maximized(false);
                    window.set_fullscreen(true);
                }
                5 => {
                    check("pinned, fullscreen", true, true);
                    window.set_fullscreen(false);
                }
                6 => {
                    check("pinned, back to a window", true, true);
                    w.pin(&app, false);
                }
                7 => {
                    check("unpinned", true, false);
                    w.pin(&app, true);
                }
                _ => {}
            }
            step += 1;
        }
    });

    slint::run_event_loop()?;
    let decoders = pipeline.decoders();
    pipeline.stop()?;

    let mut stats = stats.take();
    stats.ended = stats.ended.or_else(|| ended.lock().unwrap().take());
    stats.print(&decoders);
    if window_check {
        println!("window checks failed: {}", failures.borrow());
    }
    Ok(())
}
