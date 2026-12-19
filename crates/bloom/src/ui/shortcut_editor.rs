//! "Edit Keyboard Shortcuts" (Settings → Controls): every shortcut, by
//! group. Click one, then press the new keys.

use std::collections::BTreeMap;

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea};
use super::overlay::{backdrop, card, close_button, text_button};
use super::shortcuts::{Group, SHORTCUTS, key_caps};
use super::theme::colors;

pub(super) struct ShortcutEditor {
    /// Takes the keys pressed while recording.
    pub focus: FocusHandle,
    /// The shortcut (index into [`SHORTCUTS`]) waiting for new keys.
    pub recording: Option<usize>,
    /// What the last change did (e.g. took the keys from another action).
    pub message: Option<SharedString>,
}

pub(super) fn dialog(
    editor: &ShortcutEditor,
    changed: &BTreeMap<String, String>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let header = div()
        .flex()
        .items_center()
        .px_6()
        .pt_6()
        .pb_2()
        .child(div().flex_1().text_xl().child(t!("shortcuts.title")))
        .child(
            close_button("close-shortcuts")
                .on_click(cx.listener(|view, _, _, cx| view.close_shortcut_editor(cx))),
        );
    let hint = div()
        .px_6()
        .pb_3()
        .text_sm()
        .map(|d| match &editor.message {
            Some(message) => d.text_color(colors().highlight).child(message.clone()),
            None => d.text_color(colors().muted).child(t!("shortcuts.hint")),
        });

    let mut list = div()
        .id("shortcuts-list")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_4()
        .px_6()
        .pb_6();
    for group in Group::ALL {
        let rows: Vec<_> = SHORTCUTS
            .iter()
            .enumerate()
            .filter(|(_, s)| s.group == group)
            .map(|(i, _)| row(i, editor.recording == Some(i), changed, cx).into_any_element())
            .collect();
        list = list.child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .pb_1()
                        .mb_1()
                        .border_b_1()
                        .border_color(colors().border)
                        .text_sm()
                        .text_color(colors().highlight)
                        .child(group.label()),
                )
                .children(rows),
        );
    }

    backdrop(
        "shortcuts-backdrop",
        true,
        |view, cx| view.close_shortcut_editor(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("shortcuts-card")
            .dialog(t!("shortcuts.title"))
            // Typing here sets shortcuts; it mustn't also play / pause.
            .key_context("TextInput")
            .track_focus(&editor.focus)
            .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.shortcut_key(ev, cx)))
            .w(px(600.))
            .max_w(gpui::relative(0.95))
            .h(px(560.))
            .max_h(gpui::relative(0.95))
            .flex_col()
            .text_color(colors().text)
            .child(header)
            .child(hint)
            .child(list.inertial(ScrollArea::Shortcuts, cx)),
    )
}

/// One shortcut: its action, its keys (click to change) and, if changed,
/// a way back to the default.
fn row(
    index: usize,
    recording: bool,
    changed: &BTreeMap<String, String>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let shortcut = &SHORTCUTS[index];
    let keys = shortcut.keys(changed);
    let is_changed = changed.contains_key(shortcut.id);

    let caps = div()
        .id(("shortcut-keys", index))
        .min_w(px(120.))
        .h(px(28.))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded_md()
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if recording {
                d.border_color(colors().highlight)
                    .bg(colors().highlight_tint)
                    .text_sm()
                    .child(t!("shortcuts.press_keys"))
            } else if keys.is_empty() {
                d.border_color(colors().border)
                    .hover(|s| s.border_color(colors().highlight))
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("shortcuts.none"))
            } else {
                d.border_color(colors().border)
                    .hover(|s| s.border_color(colors().highlight))
                    .children(key_caps(keys).into_iter().map(key_cap))
            }
        })
        .on_click(cx.listener(move |view, _, window, cx| {
            view.toggle_shortcut_recording(index, window, cx)
        }));

    let side = div().w(px(150.)).flex().justify_end().gap_1().map(|d| {
        if recording {
            d.child(
                text_button(("shortcut-none", index), t!("shortcuts.set_none"))
                    .text_sm()
                    .on_click(cx.listener(move |view, _, _, cx| view.clear_shortcut(index, cx))),
            )
            .child(
                text_button(("shortcut-cancel", index), t!("shortcuts.cancel"))
                    .text_sm()
                    .on_click(cx.listener(|view, _, _, cx| view.stop_shortcut_recording(cx))),
            )
        } else if is_changed {
            d.child(
                text_button(("shortcut-default", index), t!("shortcuts.use_default"))
                    .text_sm()
                    .on_click(cx.listener(move |view, _, _, cx| view.reset_shortcut(index, cx))),
            )
        } else {
            d
        }
    });

    div()
        .flex()
        .items_center()
        .gap_3()
        .py_1()
        .child(div().flex_1().min_w(px(0.)).child(shortcut.label()))
        .child(caps)
        .child(side)
}

/// A single key, drawn as a key cap.
fn key_cap(name: String) -> impl IntoElement {
    div()
        .px_1p5()
        .min_w(px(20.))
        .flex()
        .justify_center()
        .rounded_sm()
        .bg(colors().control)
        .text_xs()
        .child(name)
}
