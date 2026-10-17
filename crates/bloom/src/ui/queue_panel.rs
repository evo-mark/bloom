//! The queue, opened from the controller's queue button: what's playing,
//! then what's queued after it (songs while music plays, discs and folders
//! while a film does), each of which can be played now, moved or removed.

use std::path::PathBuf;

use gpui::{
    Anchor, AnyElement, Context, Div, ElementId, ObjectFit, SharedString, Stateful, anchored,
    deferred, div, img, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::overlay::card;
use super::theme::colors;

/// Which queue is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueueKind {
    Music,
    Videos,
}

/// One song, disc or folder, as the queue shows it.
pub(super) struct QueueEntry {
    pub title: SharedString,
    /// The artist, for a song.
    pub detail: Option<SharedString>,
    /// A song's album cover.
    pub cover: Option<PathBuf>,
}

pub(super) struct QueueModel {
    pub kind: QueueKind,
    pub now: Option<QueueEntry>,
    pub items: Vec<QueueEntry>,
}

/// Width of the panel.
const WIDTH: f32 = 360.;
/// Artwork beside each entry.
const ART: f32 = 36.;
/// Tallest the "Up next" list grows before it scrolls.
const LIST_MAX_H: f32 = 320.;

/// The panel, over the queue button (`button_width` wide).
pub(super) fn popover(
    model: QueueModel,
    button_width: f32,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let icon = match model.kind {
        QueueKind::Music => "icons/music.svg",
        QueueKind::Videos => "icons/film.svg",
    };
    let header = div()
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .pt_3()
        .pb_2()
        .border_b_1()
        .border_color(colors().border)
        .child(div().flex_1().child(match model.kind {
            QueueKind::Music => t!("queue.music"),
            QueueKind::Videos => t!("queue.videos"),
        }))
        .when(
            model.kind == QueueKind::Music && model.items.len() > 1,
            |d| {
                d.child(
                    div()
                        .id("queue-shuffle")
                        .px_2()
                        .py_0p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded_md()
                        .text_sm()
                        .text_color(colors().muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(colors().hover).text_color(colors().text))
                        .tooltip(super::overlay::tooltip(SharedString::from(t!(
                            "queue.shuffle_tip"
                        ))))
                        .child(
                            svg()
                                .path("icons/shuffle.svg")
                                .size(px(13.))
                                .text_color(colors().muted),
                        )
                        .child(t!("queue.shuffle"))
                        .on_click(cx.listener(|view, _, _, cx| view.shuffle_queue(cx))),
                )
            },
        )
        .when(!model.items.is_empty(), |d| {
            d.child(
                div()
                    .id("queue-clear")
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .text_sm()
                    .text_color(colors().muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(colors().hover).text_color(colors().text))
                    .child(t!("queue.clear"))
                    .on_click(cx.listener(|view, _, _, cx| view.clear_queue(cx))),
            )
        });

    let now = model.now.map(|entry| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .pt_3()
            .child(label(t!("queue.now_playing").into()))
            .child(entry_row(&entry, icon, true))
    });

    let count = model.items.len();
    let up_next: AnyElement = if count == 0 {
        div()
            .px_4()
            .pb_4()
            .text_sm()
            .text_color(colors().muted)
            .child(match model.kind {
                QueueKind::Music => t!("queue.empty_music"),
                QueueKind::Videos => t!("queue.empty_videos"),
            })
            .into_any_element()
    } else {
        div()
            .id("queue-list")
            .max_h(px(LIST_MAX_H))
            .overflow_y_scroll()
            .px_2()
            .pb_2()
            .children(
                model
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, entry)| queued_row(i, count, entry, icon, cx)),
            )
            .into_any_element()
    };

    deferred(
        anchored()
            .anchor(Anchor::BottomRight)
            .offset(point(px(button_width), px(-8.)))
            .snap_to_window()
            .child(
                card("queue-panel")
                    .w(px(WIDTH))
                    .flex_col()
                    .text_color(colors().text)
                    // Clicks inside stay inside (the backdrop closes it).
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .children(now)
                    .child(div().px_4().pt_3().pb_1().child(label(if count == 0 {
                        t!("queue.up_next").into()
                    } else {
                        t!("queue.up_next_count", count = count).into()
                    })))
                    .child(up_next),
            ),
    )
    .with_priority(1)
    .into_any_element()
}

fn label(text: SharedString) -> Div {
    div()
        .text_xs()
        .text_color(colors().muted)
        .child(text.to_uppercase())
}

/// Artwork (or the kind's icon), title and artist.
fn entry_row(entry: &QueueEntry, icon: &'static str, playing: bool) -> Div {
    let art = match &entry.cover {
        Some(cover) => div().flex_none().size(px(ART)).child(
            img(cover.clone())
                .size(px(ART))
                .rounded_sm()
                .object_fit(ObjectFit::Cover),
        ),
        None => div()
            .flex_none()
            .size(px(ART))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .bg(colors().control)
            .child(svg().path(icon).size(px(16.)).text_color(colors().muted)),
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_w(px(0.))
        .child(art)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .when(playing, |d| d.text_color(colors().highlight))
                        .child(entry.title.clone()),
                )
                .children(entry.detail.clone().map(|detail| {
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(detail)
                })),
        )
}

/// A queued entry, with buttons to play it now, move it or remove it.
fn queued_row(
    i: usize,
    count: usize,
    entry: &QueueEntry,
    icon: &'static str,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let actions = div()
        .flex_none()
        .flex()
        .items_center()
        .child(
            action(
                ("queue-play", i),
                "icons/play.svg",
                t!("queue.play_now").into(),
                true,
            )
            .on_click(cx.listener(move |view, _, _, cx| view.play_from_queue(i, cx))),
        )
        .child(
            action(
                ("queue-up", i),
                "icons/chevron-up.svg",
                t!("queue.move_up").into(),
                i > 0,
            )
            .when(i > 0, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| view.move_in_queue(i, -1, cx)))
            }),
        )
        .child(
            action(
                ("queue-down", i),
                "icons/chevron-down.svg",
                t!("queue.move_down").into(),
                i + 1 < count,
            )
            .when(i + 1 < count, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| view.move_in_queue(i, 1, cx)))
            }),
        )
        .child(
            action(
                ("queue-remove", i),
                "icons/x.svg",
                t!("queue.remove").into(),
                true,
            )
            .on_click(cx.listener(move |view, _, _, cx| view.remove_from_queue(i, cx))),
        );
    div()
        .id(ElementId::NamedInteger("queue-row".into(), i as u64))
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_1p5()
        .rounded_md()
        .hover(|s| s.bg(colors().hover))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(entry_row(entry, icon, false)),
        )
        .child(actions)
}

/// A small icon button in a queued row (dimmed when it can't be used).
fn action(
    (name, i): (&'static str, usize),
    icon: &'static str,
    tooltip: SharedString,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(ElementId::NamedInteger(name.into(), i as u64))
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(colors().control))
                .tooltip(super::overlay::tooltip(tooltip))
        })
        .child(svg().path(icon).size(px(14.)).text_color(if enabled {
            colors().muted
        } else {
            colors().disabled
        }))
}
