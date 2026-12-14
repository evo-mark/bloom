//! Chapters added in Bloom (the video menu's Chapters → "Add New
//! Chapter"), each with an optional name: kept in Bloom's own data, by
//! video, and shown with the video's own chapters. The video itself is
//! never changed.
//!
//! A file's chapters are kept under its fingerprint ([`fingerprint`]), so
//! they follow it when it's renamed or moved; a disc's under its name and
//! label, as the drive or image it's in changes.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::{project_dirs, write_atomic};

/// A chapter this close to another is the same one.
const SAME: Duration = Duration::from_secs(1);
/// How much of each end of a file its fingerprint reads.
const FINGERPRINT_SPAN: u64 = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UserChapters {
    #[serde(default, rename = "video")]
    videos: Vec<VideoChapters>,
}

/// The chapters added to one video (a file, or a disc's playlist).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct VideoChapters {
    /// [`file_key`] or [`disc_key`].
    key: String,
    /// The disc playlist (`xxxxx.mpls`); 0 for a file.
    #[serde(default)]
    playlist: u32,
    /// Earliest first.
    chapters: Vec<Stored>,
}

/// An added chapter as saved: its start in milliseconds and its name.
/// (Saved by Bloom before chapters had names: the start alone.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Named {
        at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    At(u64),
}

impl Stored {
    fn at(&self) -> u64 {
        match self {
            Self::Named { at, .. } | Self::At(at) => *at,
        }
    }

    fn chapter(&self) -> UserChapter {
        UserChapter {
            at: Duration::from_millis(self.at()),
            name: match self {
                Self::Named { name, .. } => name.clone(),
                Self::At(_) => None,
            },
        }
    }
}

/// A chapter added in Bloom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserChapter {
    pub at: Duration,
    pub name: Option<String>,
}

/// What a file's chapters are kept under: its [`fingerprint`].
pub fn file_key(fingerprint: &str) -> String {
    format!("file:{fingerprint}")
}

/// What a disc's chapters are kept under: its name and label
/// (`DiscInfo::key`).
pub fn disc_key(disc: &str) -> String {
    format!("disc:{disc}")
}

/// What a file's chapters were kept under before fingerprints: its path.
pub fn legacy_file_key(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// Tells a file apart from others, wherever it's moved or whatever it's
/// renamed: its size and the SHA-256 of its first and last megabyte (a
/// few reads, however big the video).
pub fn fingerprint(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = Sha256::new();
    hash.update(size.to_le_bytes());
    let mut buf = Vec::new();
    (&mut file).take(FINGERPRINT_SPAN).read_to_end(&mut buf)?;
    hash.update(&buf);
    if size > FINGERPRINT_SPAN {
        file.seek(SeekFrom::Start(
            size.saturating_sub(FINGERPRINT_SPAN).max(FINGERPRINT_SPAN),
        ))?;
        buf.clear();
        file.take(FINGERPRINT_SPAN).read_to_end(&mut buf)?;
        hash.update(&buf);
    }
    let digest = hash.finalize();
    // 128 bits is plenty to tell videos apart.
    Ok(digest[..16].iter().map(|b| format!("{b:02x}")).collect())
}

impl UserChapters {
    /// Bloom's data folder (`~/.local/share/bloom`): it's made, not
    /// history, so "Clear history" leaves it.
    pub fn default_path() -> Option<PathBuf> {
        Some(project_dirs()?.data_local_dir().join("chapters.toml"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                toml::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable chapters"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, &text));
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not save chapters");
        }
    }

    /// The chapters added to `key`'s `playlist`, earliest first.
    pub fn get(&self, key: &str, playlist: u32) -> Vec<UserChapter> {
        self.find(key, playlist)
            .map(|v| v.chapters.iter().map(Stored::chapter).collect())
            .unwrap_or_default()
    }

    /// Add a chapter at `at` called `name` (`None`: numbered), unless
    /// there's one there already. True if it was added.
    pub fn add(&mut self, key: &str, playlist: u32, at: Duration, name: Option<String>) -> bool {
        let ms = at.as_millis() as u64;
        let index = match self.position(key, playlist) {
            Some(i) => i,
            None => {
                self.videos.push(VideoChapters {
                    key: key.to_string(),
                    playlist,
                    chapters: Vec::new(),
                });
                self.videos.len() - 1
            }
        };
        let chapters = &mut self.videos[index].chapters;
        if chapters.iter().any(|c| same(c.at(), ms)) {
            return false;
        }
        chapters.push(Stored::Named { at: ms, name });
        chapters.sort_unstable_by_key(Stored::at);
        true
    }

    /// Rename the added chapter at `at` (`None`: numbered again). True if
    /// there was one.
    pub fn rename(&mut self, key: &str, playlist: u32, at: Duration, name: Option<String>) -> bool {
        let ms = at.as_millis() as u64;
        let Some(index) = self.position(key, playlist) else {
            return false;
        };
        let Some(chapter) = self.videos[index]
            .chapters
            .iter_mut()
            .find(|c| same(c.at(), ms))
        else {
            return false;
        };
        *chapter = Stored::Named {
            at: chapter.at(),
            name,
        };
        true
    }

    /// Remove the added chapter at `at`. True if there was one.
    pub fn remove(&mut self, key: &str, playlist: u32, at: Duration) -> bool {
        let ms = at.as_millis() as u64;
        let Some(index) = self.position(key, playlist) else {
            return false;
        };
        let chapters = &mut self.videos[index].chapters;
        let before = chapters.len();
        chapters.retain(|c| !same(c.at(), ms));
        let removed = chapters.len() != before;
        if chapters.is_empty() {
            self.videos.remove(index);
        }
        removed
    }

    /// Move what's kept under `old` to `new` (a file's path to its
    /// fingerprint), unless `new` has chapters already. True if anything
    /// moved.
    pub fn rekey(&mut self, old: &str, new: &str) -> bool {
        if old == new || self.videos.iter().any(|v| v.key == new) {
            return false;
        }
        let mut moved = false;
        for v in self.videos.iter_mut().filter(|v| v.key == old) {
            v.key = new.to_string();
            moved = true;
        }
        moved
    }

    fn position(&self, key: &str, playlist: u32) -> Option<usize> {
        self.videos
            .iter()
            .position(|v| v.key == key && v.playlist == playlist)
    }

    fn find(&self, key: &str, playlist: u32) -> Option<&VideoChapters> {
        self.position(key, playlist).map(|i| &self.videos[i])
    }
}

fn same(a_ms: u64, b_ms: u64) -> bool {
    a_ms.abs_diff(b_ms) < SAME.as_millis() as u64
}

/// The video's own chapters and those added, earliest first; added ones
/// that fall on one of its own are left out. With any added, the first
/// starts at the beginning.
pub fn merge(own: &[Duration], added: &[UserChapter]) -> Vec<Duration> {
    let mut all = own.to_vec();
    for a in added {
        if !all.iter().any(|&c| c.abs_diff(a.at) < SAME) {
            all.push(a.at);
        }
    }
    if !added.is_empty() && !all.iter().any(|&c| c < SAME) {
        all.push(Duration::ZERO);
    }
    all.sort_unstable();
    all
}

/// The added chapter at (about) `t`, if it's one.
pub fn added_at(added: &[UserChapter], t: Duration) -> Option<&UserChapter> {
    added.iter().find(|a| a.at.abs_diff(t) < SAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    fn at(chapters: &[UserChapter]) -> Vec<Duration> {
        chapters.iter().map(|c| c.at).collect()
    }

    #[test]
    fn adds_renames_and_removes() {
        let mut c = UserChapters::default();
        assert!(c.add("file:a", 0, s(90), Some("Encore".into())));
        assert!(c.add("file:a", 0, s(30), None));
        assert!(
            !c.add("file:a", 0, Duration::from_millis(30_400), None),
            "same place"
        );
        assert!(c.add("file:b", 0, s(10), None));
        assert_eq!(at(&c.get("file:a", 0)), [s(30), s(90)]);
        assert_eq!(c.get("file:a", 0)[1].name.as_deref(), Some("Encore"));
        assert_eq!(c.get("file:a", 1), []);
        assert!(c.rename("file:a", 0, s(30), Some("Intro".into())));
        assert_eq!(c.get("file:a", 0)[0].name.as_deref(), Some("Intro"));
        assert!(!c.rename("file:a", 0, s(50), None));
        assert!(c.remove("file:a", 0, Duration::from_millis(90_200)));
        assert!(!c.remove("file:a", 0, s(50)));
        assert!(c.remove("file:a", 0, s(30)));
        assert_eq!(c.videos.len(), 1, "a video with none left is dropped");
    }

    #[test]
    fn round_trips() {
        let mut c = UserChapters::default();
        c.add("disc:LABEL|Name", 800, s(5), None);
        c.add("disc:LABEL|Name", 800, s(65), Some("Song".into()));
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<UserChapters>(&text).unwrap(), c);
    }

    #[test]
    fn reads_unnamed_chapters_saved_before() {
        let c: UserChapters = toml::from_str(
            "[[video]]\nkey = \"file:/v/a.mkv\"\nplaylist = 0\nchapters = [5000, 65000]\n",
        )
        .unwrap();
        let chapters = c.get("file:/v/a.mkv", 0);
        assert_eq!(at(&chapters), [s(5), s(65)]);
        assert!(chapters.iter().all(|c| c.name.is_none()));
    }

    #[test]
    fn moves_to_a_new_key() {
        let mut c = UserChapters::default();
        c.add("file:/v/a.mkv", 0, s(5), None);
        assert!(c.rekey("file:/v/a.mkv", "file:abc"));
        assert_eq!(at(&c.get("file:abc", 0)), [s(5)]);
        assert!(
            !c.rekey("file:/v/a.mkv", "file:abc"),
            "nothing left to move"
        );
    }

    #[test]
    fn merges_with_the_videos_own() {
        let added = |secs: &[u64]| -> Vec<UserChapter> {
            secs.iter()
                .map(|&t| UserChapter {
                    at: s(t),
                    name: None,
                })
                .collect()
        };
        assert_eq!(merge(&[], &[]), []);
        // None of its own: the first chapter starts at the beginning.
        assert_eq!(merge(&[], &added(&[60])), [s(0), s(60)]);
        assert_eq!(
            merge(&[s(0), s(100)], &added(&[50, 100])),
            [s(0), s(50), s(100)]
        );
    }

    #[test]
    fn fingerprints_follow_contents_not_names() {
        let dir = std::env::temp_dir().join(format!("bloom-fp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.mkv"), dir.join("b.mkv"), dir.join("c.mkv"));
        let big: Vec<u8> = (0..3 * FINGERPRINT_SPAN as usize)
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(&a, &big).unwrap();
        std::fs::write(&b, &big).unwrap();
        let mut other = big.clone();
        *other.last_mut().unwrap() ^= 1;
        std::fs::write(&c, &other).unwrap();
        let fa = fingerprint(&a).unwrap();
        assert_eq!(fa, fingerprint(&b).unwrap(), "same contents, other name");
        assert_ne!(fa, fingerprint(&c).unwrap(), "a changed ending");
        std::fs::write(&c, b"small").unwrap();
        assert_eq!(fingerprint(&c).unwrap().len(), 32);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
