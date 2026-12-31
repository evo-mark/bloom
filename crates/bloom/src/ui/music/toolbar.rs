//! The bar above the library: search, view and layout switches, play buttons, sorting and indexing progress.

use super::*;

pub(super) const SEARCH_W: f32 = 240.;

/// Shows `placeholder` while empty.
pub(in crate::ui) fn search_field(
    which: SearchBox,
    placeholder: SharedString,
    text: &SharedString,
    focus: &FocusHandle,
    focused: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let (id, clear_id) = match which {
        SearchBox::Music => ("music-search", "music-search-clear"),
        SearchBox::Videos => ("videos-search", "videos-search-clear"),
    };
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let content = if text.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .when(focused, |d| d.child(caret()))
            .child(
                div()
                    .truncate()
                    .text_color(colors().muted)
                    .child(placeholder.clone()),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .overflow_hidden()
            .child(div().truncate().child(text.clone()))
            .when(focused, |d| d.child(caret().ml(px(1.))))
    };
    div()
        .id(id)
        .key_context("TextInput")
        .field_stop(focus, placeholder.clone())
        .role(gpui::Role::SearchInput)
        .w(px(SEARCH_W))
        .h(px(30.))
        .pl_2()
        .pr_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .text_sm()
        .on_click(cx.listener(move |view, _, window, cx| view.focus_search(which, window, cx)))
        .on_key_down(
            cx.listener(move |view, ev: &KeyDownEvent, _, cx| view.search_key(which, ev, cx)),
        )
        .child(
            svg()
                .flex_none()
                .path("icons/search.svg")
                .size(px(14.))
                .text_color(colors().muted),
        )
        .child(content)
        .when(!text.is_empty(), |d| {
            d.child(
                div()
                    .id(clear_id)
                    .flex_none()
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(colors().hover))
                    .tooltip(crate::ui::overlay::tooltip(SharedString::from(t!(
                        "music.clear_search"
                    ))))
                    .child(
                        svg()
                            .path("icons/x.svg")
                            .size(px(12.))
                            .text_color(colors().muted),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.clear_search(which, cx)
                    })),
            )
        })
}

pub(super) fn view_switch(current: MusicView, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let option = |view: MusicView, id: &'static str, label: SharedString| {
        let on = view == current;
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(colors().highlight_tint).text_color(colors().highlight)
                } else {
                    d.text_color(colors().muted)
                        .hover(|s| s.bg(colors().hover).text_color(colors().text))
                }
            })
            .child(label)
            .on_click(cx.listener(move |view_, _, _, cx| view_.set_music_view(view, cx)))
    };
    div()
        .flex()
        .gap_1()
        .p_0p5()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .child(option(
            MusicView::Artists,
            "music-artists",
            t!("music.artists").into(),
        ))
        .child(option(
            MusicView::Albums,
            "music-albums",
            t!("music.albums").into(),
        ))
        .child(option(
            MusicView::Songs,
            "music-songs",
            t!("music.songs").into(),
        ))
}

/// Act on the songs currently shown.
pub(super) fn play_buttons(cx: &mut Context<PlayerView>) -> impl IntoElement {
    let button = |id: &'static str, icon: &'static str, label: SharedString, tip: SharedString| {
        div()
            .id(id)
            .h(px(30.))
            .px_3()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .border_1()
            .border_color(colors().border)
            .text_sm()
            .cursor_pointer()
            .hover(|s| s.bg(colors().hover))
            .tooltip(crate::ui::overlay::tooltip(tip))
            .child(svg().path(icon).size(px(14.)).text_color(colors().text))
            .child(label)
    };
    div()
        .flex()
        .gap_1()
        .child(
            button(
                "music-play-all",
                "icons/play.svg",
                t!("music.play_all").into(),
                t!("music.play_all_tip").into(),
            )
            .on_click(cx.listener(|view, _, _, cx| view.play_shown_songs(false, cx))),
        )
        .child(
            button(
                "music-shuffle",
                "icons/shuffle.svg",
                t!("music.shuffle").into(),
                t!("music.shuffle_tip").into(),
            )
            .on_click(cx.listener(|view, _, _, cx| view.play_shown_songs(true, cx))),
        )
}

/// A spinning icon with a short status word.
pub(super) fn activity(status: Status) -> impl IntoElement {
    let label = if let Some((done, total)) = status.reading {
        Some(t!("music.reading", done = done, total = total))
    } else if status.listing {
        Some(t!("music.listing"))
    } else {
        status
            .art
            .map(|(done, total)| t!("music.finding_art", done = done, total = total))
            .or_else(|| {
                status
                    .downloading
                    .map(|(done, total)| t!("music.downloading_art", done = done, total = total))
            })
    };
    div().when_some(label, |d, label| {
        d.flex()
            .items_center()
            .gap_1p5()
            .text_sm()
            .text_color(colors().muted)
            .child(
                svg()
                    .path("icons/loader.svg")
                    .size(px(14.))
                    .text_color(colors().highlight)
                    .with_animation(
                        "music-activity",
                        Animation::new(std::time::Duration::from_millis(900)).repeat(),
                        |icon, t| icon.with_transformation(Transformation::rotate(gpui::turns(t))),
                    ),
            )
            .child(label)
    })
}

/// Shows how far indexing has got, or a sweeping band when the total isn't known yet.
pub(super) fn progress_bar(status: Status) -> impl IntoElement {
    let track = div()
        .flex_none()
        .h(px(2.))
        .mx(px(PAD))
        .rounded_full()
        .overflow_hidden();
    if !status.busy() {
        return track.into_any_element();
    }
    let track = track.relative().bg(colors().border);
    match status.progress() {
        Some(done) => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(gpui::relative(done.clamp(0.0, 1.0)))
                    .bg(colors().highlight),
            )
            .into_any_element(),
        None => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(gpui::relative(0.25))
                    .bg(colors().highlight)
                    .with_animation(
                        "music-progress-sweep",
                        Animation::new(std::time::Duration::from_millis(1200)).repeat(),
                        |bar, t| bar.left(gpui::relative(-0.25 + 1.25 * t)),
                    ),
            )
            .into_any_element(),
    }
}

pub(super) fn sort_select(
    config: &MusicConfig,
    open: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    match config.view {
        MusicView::Albums => select_sized(
            MUSIC_SORT,
            SORT_W,
            &AlbumSort::ALL.map(|s| (album_sort_label(s), s)),
            config.album_sort,
            open,
            |view, sort, cx| view.set_album_sort(sort, cx),
            cx,
        ),
        MusicView::Artists => select_sized(
            MUSIC_SORT,
            SORT_W,
            &ArtistSort::ALL.map(|s| (artist_sort_label(s), s)),
            config.artist_sort,
            open,
            |view, sort, cx| view.set_artist_sort(sort, cx),
            cx,
        ),
        MusicView::Songs => select_sized(
            MUSIC_SORT,
            SORT_W,
            &SongSort::ALL.map(|s| (song_sort_label(s), s)),
            config.song_sort,
            open,
            |view, sort, cx| view.set_song_sort(sort, cx),
            cx,
        ),
    }
}

pub(super) fn song_sort_label(sort: SongSort) -> SharedString {
    match sort {
        SongSort::AToZ => t!("music.sort.a_z"),
        SongSort::ZToA => t!("music.sort.z_a"),
        SongSort::Artist => t!("music.sort.artist"),
        SongSort::Album => t!("music.sort.album"),
        SongSort::RecentlyAdded => t!("music.sort.recently_added"),
        SongSort::MostPlayed => t!("music.sort.most_played"),
        SongSort::RecentlyPlayed => t!("music.sort.recently_played"),
    }
    .into()
}

pub(super) fn album_sort_label(sort: AlbumSort) -> SharedString {
    match sort {
        AlbumSort::AToZ => t!("music.sort.a_z"),
        AlbumSort::ZToA => t!("music.sort.z_a"),
        AlbumSort::Artist => t!("music.sort.artist"),
        AlbumSort::RecentlyAdded => t!("music.sort.recently_added"),
        AlbumSort::Year => t!("music.sort.year"),
        AlbumSort::MostPlayed => t!("music.sort.most_played"),
    }
    .into()
}

pub(super) fn artist_sort_label(sort: ArtistSort) -> SharedString {
    match sort {
        ArtistSort::AToZ => t!("music.sort.a_z"),
        ArtistSort::ZToA => t!("music.sort.z_a"),
        ArtistSort::RecentlyAdded => t!("music.sort.recently_added"),
        ArtistSort::MostAlbums => t!("music.sort.most_albums"),
        ArtistSort::MostPlayed => t!("music.sort.most_played"),
    }
    .into()
}

/// `id` keeps this pair separate from other toggles on the same page.
pub(in crate::ui) fn layout_toggle(
    id: &'static str,
    current: MusicLayout,
    on_change: fn(&mut PlayerView, MusicLayout, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let button = |layout: MusicLayout, n: usize, icon: &'static str, tip: SharedString| {
        let on = layout == current;
        div()
            .id((id, n))
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(colors().highlight_tint)
                } else {
                    d.hover(|s| s.bg(colors().hover))
                }
            })
            .child(svg().path(icon).size(px(16.)).text_color(if on {
                colors().highlight
            } else {
                colors().muted
            }))
            .tooltip(crate::ui::overlay::tooltip(tip))
            .on_click(cx.listener(move |view, _, _, cx| on_change(view, layout, cx)))
    };
    div()
        .flex()
        .gap_0p5()
        .child(button(
            MusicLayout::Grid,
            0,
            "icons/layout-grid.svg",
            t!("music.grid").into(),
        ))
        .child(button(
            MusicLayout::List,
            1,
            "icons/list.svg",
            t!("music.list").into(),
        ))
}
