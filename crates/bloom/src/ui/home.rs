//! The home page (sidebar → Home), shown when nothing's playing: a
//! header and the ways to start (a disc, a folder, a file, shuffling
//! every song), then what you were watching and listening to, and what's in
//! the library. The first time, before any folders are chosen, it says
//! where to start instead.

use std::path::PathBuf;

use gpui::{
    AnyElement, BoxShadow, Context, Div, FontWeight, Rgba, SharedString, Stateful, div, point,
    prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::image_cache::cached_img;
use super::inertia::{Inertial, ScrollArea};
use super::key_toast;
use super::recent::{self, RecentTab, SongItem, VideoItem};
use super::sidebar::SidebarItem;
use super::theme::colors;

/// Widest the page's content grows.
const MAX_W: f32 = 1200.;
/// Space either side of the content.
const PAD: f32 = 32.;
const TILE_GAP: f32 = 24.;

/// Everything the page shows, gathered by the player.
pub(super) struct HomeModel {
    /// The keys for Open Disc, Open File and Open Folder, if set.
    pub open_disc_keys: Vec<String>,
    pub open_file_keys: Vec<String>,
    pub open_folder_keys: Vec<String>,
    /// Videos stopped part-way, latest first.
    pub watching: Vec<VideoItem>,
    /// Songs played lately, latest first.
    pub songs: Vec<SongItem>,
    /// `None`: no music folders chosen.
    pub music: Option<MusicSummary>,
    /// `None`: no video folders chosen.
    pub videos: Option<VideoSummary>,
    /// `None`: nothing played yet (or plays aren't kept).
    pub listening: Option<ListeningSummary>,
    /// Width available, for how many tiles fit a row.
    pub width: f32,
}

pub(super) struct MusicSummary {
    pub albums: usize,
    pub artists: usize,
    pub songs: usize,
    pub length_ms: u64,
    /// Still being looked through.
    pub busy: bool,
}

pub(super) struct VideoSummary {
    pub films: usize,
    pub shows: usize,
    pub episodes: usize,
    pub busy: bool,
}

pub(super) struct ListeningSummary {
    pub plays: u64,
    pub songs_played: usize,
    pub top_artist: Option<TopArtist>,
}

pub(super) struct TopArtist {
    pub key: String,
    pub name: String,
    pub picture: Option<PathBuf>,
    pub plays: u32,
}

impl HomeModel {
    /// Nothing to show yet but the ways to start.
    fn first_run(&self) -> bool {
        self.music.is_none()
            && self.videos.is_none()
            && self.watching.is_empty()
            && self.songs.is_empty()
    }
}

pub(super) fn page(model: HomeModel, cx: &mut Context<PlayerView>) -> AnyElement {
    if model.first_run() {
        return welcome(&model, cx);
    }
    let content_w = model.width.min(MAX_W) - 2. * PAD;
    let fits = |tile: f32| (((content_w + TILE_GAP) / (tile + TILE_GAP)).floor() as usize).max(1);

    let header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_6()
        .child(logo(88.))
        .child(
            div()
                .flex_1()
                .min_w(px(240.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(gpui::rems(2.))
                        .line_height(px(40.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors().highlight)
                        .child("Bloom"),
                )
                .child(div().text_color(colors().muted).child(t!("start.subtitle"))),
        )
        .child(start_buttons(&model, cx));

    let watching = (!model.watching.is_empty()).then(|| {
        let n = fits(recent::VIDEO_TILE_W);
        section(
            t!("home.continue_watching").into(),
            Some(RecentTab::Video),
            div().flex().gap(px(TILE_GAP)).children(
                model
                    .watching
                    .into_iter()
                    .take(n)
                    .enumerate()
                    .map(|(i, item)| recent::video_tile(i, item, cx)),
            ),
            cx,
        )
    });

    let songs = (!model.songs.is_empty()).then(|| {
        let n = fits(recent::SONG_TILE);
        section(
            t!("home.recently_played").into(),
            Some(RecentTab::Audio),
            div().flex().gap(px(TILE_GAP)).children(
                model
                    .songs
                    .into_iter()
                    .take(n)
                    .enumerate()
                    .map(|(i, item)| recent::song_tile(i, item, cx)),
            ),
            cx,
        )
    });

    let mut cards: Vec<AnyElement> = Vec::new();
    match &model.music {
        Some(music) => cards.push(music_card(music, cx)),
        None => cards.push(add_folders_card("home-add-music", "icons/music.svg", cx)),
    }
    match &model.videos {
        Some(videos) => cards.push(videos_card(videos, cx)),
        None => cards.push(add_folders_card("home-add-videos", "icons/film.svg", cx)),
    }
    if let Some(listening) = &model.listening {
        cards.push(listening_card(listening, cx));
    }
    let library = section(
        t!("home.library").into(),
        None,
        div().flex().flex_wrap().gap_4().children(cards),
        cx,
    );

    div()
        .id("home")
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .max_w(px(MAX_W))
                .mx_auto()
                .px(px(PAD))
                .pt_8()
                .pb_12()
                .flex()
                .flex_col()
                .gap_10()
                .child(header)
                .children(watching)
                .children(songs)
                .child(library),
        )
        .inertial(ScrollArea::Home, cx)
        .into_any_element()
}

/// The first time: the logo, what Bloom is, the ways to start, and where
/// to choose the music and video folders.
fn welcome(model: &HomeModel, cx: &mut Context<PlayerView>) -> AnyElement {
    div()
        .id("home")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p_8()
        .child(logo(160.))
        .child(
            div()
                .mt_8()
                .text_size(gpui::rems(2.75))
                .line_height(px(52.))
                .font_weight(FontWeight::BOLD)
                .text_color(colors().highlight)
                .child("Bloom"),
        )
        .child(
            div()
                .mt_1()
                .text_xl()
                .text_color(colors().text)
                .child(t!("start.subtitle")),
        )
        .child(
            div()
                .mt_2()
                .text_color(colors().muted)
                .child(t!("start.tagline")),
        )
        .child(div().mt_8().child(start_buttons(model, cx)))
        .child(
            div()
                .mt_10()
                .w(px(520.))
                .max_w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .px_6()
                .py_5()
                .rounded_lg()
                .border_1()
                .border_color(colors().border)
                .bg(colors().surface)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t!("home.get_started")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_center()
                        .text_color(colors().muted)
                        .child(t!("home.get_started_text")),
                )
                .child(
                    button(
                        "home-choose-folders",
                        "icons/folder.svg",
                        t!("home.choose_folders").into(),
                        Vec::new(),
                        false,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.open_library_settings(cx))),
                ),
        )
        .child(
            div()
                .mt_4()
                .text_sm()
                .text_color(colors().faint)
                .child(t!("start.prompt")),
        )
        .inertial(ScrollArea::Home, cx)
        .into_any_element()
}

/// Open Disc, Open Folder, Open File, and Shuffle All Songs when there
/// are songs.
fn start_buttons(model: &HomeModel, cx: &mut Context<PlayerView>) -> Div {
    let songs = model.music.as_ref().is_some_and(|m| m.songs > 0);
    div()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(
            button(
                "open-disc",
                "icons/disc.svg",
                t!("start.open_disc").into(),
                model.open_disc_keys.clone(),
                true,
            )
            .on_click(cx.listener(|view, _, _, cx| view.open_disc_picker(cx))),
        )
        .child(
            button(
                "open-folder",
                "icons/folder.svg",
                t!("start.open_folder").into(),
                model.open_folder_keys.clone(),
                false,
            )
            .on_click(cx.listener(|view, _, _, cx| view.prompt_open(cx))),
        )
        .child(
            button(
                "open-file",
                "icons/file.svg",
                t!("start.open_file").into(),
                model.open_file_keys.clone(),
                false,
            )
            .on_click(cx.listener(|view, _, _, cx| view.prompt_open_file(cx))),
        )
        .when(songs, |d| {
            d.child(
                button(
                    "home-shuffle",
                    "icons/shuffle.svg",
                    t!("home.shuffle_all").into(),
                    Vec::new(),
                    false,
                )
                .tooltip(super::overlay::tooltip(SharedString::from(t!(
                    "home.shuffle_all_tip"
                ))))
                .on_click(cx.listener(|view, _, _, cx| view.shuffle_all_songs(cx))),
            )
        })
}

/// A heading, with "See all" (to the Recent page's `tab`) if given, over
/// `body`.
fn section(
    heading: SharedString,
    see_all: Option<RecentTab>,
    body: impl IntoElement,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .children(see_all.map(|tab| {
                    div()
                        .id(SharedString::from(format!("home-see-all-{tab:?}")))
                        .text_sm()
                        .text_color(colors().muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(colors().highlight))
                        .child(t!("home.see_all"))
                        .on_click(cx.listener(move |view, _, _, cx| view.open_recent_tab(tab, cx)))
                })),
        )
        .child(body)
        .into_any_element()
}

/// A library card: an icon and heading, then its figures; clicking it
/// goes to `to`.
fn card(id: &'static str, icon: &'static str, heading: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Group)
        .aria_label(heading.clone())
        .flex_1()
        .min_w(px(260.))
        .flex()
        .flex_col()
        .gap_4()
        .px_5()
        .py_4()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .bg(colors().surface)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    svg()
                        .path(icon)
                        .size(px(16.))
                        .text_color(colors().highlight),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(heading)),
        )
}

fn clickable(card: Stateful<Div>) -> Stateful<Div> {
    card.role(gpui::Role::Button)
        .tab_stop_ringed()
        .cursor_pointer()
        .hover(|s| s.border_color(colors().highlight))
}

/// A big number over what it counts.
fn figure(value: String, name: SharedString) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(name.to_uppercase()),
        )
}

fn figures(items: impl IntoIterator<Item = Div>) -> Div {
    div().flex().flex_wrap().gap_x_8().gap_y_3().children(items)
}

/// A count, as figures show it ("…" while still being looked for).
fn count(n: usize, busy: bool) -> String {
    if n == 0 && busy {
        "…".into()
    } else {
        n.to_string()
    }
}

fn music_card(music: &MusicSummary, cx: &mut Context<PlayerView>) -> AnyElement {
    let hours = music.length_ms as f64 / 3_600_000.;
    let length = if hours >= 10. {
        format!("{hours:.0}")
    } else {
        format!("{hours:.1}")
    };
    clickable(card(
        "home-music",
        "icons/music.svg",
        t!("home.music").into(),
    ))
    .child(figures([
        figure(count(music.albums, music.busy), t!("music.albums").into()),
        figure(count(music.artists, music.busy), t!("music.artists").into()),
        figure(count(music.songs, music.busy), t!("music.songs").into()),
        figure(length, t!("home.hours").into()),
    ]))
    .on_click(cx.listener(|view, _, _, cx| view.select_sidebar(SidebarItem::Music, cx)))
    .into_any_element()
}

fn videos_card(videos: &VideoSummary, cx: &mut Context<PlayerView>) -> AnyElement {
    clickable(card(
        "home-videos",
        "icons/film.svg",
        t!("home.videos").into(),
    ))
    .child(figures([
        figure(count(videos.films, videos.busy), t!("home.films").into()),
        figure(count(videos.shows, videos.busy), t!("home.shows").into()),
        figure(
            count(videos.episodes, videos.busy),
            t!("home.episodes").into(),
        ),
    ]))
    .on_click(cx.listener(|view, _, _, cx| view.select_sidebar(SidebarItem::Videos, cx)))
    .into_any_element()
}

fn listening_card(listening: &ListeningSummary, cx: &mut Context<PlayerView>) -> AnyElement {
    let top = listening.top_artist.as_ref().map(|artist| {
        let picture = match &artist.picture {
            Some(path) => div().flex_none().size(px(40.)).child(
                cached_img(path.clone())
                    .size(px(40.))
                    .rounded_full()
                    .object_fit(gpui::ObjectFit::Cover),
            ),
            None => div()
                .flex_none()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(colors().control)
                .child(
                    svg()
                        .path("icons/user.svg")
                        .size(px(18.))
                        .text_color(colors().muted),
                ),
        };
        let (key, image) = (artist.key.clone(), artist.picture.clone());
        div()
            .id("home-top-artist")
            .flex()
            .items_center()
            .gap_3()
            .p_1()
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors().muted)
                            .child(t!("home.top_artist").to_uppercase()),
                    )
                    .child(div().truncate().child(artist.name.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("home.plays_count", count = artist.plays)),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.open_artist_from_home(key.clone(), image.clone(), cx)
            }))
    });
    card(
        "home-listening",
        "icons/volume.svg",
        t!("home.listening").into(),
    )
    .child(figures([
        figure(listening.plays.to_string(), t!("home.plays").into()),
        figure(
            listening.songs_played.to_string(),
            t!("home.songs_played").into(),
        ),
    ]))
    .children(top)
    .into_any_element()
}

/// Where a library would be, before its folders are chosen.
fn add_folders_card(
    id: &'static str,
    icon: &'static str,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let (heading, text) = if icon == "icons/music.svg" {
        (t!("home.music"), t!("home.no_music_folders"))
    } else {
        (t!("home.videos"), t!("home.no_video_folders"))
    };
    clickable(card(id, icon, heading.into()))
        .child(div().text_sm().text_color(colors().muted).child(text))
        .child(
            div()
                .text_sm()
                .text_color(colors().highlight)
                .child(t!("home.choose_folders")),
        )
        .on_click(cx.listener(|view, _, _, cx| view.open_library_settings(cx)))
        .into_any_element()
}

/// Bloom's logo, `side` square, with two soft glows behind it.
fn logo(side: f32) -> Div {
    let glow_r = side * 0.3;
    let glow = |color: Rgba, toward: f32| BoxShadow {
        color: color.into(),
        offset: point(px(toward), px(toward)),
        blur_radius: px(glow_r),
        spread_radius: px(-glow_r / 4.),
        inset: false,
    };
    div()
        .relative()
        .flex_none()
        .size(px(side))
        .child(div().absolute().inset_0().rounded_full().shadow(vec![
            glow(colors().glow, -glow_r / 2.),
            glow(colors().glow_alt, glow_r / 2.),
        ]))
        .child(
            svg()
                .path("logo.svg")
                .absolute()
                .inset_0()
                .size_full()
                .text_color(colors().logo),
        )
}

/// A round button: an icon, a label and its keys (`primary`: the accent
/// colour).
fn button(
    id: &'static str,
    icon: &'static str,
    label: SharedString,
    keys: Vec<String>,
    primary: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_5()
        .py_2p5()
        .rounded_full()
        .cursor_pointer()
        .map(|d| {
            if primary {
                d.bg(colors().accent)
                    .text_color(colors().on_accent)
                    .hover(|s| s.bg(colors().accent_hover))
            } else {
                d.bg(colors().control)
                    .text_color(colors().text)
                    .hover(|s| s.bg(colors().hover))
            }
        })
        .child(svg().path(icon).size(px(16.)).text_color(if primary {
            colors().on_accent
        } else {
            colors().text
        }))
        .child(div().font_weight(FontWeight::MEDIUM).child(label))
        .when(!keys.is_empty(), |d| {
            d.child(div().ml_1().opacity(0.75).child(key_toast::key_caps(
                &keys,
                if primary {
                    colors().on_accent
                } else {
                    colors().muted
                },
            )))
        })
}
