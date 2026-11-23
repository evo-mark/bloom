//! Playlists, kept at `$XDG_DATA_HOME/bloom/playlists.json`. Music and
//! videos have their own, as the queues do: songs from the music library,
//! and films and episodes from the Videos page.
//!
//! Each item keeps what's needed to show and play it (its file, title and
//! picture), so a playlist still shows while the library's being read, and
//! an item whose file has gone is skipped when it's played.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};
use crate::queues::SavedSong;

/// Which playlists: music or videos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaylistKind {
    #[default]
    Music,
    Videos,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Playlists {
    /// The id the next new playlist gets.
    #[serde(default)]
    next_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub music: Vec<Playlist<SavedSong>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub videos: Vec<Playlist<PlaylistVideo>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playlist<T> {
    /// Tells playlists apart (names needn't be unique).
    pub id: u64,
    pub name: String,
    /// In the order they play.
    #[serde(default = "Vec::new")]
    pub items: Vec<T>,
}

/// A film or episode in a playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistVideo {
    /// The file, or a Blu-ray folder.
    pub path: PathBuf,
    pub title: String,
    /// Under the title: a film's year, an episode's show and number.
    #[serde(default)]
    pub detail: String,
    /// A film's or show's poster (tall), or an episode's still (wide).
    #[serde(default)]
    pub picture: Option<PathBuf>,
    /// `picture` is a still.
    #[serde(default)]
    pub wide: bool,
}

/// What a playlist holds.
pub trait PlaylistItem {
    fn path(&self) -> &Path;
}

impl PlaylistItem for SavedSong {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl PlaylistItem for PlaylistVideo {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl<T: PlaylistItem> Playlist<T> {
    /// Add `items` to the end, leaving out those already in it. Returns how
    /// many were added.
    pub fn add(&mut self, items: impl IntoIterator<Item = T>) -> usize {
        let before = self.items.len();
        for item in items {
            if !self.items.iter().any(|i| i.path() == item.path()) {
                self.items.push(item);
            }
        }
        self.items.len() - before
    }

    /// Move item `from` up (`by` < 0) or down, staying in the list.
    pub fn shift(&mut self, from: usize, by: isize) {
        if from >= self.items.len() {
            return;
        }
        let to = from
            .saturating_add_signed(by)
            .min(self.items.len().saturating_sub(1));
        let item = self.items.remove(from);
        self.items.insert(to, item);
    }
}

impl Playlists {
    pub fn default_path() -> Option<PathBuf> {
        project_dirs().map(|d| d.data_dir().join("playlists.json"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                serde_json::from_str(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable playlists"))
                    .ok()
            })
            .unwrap_or_default()
    }

    /// The file's contents, to write with [`save_text`] (off the UI thread).
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    fn take_id(&mut self) -> u64 {
        // Never reuse an id, even one from a file written by hand.
        let used = self
            .music
            .iter()
            .map(|p| p.id)
            .chain(self.videos.iter().map(|p| p.id))
            .max()
            .map_or(0, |m| m + 1);
        let id = self.next_id.max(used);
        self.next_id = id + 1;
        id
    }

    /// A new, empty music playlist called `name`: its id.
    pub fn new_music(&mut self, name: String) -> u64 {
        let id = self.take_id();
        self.music.push(Playlist {
            id,
            name,
            items: Vec::new(),
        });
        id
    }

    /// A new, empty video playlist called `name`: its id.
    pub fn new_videos(&mut self, name: String) -> u64 {
        let id = self.take_id();
        self.videos.push(Playlist {
            id,
            name,
            items: Vec::new(),
        });
        id
    }

    pub fn music_mut(&mut self, id: u64) -> Option<&mut Playlist<SavedSong>> {
        self.music.iter_mut().find(|p| p.id == id)
    }

    pub fn videos_mut(&mut self, id: u64) -> Option<&mut Playlist<PlaylistVideo>> {
        self.videos.iter_mut().find(|p| p.id == id)
    }

    /// The name of playlist `id`, of `kind`.
    pub fn name(&self, kind: PlaylistKind, id: u64) -> Option<&str> {
        match kind {
            PlaylistKind::Music => self.music.iter().find(|p| p.id == id).map(|p| &p.name),
            PlaylistKind::Videos => self.videos.iter().find(|p| p.id == id).map(|p| &p.name),
        }
        .map(String::as_str)
    }

    pub fn rename(&mut self, kind: PlaylistKind, id: u64, name: String) {
        match kind {
            PlaylistKind::Music => {
                if let Some(p) = self.music_mut(id) {
                    p.name = name;
                }
            }
            PlaylistKind::Videos => {
                if let Some(p) = self.videos_mut(id) {
                    p.name = name;
                }
            }
        }
    }

    pub fn delete(&mut self, kind: PlaylistKind, id: u64) {
        match kind {
            PlaylistKind::Music => self.music.retain(|p| p.id != id),
            PlaylistKind::Videos => self.videos.retain(|p| p.id != id),
        }
    }

    /// Take item `index` out of playlist `id`.
    pub fn remove(&mut self, kind: PlaylistKind, id: u64, index: usize) {
        match kind {
            PlaylistKind::Music => {
                if let Some(p) = self.music_mut(id).filter(|p| index < p.items.len()) {
                    p.items.remove(index);
                }
            }
            PlaylistKind::Videos => {
                if let Some(p) = self.videos_mut(id).filter(|p| index < p.items.len()) {
                    p.items.remove(index);
                }
            }
        }
    }

    /// Move item `index` of playlist `id` up (`by` < 0) or down.
    pub fn shift(&mut self, kind: PlaylistKind, id: u64, index: usize, by: isize) {
        match kind {
            PlaylistKind::Music => {
                if let Some(p) = self.music_mut(id) {
                    p.shift(index, by);
                }
            }
            PlaylistKind::Videos => {
                if let Some(p) = self.videos_mut(id) {
                    p.shift(index, by);
                }
            }
        }
    }
}

/// Write `text` (from [`Playlists::to_text`]).
pub fn save_text(path: &Path, text: &str) {
    if let Err(e) = write_atomic(path, text) {
        tracing::warn!(error = %e, "could not save the playlists");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(path: &str) -> PlaylistVideo {
        PlaylistVideo {
            path: path.into(),
            title: path.into(),
            detail: String::new(),
            picture: None,
            wide: false,
        }
    }

    #[test]
    fn adds_without_repeats_and_moves() {
        let mut lists = Playlists::default();
        let id = lists.new_videos("Films".into());
        let list = lists.videos_mut(id).unwrap();
        assert_eq!(list.add([video("/a"), video("/b")]), 2);
        assert_eq!(
            list.add([video("/b"), video("/c")]),
            1,
            "/b's in it already"
        );
        list.shift(0, 5);
        let paths: Vec<_> = list.items.iter().map(|v| v.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from("/b"), "/c".into(), "/a".into()]);
        list.shift(2, -1);
        assert_eq!(list.items[1].path, PathBuf::from("/a"));
    }

    #[test]
    fn ids_are_never_reused() {
        let mut lists = Playlists::default();
        let a = lists.new_music("A".into());
        let b = lists.new_videos("B".into());
        assert_ne!(a, b);
        lists.delete(PlaylistKind::Videos, b);
        let c = lists.new_videos("C".into());
        assert!(c > b);
        assert_eq!(lists.name(PlaylistKind::Videos, c), Some("C"));
        assert_eq!(lists.name(PlaylistKind::Music, c), None);
    }

    #[test]
    fn round_trips() {
        let mut lists = Playlists::default();
        let id = lists.new_videos("Films".into());
        lists.videos_mut(id).unwrap().add([video("/a")]);
        lists.rename(PlaylistKind::Videos, id, "Weekend".into());
        let back: Playlists = serde_json::from_str(&lists.to_text()).unwrap();
        assert_eq!(back, lists);
    }
}
