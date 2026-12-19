//! "When something is playing: Ask" — a song or video was chosen while
//! another plays: play it now, or add it to the queue?

use gpui::{Context, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, text_button};
use super::player::PlayChoice;
use super::theme::colors;
use crate::config::WhilePlaying;

/// `playing`: the title of what's playing now.
pub(super) fn dialog(
    choice: &PlayChoice,
    playing: Option<String>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let play = div()
        .id("play-prompt-play")
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(t!("play_prompt.play"))
        .on_click(cx.listener(|view, _, _, cx| view.answer_play_prompt(WhilePlaying::Play, cx)));

    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("play-prompt-cancel", t!("play_prompt.cancel"))
                .py_1p5()
                .on_click(
                    cx.listener(|view, _, _, cx| view.answer_play_prompt(WhilePlaying::Ignore, cx)),
                ),
        )
        .child(
            text_button("play-prompt-queue", t!("play_prompt.queue"))
                .py_1p5()
                .on_click(
                    cx.listener(|view, _, _, cx| view.answer_play_prompt(WhilePlaying::Queue, cx)),
                ),
        )
        .child(play);

    let title = match choice {
        PlayChoice::Song(_) | PlayChoice::Songs(_) => t!("play_prompt.title_song"),
        PlayChoice::Video(_) | PlayChoice::Videos(_) => t!("play_prompt.title_video"),
    };
    let detail: Option<SharedString> =
        playing.map(|title| t!("play_prompt.detail", title = title).into());
    backdrop(
        "play-prompt-backdrop",
        true,
        |view, cx| view.answer_play_prompt(WhilePlaying::Ignore, cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("play-prompt-card")
            .dialog(title.clone())
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(title))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().truncate().child(choice.title()))
                    .children(detail.map(|detail| {
                        div()
                            .text_sm()
                            .text_color(colors().muted)
                            .truncate()
                            .child(detail)
                    })),
            )
            .child(buttons),
    )
}
