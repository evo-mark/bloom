//! Pictures loaded from files (covers, artist pictures, posters, stills,
//! frames): kept while they're being drawn, and the least recently drawn
//! let go once they add up to more than [`BUDGET`].
//!
//! Without this, gpui keeps every picture it has ever loaded, decoded, for
//! as long as Bloom runs: scrolling through a large library would hold all
//! of its covers in memory.
//!
//! Each picture names this cache itself ([`cached_img`]) rather than relying
//! on an enclosing element: rows of virtual lists are laid out outside the
//! element tree's normal pass, where an enclosing cache isn't in force.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, ImageSource, Img,
    RenderImage, Resource, WeakEntity, Window, img,
};

/// Decoded pixels kept, at most (a 360-pixel cover is about 0.5 MB).
const BUDGET: usize = 256 << 20;

thread_local! {
    static PICTURES: RefCell<Option<WeakEntity<Pictures>>> = const { RefCell::new(None) };
}

pub(super) struct Pictures {
    entries: HashMap<u64, Entry>,
    /// Counts loads: when each entry was last drawn.
    tick: u64,
    /// The tick when the last trim happened: what's been drawn since is
    /// on screen, and kept.
    trimmed_at: u64,
    /// Decoded bytes of what's loaded.
    bytes: usize,
    /// A trim is due after the frame being drawn.
    trim_due: bool,
    this: WeakEntity<Self>,
}

struct Entry {
    item: ImageCacheItem,
    used: u64,
    /// Its size once loaded (0 while loading, or if it failed).
    bytes: usize,
}

impl Pictures {
    /// Start the cache for the main window; [`cached_img`] uses it while the
    /// entity returned is kept.
    pub fn install(cx: &mut App) -> Entity<Self> {
        let cache = cx.new(|cx| Self {
            entries: HashMap::new(),
            tick: 0,
            trimmed_at: 0,
            bytes: 0,
            trim_due: false,
            this: cx.weak_entity(),
        });
        cx.observe_release(&cache, |cache, cx| {
            for (_, entry) in cache.entries.drain() {
                if let Some(Ok(image)) = entry.item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        PICTURES.with(|p| *p.borrow_mut() = Some(cache.downgrade()));
        cache
    }

    /// Let go of the least recently drawn pictures until they fit the
    /// budget, keeping everything drawn since the last trim.
    fn trim(&mut self, window: &mut Window, cx: &mut App) {
        self.trim_due = false;
        let mut stale: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.used <= self.trimmed_at && e.bytes > 0)
            .map(|(&key, e)| (e.used, key))
            .collect();
        stale.sort_unstable();
        for (_, key) in stale {
            if self.bytes <= BUDGET {
                break;
            }
            if let Some(entry) = self.entries.remove(&key) {
                self.bytes -= entry.bytes;
                if let Some(Ok(image)) = entry.item.get() {
                    cx.drop_image(image, Some(window));
                }
            }
        }
        self.trimmed_at = self.tick;
    }
}

impl ImageCache for Pictures {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.tick += 1;
        let entry = self
            .entries
            .entry(gpui::hash(resource))
            .or_insert_with(|| Entry {
                item: ImageCacheItem::new(resource, cx),
                used: 0,
                bytes: 0,
            });
        entry.used = self.tick;
        let result = entry.item.use_image(window);
        if entry.bytes == 0
            && let Some(Ok(image)) = &result
        {
            entry.bytes = decoded_size(image);
            self.bytes += entry.bytes;
            if self.bytes > BUDGET && !self.trim_due {
                // After this frame, when what it draws has been marked.
                self.trim_due = true;
                let this = self.this.clone();
                window.on_next_frame(move |window, cx| {
                    if let Some(this) = this.upgrade() {
                        this.update(cx, |cache, cx| cache.trim(window, cx));
                    }
                });
            }
        }
        result
    }
}

fn decoded_size(image: &RenderImage) -> usize {
    (0..)
        .map_while(|i| image.as_bytes(i).map(<[u8]>::len))
        .sum::<usize>()
        .max(1)
}

/// A picture from a file (or other source), through the cache.
pub(super) fn cached_img(source: impl Into<ImageSource>) -> Img {
    let image = img(source);
    match PICTURES.with(|p| p.borrow().as_ref().and_then(WeakEntity::upgrade)) {
        Some(cache) => image.image_cache(&cache),
        None => image,
    }
}
