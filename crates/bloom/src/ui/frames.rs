//! Picks the video frame(s) to show on each screen refresh.
//!
//! Frames arrive a little ahead of their time. On every refresh the queue is
//! asked what the screen should show for the refresh interval about to be
//! displayed. With blending on, a refresh during which the film changes frame
//! shows a mix of both, weighted by how much of the refresh each covers.
//! That turns the uneven 2–3–2–3 cadence of 24 fps on a 60 Hz display into
//! even motion, without inventing in-between frames.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Frames further than this from their neighbour or from the clock are on
/// another timeline (seek, clip change).
const DISCONTINUITY: i64 = 90_000; // 1 s
/// Never hold more than this many frames.
const MAX_FRAMES: usize = 8;

/// What to draw: `base`, with `next` over it at the given opacity.
pub(super) struct Shown<I> {
    pub base: I,
    /// `base`'s PTS, 90 kHz.
    pub base_pts: i64,
    pub next: Option<(I, f32)>,
}

pub(super) struct FrameQueue<I> {
    /// (pts in 90 kHz ticks, image), oldest first.
    frames: VecDeque<(i64, I)>,
}

impl<I> Default for FrameQueue<I> {
    fn default() -> Self {
        Self {
            frames: VecDeque::new(),
        }
    }
}

impl<I: Clone> FrameQueue<I> {
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Add a frame; returns images no longer needed.
    pub fn push(&mut self, pts: i64, image: I) -> Vec<I> {
        let mut evicted = Vec::new();
        if let Some(&(last, _)) = self.frames.back()
            && (pts <= last || pts - last > DISCONTINUITY)
        {
            // New timeline: what's queued will never be due.
            evicted.extend(self.frames.drain(..).map(|(_, i)| i));
        }
        self.frames.push_back((pts, image));
        while self.frames.len() > MAX_FRAMES {
            evicted.extend(self.frames.pop_front().map(|(_, i)| i));
        }
        evicted
    }

    /// Remove everything; returns the images.
    pub fn clear(&mut self) -> Vec<I> {
        self.frames.drain(..).map(|(_, i)| i).collect()
    }

    /// What to show for the refresh starting at `t0` (pts ticks, `None`: no
    /// clock) and lasting `vsync` ticks. Returns it and the images no longer
    /// needed.
    pub fn pick(&mut self, t0: Option<i64>, vsync: i64, blend: bool) -> (Option<Shown<I>>, Vec<I>) {
        let mut evicted = Vec::new();
        let Some(&(first, _)) = self.frames.front() else {
            return (None, evicted);
        };
        let vsync = vsync.max(1);
        let t0 = t0.filter(|t| (first - t).abs() < DISCONTINUITY);
        let Some(t0) = t0 else {
            // Not synced to a clock (yet): the newest frame, as it comes.
            while self.frames.len() > 1 {
                evicted.extend(self.frames.pop_front().map(|(_, i)| i));
            }
            let (base_pts, base) = self.frames[0].clone();
            return (
                Some(Shown {
                    base,
                    base_pts,
                    next: None,
                }),
                evicted,
            );
        };

        // The frame on screen at the start of the refresh (blending), or the
        // one covering its middle (not blending).
        let due = if blend { t0 } else { t0 + vsync / 2 };
        while self.frames.len() > 1 && self.frames[1].0 <= due {
            evicted.extend(self.frames.pop_front().map(|(_, i)| i));
        }
        let (base_pts, base) = self.frames[0].clone();
        let next = self
            .frames
            .get(1)
            .filter(|(pts, _)| blend && *pts < t0 + vsync)
            .map(|(pts, image)| {
                let covered = (t0 + vsync - pts) as f32 / vsync as f32;
                (image.clone(), covered.clamp(0.0, 1.0))
            });
        (
            Some(Shown {
                base,
                base_pts,
                next,
            }),
            evicted,
        )
    }
}

/// Estimates the display's refresh interval from the spacing of
/// back-to-back animation frames.
pub(super) struct Refresh {
    last: Option<Instant>,
    interval: Duration,
}

impl Default for Refresh {
    fn default() -> Self {
        Self {
            last: None,
            interval: Duration::from_micros(16_667),
        }
    }
}

impl Refresh {
    /// Note a frame drawn at `now`; `animating` says the previous frame
    /// asked for this one (so the gap is one refresh, or a missed one).
    pub fn frame(&mut self, now: Instant, animating: bool) {
        if let (Some(last), true) = (self.last, animating) {
            let gap = now - last;
            // Skip missed refreshes and outliers; average the rest.
            if gap >= Duration::from_millis(4) && gap < self.interval * 3 / 2 {
                self.interval = (self.interval * 7 + gap) / 8;
            }
        }
        self.last = Some(now);
    }

    /// The refresh interval in 90 kHz ticks.
    pub fn ticks(&self) -> i64 {
        (self.interval.as_micros() * 9 / 100) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: i64 = 3_754; // 23.976 fps
    const VSYNC: i64 = 1_500; // 60 Hz

    fn queue(n: i64) -> FrameQueue<i64> {
        let mut q = FrameQueue::default();
        for i in 0..n {
            assert!(q.push(i * FRAME, i).is_empty());
        }
        q
    }

    #[test]
    fn blends_only_on_the_refresh_where_the_frame_changes() {
        let mut q = queue(3);
        // Refresh well inside frame 0.
        let (s, ev) = q.pick(Some(0), VSYNC, true);
        let s = s.unwrap();
        assert_eq!((s.base, s.next.map(|n| n.0)), (0, None));
        assert!(ev.is_empty());

        // Frame 1 starts 1/3 into this refresh: 2/3 of it shows frame 1.
        let (s, _) = q.pick(Some(FRAME - 500), VSYNC, true);
        let s = s.unwrap();
        let (next, alpha) = s.next.unwrap();
        assert_eq!((s.base, next), (0, 1));
        assert!((alpha - 2.0 / 3.0).abs() < 1e-3, "{alpha}");

        // Next refresh is all frame 1: frame 0 is released.
        let (s, ev) = q.pick(Some(FRAME + 1_000), VSYNC, true);
        assert_eq!(s.unwrap().base, 1);
        assert_eq!(ev, [0]);
    }

    #[test]
    fn without_blending_shows_the_frame_covering_mid_refresh() {
        let mut q = queue(2);
        let (s, _) = q.pick(Some(FRAME - 1_000), VSYNC, false);
        let s = s.unwrap();
        assert_eq!((s.base, s.next.is_none()), (0, true));
        let (s, ev) = q.pick(Some(FRAME - 700), VSYNC, false);
        assert_eq!(s.unwrap().base, 1);
        assert_eq!(ev, [0]);
    }

    #[test]
    fn a_jump_drops_the_old_timeline() {
        let mut q = queue(3);
        assert_eq!(q.push(10 * 90_000, 9), [0, 1, 2]);
        assert_eq!(q.push(5 * 90_000, 8), [9], "backwards too");
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn unrelated_clock_shows_newest() {
        let mut q = queue(3);
        let (s, ev) = q.pick(Some(100 * 90_000), VSYNC, true);
        assert_eq!(s.unwrap().base, 2);
        assert_eq!(ev, [0, 1]);
        let (s, _) = q.pick(None, VSYNC, true);
        assert_eq!(s.unwrap().base, 2);
    }

    #[test]
    fn refresh_estimate_follows_animation_frames() {
        let mut r = Refresh::default();
        let t = Instant::now();
        for i in 0..60 {
            r.frame(t + Duration::from_micros(i * 6_944), true); // 144 Hz
        }
        assert!((r.ticks() - 625).abs() < 20, "{}", r.ticks());
        // A missed refresh doesn't count.
        r.frame(t + Duration::from_millis(1_000), true);
        assert!((r.ticks() - 625).abs() < 20);
    }
}
