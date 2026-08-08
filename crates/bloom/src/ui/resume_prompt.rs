//! "Restart playback: Ask" — offer to continue the last session at launch.

use gpui::{Context, SharedString, div, prelude::*, px, rgb};

use super::PlayerView;
use super::overlay::{ACCENT, HOVER, MUTED, TEAL, backdrop, card, text_button};
use super::player::format_time;
use crate::session::Session;

pub(super) fn dialog(session: &Session, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let name: SharedString = session
        .source
        .file_name()
        .map_or_else(
            || session.source.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
        .into();
    let position = session.resume_at();
    let detail: SharedString = match position {
        Some(p) => format!(
            "You stopped at {} in title {}.",
            format_time(p.time),
            p.title
        )
        .into(),
        None => "You were in the disc's menus.".into(),
    };

    let primary = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .px_4()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(ACCENT))
            .hover(|s| s.bg(rgb(TEAL)))
            .child(label)
    };
    let secondary = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .px_4()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(0x2a2a33))
            .hover(|s| s.bg(rgb(HOVER)))
            .child(label)
    };

    let buttons = div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(
            text_button("resume-dismiss", "Not now")
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.dismiss_resume(cx))),
        )
        .map(|d| {
            if position.is_some() {
                d.child(
                    secondary("resume-restart", "Start from beginning")
                        .on_click(cx.listener(|view, _, _, cx| view.answer_resume(false, cx))),
                )
                .child(
                    primary("resume-continue", "Resume")
                        .on_click(cx.listener(|view, _, _, cx| view.answer_resume(true, cx))),
                )
            } else {
                d.child(
                    primary("resume-open", "Open disc")
                        .on_click(cx.listener(|view, _, _, cx| view.answer_resume(false, cx))),
                )
            }
        });

    backdrop(
        "resume-backdrop",
        true,
        |view, cx| view.dismiss_resume(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("resume-card")
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child("Continue watching?"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(name)
                    .child(div().text_sm().text_color(rgb(MUTED)).child(detail)),
            )
            .child(buttons),
    )
}
