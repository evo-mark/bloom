//! Inertial scrolling (Settings → Controls → Mouse): a touchpad scroll
//! carries on after the fingers lift, slowing to a stop, as on a phone.
//!
//! The platform says when a gesture starts and when the fingers lift
//! (`TouchPhase::Started` / `Ended`; on Wayland that's `axis_stop`, which
//! Bloom's gpui patch passes on). How fast the fingers were moving just
//! before they lifted is how fast the scroll carries on; it then slows
//! exponentially. Wheels (whole lines) never fling.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use gpui::{
    Context, Div, Global, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle,
    Stateful, TouchPhase, point, prelude::*, px,
};

use super::PlayerView;
use super::scrollbar::{Bar, Scrollbar};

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

/// The scrolled pages, lists and dialogs that fling (beyond the Music and
/// Videos pages and the queue, which keep their own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ScrollArea {
    Home,
    Recent,
    AudioCd,
    Playlists,
    Playlist,
    PlaylistPicker,
    SettingsSidebar,
    SettingsPage,
    SettingsOptions,
    Shortcuts,
    About,
    Discs,
    OpenSubtitles,
    AudioTracks,
    SubtitleTracks,
    /// An autocomplete field's suggestions.
    Autocomplete,
}

impl ScrollArea {
    /// Drawn as part of the page (by its own view, which isn't redrawn
    /// with everything else), rather than over it.
    fn on_page(self) -> bool {
        matches!(
            self,
            Self::Home | Self::Recent | Self::AudioCd | Self::Playlists | Self::Playlist
        )
    }
}

/// Each area drawn, its scroll position and its fling. An area not drawn
/// in a frame is forgotten, so it opens at the top next time, as before.
#[derive(Default)]
pub(super) struct Scrollers {
    areas: HashMap<ScrollArea, Scroller>,
}

#[derive(Default)]
struct Scroller {
    handle: ScrollHandle,
    inertia: Inertia,
    bar: Bar,
    /// Drawn in this frame.
    drawn: bool,
}

impl Global for Scrollers {}

impl Scrollers {
    /// `area`'s scroll position and scrollbar, for this frame.
    fn handle(&mut self, area: ScrollArea) -> (ScrollHandle, Bar) {
        let scroller = self.areas.entry(area).or_default();
        scroller.drawn = true;
        (scroller.handle.clone(), scroller.bar.clone())
    }

    /// Scroll `area` so its child `ix` shows, if it's drawn.
    pub fn reveal(&self, area: ScrollArea, ix: usize) {
        if let Some(s) = self.areas.get(&area) {
            s.handle.scroll_to_item(ix);
        }
    }

    /// A scroll over `area`. True if it set off a fling.
    fn scrolled(&mut self, area: ScrollArea, ev: &ScrollEvent) -> bool {
        self.areas
            .get_mut(&area)
            .is_some_and(|s| s.inertia.scroll(ev, Instant::now()))
    }

    fn stop(&mut self, area: ScrollArea) {
        if let Some(s) = self.areas.get_mut(&area) {
            s.inertia.stop();
        }
    }

    /// Before the page (`page`) or what's drawn over it is drawn again:
    /// forget its areas not drawn last time, and move their flings on.
    /// True while one's still going.
    pub fn end_frame(&mut self, page: bool) -> bool {
        self.areas
            .retain(|area, s| area.on_page() != page || std::mem::take(&mut s.drawn));
        let now = Instant::now();
        let mut flinging = false;
        for (_, scroller) in self.areas.iter_mut().filter(|(a, _)| a.on_page() == page) {
            if scroller.inertia.flinging() {
                flinging |= scroller.inertia.fling(&scroller.handle, now);
            }
        }
        flinging
    }
}

/// Inertial scrolling for a scrolled element (Settings → Controls → Mouse
/// → "Inertial scrolling"), and its scrollbar. Call it after adding the
/// element's children, so the scrollbar is drawn over them.
pub(super) trait Inertial {
    fn inertial(self, area: ScrollArea, cx: &mut Context<PlayerView>) -> Self;
}

impl Inertial for Stateful<Div> {
    fn inertial(self, area: ScrollArea, cx: &mut Context<PlayerView>) -> Self {
        let (handle, bar) = cx.default_global::<Scrollers>().handle(area);
        self.child(
            Scrollbar::new(handle.clone(), bar)
                .on_grab(move |cx| cx.default_global::<Scrollers>().stop(area)),
        )
        .track_scroll(&handle)
            .on_scroll(cx.listener(move |view, ev: &ScrollEvent, _, cx| {
                if view.inertial_scrolling() && cx.default_global::<Scrollers>().scrolled(area, ev)
                {
                    cx.notify();
                }
            }))
            // A press catches a fling.
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.default_global::<Scrollers>().stop(area);
            })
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
    fn areas_not_drawn_are_forgotten() {
        let mut scrollers = Scrollers::default();
        let at = point(px(0.), px(-120.));
        scrollers.handle(ScrollArea::Recent).0.set_offset(at);
        scrollers.handle(ScrollArea::Playlist);
        scrollers.handle(ScrollArea::About);
        assert!(!scrollers.end_frame(true));
        // Drawn again: where it was; the other wasn't, so it's gone.
        assert_eq!(scrollers.handle(ScrollArea::Recent).0.offset(), at);
        scrollers.end_frame(true);
        assert!(scrollers.areas.contains_key(&ScrollArea::Recent));
        assert!(!scrollers.areas.contains_key(&ScrollArea::Playlist));
        // Not drawn for a frame: forgotten (opens at the top next time).
        scrollers.end_frame(true);
        assert!(!scrollers.areas.contains_key(&ScrollArea::Recent));
        // What's over the page is kept until it's drawn without it.
        assert!(scrollers.areas.contains_key(&ScrollArea::About));
        scrollers.end_frame(false);
        scrollers.end_frame(false);
        assert!(scrollers.areas.is_empty());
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
