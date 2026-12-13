//! Presents overlay updates (subtitles, menu graphics) at their timestamps.
//!
//! libbluray decodes graphics while it *reads* the disc, which runs seconds
//! ahead of what's on screen (the decode pipeline buffers). Each update
//! carries the PTS it belongs to, so it is held until the presentation clock
//! reaches it. One FIFO per plane keeps updates in order without letting a
//! held subtitle delay a menu reacting to a key press.

use std::collections::VecDeque;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bloom_disc::overlay::{OverlayUpdate, Plane};

use crate::sink::PtsClock;

/// How often held updates are re-checked.
const TICK: Duration = Duration::from_millis(10);
/// Release this much before the PTS (one frame), to land with the picture.
const EARLY: i64 = 90 * 20;
/// A PTS further than this from the clock is on another timeline: show now.
const MAX_SKEW: i64 = 10 * 90_000;
/// Never hold an update longer than this (e.g. a still menu: the clock
/// stops, but the menu must still appear).
const MAX_HOLD: Duration = Duration::from_secs(8);

enum Msg {
    Update(OverlayUpdate),
    /// Seek / playlist change: release everything now.
    Flush,
    /// Stop the thread (other senders, e.g. libbluray's callback, may
    /// outlive the scheduler, so the channel closing can't be relied on).
    Shutdown,
}

pub(crate) struct OverlayScheduler {
    tx: Option<Sender<Msg>>,
    thread: Option<JoinHandle<()>>,
}

impl OverlayScheduler {
    /// `emit` receives updates when due. Without a clock, updates pass
    /// straight through.
    pub(crate) fn start(
        clock: Option<PtsClock>,
        emit: impl Fn(OverlayUpdate) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let thread = std::thread::Builder::new()
            .name("bloom-overlays".into())
            .spawn(move || {
                let mut queues = Queues::default();
                loop {
                    match rx.recv_timeout(TICK) {
                        Ok(Msg::Update(u)) => queues.push(u, Instant::now()),
                        Ok(Msg::Flush) => queues.release_all(&emit),
                        Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    let now_pts = clock.as_ref().and_then(|c| c());
                    queues.release_due(now_pts, Instant::now(), clock.is_none(), &emit);
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            thread,
        }
    }

    /// Callable from any thread (libbluray's overlay callbacks).
    pub(crate) fn sender(&self) -> impl Fn(OverlayUpdate) + Send + Sync + 'static {
        let tx = std::sync::Mutex::new(self.tx.clone());
        move |u| {
            if let Some(tx) = tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = tx.send(Msg::Update(u));
            }
        }
    }

    pub(crate) fn flush(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Flush);
        }
    }
}

impl Drop for OverlayScheduler {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Shutdown);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Held updates per plane, in arrival order.
#[derive(Default)]
struct Queues {
    pg: VecDeque<(Instant, OverlayUpdate)>,
    ig: VecDeque<(Instant, OverlayUpdate)>,
}

impl Queues {
    fn queue(&mut self, plane: Plane) -> &mut VecDeque<(Instant, OverlayUpdate)> {
        match plane {
            Plane::Pg => &mut self.pg,
            Plane::Ig => &mut self.ig,
        }
    }

    fn push(&mut self, update: OverlayUpdate, at: Instant) {
        let plane = match &update {
            OverlayUpdate::Frame(p) => p.plane,
            OverlayUpdate::Closed { plane, .. } => *plane,
        };
        self.queue(plane).push_back((at, update));
    }

    fn release_all(&mut self, emit: &impl Fn(OverlayUpdate)) {
        for q in [&mut self.pg, &mut self.ig] {
            for (_, u) in q.drain(..) {
                emit(u);
            }
        }
    }

    fn release_due(
        &mut self,
        now_pts: Option<i64>,
        now: Instant,
        unclocked: bool,
        emit: &impl Fn(OverlayUpdate),
    ) {
        for q in [&mut self.pg, &mut self.ig] {
            while let Some((arrived, update)) = q.front() {
                if !unclocked && !due(update, *arrived, now_pts, now) {
                    break; // later updates of this plane wait their turn
                }
                let (_, u) = q.pop_front().expect("front exists");
                emit(u);
            }
        }
    }
}

fn due(update: &OverlayUpdate, arrived: Instant, now_pts: Option<i64>, now: Instant) -> bool {
    let pts = match update {
        OverlayUpdate::Frame(p) => p.pts,
        // Closing is timed too: it ends the subtitle shown before it.
        OverlayUpdate::Closed { pts, .. } => *pts,
    };
    let Some(clock) = now_pts else { return true };
    pts < 0
        || pts <= clock + EARLY
        || (pts - clock).abs() > MAX_SKEW
        || now.saturating_duration_since(arrived) >= MAX_HOLD
}

#[cfg(test)]
mod tests {
    use super::*;
    use bloom_disc::overlay::PlaneImage;
    use std::cell::RefCell;
    use std::sync::Arc;

    fn frame(plane: Plane, pts: i64) -> OverlayUpdate {
        OverlayUpdate::Frame(PlaneImage {
            plane,
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            shown_width: 1,
            shown_height: 1,
            pts,
            pixels: Arc::from(vec![0u32]),
        })
    }

    fn label(u: &OverlayUpdate) -> String {
        match u {
            OverlayUpdate::Frame(p) => format!("{:?}@{}", p.plane, p.pts),
            OverlayUpdate::Closed { plane, pts } => format!("{plane:?} closed@{pts}"),
        }
    }

    #[test]
    fn holds_until_pts_and_keeps_order_per_plane() {
        let out = RefCell::new(Vec::new());
        let emit = |u: OverlayUpdate| out.borrow_mut().push(label(&u));
        let t0 = Instant::now();
        let mut q = Queues::default();

        q.push(frame(Plane::Pg, 900_000), t0); // 10 s
        // libbluray's "hide" for the line, decoded right after it but due later.
        q.push(
            OverlayUpdate::Closed {
                plane: Plane::Pg,
                pts: 1_200_000,
            },
            t0,
        );
        q.push(frame(Plane::Ig, 360_000), t0); // menu, due at 4 s

        q.release_due(Some(360_000), t0, false, &emit);
        assert_eq!(
            *out.borrow(),
            ["Ig@360000"],
            "menu not stuck behind subtitle"
        );

        q.release_due(Some(899_000), t0, false, &emit); // 1 ms short + EARLY
        assert_eq!(
            out.borrow()[1..],
            ["Pg@900000"],
            "subtitle shown, hide still held"
        );

        q.release_due(Some(1_200_000), t0, false, &emit);
        assert_eq!(
            out.borrow()[2..],
            ["Pg closed@1200000"],
            "hidden at its own time"
        );
    }

    #[test]
    fn safety_valves() {
        let out = RefCell::new(Vec::new());
        let emit = |u: OverlayUpdate| out.borrow_mut().push(label(&u));
        let t0 = Instant::now();
        let mut q = Queues::default();

        q.push(frame(Plane::Pg, 100 * 90_000), t0); // 100 s: other timeline
        q.release_due(Some(0), t0, false, &emit);
        assert_eq!(out.borrow().len(), 1);

        q.push(frame(Plane::Ig, 5 * 90_000), t0); // clock stalled (still menu)
        q.release_due(Some(0), t0, false, &emit);
        assert_eq!(out.borrow().len(), 1, "held");
        q.release_due(Some(0), t0 + MAX_HOLD, false, &emit);
        assert_eq!(out.borrow().len(), 2, "released after MAX_HOLD");

        q.push(frame(Plane::Pg, 5 * 90_000), t0);
        q.release_due(None, t0, false, &emit);
        assert_eq!(out.borrow().len(), 3, "no clock: immediate");
    }
}
