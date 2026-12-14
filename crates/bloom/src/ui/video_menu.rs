//! The video's right-click menu: transport controls, Video (Aspect Ratio
//! and Crop), Audio and Subtitles tracks, a disc's Titles and camera
//! Angles, screenshot, Top Menu and fullscreen, opened where the pointer is.

use gpui::{
    AnyElement, Context, Div, ElementId, Pixels, Point, SharedString, Stateful, anchored, deferred,
    div, point, prelude::*, px, svg,
};
use rust_i18n::t;
use std::borrow::Cow;

use bloom_engine::DiscTitle;
use bloom_engine::disc::{Uo, UoMask};

use super::PlayerView;
use super::framing::{AspectRatio, CropMode};
use super::media_menu::{AudioChoice, SubtitleChoice};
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
    /// A disc is playing (not a file): it has titles and maybe angles.
    pub disc: bool,
    /// The disc's titles (`None` while they're being listed).
    pub titles: Option<Vec<DiscTitle>>,
    /// The playlist playing, to tick its title.
    pub current_playlist: Option<u32>,
    /// Camera angles of what's playing, and the one shown (0-based).
    pub angles: u8,
    pub angle: u32,
    /// The audio tracks and subtitles to choose from (as in the media
    /// panel), the ones in use ticked.
    pub audio: Vec<AudioChoice>,
    pub subtitles: Vec<SubtitleChoice>,
}

/// The menu's submenus open: Video, and then one of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum VideoSub {
    #[default]
    None,
    Video,
    Aspect,
    Crop,
    Audio,
    Subtitles,
    Titles,
    Angle,
}

impl VideoSub {
    fn video_open(self) -> bool {
        matches!(self, Self::Video | Self::Aspect | Self::Crop)
    }
}

const MENU_W: f32 = 240.;
const SUB_W: f32 = 200.;
const CHOICES_W: f32 = 160.;
const TITLES_W: f32 = 300.;
/// Wide enough for a language, its track number and a name ("SDH").
const TRACKS_W: f32 = 280.;
/// Tallest the Titles list grows before it scrolls.
const TITLES_MAX_H: f32 = 420.;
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
    let mut extra = vec![
        video_row(&model, cx),
        audio_row(&model, cx),
        subtitles_row(&model, cx),
    ];
    if model.disc {
        extra.push(titles_row(&model, cx));
        if model.angles > 1 {
            extra.push(angle_row(&model, cx));
        }
    }
    extra.push(separator());
    items.splice(video_at..video_at, extra);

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

/// "Titles ›": the disc's titles, the one playing ticked; choosing one
/// plays it without menus.
fn titles_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let open = model.sub == VideoSub::Titles;
    let row = submenu_row("vm-titles", t!("playback.titles").into(), open, true)
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            if *hovered {
                view.set_video_sub(VideoSub::Titles, cx);
            }
        }))
        .on_click(cx.listener(|view, _, _, cx| view.set_video_sub(VideoSub::Titles, cx)));
    let rows: Vec<AnyElement> = match &model.titles {
        None => vec![waiting_row(t!("discs.reading_short").into())],
        Some(titles) => titles
            .iter()
            .enumerate()
            .map(|(i, &title)| {
                let mut label = format!(
                    "{} · {}",
                    t!("recent.title_n", n = title.number),
                    super::disc_picker::format_length(title.duration)
                );
                if title.main {
                    label = format!("{label} · {}", t!("recent.main_feature"));
                }
                let playing = model.current_playlist == Some(title.playlist);
                choice(("vm-title", i).into(), label, playing)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_video_menu(cx);
                        view.play_disc_title(title, cx);
                    }))
                    .into_any_element()
            })
            .collect(),
    };
    div()
        .flex()
        .flex_col()
        .when(open, |d| {
            d.child(scrolling_beside("video-menu-titles".into(), TITLES_W, rows))
        })
        .child(row)
        .into_any_element()
}

/// "Angle ›": the camera angles of what's playing, the one shown ticked.
fn angle_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let enabled = model.playing && !model.blocked.blocks(Uo::AngleChange);
    let open = enabled && model.sub == VideoSub::Angle;
    let row =
        submenu_row("vm-angle", t!("playback.angle").into(), open, enabled).when(enabled, |d| {
            d.on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if *hovered {
                    view.set_video_sub(VideoSub::Angle, cx);
                }
            }))
            .on_click(cx.listener(|view, _, _, cx| view.set_video_sub(VideoSub::Angle, cx)))
        });
    let rows = (0..u32::from(model.angles))
        .map(|a| {
            choice(
                ("vm-angle-choice", a as usize).into(),
                t!("playback.angle_n", n = a + 1).into_owned(),
                a == model.angle,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.close_video_menu(cx);
                view.select_angle(a, cx);
            }))
            .into_any_element()
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .when(open, |d| {
            d.child(beside(MENU_W, "video-menu-angles", CHOICES_W, rows, 2))
        })
        .child(row)
        .into_any_element()
}

/// "Audio ›": what's playing's audio tracks, the one heard ticked.
fn audio_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let rows = model
        .audio
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let number = a.number;
            track_choice(
                ("vm-audio-choice", i).into(),
                a.label.clone(),
                Some(a.detail.clone()),
                a.checked,
                a.enabled,
            )
            .when(a.enabled, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| {
                    view.close_video_menu(cx);
                    view.pick_audio(number, cx);
                }))
            })
            .into_any_element()
        })
        .collect();
    tracks_row(
        "vm-audio",
        t!("media.audio").into(),
        VideoSub::Audio,
        model.playing && !model.audio.is_empty(),
        model,
        rows,
        cx,
    )
}

/// "Subtitles ›": Off, what's playing's subtitle tracks and a loaded
/// subtitle file, the one showing ticked.
fn subtitles_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let rows = model
        .subtitles
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let pick = s.pick;
            track_choice(
                ("vm-subtitle-choice", i).into(),
                s.label.clone(),
                s.detail.clone(),
                s.checked,
                s.enabled,
            )
            .when(s.enabled, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| {
                    view.close_video_menu(cx);
                    view.pick_subtitle(pick, cx);
                }))
            })
            .into_any_element()
        })
        .collect();
    tracks_row(
        "vm-subtitles",
        t!("media.subtitles").into(),
        VideoSub::Subtitles,
        model.playing,
        model,
        rows,
        cx,
    )
}

/// A row opening `sub`, a list of tracks beside it (scrolling if long).
fn tracks_row(
    id: &'static str,
    label: SharedString,
    sub: VideoSub,
    enabled: bool,
    model: &VideoMenuModel,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let open = enabled && model.sub == sub;
    let row = submenu_row(id, label, open, enabled).when(enabled, |d| {
        d.on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
            if *hovered {
                view.set_video_sub(sub, cx);
            }
        }))
        .on_click(cx.listener(move |view, _, _, cx| view.set_video_sub(sub, cx)))
    });
    div()
        .flex()
        .flex_col()
        .when(open, |d| {
            d.child(scrolling_beside(
                SharedString::from(format!("{id}-list")),
                TRACKS_W,
                rows,
            ))
        })
        .child(row)
        .into_any_element()
}

/// A submenu beside the main menu whose rows scroll when there are many.
fn scrolling_beside(id: SharedString, w: f32, rows: Vec<AnyElement>) -> impl IntoElement {
    deferred(
        anchored()
            .offset(point(px(MENU_W - MENU_PAD), px(-MENU_PAD - 1.)))
            .snap_to_window()
            .child(
                card(id)
                    .w(px(w))
                    .max_h(px(TITLES_MAX_H))
                    .overflow_y_scroll()
                    .flex_col()
                    .p(px(MENU_PAD))
                    .children(rows),
            ),
    )
    .with_priority(2)
}

/// A track to choose: its name, a muted detail on the right (number,
/// codec…), ticked if it's in use, greyed out if the disc won't allow it.
fn track_choice(
    id: ElementId,
    label: SharedString,
    detail: Option<SharedString>,
    checked: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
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
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .children(detail.map(|detail| {
            div()
                .flex_none()
                .text_xs()
                .text_color(colors().muted)
                .child(detail)
        }))
}

/// A greyed-out row saying what's being waited for.
fn waiting_row(label: SharedString) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .text_sm()
        .text_color(colors().muted)
        .child(div().w(px(14.)).flex_none())
        .child(label)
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
