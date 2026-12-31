//! The Videos page (sidebar): the films and TV in the video folders, on
//! two tabs. Films show as posters or a list (remembered); TV as its
//! shows, each opening to its seasons and episodes.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use bloom_engine::PlaybackPosition;
use gpui::{
    AnyElement, App, Context, MouseButton, MouseDownEvent, ObjectFit, ScrollEvent, SharedString,
    UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px, relative, svg, uniform_list,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, with_menu_key};
use super::image_cache::cached_img;
use super::music::{Search, SearchBox, layout_toggle, search_field};
use super::overlay::text_button;
use super::rating::{RatingInput, spoken};
use super::scrollbar::{Bar, Scrollbar};
use super::settings::select_sized;
use super::theme::colors;
use super::video_card;
use super::video_details::Target;
use crate::config::{MusicLayout, VideoSort};
use crate::videos::ratings::{MAX_STARS, Rated, Ratings};
use crate::videos::{Episode, Film, Library, Show};

/// Identifies the sort select's option list.
pub(super) const VIDEOS_SORT: &str = "videos-sort";
/// Identifies the genre select's option list.
pub(super) const VIDEOS_GENRE: &str = "videos-genre";
const GENRE_W: f32 = 180.;
const SORT_W: f32 = 190.;

/// Space either side of the content.
const PAD: f32 = 24.;
const POSTER_W: f32 = 150.;
const POSTER_H: f32 = POSTER_W * 1.5;
const TILE_GAP: f32 = 24.;
/// A grid row: poster, two lines of text, gap.
const GRID_ROW_H: f32 = POSTER_H + 72.;
const LIST_POSTER_H: f32 = 60.;
/// A list row: its picture and padding.
const LIST_ROW_H: f32 = LIST_POSTER_H + 16.;
const HERO_W: f32 = 160.;
const STILL_W: f32 = 176.;
/// Where credit for the information goes.
const TVDB_URL: &str = "https://thetvdb.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum VideosTab {
    #[default]
    Films,
    Tv,
}

/// How far into a video playback got, from the history.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Progress {
    /// Where to carry on from, if it wasn't finished.
    pub resume: Option<PlaybackPosition>,
    /// How far through (0..=1), if known.
    pub fraction: Option<f32>,
}

/// Everything the page shows, gathered by the player.
pub(super) struct VideosModel {
    pub library: Arc<Library>,
    pub tab: VideosTab,
    pub layout: MusicLayout,
    /// The show open, if one is (an index into `library.shows`).
    pub show: Option<usize>,
    /// Its season showing.
    pub season: Option<u32>,
    /// Still looking through the folders (or at TheTVDB).
    pub scanning: bool,
    pub no_folders: bool,
    pub progress: HashMap<PathBuf, Progress>,
    /// Frames from played files with no picture of their own
    /// ([`crate::video_frames`]).
    pub frames: HashMap<PathBuf, PathBuf>,
    /// Your star ratings.
    pub ratings: Arc<Ratings>,
    /// The tab's films or shows to show, in order (indexes into
    /// `library.films` or `library.shows`).
    pub order: Vec<usize>,
    /// Shows found by an episode's title (by index into `library.shows`).
    pub hits: HashMap<usize, EpisodeHit>,
    /// The tab's order.
    pub sort: VideoSort,
    pub sort_open: bool,
    /// The genres of the tab's films or shows (A to Z), and the one shown
    /// (`None`: all).
    pub genres: Vec<String>,
    pub genre: Option<String>,
    pub genre_open: bool,
    pub search: SharedString,
    pub search_focus: gpui::FocusHandle,
    pub search_focused: bool,
    pub search_field: super::text_field::TextField,
    pub scroll: UniformListScrollHandle,
    pub bar: Bar,
    /// The page's width (for how many posters fit across).
    pub width: f32,
    /// A show's page.
    pub show_scroll: gpui::ScrollHandle,
    pub show_bar: Bar,
}

/// When each video was last watched (seconds since 1970), by path.
pub(super) type Watched = HashMap<PathBuf, u64>;

/// The films matching `search`, in `sort` order (indexes into `films`,
/// which come A to Z).
pub(super) fn film_order(
    films: &[Film],
    sort: VideoSort,
    search: &Search,
    watched: &Watched,
    ratings: &Ratings,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..films.len())
        .filter(|&i| search.matches(&films[i].title))
        .collect();
    let last_watched = |f: &Film| watched.get(&f.path).copied();
    match sort {
        VideoSort::AToZ => {}
        VideoSort::ZToA => order.reverse(),
        // Stable: equals stay A to Z.
        VideoSort::RecentlyAdded => order.sort_by_key(|&i| std::cmp::Reverse(films[i].added)),
        VideoSort::Year => order.sort_by_key(|&i| std::cmp::Reverse(films[i].year)),
        // Those without a year last.
        VideoSort::OldestFirst => {
            order.sort_by_key(|&i| (films[i].year.is_none(), films[i].year));
        }
        VideoSort::RecentlyWatched => {
            order.sort_by_key(|&i| std::cmp::Reverse(last_watched(&films[i])))
        }
        // Unrated last.
        VideoSort::Rating => {
            order.sort_by_key(|&i| std::cmp::Reverse(ratings.file(&films[i].path)))
        }
    }
    order
}

/// An episode whose title matched the search, for a show whose name
/// didn't.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct EpisodeHit {
    pub season: u32,
    /// "S2 E3 · Title", and how many more matched.
    pub label: String,
}

/// The first of `show`'s episodes whose title matches `search`, if its
/// name doesn't.
fn episode_hit(show: &Show, search: &Search) -> Option<EpisodeHit> {
    if search.is_empty() || search.matches(&show.name) {
        return None;
    }
    let mut hits = show.seasons.iter().flat_map(|season| {
        season
            .episodes
            .iter()
            .filter(|e| e.title.as_deref().is_some_and(|t| search.matches(t)))
            .map(move |e| (season.number, e))
    });
    let (season, first) = hits.next()?;
    let more = hits.count();
    let mut label = match (season, first.number) {
        (0, Some(n)) => t!("videos.special_n", n = n).into_owned(),
        (s, Some(n)) => t!("videos.episode_code", season = s, n = n).into_owned(),
        _ => String::new(),
    };
    if let Some(title) = &first.title {
        if !label.is_empty() {
            label.push_str(" · ");
        }
        label.push_str(title);
    }
    if more > 0 {
        label = t!("videos.and_more", what = label, n = more).into_owned();
    }
    Some(EpisodeHit { season, label })
}

/// The shows matching `search` by name, or by an episode's title (with
/// that episode, by the show's index), in `sort` order (indexes into
/// `shows`, which come A to Z). A show was last watched when any episode
/// was.
pub(super) fn show_order(
    shows: &[Show],
    sort: VideoSort,
    search: &Search,
    watched: &Watched,
    ratings: &Ratings,
) -> (Vec<usize>, HashMap<usize, EpisodeHit>) {
    let hits: HashMap<usize, EpisodeHit> = (0..shows.len())
        .filter_map(|i| Some((i, episode_hit(&shows[i], search)?)))
        .collect();
    let mut order: Vec<usize> = (0..shows.len())
        .filter(|&i| search.matches(&shows[i].name) || hits.contains_key(&i))
        .collect();
    let last_watched = |s: &Show| {
        s.seasons
            .iter()
            .flat_map(|season| &season.episodes)
            .filter_map(|e| watched.get(&e.path).copied())
            .max()
    };
    match sort {
        VideoSort::AToZ => {}
        VideoSort::ZToA => order.reverse(),
        VideoSort::RecentlyAdded => order.sort_by_key(|&i| std::cmp::Reverse(shows[i].added)),
        VideoSort::Year => order.sort_by_key(|&i| std::cmp::Reverse(shows[i].year)),
        VideoSort::OldestFirst => {
            order.sort_by_key(|&i| (shows[i].year.is_none(), shows[i].year));
        }
        VideoSort::RecentlyWatched => {
            order.sort_by_cached_key(|&i| std::cmp::Reverse(last_watched(&shows[i])))
        }
        VideoSort::Rating => {
            order.sort_by_key(|&i| std::cmp::Reverse(ratings.show(&shows[i].override_key)))
        }
    }
    (order, hits)
}

/// "All genres", then each genre the tab's films or shows have.
fn genre_select(model: &VideosModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let all: SharedString = t!("videos.all_genres").into();
    let options: Vec<(SharedString, usize)> = std::iter::once((all, 0))
        .chain(
            model
                .genres
                .iter()
                .enumerate()
                .map(|(i, g)| (SharedString::from(g.clone()), i + 1)),
        )
        .collect();
    let current = model
        .genre
        .as_ref()
        .and_then(|g| model.genres.iter().position(|x| x == g))
        .map_or(0, |i| i + 1);
    let (tab, genres) = (model.tab, model.genres.clone());
    select_sized(
        VIDEOS_GENRE,
        GENRE_W,
        &options,
        current,
        model.genre_open,
        move |view, picked: usize, cx| {
            let genre = picked.checked_sub(1).and_then(|i| genres.get(i).cloned());
            view.set_videos_genre(tab, genre, cx)
        },
        cx,
    )
}

/// `genres` as a line: "Drama · Science Fiction".
fn genre_line(genres: &[String]) -> String {
    genres.join(" · ")
}

/// The genres of `items`, A to Z, without repeats.
pub(super) fn all_genres<'a>(items: impl Iterator<Item = &'a [String]>) -> Vec<String> {
    let mut genres: Vec<String> = items.flatten().cloned().collect();
    genres.sort_by_key(|g| g.to_lowercase());
    genres.dedup();
    genres
}

fn sort_label(sort: VideoSort) -> SharedString {
    match sort {
        VideoSort::AToZ => t!("music.sort.a_z"),
        VideoSort::ZToA => t!("music.sort.z_a"),
        VideoSort::RecentlyAdded => t!("music.sort.recently_added"),
        VideoSort::Year => t!("videos.sort.newest"),
        VideoSort::OldestFirst => t!("videos.sort.oldest"),
        VideoSort::RecentlyWatched => t!("videos.sort.recently_watched"),
        VideoSort::Rating => t!("videos.sort.rating"),
    }
    .into()
}

pub(super) fn page(model: VideosModel, cx: &mut Context<PlayerView>) -> AnyElement {
    if let Some(show) = model.show.and_then(|i| model.library.shows.get(i)) {
        return show_page(show, &model, cx);
    }
    let count = match model.tab {
        VideosTab::Films => model.library.films.len(),
        VideosTab::Tv => model.library.shows.len(),
    };
    let placeholder = match model.tab {
        VideosTab::Films => t!("videos.search_films"),
        VideosTab::Tv => t!("videos.search_shows"),
    };
    let tab = model.tab;
    let sort = select_sized(
        VIDEOS_SORT,
        SORT_W,
        &VideoSort::ALL.map(|s| (sort_label(s), s)),
        model.sort,
        model.sort_open,
        move |view, sort, cx| view.set_videos_sort(tab, sort, cx),
        cx,
    );
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px(px(PAD))
        .pt_4()
        .pb_3()
        .child(tabs(&model, cx))
        .when(count > 0, |d| {
            d.child(search_field(
                SearchBox::Videos,
                placeholder.into(),
                &model.search,
                &model.search_field,
                &model.search_focus,
                model.search_focused,
                cx,
            ))
        })
        .child(div().flex_1())
        .when(model.scanning, |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("videos.looking")),
            )
        })
        .when(!model.genres.is_empty(), |d| {
            d.child(genre_select(&model, cx))
        })
        .when(count > 0, |d| d.child(sort))
        .child(layout_toggle(
            "videos",
            model.layout,
            |view, layout, cx| view.set_videos_layout(layout, cx),
            cx,
        ));

    let body = if model.no_folders {
        empty(
            t!("videos.no_folders"),
            Some(t!("videos.choose_folders")),
            cx,
        )
    } else if count == 0 {
        let message = if model.scanning {
            t!("videos.looking")
        } else {
            match model.tab {
                VideosTab::Films => t!("videos.no_films"),
                VideosTab::Tv => t!("videos.no_shows"),
            }
        };
        empty(message, None, cx)
    } else if model.order.is_empty() {
        let search = model.search.to_string();
        let message = match model.tab {
            VideosTab::Films => t!("videos.no_matching_films", search = search),
            VideosTab::Tv => t!("videos.no_matching_shows", search = search),
        };
        empty(message, None, cx)
    } else {
        items(model, cx)
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(colors().background)
        .child(header)
        .child(div().flex_1().min_h(px(0.)).child(body))
        .into_any_element()
}

/// Number of poster columns that fit in `width`.
fn columns(width: f32) -> usize {
    (((width - 2. * PAD + TILE_GAP) / (POSTER_W + TILE_GAP)).floor() as usize).max(1)
}

/// The tab's films or shows, as a grid or a list: only the rows on screen
/// are made, so a big library scrolls smoothly.
fn items(model: VideosModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let player = cx.entity().downgrade();
    let VideosModel {
        library,
        tab,
        layout,
        progress,
        frames,
        ratings,
        order,
        hits,
        scroll,
        bar,
        width,
        ..
    } = model;
    let per_row = match layout {
        MusicLayout::Grid => columns(width),
        MusicLayout::List => 1,
    };
    let lines = order.len().div_ceil(per_row);
    // TheTVDB's credit, after them all.
    let credit_line = library.from_tvdb.then_some(lines);
    let (progress, frames, hits) = (Rc::new(progress), Rc::new(frames), Rc::new(hits));
    let bar = videos_scrollbar(scroll.0.borrow().base_handle.clone(), bar, cx);
    let list = uniform_list(
        "videos-items",
        lines + usize::from(credit_line.is_some()),
        move |range: Range<usize>, _, _| {
            range
                .map(|line| {
                    let row = div()
                        .w_full()
                        .px(px(PAD))
                        .flex()
                        .items_start()
                        .gap(px(TILE_GAP))
                        .h(px(match layout {
                            MusicLayout::Grid => GRID_ROW_H,
                            MusicLayout::List => LIST_ROW_H,
                        }));
                    if Some(line) == credit_line {
                        return row.justify_center().child(credit());
                    }
                    let start = line * per_row;
                    let end = (start + per_row).min(order.len());
                    let row_items = order[start..end].iter().filter_map(|&i| match tab {
                        VideosTab::Films => {
                            let film = library.films.get(i)?;
                            let progress = progress.get(&film.path).copied().unwrap_or_default();
                            let frame = frames.get(&film.path).cloned();
                            let stars = ratings.file(&film.path);
                            Some(film_item(i, film, progress, frame, stars, layout, &player))
                        }
                        VideosTab::Tv => {
                            let show = library.shows.get(i)?;
                            let stars = ratings.show(&show.override_key);
                            Some(show_item(i, show, hits.get(&i), stars, layout, &player))
                        }
                    });
                    row.children(row_items)
                })
                .collect()
        },
    )
    .track_scroll(&scroll)
    .size_full()
    .pb_6()
    .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.videos_scrolled(ev, cx)))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.stop_videos_fling()),
    );
    div().size_full().child(list).child(bar).into_any_element()
}

/// The scrollbar for the Videos page's grid or list, or a show's page.
fn videos_scrollbar(
    handle: gpui::ScrollHandle,
    bar: Bar,
    cx: &mut Context<PlayerView>,
) -> Scrollbar {
    let player = cx.entity().downgrade();
    Scrollbar::new(handle, bar).on_grab(move |cx| {
        let _ = player.update(cx, |view, _| view.stop_videos_fling());
    })
}

/// A handler (for an item drawn in a virtual list, outside the player's
/// own drawing) that calls `f` on the player.
fn on_player<E: 'static>(
    player: &WeakEntity<PlayerView>,
    f: impl Fn(&mut PlayerView, &E, &mut Context<PlayerView>) + 'static,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let player = player.clone();
    move |ev, _, cx| {
        let _ = player.update(cx, |view, cx| f(view, ev, cx));
    }
}

/// Films and TV, with how many of each.
fn tabs(model: &VideosModel, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let option = |tab: VideosTab, label: SharedString| {
        let on = tab == model.tab;
        div()
            .id(match tab {
                VideosTab::Films => "videos-tab-films",
                VideosTab::Tv => "videos-tab-tv",
            })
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
            .on_click(cx.listener(move |view, _, _, cx| view.set_videos_tab(tab, cx)))
    };
    div()
        .flex()
        .gap_1()
        .p_0p5()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .child(option(VideosTab::Films, t!("videos.films").into()))
        .child(option(VideosTab::Tv, t!("videos.tv").into()))
}

/// A message in the middle, and maybe a button (to Settings → Library).
fn empty(
    message: std::borrow::Cow<'static, str>,
    button: Option<std::borrow::Cow<'static, str>>,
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
                .path("icons/film.svg")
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
        .children(button.map(|label| {
            text_button("videos-folders", label)
                .on_click(cx.listener(|view, _, _, cx| view.open_library_settings(cx)))
        }))
        .into_any_element()
}

/// "Information and pictures from TheTVDB", as TheTVDB asks.
fn credit() -> impl IntoElement {
    div().flex().justify_center().pb_6().child(
        div()
            .id("videos-credit")
            .text_xs()
            .text_color(colors().faint)
            .cursor_pointer()
            .hover(|s| s.text_color(colors().muted))
            .child(t!("videos.credit"))
            .on_click(|_, _, cx| cx.open_url(TVDB_URL)),
    )
}

/// A picture (poster or still) `w`×`h`, else an icon; how far playback
/// got along the bottom.
fn picture(
    image: Option<PathBuf>,
    w: f32,
    h: f32,
    icon: f32,
    fraction: Option<f32>,
) -> impl IntoElement {
    div()
        .flex_none()
        .relative()
        .w(px(w))
        .h(px(h))
        .rounded_md()
        .overflow_hidden()
        .bg(colors().surface)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match image {
            Some(path) => d.child(cached_img(path).size_full().object_fit(ObjectFit::Cover)),
            None => d.child(
                svg()
                    .path("icons/film.svg")
                    .size(px(icon))
                    .text_color(colors().muted),
            ),
        })
        .children(fraction.map(|p| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(3.))
                .bg(colors().seek_track)
                .child(
                    div()
                        .h_full()
                        .w(relative(p.clamp(0., 1.)))
                        .bg(colors().seek_fill),
                )
        }))
}

/// Small stars for `stars`, if it's rated, to show beside its details.
fn rating_badge(id: (&'static str, usize), stars: Option<u8>) -> Option<RatingInput> {
    stars.map(|stars| {
        RatingInput::new(id, stars, t!("rating.label"))
            .stars(MAX_STARS)
            .size(11.)
    })
}

/// What a tile or row is called to a screen reader: its title, and its
/// rating if it has one.
fn item_label(title: &str, stars: Option<u8>) -> String {
    match stars {
        Some(stars) => format!("{title}, {}", spoken(stars, MAX_STARS, false)),
        None => title.to_string(),
    }
}

/// A poster tile: the picture, a title and a detail line under it (with
/// its stars, if rated).
fn tile(
    id: (&'static str, usize),
    poster: impl IntoElement,
    title: String,
    detail: String,
    stars: Option<u8>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .list_item(item_label(&title, stars))
        .w(px(POSTER_W))
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(poster)
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .child(div().text_sm().truncate().child(title))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_xs()
                                .truncate()
                                .text_color(colors().muted)
                                .child(detail),
                        )
                        .children(rating_badge((id.0, id.1), stars)),
                ),
        )
}

/// A list row: the picture, two lines, and its stars (if rated) and a
/// count on the right.
fn row(
    id: (&'static str, usize),
    picture: impl IntoElement,
    title: String,
    detail: String,
    count: String,
    stars: Option<u8>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .list_item(item_label(&title, stars))
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .child(picture)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().text_sm().truncate().child(title))
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(colors().muted)
                        .child(detail),
                ),
        )
        .children(rating_badge((id.0, id.1), stars).map(|r| r.size(12.)))
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(colors().faint)
                .child(count),
        )
}

fn film_item(
    i: usize,
    film: &Film,
    progress: Progress,
    frame: Option<PathBuf>,
    stars: Option<u8>,
    layout: MusicLayout,
    player: &WeakEntity<PlayerView>,
) -> AnyElement {
    let year = film.year.map(|y| y.to_string()).unwrap_or_default();
    let path = film.path.clone();
    let resume = progress.resume;
    let open = on_player(player, move |view, _, cx| {
        view.play_video_file(path.clone(), resume, cx)
    });
    let name = match &film.edition {
        Some(edition) => format!("{} · {edition}", film.title),
        None => film.title.clone(),
    };
    // Its details, after resting on it a moment.
    let card = video_card::tooltip(player.clone(), Target::Film(film.path.clone()));
    let menu = {
        let (target, name) = (Target::Film(film.path.clone()), name.clone());
        on_player(player, move |view, ev: &MouseDownEvent, cx| {
            cx.stop_propagation();
            view.open_video_item_menu(target.clone(), name.clone(), ev.position, cx);
        })
    };
    let menu_key = {
        let (target, name) = (Target::Film(film.path.clone()), name.clone());
        item_menu_key(player, target, name)
    };
    let item = match layout {
        MusicLayout::Grid => tile(
            ("videos-film", i),
            picture(
                film.poster.clone().or_else(|| frame.clone()),
                POSTER_W,
                POSTER_H,
                40.,
                progress.fraction,
            ),
            film.title.clone(),
            match &film.edition {
                Some(edition) if year.is_empty() => edition.clone(),
                Some(edition) => format!("{year} · {edition}"),
                None => year,
            },
            stars,
        )
        .on_click(open)
        .tooltip(card)
        .tooltip_show_delay(video_card::DELAY)
        .into_any_element(),
        MusicLayout::List => {
            let overview = match (film.genres.is_empty(), &film.overview) {
                (true, overview) => overview.clone().unwrap_or_default(),
                (false, None) => genre_line(&film.genres),
                (false, Some(o)) => format!("{} — {o}", genre_line(&film.genres)),
            };
            row(
                ("videos-film", i),
                picture(
                    film.poster.clone().or(frame),
                    LIST_POSTER_H / 1.5,
                    LIST_POSTER_H,
                    16.,
                    progress.fraction,
                ),
                name,
                overview,
                year,
                stars,
            )
            .on_click(open)
            .tooltip(card)
            .tooltip_show_delay(video_card::DELAY)
            .into_any_element()
        }
    };
    let wrapper = div()
        .when(layout == MusicLayout::List, |d| d.flex_1().min_w(px(0.)))
        .on_mouse_down(MouseButton::Right, menu)
        .child(item);
    with_menu_key(wrapper, menu_key).into_any_element()
}

/// Shift+F10 or the Menu key on a film or show: its menu, at the point
/// given.
fn item_menu_key(
    player: &WeakEntity<PlayerView>,
    target: Target,
    name: String,
) -> impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static {
    let player = player.clone();
    move |at, _, cx| {
        let (target, name) = (target.clone(), name.clone());
        let _ = player.update(cx, |view, cx| {
            view.open_video_item_menu(target, name, at, cx)
        });
    }
}

/// "3 seasons", or "12 episodes" for a show with one season.
pub(super) fn show_detail(show: &Show) -> String {
    let seasons = show.seasons.iter().filter(|s| s.number > 0).count();
    if seasons > 1 {
        t!("videos.seasons", n = seasons).into_owned()
    } else {
        episodes(show.episode_count())
    }
}

fn episodes(n: usize) -> String {
    if n == 1 {
        t!("videos.one_episode").into_owned()
    } else {
        t!("videos.episodes", n = n).into_owned()
    }
}

fn show_item(
    i: usize,
    show: &Show,
    hit: Option<&EpisodeHit>,
    stars: Option<u8>,
    layout: MusicLayout,
    player: &WeakEntity<PlayerView>,
) -> AnyElement {
    let key = show.key.clone();
    // Found by an episode: open at its season.
    let season = hit.map(|h| h.season);
    let open = on_player(player, move |view, _, cx| {
        view.open_show_at(key.clone(), season, cx)
    });
    // The episode found, in place of the season count.
    let detail = hit.map_or_else(|| show_detail(show), |h| h.label.clone());
    let card = || video_card::tooltip(player.clone(), Target::Show(show.override_key.clone()));
    let menu = {
        let (target, name) = (Target::Show(show.override_key.clone()), show.name.clone());
        on_player(player, move |view, ev: &MouseDownEvent, cx| {
            cx.stop_propagation();
            view.open_video_item_menu(target.clone(), name.clone(), ev.position, cx);
        })
    };
    let menu_key = item_menu_key(
        player,
        Target::Show(show.override_key.clone()),
        show.name.clone(),
    );
    let item = match layout {
        MusicLayout::Grid => tile(
            ("videos-show", i),
            picture(show.poster.clone(), POSTER_W, POSTER_H, 40., None),
            show.name.clone(),
            detail.clone(),
            stars,
        )
        .on_click(open)
        .tooltip(card())
        .tooltip_show_delay(video_card::DELAY)
        .into_any_element(),
        MusicLayout::List => row(
            ("videos-show", i),
            picture(
                show.poster.clone(),
                LIST_POSTER_H / 1.5,
                LIST_POSTER_H,
                16.,
                None,
            ),
            show.name.clone(),
            match hit {
                Some(h) => h.label.clone(),
                None => show
                    .year
                    .map(|y| y.to_string())
                    .into_iter()
                    .chain((!show.genres.is_empty()).then(|| genre_line(&show.genres)))
                    .collect::<Vec<_>>()
                    .join(" · "),
            },
            show_detail(show),
            stars,
        )
        .on_click(open)
        .tooltip(card())
        .tooltip_show_delay(video_card::DELAY)
        .into_any_element(),
    };
    let wrapper = div()
        .when(layout == MusicLayout::List, |d| d.flex_1().min_w(px(0.)))
        .on_mouse_down(MouseButton::Right, menu)
        .child(item);
    with_menu_key(wrapper, menu_key).into_any_element()
}

fn season_name(number: u32) -> SharedString {
    if number == 0 {
        t!("videos.specials").into()
    } else {
        t!("videos.season_n", n = number).into()
    }
}

/// A show: its poster and description, its seasons, and the episodes of
/// the one chosen.
fn show_page(show: &Show, model: &VideosModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let season = model
        .season
        .and_then(|n| show.seasons.iter().find(|s| s.number == n))
        .or_else(|| show.seasons.first());
    let mut facts = Vec::new();
    if let Some(year) = show.year {
        facts.push(year.to_string());
    }
    facts.push(show_detail(show));
    let rate = {
        let player = cx.entity().downgrade();
        let rated = Rated::Show(show.override_key.clone());
        let stars = model.ratings.get(&rated).unwrap_or(0);
        RatingInput::new("videos-show-rating", stars, t!("rating.show"))
            .stars(MAX_STARS)
            .size(18.)
            .on_change(move |stars, _, cx| {
                let rated = rated.clone();
                let _ = player.update(cx, |view, cx| view.rate_video(rated, stars, cx));
            })
    };
    let hero =
        div()
            .flex()
            .gap_6()
            .child(picture(
                show.poster.clone(),
                HERO_W,
                HERO_W * 1.5,
                48.,
                None,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_3xl().line_clamp(2).child(show.name.clone()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors().muted)
                            .child(facts.join(" · ")),
                    )
                    .child(rate)
                    .when(!show.genres.is_empty(), |d| {
                        d.child(div().flex().flex_wrap().gap_1p5().children(
                            show.genres.iter().map(|g| {
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(colors().border)
                                    .text_xs()
                                    .text_color(colors().muted)
                                    .child(g.clone())
                            }),
                        ))
                    })
                    .children(show.overview.clone().map(|o| {
                        div()
                            .mt_2()
                            .max_w(px(720.))
                            .text_sm()
                            .line_clamp(6)
                            .text_color(colors().text)
                            .child(o)
                    })),
            );

    let chips = (show.seasons.len() > 1).then(|| {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(show.seasons.iter().map(|s| {
                let number = s.number;
                let on = season.is_some_and(|c| c.number == number);
                div()
                    .id(("videos-season", number as usize))
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .cursor_pointer()
                    .map(|d| {
                        if on {
                            d.bg(colors().highlight_tint)
                                .border_color(colors().highlight_tint)
                                .text_color(colors().highlight)
                        } else {
                            d.border_color(colors().border)
                                .text_color(colors().muted)
                                .hover(|s| s.bg(colors().hover).text_color(colors().text))
                        }
                    })
                    .child(season_name(number))
                    .on_click(cx.listener(move |view, _, _, cx| view.set_season(number, cx)))
            }))
    });

    let list = season.map(|s| {
        div().flex().flex_col().gap_1().children(
            s.episodes
                .iter()
                .enumerate()
                .map(|(i, e)| episode_row(i, s.number, e, model, cx)),
        )
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(colors().background)
        .child(
            div()
                .id("videos-show")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&model.show_scroll)
                .on_scroll(
                    cx.listener(|view, ev: &ScrollEvent, _, cx| view.videos_scrolled(ev, cx)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, _, _| view.stop_videos_fling()),
                )
                .child(
                    div()
                        .px(px(PAD))
                        .pt_6()
                        .pb_6()
                        .flex()
                        .flex_col()
                        .gap_6()
                        .child(hero)
                        .children(chips)
                        .children(list),
                )
                .when(model.library.from_tvdb, |d| d.child(credit()))
                .child(videos_scrollbar(
                    model.show_scroll.clone(),
                    model.show_bar.clone(),
                    cx,
                )),
        )
        .into_any_element()
}

/// "E3", "E3–4", or nothing for an episode without a number.
fn episode_number(e: &Episode) -> Option<String> {
    let n = e.number?;
    Some(match e.last {
        Some(last) => format!("E{n}–{last}"),
        None => format!("E{n}"),
    })
}

fn episode_row(
    i: usize,
    season: u32,
    episode: &Episode,
    model: &VideosModel,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let progress = model
        .progress
        .get(&episode.path)
        .copied()
        .unwrap_or_default();
    let title = episode.title.clone().unwrap_or_else(|| {
        episode
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let heading = match episode_number(episode) {
        Some(n) => format!("{n} · {title}"),
        None => title,
    };
    let path = episode.path.clone();
    let resume = progress.resume;
    let id = season as usize * 10_000 + i;
    let stars = model.ratings.file(&episode.path);
    let aired = episode.aired.as_deref().map(aired);
    let facts = (aired.is_some() || stars.is_some()).then(|| {
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(colors().faint)
            .children(aired)
            .children(rating_badge(("videos-episode-rating", id), stars))
    });
    div()
        .id(("videos-episode", id))
        .list_item(item_label(&heading, stars))
        .flex()
        .gap_4()
        .p_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .child(picture(
            episode
                .still
                .clone()
                .or_else(|| model.frames.get(&episode.path).cloned()),
            STILL_W,
            STILL_W * 9. / 16.,
            24.,
            progress.fraction,
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(div().truncate().child(heading))
                .children(facts)
                .children(episode.overview.clone().map(|o| {
                    div()
                        .text_sm()
                        .line_clamp(3)
                        .text_color(colors().muted)
                        .child(o)
                })),
        )
        .on_click({
            let path = path.clone();
            cx.listener(move |view, _, _, cx| view.play_video_file(path.clone(), resume, cx))
        })
        .on_mouse_down(MouseButton::Right, {
            let path = path.clone();
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.open_episode_menu(path.clone(), ev.position, cx);
            })
        })
        .map(|d| {
            let player = cx.entity().downgrade();
            with_menu_key(d, move |at, _, cx| {
                let path = path.clone();
                let _ = player.update(cx, |view, cx| view.open_episode_menu(path, at, cx));
            })
        })
        .into_any_element()
}

/// `1997-03-31` as "31 March 1997".
fn aired(date: &str) -> String {
    date.parse::<jiff::civil::Date>()
        .map(|d| d.strftime("%-d %B %Y").to_string())
        .unwrap_or_else(|_| date.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(title: &str, year: u32, added: i64) -> Film {
        Film {
            path: format!("/films/{title}.mkv").into(),
            title: title.into(),
            year: Some(year),
            overview: None,
            poster: None,
            genres: Vec::new(),
            added,
            edition: None,
        }
    }

    #[test]
    fn films_sort_and_filter() {
        // A to Z, as the library has them.
        let films = vec![
            film("Amélie", 2001, 30),
            film("Brazil", 1985, 10),
            film("Cunk on Life", 2024, 20),
        ];
        let watched: Watched = [(PathBuf::from("/films/Brazil.mkv"), 500)].into();
        let mut ratings = Ratings::default();
        ratings.set(&Rated::File("/films/Cunk on Life.mkv".into()), 5);
        ratings.set(&Rated::File("/films/Brazil.mkv".into()), 3);
        let titles = |sort, search: &str| -> Vec<&str> {
            film_order(&films, sort, &Search::new(search), &watched, &ratings)
                .into_iter()
                .map(|i| films[i].title.as_str())
                .collect()
        };
        assert_eq!(
            titles(VideoSort::AToZ, ""),
            ["Amélie", "Brazil", "Cunk on Life"]
        );
        assert_eq!(
            titles(VideoSort::ZToA, ""),
            ["Cunk on Life", "Brazil", "Amélie"]
        );
        assert_eq!(
            titles(VideoSort::RecentlyAdded, ""),
            ["Amélie", "Cunk on Life", "Brazil"]
        );
        assert_eq!(
            titles(VideoSort::Year, ""),
            ["Cunk on Life", "Amélie", "Brazil"]
        );
        assert_eq!(
            titles(VideoSort::OldestFirst, ""),
            ["Brazil", "Amélie", "Cunk on Life"]
        );
        assert_eq!(
            titles(VideoSort::RecentlyWatched, ""),
            ["Brazil", "Amélie", "Cunk on Life"],
            "never watched: A to Z after"
        );
        assert_eq!(
            titles(VideoSort::Rating, ""),
            ["Cunk on Life", "Brazil", "Amélie"],
            "unrated last"
        );
        assert_eq!(titles(VideoSort::AToZ, "AMELIE"), ["Amélie"]);
        assert_eq!(titles(VideoSort::AToZ, "cunk on"), ["Cunk on Life"]);
        assert!(titles(VideoSort::AToZ, "zzz").is_empty());
    }

    #[test]
    fn genres_are_listed_once_a_to_z() {
        let a = vec!["Drama".to_string(), "Science Fiction".to_string()];
        let b = vec!["Comedy".to_string(), "Drama".to_string()];
        assert_eq!(
            all_genres([a.as_slice(), b.as_slice(), &[]].into_iter()),
            ["Comedy", "Drama", "Science Fiction"]
        );
    }

    #[test]
    fn shows_were_watched_when_an_episode_was() {
        let show = |name: &str, episode: &str| Show {
            key: name.into(),
            override_key: name.into(),
            name: name.into(),
            year: None,
            overview: None,
            poster: None,
            genres: Vec::new(),
            added: 0,
            seasons: vec![crate::videos::Season {
                number: 1,
                episodes: vec![Episode {
                    path: episode.into(),
                    number: Some(1),
                    last: None,
                    title: None,
                    overview: None,
                    aired: None,
                    still: None,
                }],
            }],
        };
        let shows = vec![show("Andor", "/tv/a.mkv"), show("Blackadder", "/tv/b.mkv")];
        let watched: Watched = [(PathBuf::from("/tv/b.mkv"), 9)].into();
        let (order, _) = show_order(
            &shows,
            VideoSort::RecentlyWatched,
            &Search::new(""),
            &watched,
            &Ratings::default(),
        );
        assert_eq!(order, [1, 0]);
        let (order, hits) = show_order(
            &shows,
            VideoSort::AToZ,
            &Search::new("black"),
            &watched,
            &Ratings::default(),
        );
        assert_eq!(order, [1]);
        assert!(hits.is_empty(), "found by name: no episode shown");
    }

    #[test]
    fn shows_are_found_by_their_episodes() {
        let episode = |n: u32, title: &str| Episode {
            path: format!("/tv/{title}.mkv").into(),
            number: Some(n),
            last: None,
            title: Some(title.into()),
            overview: None,
            aired: None,
            still: None,
        };
        let shows = vec![Show {
            key: "andor".into(),
            override_key: "andor".into(),
            name: "Andor".into(),
            year: None,
            overview: None,
            poster: None,
            genres: Vec::new(),
            added: 0,
            seasons: vec![
                crate::videos::Season {
                    number: 1,
                    episodes: vec![episode(1, "Kassa"), episode(2, "That Would Be Me")],
                },
                crate::videos::Season {
                    number: 2,
                    episodes: vec![episode(3, "Harvest"), episode(4, "Messenger")],
                },
            ],
        }];
        let none = Watched::new();
        let (order, hits) = show_order(
            &shows,
            VideoSort::AToZ,
            &Search::new("harvest"),
            &none,
            &Ratings::default(),
        );
        assert_eq!(order, [0]);
        assert_eq!(
            hits.get(&0),
            Some(&EpisodeHit {
                season: 2,
                label: "S2 E3 · Harvest".into()
            })
        );
        let (_, hits) = show_order(
            &shows,
            VideoSort::AToZ,
            &Search::new("an"),
            &none,
            &Ratings::default(),
        );
        assert_eq!(
            hits.get(&0).map(|h| h.label.as_str()),
            None,
            "“an” is in the name"
        );
        let (_, hits) = show_order(
            &shows,
            VideoSort::AToZ,
            &Search::new("ss"),
            &none,
            &Ratings::default(),
        );
        assert_eq!(
            hits.get(&0).map(|h| h.label.as_str()),
            Some("S1 E1 · Kassa, and 1 more"),
            "Kassa and Messenger"
        );
        let (order, _) = show_order(
            &shows,
            VideoSort::AToZ,
            &Search::new("zzz"),
            &none,
            &Ratings::default(),
        );
        assert!(order.is_empty());
    }

    #[test]
    fn aired_dates_read_naturally() {
        assert_eq!(aired("1997-03-31"), "31 March 1997");
        assert_eq!(aired("soon"), "soon");
    }
}
