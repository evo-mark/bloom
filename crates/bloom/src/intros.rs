//! Where TV episodes' intros are, for "Skip Intro" ([`bloom_media::intro`]
//! does the finding). Each episode's is kept with its fingerprint at
//! `$XDG_CACHE_HOME/bloom/intros/<hash>.json`, the hash of its path, size
//! and modification time, so a replaced file is listened to afresh and
//! each episode is listened to only once. An episode whose intro wasn't
//! found keeps its fingerprint, to be compared again with episodes added
//! later.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bloom_media::intro::{self, Print, Span};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::{project_dirs, write_atomic};

/// How many of an episode's neighbours it's compared with before giving
/// up (a special or a double bill may have no titles to share).
const NEIGHBOURS: usize = 4;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Entry {
    /// Start and end, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intro: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    print: Option<StoredPrint>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredPrint {
    offset_ms: u64,
    items: Vec<u32>,
}

impl Entry {
    fn intro(&self) -> Option<Span> {
        self.intro.map(|(start, end)| Span {
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
        })
    }

    fn set_intro(&mut self, span: Span) {
        self.intro = Some((span.start.as_millis() as u64, span.end.as_millis() as u64));
    }
}

/// An episode's cache file, if it can be read for its size and age.
fn entry_path(file: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(file).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let mut hash = Sha256::new();
    hash.update(file.as_os_str().as_encoded_bytes());
    hash.update(meta.len().to_le_bytes());
    hash.update(modified.to_le_bytes());
    let name: String = hash.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(
        project_dirs()?
            .cache_dir()
            .join("intros")
            .join(format!("{name}.json")),
    )
}

fn load(path: &Path) -> Entry {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(path: &Path, entry: &Entry) {
    let text = serde_json::to_string(entry).unwrap_or_default();
    if let Err(e) = write_atomic(path, &text) {
        tracing::warn!(error = %e, "could not save an episode's intro");
    }
}

/// An episode, as it's kept.
struct Episode {
    path: PathBuf,
    store: PathBuf,
    entry: Entry,
}

impl Episode {
    fn open(path: &Path) -> Option<Self> {
        let store = entry_path(path)?;
        let entry = load(&store);
        Some(Self {
            path: path.to_path_buf(),
            store,
            entry,
        })
    }

    /// Its fingerprint, listened for (and kept) if it hasn't been.
    fn print(&mut self) -> Option<Print> {
        if let Some(p) = &self.entry.print {
            return Some(Print {
                offset: Duration::from_millis(p.offset_ms),
                items: p.items.clone(),
            });
        }
        let print = intro::fingerprint(&self.path)
            .inspect_err(|e| {
                tracing::warn!(error = %e, file = %self.path.display(), "can't listen for an intro")
            })
            .ok()?;
        self.entry.print = Some(StoredPrint {
            offset_ms: print.offset.as_millis() as u64,
            items: print.items.clone(),
        });
        self.save();
        Some(print)
    }

    fn save(&self) {
        save(&self.store, &self.entry);
    }
}

/// Where `episode`'s intro is: as found before, from a chapter named for
/// it, or by comparing it with its `neighbours` (other episodes of the
/// show, nearest first). Reads files, and may listen to a few minutes of
/// several: run it off the UI thread.
pub fn find(episode: &Path, neighbours: &[PathBuf]) -> Option<Span> {
    let mut this = Episode::open(episode)?;
    if let Some(span) = this.entry.intro() {
        return Some(span);
    }
    if let Some(span) = intro::intro_chapter(episode) {
        this.entry.set_intro(span);
        this.save();
        return Some(span);
    }
    let print = this.print()?;
    for other in neighbours.iter().take(NEIGHBOURS) {
        let Some(mut other) = Episode::open(other) else {
            continue;
        };
        let Some(other_print) = other.print() else {
            continue;
        };
        if let Some((here, there)) = intro::shared_intro(&print, &other_print) {
            this.entry.set_intro(here);
            this.save();
            if other.entry.intro.is_none() {
                other.entry.set_intro(there);
                other.save();
            }
            return Some(here);
        }
    }
    None
}

/// The episodes to compare the one at `index` of `episodes` (a show's, in
/// order) with: the next, the one before, then further out.
pub fn neighbours(episodes: &[PathBuf], index: usize) -> Vec<PathBuf> {
    (1..=NEIGHBOURS)
        .flat_map(|d| [index.checked_add(d), index.checked_sub(d)])
        .flatten()
        .filter_map(|i| episodes.get(i).cloned())
        .take(NEIGHBOURS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_neighbours_first() {
        let eps: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("/e{i}"))).collect();
        let names = |i| -> Vec<String> {
            neighbours(&eps, i)
                .iter()
                .map(|p| p.display().to_string())
                .collect()
        };
        assert_eq!(names(2), ["/e3", "/e1", "/e4", "/e0"]);
        assert_eq!(names(0), ["/e1", "/e2", "/e3", "/e4"]);
        assert_eq!(names(5), ["/e4", "/e3", "/e2", "/e1"]);
        assert!(neighbours(&eps[..1], 0).is_empty());
    }

    /// Finds (and caches) the intro of `BLOOM_INTRO_A` against `BLOOM_INTRO_B`:
    /// `cargo test -p bloom real_episodes -- --ignored --nocapture`
    #[test]
    #[ignore = "needs two episodes of a show"]
    fn real_episodes() {
        let (Ok(a), Ok(b)) = (
            std::env::var("BLOOM_INTRO_A"),
            std::env::var("BLOOM_INTRO_B"),
        ) else {
            panic!("set BLOOM_INTRO_A and BLOOM_INTRO_B");
        };
        for round in ["first", "cached"] {
            let started = std::time::Instant::now();
            let found = find(Path::new(&a), &[PathBuf::from(&b)]);
            println!("{round}: {found:?} in {:?}", started.elapsed());
            assert!(found.is_some());
        }
    }

    #[test]
    fn keeps_the_intro_in_milliseconds() {
        let mut entry = Entry::default();
        let span = Span {
            start: Duration::from_millis(81_961),
            end: Duration::from_millis(101_523),
        };
        entry.set_intro(span);
        let text = serde_json::to_string(&entry).unwrap();
        assert_eq!(text, r#"{"intro":[81961,101523]}"#);
        let back: Entry = serde_json::from_str(&text).unwrap();
        assert_eq!(back.intro(), Some(span));
    }
}
