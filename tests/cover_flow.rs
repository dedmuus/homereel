use std::time::{Duration, Instant};

use video_hub::cover_flow::CoverFlow;

const FRAME: Duration = Duration::from_micros(6944);

/// Runs to the end and gives every position on the way.
fn settle(flow: &mut CoverFlow) -> Vec<f64> {
    let mut path = Vec::new();
    while flow.is_moving() {
        flow.advance(FRAME);
        path.push(flow.position());
        assert!(path.len() < 2000, "never stops");
    }
    path
}

/// Drags at a steady speed for 100 ms and lets go. Speed is in covers per second.
fn flick(flow: &mut CoverFlow, speed: f64) {
    let start = Instant::now();
    flow.press();
    for ms in (0..=100).step_by(10) {
        flow.drag(
            speed * ms as f64 / 1000.0,
            start + Duration::from_millis(ms),
        );
    }
    flow.release(start + Duration::from_millis(101));
}

#[test]
fn a_flick_lands_on_a_cover_and_only_slows_down() {
    let mut flow = CoverFlow::new(200);
    flow.reset(200, 50);
    flick(&mut flow, 30.0);
    let from = flow.position();
    let path = settle(&mut flow);
    // 3 covers dragged, then 30 x 0.216 more.
    assert_eq!(flow.position(), 59.0);
    assert_eq!(flow.selected(), 59);
    let mut last_step = (path[0] - from) * 1.02;
    let mut last = from;
    for p in path {
        assert!(p - last >= -1e-9 && p - last <= last_step + 6e-4);
        (last_step, last) = (p - last, p);
    }
}

#[test]
fn the_spring_does_not_overshoot() {
    for (speed, middle) in [(0.0, 50), (2.0, 50), (12.0, 50), (80.0, 50), (-45.0, 50)] {
        let mut flow = CoverFlow::new(200);
        flow.reset(200, middle);
        flick(&mut flow, speed);
        let target = flow.selected() as f64;
        let side = (target - flow.position()).signum();
        for p in settle(&mut flow) {
            assert!(
                (target - p) * side >= -1e-6,
                "speed {speed}: {p} passed {target}"
            );
        }
    }
}

#[test]
fn one_step_settles_in_about_350_ms() {
    let mut flow = CoverFlow::new(10);
    flow.go_to(1);
    for _ in 0..(350_000 / 6944) {
        flow.advance(FRAME);
    }
    assert!((flow.position() - 1.0).abs() < 0.015);
}

#[test]
fn both_ends_stop() {
    let mut flow = CoverFlow::new(20);
    flick(&mut flow, -100.0);
    assert!(flow.position() > -0.6, "resists being pulled past the end");
    settle(&mut flow);
    assert_eq!(flow.position(), 0.0);
    flow.reset(20, 19);
    flick(&mut flow, 100.0);
    assert!(settle(&mut flow).iter().all(|p| *p < 19.6));
    assert_eq!(flow.position(), 19.0);
    flow.go_to(500);
    settle(&mut flow);
    assert_eq!(flow.position(), 19.0);
}

#[test]
fn grabbing_stops_it_where_it_is() {
    let mut flow = CoverFlow::new(200);
    flow.go_to(100);
    for _ in 0..10 {
        flow.advance(FRAME);
    }
    let caught = flow.position();
    assert!(caught > 1.0 && caught < 99.0);
    flow.press();
    flow.advance(FRAME);
    assert_eq!(flow.position(), caught);
    flow.release(Instant::now());
    settle(&mut flow);
    assert!((flow.position() - caught).abs() <= 0.5);
}

#[test]
fn an_empty_list_is_safe() {
    let mut flow = CoverFlow::new(0);
    flick(&mut flow, 20.0);
    flow.go_to(3);
    settle(&mut flow);
    assert_eq!((flow.position(), flow.selected()), (0.0, 0));
}
