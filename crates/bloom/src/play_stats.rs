//! How often each song has been played, and when it last was. Stored at
//! `$XDG_STATE_HOME/bloom/plays.json`.
//!
//! Songs are known by artist, album and title (not by file), so their
//! plays survive moving, renaming or re-encoding the files.
//!
//! A play counts once it's been listened to for half its length or four
//! minutes, whichever comes first (the rule scrobblers use). Songs of 30
//! seconds or less never count.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};
use crate::theaudiodb::normalise;

/// Songs this short never count.
const SHORTEST: Duration = Duration::from_secs(30);
/// Listening this long always counts.
const ENOUGH: Duration = Duration::from_secs(4 * 60);
/// A jump forward bigger than this between two looks at the position is a
/// seek, not listening.
const MOST_PER_STEP: Duration = Duration::from_secs(2);

/// One song's plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayRecord {
    pub count: u32,
    /// Seconds since 1970.
    #[serde(default)]
    pub first_played: i64,
    /// Seconds since 1970.
    pub last_played: i64,
}

/// All of one artist's (or one album's) plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArtistPlays {
    pub count: u32,
    /// Seconds since 1970.
    pub first_played: i64,
    /// Seconds since 1970.
    pub last_played: i64,
}

impl ArtistPlays {
    fn add(&mut self, song: &PlayRecord) {
        let first = if song.first_played > 0 {
            song.first_played
        } else {
            song.last_played
        };
        self.first_played = if self.count == 0 {
            first
        } else {
            self.first_played.min(first)
        };
        self.last_played = self.last_played.max(song.last_played);
        self.count = self.count.saturating_add(song.count);
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PlayStats {
    #[serde(default)]
    songs: HashMap<String, PlayRecord>,
    /// Totals by artist (as [`normalise`]d), kept up to date.
    #[serde(skip)]
    artists: HashMap<String, ArtistPlays>,
    /// Totals by album (artist and title, as [`normalise`]d, one per
    /// line), kept up to date.
    #[serde(skip)]
    albums: HashMap<String, ArtistPlays>,
    /// Goes up with every change, so sorts by plays know to sort again.
    #[serde(skip)]
    version: u64,
}

impl PlayStats {
    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("plays.json"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| {
                Self::from_text(&t)
                    .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable play counts"))
                    .ok()
            })
            .unwrap_or_default()
    }

    fn from_text(text: &str) -> serde_json::Result<Self> {
        let mut stats: Self = serde_json::from_str(text)?;
        stats.total_up();
        Ok(stats)
    }

    /// Work out the artists' and albums' totals from the songs.
    fn total_up(&mut self) {
        self.artists.clear();
        self.albums.clear();
        for (key, song) in &self.songs {
            self.artists
                .entry(artist_of(key).to_string())
                .or_default()
                .add(song);
            self.albums
                .entry(album_of(key).to_string())
                .or_default()
                .add(song);
        }
    }

    /// The file's contents, to write with [`save_text`] (off the UI thread).
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn get(&self, artist: &str, album: &str, title: &str) -> Option<PlayRecord> {
        self.songs.get(&key(artist, album, title)).copied()
    }

    /// One more play, now.
    pub fn record(&mut self, artist: &str, album: &str, title: &str) -> PlayRecord {
        self.record_at(artist, album, title, now())
    }

    fn record_at(&mut self, artist: &str, album: &str, title: &str, at: i64) -> PlayRecord {
        let entry = self.songs.entry(key(artist, album, title)).or_default();
        if entry.count == 0 || at < entry.first_played {
            entry.first_played = at;
        }
        entry.count = entry.count.saturating_add(1);
        entry.last_played = entry.last_played.max(at);
        let song = *entry;
        let one = PlayRecord {
            count: 1,
            first_played: at,
            last_played: at,
        };
        self.artists.entry(normalise(artist)).or_default().add(&one);
        self.albums
            .entry(album_key(artist, album))
            .or_default()
            .add(&one);
        self.version += 1;
        song
    }

    /// All of `artist`'s plays, if they've been played.
    pub fn artist(&self, artist: &str) -> Option<ArtistPlays> {
        self.artists.get(&normalise(artist)).copied()
    }

    /// All the plays of `artist`'s album `album`, if it's been played.
    pub fn album(&self, artist: &str, album: &str) -> Option<ArtistPlays> {
        self.albums.get(&album_key(artist, album)).copied()
    }

    /// Goes up with every change to the counts.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Where `artist` is among the most played artists (1 = most played;
    /// artists with as many plays share a place), if they've been played.
    pub fn artist_rank(&self, artist: &str) -> Option<usize> {
        let plays = self.artist(artist)?.count;
        Some(1 + self.artists.values().filter(|a| a.count > plays).count())
    }

    /// Forget one song's plays (its artist's totals are worked out again
    /// from their other songs).
    pub fn forget(&mut self, artist: &str, album: &str, title: &str) {
        if self.songs.remove(&key(artist, album, title)).is_none() {
            return;
        }
        self.total_up();
        self.version += 1;
    }

    pub fn clear(&mut self) {
        self.songs.clear();
        self.artists.clear();
        self.albums.clear();
        self.version += 1;
    }
}

pub fn save_text(path: &Path, text: &str) {
    if let Err(e) = write_atomic(path, text) {
        tracing::warn!(error = %e, "could not save play counts");
    }
}

/// `artist`, `album` and `title`, compared loosely ("The Hives" =
/// "Hives, The"), one per line.
fn key(artist: &str, album: &str, title: &str) -> String {
    format!(
        "{}\n{}\n{}",
        normalise(artist),
        normalise(album),
        normalise(title)
    )
}

/// `artist` and `album`, as [`key`] starts.
fn album_key(artist: &str, album: &str) -> String {
    format!("{}\n{}", normalise(artist), normalise(album))
}

/// The artist part of a [`key`].
fn artist_of(key: &str) -> &str {
    key.split('\n').next().unwrap_or_default()
}

/// The artist and album part of a [`key`].
fn album_of(key: &str) -> &str {
    key.rsplit_once('\n').map_or(key, |(album, _)| album)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// How long a song has been listened to this time, from looks at its
/// position as it plays: seeks and replays from the start don't add.
#[derive(Debug, Default)]
pub struct Listening {
    last: Option<Duration>,
    heard: Duration,
    counted: bool,
}

impl Listening {
    /// The song's at `position`. True the once it's been heard long
    /// enough to count as a play.
    pub fn at(&mut self, position: Duration, length: Option<Duration>) -> bool {
        if let Some(last) = self.last.replace(position)
            && position > last
            && position - last <= MOST_PER_STEP
        {
            self.heard += position - last;
        }
        if self.counted || !length.is_some_and(|l| self.heard >= needed(l)) {
            return false;
        }
        self.counted = true;
        true
    }
}

/// How long a song of `length` must be heard for to count (forever, for
/// one of [`SHORTEST`] or less).
fn needed(length: Duration) -> Duration {
    if length <= SHORTEST {
        Duration::MAX
    } else {
        (length / 2).min(ENOUGH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// Plays from `from` to `to`, a second at a time; true if it counted.
    fn listen(l: &mut Listening, from: u64, to: u64, length: u64) -> bool {
        (from..=to).any(|s| l.at(secs(s), Some(secs(length))))
    }

    #[test]
    fn counts_at_half_or_four_minutes() {
        assert_eq!(needed(secs(180)), secs(90));
        assert_eq!(needed(secs(600)), secs(240));
        assert_eq!(needed(secs(30)), Duration::MAX);

        let mut l = Listening::default();
        assert!(!listen(&mut l, 0, 89, 180));
        assert!(listen(&mut l, 90, 90, 180));
        // Only the once.
        assert!(!listen(&mut l, 91, 180, 180));
    }

    #[test]
    fn seeking_isnt_listening() {
        let mut l = Listening::default();
        assert!(!listen(&mut l, 0, 10, 180));
        // Jump to near the end: the jump doesn't count.
        assert!(!listen(&mut l, 170, 180, 180));
        // Back to the start and on: only what's heard adds up.
        assert!(!listen(&mut l, 0, 68, 180));
        assert!(listen(&mut l, 69, 70, 180));
    }

    #[test]
    fn short_songs_never_count() {
        let mut l = Listening::default();
        assert!(!listen(&mut l, 0, 30, 30));
        assert!(!l.at(secs(10), None), "unknown length");
    }

    #[test]
    fn remembers_by_song_not_file() {
        let mut stats = PlayStats::default();
        stats.record_at(
            "The Hives",
            "Veni Vidi Vicious",
            "Hate to Say I Told You So",
            100,
        );
        let r = stats.record_at(
            "Hives, The",
            "Veni Vidi Vicious",
            "Hate To Say I Told You So",
            200,
        );
        assert_eq!(
            r,
            PlayRecord {
                count: 2,
                first_played: 100,
                last_played: 200
            }
        );
        let back = PlayStats::from_text(&stats.to_text()).unwrap();
        assert_eq!(
            back.get(
                "The Hives",
                "Veni Vidi Vicious",
                "Hate to say I told you so"
            ),
            Some(r)
        );
        assert_eq!(
            back.get("The Hives", "Tyrannosaurus Hives", "Walk Idiot Walk"),
            None
        );
    }

    #[test]
    fn totals_and_ranks_artists() {
        let mut stats = PlayStats::default();
        for at in [300, 100, 200] {
            stats.record_at("The Hives", "Veni Vidi Vicious", "Main Offender", at);
        }
        stats.record_at("Hives, The", "Tyrannosaurus Hives", "Walk Idiot Walk", 400);
        stats.record_at("Blur", "Parklife", "Parklife", 50);
        stats.record_at("Pulp", "Different Class", "Disco 2000", 60);
        let hives = ArtistPlays {
            count: 4,
            first_played: 100,
            last_played: 400,
        };
        assert_eq!(stats.artist("the hives"), Some(hives));
        assert_eq!(stats.artist_rank("The Hives"), Some(1));
        assert_eq!(stats.artist_rank("Blur"), Some(2));
        assert_eq!(stats.artist_rank("Pulp"), Some(2), "a tie shares second");
        assert_eq!(stats.artist_rank("Oasis"), None);

        // Worked out again when read back.
        let back = PlayStats::from_text(&stats.to_text()).unwrap();
        assert_eq!(back.artist("The Hives"), Some(hives));
        assert_eq!(back.artist_rank("Pulp"), Some(2));
        assert_eq!(
            back.album("hives, the", "veni vidi vicious").unwrap().count,
            3
        );
        assert_eq!(
            back.album("The Hives", "Tyrannosaurus Hives")
                .unwrap()
                .count,
            1
        );
        assert_eq!(back.album("The Hives", "Barely Legal"), None);
    }

    #[test]
    fn forgets_one_song() {
        let mut stats = PlayStats::default();
        stats.record_at("The Hives", "Veni Vidi Vicious", "Main Offender", 100);
        stats.record_at("The Hives", "Veni Vidi Vicious", "Main Offender", 300);
        stats.record_at("The Hives", "Veni Vidi Vicious", "Find Another Girl", 200);
        stats.record_at("Blur", "Parklife", "Parklife", 50);

        stats.forget("Hives, The", "Veni Vidi Vicious", "main offender");
        assert_eq!(
            stats.get("The Hives", "Veni Vidi Vicious", "Main Offender"),
            None
        );
        assert_eq!(
            stats.artist("The Hives"),
            Some(ArtistPlays {
                count: 1,
                first_played: 200,
                last_played: 200
            })
        );
        stats.forget("The Hives", "Veni Vidi Vicious", "Find Another Girl");
        assert_eq!(stats.artist("The Hives"), None, "no plays left");
        assert_eq!(stats.album("The Hives", "Veni Vidi Vicious"), None);
        assert_eq!(stats.album("Blur", "Parklife").unwrap().count, 1);
        assert_eq!(stats.artist_rank("Blur"), Some(1));
    }
}
