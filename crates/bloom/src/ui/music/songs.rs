//! The Songs view: one row per track, with multi-select.

use super::*;

/// Only rows on screen are built. Ctrl+A selects every song.
pub(super) fn song_list(list: SongList, nav: ItemsNav, cx: &mut Context<PlayerView>) -> AnyElement {
    let SongList {
        snapshot,
        songs,
        order,
        playing,
        menu_for,
        selected,
    } = list;
    let player = cx.entity().downgrade();
    let bar = music_scrollbar(&nav.list_scroll, nav.list_bar.clone(), cx);
    let list = uniform_list(
        "music-songs",
        order.len(),
        move |range: Range<usize>, _, _| {
            range
                .map(|n| {
                    let (a, t) = songs[order[n]];
                    let album = &snapshot.albums[a];
                    let track = &album.track_list[t];
                    let on = playing.as_deref() == Some(track.path.as_path());
                    let menu_open = menu_for.as_deref() == Some(track.path.as_path());
                    let state = RowState {
                        on,
                        menu_open,
                        selected: selected.contains(&track.path),
                    };
                    div()
                        .w_full()
                        .h(px(LIST_ROW_H))
                        .px(px(PAD))
                        .flex()
                        .child(song_row(n, album, track, state, player.clone()))
                })
                .collect()
        },
    )
    .track_scroll(&nav.list_scroll)
    .size_full()
    .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx)))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.stop_music_fling()),
    );
    div()
        .size_full()
        .on_key_down(select_all_keys(cx))
        .child(list)
        .child(bar)
        .into_any_element()
}

pub(super) fn select_all_keys(
    cx: &mut Context<PlayerView>,
) -> impl Fn(&KeyDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    cx.listener(|view, ev: &KeyDownEvent, _, cx| {
        let k = &ev.keystroke;
        if k.key == "a" && k.modifiers.control && !k.modifiers.shift && !k.modifiers.alt {
            view.select_all_songs(cx);
            cx.stop_propagation();
        }
    })
}

/// Click selects it, Ctrl- or Shift-click extends the selection, double-click or Enter plays it,
/// and right-click opens its menu. The playing song is highlighted.
pub(super) fn song_row(
    n: usize,
    album: &AlbumEntry,
    track: &TrackEntry,
    state: RowState,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let RowState {
        on,
        menu_open,
        selected,
    } = state;
    let choice = song_choice(album, track);
    let for_menu = choice.clone();
    let play = player.clone();
    let detail = format!("{} · {}", song_artist(album, track), album.title);
    let length = if track.duration_ms > 0 {
        duration(track.duration_ms)
    } else {
        String::new()
    };
    let cover = art(album.cover.as_deref(), LIST_ART, false, "icons/music.svg").when(on, |d| {
        d.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(colors().video_scrim)
                .child(
                    svg()
                        .path("icons/volume.svg")
                        .size(px(16.))
                        .text_color(colors().highlight),
                ),
        )
    });
    let spoken = format!("{}, {detail}", track.title);
    row(cover, track.title.clone(), detail, length)
        .id(ElementId::NamedInteger("music-song".into(), n as u64))
        .list_item(spoken)
        .aria_selected(selected)
        .px_2()
        .rounded_sm()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(menu_open, |d| d.bg(colors().hover))
        .when(selected, |d| d.bg(colors().highlight_tint))
        .when(on, |d| d.text_color(colors().highlight))
        .on_click(move |ev: &ClickEvent, _, cx| {
            let (choice, click) = (choice.clone(), row_click(ev));
            let _ = play.update(cx, |view, cx| view.click_song(choice, click, cx));
        })
        .on_mouse_down(MouseButton::Right, {
            let (player, for_menu) = (player.clone(), for_menu.clone());
            move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let (song, at) = (for_menu.clone(), ev.position);
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            }
        })
        .map(|d| {
            with_menu_key(d, move |at, _, cx| {
                let song = for_menu.clone();
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            })
        })
        .into_any_element()
}
