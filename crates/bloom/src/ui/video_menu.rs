//! The video's right-click menu: transport controls, Video (Aspect Ratio
//! and Crop), Audio and Subtitles (each with a Track submenu and their
//! delay), Chapters
//! (with chapters added in Bloom), a disc's Titles and camera Angles,
//! screenshot, Top Menu and fullscreen, opened where the pointer is.

use gpui::{
    AnyElement, Context, Div, ElementId, Pixels, Point, SharedString, Stateful, anchored, deferred,
    div, point, prelude::*, px, svg,
};
use rust_i18n::t;
use std::borrow::Cow;
use std::time::Duration;

use bloom_engine::DiscTitle;
use bloom_engine::disc::{Uo, UoMask};

use super::PlayerView;
use super::a11y::Accessible;
use super::framing::{AspectRatio, CropMode};
use super::media_menu::{AudioChoice, SubtitleChoice};
use super::overlay::card;
use super::player::format_delay;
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
    pub muted: bool,
    pub audio_delay: Delay,
    pub subtitle_delay: Delay,
    /// The playing title's chapters and the one playing.
    pub chapters: Vec<ChapterChoice>,
    pub current_chapter: Option<usize>,
    /// "Add New Chapter" can add one now.
    pub can_add_chapter: bool,
}

/// The sound's or the subtitles' delay, and its rows' state.
pub(super) struct Delay {
    pub ms: i64,
    /// It can be moved now.
    pub enabled: bool,
    /// "Reset Delay" would change it.
    pub can_reset: bool,
    /// The Earlier and Later shortcuts' keys.
    pub keys: [SharedString; 2],
}

/// One of the playing title's chapters, in the Chapters submenu.
#[derive(Debug, Clone)]
pub(super) struct ChapterChoice {
    pub start: Duration,
    /// Added in Bloom (so it can be renamed and removed), with the name
    /// given it, if one was.
    pub added: Option<Option<String>>,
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
    AudioTrack,
    Subtitles,
    SubtitleTrack,
    Chapters,
    Titles,
    Angle,
}

impl VideoSub {
    /// The main menu's submenu this is, or is inside.
    pub(super) fn top(self) -> Self {
        match self {
            Self::Aspect | Self::Crop => Self::Video,
            Self::AudioTrack => Self::Audio,
            Self::SubtitleTrack => Self::Subtitles,
            other => other,
        }
    }

    fn video_open(self) -> bool {
        self.top() == Self::Video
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
        chapters_row(&model, cx),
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
                .menu(t!("a11y.menu"))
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
        .menu_item(label.clone())
        .aria_expanded(open)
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
            d.child(scrolling_beside(
                MENU_W,
                "video-menu-titles".into(),
                TITLES_W,
                rows,
                2,
            ))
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

/// "Audio ›": Mute, and "Track ›" with what's playing's audio tracks, the
/// one heard ticked.
fn audio_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let mute = track_choice(
        "vm-mute".into(),
        t!("video_menu.mute").into(),
        None,
        model.muted,
        true,
    )
    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
        if *hovered {
            view.set_video_sub(VideoSub::Audio, cx);
        }
    }))
    .on_click(cx.listener(|view, _, _, cx| {
        view.close_video_menu(cx);
        view.toggle_mute(cx);
    }))
    .into_any_element();
    let tracks = model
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
    let track = nested_row(
        "vm-audio-track",
        VideoSub::AudioTrack,
        !model.audio.is_empty(),
        model,
        tracks,
        cx,
    );
    let mut rows = vec![mute, track, separator()];
    rows.extend(delay_rows(
        DelayRows {
            id: "vm-audio-delay",
            sub: VideoSub::Audio,
            labels: [
                t!("video_menu.audio_earlier").into(),
                t!("video_menu.audio_later").into(),
            ],
            nudge: PlayerView::nudge_audio_delay,
            reset: PlayerView::reset_audio_delay,
        },
        &model.audio_delay,
        cx,
    ));
    submenu(
        "vm-audio",
        t!("media.audio").into(),
        SUB_W,
        VideoSub::Audio,
        model.playing,
        model,
        rows,
        cx,
    )
}

/// "Subtitles ›": Off, and "Track ›" with what's playing's subtitle tracks
/// and a loaded subtitle file, the one showing ticked.
fn subtitles_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let mut choices = model.subtitles.iter().enumerate();
    // The first choice is always Off.
    let off = choices.next().map(|(_, s)| {
        let pick = s.pick;
        track_choice(
            "vm-subtitles-off".into(),
            s.label.clone(),
            None,
            s.checked,
            s.enabled,
        )
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            if *hovered {
                view.set_video_sub(VideoSub::Subtitles, cx);
            }
        }))
        .when(s.enabled, |d| {
            d.on_click(cx.listener(move |view, _, _, cx| {
                view.close_video_menu(cx);
                view.pick_subtitle(pick, cx);
            }))
        })
        .into_any_element()
    });
    let tracks: Vec<AnyElement> = choices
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
    let track = nested_row(
        "vm-subtitle-track",
        VideoSub::SubtitleTrack,
        !tracks.is_empty(),
        model,
        tracks,
        cx,
    );
    let mut rows: Vec<AnyElement> = off.into_iter().chain([track, separator()]).collect();
    rows.extend(delay_rows(
        DelayRows {
            id: "vm-subtitle-delay",
            sub: VideoSub::Subtitles,
            labels: [
                t!("video_menu.subtitles_earlier").into(),
                t!("video_menu.subtitles_later").into(),
            ],
            nudge: PlayerView::nudge_subtitle_delay,
            reset: PlayerView::reset_subtitle_delay,
        },
        &model.subtitle_delay,
        cx,
    ));
    submenu(
        "vm-subtitles",
        t!("media.subtitles").into(),
        SUB_W,
        VideoSub::Subtitles,
        model.playing,
        model,
        rows,
        cx,
    )
}

/// What [`delay_rows`] move, and how.
struct DelayRows {
    id: &'static str,
    /// The submenu they're in.
    sub: VideoSub,
    /// Earlier and Later.
    labels: [SharedString; 2],
    /// Later if `true`, else earlier.
    nudge: fn(&mut PlayerView, bool, &mut Context<PlayerView>),
    reset: fn(&mut PlayerView, &mut Context<PlayerView>),
}

/// Earlier, Later and "Reset Delay" (showing the delay). The menu stays open
/// while they're used, so the delay can be moved a step at a time.
fn delay_rows(rows: DelayRows, delay: &Delay, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let DelayRows {
        id,
        sub,
        labels,
        nudge,
        reset,
    } = rows;
    let row = |n: usize, label: SharedString, detail: SharedString, enabled: bool| {
        track_choice(
            (id, n).into(),
            label.clone(),
            Some(detail.clone()),
            false,
            enabled,
        )
        .menu_item(format!("{label}, {detail}"))
        .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
            if *hovered {
                view.set_video_sub(sub, cx);
            }
        }))
    };
    let [earlier, later] = labels;
    let [earlier_keys, later_keys] = delay.keys.clone();
    vec![
        row(0, earlier, earlier_keys, delay.enabled)
            .when(delay.enabled, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| nudge(view, false, cx)))
            })
            .into_any_element(),
        row(1, later, later_keys, delay.enabled)
            .when(delay.enabled, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| nudge(view, true, cx)))
            })
            .into_any_element(),
        row(
            2,
            t!("video_menu.reset_delay").into(),
            format_delay(delay.ms).into(),
            delay.enabled && delay.can_reset,
        )
        .when(delay.enabled && delay.can_reset, |d| {
            d.on_click(cx.listener(move |view, _, _, cx| reset(view, cx)))
        })
        .into_any_element(),
    ]
}

/// "Chapters ›": the playing title's chapters (the one playing ticked;
/// choosing one plays from it), those added in Bloom marked and
/// removable, then "Add New Chapter".
fn chapters_row(model: &VideoMenuModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let mut rows: Vec<AnyElement> = model
        .chapters
        .iter()
        .enumerate()
        .map(|(i, chapter)| {
            let start = chapter.start;
            let added = chapter.added.is_some();
            let label: SharedString = match chapter.added.as_ref().and_then(|name| name.as_deref())
            {
                Some(name) => name.to_string().into(),
                None => t!("controls.chapter", chapter = i + 1).into(),
            };
            let detail = if added {
                format!(
                    "{} · {}",
                    super::disc_picker::format_length(start),
                    t!("video_menu.added")
                )
            } else {
                super::disc_picker::format_length(start)
            };
            track_choice(
                ("vm-chapter", i).into(),
                label,
                Some(detail.into()),
                model.current_chapter == Some(i),
                true,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.close_video_menu(cx);
                view.go_to_chapter(start, cx);
            }))
            .when(added, |d| {
                d.child(
                    div()
                        .id(("vm-chapter-rename", i))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .text_color(colors().muted)
                        .hover(|s| s.bg(colors().control).text_color(colors().text))
                        .tooltip(super::overlay::tooltip(t!("video_menu.rename_chapter")))
                        .child("✎")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.close_video_menu(cx);
                            view.open_rename_chapter(start, window, cx);
                        })),
                )
                .child(
                    div()
                        .id(("vm-chapter-remove", i))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .text_color(colors().muted)
                        .hover(|s| s.bg(colors().control).text_color(colors().text))
                        .tooltip(super::overlay::tooltip(t!("video_menu.remove_chapter")))
                        .child("×")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            // Not the row's click: the menu stays open.
                            cx.stop_propagation();
                            view.remove_chapter(start, cx);
                        })),
                )
            })
            .into_any_element()
        })
        .collect();
    if rows.is_empty() {
        rows.push(waiting_row(t!("video_menu.no_chapters").into()));
    }
    rows.push(separator());
    rows.push(
        track_choice(
            "vm-add-chapter".into(),
            t!("video_menu.add_chapter").into(),
            None,
            false,
            model.can_add_chapter,
        )
        .when(model.can_add_chapter, |d| {
            d.on_click(cx.listener(|view, _, window, cx| {
                view.close_video_menu(cx);
                view.open_add_chapter(window, cx);
            }))
        })
        .into_any_element(),
    );
    submenu(
        "vm-chapters",
        t!("video_menu.chapters").into(),
        TRACKS_W,
        VideoSub::Chapters,
        model.playing,
        model,
        rows,
        cx,
    )
}

/// A main-menu row opening `sub`: `rows` beside it (scrolling if long).
#[allow(clippy::too_many_arguments)]
fn submenu(
    id: &'static str,
    label: SharedString,
    width: f32,
    sub: VideoSub,
    enabled: bool,
    model: &VideoMenuModel,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let open = enabled && model.sub.top() == sub;
    let row = submenu_row(id, label, open, enabled).when(enabled, |d| {
        d.on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
            // Not when one of its own submenus is open.
            if *hovered && view.video_sub().top() != sub {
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
                MENU_W,
                SharedString::from(format!("{id}-list")),
                width,
                rows,
                2,
            ))
        })
        .child(row)
        .into_any_element()
}

/// "Track ›" in a submenu: `rows` (tracks) beside it.
fn nested_row(
    id: &'static str,
    sub: VideoSub,
    enabled: bool,
    model: &VideoMenuModel,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let open = enabled && model.sub == sub;
    let row = submenu_row(id, t!("video_menu.track").into(), open, enabled).when(enabled, |d| {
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
                SUB_W,
                SharedString::from(format!("{id}-list")),
                TRACKS_W,
                rows,
                3,
            ))
        })
        .child(row)
        .into_any_element()
}

/// A submenu `w` wide beside the menu `parent_w` wide that holds the row
/// it hangs from, its first row level with that one; it scrolls when
/// there are many rows.
fn scrolling_beside(
    parent_w: f32,
    id: SharedString,
    w: f32,
    rows: Vec<AnyElement>,
    priority: usize,
) -> impl IntoElement {
    deferred(
        anchored()
            .offset(point(px(parent_w - MENU_PAD), px(-MENU_PAD - 1.)))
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
    .with_priority(priority)
}

/// A choice: its name, a muted detail on the right (number, codec, time),
/// ticked if it's in use, greyed out if it can't be chosen now.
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
        .map(|d| {
            if checked {
                d.menu_item_check(label.clone(), true)
            } else {
                d.menu_item(label.clone())
            }
        })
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
