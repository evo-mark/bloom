//! An artist's page: their stats, then a section for each album with its tracks.

use super::*;

/// Picture and name first, then a section per album (oldest first) with its tracks.
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn artist_page(
    artist: &ArtistEntry,
    snapshot: &Snapshot,
    nav: &MusicNav,
    playing: Option<&Path>,
    menu_for: Option<&Path>,
    selected: &Selected,
    stats: &PlayStats,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let their_albums = artist_albums(snapshot, &artist.key);
    let arriving = matches!(nav.flying(), Some((_, true)));
    let hero_bounds = nav.hero_bounds.clone();
    let hero = art(artist.picture.as_deref(), HERO, true, "icons/user.svg")
        .map(|d| {
            let owner = ArtOwner::Artist(artist.key.clone());
            with_art_menu(d, owner, artist.custom_art, cx.entity().downgrade())
        })
        .when(arriving, |d| d.opacity(0.))
        .child(probe(move |bounds| hero_bounds.set(Some(bounds))));
    let summary = [albums(artist.albums), tracks(artist.tracks)].join(" · ");
    let plays = artist_stats(artist, &their_albums, stats, cx).with_animation(
        ElementId::Name(format!("artist-stats-{}", artist.key).into()),
        Animation::new(FLIGHT),
        |d, t| d.opacity(t),
    );
    // Centre the picture and the stats box on each other, with the name along the bottom.
    let header = div()
        .flex()
        .items_center()
        .gap_6()
        .child(hero)
        .child(
            div()
                .self_end()
                .flex()
                .flex_col()
                .flex_1()
                .gap_1()
                .pb_2()
                .min_w(px(0.))
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("music.artist").to_uppercase()),
                )
                .child(div().text_3xl().line_clamp(2).child(artist.name.clone()))
                .child(div().text_color(colors().muted).child(summary)),
        )
        .child(plays);
    // Item 0 is the header, so album sections start at index 1.
    if let Some(album) = nav.scroll_to_album.borrow_mut().take()
        && let Some(i) = their_albums.iter().position(|a| a.key == album)
    {
        nav.page_scroll.scroll_to_top_of_item(1 + i);
    }
    let on_scroll = cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx));
    let on_press = cx.listener(|view, _, _, _| view.stop_music_fling());
    let select_all = select_all_keys(cx);
    // Fade in everything except the picture while it flies.
    let sections = their_albums.into_iter().map(|album| {
        div()
            .flex_none()
            .child(album_section(album, playing, menu_for, selected, cx))
            .with_animation(
                ElementId::Name(format!("artist-album-{}", album.key).into()),
                Animation::new(FLIGHT),
                |d, t| d.opacity(t),
            )
    });
    // The header and each album are separate scroll items, which is what lets the page jump to an
    // album.
    div()
        .id("artist-page")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&nav.page_scroll)
        .on_scroll(on_scroll)
        .on_mouse_down(MouseButton::Left, on_press)
        .on_key_down(select_all)
        .bg(colors().background)
        .flex()
        .flex_col()
        .gap_10()
        .px(px(PAD))
        .pt_6()
        .pb_12()
        .child(header.flex_none())
        .children(sections)
        .child({
            let player = cx.entity().downgrade();
            Scrollbar::new(nav.page_scroll.clone(), nav.page_bar.clone()).on_grab(move |cx| {
                let _ = player.update(cx, |view, _| view.stop_music_fling());
            })
        })
        .into_any_element()
}

/// Shows total plays, their rank among artists, their most played song (clickable) and when they
/// were first and last played.
pub(super) fn artist_stats(
    artist: &ArtistEntry,
    their_albums: &[&AlbumEntry],
    stats: &PlayStats,
    cx: &mut Context<PlayerView>,
) -> Div {
    let card = div()
        .flex_none()
        .w(px(STATS_W))
        .flex()
        .flex_col()
        .gap_2p5()
        .px_4()
        .py_3()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .bg(colors().surface);
    let label = |text: SharedString| {
        div()
            .text_xs()
            .text_color(colors().muted)
            .child(text.to_uppercase())
    };
    let figure = |value: String, name: SharedString| {
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(value),
            )
            .child(label(name))
    };
    let Some(total) = stats.artist(&artist.name) else {
        return card
            .child(figure("0".into(), t!("music.stats.plays").into()))
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("music.stats.none")),
            );
    };
    let mut figures = div().flex().gap_8().child(figure(
        total.count.to_string(),
        t!("music.stats.plays").into(),
    ));
    if let Some(rank) = stats.artist_rank(&artist.name) {
        figures = figures.child(figure(
            t!("music.stats.rank_value", rank = rank).into_owned(),
            t!("music.stats.rank").into(),
        ));
    }
    // Only songs still in the library count.
    let songs: Vec<_> = their_albums
        .iter()
        .flat_map(|album| album.track_list.iter().map(move |track| (*album, track)))
        .filter_map(|(album, track)| {
            let plays = stats.get(&album.artist, &album.title, &track.title)?;
            Some((plays, album, track))
        })
        .collect();
    // Only worth showing with more than one album. The album's songs' plays are added together;
    // ties go to the one played most recently.
    let top_album = (their_albums.len() > 1)
        .then(|| {
            let mut by_album: HashMap<&str, (u32, i64, &AlbumEntry)> = HashMap::new();
            for (plays, album, _) in &songs {
                let entry = by_album.entry(&album.key).or_insert((0, 0, album));
                entry.0 += plays.count;
                entry.1 = entry.1.max(plays.last_played);
            }
            by_album
                .into_values()
                .max_by_key(|(count, last, _)| (*count, *last))
        })
        .flatten()
        .map(|(count, _, album)| {
            favourite(
                t!("music.stats.top_album").into(),
                stat_row("artist-top-album", album.title.clone(), count),
            )
        });
    // Clicking it plays it.
    let top_song = songs
        .iter()
        .max_by_key(|(plays, ..)| (plays.count, plays.last_played))
        .map(|(plays, album, track)| {
            let choice = song_choice(album, track);
            let row = stat_row("artist-top-song", track.title.clone(), plays.count)
                .cursor_pointer()
                .hover(|s| s.text_color(colors().highlight))
                .on_click(cx.listener(move |view, _, _, cx| view.choose_song(choice.clone(), cx)));
            favourite(t!("music.stats.top_song").into(), row)
        });
    let when = |name: SharedString, at: i64| {
        div()
            .flex()
            .justify_between()
            .gap_3()
            .text_sm()
            .child(div().text_color(colors().muted).child(name))
            .child(div().truncate().child(played_at(at)))
    };
    card.child(figures)
        .child(div().h(px(1.)).bg(colors().border))
        .children(top_album)
        .children(top_song)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(when(t!("music.stats.first").into(), total.first_played))
                .child(when(t!("music.stats.last").into(), total.last_played)),
        )
}

pub(super) fn favourite(heading: SharedString, row: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(heading.to_uppercase()),
        )
        .child(row)
}

pub(super) fn stat_row(id: &'static str, name: String, plays: u32) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .child(div().flex_1().min_w(px(0.)).truncate().child(name))
        .child(
            div()
                .flex_none()
                .text_color(colors().muted)
                .child(play_count(plays)),
        )
}

pub(super) fn song_choice(album: &AlbumEntry, track: &TrackEntry) -> SongChoice {
    SongChoice {
        track: track.clone(),
        artist: album.artist.clone(),
        album: album.title.clone(),
        cover: album.cover.clone(),
        album_key: Some(album.key.clone()),
        from_album: false,
    }
}

pub(super) fn play_count(n: u32) -> String {
    if n == 1 {
        t!("music.stats.one_play").into_owned()
    } else {
        t!("music.stats.song_plays", count = n).into_owned()
    }
}

/// `secs` is Unix time, shown in local time: "Today, 14:32", "Yesterday, 09:05", "3 Mar, 21:10"
/// within this year, otherwise "3 Mar 2025, 21:10".
pub(in crate::ui) fn played_at(secs: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let Ok(at) = jiff::Timestamp::from_second(secs).map(|t| t.to_zoned_datetime(zone.clone()))
    else {
        return String::new();
    };
    let today = jiff::ZonedDateTime::now().with_time_zone(zone).date();
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    let date = at.date();
    if date == today {
        t!("music.stats.today", time = time).into_owned()
    } else if today.yesterday().is_ok_and(|y| y == date) {
        t!("music.stats.yesterday", time = time).into_owned()
    } else {
        let key = format!("music.month.{}", date.month());
        let month = t!(&key).into_owned();
        if date.year() == today.year() {
            t!(
                "music.stats.date",
                day = date.day(),
                month = month,
                time = time
            )
            .into_owned()
        } else {
            t!(
                "music.stats.date_year",
                day = date.day(),
                month = month,
                year = date.year(),
                time = time
            )
            .into_owned()
        }
    }
}

/// Oldest first, with undated albums at the end, matching the artist page.
pub(in crate::ui) fn artist_albums<'a>(
    snapshot: &'a Snapshot,
    artist: &str,
) -> Vec<&'a AlbumEntry> {
    let mut albums: Vec<&AlbumEntry> = snapshot
        .albums
        .iter()
        .filter(|a| a.artist_key == artist)
        .collect();
    albums.sort_by(|a, b| {
        (a.year.is_none(), a.year, &a.title_sort).cmp(&(b.year.is_none(), b.year, &b.title_sort))
    });
    albums
}

/// Cover on one side, tracks on the other.
pub(super) fn album_section(
    album: &AlbumEntry,
    playing: Option<&Path>,
    menu_for: Option<&Path>,
    selected: &Selected,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let total: u64 = album.track_list.iter().map(|t| t.duration_ms).sum();
    let mut detail = Vec::new();
    if let Some(year) = album.year {
        detail.push(year.to_string());
    }
    detail.push(tracks(album.tracks));
    if total > 0 {
        detail.push(duration(total));
    }
    let discs = album
        .track_list
        .iter()
        .filter_map(|t| t.disc)
        .collect::<std::collections::BTreeSet<_>>();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut disc = None;
    for track in &album.track_list {
        if discs.len() > 1 && track.disc != disc {
            disc = track.disc;
            rows.push(
                div()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .text_color(colors().muted)
                    .child(t!("music.disc", number = track.disc.unwrap_or(0)).to_uppercase())
                    .into_any_element(),
            );
        }
        let state = RowState {
            on: playing == Some(track.path.as_path()),
            menu_open: menu_for == Some(track.path.as_path()),
            selected: selected.contains(&track.path),
        };
        rows.push(track_row(album, track, state, cx));
    }
    div()
        .flex()
        .gap_6()
        .child(
            art(
                album.cover.as_deref(),
                SECTION_COVER,
                false,
                "icons/music.svg",
            )
            .map(|d| {
                let owner = ArtOwner::Album(album.key.clone());
                with_art_menu(d, owner, album.custom_art, cx.entity().downgrade())
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().text_xl().truncate().child(album.title.clone()))
                .child(
                    div()
                        .pb_3()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(detail.join(" · ")),
                )
                .children(rows),
        )
        .into_any_element()
}

/// Clicking works as in the Songs view. The row stays highlighted while its menu is open, and the
/// playing track shows a speaker instead of its number.
pub(super) fn track_row(
    album: &AlbumEntry,
    track: &TrackEntry,
    state: RowState,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let RowState {
        on,
        menu_open,
        selected,
    } = state;
    let number = div()
        .w(px(28.))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(colors().muted);
    let number = if on {
        number.child(
            svg()
                .path("icons/volume.svg")
                .size(px(14.))
                .text_color(colors().highlight),
        )
    } else {
        number.child(track.number.map(|n| n.to_string()).unwrap_or_default())
    };
    let choice = song_choice(album, track);
    let for_menu = choice.clone();
    div()
        .id(ElementId::Name(
            format!("track-{}", track.path.display()).into(),
        ))
        .list_item(track.title.clone())
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_sm()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(menu_open, |d| d.bg(colors().hover))
        .when(selected, |d| d.bg(colors().highlight_tint))
        .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
            view.click_song(choice.clone(), row_click(ev), cx)
        }))
        .on_mouse_down(MouseButton::Right, {
            let for_menu = for_menu.clone();
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                // Keep the video's menu from opening as well.
                cx.stop_propagation();
                view.open_song_menu(for_menu.clone(), ev.position, cx);
            })
        })
        .map(|d| {
            let player = cx.entity().downgrade();
            with_menu_key(d, move |at, _, cx| {
                let song = for_menu.clone();
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            })
        })
        .child(number)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .when(on, |d| d.text_color(colors().highlight))
                .child(track.title.clone()),
        )
        .when(track.duration_ms > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_color(colors().muted)
                    .child(duration(track.duration_ms)),
            )
        })
        .into_any_element()
}

/// Formats as `m:ss`, or `h:mm:ss` once it's an hour or more.
pub(in crate::ui) fn duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
