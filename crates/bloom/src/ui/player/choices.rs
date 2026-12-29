//! What's chosen to play: songs, videos and playlists of either, and the queues they make.

use super::*;

/// Something picked to play while something of the same kind is already playing.
pub(in crate::ui) enum PlayChoice {
    Song(SongChoice),
    Video(VideoChoice),
    /// From a playlist: the chosen item first, then the rest.
    Songs(Vec<SongChoice>),
    Videos(Vec<VideoChoice>),
}

impl PlayChoice {
    pub(in crate::ui) fn title(&self) -> String {
        match self {
            Self::Song(song) => song.track.title.clone(),
            Self::Video(video) => video.title.clone(),
            Self::Songs(songs) => songs
                .first()
                .map(|s| s.track.title.clone())
                .unwrap_or_default(),
            Self::Videos(videos) => videos.first().map(|v| v.title.clone()).unwrap_or_default(),
        }
    }

    pub(super) fn is_song(&self) -> bool {
        matches!(self, Self::Song(_) | Self::Songs(_))
    }
}

pub(in crate::ui) struct VideoChoice {
    pub path: PathBuf,
    pub start: StartMode,
    /// The name shown in the queue and prompts.
    pub title: String,
    pub from_playlist: bool,
}

impl VideoChoice {
    pub(super) fn to_saved(&self) -> SavedVideo {
        SavedVideo {
            path: self.path.clone(),
            title: self.title.clone(),
            title_number: match self.start {
                StartMode::Title(n) => Some(n),
                _ => None,
            },
            top_menu: self.start == StartMode::TopMenu,
            from_playlist: self.from_playlist,
        }
    }

    pub(super) fn from_saved(saved: SavedVideo) -> Self {
        let start = match (saved.title_number, saved.top_menu) {
            (Some(n), _) => StartMode::Title(n),
            (None, true) => StartMode::TopMenu,
            (None, false) => StartMode::FirstPlay,
        };
        Self {
            path: saved.path,
            start,
            title: saved.title,
            from_playlist: saved.from_playlist,
        }
    }
}

impl SongChoice {
    pub(in crate::ui) fn to_saved(&self) -> SavedSong {
        SavedSong {
            path: self.track.path.clone(),
            title: self.track.title.clone(),
            number: self.track.number,
            disc: self.track.disc,
            duration_ms: self.track.duration_ms,
            artist: self.artist.clone(),
            album: self.album.clone(),
            cover: self.cover.clone(),
            album_key: self.album_key.clone(),
            from_album: self.from_album,
        }
    }

    pub(super) fn from_saved(saved: SavedSong) -> Self {
        Self {
            track: TrackEntry {
                path: saved.path,
                title: saved.title,
                number: saved.number,
                disc: saved.disc,
                duration_ms: saved.duration_ms,
                artist: None,
            },
            artist: saved.artist,
            album: saved.album,
            // A cover that no longer exists falls back to the placeholder.
            cover: saved.cover.filter(|c| c.exists()),
            album_key: saved.album_key,
            from_album: saved.from_album,
        }
    }
}

/// Anything shorter is treated as an extra or a trailer, not a film.
pub(super) const FEATURE_LENGTH: Duration = Duration::from_secs(20 * 60);
/// Getting this close to the end of a film counts as finishing it; what's left is credits.
pub(super) const FILM_END_MARGIN: Duration = Duration::from_secs(60);

/// True when `playlist` is a film (`length` long) and `at` is within [`FILM_END_MARGIN`] of its
/// end.
pub(super) fn near_film_end(playlist: u32, length: Duration, at: PlaybackPosition) -> bool {
    playlist == at.playlist && length >= FEATURE_LENGTH && at.time + FILM_END_MARGIN >= length
}

#[derive(Clone)]
pub(in crate::ui) struct SongChoice {
    pub track: TrackEntry,
    /// The album's artist and title, which play counts are kept under.
    pub artist: String,
    pub album: String,
    pub cover: Option<PathBuf>,
    /// See [`AlbumEntry::key`].
    pub album_key: Option<String>,
    /// Set when it was queued as the rest of its album ("Queue entire album") rather than chosen.
    pub from_album: bool,
}

/// For files outside the library. Falls back to the file name when there are no tags.
pub(super) fn song_for_file(path: PathBuf, tags: Option<crate::library::Track>) -> SongChoice {
    let tags = tags.as_ref();
    let title = tags
        .and_then(|t| t.title.clone())
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let artist = tags
        .and_then(|t| t.album_artist.clone().or_else(|| t.artist.clone()))
        .unwrap_or_default();
    SongChoice {
        track: TrackEntry {
            title,
            number: tags.and_then(|t| t.track),
            disc: tags.and_then(|t| t.disc),
            duration_ms: tags.map_or(0, |t| t.duration_ms),
            artist: tags.and_then(|t| t.artist.clone()),
            path: path.clone(),
        },
        artist,
        album: tags.and_then(|t| t.album.clone()).unwrap_or_default(),
        cover: path.parent().and_then(crate::album_art::folder_art),
        album_key: None,
        from_album: false,
    }
}

/// The rest of `album` after `track`, followed by songs from `queued` that the user picked
/// themselves. Leftovers from another album are dropped.
pub(super) fn album_queue(
    album: &AlbumEntry,
    track: &Path,
    queued: std::collections::VecDeque<SongChoice>,
) -> std::collections::VecDeque<SongChoice> {
    let rest = album
        .track_list
        .iter()
        .skip_while(|t| t.path != track)
        .skip(1)
        .map(|t| SongChoice {
            track: t.clone(),
            artist: album.artist.clone(),
            album: album.title.clone(),
            cover: album.cover.clone(),
            album_key: Some(album.key.clone()),
            from_album: true,
        });
    rest.chain(queued.into_iter().filter(|s| !s.from_album))
        .collect()
}
