//! The queue, opened from the controller's queue button: what's playing,
//! then what's queued after it (songs while music plays, discs and folders
//! while a film does), each of which can be played now, moved or removed.

use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    Anchor, AnyElement, Context, Div, ElementId, ObjectFit, ScrollEvent, SharedString, Stateful,
    UniformListScrollHandle, WeakEntity, anchored, deferred, div, point, prelude::*, px, svg,
    uniform_list,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::image_cache::cached_img;
use super::inertia::{Inertia, clamp_offset};
use super::overlay::card;
use super::scrollbar::{Bar, Scrollbar};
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
    /// How many are queued (their entries are made as they're scrolled
    /// to: [`PlayerView::queue_entries`]).
    pub count: usize,
    /// How long the songs queued last, altogether (music only).
    pub length_ms: Option<u64>,
    pub scroll: UniformListScrollHandle,
    pub bar: Bar,
}

/// Where the "Up next" list is scrolled, and a touchpad scroll carrying on
/// after the fingers lift (Settings → Controls → Mouse → "Inertial
/// scrolling").
#[derive(Default)]
pub(super) struct QueueScroll {
    pub handle: UniformListScrollHandle,
    pub bar: Bar,
    inertia: Inertia,
}

impl QueueScroll {
    /// A scroll over the list. True if it set off a fling.
    pub(super) fn scrolled(&mut self, ev: &ScrollEvent) -> bool {
        self.inertia.scroll(ev, Instant::now())
    }

    pub(super) fn stop_fling(&mut self) {
        self.inertia.stop();
    }

    /// Move a fling on to `now`. True while it's still going.
    pub(super) fn fling(&mut self, now: Instant) -> bool {
        let Some(by) = self.inertia.step(now) else {
            return false;
        };
        let handle = self.handle.0.borrow().base_handle.clone();
        let (offset, max) = (handle.offset(), handle.max_offset());
        let to = clamp_offset(offset, by, max);
        handle.set_offset(to);
        // Up against the end: nowhere further to go.
        if to == offset {
            self.inertia.stop();
        }
        self.inertia.flinging()
    }
}

/// Width of the panel.
const WIDTH: f32 = 360.;
/// Artwork beside each entry.
const ART: f32 = 36.;
/// Tallest the "Up next" list grows before it scrolls.
const LIST_MAX_H: f32 = 320.;
/// A queued row: its artwork and padding.
const ROW_H: f32 = ART + 12.;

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
        .when(model.kind == QueueKind::Music && model.count > 1, |d| {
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
        })
        .when(model.count > 0, |d| {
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

    let count = model.count;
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
        // Only the rows on screen are made: a shuffled library is a long
        // queue.
        let player = cx.entity().downgrade();
        let list = uniform_list("queue-list", count, move |range: Range<usize>, _, cx| {
            let Some(view) = player.upgrade() else {
                return Vec::new();
            };
            let entries = view.read(cx).queue_entries(range.clone());
            range
                .zip(entries)
                .map(|(i, entry)| queued_row(i, count, &entry, icon, &player))
                .collect()
        })
        .track_scroll(&model.scroll)
        .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.queue_scrolled(ev, cx)))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|view, _, _, _| view.stop_queue_fling()),
        )
        .w_full()
        .h(px((count as f32 * ROW_H).min(LIST_MAX_H)));
        let bar = Scrollbar::new(
            model.scroll.0.borrow().base_handle.clone(),
            model.bar.clone(),
        )
        .on_grab({
            let player = cx.entity().downgrade();
            move |cx| {
                let _ = player.update(cx, |view, _| view.stop_queue_fling());
            }
        });
        div()
            .px_2()
            .pb_2()
            .child(list)
            .child(bar)
            .into_any_element()
    };

    deferred(
        anchored()
            .anchor(Anchor::BottomRight)
            .offset(point(px(button_width), px(-8.)))
            .snap_to_window()
            .child(
                card("queue-panel")
                    .region(t!("queue.button"))
                    .w(px(WIDTH))
                    .flex_col()
                    .text_color(colors().text)
                    // Clicks inside stay inside (the backdrop closes it).
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .children(now)
                    .child(
                        div()
                            .px_4()
                            .pt_3()
                            .pb_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(label(if count == 0 {
                                t!("queue.up_next").into()
                            } else {
                                match (model.kind, count) {
                                    (QueueKind::Music, 1) => {
                                        t!("queue.up_next_songs.one", count = count)
                                    }
                                    (QueueKind::Music, _) => {
                                        t!("queue.up_next_songs.other", count = count)
                                    }
                                    (QueueKind::Videos, 1) => {
                                        t!("queue.up_next_videos.one", count = count)
                                    }
                                    (QueueKind::Videos, _) => {
                                        t!("queue.up_next_videos.other", count = count)
                                    }
                                }
                                .into()
                            }))
                            .children(
                                model
                                    .length_ms
                                    .filter(|&ms| count > 0 && ms > 0)
                                    .map(|ms| label(length(ms).into())),
                            ),
                    )
                    .child(up_next),
            ),
    )
    .with_priority(1)
    .into_any_element()
}

/// How long the queue lasts: "1 h 23 min", "23 min" (to the nearest
/// minute, and at least one).
pub(super) fn length(ms: u64) -> String {
    let minutes = ms.div_ceil(30_000) / 2;
    let minutes = minutes.max(1);
    if minutes >= 60 {
        t!(
            "queue.length_hours",
            hours = minutes / 60,
            minutes = minutes % 60
        )
        .into_owned()
    } else {
        t!("queue.length_minutes", minutes = minutes).into_owned()
    }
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
            cached_img(cover.clone())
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
    player: &WeakEntity<PlayerView>,
) -> Stateful<Div> {
    // Made outside the view's render: clicks reach it by handle.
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
            .on_click(with(player, move |view, cx| view.play_from_queue(i, cx))),
        )
        .child(
            action(
                ("queue-up", i),
                "icons/chevron-up.svg",
                t!("queue.move_up").into(),
                i > 0,
            )
            .when(i > 0, |d| {
                d.on_click(with(player, move |view, cx| view.move_in_queue(i, -1, cx)))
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
                d.on_click(with(player, move |view, cx| view.move_in_queue(i, 1, cx)))
            }),
        )
        .child(
            action(
                ("queue-remove", i),
                "icons/x.svg",
                t!("queue.remove").into(),
                true,
            )
            .on_click(with(player, move |view, cx| view.remove_from_queue(i, cx))),
        );
    div()
        .id(ElementId::NamedInteger("queue-row".into(), i as u64))
        .list_item(entry.title.clone())
        // The panel's width (a list's rows are otherwise as wide as their
        // text), the title cut short so the buttons stay at the right.
        .w_full()
        .h(px(ROW_H))
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .rounded_md()
        .hover(|s| s.bg(colors().hover))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .child(entry_row(entry, icon, false)),
        )
        .child(actions)
}

/// A click handler running `f` on the player.
fn with(
    player: &WeakEntity<PlayerView>,
    f: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let player = player.clone();
    move |_, _, cx| {
        let _ = player.update(cx, |view, cx| f(view, cx));
    }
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
        .button(tooltip.clone())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_long_the_queue_lasts() {
        let min = 60_000;
        assert_eq!(length(20_000), "1 min", "at least a minute");
        assert_eq!(length(3 * min + 29_000), "3 min");
        assert_eq!(length(3 * min + 31_000), "4 min");
        assert_eq!(length(60 * min), "1 h 0 min");
        assert_eq!(length(135 * min), "2 h 15 min");
    }
}
