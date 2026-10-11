//! The Videos page (sidebar): the films and TV in the video folders, on
//! two tabs. Films show as posters or a list (remembered); TV as its
//! shows, each opening to its seasons and episodes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use bloom_engine::PlaybackPosition;
use gpui::{AnyElement, Context, ObjectFit, SharedString, div, img, prelude::*, px, relative, svg};
use rust_i18n::t;

use super::PlayerView;
use super::music::layout_toggle;
use super::overlay::text_button;
use super::theme::colors;
use crate::config::MusicLayout;
use crate::videos::{Episode, Film, Library, Show};

/// Space either side of the content.
const PAD: f32 = 24.;
const POSTER_W: f32 = 150.;
const POSTER_H: f32 = POSTER_W * 1.5;
const TILE_GAP: f32 = 24.;
const LIST_POSTER_H: f32 = 60.;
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
}

pub(super) fn page(model: VideosModel, cx: &mut Context<PlayerView>) -> AnyElement {
    if let Some(show) = model.show.and_then(|i| model.library.shows.get(i)) {
        return show_page(show, &model, cx);
    }
    let count = match model.tab {
        VideosTab::Films => model.library.films.len(),
        VideosTab::Tv => model.library.shows.len(),
    };
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px(px(PAD))
        .pt_4()
        .pb_3()
        .child(tabs(&model, cx))
        .child(div().flex_1())
        .when(model.scanning, |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("videos.looking")),
            )
        })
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
    } else {
        let items: Vec<AnyElement> = match model.tab {
            VideosTab::Films => model
                .library
                .films
                .iter()
                .enumerate()
                .map(|(i, film)| {
                    let progress = model.progress.get(&film.path).copied().unwrap_or_default();
                    film_item(i, film, progress, model.layout, cx)
                })
                .collect(),
            VideosTab::Tv => model
                .library
                .shows
                .iter()
                .enumerate()
                .map(|(i, show)| show_item(i, show, model.layout, cx))
                .collect(),
        };
        div()
            .id("videos-items")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .px(px(PAD))
                    .pb_6()
                    .map(|d| match model.layout {
                        MusicLayout::Grid => d.flex().flex_wrap().content_start().gap(px(TILE_GAP)),
                        MusicLayout::List => d.flex().flex_col(),
                    })
                    .children(items),
            )
            .when(model.library.from_tvdb, |d| d.child(credit(cx)))
            .into_any_element()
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
fn credit(cx: &mut Context<PlayerView>) -> impl IntoElement {
    div().flex().justify_center().pb_6().child(
        div()
            .id("videos-credit")
            .text_xs()
            .text_color(colors().faint)
            .cursor_pointer()
            .hover(|s| s.text_color(colors().muted))
            .child(t!("videos.credit"))
            .on_click(cx.listener(|_, _, _, cx| cx.open_url(TVDB_URL))),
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
            Some(path) => d.child(img(path).size_full().object_fit(ObjectFit::Cover)),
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

/// A poster tile: the picture, a title and a detail line under it.
fn tile(
    id: (&'static str, usize),
    poster: impl IntoElement,
    title: String,
    detail: String,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
                        .text_xs()
                        .truncate()
                        .text_color(colors().muted)
                        .child(detail),
                ),
        )
}

/// A list row: the picture, two lines, and a count on the right.
fn row(
    id: (&'static str, usize),
    picture: impl IntoElement,
    title: String,
    detail: String,
    count: String,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
    layout: MusicLayout,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let year = film.year.map(|y| y.to_string()).unwrap_or_default();
    let path = film.path.clone();
    let resume = progress.resume;
    let open = cx.listener(move |view, _, _, cx| view.play_video_file(path.clone(), resume, cx));
    match layout {
        MusicLayout::Grid => tile(
            ("videos-film", i),
            picture(
                film.poster.clone(),
                POSTER_W,
                POSTER_H,
                40.,
                progress.fraction,
            ),
            film.title.clone(),
            year,
        )
        .on_click(open)
        .into_any_element(),
        MusicLayout::List => {
            let overview = film.overview.clone().unwrap_or_default();
            row(
                ("videos-film", i),
                picture(
                    film.poster.clone(),
                    LIST_POSTER_H / 1.5,
                    LIST_POSTER_H,
                    16.,
                    progress.fraction,
                ),
                film.title.clone(),
                overview,
                year,
            )
            .on_click(open)
            .into_any_element()
        }
    }
}

/// "3 seasons", or "12 episodes" for a show with one season.
fn show_detail(show: &Show) -> String {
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
    layout: MusicLayout,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let key = show.key.clone();
    let open = cx.listener(move |view, _, _, cx| view.open_show(key.clone(), cx));
    match layout {
        MusicLayout::Grid => tile(
            ("videos-show", i),
            picture(show.poster.clone(), POSTER_W, POSTER_H, 40., None),
            show.name.clone(),
            show_detail(show),
        )
        .on_click(open)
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
            show.year.map(|y| y.to_string()).unwrap_or_default(),
            show_detail(show),
        )
        .on_click(open)
        .into_any_element(),
    }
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
    let hero = div()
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
                .when(model.library.from_tvdb, |d| d.child(credit(cx))),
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
    div()
        .id(("videos-episode", season as usize * 10_000 + i))
        .flex()
        .gap_4()
        .p_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .child(picture(
            episode.still.clone(),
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
                .children(
                    episode
                        .aired
                        .as_deref()
                        .map(|a| div().text_xs().text_color(colors().faint).child(aired(a))),
                )
                .children(episode.overview.clone().map(|o| {
                    div()
                        .text_sm()
                        .line_clamp(3)
                        .text_color(colors().muted)
                        .child(o)
                })),
        )
        .on_click(cx.listener(move |view, _, _, cx| view.play_video_file(path.clone(), resume, cx)))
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

    #[test]
    fn aired_dates_read_naturally() {
        assert_eq!(aired("1997-03-31"), "31 March 1997");
        assert_eq!(aired("soon"), "soon");
    }
}
