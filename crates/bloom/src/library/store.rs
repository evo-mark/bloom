//! The music index: every audio file found, with its tags, and the album
//! and artist art found for them. Kept on disk between runs, and turned
//! into a [`Snapshot`] (albums and artists) for the Music tab.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::prelude::*;
use serde::{Deserialize, Serialize};

use super::sort::sort_key;
use crate::audio_files;
use crate::play_stats::split_featuring;
use crate::theaudiodb::normalise;

/// Bump when [`Track`] changes in a way old files can't be read as.
const FORMAT: u32 = 1;

/// Bump when [`read_track`] reads more from the tags: every file is read
/// again at the next scan (the art found is kept).
const TAGS: u32 = 2;

/// Who an album is filed under when no one artist has most of its tracks.
pub const VARIOUS_ARTISTS: &str = "Various Artists";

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
    /// Its MusicBrainz release (album) ID: tracks sharing one are one
    /// album, whatever their artists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(default)]
    pub duration_ms: u64,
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
        release_id: None,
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
    track.release_id = tag
        .get_string(ItemKey::MusicBrainzReleaseId)
        .map(|s| s.trim().to_lowercase())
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
    /// The [`TAGS`] its tracks were read with.
    #[serde(default)]
    pub tags: u32,
    #[serde(default)]
    pub tracks: BTreeMap<PathBuf, Track>,
    /// Cover found for each album (by [`album_key`]).
    #[serde(default)]
    pub album_art: HashMap<String, PathBuf>,
    /// Picture found for each artist (by [`artist_key`]).
    #[serde(default)]
    pub artist_art: HashMap<String, PathBuf>,
    /// Covers chosen by the user, in place of those found (by
    /// [`album_key`]): copies in Bloom's data folder.
    #[serde(default)]
    pub album_art_custom: HashMap<String, PathBuf>,
    /// Pictures chosen by the user, in place of those found (by
    /// [`artist_key`]).
    #[serde(default)]
    pub artist_art_custom: HashMap<String, PathBuf>,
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
            Some(mut s) if s.format == FORMAT => {
                if s.tags < TAGS {
                    // A changed stamp has the next scan read it again.
                    s.tracks.values_mut().for_each(|t| t.modified = -1);
                    s.tags = TAGS;
                }
                s
            }
            _ => Self {
                format: FORMAT,
                tags: TAGS,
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
        self.snapshot_without(hidden, &HashSet::new(), false)
    }

    /// The albums and artists, leaving out file types in `hidden`, the
    /// songs in `hidden_files` and, with `ignore_duplicates`, all but one
    /// copy of a song an album has twice (see [`same_song`]).
    pub fn snapshot_without(
        &self,
        hidden: &[String],
        hidden_files: &HashSet<PathBuf>,
        ignore_duplicates: bool,
    ) -> Snapshot {
        let mut extensions = BTreeMap::new();
        let mut albums: HashMap<String, AlbumEntry> = HashMap::new();
        let mut artists: HashMap<String, ArtistEntry> = HashMap::new();

        // Tracks gathered into albums before their artist is worked out, so
        // an album with guests ("A & B" on some tracks) isn't split up.
        let mut groups: BTreeMap<String, Vec<(&PathBuf, &Track)>> = BTreeMap::new();
        for (path, track) in &self.tracks {
            let Some(ext) = audio_files::audio_extension(path) else {
                continue;
            };
            *extensions.entry(ext.clone()).or_insert(0usize) += 1;
            if hidden.contains(&ext) || hidden_files.contains(path) {
                continue;
            }
            // A song with no album is a single, an album of its own.
            let title = match &track.album {
                Some(album) => album.clone(),
                None => song_title(path, track),
            };
            groups
                .entry(group_key(path, track, &title))
                .or_default()
                .push((path, track));
        }

        // Albums of the same artist and title (copies in two folders) are
        // still one, as their art and plays are kept by this key.
        let mut merged: BTreeMap<String, Album> = BTreeMap::new();
        for tracks in groups.values() {
            let Some(artist) = album_artist(tracks) else {
                continue;
            };
            let album = album_title(tracks);
            merged
                .entry(album_key(&artist, &album))
                .or_insert_with(|| (artist, album, Vec::new()))
                .2
                .extend(tracks);
        }

        for (key, (artist, album, mut tracks)) in merged {
            if ignore_duplicates {
                // The first copy added stays.
                tracks.sort_by_key(|(_, track)| track.added);
                let mut kept: Vec<(&PathBuf, &Track)> = Vec::with_capacity(tracks.len());
                for (path, track) in tracks {
                    if !kept.iter().any(|&(p, t)| same_song((p, t), (path, track))) {
                        kept.push((path, track));
                    }
                }
                tracks = kept;
            }
            let album = &album;
            for (path, track) in tracks {
                count_for(&mut artists, &artist, track);
                let entry = albums.entry(key.clone()).or_insert_with(|| AlbumEntry {
                    key: key.clone(),
                    title: album.to_string(),
                    artist: artist.clone(),
                    artist_key: artist_key(&artist),
                    title_sort: sort_key(album),
                    artist_sort: sort_key(&artist),
                    year: None,
                    tracks: 0,
                    added: track.added,
                    cover: self
                        .album_art_custom
                        .get(&key)
                        .or_else(|| self.album_art.get(&key))
                        .map(|art| self.shown(art)),
                    custom_art: self.album_art_custom.contains_key(&key),
                    sample: path.clone(),
                    track_list: Vec::new(),
                });
                entry.track_list.push(TrackEntry {
                    path: path.clone(),
                    title: song_title(path, track),
                    number: track.track,
                    disc: track.disc,
                    duration_ms: track.duration_ms,
                    artist: track.artist.clone(),
                });
                entry.tracks += 1;
                entry.added = entry.added.min(track.added);
                entry.year = entry.year.max(track.year);
            }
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
            // The one chosen, else their own picture, else one of their
            // album covers.
            artist.custom_art = self.artist_art_custom.contains_key(&artist.key);
            artist.picture = self
                .artist_art_custom
                .get(&artist.key)
                .or_else(|| self.artist_art.get(&artist.key))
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

/// An album's artist, title and tracks.
type Album<'a> = (String, String, Vec<(&'a PathBuf, &'a Track)>);

/// Adds `track` to `artist`'s counts.
fn count_for(artists: &mut HashMap<String, ArtistEntry>, artist: &str, track: &Track) {
    let entry = artists
        .entry(artist_key(artist))
        .or_insert_with(|| ArtistEntry {
            key: artist_key(artist),
            name: artist.to_string(),
            sort: sort_key(artist),
            albums: 0,
            tracks: 0,
            added: track.added,
            picture: None,
            custom_art: false,
        });
    entry.tracks += 1;
    entry.added = entry.added.max(track.added);
}

/// Which album a track belongs to: its MusicBrainz release, else its
/// folder and album title.
fn group_key(path: &Path, track: &Track, album: &str) -> String {
    match &track.release_id {
        Some(id) => format!("release\n{id}"),
        None => format!(
            "folder\n{}\n{}",
            album_folder(path).display(),
            normalise(album)
        ),
    }
}

/// The folder an album's in: a track's own, or the one above for a disc
/// of it ("Album/CD2/01.flac").
fn album_folder(path: &Path) -> &Path {
    let dir = path.parent().unwrap_or(Path::new(""));
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let disc = ["cd", "disc", "disk"].iter().any(|word| {
        name.strip_prefix(word).is_some_and(|rest| {
            let number = rest.trim_start_matches([' ', '-', '_', '.']);
            !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
        })
    });
    match dir.parent() {
        Some(up) if disc => up,
        _ => dir,
    }
}

/// Whether two of an album's tracks are copies of one song: the same disc,
/// number and title, and no more than two seconds apart in length (a copy
/// in another format or from another rip can differ by a little).
fn same_song(a: (&PathBuf, &Track), b: (&PathBuf, &Track)) -> bool {
    a.1.disc == b.1.disc
        && a.1.track == b.1.track
        && normalise(&song_title(a.0, a.1)) == normalise(&song_title(b.0, b.1))
        && a.1.duration_ms.abs_diff(b.1.duration_ms) <= 2000
}

/// A track's title tag, else its file name.
fn song_title(path: &Path, track: &Track) -> String {
    track.title.clone().unwrap_or_else(|| {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// The album title most of its tracks give (the first, on a tie), or for a
/// single, the song's.
fn album_title(tracks: &[(&PathBuf, &Track)]) -> String {
    let titles: Vec<&str> = tracks
        .iter()
        .filter_map(|(_, t)| t.album.as_deref())
        .collect();
    if titles.is_empty()
        && let Some((path, track)) = tracks.first()
    {
        return song_title(path, track);
    }
    let mut best = ("", 0);
    for title in &titles {
        let count = titles
            .iter()
            .filter(|t| normalise(t) == normalise(title))
            .count();
        if count > best.1 {
            best = (title, count);
        }
    }
    best.0.to_string()
}

/// Who an album is filed under: the album artist its tracks are tagged
/// with, else the artist most of them credit (the main one, so "A" for
/// tracks by "A" and "A & B"), else [`VARIOUS_ARTISTS`]. `None` when no
/// track names anyone.
fn album_artist(tracks: &[(&PathBuf, &Track)]) -> Option<String> {
    let tagged: Vec<&str> = tracks
        .iter()
        .filter_map(|(_, t)| t.album_artist.as_deref())
        .collect();
    if !tagged.is_empty() {
        return main_artist(&tagged).map(|(name, _)| name.to_string());
    }
    let credits: Vec<&str> = tracks
        .iter()
        .filter_map(|(_, t)| t.artist.as_deref())
        .collect();
    let (name, count) = main_artist(&credits)?;
    Some(if count * 2 > credits.len() {
        name.to_string()
    } else {
        VARIOUS_ARTISTS.to_string()
    })
}

/// Of the artists `credits` name (each without its featured guests), the
/// one credited on the most of them, and on how many (the first, on a tie).
fn main_artist<'a>(credits: &[&'a str]) -> Option<(&'a str, usize)> {
    let mut best: Option<(&str, usize)> = None;
    for credit in credits {
        let name = split_featuring(credit).0.trim();
        let name = if name.is_empty() { credit.trim() } else { name };
        let count = credits.iter().filter(|c| credits_artist(c, name)).count();
        if best.is_none_or(|(_, most)| count > most) {
            best = Some((name, count));
        }
    }
    best
}

/// Whether `credit` names `artist`, alone or first of several ("A",
/// "A & B", "A feat. B", "A, B").
fn credits_artist(credit: &str, artist: &str) -> bool {
    if normalise(credit) == normalise(artist) {
        return true;
    }
    let (credit, artist) = (credit.trim().to_lowercase(), artist.trim().to_lowercase());
    let Some(rest) = credit.strip_prefix(&artist) else {
        return false;
    };
    // A whole name: "A" isn't in "Abba".
    if artist.is_empty() || rest.starts_with(char::is_alphanumeric) {
        return false;
    }
    let rest = rest.trim_start();
    [
        "&", ",", "+", "/", ";", "x ", "and ", "with ", "vs", "feat", "ft",
    ]
    .iter()
    .any(|joiner| rest.starts_with(joiner))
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
    /// The cover is one the user chose.
    pub custom_art: bool,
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
    /// The picture is one the user chose.
    pub custom_art: bool,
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
            release_id: None,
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
        assert_eq!(snap.albums.len(), 3, "a song with no album is a single");
        let single = album_named(&snap, "1");
        assert_eq!(single.len(), 1, "titled after the song (here its file)");
        assert_eq!(
            (single[0].artist.as_str(), single[0].tracks),
            ("Hot Chip", 1)
        );
        let vvv = snap
            .albums
            .iter()
            .find(|a| a.title == "Veni Vidi Vicious")
            .unwrap();
        assert_eq!((vvv.tracks, vvv.added), (2, 3));
        assert_eq!(vvv.cover.as_deref(), Some(Path::new("/c/vvv.jpg")));
        assert_eq!(snap.artists.len(), 2);
        let hives = snap.artists.iter().find(|a| a.sort == "hives").unwrap();
        assert_eq!((hives.albums, hives.tracks, hives.added), (2, 3, 9));
        assert_eq!(
            hives.picture.as_deref(),
            Some(Path::new("/c/vvv.jpg")),
            "an album cover stands in for a picture"
        );
        assert_eq!(snap.extensions.get("flac"), Some(&2));

        let without_flac = store.snapshot(&["flac".into()]);
        assert_eq!(without_flac.albums.len(), 2);
        assert_eq!(
            without_flac.extensions.get("flac"),
            Some(&2),
            "counts include hidden types"
        );

        let hidden = HashSet::from([PathBuf::from("/m/b/1.mp3")]);
        let without_one = store.snapshot_without(&[], &hidden, false);
        assert_eq!(without_one.albums.len(), 2, "its only song hidden");
        assert_eq!(without_one.extensions.get("mp3"), Some(&1));
    }

    #[test]
    fn duplicates_can_be_ignored() {
        let song = |title: &str, number, duration_ms, added| Track {
            title: Some(title.into()),
            track: Some(number),
            duration_ms,
            ..track("Low", Some("Things We Lost in the Fire"), added)
        };
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert("/m/flac/1.flac".into(), song("Sunflower", 1, 240_000, 5));
        t.insert("/m/mp3/1.mp3".into(), song("Sunflower", 1, 241_500, 2));
        t.insert("/m/mp3/2.mp3".into(), song("Whitetail", 2, 200_000, 2));
        t.insert("/m/live/1.flac".into(), song("Sunflower", 1, 300_000, 1));

        let all = store.snapshot_without(&[], &HashSet::new(), false);
        assert_eq!(all.albums[0].tracks, 4);
        assert_eq!(all.artists[0].tracks, 4);

        let one_each = store.snapshot_without(&[], &HashSet::new(), true);
        let album = &one_each.albums[0];
        let paths: Vec<_> = album
            .track_list
            .iter()
            .map(|t| t.path.to_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            ["/m/live/1.flac", "/m/mp3/1.mp3", "/m/mp3/2.mp3"],
            "the first copy added stays; a much longer take isn't a copy"
        );
        assert_eq!(one_each.artists[0].tracks, 3);
    }

    fn album_named<'a>(snap: &'a Snapshot, title: &str) -> Vec<&'a AlbumEntry> {
        snap.albums.iter().filter(|a| a.title == title).collect()
    }

    #[test]
    fn chosen_art_wins_until_reset() {
        let mut store = Store::default();
        store.tracks.insert(
            "/m/a/1.flac".into(),
            track("The Hives", Some("Veni Vidi Vicious"), 5),
        );
        let album = album_key("The Hives", "Veni Vidi Vicious");
        let artist = artist_key("The Hives");
        store.album_art.insert(album.clone(), "/c/found.jpg".into());
        store
            .artist_art
            .insert(artist.clone(), "/c/band.jpg".into());
        store
            .album_art_custom
            .insert(album.clone(), "/d/mine.png".into());
        store
            .artist_art_custom
            .insert(artist.clone(), "/d/them.png".into());

        let snap = store.snapshot(&[]);
        let (a, r) = (&snap.albums[0], &snap.artists[0]);
        assert_eq!(a.cover.as_deref(), Some(Path::new("/d/mine.png")));
        assert_eq!(r.picture.as_deref(), Some(Path::new("/d/them.png")));
        assert!(a.custom_art && r.custom_art);

        store.album_art_custom.clear();
        store.artist_art_custom.clear();
        let snap = store.snapshot(&[]);
        let (a, r) = (&snap.albums[0], &snap.artists[0]);
        assert_eq!(a.cover.as_deref(), Some(Path::new("/c/found.jpg")));
        assert_eq!(r.picture.as_deref(), Some(Path::new("/c/band.jpg")));
        assert!(!a.custom_art && !r.custom_art);
    }

    #[test]
    fn guests_dont_split_an_album() {
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert("/m/v/1.flac".into(), track("Vaerisa", Some("Bloom"), 1));
        t.insert(
            "/m/v/2.flac".into(),
            track("Vaerisa & Car Astor", Some("Bloom"), 1),
        );
        t.insert(
            "/m/v/3.flac".into(),
            track("Vaerisa feat. Someone", Some("Bloom"), 1),
        );
        let snap = store.snapshot(&[]);
        let albums = album_named(&snap, "Bloom");
        assert_eq!(albums.len(), 1);
        assert_eq!(
            (albums[0].artist.as_str(), albums[0].tracks),
            ("Vaerisa", 3)
        );
        assert_eq!(snap.artists.len(), 1, "guests aren't artists of their own");
    }

    #[test]
    fn a_duo_album_stays_the_duos() {
        let mut store = Store::default();
        for n in 1..=2 {
            store.tracks.insert(
                format!("/m/sg/{n}.flac").into(),
                track("Simon & Garfunkel", Some("Bookends"), 1),
            );
        }
        let snap = store.snapshot(&[]);
        assert_eq!(snap.albums[0].artist, "Simon & Garfunkel");
    }

    #[test]
    fn mixed_artists_without_a_tag_are_various() {
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert("/m/now/1.flac".into(), track("A", Some("Now 1"), 1));
        t.insert("/m/now/2.flac".into(), track("B", Some("Now 1"), 1));
        t.insert("/m/now/3.flac".into(), track("Abba", Some("Now 1"), 1));
        let snap = store.snapshot(&[]);
        assert_eq!(snap.albums.len(), 1);
        assert_eq!(snap.albums[0].artist, VARIOUS_ARTISTS);
    }

    #[test]
    fn the_album_artist_tag_wins_and_fills_gaps() {
        let mut store = Store::default();
        let mut tagged = track("A & B", Some("X"), 1);
        tagged.album_artist = Some("A".into());
        store.tracks.insert("/m/x/1.flac".into(), tagged);
        store
            .tracks
            .insert("/m/x/2.flac".into(), track("B", Some("X"), 1));
        let snap = store.snapshot(&[]);
        assert_eq!(snap.albums.len(), 1);
        assert_eq!(
            (snap.albums[0].artist.as_str(), snap.albums[0].tracks),
            ("A", 2)
        );
    }

    #[test]
    fn releases_and_disc_folders_join_up() {
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert("/m/al/CD1/1.flac".into(), track("A", Some("Al"), 1));
        t.insert("/m/al/Disc 2/1.flac".into(), track("A", Some("Al"), 1));
        let mut one = track("A", Some("Rel"), 1);
        one.release_id = Some("r1".into());
        let mut two = track("A feat. B", Some("Rel (Deluxe)"), 1);
        two.release_id = Some("r1".into());
        let mut three = track("A", Some("Rel"), 1);
        three.release_id = Some("r1".into());
        t.insert("/m/one/1.flac".into(), one);
        t.insert("/m/two/2.flac".into(), two);
        t.insert("/m/one/3.flac".into(), three);
        let snap = store.snapshot(&[]);
        assert_eq!(album_named(&snap, "Al")[0].tracks, 2);
        assert_eq!(album_named(&snap, "Rel")[0].tracks, 3);
        assert_eq!(snap.albums.len(), 2);
    }

    #[test]
    fn same_title_in_two_folders_by_different_artists_stays_apart() {
        let mut store = Store::default();
        let t = &mut store.tracks;
        t.insert("/m/a/1.flac".into(), track("A", Some("Greatest Hits"), 1));
        t.insert("/m/b/1.flac".into(), track("B", Some("Greatest Hits"), 1));
        assert_eq!(album_named(&store.snapshot(&[]), "Greatest Hits").len(), 2);
    }

    #[test]
    fn an_old_index_reads_its_tags_again() {
        let dir = std::env::temp_dir().join(format!("bloom-store-{}", std::process::id()));
        let path = dir.join("index.json");
        let mut store = Store {
            format: FORMAT,
            ..Store::default()
        };
        store.tracks.insert("/m/1.flac".into(), track("A", None, 7));
        store.album_art.insert("k".into(), "/c.jpg".into());
        store.save(&path);
        let loaded = Store::load(&path);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(loaded.tags, TAGS);
        let track = &loaded.tracks[Path::new("/m/1.flac")];
        assert_eq!((track.modified, track.added), (-1, 7));
        assert_eq!(loaded.album_art.len(), 1, "art found is kept");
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
