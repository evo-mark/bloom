//! A song's right-click menu (on an artist's page or in the Songs view),
//! or the selected songs': queue or play it or
//! the rest of its album, edit its tags, forget its plays, or hide it
//! from the library or move its file to the Trash.

use gpui::{Context, Pixels, Point, SharedString, Window, anchored, deferred, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::drop_prompt::Media;
use super::overlay::card;
use super::player::SongChoice;
use super::playlists::NewItems;
use super::theme::colors;
use super::video_menu::item;

/// The menu, open for a song, or for the songs selected.
pub(super) struct SongMenu {
    /// Its top left corner (window coordinates).
    pub at: Point<Pixels>,
    /// The song right-clicked.
    pub song: SongChoice,
    /// The songs selected, in order, when it was one of two or more (the
    /// menu is then for them all); else empty.
    pub songs: Vec<SongChoice>,
}

/// What the menu offers.
pub(super) struct SongMenuModel {
    /// Songs can be played (no film is).
    pub can_play: bool,
    /// Its album has songs after it.
    pub more_after: bool,
    /// Its album (in the library) has other songs.
    pub album_has_more: bool,
    /// Times it's been played.
    pub plays: u32,
}

/// What an item does, given the song and where the menu is.
type Action = fn(&mut PlayerView, SongChoice, Point<Pixels>, &mut Window, &mut Context<PlayerView>);

/// A menu item: its id, label, whether it can be chosen, and what it does.
type Entry = (&'static str, SharedString, bool, Action);

/// What an item of the menu for several songs does, given them and where
/// the menu is.
type ManyAction =
    fn(&mut PlayerView, Vec<SongChoice>, Point<Pixels>, &mut Window, &mut Context<PlayerView>);

/// The menu at `menu.at` (moved to stay in the window; drawn above its
/// backdrop).
pub(super) fn menu(
    menu: &SongMenu,
    model: SongMenuModel,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    if !menu.songs.is_empty() {
        return many_menu(menu, model.can_play, cx).into_any_element();
    }
    let play = model.can_play;
    // `None` is a separator.
    let mut entries: Vec<Option<Entry>> = Vec::new();
    entries.push(Some((
        "sm-queue-song",
        t!("song_menu.queue_song").into(),
        play,
        |v, song, _, _, cx| v.queue_songs(vec![song], cx),
    )));
    if model.more_after {
        entries.push(Some((
            "sm-queue-album",
            t!("song_menu.queue_album").into(),
            play,
            |v, song, _, _, cx| {
                let songs = v.album_from(&song, false);
                v.queue_songs(songs, cx)
            },
        )));
    }
    entries.push(Some((
        "sm-play-song",
        t!("song_menu.play_song").into(),
        play,
        |v, song, _, _, cx| v.play_now(vec![song], cx),
    )));
    if model.more_after {
        entries.push(Some((
            "sm-play-album",
            t!("song_menu.play_album").into(),
            play,
            |v, song, _, _, cx| {
                let songs = v.album_from(&song, true);
                v.play_now(songs, cx)
            },
        )));
    }
    entries.push(None);
    entries.push(Some((
        "sm-add-playlist",
        t!("playlists.add_to_ellipsis").into(),
        true,
        |v, song, at, _, cx| {
            let mut saved = song.to_saved();
            saved.from_album = false;
            v.open_playlist_picker(NewItems::Songs(vec![saved]), at, cx)
        },
    )));
    if model.album_has_more {
        entries.push(Some((
            "sm-add-album-playlist",
            t!("playlists.add_album_ellipsis").into(),
            true,
            |v, song, at, _, cx| {
                let songs = v
                    .whole_album(&song)
                    .iter()
                    .map(|s| {
                        let mut saved = s.to_saved();
                        saved.from_album = false;
                        saved
                    })
                    .collect();
                v.open_playlist_picker(NewItems::Songs(songs), at, cx)
            },
        )));
    }
    entries.push(None);
    entries.push(Some((
        "sm-edit-tags",
        t!("song_menu.edit_tags").into(),
        true,
        |v, song, _, window, cx| v.open_tag_editor(song, window, cx),
    )));
    let plays = if model.plays == 1 {
        t!("song_menu.reset_plays_one")
    } else {
        t!("song_menu.reset_plays", count = model.plays)
    };
    entries.push(Some((
        "sm-reset-plays",
        plays.into(),
        model.plays > 0,
        |v, song, _, _, cx| v.forget_song_plays(&song, cx),
    )));
    entries.push(None);
    entries.push(Some((
        "sm-hide",
        t!("files.hide").into(),
        true,
        |v, song, _, _, cx| v.hide_file(Media::Audio, song.track.path.clone(), cx),
    )));
    entries.push(Some((
        "sm-trash",
        t!("files.trash").into(),
        true,
        |v, song, _, _, cx| {
            v.ask_trash_file(
                Media::Audio,
                song.track.path.clone(),
                song.track.title.clone(),
                cx,
            )
        },
    )));

    let items = entries.into_iter().map(|entry| match entry {
        None => div()
            .my_1()
            .h(px(1.))
            .bg(colors().border)
            .into_any_element(),
        Some((id, label, enabled, action)) => {
            let song = menu.song.clone();
            let at = menu.at;
            item(id, label, SharedString::default(), enabled, false)
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |view, _, window, cx| {
                        // Close first: actions are ignored while a popover
                        // is open.
                        view.close_song_menu(cx);
                        action(view, song.clone(), at, window, cx);
                    }))
                })
                .into_any_element()
        }
    });

    popover(menu.at, items.collect()).into_any_element()
}

/// The menu for the songs selected: queue or play them, add them to a
/// playlist, edit their tags together, or hide them or move their files
/// to the Trash.
fn many_menu(menu: &SongMenu, can_play: bool, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let n = menu.songs.len();
    let entries: Vec<Option<(&'static str, SharedString, bool, ManyAction)>> = vec![
        Some((
            "sm-queue-songs",
            t!("song_menu.queue_songs", count = n).into(),
            can_play,
            |v, songs, _, _, cx| v.queue_songs(songs, cx),
        )),
        Some((
            "sm-play-songs",
            t!("song_menu.play_songs", count = n).into(),
            can_play,
            |v, songs, _, _, cx| v.play_now(songs, cx),
        )),
        None,
        Some((
            "sm-add-songs-playlist",
            t!("playlists.add_to_ellipsis").into(),
            true,
            |v, songs, at, _, cx| {
                let saved = songs
                    .iter()
                    .map(|s| {
                        let mut saved = s.to_saved();
                        saved.from_album = false;
                        saved
                    })
                    .collect();
                v.open_playlist_picker(NewItems::Songs(saved), at, cx)
            },
        )),
        None,
        Some((
            "sm-edit-songs-tags",
            t!("song_menu.edit_tags_many", count = n).into(),
            true,
            |v, songs, _, window, cx| v.open_tag_editor_many(songs, window, cx),
        )),
        None,
        Some((
            "sm-hide-songs",
            t!("files.hide_many", count = n).into(),
            true,
            |v, songs, _, _, cx| {
                let paths = songs.into_iter().map(|s| s.track.path).collect();
                v.hide_files(Media::Audio, paths, cx)
            },
        )),
        Some((
            "sm-trash-songs",
            t!("files.trash_many", count = n).into(),
            true,
            |v, songs, _, _, cx| {
                let paths = songs.into_iter().map(|s| s.track.path).collect();
                v.ask_trash_files(Media::Audio, paths, cx)
            },
        )),
    ];
    let items = entries.into_iter().map(|entry| match entry {
        None => div()
            .my_1()
            .h(px(1.))
            .bg(colors().border)
            .into_any_element(),
        Some((id, label, enabled, action)) => {
            let songs = menu.songs.clone();
            let at = menu.at;
            item(id, label, SharedString::default(), enabled, false)
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |view, _, window, cx| {
                        view.close_song_menu(cx);
                        action(view, songs.clone(), at, window, cx);
                    }))
                })
                .into_any_element()
        }
    });
    popover(menu.at, items.collect())
}

/// The menu's card at `at` (moved to stay in the window; drawn above its
/// backdrop).
fn popover(at: Point<Pixels>, items: Vec<gpui::AnyElement>) -> impl IntoElement {
    deferred(
        anchored().position(at).snap_to_window().child(
            card("song-menu")
                .menu(t!("a11y.menu"))
                .w(px(260.))
                .flex_col()
                .p_1()
                .children(items),
        ),
    )
    .with_priority(1)
}
