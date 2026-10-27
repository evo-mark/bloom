//! Inertial scrolling (Settings → Controls → Mouse): a touchpad scroll
//! carries on after the fingers lift, slowing to a stop, as on a phone.
//!
//! The platform says when a gesture starts and when the fingers lift
//! (`TouchPhase::Started` / `Ended`; on Wayland that's `axis_stop`, which
//! Bloom's gpui patch passes on). How fast the fingers were moving just
//! before they lifted is how fast the scroll carries on; it then slows
//! exponentially. Wheels (whole lines) never fling.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, point, px};

/// Only movement this recent counts towards the speed at release.
const WINDOW: Duration = Duration::from_millis(100);
/// How quickly a fling slows: its speed falls to about a third each
/// this long.
const TIME_CONSTANT: f32 = 0.325;
/// Slower than this (pixels a second) isn't a fling, at release; and a
/// fling slowing past it stops.
const MIN_SPEED: f32 = 60.;
/// Fastest a fling starts (pixels a second).
const MAX_SPEED: f32 = 8000.;

#[derive(Debug, Default)]
pub(super) struct Inertia {
    /// The gesture's recent movement, newest last.
    samples: VecDeque<(Instant, Point<Pixels>)>,
    fling: Option<Fling>,
}

#[derive(Debug, Clone, Copy)]
struct Fling {
    /// Pixels a second, either way.
    velocity: (f32, f32),
    /// When it was last moved on.
    at: Instant,
}

impl Inertia {
    /// A scroll event at `now`. True if it set off a fling.
    pub fn scroll(&mut self, ev: &ScrollEvent, now: Instant) -> bool {
        let ScrollDelta::Pixels(delta) = ev.delta else {
            // A wheel: no flinging, and it stops one.
            self.stop();
            return false;
        };
        match ev.touch_phase {
            TouchPhase::Started => {
                self.stop();
                self.samples.push_back((now, delta));
            }
            TouchPhase::Moved => {
                // Fingers moving again: they've caught it.
                self.fling = None;
                self.samples.push_back((now, delta));
                while self
                    .samples
                    .front()
                    .is_some_and(|(at, _)| now.duration_since(*at) > WINDOW)
                {
                    self.samples.pop_front();
                }
            }
            TouchPhase::Ended => {
                self.fling = release_velocity(&self.samples, now)
                    .map(|velocity| Fling { velocity, at: now });
                self.samples.clear();
                return self.fling.is_some();
            }
            TouchPhase::Cancelled => self.stop(),
        }
        false
    }

    pub fn stop(&mut self) {
        self.samples.clear();
        self.fling = None;
    }

    pub fn flinging(&self) -> bool {
        self.fling.is_some()
    }

    /// Move a fling on to `now`, scrolling `handle`. True while it's
    /// still going.
    pub fn fling(&mut self, handle: &gpui::ScrollHandle, now: Instant) -> bool {
        let Some(by) = self.step(now) else {
            return false;
        };
        let (offset, max) = (handle.offset(), handle.max_offset());
        let to = clamp_offset(offset, by, max);
        handle.set_offset(to);
        // Up against the end: nowhere further to go.
        if to == offset {
            self.stop();
        }
        self.flinging()
    }

    /// How far to scroll by now, since the last step (`None` once the
    /// fling's over).
    pub fn step(&mut self, now: Instant) -> Option<Point<Pixels>> {
        let fling = self.fling.as_mut()?;
        let dt = now.saturating_duration_since(fling.at).as_secs_f32();
        fling.at = now;
        // Exactly the distance the slowing speed covers in `dt` (so a slow
        // frame doesn't change where it ends up).
        let decay = (-dt / TIME_CONSTANT).exp();
        let travel = TIME_CONSTANT * (1. - decay);
        let (vx, vy) = fling.velocity;
        let moved = point(px(vx * travel), px(vy * travel));
        fling.velocity = (vx * decay, vy * decay);
        if vx.hypot(vy) * decay < MIN_SPEED {
            self.fling = None;
        }
        Some(moved)
    }
}

/// The speed the fingers were moving at as they lifted (at `now`): their
/// movement over the last [`WINDOW`], if it adds up to a fling.
fn release_velocity(
    samples: &VecDeque<(Instant, Point<Pixels>)>,
    now: Instant,
) -> Option<(f32, f32)> {
    let recent: Vec<_> = samples
        .iter()
        .filter(|(at, _)| now.duration_since(*at) <= WINDOW)
        .collect();
    // The first sample's movement happened before it: the time it took is
    // unknown, so it only marks where timing starts.
    let (first, last) = (recent.first()?, recent.last()?);
    let span = last.0.duration_since(first.0).as_secs_f32();
    if recent.len() < 2 || span <= 0. {
        return None;
    }
    let (dx, dy) = recent[1..].iter().fold((0., 0.), |(x, y), (_, d)| {
        (x + f32::from(d.x), y + f32::from(d.y))
    });
    let (vx, vy) = (dx / span, dy / span);
    let speed = vx.hypot(vy);
    if speed < MIN_SPEED {
        return None;
    }
    let scale = (MAX_SPEED / speed).min(1.);
    Some((vx * scale, vy * scale))
}

/// `offset` moved by `by`, kept within a scroll area's range (offsets run
/// from 0 down to minus `max`).
pub(super) fn clamp_offset(
    offset: Point<Pixels>,
    by: Point<Pixels>,
    max: Point<Pixels>,
) -> Point<Pixels> {
    let clamp = |v: Pixels, max: Pixels| v.min(px(0.)).max(-max.max(px(0.)));
    point(clamp(offset.x + by.x, max.x), clamp(offset.y + by.y, max.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn event(dy: f32, phase: TouchPhase) -> ScrollEvent {
        ScrollEvent {
            position: point(px(0.), px(0.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: phase,
            ..Default::default()
        }
    }

    /// A swipe of `steps` events `dy` apart, 10ms apart, from `start`;
    /// returns when it ended.
    fn swipe(inertia: &mut Inertia, start: Instant, dy: f32, steps: u32) -> Instant {
        let ms = |n: u32| start + Duration::from_millis(u64::from(n) * 10);
        inertia.scroll(&event(dy, TouchPhase::Started), start);
        for i in 1..steps {
            inertia.scroll(&event(dy, TouchPhase::Moved), ms(i));
        }
        ms(steps)
    }

    #[test]
    fn a_swipe_carries_on_and_slows_to_a_stop() {
        let mut inertia = Inertia::default();
        let start = Instant::now();
        let end = swipe(&mut inertia, start, -20., 8);
        assert!(inertia.scroll(&event(0., TouchPhase::Ended), end));
        // 20px every 10ms: 2000px a second, downwards.
        let first = inertia.step(end + Duration::from_millis(16)).unwrap();
        assert!(first.y < px(-25.) && first.y > px(-35.), "{first:?}");
        let mut total = first.y;
        let mut at = end + Duration::from_millis(16);
        let mut last = first.y;
        loop {
            at += Duration::from_millis(16);
            let Some(step) = inertia.step(at) else {
                break;
            };
            assert!(step.y >= last, "slows down");
            last = step.y;
            total += step.y;
        }
        // About speed × time constant in all.
        assert!(total < px(-550.) && total > px(-700.), "{total:?}");
        assert!(!inertia.flinging());
    }

    #[test]
    fn stopping_before_lifting_doesnt_fling() {
        let mut inertia = Inertia::default();
        let start = Instant::now();
        let end = swipe(&mut inertia, start, -20., 8);
        // Held still for a moment before lifting.
        let lift = end + Duration::from_millis(200);
        assert!(!inertia.scroll(&event(0., TouchPhase::Ended), lift));
    }

    #[test]
    fn touching_again_or_a_wheel_stops_it() {
        let mut inertia = Inertia::default();
        let start = Instant::now();
        let end = swipe(&mut inertia, start, 15., 6);
        assert!(inertia.scroll(&event(0., TouchPhase::Ended), end));
        inertia.scroll(&event(1., TouchPhase::Started), end);
        assert!(!inertia.flinging());

        let end = swipe(&mut inertia, end, 15., 6);
        assert!(inertia.scroll(&event(0., TouchPhase::Ended), end));
        let wheel = ScrollEvent {
            delta: ScrollDelta::Lines(point(0., 1.)),
            ..Default::default()
        };
        inertia.scroll(&wheel, end);
        assert!(inertia.step(end + Duration::from_millis(16)).is_none());
    }

    #[test]
    fn frame_rate_doesnt_change_the_distance() {
        let run = |frame_ms: u64| {
            let mut inertia = Inertia::default();
            let start = Instant::now();
            let end = swipe(&mut inertia, start, -30., 8);
            inertia.scroll(&event(0., TouchPhase::Ended), end);
            let mut at = end;
            let mut total = 0.;
            loop {
                at += Duration::from_millis(frame_ms);
                match inertia.step(at) {
                    Some(step) => total += f32::from(step.y),
                    None => break total,
                }
            }
        };
        let (smooth, choppy) = (run(8), run(50));
        assert!((smooth - choppy).abs() < 30., "{smooth} vs {choppy}");
    }

    #[test]
    fn offsets_stay_in_range() {
        let max = point(px(0.), px(500.));
        let at = |y: f32| point(px(0.), px(y));
        assert_eq!(clamp_offset(at(-490.), at(-30.), max), at(-500.));
        assert_eq!(clamp_offset(at(-10.), at(30.), max), at(0.));
        assert_eq!(clamp_offset(at(-100.), at(-30.), max), at(-130.));
    }
}
