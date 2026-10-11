//! The video's right-click menu: transport controls, Video (Aspect Ratio
//! and Crop), screenshot, Top Menu and fullscreen, opened where the
//! pointer is.

use gpui::{
    AnyElement, Context, Div, ElementId, Pixels, Point, SharedString, Stateful, anchored, deferred,
    div, point, prelude::*, px, svg,
};
use rust_i18n::t;
use std::borrow::Cow;

use bloom_engine::disc::{Uo, UoMask};

use super::PlayerView;
use super::framing::{AspectRatio, CropMode};
use super::overlay::card;
use super::theme::colors;

/// State the menu reflects.
pub(super) struct VideoMenuModel {
    /// Something is loaded (otherwise transport items are disabled).
    pub playing: bool,
    pub paused: bool,
    pub fullscreen: bool,
    /// A video frame is on screen to save.
    pub can_screenshot: bool,
    /// What the disc forbids right now.
    pub blocked: UoMask,
    /// Which submenus are open.
    pub sub: VideoSub,
    pub aspect: AspectRatio,
    pub crop: CropMode,
}

/// The menu's submenus open: Video, and then one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum VideoSub {
    #[default]
    None,
    Video,
    Aspect,
    Crop,
}

impl VideoSub {
    fn video_open(self) -> bool {
        self != Self::None
    }
}

const MENU_W: f32 = 240.;
const SUB_W: f32 = 200.;
const CHOICES_W: f32 = 160.;
const MENU_PAD: f32 = 4.;

type Action = fn(&mut PlayerView, &mut gpui::Window, &mut Context<PlayerView>);

/// A menu item (`None` in the list is a separator).
struct Entry {
    id: &'static str,
    label: SharedString,
    shortcut: SharedString,
    enabled: bool,
    checked: bool,
    action: Action,
}

/// The menu, its top left corner at `at` (moved to stay in the window;
/// drawn above its backdrop).
pub(super) fn menu(
    model: VideoMenuModel,
    at: Point<Pixels>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let p = model.playing;
    let allowed = |uo| p && !model.blocked.blocks(uo);
    let entry =
        |id, label: Cow<'static, str>, shortcut: Cow<'static, str>, enabled, action: Action| {
            Some(Entry {
                id,
                label: label.into(),
                shortcut: shortcut.into(),
                enabled,
                checked: false,
                action,
            })
        };
    let entries = [
        entry(
            "vm-play-pause",
            if model.paused {
                t!("playback.play")
            } else {
                t!("playback.pause")
            },
            t!("keys.space"),
            allowed(if model.paused {
                Uo::PauseOff
            } else {
                Uo::PauseOn
            }),
            |v, _, cx| v.toggle_pause(cx),
        ),
        entry(
            "vm-stop",
            t!("playback.stop"),
            t!("keys.esc"),
            p,
            |v, _, cx| v.stop_by_user(cx),
        ),
        None,
        entry(
            "vm-prev",
            t!("playback.previous_chapter"),
            t!("keys.page_up"),
            allowed(Uo::SkipToPrevPoint),
            |v, _, cx| v.previous_chapter(cx),
        ),
        entry(
            "vm-next",
            t!("playback.next_chapter"),
            t!("keys.page_down"),
            allowed(Uo::SkipToNextPoint),
            |v, _, cx| v.next_chapter(cx),
        ),
        None,
        entry(
            "vm-screenshot",
            t!("playback.screenshot"),
            "S".into(),
            model.can_screenshot,
            |v, _, cx| v.take_screenshot(cx),
        ),
        None,
        entry(
            "vm-top-menu",
            t!("playback.top_menu"),
            "M".into(),
            allowed(Uo::MenuCall),
            |v, _, cx| v.top_menu(cx),
        ),
        Some(Entry {
            id: "vm-fullscreen",
            label: t!("playback.fullscreen").into(),
            shortcut: "F11".into(),
            enabled: true,
            checked: model.fullscreen,
            action: |v, window, cx| v.toggle_fullscreen(window, cx),
        }),
    ];

    // Video ›, after the chapters.
    let video_at = 6;
    let mut items: Vec<AnyElement> = entries
        .into_iter()
        .map(|entry| match entry {
            None => div()
                .my_1()
                .h(px(1.))
                .bg(colors().border)
                .into_any_element(),
            Some(e) => {
                let action = e.action;
                item(e.id, e.label, e.shortcut, e.enabled, e.checked)
                    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                        if *hovered {
                            view.set_video_sub(VideoSub::None, cx);
                        }
                    }))
                    .when(e.enabled, |d| {
                        d.on_click(cx.listener(move |view, _, window, cx| {
                            // Close first: actions are ignored while a popover is open.
                            view.close_video_menu(cx);
                            action(view, window, cx);
                        }))
                    })
                    .into_any_element()
            }
        })
        .collect();
    items.insert(video_at, video_row(&model, cx));
    items.insert(video_at + 1, separator());

    deferred(
        anchored().position(at).snap_to_window().child(
            card("video-menu")
                .w(px(MENU_W))
                .flex_col()
                .p(px(MENU_PAD))
                .children(items),
        ),
    )
    .with_priority(1)
}

fn separator() -> AnyElement {
    div()
        .my_1()
        .h(px(1.))
        .bg(colors().border)
        .into_any_element()
}

/// A row that opens a submenu: highlighted while it's open.
fn submenu_row(id: &'static str, label: SharedString, open: bool, enabled: bool) -> Stateful<Div> {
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
                    .text_color(colors().text)
                    .hover(|s| s.bg(colors().hover))
            } else {
                d.text_color(colors().disabled)
            }
        })
        .when(open, |d| d.bg(colors().hover))
        .child(div().w(px(14.)).flex_none())
        .child(div().flex_1().child(label))
        .child(
            svg()
                .path("icons/chevron-right.svg")
                .flex_none()
                .size(px(14.))
                .text_color(colors().muted),
        )
}

/// Beside the menu `width` wide that holds the row it hangs from, its
/// first row level with that one.
fn beside(
    width: f32,
    id: &'static str,
    w: f32,
    rows: Vec<AnyElement>,
    priority: usize,
) -> impl IntoElement {
    deferred(
        anchored()
            .offset(point(px(width - MENU_PAD), px(-MENU_PAD - 1.)))
            .snap_to_window()
            .child(card(id).w(px(w)).flex_col().p(px(MENU_PAD)).children(rows)),
    )
    .with_priority(priority)
}

/// "Video ›": Aspect Ratio and Crop.
fn video_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let enabled = model.playing;
    let row = submenu_row(
        "vm-video",
        t!("framing.video").into(),
        model.sub.video_open(),
        enabled,
    )
    .when(enabled, |d| {
        d.on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            if *hovered && !view.video_sub_open() {
                view.set_video_sub(VideoSub::Video, cx);
            }
        }))
        .on_click(cx.listener(|view, _, _, cx| view.set_video_sub(VideoSub::Video, cx)))
    });
    div()
        .flex()
        .flex_col()
        .when(enabled && model.sub.video_open(), |d| {
            let rows = vec![
                choices_row(
                    "vm-aspect",
                    t!("framing.aspect_ratio").into(),
                    VideoSub::Aspect,
                    model,
                    aspect_choices(model.aspect, cx),
                    cx,
                ),
                choices_row(
                    "vm-crop",
                    t!("framing.crop").into(),
                    VideoSub::Crop,
                    model,
                    crop_choices(model.crop, cx),
                    cx,
                ),
            ];
            d.child(beside(MENU_W, "video-menu-video", SUB_W, rows, 2))
        })
        .child(row)
        .into_any_element()
}

/// "Aspect Ratio ›" or "Crop ›", with its choices beside it while open.
fn choices_row(
    id: &'static str,
    label: SharedString,
    sub: VideoSub,
    model: &VideoMenuModel,
    choices: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let open = model.sub == sub;
    let row = submenu_row(id, label, open, true)
        .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
            if *hovered {
                view.set_video_sub(sub, cx);
            }
        }))
        .on_click(cx.listener(move |view, _, _, cx| view.set_video_sub(sub, cx)));
    div()
        .flex()
        .flex_col()
        .when(open, |d| {
            d.child(beside(SUB_W, "video-menu-choices", CHOICES_W, choices, 3))
        })
        .child(row)
        .into_any_element()
}

/// A choice, ticked if it's the one in use.
fn choice(id: ElementId, label: String, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .text_color(colors().text)
        .hover(|s| s.bg(colors().hover))
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .text_color(colors().highlight)
                .when(checked, |d| d.child("✓")),
        )
        .child(div().flex_1().child(label))
}

fn aspect_choices(current: AspectRatio, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    AspectRatio::ALL
        .into_iter()
        .enumerate()
        .map(|(i, aspect)| {
            choice(
                ("vm-aspect-choice", i).into(),
                aspect.label(),
                aspect == current,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.close_video_menu(cx);
                view.set_aspect_ratio(aspect, cx);
            }))
            .into_any_element()
        })
        .collect()
}

fn crop_choices(current: CropMode, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    CropMode::ALL
        .into_iter()
        .enumerate()
        .map(|(i, crop)| {
            choice(("vm-crop-choice", i).into(), crop.label(), crop == current)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.close_video_menu(cx);
                    view.set_crop_mode(crop, cx);
                }))
                .into_any_element()
        })
        .collect()
}

pub(super) fn item(
    id: &'static str,
    label: SharedString,
    shortcut: SharedString,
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
                    .text_color(colors().text)
                    .hover(|s| s.bg(colors().hover))
            } else {
                d.text_color(colors().disabled)
            }
        })
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .text_color(colors().highlight)
                .when(checked, |d| d.child("✓")),
        )
        .child(div().flex_1().child(label))
        .child(div().text_xs().text_color(colors().muted).child(shortcut))
}
