//! Shared pieces for popovers and modal dialogs.

use gpui::{
    App, Context, Div, ElementId, MouseButton, SharedString, Stateful, Window, div, prelude::*, px,
    svg,
};

use super::PlayerView;
use super::a11y::Accessible;
use super::theme::colors;

// Colours come from the active theme: see `theme.rs`.

/// Full-window layer that blocks the player and calls `on_close` when
/// clicked outside its content. `dim` darkens the player (modal dialogs).
pub(super) fn backdrop(
    id: impl Into<ElementId>,
    dim: bool,
    on_close: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let id = id.into();
    // Tab keeps to what's on it; it takes the focus as it opens.
    let scope = super::a11y::Scopes::scope(id.clone(), cx);
    div()
        .id(id)
        .track_focus(&scope)
        .absolute()
        .inset_0()
        .occlude()
        .when(dim, |d| d.bg(colors().backdrop))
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
        .bg(colors().surface)
        .border_1()
        .border_color(colors().border)
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _: &mut Window, cx: &mut App| {
            cx.stop_propagation()
        })
}

/// A text button for headers and menus.
pub(super) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .button(label.clone())
        .px_2()
        .py(px(2.))
        .rounded_md()
        .cursor_pointer()
        .text_color(colors().muted)
        .hover(|s| s.bg(colors().hover).text_color(colors().text))
        .child(label)
}

/// A [`text_button`] with an icon before its text.
pub(super) fn icon_text_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .button(label.clone())
        .flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .py(px(2.))
        .rounded_md()
        .cursor_pointer()
        .text_color(colors().muted)
        .hover(|s| s.bg(colors().hover).text_color(colors().text))
        .child(svg().path(icon).size(px(14.)).text_color(colors().muted))
        .child(label)
}

/// Width of [`info_icon`] tooltips (fixed, so longer text wraps).
const TOOLTIP_W: f32 = 280.0;

/// Hover tooltip: a small card of text, as wide as a short label, or
/// [`TOOLTIP_W`] wide with the text wrapping (for explanations).
pub(super) struct Tooltip {
    text: SharedString,
    wrap: bool,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .map(|d| {
                if self.wrap {
                    d.w(px(TOOLTIP_W)).px_3().py_2()
                } else {
                    d.whitespace_nowrap().px_2().py_1()
                }
            })
            .rounded_md()
            .bg(colors().surface)
            .border_1()
            .border_color(colors().border)
            .shadow_lg()
            .text_sm()
            .text_color(colors().text)
            .child(self.text.clone())
    }
}

/// A small "i" that explains something in a tooltip on hover.
pub(super) fn info_icon(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        // Read out, though not a Tab stop (the setting it explains is).
        .role(gpui::Role::Note)
        .aria_label(text.clone())
        .flex_none()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(|s| s.bg(colors().hover))
        .child(
            svg()
                .path("icons/info.svg")
                .size(px(14.))
                .text_color(colors().muted),
        )
        .tooltip(explanation(text))
}

/// A hover tooltip showing a short label, for `.tooltip(...)`: as wide as
/// the label.
pub(super) fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    tooltip_view(text.into(), false)
}

/// A hover tooltip explaining something in a sentence or two: the text
/// wraps at [`TOOLTIP_W`].
pub(super) fn explanation(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    tooltip_view(text.into(), true)
}

fn tooltip_view(
    text: SharedString,
    wrap: bool,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_, cx| {
        cx.new(|_| Tooltip {
            text: text.clone(),
            wrap,
        })
        .into()
    }
}

/// An outlined button for an ordinary action (e.g. opening a dialog).
pub(super) fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .button(label.clone())
        .flex_none()
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().field)
        .border_1()
        .border_color(colors().border)
        .hover(|s| s.border_color(colors().highlight))
        .child(label)
}

/// Square "X" button that closes a dialog (Esc does the same).
pub(super) fn close_button(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .button(rust_i18n::t!("common.close"))
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .child(
            svg()
                .path("icons/x.svg")
                .size(px(16.))
                .text_color(colors().muted),
        )
}

/// Filled red button for a destructive action (e.g. Reset).
pub(super) fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .button(label.clone())
        .flex_none()
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().danger)
        .text_color(colors().on_danger)
        .hover(|s| s.bg(colors().danger_hover))
        .child(label)
}
