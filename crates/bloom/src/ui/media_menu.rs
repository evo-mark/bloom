//! The media popover, opened from the controller's Audio and Subtitles
//! buttons: tabs for Video (stream info), Audio (disc tracks + a secondary
//! audio file with offset/volume) and Subtitles (disc tracks, files,
//! OpenSubtitles).

use std::borrow::Cow;

use rust_i18n::t;
use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Context, Div, ElementId, SharedString, Stateful,
    anchored, deferred, div, ease_out_quint, point, prelude::*, px, relative,
};

use super::PlayerView;
use super::inertia::{Inertial, ScrollArea};
use super::overlay::card;
use super::theme::colors;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MediaTab {
    Video,
    Audio,
    Subtitles,
}

impl MediaTab {
    const ALL: [Self; 3] = [Self::Video, Self::Audio, Self::Subtitles];

    fn index(self) -> usize {
        self as usize
    }

    fn id(self) -> &'static str {
        match self {
            Self::Video => "media-tab-video",
            Self::Audio => "media-tab-audio",
            Self::Subtitles => "media-tab-subtitles",
        }
    }

    fn label(self) -> Cow<'static, str> {
        match self {
            Self::Video => t!("media.video"),
            Self::Audio => t!("media.audio"),
            Self::Subtitles => t!("media.subtitles"),
        }
    }
}

/// Which controller button the popover hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MediaAnchor {
    Audio,
    Subtitles,
}

/// One selectable subtitle entry.
pub(super) struct SubtitleChoice {
    pub label: SharedString,
    /// Muted text on the right (e.g. "#3", "Text").
    pub detail: Option<SharedString>,
    pub checked: bool,
    pub pick: SubtitlePick,
    /// The disc allows choosing it now.
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SubtitlePick {
    Off,
    Disc(u32),
    External,
}

/// One disc audio track.
pub(super) struct AudioChoice {
    pub number: u32,
    pub label: SharedString,
    pub detail: SharedString,
    pub checked: bool,
    /// The disc allows switching audio now.
    pub enabled: bool,
}

/// The loaded secondary audio file and its mix.
pub(super) struct SecondaryView {
    pub name: SharedString,
    pub gain: f32,
    pub offset_ms: i64,
}

/// Everything the popover shows.
pub(super) struct MediaMenuModel {
    pub tab: MediaTab,
    /// The tab just switched away from, and a counter that changes on every
    /// switch (so each switch restarts the slide).
    pub transition: Option<(MediaTab, usize)>,
    pub video: Vec<(SharedString, SharedString)>,
    pub audio: Vec<AudioChoice>,
    pub secondary: Option<SecondaryView>,
    pub subtitles: Vec<SubtitleChoice>,
}

/// Popover anchored above a controller button, right-aligned with it.
pub(super) fn popover(
    model: MediaMenuModel,
    button_width: f32,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let to = model.tab.index() as f32;
    let tab_count = MediaTab::ALL.len() as f32;
    // Underline under the active tab; slides over from the previous one.
    let underline = div()
        .absolute()
        .bottom_0()
        .h(px(2.))
        .w(relative(1. / tab_count))
        .rounded_full()
        .bg(colors().highlight);
    let underline = match model.transition {
        Some((from, generation)) => {
            let from = from.index() as f32;
            underline
                .left(relative(from / tab_count))
                .with_animation(
                    ElementId::NamedInteger("media-underline".into(), generation as u64),
                    slide(),
                    move |d, t| d.left(relative((from + (to - from) * t) / tab_count)),
                )
                .into_any_element()
        }
        None => underline.left(relative(to / tab_count)).into_any_element(),
    };
    let tabs = div()
        .px_2()
        .pt_1()
        .border_b_1()
        .border_color(colors().border)
        .child(
            div()
                .relative()
                .flex()
                .children(MediaTab::ALL.map(|t| {
                    let active = t == model.tab;
                    div()
                        .id(t.id())
                        .flex_1()
                        .flex()
                        .justify_center()
                        .pt_1p5()
                        .pb(px(6.))
                        .text_sm()
                        .cursor_pointer()
                        .map(|d| {
                            if active {
                                d.text_color(colors().text)
                            } else {
                                d.text_color(colors().muted)
                                    .hover(|s| s.text_color(colors().text))
                            }
                        })
                        .child(t.label())
                        .on_click(cx.listener(move |view, _, _, cx| view.set_media_tab(t, cx)))
                }))
                .child(underline),
        );

    let body = match model.tab {
        MediaTab::Video => video_tab(model.video),
        MediaTab::Audio => audio_tab(model.audio, model.secondary, cx),
        MediaTab::Subtitles => subtitles_tab(model.subtitles, cx),
    };
    // The new tab's content slides in from the side of the tab it replaces
    // (from the right when moving right) and fades up.
    let body = match model.transition {
        Some((from, generation)) => {
            let dx = if model.tab.index() > from.index() {
                40.
            } else {
                -40.
            };
            div()
                .relative()
                .child(body)
                .with_animation(
                    ElementId::NamedInteger("media-body".into(), generation as u64),
                    slide(),
                    move |d, t| d.left(px(dx * (1. - t))).opacity(t),
                )
                .into_any_element()
        }
        None => body,
    };

    deferred(
        anchored()
            .anchor(Anchor::BottomRight)
            .offset(point(px(button_width), px(-8.)))
            .snap_to_window()
            .child(
                card("media-menu")
                    .w(px(300.))
                    .flex_col()
                    .text_color(colors().text)
                    .child(tabs)
                    .child(body),
            ),
    )
    .with_priority(1)
    .into_any_element()
}

fn slide() -> Animation {
    Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint())
}

fn video_tab(info: Vec<(SharedString, SharedString)>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .map(|d| {
            if info.is_empty() {
                d.child(
                    div()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("media.no_video_info")),
                )
            } else {
                d.children(info.into_iter().map(|(k, v)| {
                    div()
                        .flex()
                        .text_sm()
                        .child(
                            div()
                                .w(px(96.))
                                .flex_none()
                                .text_color(colors().muted)
                                .child(k),
                        )
                        .child(div().flex_1().child(v))
                }))
            }
        })
        .into_any_element()
}

fn audio_tab(
    tracks: Vec<AudioChoice>,
    secondary: Option<SecondaryView>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let tracks: Vec<AnyElement> = tracks
        .into_iter()
        .map(|t| {
            let n = t.number;
            row(t.label, Some(t.detail), t.checked, t.enabled)
                .id(("audio-track", n as usize))
                .when(t.enabled, |d| {
                    d.on_click(cx.listener(move |view, _, _, cx| view.pick_audio(n, cx)))
                })
                .into_any_element()
        })
        .collect();
    let has_tracks = !tracks.is_empty();

    let secondary = match secondary {
        None => row(t!("media.add_audio_file").into(), None, false, true)
            .id("secondary-add")
            .on_click(cx.listener(|view, _, _, cx| view.add_secondary_audio(cx)))
            .into_any_element(),
        Some(s) => div()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm()
                            .truncate()
                            .child(s.name),
                    )
                    .child(
                        small_button("secondary-remove", t!("common.remove")).on_click(
                            cx.listener(|view, _, _, cx| view.remove_secondary_audio(cx)),
                        ),
                    ),
            )
            .child(stepper(
                "offset",
                t!("media.offset"),
                format_offset(s.offset_ms),
                &[("−1s", -1000), ("−0.1", -100), ("+0.1", 100), ("+1s", 1000)],
                |view, delta, cx| view.nudge_secondary_offset(delta, cx),
                cx,
            ))
            .child(stepper(
                "volume",
                t!("media.volume"),
                format!("{:.0}%", s.gain * 100.0),
                &[("−", -10), ("+", 10)],
                |view, delta, cx| view.nudge_secondary_volume(delta, cx),
                cx,
            ))
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .child(section(t!("media.disc_audio")))
        .child(
            div()
                .id("audio-list")
                .max_h(px(220.))
                .overflow_y_scroll()
                .inertial(ScrollArea::AudioTracks, cx)
                .flex()
                .flex_col()
                .px_1()
                .map(|d| {
                    if has_tracks {
                        d.children(tracks)
                    } else {
                        d.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_sm()
                                .text_color(colors().muted)
                                .child(t!("media.no_audio_tracks")),
                        )
                    }
                }),
        )
        .child(div().mx_1().my_1().h(px(1.)).bg(colors().border))
        .child(section(t!("media.secondary_audio")))
        .child(div().px_1().pb_2().child(secondary))
        .into_any_element()
}

fn subtitles_tab(choices: Vec<SubtitleChoice>, cx: &mut Context<PlayerView>) -> AnyElement {
    let items: Vec<AnyElement> = choices
        .into_iter()
        .map(|c| {
            let pick = c.pick;
            let separated = pick == SubtitlePick::External;
            row(c.label, c.detail, c.checked, c.enabled)
                .id(SharedString::from(format!("sub-{pick:?}")))
                .when(separated, |d| d.mt_1())
                .when(c.enabled, |d| {
                    d.on_click(cx.listener(move |view, _, _, cx| view.pick_subtitle(pick, cx)))
                })
                .into_any_element()
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id("subtitle-list")
                .max_h(px(260.))
                .overflow_y_scroll()
                .inertial(ScrollArea::SubtitleTracks, cx)
                .flex()
                .flex_col()
                .px_1()
                .pt_1()
                .children(items),
        )
        .child(div().mx_1().my_1().h(px(1.)).bg(colors().border))
        .child(
            div()
                .px_1()
                .pb_1()
                .child(
                    row(t!("media.open_subtitle_file").into(), None, false, true)
                        .id("sub-add")
                        .on_click(cx.listener(|view, _, _, cx| view.add_external_subtitles(cx))),
                )
                .child(
                    row(t!("media.search_opensubtitles").into(), None, false, true)
                        .id("sub-search")
                        .on_click(
                            cx.listener(|view, _, window, cx| view.open_opensubtitles(window, cx)),
                        ),
                ),
        )
        .into_any_element()
}

fn section(title: Cow<'static, str>) -> Div {
    div()
        .px_3()
        .pt_2()
        .pb_1()
        .text_xs()
        .text_color(colors().muted)
        .child(title)
}

/// A label, its value, and −/+ buttons that adjust it by fixed steps.
fn stepper(
    id: &'static str,
    label: Cow<'static, str>,
    value: String,
    steps: &[(&'static str, i64)],
    on_step: fn(&mut PlayerView, i64, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_sm()
        .child(
            div()
                .w(px(56.))
                .flex_none()
                .text_color(colors().muted)
                .child(label),
        )
        .child(div().flex_1().child(value))
        .children(steps.iter().map(|&(text, delta)| {
            small_button(SharedString::from(format!("{id}-{text}")), text.into())
                .on_click(cx.listener(move |view, _, _, cx| on_step(view, delta, cx)))
        }))
}

fn small_button(id: impl Into<SharedString>, label: Cow<'static, str>) -> Stateful<Div> {
    div()
        .id(id.into())
        .px_1p5()
        .py(px(1.))
        .rounded_sm()
        .text_xs()
        .cursor_pointer()
        .bg(colors().control)
        .hover(|s| s.bg(colors().hover).text_color(colors().text))
        .child(label)
}

/// "+5.0 s" / "−0.3 s" / "0.0 s".
pub(super) fn format_offset(ms: i64) -> String {
    let sign = match ms.signum() {
        1 => "+",
        -1 => "−",
        _ => "",
    };
    format!("{sign}{:.1} s", ms.unsigned_abs() as f64 / 1000.0)
}

/// A choice in a list; greyed out (and not clickable) unless `enabled`.
fn row(label: SharedString, detail: Option<SharedString>, checked: bool, enabled: bool) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .map(|d| {
            if enabled {
                d.cursor_pointer().hover(|s| s.bg(colors().hover))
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
        .children(detail.map(|d| {
            div()
                .flex_none()
                .text_xs()
                .text_color(colors().muted)
                .child(d)
        }))
}

/// "English" for "eng"; falls back to the code itself.
pub(super) fn language_name(code: &str) -> String {
    let code = code.trim().to_ascii_lowercase();
    isolang::Language::from_639_3(&code)
        .or_else(|| isolang::Language::from_639_1(&code))
        .map(|l| l.to_name().to_string())
        .unwrap_or_else(|| {
            if code.is_empty() {
                t!("common.unknown").into_owned()
            } else {
                code.to_uppercase()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_names() {
        assert_eq!(language_name("eng"), "English");
        assert_eq!(language_name("FRA"), "French");
        assert_eq!(language_name("de"), "German");
        assert_eq!(language_name("qqq"), "QQQ");
        assert_eq!(language_name(""), "Unknown");
    }

    #[test]
    fn offsets() {
        assert_eq!(format_offset(5000), "+5.0 s");
        assert_eq!(format_offset(-300), "−0.3 s");
        assert_eq!(format_offset(0), "0.0 s");
    }
}
