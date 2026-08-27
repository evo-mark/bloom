//! A brief toast in the top-right corner naming the playback command a
//! keyboard shortcut just ran (e.g. "Short skip back · 10 s"), with the
//! keys pressed alongside, de-emphasised.

use std::time::Duration;

use gpui::{Animation, AnimationExt, ElementId, SharedString, div, prelude::*, px};

use super::theme::colors;

/// How long a toast stays up, fade included.
pub(super) const SHOWN_FOR: Duration = Duration::from_millis(1400);
/// The share of [`SHOWN_FOR`] at the end spent fading out.
const FADE: f32 = 0.25;

pub(super) struct KeyToast {
    pub label: SharedString,
    /// Key caps, e.g. `["Alt", "←"]`.
    pub keys: Vec<String>,
    /// Bumped per toast, so a repeated shortcut restarts the fade.
    pub generation: u64,
}

pub(super) fn toast(toast: &KeyToast, top: f32) -> impl IntoElement {
    let caps = div()
        .flex()
        .items_center()
        .gap_1()
        .children(toast.keys.iter().map(|k| {
            div()
                .px_1p5()
                .min_w(px(18.))
                .flex()
                .justify_center()
                .rounded_sm()
                .border_1()
                .border_color(colors().popover_border)
                .text_xs()
                .text_color(colors().muted)
                .child(k.clone())
        }));
    div()
        .absolute()
        .top(px(top))
        .right(px(16.))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(colors().popover)
        .border_1()
        .border_color(colors().popover_border)
        .shadow_md()
        .text_sm()
        .child(toast.label.clone())
        .child(caps)
        .with_animation(
            ElementId::NamedInteger("key-toast".into(), toast.generation),
            Animation::new(SHOWN_FOR),
            |el, t| el.opacity(((1.0 - t) / FADE).min(1.0)),
        )
}
