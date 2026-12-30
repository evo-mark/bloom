//! Sorting albums, artists and songs, and matching them against the search.

use super::*;

/// Most plays first, ties broken by most recently played. Never-played items go last.
pub(super) fn by_plays(a: Option<ArtistPlays>, b: Option<ArtistPlays>) -> std::cmp::Ordering {
    let plays = |p: Option<ArtistPlays>| p.map_or((0, 0), |p| (p.count, p.last_played));
    plays(b).cmp(&plays(a))
}

/// Returns indexes into `albums`.
pub(in crate::ui) fn album_order(
    albums: &[AlbumEntry],
    sort: AlbumSort,
    stats: &PlayStats,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..albums.len()).collect();
    let by_title = |a: &AlbumEntry, b: &AlbumEntry| {
        a.title_sort
            .cmp(&b.title_sort)
            .then_with(|| a.artist_sort.cmp(&b.artist_sort))
    };
    order.sort_by(|&i, &j| {
        let (a, b) = (&albums[i], &albums[j]);
        match sort {
            AlbumSort::AToZ => by_title(a, b),
            AlbumSort::ZToA => by_title(b, a),
            AlbumSort::Artist => a
                .artist_sort
                .cmp(&b.artist_sort)
                .then_with(|| a.year.cmp(&b.year))
                .then_with(|| a.title_sort.cmp(&b.title_sort)),
            AlbumSort::RecentlyAdded => b.added.cmp(&a.added).then_with(|| by_title(a, b)),
            AlbumSort::Year => b.year.cmp(&a.year).then_with(|| by_title(a, b)),
            AlbumSort::MostPlayed => by_plays(
                stats.album(&a.artist, &a.title),
                stats.album(&b.artist, &b.title),
            )
            .then_with(|| by_title(a, b)),
        }
    });
    order
}

/// Returns indexes into `artists`.
pub(in crate::ui) fn artist_order(
    artists: &[ArtistEntry],
    sort: ArtistSort,
    stats: &PlayStats,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..artists.len()).collect();
    order.sort_by(|&i, &j| {
        let (a, b) = (&artists[i], &artists[j]);
        let by_name = || a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name));
        match sort {
            ArtistSort::AToZ => by_name(),
            ArtistSort::ZToA => by_name().reverse(),
            ArtistSort::RecentlyAdded => b.added.cmp(&a.added).then_with(by_name),
            ArtistSort::MostAlbums => b
                .albums
                .cmp(&a.albums)
                .then_with(|| b.tracks.cmp(&a.tracks))
                .then_with(by_name),
            ArtistSort::MostPlayed => {
                by_plays(stats.artist(&a.name), stats.artist(&b.name)).then_with(by_name)
            }
        }
    });
    order
}

/// Grouped album by album.
pub(in crate::ui) fn all_songs(snapshot: &Snapshot) -> Vec<SongRef> {
    snapshot
        .albums
        .iter()
        .enumerate()
        .flat_map(|(a, album)| (0..album.track_list.len()).map(move |t| (a, t)))
        .collect()
}

/// The track's own artist tag if it has one, otherwise the album artist.
pub(super) fn song_artist<'a>(album: &'a AlbumEntry, track: &'a TrackEntry) -> &'a str {
    track.artist.as_deref().unwrap_or(&album.artist)
}

/// Checks the title, artist and album.
pub(in crate::ui) fn song_matches(search: &Search, album: &AlbumEntry, track: &TrackEntry) -> bool {
    search.matches(&track.title)
        || search.matches(song_artist(album, track))
        || search.matches(&album.title)
}

/// Sorts indexes into `songs`.
pub(in crate::ui) fn song_order(
    snapshot: &Snapshot,
    songs: &[SongRef],
    sort: SongSort,
    stats: &PlayStats,
) -> Vec<usize> {
    use std::cmp::Ordering;
    let song = |i: usize| {
        let (a, t) = songs[i];
        let album = &snapshot.albums[a];
        (album, &album.track_list[t])
    };
    // Build the sort keys once per song rather than on every comparison.
    let titles: Vec<String> = (0..songs.len()).map(|i| fold(&song(i).1.title)).collect();
    let artists: Vec<String> = match sort {
        SongSort::Artist => (0..songs.len())
            .map(|i| {
                let (album, track) = song(i);
                fold(song_artist(album, track))
            })
            .collect(),
        _ => Vec::new(),
    };
    let plays: Vec<Option<crate::play_stats::PlayRecord>> = match sort {
        SongSort::MostPlayed | SongSort::RecentlyPlayed => (0..songs.len())
            .map(|i| {
                let (album, track) = song(i);
                stats.get(&album.artist, &album.title, &track.title)
            })
            .collect(),
        _ => Vec::new(),
    };
    let by_title = |i: usize, j: usize| titles[i].cmp(&titles[j]);
    // Within an album, order by disc number, then track number.
    let in_album = |i: usize, j: usize| {
        let ((a, ta), (b, tb)) = (song(i), song(j));
        a.title_sort
            .cmp(&b.title_sort)
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| (ta.disc, ta.number).cmp(&(tb.disc, tb.number)))
            .then_with(|| songs[i].1.cmp(&songs[j].1))
    };
    let mut order: Vec<usize> = (0..songs.len()).collect();
    order.sort_by(|&i, &j| -> Ordering {
        match sort {
            SongSort::AToZ => by_title(i, j).then_with(|| in_album(i, j)),
            SongSort::ZToA => by_title(j, i).then_with(|| in_album(i, j)),
            SongSort::Artist => artists[i]
                .cmp(&artists[j])
                .then_with(|| song(i).0.year.cmp(&song(j).0.year))
                .then_with(|| in_album(i, j)),
            SongSort::Album => in_album(i, j),
            SongSort::RecentlyAdded => song(j)
                .0
                .added
                .cmp(&song(i).0.added)
                .then_with(|| in_album(i, j)),
            SongSort::MostPlayed => {
                let count = |p: &Option<crate::play_stats::PlayRecord>| {
                    p.map_or((0, 0), |p| (p.count, p.last_played))
                };
                count(&plays[j])
                    .cmp(&count(&plays[i]))
                    .then_with(|| by_title(i, j))
            }
            SongSort::RecentlyPlayed => {
                let last = |p: &Option<crate::play_stats::PlayRecord>| p.map(|p| p.last_played);
                last(&plays[j])
                    .cmp(&last(&plays[i]))
                    .then_with(|| by_title(i, j))
            }
        }
    });
    order
}
