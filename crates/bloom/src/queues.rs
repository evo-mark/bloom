//! The music and film queues, and the song playing, kept between runs at
//! `$XDG_STATE_HOME/bloom/queues.json`, so they're back after a restart
//! (Settings → General → Restart playback).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedQueues {
    /// The song playing (or paused), and how far in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<SavedSong>,
    /// Seconds into it.
    #[serde(default)]
    pub position: f64,
    /// Songs to play after it, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<SavedSong>,
    /// Discs and folders to play after the film, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub videos: Vec<SavedVideo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSong {
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub number: Option<u32>,
    #[serde(default)]
    pub disc: Option<u32>,
    #[serde(default)]
    pub duration_ms: u64,
    pub artist: String,
    pub album: String,
    #[serde(default)]
    pub cover: Option<PathBuf>,
    #[serde(default)]
    pub album_key: Option<String>,
    /// Queued as the rest of its album.
    #[serde(default)]
    pub from_album: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedVideo {
    pub path: PathBuf,
    pub title: String,
    /// The title to start at (`None`: the disc's First Play).
    #[serde(default)]
    pub title_number: Option<u32>,
    /// Straight to the top menu.
    #[serde(default)]
    pub top_menu: bool,
    /// Queued as the rest of a playlist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_playlist: bool,
}

impl SavedQueues {
    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("queues.json"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                serde_json::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable queues"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.song.is_none() && self.songs.is_empty() && self.videos.is_empty()
    }

    /// The file's contents, to write with [`save_text`] (off the UI thread).
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Without what's gone since they were saved (files moved or deleted,
    /// discs no longer there).
    pub fn without_missing(mut self) -> Self {
        if self.song.as_ref().is_some_and(|s| !s.path.exists()) {
            self.song = None;
            self.position = 0.;
        }
        self.songs.retain(|s| s.path.exists());
        self.videos.retain(|v| v.path.exists());
        self
    }
}

/// Write `text` (from [`SavedQueues::to_text`]); empty removes the file.
pub fn save_text(path: &Path, text: &str) {
    if text.is_empty() {
        clear(path);
    } else if let Err(e) = write_atomic(path, text) {
        tracing::warn!(error = %e, "could not save the queues");
    }
}

pub fn clear(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "could not remove the saved queues"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &Path) -> SavedSong {
        SavedSong {
            path: path.to_path_buf(),
            title: "Main Offender".into(),
            number: Some(2),
            disc: None,
            duration_ms: 150_000,
            artist: "The Hives".into(),
            album: "Veni Vidi Vicious".into(),
            cover: None,
            album_key: Some("hives\nveni".into()),
            from_album: true,
        }
    }

    #[test]
    fn round_trips_and_drops_whats_gone() {
        let dir = std::env::temp_dir().join(format!("bloom-queues-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let here = dir.join("here.flac");
        std::fs::write(&here, b"").unwrap();
        let gone = dir.join("gone.flac");
        let saved = SavedQueues {
            song: Some(song(&gone)),
            position: 42.5,
            songs: vec![song(&here), song(&gone)],
            videos: vec![SavedVideo {
                path: dir.clone(),
                title: "Film".into(),
                title_number: None,
                top_menu: false,
                from_playlist: true,
            }],
        };
        let path = dir.join("queues.json");
        save_text(&path, &saved.to_text());
        let back = SavedQueues::load(&path);
        assert_eq!(back, saved);

        let kept = back.without_missing();
        assert_eq!(kept.song, None, "its file's gone");
        assert_eq!(kept.position, 0.);
        assert_eq!(kept.songs, vec![song(&here)]);
        assert_eq!(kept.videos.len(), 1);

        save_text(&path, "");
        assert!(!path.exists(), "nothing to keep: no file");
        assert!(SavedQueues::load(&path).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
