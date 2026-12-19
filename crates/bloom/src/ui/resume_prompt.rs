//! "Restart playback: Ask" — offer to continue the last session at launch.

use gpui::{Context, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, text_button};
use super::player::format_time;
use super::theme::colors;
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
        Some(p) => t!(
            "resume.stopped_at",
            time = format_time(p.time),
            title = p.title
        )
        .into(),
        None => t!("resume.in_menus").into(),
    };

    let primary = |id: &'static str, label: SharedString| {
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
    };
    let secondary = |id: &'static str, label: SharedString| {
        div()
            .id(id)
            .px_4()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(colors().control)
            .hover(|s| s.bg(colors().hover))
            .child(label)
    };

    let buttons = div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(
            text_button("resume-dismiss", t!("resume.not_now"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.dismiss_resume(cx))),
        )
        .map(|d| {
            if position.is_some() {
                d.child(
                    secondary("resume-restart", t!("resume.restart").into())
                        .on_click(cx.listener(|view, _, _, cx| view.answer_resume(false, cx))),
                )
                .child(
                    primary("resume-continue", t!("resume.resume").into())
                        .on_click(cx.listener(|view, _, _, cx| view.answer_resume(true, cx))),
                )
            } else {
                d.child(
                    primary("resume-open", t!("resume.open_disc").into())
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
            .dialog(t!("resume.title"))
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(div().text_lg().child(t!("resume.title")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(name)
                    .child(div().text_sm().text_color(colors().muted).child(detail)),
            )
            .child(buttons),
    )
}
