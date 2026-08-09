//! Recently played sources, shown in the quick menu's "Open Recent". Stored at
//! `$XDG_STATE_HOME/bloom/recent.toml`, most recent first.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bloom_engine::PlaybackPosition;
use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};
use crate::session::SavedPosition;

/// Entries kept on disk (the menu shows fewer).
const MAX_ENTRIES: usize = 10;

/// What a source is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// Optical drive (`/dev/sr0`).
    Disc,
    /// Folder containing `BDMV/`.
    Folder,
    /// Disc image or other file.
    File,
    /// Network URL.
    Stream,
}

impl SourceKind {
    pub fn of(source: &Path) -> Self {
        let s = source.to_string_lossy();
        if s.contains("://") {
            Self::Stream
        } else if s.starts_with("/dev/") {
            Self::Disc
        } else if source.is_file() {
            Self::File
        } else {
            Self::Folder
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Disc => "icons/disc.svg",
            Self::Folder => "icons/folder.svg",
            Self::File => "icons/file.svg",
            Self::Stream => "icons/stream.svg",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub source: PathBuf,
    /// Disc title, once known.
    pub name: Option<String>,
    /// Furthest resumable point reached (kept while browsing menus).
    pub position: Option<SavedPosition>,
    /// Unix seconds.
    pub last_played: u64,
    /// Subtitles chosen for this source, restored when it's resumed.
    #[serde(default)]
    pub subtitles: Option<SavedSubtitles>,
    /// Disc audio track chosen for this source.
    #[serde(default)]
    pub audio: Option<SavedAudio>,
    /// Secondary audio file mixed over this source.
    #[serde(default)]
    pub secondary: Option<SavedSecondary>,
}

/// A remembered disc audio track; the language lets it be matched if
/// stream numbering differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAudio {
    pub number: u32,
    pub language: String,
}

/// A remembered secondary audio file and its mix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSecondary {
    pub path: PathBuf,
    pub gain: f32,
    pub offset_ms: i64,
}

/// A remembered subtitle choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedSubtitles {
    Off,
    /// A disc subtitle stream; the language lets it be matched if stream
    /// numbering differs (e.g. another playlist).
    Disc {
        number: u32,
        language: String,
    },
    /// An external subtitle file (OpenSubtitles downloads are cached).
    File {
        path: PathBuf,
    },
}

impl RecentEntry {
    pub fn display_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            self.source.file_name().map_or_else(
                || self.source.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Recent {
    #[serde(default, rename = "entry")]
    entries: Vec<RecentEntry>,
}

impl Recent {
    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("recent.toml"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                toml::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable recent list"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, &text));
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not save recent list");
        }
    }

    /// Most recent first.
    pub fn entries(&self) -> &[RecentEntry] {
        &self.entries
    }

    /// Mark `source` as played now, moving it to the front.
    pub fn touch(&mut self, source: &Path) {
        let mut entry = match self.entries.iter().position(|e| e.source == source) {
            Some(i) => self.entries.remove(i),
            None => RecentEntry {
                source: source.to_path_buf(),
                name: None,
                position: None,
                last_played: 0,
                subtitles: None,
                audio: None,
                secondary: None,
            },
        };
        entry.last_played = now();
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_ENTRIES);
    }

    /// Record the disc's title for `source`.
    pub fn set_name(&mut self, source: &Path, name: Option<String>) {
        if let (Some(e), Some(name)) = (self.find(source), name) {
            e.name = Some(name);
        }
    }

    /// Record how far playback of `source` got. Menu positions are ignored
    /// so the last point in the film is kept.
    pub fn set_position(&mut self, source: &Path, position: PlaybackPosition) {
        if let (Some(e), Some(p)) = (self.find(source), SavedPosition::from_position(position)) {
            e.position = Some(p);
        }
    }

    /// Remember the subtitle choice for `source`.
    pub fn set_subtitles(&mut self, source: &Path, subtitles: SavedSubtitles) {
        if let Some(e) = self.find(source) {
            e.subtitles = Some(subtitles);
        }
    }

    pub fn subtitles(&self, source: &Path) -> Option<&SavedSubtitles> {
        self.entries
            .iter()
            .find(|e| e.source == source)?
            .subtitles
            .as_ref()
    }

    /// Remember the disc audio track for `source`.
    pub fn set_audio(&mut self, source: &Path, audio: SavedAudio) {
        if let Some(e) = self.find(source) {
            e.audio = Some(audio);
        }
    }

    /// Remember (or forget, with `None`) the secondary audio for `source`.
    pub fn set_secondary(&mut self, source: &Path, secondary: Option<SavedSecondary>) {
        if let Some(e) = self.find(source) {
            e.secondary = secondary;
        }
    }

    /// Forget every entry `forget` returns true for.
    pub fn forget(&mut self, mut forget: impl FnMut(&RecentEntry) -> bool) {
        self.entries.retain(|e| !forget(e));
    }

    /// Forget everything.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn entry(&self, source: &Path) -> Option<&RecentEntry> {
        self.entries.iter().find(|e| e.source == source)
    }

    fn find(&mut self, source: &Path) -> Option<&mut RecentEntry> {
        self.entries.iter_mut().find(|e| e.source == source)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn pos(title: u32, secs: u64) -> PlaybackPosition {
        PlaybackPosition {
            title,
            playlist: 100,
            time: Duration::from_secs(secs),
        }
    }

    #[test]
    fn touch_orders_dedupes_and_caps() {
        let mut r = Recent::default();
        for i in 0..12 {
            r.touch(Path::new(&format!("/d{i}")));
        }
        assert_eq!(r.entries().len(), MAX_ENTRIES);
        assert_eq!(r.entries()[0].source, Path::new("/d11"));

        r.touch(Path::new("/d5"));
        assert_eq!(r.entries()[0].source, Path::new("/d5"));
        assert_eq!(
            r.entries()
                .iter()
                .filter(|e| e.source == Path::new("/d5"))
                .count(),
            1
        );
    }

    #[test]
    fn keeps_film_position_while_in_menus() {
        let mut r = Recent::default();
        let src = Path::new("/disc");
        r.touch(src);
        r.set_position(src, pos(1, 600));
        r.set_position(src, pos(0, 30)); // back in the Top Menu
        r.touch(src); // reopened
        assert_eq!(
            r.entries()[0].position.unwrap().to_position().time,
            Duration::from_secs(595)
        );
        r.set_name(src, Some("Interstellar".into()));
        assert_eq!(r.entries()[0].display_name(), "Interstellar");
    }

    #[test]
    fn remembers_subtitles() {
        let mut r = Recent::default();
        let src = Path::new("/disc");
        r.touch(src);
        let disc = SavedSubtitles::Disc {
            number: 3,
            language: "eng".into(),
        };
        r.set_subtitles(src, disc.clone());
        assert_eq!(r.subtitles(src), Some(&disc));
        let text = toml::to_string(&r).unwrap();
        assert!(text.contains("kind = \"disc\""), "{text}");
        let back: Recent = toml::from_str(&text).unwrap();
        assert_eq!(back.subtitles(src), Some(&disc));
        // Older files without the field still load.
        let old: Recent = toml::from_str("[[entry]]\nsource = \"/x\"\nlast_played = 1\n").unwrap();
        assert_eq!(old.subtitles(Path::new("/x")), None);
    }

    #[test]
    fn remembers_audio_and_secondary() {
        let mut r = Recent::default();
        let src = Path::new("/disc");
        r.touch(src);
        let audio = SavedAudio {
            number: 2,
            language: "zho".into(),
        };
        let secondary = SavedSecondary {
            path: "/music/riff.mp3".into(),
            gain: 0.8,
            offset_ms: -1500,
        };
        r.set_audio(src, audio.clone());
        r.set_secondary(src, Some(secondary.clone()));
        let back: Recent = toml::from_str(&toml::to_string(&r).unwrap()).unwrap();
        let e = back.entry(src).unwrap();
        assert_eq!(e.audio.as_ref(), Some(&audio));
        assert_eq!(e.secondary.as_ref(), Some(&secondary));
        r.set_secondary(src, None);
        assert_eq!(r.entry(src).unwrap().secondary, None);
    }

    #[test]
    fn round_trips_and_classifies() {
        let dir = std::env::temp_dir().join(format!("bloom-recent-{}", std::process::id()));
        let path = dir.join("recent.toml");
        let mut r = Recent::default();
        r.touch(&dir);
        r.set_position(&dir, pos(1, 60));
        r.save(&path);
        assert_eq!(Recent::load(&path).entries(), r.entries());

        assert_eq!(SourceKind::of(Path::new("/dev/sr0")), SourceKind::Disc);
        assert_eq!(SourceKind::of(&dir), SourceKind::Folder);
        assert_eq!(SourceKind::of(&path), SourceKind::File);
        assert_eq!(
            SourceKind::of(Path::new("https://x/y.m2ts")),
            SourceKind::Stream
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
