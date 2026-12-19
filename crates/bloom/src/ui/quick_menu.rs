//! The quick menu: drops down from the header's "more" (three dots)
//! button. Opening media, recent items, shortcuts, settings and About.

use gpui::{
    AnyElement, Context, Div, SharedString, Stateful, Window, anchored, deferred, div, point,
    prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::app_menu::{RecentItem, recent_row};
use super::overlay::card;
use super::theme::colors;

/// State while the menu is open.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct QuickMenu {
    /// The "Open Recent" submenu is showing.
    pub recent_open: bool,
}

type Action = fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>);

/// What sits at the end of a row.
enum Trailing {
    /// Keyboard shortcut, de-emphasised.
    Shortcut(&'static str),
    /// Opens a submenu.
    Submenu,
    None,
}

struct Entry {
    id: &'static str,
    icon: &'static str,
    label: SharedString,
    trailing: Trailing,
    /// `None`: not wired up yet (just closes the menu).
    action: Option<Action>,
}

/// Width of the menu, and its inner padding.
const MENU_W: f32 = 260.0;
const MENU_PAD: f32 = 4.0;
const RECENT_W: f32 = 320.0;

/// Drop-down anchored below the "more" button (drawn above the backdrop).
pub(super) fn menu(
    state: QuickMenu,
    recent: Vec<RecentItem>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    use Trailing::{Shortcut, Submenu};
    let entries = [
        Some(Entry {
            id: "qm-open-files",
            icon: "icons/file.svg",
            label: t!("quick.open_files").into(),
            trailing: Shortcut("Ctrl+O"),
            action: Some(|v, _, cx| v.prompt_open_file(cx)),
        }),
        Some(Entry {
            id: "qm-open-folder",
            icon: "icons/folder.svg",
            label: t!("quick.open_folder").into(),
            trailing: Shortcut("Ctrl+F"),
            action: Some(|v, _, cx| v.prompt_open(cx)),
        }),
        Some(Entry {
            id: "qm-open-disc",
            icon: "icons/disc.svg",
            label: t!("quick.open_disc").into(),
            trailing: Shortcut("Ctrl+D"),
            action: Some(|v, _, cx| v.open_disc_picker(cx)),
        }),
        Some(Entry {
            id: "qm-eject",
            icon: "icons/eject.svg",
            label: t!("quick.eject").into(),
            trailing: Shortcut("Ctrl+E"),
            action: Some(|v, _, cx| v.eject(cx)),
        }),
        Some(Entry {
            id: "qm-open-recent",
            icon: "icons/clock.svg",
            label: t!("quick.open_recent").into(),
            trailing: Submenu,
            action: None,
        }),
        None,
        Some(Entry {
            id: "qm-shortcuts",
            icon: "icons/keyboard.svg",
            label: t!("quick.shortcuts").into(),
            trailing: Shortcut("Ctrl+/"),
            action: Some(|v, window, cx| v.open_shortcut_editor(window, cx)),
        }),
        Some(Entry {
            id: "qm-settings",
            icon: "icons/cog.svg",
            label: t!("quick.settings").into(),
            trailing: Shortcut("Ctrl+,"),
            action: Some(|v, _, cx| v.open_settings(cx)),
        }),
        Some(Entry {
            id: "qm-about",
            icon: "icons/info.svg",
            label: t!("quick.about").into(),
            trailing: Trailing::None,
            action: Some(|v, _, cx| v.open_about(cx)),
        }),
    ];

    let mut recent = Some(recent);
    let items: Vec<AnyElement> = entries
        .into_iter()
        .map(|entry| match entry {
            None => div()
                .my_1()
                .h(px(1.))
                .bg(colors().border)
                .into_any_element(),
            Some(e) if matches!(e.trailing, Submenu) => {
                let row = row(&e, state.recent_open)
                    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                        if *hovered {
                            view.set_quick_recent(true, cx);
                        }
                    }))
                    .on_click(cx.listener(|view, _, _, cx| view.set_quick_recent(true, cx)));
                // The submenu hangs off this row's top-right corner.
                div()
                    .flex()
                    .flex_col()
                    .when(state.recent_open, |d| {
                        d.child(recent_menu(recent.take().unwrap_or_default(), cx))
                    })
                    .child(row)
                    .into_any_element()
            }
            Some(e) => {
                let action = e.action;
                row(&e, false)
                    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                        if *hovered {
                            view.set_quick_recent(false, cx);
                        }
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        // Close first: actions are ignored while a popover is open.
                        view.close_quick_menu(cx);
                        if let Some(action) = action {
                            action(view, window, cx);
                        }
                    }))
                    .into_any_element()
            }
        })
        .collect();

    deferred(
        anchored()
            .offset(point(px(0.), px(4.)))
            .snap_to_window()
            .child(
                card("quick-menu")
                    .menu(t!("a11y.menu"))
                    .w(px(MENU_W))
                    .flex_col()
                    .p(px(MENU_PAD))
                    .children(items),
            ),
    )
    .with_priority(1)
}

fn row(e: &Entry, highlighted: bool) -> Stateful<Div> {
    let trailing = match e.trailing {
        Trailing::Shortcut(keys) => div()
            .flex_none()
            .text_xs()
            .text_color(colors().muted)
            .child(keys)
            .into_any_element(),
        Trailing::Submenu => svg()
            .path("icons/chevron-right.svg")
            .flex_none()
            .size(px(14.))
            .text_color(colors().muted)
            .into_any_element(),
        Trailing::None => div().into_any_element(),
    };
    div()
        .id(e.id)
        .menu_item(e.label.clone())
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .text_color(colors().text)
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(highlighted, |d| d.bg(colors().hover))
        .child(
            svg()
                .path(e.icon)
                .flex_none()
                .size(px(16.))
                .text_color(colors().muted),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .child(e.label.clone()),
        )
        .child(trailing)
}

/// "Open Recent" submenu, to the right of the main menu.
fn recent_menu(recent: Vec<RecentItem>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let rows: Vec<AnyElement> = if recent.is_empty() {
        vec![
            div()
                .px_2()
                .py_1p5()
                .text_sm()
                .text_color(colors().muted)
                .child(t!("quick.nothing_played"))
                .into_any_element(),
        ]
    } else {
        recent
            .into_iter()
            .enumerate()
            .map(|(i, item)| recent_row(i, item, cx).into_any_element())
            .collect()
    };
    deferred(
        anchored()
            // Beside the main menu, its first row level with this one.
            .offset(point(px(MENU_W - MENU_PAD), px(-MENU_PAD - 1.)))
            .snap_to_window()
            .child(
                card("quick-recent")
                    .menu(t!("a11y.menu"))
                    .w(px(RECENT_W))
                    .flex_col()
                    .p(px(MENU_PAD))
                    .children(rows),
            ),
    )
    .with_priority(2)
}
