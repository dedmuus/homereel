pub mod loader;
pub mod renderer;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How fast the spring closes in, per second. It settles within 1% in 350 ms.
const SNAP: f64 = 19.0;
/// The slowest spring, used after a flick, so covers slow down gently.
const GLIDE: f64 = 9.0;
/// After a flick, speed halves every 150 ms. This is the distance covered per unit of speed.
const FLICK_REACH: f64 = 0.150 / std::f64::consts::LN_2;
/// Only the last part of a drag decides how fast the flick is.
const FLICK_WINDOW: Duration = Duration::from_millis(80);

/// Where the row of covers is and how it moves. Positions count covers: 2.0 has the third cover
/// in the middle. Every movement starts from what is on screen, so it can always be interrupted.
#[derive(Default)]
pub struct CoverFlow {
    count: usize,
    position: f64,
    /// Covers per second.
    velocity: f64,
    motion: Motion,
}

#[derive(Default)]
enum Motion {
    #[default]
    Still,
    Spring {
        target: f64,
        stiffness: f64,
    },
    Drag {
        from: f64,
        recent: VecDeque<(Instant, f64)>,
    },
}

impl CoverFlow {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            ..Default::default()
        }
    }

    pub fn position(&self) -> f64 {
        self.position
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// True while a new frame is needed.
    pub fn is_moving(&self) -> bool {
        !matches!(self.motion, Motion::Still)
    }

    /// The cover that is in the middle, or will be when the movement ends.
    pub fn selected(&self) -> usize {
        let place = match self.motion {
            Motion::Spring { target, .. } => target,
            _ => self.position,
        };
        self.nearest(place) as usize
    }

    /// Changes the list, and shows `selected` without moving.
    pub fn reset(&mut self, count: usize, selected: usize) {
        *self = Self::new(count);
        self.position = self.nearest(selected as f64);
    }

    pub fn go_to(&mut self, index: usize) {
        self.spring_to(self.nearest(index as f64));
    }

    /// Shows `index` at once, for when Windows animations are turned off.
    pub fn jump_to(&mut self, index: usize) {
        self.reset(self.count, index);
    }

    pub fn press(&mut self) {
        self.velocity = 0.0;
        self.motion = Motion::Drag {
            from: self.position,
            recent: VecDeque::new(),
        };
    }

    /// `covers` is the distance since the press. Positive shows later covers.
    pub fn drag(&mut self, covers: f64, now: Instant) {
        let last = self.last();
        let Motion::Drag { from, recent } = &mut self.motion else {
            return;
        };
        let wanted = *from + covers;
        let inside = wanted.clamp(0.0, last);
        self.position = inside + resist(wanted - inside);
        recent.push_back((now, self.position));
        while recent.len() > 2 && now - recent[0].0 > FLICK_WINDOW {
            recent.pop_front();
        }
    }

    /// Lands on the cover the flick was heading for.
    pub fn release(&mut self, now: Instant) {
        let Motion::Drag { recent, .. } = &self.motion else {
            return;
        };
        self.velocity = match (recent.front(), recent.back()) {
            (Some(a), Some(b)) if b.0 > a.0 && now - b.0 < FLICK_WINDOW => {
                (b.1 - a.1) / (b.0 - a.0).as_secs_f64()
            }
            _ => 0.0,
        };
        self.spring_to(self.nearest(self.position + self.velocity * FLICK_REACH));
    }

    pub fn advance(&mut self, elapsed: Duration) {
        let Motion::Spring { target, stiffness } = self.motion else {
            return;
        };
        let t = elapsed.as_secs_f64();
        let gap = self.position - target;
        let c = self.velocity + stiffness * gap;
        let fade = (-stiffness * t).exp();
        self.position = target + (gap + c * t) * fade;
        self.velocity = (self.velocity - stiffness * c * t) * fade;
        if (self.position - target).abs() < 0.0005 && self.velocity.abs() < 0.01 {
            self.position = target;
            self.velocity = 0.0;
            self.motion = Motion::Still;
        }
    }

    fn last(&self) -> f64 {
        self.count.saturating_sub(1) as f64
    }

    fn nearest(&self, position: f64) -> f64 {
        position.round().clamp(0.0, self.last())
    }

    fn spring_to(&mut self, target: f64) {
        let gap = target - self.position;
        let toward = if gap == 0.0 { 0.0 } else { self.velocity / gap };
        if gap == 0.0 {
            // Already there, and anything faster would only shoot past.
            self.velocity = 0.0;
        }
        // For a long glide, twice the ratio starts at the flick's speed and only slows down.
        // It must never be below the ratio itself, or the spring would shoot past the cover.
        let stiffness = if gap.abs() > 1.0 && toward > 0.0 {
            (2.0 * toward).clamp(GLIDE, SNAP)
        } else {
            SNAP
        };
        self.motion = Motion::Spring {
            target,
            stiffness: stiffness.max(toward),
        };
    }
}

/// Past either end the covers follow less and less, up to about half a cover.
fn resist(past: f64) -> f64 {
    past * 0.5 / (1.0 + past.abs())
}
