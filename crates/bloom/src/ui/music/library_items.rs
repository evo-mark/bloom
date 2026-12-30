//! The Albums and Artists views: tiles in a grid or rows in a list, and the artwork they use.

use super::*;

/// A centred message, optionally with a button that opens Settings → Audio.
pub(super) fn empty(
    message: std::borrow::Cow<'static, str>,
    button: Option<(std::borrow::Cow<'static, str>, bool)>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_4()
        .p_6()
        .child(
            svg()
                .path("icons/music.svg")
                .size(px(48.))
                .text_color(colors().muted),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_color(colors().muted)
                .child(message),
        )
        .when_some(button, |d, (label, _)| {
            d.child(
                div()
                    .id("music-open-settings")
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(colors().accent)
                    .text_color(colors().on_accent)
                    .hover(|s| s.bg(colors().accent_hover))
                    .child(label)
                    .on_click(cx.listener(|view, _, _, cx| view.open_library_settings(cx))),
            )
        })
        .into_any_element()
}

pub(super) fn columns(width: f32) -> usize {
    (((width - 2. * PAD + TILE_GAP) / (TILE + TILE_GAP)).floor() as usize).max(1)
}

/// Only rows on screen are built, so a large library still scrolls smoothly.
pub(super) fn items(
    config: &MusicConfig,
    snapshot: Arc<Snapshot>,
    order: Arc<[usize]>,
    width: f32,
    nav: ItemsNav,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let (view, layout) = (config.view, config.layout);
    let player = cx.entity().downgrade();
    let ItemsNav {
        art_bounds,
        list_scroll,
        list_bar,
        landing,
    } = nav;
    let bar = music_scrollbar(&list_scroll, list_bar, cx);
    // Start each draw with a clean slate, so only pictures drawn this frame have bounds.
    art_bounds.borrow_mut().clear();
    let per_row = match layout {
        MusicLayout::Grid => columns(width),
        MusicLayout::List => 1,
    };
    let rows = order.len().div_ceil(per_row);
    let list = uniform_list("music-items", rows, move |range: Range<usize>, _, _| {
        range
            .map(|line| {
                let start = line * per_row;
                let end = (start + per_row).min(order.len());
                let row_items = order[start..end].iter().map(|&i| match (view, layout) {
                    (MusicView::Albums, layout) => {
                        let album = &snapshot.albums[i];
                        let item = match layout {
                            MusicLayout::Grid => album_tile(album),
                            MusicLayout::List => album_row(album),
                        };
                        clickable_album(item, i, album, player.clone())
                    }
                    (MusicView::Artists, layout) => {
                        let artist = &snapshot.artists[i];
                        let hidden = landing.as_deref() == Some(artist.key.as_str());
                        let picture = artist_picture(
                            artist,
                            match layout {
                                MusicLayout::Grid => TILE,
                                MusicLayout::List => LIST_ART,
                            },
                            hidden,
                            &art_bounds,
                        );
                        let item = match layout {
                            MusicLayout::Grid => {
                                tile(picture, artist.name.clone(), artist_detail(artist))
                            }
                            MusicLayout::List => row(
                                picture,
                                artist.name.clone(),
                                albums(artist.albums),
                                tracks(artist.tracks),
                            ),
                        };
                        clickable_artist(item, i, artist, player.clone())
                    }
                    // The Songs view is drawn by `song_list` instead.
                    (MusicView::Songs, _) => div().into_any_element(),
                });
                div()
                    .w_full()
                    .px(px(PAD))
                    .flex()
                    .gap(px(TILE_GAP))
                    .h(px(match layout {
                        MusicLayout::Grid => GRID_ROW_H,
                        MusicLayout::List => LIST_ROW_H,
                    }))
                    .children(row_items)
            })
            .collect()
    })
    .track_scroll(&list_scroll)
    .size_full()
    .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx)))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.stop_music_fling()),
    );
    div().size_full().child(list).child(bar).into_any_element()
}

pub(super) fn music_scrollbar(
    list: &UniformListScrollHandle,
    bar: Bar,
    cx: &mut Context<PlayerView>,
) -> Scrollbar {
    let player = cx.entity().downgrade();
    Scrollbar::new(list.0.borrow().base_handle.clone(), bar).on_grab(move |cx| {
        let _ = player.update(cx, |view, _| view.stop_music_fling());
    })
}

/// Records where it's drawn so the flight animation knows where to start.
pub(super) fn artist_picture(
    artist: &ArtistEntry,
    side: f32,
    hidden: bool,
    art_bounds: &ArtBounds,
) -> Div {
    let key = artist.key.clone();
    let art_bounds = art_bounds.clone();
    art(artist.picture.as_deref(), side, true, "icons/user.svg")
        .when(hidden, |d| d.opacity(0.))
        .child(probe(move |bounds| {
            art_bounds.borrow_mut().insert(key.clone(), bounds);
        }))
}

/// Adds the right-click menu for choosing a picture or reverting to the one found. `custom` says
/// whether the current picture was chosen by the user.
pub(super) fn with_art_menu<E: InteractiveElement + ParentElement + Styled>(
    el: E,
    owner: ArtOwner,
    custom: bool,
    player: WeakEntity<PlayerView>,
) -> E {
    let (key_owner, key_player) = (owner.clone(), player.clone());
    let el = el.on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
        let (owner, at) = (owner.clone(), ev.position);
        let _ = player.update(cx, |view, cx| view.open_art_menu(owner, custom, at, cx));
        cx.stop_propagation();
    });
    with_menu_key(el, move |at, _, cx| {
        let owner = key_owner.clone();
        let _ = key_player.update(cx, |view, cx| view.open_art_menu(owner, custom, at, cx));
    })
}

pub(super) fn clickable_artist(
    item: Div,
    index: usize,
    artist: &ArtistEntry,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let key = artist.key.clone();
    let picture = artist.picture.clone();
    let owner = ArtOwner::Artist(artist.key.clone());
    item.id(ElementId::NamedInteger("music-artist".into(), index as u64))
        .list_item(artist.name.clone())
        .map(|d| with_art_menu(d, owner, artist.custom_art, player.clone()))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let (key, picture) = (key.clone(), picture.clone());
            let _ = player.update(cx, |view, cx| view.open_artist(key, picture, cx));
        })
        .into_any_element()
}

/// `size` square, rounded for artists. Falls back to an icon when there's no image.
pub(in crate::ui) fn art(
    image: Option<&Path>,
    size: f32,
    round: bool,
    stand_in: &'static str,
) -> Div {
    let frame = div()
        .relative()
        .flex_none()
        .size(px(size))
        .overflow_hidden()
        .bg(colors().surface)
        .border_1()
        .border_color(colors().border)
        .map(|d| {
            if round {
                d.rounded_full()
            } else {
                d.rounded_md()
            }
        })
        .flex()
        .items_center()
        .justify_center();
    match image {
        Some(path) => frame.child(
            // Clipping is always rectangular, so the image has to round its own corners.
            cached_img(path.to_path_buf())
                .size_full()
                .object_fit(ObjectFit::Cover)
                .map(|i| {
                    if round {
                        i.rounded_full()
                    } else {
                        i.rounded_md()
                    }
                }),
        ),
        None => frame.child(
            svg()
                .path(stand_in)
                .size(px(size * 0.35))
                .text_color(colors().muted),
        ),
    }
}

pub(super) fn tile(image: impl IntoElement, title: String, detail: String) -> Div {
    div()
        .w(px(TILE))
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .child(image)
        .child(div().pt_1().truncate().child(title))
        .child(
            div()
                .truncate()
                .text_sm()
                .text_color(colors().muted)
                .child(detail),
        )
}

pub(super) fn row(image: impl IntoElement, title: String, detail: String, count: String) -> Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(colors().border)
        .child(image)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().truncate().child(title))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(detail),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_sm()
                .text_color(colors().muted)
                .child(count),
        )
}

pub(in crate::ui) fn tracks(n: usize) -> String {
    if n == 1 {
        t!("music.one_track").into_owned()
    } else {
        t!("music.tracks", count = n).into_owned()
    }
}

pub(super) fn albums(n: usize) -> String {
    if n == 1 {
        t!("music.one_album").into_owned()
    } else {
        t!("music.albums_count", count = n).into_owned()
    }
}

pub(super) fn album_detail(album: &AlbumEntry) -> String {
    match album.year {
        Some(year) => format!("{} · {year}", album.artist),
        None => album.artist.clone(),
    }
}

pub(super) fn album_tile(album: &AlbumEntry) -> Div {
    tile(
        art(album.cover.as_deref(), TILE, false, "icons/music.svg"),
        album.title.clone(),
        album_detail(album),
    )
}

pub(super) fn album_row(album: &AlbumEntry) -> Div {
    row(
        art(album.cover.as_deref(), LIST_ART, false, "icons/music.svg"),
        album.title.clone(),
        album_detail(album),
        tracks(album.tracks),
    )
}

/// Clicking opens the artist's page scrolled to this album.
pub(super) fn clickable_album(
    item: Div,
    index: usize,
    album: &AlbumEntry,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let (key, artist_key) = (album.key.clone(), album.artist_key.clone());
    let owner = ArtOwner::Album(album.key.clone());
    item.id(ElementId::NamedInteger("music-album".into(), index as u64))
        .list_item(format!("{}, {}", album.title, album.artist))
        .map(|d| with_art_menu(d, owner, album.custom_art, player.clone()))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let (key, artist_key) = (key.clone(), artist_key.clone());
            let _ = player.update(cx, |view, cx| view.open_album(key, artist_key, cx));
        })
        .into_any_element()
}

pub(super) fn artist_detail(artist: &ArtistEntry) -> String {
    if artist.albums > 0 {
        albums(artist.albums)
    } else {
        tracks(artist.tracks)
    }
}
