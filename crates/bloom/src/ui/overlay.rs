//! Shared pieces for popovers and modal dialogs.

use gpui::{
    App, Context, Div, ElementId, MouseButton, Stateful, Window, div, prelude::*, px, rgb, rgba,
};

use super::PlayerView;

pub(super) const TEXT: u32 = 0xf0f0f5;
pub(super) const MUTED: u32 = 0xa0a0b0;
/// Darker teal for filled buttons and selections (keeps white text legible).
pub(super) const ACCENT: u32 = 0x0d9488;
/// Brand teal: play button, seek progress, active tab.
pub(super) const TEAL: u32 = 0x14b8a6;
pub(super) const SURFACE: u32 = 0x1b1b21;
pub(super) const BORDER: u32 = 0x2a2a33;
pub(super) const HOVER: u32 = 0x24242c;

/// Full-window layer that blocks the player and calls `on_close` when
/// clicked outside its content. `dim` darkens the player (modal dialogs).
pub(super) fn backdrop(
    id: impl Into<ElementId>,
    dim: bool,
    on_close: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .when(dim, |d| d.bg(rgba(0x000000a0)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                on_close(view, cx);
                // Don't let the click reach the player (it would press a menu button).
                cx.stop_propagation();
            }),
        )
}

/// A card that swallows clicks so they don't reach the backdrop.
pub(super) fn card(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(BORDER))
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _: &mut Window, cx: &mut App| {
            cx.stop_propagation()
        })
}

/// A text button for headers and menus.
pub(super) fn text_button(id: impl Into<ElementId>, label: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(px(2.))
        .rounded_md()
        .cursor_pointer()
        .text_color(rgb(MUTED))
        .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
        .child(label)
}
