//! The dialog naming a chapter being added in Bloom (the video menu's
//! Chapters → "Add New Chapter"), or renaming one added before. Left
//! empty, the chapter's numbered.

use std::time::Duration;

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::opensubtitles_dialog::edit_query;
use super::overlay::{backdrop, card, close_button};
use super::theme::colors;

/// What the dialog's for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChapterNaming {
    /// A new chapter starting here (where playback was when it was asked
    /// for, not when the name's done).
    Add,
    Rename,
}

pub(super) struct ChapterDialog {
    pub naming: ChapterNaming,
    /// Where the chapter starts.
    pub at: Duration,
    pub input: String,
    /// What it's called if no name's given ("Chapter 3"): the hint.
    pub numbered: SharedString,
    pub focus: FocusHandle,
}

/// What a key press in the dialog's field did.
pub(super) enum DialogKey {
    Submit,
    Close,
    Edited,
    /// Not the dialog's.
    Ignored,
}

impl ChapterDialog {
    /// The name typed, or `None` for a numbered chapter.
    pub fn name(&self) -> Option<String> {
        Some(self.input.trim().to_string()).filter(|n| !n.is_empty())
    }

    pub fn key(
        &mut self,
        ev: &KeyDownEvent,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> DialogKey {
        if ev.keystroke.key == "escape" {
            return DialogKey::Close;
        }
        match edit_query(&mut self.input, ev, clipboard) {
            Some(true) => DialogKey::Submit,
            Some(false) => DialogKey::Edited,
            None => DialogKey::Ignored,
        }
    }
}

pub(super) fn dialog(state: &ChapterDialog, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let (title, save) = match state.naming {
        ChapterNaming::Add => (t!("chapters.add_title"), t!("chapters.add")),
        ChapterNaming::Rename => (t!("chapters.rename_title"), t!("chapters.save")),
    };
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let to_focus = state.focus.clone();
    let field = div()
        .id("chapter-name-field")
        .key_context("TextInput")
        .field_stop(&state.focus, title.clone())
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(colors().highlight)
        .cursor_text()
        .on_click(move |_, window, cx| window.focus(&to_focus, cx))
        .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.chapter_dialog_key(ev, cx)))
        .map(|d| {
            if state.input.is_empty() {
                d.child(caret()).child(
                    div()
                        .truncate()
                        .text_color(colors().muted)
                        .child(state.numbered.clone()),
                )
            } else {
                d.child(div().min_w(px(0.)).truncate().child(state.input.clone()))
                    .child(caret().ml(px(1.)))
            }
        });
    let button = |id: &'static str, label: SharedString| {
        div()
            .id(id)
            .px_4()
            .h(px(32.))
            .flex()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .child(label)
    };
    let save = button("chapter-name-save", save.into())
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .on_click(cx.listener(|view, _, _, cx| view.submit_chapter_dialog(cx)));
    let cancel = button("chapter-name-cancel", t!("chapters.cancel").into())
        .bg(colors().control)
        .hover(|s| s.bg(colors().hover))
        .on_click(cx.listener(|view, _, _, cx| view.close_chapter_dialog(cx)));

    backdrop(
        "chapter-name-backdrop",
        true,
        |view, cx| view.close_chapter_dialog(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("chapter-name-card")
            .dialog(title.clone())
            .w(px(420.))
            .max_w(gpui::relative(0.95))
            .flex_col()
            .gap_4()
            .p_6()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().text_lg().child(title))
                            .child(div().text_sm().text_color(colors().muted).child(t!(
                                "chapters.starts_at",
                                time = super::disc_picker::format_length(state.at)
                            ))),
                    )
                    .child(
                        close_button("chapter-name-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_chapter_dialog(cx))),
                    ),
            )
            .child(field)
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("chapters.name_note")),
            )
            .child(div().flex().justify_end().gap_2().child(cancel).child(save)),
    )
}
