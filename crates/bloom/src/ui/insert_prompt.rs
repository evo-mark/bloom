//! "Play disc on insert: Ask" — offer to play a Blu-ray just put in a drive.

use gpui::{Context, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, text_button};
use super::theme::colors;
use crate::drives::DriveMedia;

pub(super) fn dialog(media: &DriveMedia, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let play = div()
        .id("insert-play")
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(t!("insert.play"))
        .on_click(cx.listener(|view, _, _, cx| view.answer_insert(true, cx)));

    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("insert-dismiss", t!("insert.not_now"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.answer_insert(false, cx))),
        )
        .child(play);

    backdrop(
        "insert-backdrop",
        true,
        |view, cx| view.answer_insert(false, cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("insert-card")
            .dialog(t!("insert.title"))
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(t!("insert.title")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(media.display_name())
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors().muted)
                            .child(t!("insert.detail", device = media.device.display())),
                    ),
            )
            .child(buttons),
    )
}
