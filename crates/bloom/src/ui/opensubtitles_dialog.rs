//! "Search OpenSubtitles" dialog: a query field, a language filter, and the
//! results; picking one downloads it and shows it as external subtitles.

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, Task, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea};
use super::media_menu::language_name;
use super::overlay::{backdrop, card, close_button};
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

impl SearchState {
    /// Edit the query from a key press; see [`edit_query`].
    pub fn key(
        &mut self,
        ev: &KeyDownEvent,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> Option<bool> {
        edit_query(&mut self.query, ev, clipboard)
    }
}

/// Apply a key press to a single-line text query. Returns `Some(true)` to
/// submit, `Some(false)` if the key was handled, `None` if it isn't a
/// text-editing key (so it can do something else).
pub(super) fn edit_query(
    query: &mut String,
    ev: &KeyDownEvent,
    clipboard: impl FnOnce() -> Option<String>,
) -> Option<bool> {
    let k = &ev.keystroke;
    let m = k.modifiers;
    match k.key.as_str() {
        "enter" => return Some(true),
        "backspace" if m.control => {
            // Delete the last word.
            let cut = query
                .trim_end()
                .rfind(char::is_whitespace)
                .map_or(0, |i| i + 1);
            query.truncate(cut);
        }
        "backspace" => {
            query.pop();
        }
        "v" if m.control => {
            if let Some(text) = clipboard() {
                query.push_str(&text.replace(['\n', '\r'], " "));
            }
        }
        _ if m.control || m.alt || m.platform => return None,
        _ => match &k.key_char {
            Some(ch) if !ch.chars().any(char::is_control) => query.push_str(ch),
            _ => return None,
        },
    }
    Some(false)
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
        .child(div().truncate().child(state.query.clone()))
        // Caret.
        .child(div().ml(px(1.)).w(px(2.)).h(px(18.)).bg(colors().text));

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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, Modifiers};

    fn key(key: &str, ch: Option<&str>, control: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control,
                    ..Default::default()
                },
                key: key.into(),
                key_char: ch.map(Into::into),
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn edits_query() {
        let mut q = String::from("Inter stellar");
        let no_clip = || None;
        assert_eq!(
            edit_query(&mut q, &key("a", Some("a"), false), no_clip),
            Some(false)
        );
        assert_eq!(q, "Inter stellara");
        assert_eq!(
            edit_query(&mut q, &key("backspace", None, true), no_clip),
            Some(false)
        );
        assert_eq!(q, "Inter ");
        let clip = || Some("lar\n2014".to_string());
        assert_eq!(edit_query(&mut q, &key("v", None, true), clip), Some(false));
        assert_eq!(q, "Inter lar 2014");
        assert_eq!(
            edit_query(&mut q, &key("backspace", None, false), no_clip),
            Some(false)
        );
        assert_eq!(q, "Inter lar 201");
        assert_eq!(
            edit_query(&mut q, &key("enter", None, false), no_clip),
            Some(true)
        );
        assert_eq!(
            edit_query(&mut q, &key("s", Some("s"), true), no_clip),
            None,
            "ctrl-s isn't text"
        );
        assert_eq!(
            edit_query(&mut q, &key("é", Some("é"), false), no_clip),
            Some(false)
        );
        assert_eq!(q, "Inter lar 201é");
    }
}
