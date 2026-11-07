//! Recently played sources, shown in the quick menu's "Open Recent" and on
//! the Recent page. Stored at `$XDG_STATE_HOME/bloom/recent.toml`, most
//! recent first. Songs played recently are kept apart, in
//! `recent_songs.toml` ([`RecentSongs`]).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bloom_engine::PlaybackPosition;
use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};
use crate::queues::SavedSong;
use crate::session::SavedPosition;

/// Entries kept on disk (the menu shows fewer).
const MAX_ENTRIES: usize = 30;
/// Songs kept on disk.
const MAX_SONGS: usize = 50;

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
    /// A disc's file-system label, telling it from other discs played in
    /// the same drive (and whether it's in the drive now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    /// Video → Aspect Ratio and Crop chosen for it, when not the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<SavedFraming>,
    /// The title [`Self::position`] is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched: Option<Watched>,
    /// How many times it's been played (opened, or carried on with).
    /// Counted from when Bloom began keeping count.
    #[serde(default)]
    pub plays: u32,
    /// Unix seconds; 0: not known (played before Bloom kept this).
    #[serde(default)]
    pub first_played: u64,
}

/// The disc title last watched.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Watched {
    /// Its length, in seconds.
    pub length: f64,
    /// It's the disc's main feature (`None`: not known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<bool>,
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

/// Video → Aspect Ratio and Crop, by their stable names ("16:9", "auto").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFraming {
    pub aspect: String,
    pub crop: String,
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
    /// It's the disc labelled `label` (as the drive reports it): its label
    /// was recorded, or its name matches ignoring case, spaces and
    /// punctuation ("BUFFYTHEVAMPIRESLAYER" is "Buffy the Vampire Slayer").
    pub fn is_disc_labelled(&self, label: &str) -> bool {
        let squash = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        match &self.volume {
            Some(volume) => volume == label,
            None => self
                .name
                .as_deref()
                .is_some_and(|n| !squash(n).is_empty() && squash(n) == squash(label)),
        }
    }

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

    /// Mark `source` as played now, moving it to the front. For a disc,
    /// `volume` is its label: a different disc in the same drive gets an
    /// entry of its own.
    pub fn touch(&mut self, source: &Path, volume: Option<&str>) {
        let disc = SourceKind::of(source) == SourceKind::Disc;
        let same = |e: &RecentEntry| {
            e.source == source && (!disc || volume.is_none() || e.volume.as_deref() == volume)
        };
        let mut entry = match self.entries.iter().position(same) {
            Some(i) => self.entries.remove(i),
            None => RecentEntry {
                source: source.to_path_buf(),
                name: None,
                position: None,
                last_played: 0,
                subtitles: None,
                audio: None,
                secondary: None,
                volume: None,
                framing: None,
                watched: None,
                plays: 0,
                first_played: now(),
            },
        };
        if disc && volume.is_some() {
            entry.volume = volume.map(str::to_owned);
        }
        entry.last_played = now();
        entry.plays = entry.plays.saturating_add(1);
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

    /// What title `source`'s position is in.
    pub fn set_watched(&mut self, source: &Path, watched: Watched) {
        if let Some(e) = self.find(source) {
            e.watched = Some(watched);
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

    /// Remember (or forget, with `None`) Video → Aspect Ratio and Crop for
    /// `source`.
    pub fn set_framing(&mut self, source: &Path, framing: Option<SavedFraming>) {
        if let Some(e) = self.find(source) {
            e.framing = framing;
        }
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

/// Songs played recently, newest first: those that counted as a play
/// (see [`crate::play_stats`]).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RecentSongs {
    #[serde(default, rename = "song")]
    songs: Vec<RecentSong>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentSong {
    #[serde(flatten)]
    pub song: SavedSong,
    /// Unix seconds.
    pub played: u64,
}

impl RecentSongs {
    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("recent_songs.toml"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                toml::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable recent songs"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, &text));
        if let Err(e) = result {
            tracing::warn!(error = %e, "could not save recent songs");
        }
    }

    /// Newest first.
    pub fn songs(&self) -> &[RecentSong] {
        &self.songs
    }

    /// `song` was played now: to the front (once).
    pub fn record(&mut self, mut song: SavedSong) {
        song.from_album = false;
        self.songs.retain(|s| s.song.path != song.path);
        self.songs.insert(
            0,
            RecentSong {
                song,
                played: now(),
            },
        );
        self.songs.truncate(MAX_SONGS);
    }

    pub fn forget(&mut self, mut forget: impl FnMut(&RecentSong) -> bool) {
        self.songs.retain(|s| !forget(s));
    }

    pub fn clear(&mut self) {
        self.songs.clear();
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

    #[test]
    fn counts_plays_from_the_first() {
        let mut r = Recent::default();
        let film = Path::new("/v/Brazil.mkv");
        r.touch(film, None);
        r.touch(film, None);
        let e = r.entry(film).unwrap();
        assert_eq!(e.plays, 2);
        assert!(e.first_played > 0 && e.first_played <= e.last_played);
        // Kept from before Bloom counted: no first time known, counting on.
        let old: RecentEntry = serde_json::from_str(
            r#"{"source":"/v/Heat.mkv","name":null,"position":null,"last_played":5}"#,
        )
        .unwrap();
        assert_eq!((old.plays, old.first_played), (0, 0));
    }

    #[test]
    fn each_disc_in_a_drive_has_its_own_entry() {
        let mut r = Recent::default();
        let drive = Path::new("/dev/sr0");
        r.touch(drive, Some("FILM_A"));
        r.set_position(drive, pos(1, 600));
        r.touch(drive, Some("FILM_B"));
        assert_eq!(r.entries().len(), 2, "another disc");
        assert_eq!(r.entries()[0].volume.as_deref(), Some("FILM_B"));
        assert_eq!(r.entries()[0].position, None, "not the other disc's place");
        r.touch(drive, Some("FILM_A"));
        assert_eq!(r.entries().len(), 2, "the first disc again");
        assert!(r.entries()[0].position.is_some());
        // Files aren't told apart by label.
        r.touch(Path::new("/films/x.mkv"), None);
        r.touch(Path::new("/films/x.mkv"), Some("ignored"));
        assert_eq!(r.entries().len(), 3);
    }

    #[test]
    fn knows_its_disc_by_label() {
        let mut r = Recent::default();
        let drive = Path::new("/dev/sr0");
        r.touch(drive, None);
        r.set_name(drive, Some("Buffy the Vampire Slayer".into()));
        let old = &r.entries()[0];
        assert!(old.is_disc_labelled("BUFFYTHEVAMPIRESLAYER"), "by name");
        assert!(!old.is_disc_labelled("PROJECT_HAIL_MARY"));
        r.touch(drive, Some("PHM_DISC1"));
        let new = &r.entries()[0];
        assert!(new.is_disc_labelled("PHM_DISC1"), "by label");
        assert!(!new.is_disc_labelled("PHM_DISC2"));
    }

    fn song(path: &str) -> SavedSong {
        SavedSong {
            path: PathBuf::from(path),
            title: path.into(),
            number: None,
            disc: None,
            duration_ms: 0,
            artist: "A".into(),
            album: "B".into(),
            cover: None,
            album_key: None,
            from_album: true,
        }
    }

    #[test]
    fn recent_songs_newest_first_once_each() {
        let mut r = RecentSongs::default();
        r.record(song("/a.flac"));
        r.record(song("/b.flac"));
        r.record(song("/a.flac"));
        let paths: Vec<_> = r.songs().iter().map(|s| s.song.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from("/a.flac"), PathBuf::from("/b.flac")]);
        assert!(!r.songs()[0].song.from_album);
        // Saved and read back.
        let text = toml::to_string_pretty(&r).unwrap();
        let back: RecentSongs = toml::from_str(&text).unwrap();
        assert_eq!(back.songs(), r.songs());
    }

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
        for i in 0..MAX_ENTRIES + 2 {
            r.touch(Path::new(&format!("/d{i}")), None);
        }
        assert_eq!(r.entries().len(), MAX_ENTRIES);
        assert_eq!(
            r.entries()[0].source,
            Path::new(&format!("/d{}", MAX_ENTRIES + 1))
        );

        r.touch(Path::new("/d5"), None);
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
        r.touch(src, None);
        r.set_position(src, pos(1, 600));
        r.set_position(src, pos(0, 30)); // back in the Top Menu
        r.touch(src, None); // reopened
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
        r.touch(src, None);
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
        r.touch(src, None);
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
        r.touch(&dir, None);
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
