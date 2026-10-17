//! The music index: every audio file found, with its tags, and the album
//! and artist art found for them. Kept on disk between runs, and turned
//! into a [`Snapshot`] (albums and artists) for the Music tab.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::prelude::*;
use serde::{Deserialize, Serialize};

use super::sort::sort_key;
use crate::audio_files;
use crate::theaudiodb::normalise;

/// Bump when [`Track`] changes in a way old files can't be read as.
const FORMAT: u32 = 1;

/// One audio file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub size: u64,
    /// Last modified, seconds since 1970: with `size`, how a changed file
    /// is spotted.
    pub modified: i64,
    /// When it joined the library (seconds since 1970).
    pub added: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(default)]
    pub duration_ms: u64,
}

impl Track {
    /// Who the track is filed under: the album artist, else the artist.
    pub fn filed_under(&self) -> Option<&str> {
        self.album_artist.as_deref().or(self.artist.as_deref())
    }
}

/// A file's size and times, for spotting changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    pub modified: i64,
    /// When it was created, if the filesystem knows (else modified).
    pub created: i64,
}

impl FileStamp {
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let secs = |t: std::io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
        };
        let modified = secs(meta.modified()).unwrap_or(0);
        Some(Self {
            size: meta.len(),
            modified,
            created: secs(meta.created()).unwrap_or(modified),
        })
    }
}

/// Read `path`'s tags. `added` is kept from an earlier reading, else when
/// the file was created.
pub fn read_track(path: &Path, stamp: FileStamp, added: Option<i64>) -> Track {
    let mut track = Track {
        size: stamp.size,
        modified: stamp.modified,
        added: added.unwrap_or(stamp.created),
        title: None,
        artist: None,
        album_artist: None,
        album: None,
        track: None,
        disc: None,
        year: None,
        duration_ms: 0,
    };
    // Unreadable files stay in the index (without tags), so they aren't
    // read again and again.
    let Ok(file) = lofty::read_from_path(path) else {
        return track;
    };
    track.duration_ms = file.properties().duration().as_millis() as u64;
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return track;
    };
    let text = |s: Option<std::borrow::Cow<'_, str>>| {
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    track.title = text(tag.title());
    track.artist = text(tag.artist());
    track.album = text(tag.album());
    track.album_artist = tag
        .get_string(ItemKey::AlbumArtist)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    track.track = tag.track();
    track.disc = tag.disk();
    track.year = tag.date().map(|d| u32::from(d.year)).filter(|y| *y > 0);
    track
}

/// What's kept on disk.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub format: u32,
    #[serde(default)]
    pub tracks: BTreeMap<PathBuf, Track>,
    /// Cover found for each album (by [`album_key`]).
    #[serde(default)]
    pub album_art: HashMap<String, PathBuf>,
    /// Picture found for each artist (by [`artist_key`]).
    #[serde(default)]
    pub artist_art: HashMap<String, PathBuf>,
    /// Small copies of the art, for lists and grids (by original).
    #[serde(default)]
    pub thumbnails: HashMap<PathBuf, PathBuf>,
}

impl Store {
    pub fn load(path: &Path) -> Self {
        let store: Option<Store> = std::fs::read(path).ok().and_then(|bytes| {
            serde_json::from_slice(&bytes)
                .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable music index"))
                .ok()
        });
        match store {
            Some(s) if s.format == FORMAT => s,
            _ => Self {
                format: FORMAT,
                ..Self::default()
            },
        }
    }

    pub fn save(&self, path: &Path) {
        let result = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let partial = path.with_extension("json.part");
                std::fs::write(&partial, bytes)?;
                std::fs::rename(&partial, path)
            });
        if let Err(e) = result {
            tracing::warn!(error = %e, "couldn't save the music index");
        }
    }

    /// Forget tracks outside `folders`.
    pub fn keep_only(&mut self, folders: &[PathBuf]) {
        self.tracks
            .retain(|path, _| folders.iter().any(|f| path.starts_with(f)));
    }

    /// The small copy of `art`, if made, else `art` itself.
    fn shown(&self, art: &Path) -> PathBuf {
        self.thumbnails
            .get(art)
            .cloned()
            .unwrap_or_else(|| art.to_path_buf())
    }

    /// The albums and artists, leaving out file types in `hidden`.
    pub fn snapshot(&self, hidden: &[String]) -> Snapshot {
        let mut extensions = BTreeMap::new();
        let mut albums: HashMap<String, AlbumEntry> = HashMap::new();
        let mut artists: HashMap<String, ArtistEntry> = HashMap::new();

        for (path, track) in &self.tracks {
            let Some(ext) = audio_files::audio_extension(path) else {
                continue;
            };
            *extensions.entry(ext.clone()).or_insert(0usize) += 1;
            if hidden.contains(&ext) {
                continue;
            }
            let Some(artist) = track.filed_under() else {
                continue;
            };
            let artist_entry = artists
                .entry(artist_key(artist))
                .or_insert_with(|| ArtistEntry {
                    key: artist_key(artist),
                    name: artist.to_string(),
                    sort: sort_key(artist),
                    albums: 0,
                    tracks: 0,
                    added: track.added,
                    picture: None,
                });
            artist_entry.tracks += 1;
            artist_entry.added = artist_entry.added.max(track.added);

            let Some(album) = track.album.as_deref() else {
                continue;
            };
            let key = album_key(artist, album);
            let entry = albums.entry(key.clone()).or_insert_with(|| AlbumEntry {
                key: key.clone(),
                title: album.to_string(),
                artist: artist.to_string(),
                artist_key: artist_key(artist),
                title_sort: sort_key(album),
                artist_sort: sort_key(artist),
                year: None,
                tracks: 0,
                added: track.added,
                cover: self.album_art.get(&key).map(|art| self.shown(art)),
                sample: path.clone(),
                track_list: Vec::new(),
            });
            entry.track_list.push(TrackEntry {
                path: path.clone(),
                title: track.title.clone().unwrap_or_else(|| {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                }),
                number: track.track,
                disc: track.disc,
                duration_ms: track.duration_ms,
                artist: track.artist.clone(),
            });
            entry.tracks += 1;
            entry.added = entry.added.min(track.added);
            entry.year = entry.year.max(track.year);
        }

        for album in albums.values_mut() {
            // Untagged numbers last, then by title.
            album.track_list.sort_by(|a, b| {
                (a.disc.unwrap_or(0), a.number.unwrap_or(u32::MAX), &a.title).cmp(&(
                    b.disc.unwrap_or(0),
                    b.number.unwrap_or(u32::MAX),
                    &b.title,
                ))
            });
            if let Some(artist) = artists.get_mut(&album.artist_key) {
                artist.albums += 1;
            }
        }
        for artist in artists.values_mut() {
            // Their own picture, else one of their album covers.
            artist.picture = self
                .artist_art
                .get(&artist.key)
                .map(|art| self.shown(art))
                .or_else(|| {
                    let mut covers: Vec<&AlbumEntry> = albums
                        .values()
                        .filter(|a| a.artist_key == artist.key && a.cover.is_some())
                        .collect();
                    covers.sort_by_key(|a| (a.year, a.title_sort.clone()));
                    covers.first().and_then(|a| a.cover.clone())
                });
        }

        Snapshot {
            albums: albums.into_values().collect(),
            artists: artists.into_values().collect(),
            extensions,
        }
    }
}

/// Identifies an artist however their name is spelt ("The Beatles" /
/// "Beatles, The").
pub fn artist_key(artist: &str) -> String {
    normalise(artist)
}

/// Identifies an album: its artist and title.
pub fn album_key(artist: &str, album: &str) -> String {
    format!("{}\n{}", normalise(artist), normalise(album))
}

/// The library as the Music tab shows it (in no particular order).
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub albums: Vec<AlbumEntry>,
    pub artists: Vec<ArtistEntry>,
    /// How many files of each type there are (all of them, shown or not).
    pub extensions: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumEntry {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub artist_key: String,
    pub title_sort: String,
    pub artist_sort: String,
    /// The latest year on its tracks.
    pub year: Option<u32>,
    pub tracks: usize,
    /// When its first track joined the library.
    pub added: i64,
    /// Its cover (small copy), once found.
    pub cover: Option<PathBuf>,
    /// One of its files, to find art from.
    pub sample: PathBuf,
    /// Its tracks, by disc and track number.
    pub track_list: Vec<TrackEntry>,
}

/// A track as an album lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackEntry {
    pub path: PathBuf,
    /// The title in its tags, else the file's name.
    pub title: String,
    pub number: Option<u32>,
    pub disc: Option<u32>,
    pub duration_ms: u64,
    /// Its own artist tag (which may name others: "A feat. B"), if any.
    pub artist: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtistEntry {
    pub key: String,
    pub name: String,
    pub sort: String,
    pub albums: usize,
    pub tracks: usize,
    /// When their latest track joined the library.
    pub added: i64,
    /// Their picture, else an album cover (small copies), once found.
    pub picture: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(artist: &str, album: Option<&str>, added: i64) -> Track {
        Track {
            size: 1,
            modified: 1,
            added,
            title: None,
            artist: Some(artist.into()),
            album_artist: None,
            album: album.map(String::from),
            track: None,
            disc: None,
            year: Some(2000),
            duration_ms: 0,
        }
    }

    #[test]
    fn groups_into_albums_and_artists() {
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert(
            "/m/a/1.flac".into(),
            track("The Hives", Some("Veni Vidi Vicious"), 5),
        );
        t.insert(
            "/m/a/2.flac".into(),
            track("Hives, The", Some("Veni Vidi Vicious"), 3),
        );
        t.insert(
            "/m/b/1.mp3".into(),
            track("The Hives", Some("Tyrannosaurus Hives"), 9),
        );
        t.insert("/m/c/1.wav".into(), track("Hot Chip", None, 1));
        store.album_art.insert(
            album_key("The Hives", "Veni Vidi Vicious"),
            "/c/vvv.jpg".into(),
        );

        let snap = store.snapshot(&[]);
        assert_eq!(snap.albums.len(), 2);
        let vvv = snap
            .albums
            .iter()
            .find(|a| a.title == "Veni Vidi Vicious")
            .unwrap();
        assert_eq!((vvv.tracks, vvv.added), (2, 3));
        assert_eq!(vvv.cover.as_deref(), Some(Path::new("/c/vvv.jpg")));
        assert_eq!(
            snap.artists.len(),
            2,
            "an artist without albums still counts"
        );
        let hives = snap.artists.iter().find(|a| a.sort == "hives").unwrap();
        assert_eq!((hives.albums, hives.tracks, hives.added), (2, 3, 9));
        assert_eq!(
            hives.picture.as_deref(),
            Some(Path::new("/c/vvv.jpg")),
            "an album cover stands in for a picture"
        );
        assert_eq!(snap.extensions.get("flac"), Some(&2));

        let without_flac = store.snapshot(&["flac".into()]);
        assert_eq!(without_flac.albums.len(), 1);
        assert_eq!(
            without_flac.extensions.get("flac"),
            Some(&2),
            "counts include hidden types"
        );
    }

    #[test]
    fn keeps_only_tracks_in_the_folders() {
        let mut store = Store::default();
        store
            .tracks
            .insert("/m/a/1.flac".into(), track("A", None, 0));
        store.tracks.insert("/n/1.flac".into(), track("B", None, 0));
        store.keep_only(&["/m".into()]);
        assert_eq!(store.tracks.len(), 1);
    }
}
