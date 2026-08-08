//! Seek-bar preview thumbnails on the UI side: which position is wanted,
//! and a small cache of decoded images.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use gpui::{RenderImage, Task};

use crate::thumbnails::Thumbnailer;

/// Cached thumbnails per playlist (~180 KB each).
const CACHE: usize = 96;
/// Thumbnails are taken at most this often along the timeline.
const MIN_STEP: Duration = Duration::from_secs(2);
/// About this many distinct thumbnails across the whole playlist.
const STEPS: u32 = 600;

pub(super) struct SeekPreviews {
    worker: Thumbnailer,
    step: Duration,
    /// Least recently used first.
    cache: VecDeque<(u64, Arc<RenderImage>)>,
    /// The step asked for and not yet delivered.
    requested: Option<u64>,
    /// What the bubble shows: the hovered step's image, or the last one
    /// while it loads.
    shown: Option<Arc<RenderImage>>,
    pub(super) _results: Task<()>,
}

impl SeekPreviews {
    pub(super) fn new(worker: Thumbnailer, duration: Duration, results: Task<()>) -> Self {
        Self {
            worker,
            step: (duration / STEPS).max(MIN_STEP),
            cache: VecDeque::new(),
            requested: None,
            shown: None,
            _results: results,
        }
    }

    pub(super) fn playlist(&self) -> u32 {
        self.worker.playlist()
    }

    fn bucket(&self, t: Duration) -> u64 {
        (t.as_nanos() / self.step.as_nanos().max(1)) as u64
    }

    /// The pointer is over `t`: show its thumbnail, fetching it if needed.
    pub(super) fn hover(&mut self, t: Duration) {
        let b = self.bucket(t);
        if let Some(i) = self.cache.iter().position(|(k, _)| *k == b) {
            let entry = self.cache.remove(i).expect("index from position");
            self.shown = Some(entry.1.clone());
            self.cache.push_back(entry);
            self.requested = None;
        } else if self.requested != Some(b) {
            self.requested = Some(b);
            self.worker.request(self.step * b as u32);
        }
    }

    /// Pointer left the bar.
    pub(super) fn unhover(&mut self) {
        self.shown = None;
        self.requested = None;
    }

    pub(super) fn shown(&self) -> Option<Arc<RenderImage>> {
        self.shown.clone()
    }

    /// A thumbnail arrived. Returns an image evicted from the cache, for
    /// the caller to free.
    pub(super) fn insert(
        &mut self,
        time: Duration,
        image: Option<Arc<RenderImage>>,
    ) -> Option<Arc<RenderImage>> {
        let b = self.bucket(time);
        let wanted = self.requested == Some(b);
        if wanted {
            self.requested = None;
        }
        let image = image?;
        if self.cache.iter().any(|(k, _)| *k == b) {
            return Some(image); // already have it
        }
        if wanted {
            self.shown = Some(image.clone());
        }
        self.cache.push_back((b, image));
        (self.cache.len() > CACHE)
            .then(|| self.cache.pop_front().map(|(_, img)| img))
            .flatten()
    }

    /// Everything cached, for freeing when previews are dropped.
    pub(super) fn drain(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + '_ {
        self.shown = None;
        self.cache.drain(..).map(|(_, img)| img)
    }
}
