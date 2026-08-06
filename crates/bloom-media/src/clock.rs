//! Wall-clock presentation timing (video master until audio exists).

use std::time::{Duration, Instant};

const TICKS_PER_SEC: i64 = 90_000;
/// Jumps larger than this (either direction) start a new timeline.
const MAX_JUMP: i64 = 5 * TICKS_PER_SEC;
/// Frames later than this rebase the clock instead of being rushed out
/// (e.g. playback resuming after a still or a stall).
const MAX_LATE: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub(crate) struct Clock {
    /// (wall time, pts) pair that anchors the timeline.
    base: Option<(Instant, i64)>,
    last_pts: Option<i64>,
}

impl Clock {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// How long to wait before presenting `pts` (zero = present now).
    pub(crate) fn delay(&mut self, pts: i64, now: Instant) -> Duration {
        let jumped = self
            .last_pts
            .is_some_and(|last| (pts - last).abs() > MAX_JUMP);
        if jumped {
            self.base = None;
        }
        self.last_pts = Some(pts);

        let (t0, p0) = *self.base.get_or_insert((now, pts));
        let offset = pts - p0;
        if offset < 0 {
            self.base = Some((now, pts));
            return Duration::ZERO;
        }
        let due = t0 + Duration::from_micros((offset as u64) * 1_000_000 / TICKS_PER_SEC as u64);
        if now > due + MAX_LATE {
            self.base = Some((now, pts));
            return Duration::ZERO;
        }
        due.saturating_duration_since(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: i64 = 3754; // 1001/24000 s at 90 kHz

    #[test]
    fn paces_frames_and_rebases_on_jumps() {
        let t = Instant::now();
        let mut c = Clock::default();
        assert_eq!(c.delay(1000, t), Duration::ZERO);
        let d = c.delay(1000 + FRAME, t);
        assert!((41..=42).contains(&d.as_millis()), "{d:?}");

        // Huge forward jump (new clip timeline): present immediately.
        assert_eq!(c.delay(10_000_000, t), Duration::ZERO);
        // Backwards jump: also immediate.
        assert_eq!(c.delay(5_000, t), Duration::ZERO);
    }

    #[test]
    fn late_frames_rebase() {
        let t = Instant::now();
        let mut c = Clock::default();
        c.delay(0, t);
        // Next frame arrives 2 s late (after a still): show now, then pace from there.
        let later = t + Duration::from_secs(2);
        assert_eq!(c.delay(FRAME, later), Duration::ZERO);
        let d = c.delay(2 * FRAME, later);
        assert!((41..=42).contains(&d.as_millis()), "{d:?}");
    }
}
