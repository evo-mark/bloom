//! "Add a Key for This Disc" (Open Disc → Add Key…, for a disc with no
//! working key): the user pastes a key they have, Bloom checks it
//! ([`crate::key_input`]) and adds it to its key file ([`crate::keys`]).

use std::path::PathBuf;

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, close_button};
use super::text_field::{self, Edit, TextField};
use super::theme::colors;
use crate::key_input::MAX_INPUT;

pub(super) struct AddKeyState {
    /// The drive the disc is in (read again once the key is added).
    pub device: PathBuf,
    /// `0x` and 40 hex digits.
    pub disc_id: String,
    pub title: String,
    /// What's been typed or pasted, as is; trimmed and checked on Add.
    pub input: String,
    pub field: TextField,
    pub focus: FocusHandle,
    pub error: Option<SharedString>,
    /// Saving.
    pub busy: bool,
}

impl AddKeyState {
    /// Apply a key press. Returns `Some(true)` to add, `Some(false)` if the
    /// key was handled, `None` if it isn't an editing key (Esc closes).
    pub fn key(&mut self, ev: &KeyDownEvent, cx: &mut gpui::App) -> Option<bool> {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let paste = (k.key == "v" && (m.control || m.platform)) || (k.key == "insert" && m.shift);
        if paste {
            // A pasted KEYDB.cfg excerpt keeps its lines: the one for this
            // disc is picked out on Add.
            if let Some(text) = cx
                .read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|c| c.text())
            {
                let room = (MAX_INPUT + 1).saturating_sub(self.input.len());
                self.field.insert(&mut self.input, cut(&text, room));
            }
        } else {
            match self.field.key(&mut self.input, ev, cx) {
                Edit::Submit => return Some(true),
                Edit::Changed => {}
                Edit::Moved => return Some(false),
                Edit::Ignored => return None,
            }
        }
        let keep = cut(&self.input, MAX_INPUT + 1).len();
        self.input.truncate(keep);
        self.error = None;
        Some(false)
    }
}

/// As much of `text` as fits in `room` bytes, without splitting a
/// character: kept at most one byte over the limit, a huge paste is
/// refused as too long on Add without being held in full.
fn cut(text: &str, room: usize) -> &str {
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) fn dialog(state: &AddKeyState, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let field = div()
        .id("add-key-field")
        .key_context("TextInput")
        .field_stop(&state.focus, t!("add_key.hint"))
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if state.error.is_some() {
            colors().error
        } else {
            colors().highlight
        })
        .cursor_text()
        .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.add_key_key(ev, cx)))
        .map(|d| text_field::mouse(d, &state.focus, |view| view.add_key_parts(), cx))
        .child(text_field::content(
            &state.field,
            &state.input,
            Some(t!("add_key.hint").into()),
            true,
        ));

    let can_add = !state.busy && !state.input.trim().is_empty();
    let add = div()
        .id("add-key-add")
        .px_4()
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .child(if state.busy {
            t!("add_key.adding")
        } else {
            t!("add_key.add")
        })
        .map(|d| {
            if can_add {
                d.cursor_pointer()
                    .hover(|s| s.bg(colors().accent_hover))
                    .on_click(cx.listener(|view, _, _, cx| view.submit_add_key(cx)))
            } else {
                d.opacity(0.5)
            }
        });
    let cancel = div()
        .id("add-key-cancel")
        .px_4()
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().control)
        .hover(|s| s.bg(colors().hover))
        .child(t!("add_key.cancel"))
        .on_click(cx.listener(|view, _, _, cx| view.close_add_key(cx)));

    backdrop(
        "add-key-backdrop",
        true,
        |view, cx| view.close_add_key(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("add-key-card")
            .dialog(t!("add_key.title"))
            .w(px(560.))
            .max_w(gpui::relative(0.95))
            .flex_col()
            .gap_4()
            .p_6()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_lg().child(t!("add_key.title")))
                    .child(
                        close_button("add-key-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_add_key(cx))),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("add_key.intro")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .text_sm()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().text_color(colors().muted).child(t!("add_key.disc")))
                            .child(div().min_w(px(0.)).truncate().child(state.title.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_xs()
                            .child(div().text_color(colors().muted).child(t!("discs.disc_id")))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_color(colors().muted)
                                    .child(state.disc_id.clone()),
                            ),
                    ),
            )
            .child(field)
            .children(
                state
                    .error
                    .clone()
                    .map(|e| div().text_sm().text_color(colors().error).child(e)),
            )
            .child(div().flex().justify_end().gap_2().child(cancel).child(add)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_to_fit() {
        assert_eq!(
            cut(&"a".repeat(MAX_INPUT * 3), MAX_INPUT + 1).len(),
            MAX_INPUT + 1
        );
        assert_eq!(cut("more", 0), "");
        // Never splits a character.
        assert_eq!(cut("aé", 2), "a");
    }
}
