//! What TheTVDB said about the library's shows and films, kept in
//! `$XDG_CACHE_HOME/bloom/video-info/`:
//!
//! - `lookups.json`: which show or film each name (and year) turned out
//!   to be, or that it wasn't found (asked again after a while);
//! - `series-<id>.json` / `movie-<id>.json`: their details;
//! - `art/`: posters and episode stills, made small for the grid.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::names::squash;
use super::tvdb::{Client, Found, Kind, Series};

/// How long a "not found" lasts before asking again.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long details last before they're read again (new episodes).
const REFRESH_AFTER: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Posters' largest size, in pixels: sharp in the grid on a 2× screen.
const POSTER: (u32, u32) = (360, 540);
const STILL: (u32, u32) = (480, 270);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Lookup {
    id: Option<u64>,
    /// Seconds since 1970.
    at: u64,
    /// Chosen by you ("Edit details…"), not found by searching.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
}

/// A show or film you've said is a particular TheTVDB entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub kind: Kind,
    pub name: String,
    pub year: Option<u32>,
    pub id: u64,
}

pub struct InfoCache {
    dir: PathBuf,
    lookups: HashMap<String, Lookup>,
}

impl InfoCache {
    pub fn open() -> Option<Self> {
        let dir = crate::config::project_dirs()?
            .cache_dir()
            .join("video-info");
        Some(Self::in_dir(dir))
    }

    fn in_dir(dir: PathBuf) -> Self {
        let lookups = std::fs::read(dir.join("lookups.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { dir, lookups }
    }

    fn key(kind: Kind, name: &str, year: Option<u32>) -> String {
        let kind = match kind {
            Kind::Series => "series",
            Kind::Movie => "movie",
        };
        match year {
            Some(y) => format!("{kind}:{}:{y}", squash(name)),
            None => format!("{kind}:{}", squash(name)),
        }
    }

    fn details_path(&self, kind: Kind, id: u64) -> PathBuf {
        match kind {
            Kind::Series => self.dir.join(format!("series-{id}.json")),
            Kind::Movie => self.dir.join(format!("movie-{id}.json")),
        }
    }

    /// The show called `name`, as last read.
    pub fn series(&self, name: &str, year: Option<u32>) -> Option<Series> {
        let id = self.id(Kind::Series, name, year)?;
        read_json(&self.details_path(Kind::Series, id))
    }

    /// The film called `name`, as last read.
    pub fn movie(&self, name: &str, year: Option<u32>) -> Option<Found> {
        let id = self.id(Kind::Movie, name, year)?;
        read_json(&self.details_path(Kind::Movie, id))
    }

    /// Make `pins` the answers for their names, and go back to searching
    /// for names no longer pinned.
    pub fn set_pins(&mut self, pins: &[Pin]) {
        let wanted: HashMap<String, u64> = pins
            .iter()
            .map(|p| (Self::key(p.kind, &p.name, p.year), p.id))
            .collect();
        let before = self.lookups.len();
        let mut changed = false;
        self.lookups
            .retain(|key, l| !l.pinned || wanted.contains_key(key));
        changed |= self.lookups.len() != before;
        for (key, id) in wanted {
            let pinned = self
                .lookups
                .get(&key)
                .is_some_and(|l| l.pinned && l.id == Some(id));
            if !pinned {
                self.lookups.insert(
                    key,
                    Lookup {
                        id: Some(id),
                        at: now(),
                        pinned: true,
                    },
                );
                changed = true;
            }
        }
        if changed {
            write_json(&self.dir.join("lookups.json"), &self.lookups);
        }
    }

    fn id(&self, kind: Kind, name: &str, year: Option<u32>) -> Option<u64> {
        self.lookups.get(&Self::key(kind, name, year))?.id
    }

    /// Whether `name` needs asking about: never asked, a "not found"
    /// that's old, or details that are.
    pub fn wants(&self, kind: Kind, name: &str, year: Option<u32>) -> bool {
        match self.lookups.get(&Self::key(kind, name, year)) {
            None => true,
            Some(Lookup { id: None, at, .. }) => older_than(*at, RETRY_AFTER),
            Some(Lookup { id: Some(id), .. }) => {
                let path = self.details_path(kind, *id);
                // Kept from before Bloom asked for genres: ask again.
                let no_genres = || {
                    read_json::<serde_json::Value>(&path)
                        .is_some_and(|details| details.get("genres").is_none())
                };
                modified_age(&path).is_none_or(|age| age > REFRESH_AFTER) || no_genres()
            }
        }
    }

    /// Ask TheTVDB about the show `name`, and keep what it says.
    pub fn fetch_series(
        &mut self,
        client: &Client,
        name: &str,
        year: Option<u32>,
    ) -> Result<Option<Series>, super::tvdb::Error> {
        let key = Self::key(Kind::Series, name, year);
        let id = match self.lookups.get(&key).and_then(|l| l.id) {
            Some(id) => Some(id),
            None => client.find(name, year, Kind::Series)?.map(|f| f.id),
        };
        let series = id.map(|id| client.series(id)).transpose()?;
        if let Some(s) = &series {
            write_json(&self.details_path(Kind::Series, s.id), s);
        }
        self.remember(key, series.as_ref().map(|s| s.id));
        Ok(series)
    }

    /// Ask TheTVDB about the film `name`, and keep what it says.
    pub fn fetch_movie(
        &mut self,
        client: &Client,
        name: &str,
        year: Option<u32>,
    ) -> Result<Option<Found>, super::tvdb::Error> {
        let key = Self::key(Kind::Movie, name, year);
        let found = match self
            .lookups
            .get(&key)
            .filter(|l| l.pinned)
            .and_then(|l| l.id)
        {
            Some(id) => Some(client.movie(id)?),
            None => client.find(name, year, Kind::Movie)?,
        };
        if let Some(f) = &found {
            write_json(&self.details_path(Kind::Movie, f.id), f);
        }
        self.remember(key, found.as_ref().map(|f| f.id));
        Ok(found)
    }

    fn remember(&mut self, key: String, id: Option<u64>) {
        let pinned = self.lookups.get(&key).is_some_and(|l| l.pinned);
        self.lookups.insert(
            key,
            Lookup {
                id,
                at: now(),
                pinned,
            },
        );
        write_json(&self.dir.join("lookups.json"), &self.lookups);
    }

    /// The poster or still at `url`, if it's been downloaded.
    pub fn art(&self, url: &str) -> Option<PathBuf> {
        let path = self.art_path(url);
        path.is_file().then_some(path)
    }

    fn art_path(&self, url: &str) -> PathBuf {
        self.dir
            .join("art")
            .join(format!("{:016x}.jpg", fnv1a(url.as_bytes())))
    }

    /// Download the poster (or, `still`, the episode picture) at `url`,
    /// made small. `None` if it can't be had.
    pub fn download_art(&self, client: &Client, url: &str, still: bool) -> Option<PathBuf> {
        if let Some(path) = self.art(url) {
            return Some(path);
        }
        let bytes = client
            .download(url)
            .inspect_err(|e| tracing::debug!(error = %e, url, "can't download artwork"))
            .ok()?;
        let image = image::load_from_memory(&bytes)
            .inspect_err(|e| tracing::debug!(error = %e, url, "can't read artwork"))
            .ok()?;
        let (w, h) = if still { STILL } else { POSTER };
        let small = if image.width() > w || image.height() > h {
            image.thumbnail(w, h)
        } else {
            image
        };
        let mut out = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        small.to_rgb8().write_with_encoder(encoder).ok()?;
        let path = self.art_path(url);
        write_file(&path, &out).then_some(path)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn older_than(at: u64, age: Duration) -> bool {
    now().saturating_sub(at) > age.as_secs()
}

fn modified_age(path: &Path) -> Option<Duration> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        write_file(path, &bytes);
    }
}

/// Write `bytes` to `path` whole (through a temporary file).
fn write_file(path: &Path, bytes: &[u8]) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let tmp = path.with_extension("tmp");
    let ok = std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(&tmp, bytes).is_ok()
        && std::fs::rename(&tmp, path).is_ok();
    if !ok {
        tracing::debug!(path = %path.display(), "can't write to the video info cache");
    }
    ok
}

/// FNV-1a: a stable name for each artwork address.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_lookups_between_runs() {
        let dir = std::env::temp_dir().join(format!("bloom-video-info-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cache = InfoCache::in_dir(dir.clone());
        assert!(cache.wants(Kind::Series, "Buffy", None));
        let series = Series {
            id: 7,
            name: "Buffy".into(),
            year: Some(1997),
            overview: None,
            image: None,
            episodes: Vec::new(),
            genres: Some(vec!["Horror".into()]),
        };
        write_json(&cache.details_path(Kind::Series, 7), &series);
        cache.remember(InfoCache::key(Kind::Series, "Buffy", None), Some(7));
        cache.remember(InfoCache::key(Kind::Movie, "Nothing", Some(2001)), None);

        let cache = InfoCache::in_dir(dir.clone());
        assert_eq!(cache.series("buffy", None), Some(series));
        assert!(!cache.wants(Kind::Series, "Buffy", None));
        assert!(
            !cache.wants(Kind::Movie, "Nothing", Some(2001)),
            "not found, lately"
        );
        assert!(
            cache.wants(Kind::Movie, "Nothing", None),
            "another year's another film"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_replace_searching_until_unpinned() {
        let dir = std::env::temp_dir().join(format!("bloom-video-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cache = InfoCache::in_dir(dir.clone());
        cache.remember(InfoCache::key(Kind::Series, "Buffy", None), Some(1));
        let pin = Pin {
            kind: Kind::Series,
            name: "Buffy".into(),
            year: None,
            id: 70327,
        };
        cache.set_pins(std::slice::from_ref(&pin));
        assert_eq!(cache.id(Kind::Series, "buffy", None), Some(70327));
        assert!(
            cache.wants(Kind::Series, "Buffy", None),
            "its details aren't read yet"
        );
        let cache2 = InfoCache::in_dir(dir.clone());
        assert_eq!(cache2.id(Kind::Series, "Buffy", None), Some(70327), "kept");

        cache.set_pins(&[]);
        assert_eq!(
            cache.id(Kind::Series, "Buffy", None),
            None,
            "searched for again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
