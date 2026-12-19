//! Unlocking a drive for 4K discs: when the disc can't be decrypted because
//! the drive isn't in LibreDrive mode, ask before running MakeMKV (Settings
//! → Playback → "Unlock drives for 4K"), show it running, or explain why it
//! can't be done.

use std::path::PathBuf;

use gpui::{Context, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, text_button};
use super::theme::colors;

pub(super) enum Unlock {
    /// "Ask": waiting for an answer.
    Asking { device: PathBuf },
    /// MakeMKV is reading the disc.
    Running,
    /// Couldn't (or may not) unlock: why, and what to do.
    Failed(SharedString),
}

fn primary(id: &'static str, label: SharedString) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(label)
}

pub(super) fn dialog(state: &Unlock, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let (title, detail, buttons): (SharedString, SharedString, Option<gpui::Div>) = match state {
        Unlock::Asking { .. } => (
            t!("unlock.ask_title").into(),
            t!("unlock.ask_detail").into(),
            Some(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        text_button("unlock-dismiss", t!("unlock.not_now"))
                            .py_1p5()
                            .on_click(cx.listener(|view, _, _, cx| view.answer_unlock(false, cx))),
                    )
                    .child(
                        primary("unlock-go", t!("unlock.unlock").into())
                            .on_click(cx.listener(|view, _, _, cx| view.answer_unlock(true, cx))),
                    ),
            ),
        ),
        Unlock::Running => (
            t!("unlock.running_title").into(),
            t!("unlock.running_detail").into(),
            None,
        ),
        Unlock::Failed(why) => (
            t!("unlock.failed_title").into(),
            why.clone(),
            Some(
                div().flex().justify_end().child(
                    primary("unlock-ok", t!("common.ok").into())
                        .on_click(cx.listener(|view, _, _, cx| view.answer_unlock(false, cx))),
                ),
            ),
        ),
    };
    // Clicking outside answers "not now" (ignored while running).
    backdrop(
        "unlock-backdrop",
        true,
        |view, cx| view.answer_unlock(false, cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("unlock-card")
            .dialog(title.clone())
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(title))
            .child(div().text_sm().text_color(colors().muted).child(detail))
            .children(buttons),
    )
}
