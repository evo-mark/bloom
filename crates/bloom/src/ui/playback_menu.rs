//! The "Playback" header menu: transport controls, Top Menu and fullscreen.

use gpui::{
    Context, Div, SharedString, Stateful, anchored, deferred, div, point, prelude::*, px, rgb,
};

use super::PlayerView;
use super::overlay::{BORDER, HOVER, MUTED, TEAL, TEXT, card};

/// State the menu reflects.
pub(super) struct PlaybackMenuModel {
    /// Something is loaded (otherwise transport items are disabled).
    pub playing: bool,
    pub paused: bool,
    pub fullscreen: bool,
    /// A video frame is on screen to save.
    pub can_screenshot: bool,
}

type Action = fn(&mut PlayerView, &mut gpui::Window, &mut Context<PlayerView>);

/// A menu item (`None` in the list is a separator).
struct Entry {
    id: &'static str,
    label: SharedString,
    shortcut: &'static str,
    enabled: bool,
    checked: bool,
    action: Action,
}

/// Drop-down anchored below the "Playback" button (drawn above the backdrop).
pub(super) fn menu(model: PlaybackMenuModel, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let p = model.playing;
    let entry = |id, label: &'static str, shortcut, enabled, action: Action| {
        Some(Entry {
            id,
            label: label.into(),
            shortcut,
            enabled,
            checked: false,
            action,
        })
    };
    let entries = [
        entry(
            "pb-play-pause",
            if model.paused { "Play" } else { "Pause" },
            "Space",
            p,
            |v, _, cx| v.toggle_pause(cx),
        ),
        entry("pb-stop", "Stop", "Esc", p, |v, _, cx| v.stop_by_user(cx)),
        None,
        entry("pb-prev", "Previous Chapter", "Page Up", p, |v, _, cx| {
            v.previous_chapter(cx)
        }),
        entry("pb-next", "Next Chapter", "Page Down", p, |v, _, cx| {
            v.next_chapter(cx)
        }),
        None,
        entry(
            "pb-screenshot",
            "Take Screenshot",
            "S",
            model.can_screenshot,
            |v, _, cx| v.take_screenshot(cx),
        ),
        None,
        entry("pb-top-menu", "Top Menu", "M", p, |v, _, cx| v.top_menu(cx)),
        Some(Entry {
            id: "pb-fullscreen",
            label: "Fullscreen".into(),
            shortcut: "F11",
            enabled: true,
            checked: model.fullscreen,
            action: |v, window, cx| v.toggle_fullscreen(window, cx),
        }),
    ];

    let items = entries.into_iter().map(|entry| match entry {
        None => div().my_1().h(px(1.)).bg(rgb(BORDER)).into_any_element(),
        Some(e) => {
            let action = e.action;
            item(e.id, e.label, e.shortcut, e.enabled, e.checked)
                .when(e.enabled, |d| {
                    d.on_click(cx.listener(move |view, _, window, cx| {
                        // Close first: actions are ignored while a popover is open.
                        view.close_playback_menu(cx);
                        action(view, window, cx);
                    }))
                })
                .into_any_element()
        }
    });

    deferred(
        anchored()
            .offset(point(px(0.), px(4.)))
            .snap_to_window()
            .child(
                card("playback-menu")
                    .w(px(240.))
                    .flex_col()
                    .p_1()
                    .children(items),
            ),
    )
    .with_priority(1)
}

fn item(
    id: &'static str,
    label: SharedString,
    shortcut: &'static str,
    enabled: bool,
    checked: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .map(|d| {
            if enabled {
                d.cursor_pointer()
                    .text_color(rgb(TEXT))
                    .hover(|s| s.bg(rgb(HOVER)))
            } else {
                d.text_color(rgb(0x5a5a66))
            }
        })
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .text_color(rgb(TEAL))
                .when(checked, |d| d.child("✓")),
        )
        .child(div().flex_1().child(label))
        .child(div().text_xs().text_color(rgb(MUTED)).child(shortcut))
}
