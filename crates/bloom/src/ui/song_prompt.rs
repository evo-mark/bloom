//! "When a song is playing: Ask" — a song was chosen while another plays:
//! play it now, or add it to the queue?

use gpui::{Context, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::overlay::{backdrop, card, text_button};
use super::player::SongChoice;
use super::theme::colors;
use crate::config::WhilePlaying;

pub(super) fn dialog(
    choice: &SongChoice,
    playing: Option<String>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let play = div()
        .id("song-prompt-play")
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(t!("song_prompt.play"))
        .on_click(cx.listener(|view, _, _, cx| view.answer_song_prompt(WhilePlaying::Play, cx)));

    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("song-prompt-cancel", t!("song_prompt.cancel"))
                .py_1p5()
                .on_click(
                    cx.listener(|view, _, _, cx| view.answer_song_prompt(WhilePlaying::Ignore, cx)),
                ),
        )
        .child(
            text_button("song-prompt-queue", t!("song_prompt.queue"))
                .py_1p5()
                .on_click(
                    cx.listener(|view, _, _, cx| view.answer_song_prompt(WhilePlaying::Queue, cx)),
                ),
        )
        .child(play);

    let detail: Option<SharedString> =
        playing.map(|title| t!("song_prompt.detail", title = title).into());
    backdrop(
        "song-prompt-backdrop",
        true,
        |view, cx| view.answer_song_prompt(WhilePlaying::Ignore, cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("song-prompt-card")
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(t!("song_prompt.title")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().truncate().child(choice.track.title.clone()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors().muted)
                            .truncate()
                            .children(detail),
                    ),
            )
            .child(buttons),
    )
}
