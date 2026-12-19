//! The Recent page (sidebar): videos and songs played lately, on two
//! tabs, the one with the latest item first. Each shows as tiles or a
//! list (remembered), and can be cleared.

use std::path::PathBuf;
use std::sync::Arc;

use bloom_engine::PlaybackPosition;
use gpui::{
    AnyElement, Context, ObjectFit, RenderImage, SharedString, div, img, prelude::*, px, relative,
    svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::image_cache::cached_img;
use super::inertia::{Inertial, ScrollArea};
use super::music::layout_toggle;
use super::overlay::text_button;
use super::theme::colors;
use crate::config::MusicLayout;
use crate::queues::SavedSong;

/// Space either side of the content.
const PAD: f32 = 24.;
pub(super) const VIDEO_TILE_W: f32 = 224.;
pub(super) const SONG_TILE: f32 = 168.;
const TILE_GAP: f32 = 24.;
const LIST_ART_H: f32 = 44.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecentTab {
    Video,
    Audio,
}

/// A video on the Video tab.
pub(super) struct VideoItem {
    pub source: PathBuf,
    /// Where to carry on from (if positions are remembered).
    pub resume: Option<PlaybackPosition>,
    pub name: SharedString,
    /// What was watched, and where it stopped.
    pub detail: SharedString,
    pub when: SharedString,
    pub icon: &'static str,
    /// The disc's own artwork, if it's been read.
    pub artwork: Option<Arc<RenderImage>>,
    /// Its picture from the Videos page: an episode's still (wide), or a
    /// film's or show's poster (tall).
    pub picture: Option<VideoArt>,
    /// How far through it got (0..=1), if known.
    pub progress: Option<f32>,
}

#[derive(Debug, Clone)]
pub(super) enum VideoArt {
    Still(PathBuf),
    Poster(PathBuf),
}

/// A song on the Audio tab.
pub(super) struct SongItem {
    pub song: SavedSong,
    pub when: SharedString,
}

/// Everything the page shows, gathered by the player.
pub(super) struct RecentModel {
    /// Most recent first.
    pub tabs: [RecentTab; 2],
    pub tab: RecentTab,
    pub layout: MusicLayout,
    /// Settings → Privacy → "Save recently played items" is on.
    pub saving: bool,
    pub videos: Vec<VideoItem>,
    pub songs: Vec<SongItem>,
    /// "Clear history" was pressed: asking to be sure.
    pub confirm_clear: bool,
}

pub(super) fn page(model: RecentModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let count = match model.tab {
        RecentTab::Video => model.videos.len(),
        RecentTab::Audio => model.songs.len(),
    };
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px(px(PAD))
        .pt_4()
        .pb_3()
        .child(tabs(model.tabs, model.tab, cx))
        .child(div().flex_1())
        .when(model.saving && count > 0, |d| {
            d.child(clear_button(model.tab, model.confirm_clear, cx))
        })
        .child(layout_toggle(
            "recent",
            model.layout,
            |view, layout, cx| view.set_recent_layout(layout, cx),
            cx,
        ));

    let body = if !model.saving {
        empty(
            t!("recent.not_saving"),
            Some(t!("recent.privacy_settings")),
            cx,
        )
    } else if count == 0 {
        empty(
            match model.tab {
                RecentTab::Video => t!("recent.no_videos"),
                RecentTab::Audio => t!("recent.no_songs"),
            },
            None,
            cx,
        )
    } else {
        let items: Vec<AnyElement> = match (model.tab, model.layout) {
            (RecentTab::Video, MusicLayout::Grid) => model
                .videos
                .into_iter()
                .enumerate()
                .map(|(i, v)| video_tile(i, v, cx))
                .collect(),
            (RecentTab::Video, MusicLayout::List) => model
                .videos
                .into_iter()
                .enumerate()
                .map(|(i, v)| video_row(i, v, cx))
                .collect(),
            (RecentTab::Audio, MusicLayout::Grid) => model
                .songs
                .into_iter()
                .enumerate()
                .map(|(i, s)| song_tile(i, s, cx))
                .collect(),
            (RecentTab::Audio, MusicLayout::List) => model
                .songs
                .into_iter()
                .enumerate()
                .map(|(i, s)| song_row(i, s, cx))
                .collect(),
        };
        div()
            .id("recent-items")
            .size_full()
            .overflow_y_scroll()
            .px(px(PAD))
            .pb_6()
            .map(|d| match model.layout {
                MusicLayout::Grid => d.flex().flex_wrap().content_start().gap(px(TILE_GAP)),
                MusicLayout::List => d.flex().flex_col(),
            })
            .children(items)
            .inertial(ScrollArea::Recent, cx)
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

fn tab_label(tab: RecentTab) -> SharedString {
    match tab {
        RecentTab::Video => t!("recent.video"),
        RecentTab::Audio => t!("recent.audio"),
    }
    .into()
}

/// The two tabs, as the Music page's Artists / Albums switch.
fn tabs(
    order: [RecentTab; 2],
    current: RecentTab,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let option = |tab: RecentTab| {
        let on = tab == current;
        div()
            .id(match tab {
                RecentTab::Video => "recent-tab-video",
                RecentTab::Audio => "recent-tab-audio",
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
            .child(tab_label(tab))
            .on_click(cx.listener(move |view, _, _, cx| view.set_recent_tab(tab, cx)))
    };
    div()
        .flex()
        .gap_1()
        .p_0p5()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .children(order.map(option))
}

/// "Clear video history" / "Clear song history", then (asking to be sure)
/// Cancel and Clear.
fn clear_button(tab: RecentTab, confirm: bool, cx: &mut Context<PlayerView>) -> AnyElement {
    if !confirm {
        let label = match tab {
            RecentTab::Video => t!("recent.clear_videos"),
            RecentTab::Audio => t!("recent.clear_songs"),
        };
        return text_button("recent-clear", label)
            .py_1()
            .on_click(cx.listener(|view, _, _, cx| view.ask_clear_recent(true, cx)))
            .into_any_element();
    }
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(colors().muted)
                .child(t!("recent.clear_sure")),
        )
        .child(
            text_button("recent-clear-cancel", t!("recent.cancel"))
                .py_1()
                .on_click(cx.listener(|view, _, _, cx| view.ask_clear_recent(false, cx))),
        )
        .child(
            div()
                .id("recent-clear-confirm")
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(colors().danger)
                .text_color(colors().on_danger)
                .hover(|s| s.bg(colors().danger_hover))
                .child(t!("recent.clear"))
                .on_click(cx.listener(move |view, _, _, cx| view.clear_recent(tab, cx))),
        )
        .into_any_element()
}

/// A message in the middle, and maybe a button (to Settings → Privacy).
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
                .path("icons/history.svg")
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
            text_button("recent-privacy", label)
                .on_click(cx.listener(|view, _, _, cx| view.open_privacy_settings(cx)))
        }))
        .into_any_element()
}

/// A video's picture: the disc's artwork, else its picture from the Videos
/// page, else its kind's icon; how far it got along the bottom.
fn video_picture(item: &VideoItem, w: f32, h: f32, icon: f32) -> impl IntoElement + use<> {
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
        .map(|d| match (item.artwork.clone(), item.picture.clone()) {
            (Some(art), _) => d.child(img(art).size_full().object_fit(ObjectFit::Cover)),
            (None, Some(VideoArt::Still(still))) => {
                d.child(cached_img(still).size_full().object_fit(ObjectFit::Cover))
            }
            // A tall poster: whole, over a dimmed, filled copy of itself.
            (None, Some(VideoArt::Poster(poster))) => d
                .child(
                    cached_img(poster.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(0.35),
                )
                .child(cached_img(poster).h_full().object_fit(ObjectFit::Contain)),
            (None, None) => d.child(
                svg()
                    .path(item.icon)
                    .size(px(icon))
                    .text_color(colors().muted),
            ),
        })
        .children(item.progress.map(|p| {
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

fn song_cover(song: &SavedSong, size: f32, icon: f32) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .size(px(size))
        .rounded_md()
        .overflow_hidden()
        .bg(colors().surface)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match song.cover.clone() {
            Some(path) => d.child(cached_img(path).size_full().object_fit(ObjectFit::Cover)),
            None => d.child(
                svg()
                    .path("icons/music.svg")
                    .size(px(icon))
                    .text_color(colors().muted),
            ),
        })
}

pub(super) fn video_tile(i: usize, item: VideoItem, cx: &mut Context<PlayerView>) -> AnyElement {
    let picture = video_picture(&item, VIDEO_TILE_W, VIDEO_TILE_W * 9. / 16., 40.);
    let VideoItem {
        source,
        resume,
        name,
        detail,
        when,
        ..
    } = item;
    div()
        .id(("recent-video", i))
        .list_item(name.clone())
        .w(px(VIDEO_TILE_W))
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(picture)
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .child(div().text_sm().truncate().child(name))
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(colors().muted)
                        .child(detail),
                )
                .child(div().text_xs().text_color(colors().faint).child(when)),
        )
        .on_click(
            cx.listener(move |view, _, _, cx| view.open_recent_source(source.clone(), resume, cx)),
        )
        .into_any_element()
}

fn video_row(i: usize, item: VideoItem, cx: &mut Context<PlayerView>) -> AnyElement {
    let picture = video_picture(&item, LIST_ART_H * 16. / 9., LIST_ART_H, 20.);
    let VideoItem {
        source,
        resume,
        name,
        detail,
        when,
        ..
    } = item;
    list_row(
        ("recent-video", i),
        picture.into_any_element(),
        name,
        detail,
        when,
    )
    .on_click(
        cx.listener(move |view, _, _, cx| view.open_recent_source(source.clone(), resume, cx)),
    )
    .into_any_element()
}

pub(super) fn song_tile(i: usize, item: SongItem, cx: &mut Context<PlayerView>) -> AnyElement {
    let cover = song_cover(&item.song, SONG_TILE, 40.);
    let SongItem { song, when } = item;
    let (title, artist) = (song.title.clone(), song.artist.clone());
    div()
        .id(("recent-song", i))
        .list_item(format!("{title}, {artist}"))
        .w(px(SONG_TILE))
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(cover)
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
                        .child(artist),
                )
                .child(div().text_xs().text_color(colors().faint).child(when)),
        )
        .on_click(cx.listener(move |view, _, _, cx| view.play_recent_song(song.clone(), cx)))
        .into_any_element()
}

fn song_row(i: usize, item: SongItem, cx: &mut Context<PlayerView>) -> AnyElement {
    let cover = song_cover(&item.song, LIST_ART_H, 20.);
    let SongItem { song, when } = item;
    let detail: SharedString = t!(
        "recent.song_detail",
        artist = song.artist,
        album = song.album
    )
    .into();
    list_row(
        ("recent-song", i),
        cover.into_any_element(),
        song.title.clone().into(),
        detail,
        when,
    )
    .on_click(cx.listener(move |view, _, _, cx| view.play_recent_song(song.clone(), cx)))
    .into_any_element()
}

/// A list row: the picture, two lines, and when on the right.
fn list_row(
    id: (&'static str, usize),
    picture: AnyElement,
    title: SharedString,
    detail: SharedString,
    when: SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .list_item(title.clone())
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
                .child(when),
        )
}
