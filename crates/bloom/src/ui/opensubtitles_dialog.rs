//! "Search OpenSubtitles" dialog: a query field, a language filter, and the
//! results; picking one downloads it and shows it as external subtitles.

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, Task, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea};
use super::media_menu::language_name;
use super::overlay::{backdrop, card, close_button};
use super::text_field::{self, TextField};
use super::theme::colors;
use crate::opensubtitles::SubtitleResult;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Status {
    /// No API key configured.
    NoKey,
    Idle,
    Searching,
    Downloading(String),
    Error(String),
}

pub(super) struct SearchState {
    pub query: String,
    pub field: TextField,
    pub focus: FocusHandle,
    /// Preferred subtitle language as (ISO 639-1 code, display name).
    pub language: Option<(&'static str, String)>,
    /// Only search the preferred language.
    pub language_only: bool,
    pub status: Status,
    pub results: Vec<SubtitleResult>,
    /// A search has completed (distinguishes "no results" from "not yet").
    pub searched: bool,
    /// The running request (dropping it cancels the UI update).
    pub task: Option<Task<()>>,
}

pub(super) fn dialog(state: &SearchState, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let busy = matches!(state.status, Status::Searching | Status::Downloading(_));
    let field = div()
        .id("os-query")
        .key_context("TextInput")
        .field_stop(&state.focus, t!("opensubtitles.search"))
        .flex_1()
        .min_w(px(0.))
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(colors().highlight)
        .cursor_text()
        .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.opensubtitles_key(ev, cx)))
        .map(|d| text_field::mouse(d, &state.focus, |view| view.opensubtitles_parts(), cx))
        .child(text_field::content(&state.field, &state.query, None, true));

    let search_button = div()
        .id("os-search")
        .px_4()
        .h(px(34.))
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .cursor_pointer()
        .hover(|s| s.bg(colors().accent_hover))
        .child(t!("opensubtitles.search"))
        .on_click(cx.listener(|view, _, _, cx| view.opensubtitles_search(cx)));

    let language_chip = state.language.as_ref().map(|(_, name)| {
        let on = state.language_only;
        div()
            .id("os-lang")
            .px_3()
            .py_1()
            .rounded_full()
            .text_sm()
            .cursor_pointer()
            .border_1()
            .map(|d| {
                if on {
                    d.bg(colors().highlight_tint)
                        .border_color(colors().highlight)
                } else {
                    d.border_color(colors().border).text_color(colors().muted)
                }
            })
            .child(t!("opensubtitles.language_only", language = name))
            .on_click(cx.listener(|view, _, _, cx| view.opensubtitles_toggle_language(cx)))
    });

    let status: Option<SharedString> = match &state.status {
        Status::NoKey => Some(t!("opensubtitles.no_key").into()),
        Status::Searching => Some(t!("opensubtitles.searching").into()),
        Status::Downloading(name) => Some(t!("opensubtitles.downloading", name = name).into()),
        Status::Error(e) => Some(e.clone().into()),
        Status::Idle if state.searched && state.results.is_empty() => {
            Some(t!("opensubtitles.no_results").into())
        }
        Status::Idle => None,
    };
    let is_error = matches!(state.status, Status::Error(_) | Status::NoKey);

    let rows: Vec<_> = state
        .results
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut detail = vec![
                language_name(&r.language),
                t!("opensubtitles.downloads", count = r.download_count).into_owned(),
            ];
            if r.hearing_impaired {
                detail.push(t!("opensubtitles.hearing_impaired").into_owned());
            }
            let title = if r.release.is_empty() {
                r.file_name.clone()
            } else {
                r.release.clone()
            };
            div()
                .id(("os-result", i))
                .flex()
                .flex_col()
                .px_3()
                .py_2()
                .rounded_md()
                .when(!busy, |d| {
                    d.cursor_pointer().hover(|s| s.bg(colors().hover))
                })
                .child(div().text_sm().truncate().child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(detail.join(" · ")),
                )
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |view, _, _, cx| view.opensubtitles_pick(i, cx)))
                })
        })
        .collect();

    backdrop(
        "os-backdrop",
        true,
        |view, cx| view.close_opensubtitles(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("os-card")
            .dialog(t!("opensubtitles.title"))
            .w(px(640.))
            .h(px(520.))
            .flex_col()
            .text_color(colors().text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_6()
                    .pt_4()
                    .child(div().flex_1().text_lg().child(t!("opensubtitles.title")))
                    .child(
                        close_button("os-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_opensubtitles(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .px_6()
                    .pt_4()
                    .child(field)
                    .child(search_button),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .pt_3()
                    .children(language_chip)
                    .children(status.map(|s| {
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm()
                            .text_color(if is_error {
                                colors().error
                            } else {
                                colors().muted
                            })
                            .child(s)
                    })),
            )
            .child(
                div()
                    .id("os-results")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .mx_4()
                    .my_3()
                    .children(rows)
                    .inertial(ScrollArea::OpenSubtitles, cx),
            )
            .child(
                div()
                    .px_6()
                    .pb_3()
                    .text_xs()
                    .text_color(colors().muted)
                    .child(t!("opensubtitles.footer")),
            ),
    )
}
