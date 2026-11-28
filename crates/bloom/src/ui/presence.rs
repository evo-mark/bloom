//! Whether files are still there, for the Home and Recent pages (played
//! videos and songs, their covers and pictures): checked in the background,
//! as a sleeping disk or a network share can take seconds to answer, which
//! mustn't hold up drawing.
//!
//! A file not checked yet is taken to be there until it has been. Those
//! asked about are checked again, at most every [`RECHECK`], as the pages
//! are drawn; those no longer asked about are forgotten.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long what's known is trusted before it's checked again.
pub(super) const RECHECK: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Presence {
    known: HashMap<PathBuf, Known>,
    /// Asked about, not known yet.
    wanted: RefCell<HashSet<PathBuf>>,
    /// When everything known was last checked.
    checked_at: Option<Instant>,
    /// A check is under way.
    checking: bool,
}

struct Known {
    there: bool,
    /// Asked about since the last check.
    asked: Cell<bool>,
}

impl Presence {
    /// Whether `path` is there, as far as is known: one not checked yet is
    /// taken to be (and will be checked).
    pub fn exists(&self, path: &Path) -> bool {
        match self.known.get(path) {
            Some(known) => {
                known.asked.set(true);
                known.there
            }
            None => {
                self.wanted.borrow_mut().insert(path.to_path_buf());
                true
            }
        }
    }

    /// What to check now, in the background: those asked about but not
    /// known, and, once [`RECHECK`] has passed, those known and asked about
    /// since (the rest are forgotten). Empty while a check's under way.
    pub fn due(&mut self, now: Instant) -> Vec<PathBuf> {
        if self.checking {
            return Vec::new();
        }
        let mut paths: Vec<PathBuf> = self.wanted.get_mut().drain().collect();
        if self
            .checked_at
            .is_none_or(|at| now.duration_since(at) >= RECHECK)
        {
            self.known.retain(|_, k| k.asked.take());
            paths.extend(self.known.keys().cloned());
            self.checked_at = Some(now);
        }
        self.checking = !paths.is_empty();
        paths
    }

    /// The results of a check (each path, and whether it's there): whether
    /// any of them changes what's shown.
    pub fn checked(&mut self, results: Vec<(PathBuf, bool)>) -> bool {
        self.checking = false;
        let mut changed = false;
        for (path, there) in results {
            // One not known was shown as there.
            let was = self.known.get(&path).is_none_or(|k| k.there);
            changed |= was != there;
            self.known.insert(
                path,
                Known {
                    there,
                    asked: Cell::new(false),
                },
            );
        }
        changed
    }

    /// Check `paths` (slow: not on the UI thread).
    pub fn check(paths: Vec<PathBuf>) -> Vec<(PathBuf, bool)> {
        paths
            .into_iter()
            .map(|path| {
                let there = path.exists();
                (path, there)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_files_are_there_until_checked() {
        let mut presence = Presence::default();
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(presence.exists(a) && presence.exists(b));
        let now = Instant::now();
        let mut due = presence.due(now);
        due.sort();
        assert_eq!(due, [a.to_path_buf(), b.to_path_buf()]);
        // Under way: nothing more till it's done.
        presence.exists(Path::new("/c"));
        assert!(presence.due(now).is_empty());
        // `/b`'s gone: that changes what's shown; `/a` being there doesn't.
        assert!(presence.checked(vec![(a.into(), true), (b.into(), false)]));
        assert!(presence.exists(a) && !presence.exists(b));
        assert_eq!(presence.due(now), [PathBuf::from("/c")]);
        assert!(!presence.checked(vec![("/c".into(), true)]));
    }

    #[test]
    fn rechecks_what_is_still_asked_about() {
        let mut presence = Presence::default();
        let now = Instant::now();
        presence.exists(Path::new("/a"));
        presence.exists(Path::new("/b"));
        presence.due(now);
        presence.checked(vec![("/a".into(), true), ("/b".into(), true)]);
        assert!(presence.due(now + RECHECK / 2).is_empty());
        // Only `/a`'s still shown: `/b`'s forgotten.
        presence.exists(Path::new("/a"));
        assert_eq!(presence.due(now + RECHECK), [PathBuf::from("/a")]);
        presence.checked(vec![("/a".into(), false)]);
        assert!(!presence.known.contains_key(Path::new("/b")));
    }
}
