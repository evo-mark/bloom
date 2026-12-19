//! "Open Disc": the discs in this computer's drives, as cards with their
//! cover art and what's on them, in place of a file dialog.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bloom_engine::PlaybackPosition;
use gpui::{
    AnyElement, Context, Div, ObjectFit, SharedString, Stateful, div, img, prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea};
use super::media_menu::language_name;
use super::overlay::{backdrop, card, text_button};
use super::player::format_time;
use super::theme::colors;
use crate::disc_probe::{Decryption, DiscSummary, Menus};
use crate::drives::{self, Drive, Media, OtherKind};

/// The open "Open Disc" dialog.
#[derive(Debug, Default)]
pub(super) struct DiscPicker {
    pub drives: Vec<Drive>,
    /// Drives whose tray is being opened.
    pub ejecting: HashSet<PathBuf>,
    /// The Disc ID just copied, while its button says "Copied".
    pub copied_id: Option<String>,
    /// "Key added", shown on that drive's card.
    pub key_notice: Option<(PathBuf, SharedString)>,
}

/// What's known about the disc in a drive (kept while Bloom runs, so the
/// dialog opens instantly the next time).
#[derive(Debug, Clone)]
pub(super) enum Probe {
    Reading,
    Ready(Arc<DiscSummary>),
    Failed(SharedString),
}

/// Probes by drive, with the label of the disc they describe.
pub(super) type Probes = HashMap<PathBuf, (Option<String>, Probe)>;

/// Everything the dialog shows, gathered by the player.
pub(super) struct PickerModel<'a> {
    pub picker: &'a DiscPicker,
    pub probes: &'a Probes,
    /// The drive playing now, if any.
    pub playing: Option<&'a PathBuf>,
    /// Where each drive's disc was left, from the history.
    pub resume: HashMap<PathBuf, PlaybackPosition>,
}

/// Cover art size (16:9, as Blu-ray artwork is).
const ART_W: f32 = 288.;
const ART_H: f32 = 162.;
/// Audio languages listed before "+N more".
const AUDIO_SHOWN: usize = 3;

pub(super) fn dialog(model: PickerModel<'_>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let header = div()
        .flex()
        .items_center()
        .gap_3()
        .px_6()
        .pt_5()
        .pb_4()
        .border_b_1()
        .border_color(colors().border)
        .child(
            svg()
                .path("icons/disc.svg")
                .size(px(22.))
                .text_color(colors().accent),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(div().text_lg().child(t!("discs.title")))
                .child(
                    div()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("discs.subtitle")),
                ),
        )
        .child(
            div()
                .id("discs-close")
                .p_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(colors().hover))
                .child(
                    svg()
                        .path("icons/x.svg")
                        .size(px(16.))
                        .text_color(colors().muted),
                )
                .on_click(cx.listener(|view, _, _, cx| view.close_disc_picker(cx))),
        );

    let cards: Vec<AnyElement> = model
        .picker
        .drives
        .iter()
        .map(|drive| drive_card(drive, &model, cx))
        .collect();
    let body = div()
        .id("discs-list")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_4()
        .p_6()
        .map(|d| {
            if cards.is_empty() {
                d.child(no_drives())
            } else {
                d.children(cards)
            }
        })
        .inertial(ScrollArea::Discs, cx);

    let footer = div()
        .flex()
        .justify_between()
        .items_center()
        .px_6()
        .py_3()
        .border_t_1()
        .border_color(colors().border)
        .child(
            div()
                .text_xs()
                .text_color(colors().faint)
                .child(t!("discs.watching")),
        )
        .child(
            text_button("discs-folder", t!("discs.open_folder")).on_click(cx.listener(
                |view, _, _, cx| {
                    view.close_disc_picker(cx);
                    view.prompt_open(cx);
                },
            )),
        );

    backdrop(
        "discs-backdrop",
        true,
        |view, cx| view.close_disc_picker(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("discs-card")
            .dialog(t!("discs.title"))
            .w(px(780.))
            .max_w(gpui::relative(0.95))
            .max_h(gpui::relative(0.9))
            .flex_col()
            .child(header)
            .child(body)
            .child(footer),
    )
}

fn no_drives() -> impl IntoElement {
    div()
        .py_10()
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .child(
            svg()
                .path("icons/disc.svg")
                .size(px(48.))
                .text_color(colors().faint),
        )
        .child(div().text_color(colors().text).child(t!("discs.no_drives")))
        .child(
            div()
                .text_sm()
                .text_color(colors().muted)
                .child(t!("discs.no_drives_detail")),
        )
}

fn drive_card(drive: &Drive, model: &PickerModel<'_>, cx: &mut Context<PlayerView>) -> AnyElement {
    let ejecting = model.picker.ejecting.contains(&drive.device);
    match &drive.media {
        Media::BluRay { label } | Media::Dvd { label } => {
            let probe = model
                .probes
                .get(&drive.device)
                .filter(|(l, _)| l == label)
                .map(|(_, p)| p);
            blu_ray_card(drive, label.as_deref(), probe, model, ejecting, cx).into_any_element()
        }
        Media::Empty => small_card(drive, t!("discs.empty").into(), None, ejecting, cx),
        Media::AudioCd { .. } => small_card(drive, t!("discs.audio_cd").into(), None, ejecting, cx),
        Media::Other { kind } => {
            let what = match kind {
                OtherKind::Cd => t!("discs.cd"),
                OtherKind::Unknown => t!("discs.other"),
            };
            small_card(
                drive,
                what.into(),
                Some(t!("discs.bluray_only").into()),
                ejecting,
                cx,
            )
        }
    }
}

/// A drive without a Blu-ray: one line, and a button to open the tray.
fn small_card(
    drive: &Drive,
    title: SharedString,
    detail: Option<SharedString>,
    ejecting: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_4()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .border_dashed()
        .child(
            div()
                .size(px(48.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(colors().control)
                .child(
                    svg()
                        .path("icons/disc.svg")
                        .size(px(24.))
                        .text_color(colors().faint),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(title)
                .children(detail.map(|d| div().text_sm().text_color(colors().muted).child(d)))
                .child(drive_line(drive)),
        )
        .child(eject_button(drive, ejecting, cx))
        .into_any_element()
}

fn blu_ray_card(
    drive: &Drive,
    label: Option<&str>,
    probe: Option<&Probe>,
    model: &PickerModel<'_>,
    ejecting: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let summary = match probe {
        Some(Probe::Ready(s)) => Some(s.clone()),
        _ => None,
    };
    let playing = model.playing == Some(&drive.device);
    let resume = model.resume.get(&drive.device).copied();
    let fallback_name = label
        .map(drives::title_case)
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| t!("discs.untitled").into_owned());
    let name: SharedString = summary
        .as_ref()
        .and_then(|s| s.title.clone())
        .unwrap_or(fallback_name)
        .into();

    let details: AnyElement = match probe {
        Some(Probe::Ready(s)) => {
            details(s, &drive.device, &name, model.picker, cx).into_any_element()
        }
        Some(Probe::Failed(e)) => status_line(
            "icons/warning.svg",
            t!("discs.read_failed", error = e).into(),
            colors().error,
        )
        .into_any_element(),
        // A playing drive isn't read again (see `refresh_disc_picker`).
        None if playing => div()
            .text_sm()
            .text_color(colors().muted)
            .child(t!("discs.playing_badge"))
            .into_any_element(),
        Some(Probe::Reading) | None => div()
            .text_sm()
            .text_color(colors().muted)
            .child(t!("discs.reading"))
            .into_any_element(),
    };

    let device = drive.device.clone();
    let play_label: SharedString = if playing {
        t!("discs.playing_now").into()
    } else {
        t!("discs.play").into()
    };
    let play = div()
        .id(SharedString::from(format!(
            "discs-play-{}",
            drive.device.display()
        )))
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(
            svg()
                .path("icons/play.svg")
                .size(px(12.))
                .text_color(colors().on_accent),
        )
        .child(play_label)
        .on_click(cx.listener(move |view, _, _, cx| view.play_from_picker(&device, None, cx)));
    let resume_button = resume.filter(|_| !playing).map(|p| {
        let device = drive.device.clone();
        secondary_button(
            format!("discs-resume-{}", drive.device.display()),
            "icons/history.svg",
            t!("discs.resume", time = format_time(p.time)).into(),
        )
        .on_click(cx.listener(move |view, _, _, cx| view.play_from_picker(&device, Some(p), cx)))
    });

    let info = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xl().line_height(px(26.)).child(name))
                .children(summary.as_ref().and_then(|s| s.set).map(|(n, of)| {
                    div().text_sm().text_color(colors().muted).child(t!(
                        "discs.set",
                        number = n,
                        count = of
                    ))
                })),
        )
        .children(summary.as_ref().map(|s| chips(s)))
        .child(details)
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .items_end()
                .gap_2()
                .child(div().flex_1().min_w(px(0.)).child(drive_line(drive)))
                .child(eject_button(drive, ejecting, cx))
                .children(resume_button)
                .child(play),
        );

    div()
        .flex()
        .rounded_lg()
        .overflow_hidden()
        .bg(colors().background)
        .border_1()
        .border_color(if playing {
            colors().accent
        } else {
            colors().border
        })
        .child(artwork(summary.as_deref(), probe, playing))
        .child(info)
}

/// The disc's cover art, or a placeholder disc while reading / without art.
/// Badged with the format (and "playing" for the drive that's playing).
fn artwork(
    summary: Option<&DiscSummary>,
    probe: Option<&Probe>,
    playing: bool,
) -> impl IntoElement {
    let reading = matches!(probe, Some(Probe::Reading)) || (probe.is_none() && !playing);
    let image = summary.and_then(|s| s.artwork.clone());
    let badge = summary.map(|s| {
        let text = if s.dvd {
            t!("discs.dvd")
        } else if s.uhd {
            t!("discs.uhd")
        } else {
            t!("discs.bluray")
        };
        div()
            .absolute()
            .top_2()
            .left_2()
            .px_2()
            .py_0p5()
            .rounded_md()
            .text_xs()
            .bg(if s.uhd {
                colors().accent
            } else {
                colors().video_button
            })
            .text_color(if s.uhd {
                colors().on_accent
            } else {
                colors().on_video
            })
            .child(text)
    });
    let playing_badge = playing.then(|| {
        div()
            .absolute()
            .bottom_2()
            .left_2()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_md()
            .text_xs()
            .bg(colors().video_button)
            .text_color(colors().on_video)
            .child(
                svg()
                    .path("icons/play.svg")
                    .size(px(9.))
                    .text_color(colors().on_video),
            )
            .child(t!("discs.playing_badge"))
    });

    div()
        .relative()
        .flex_none()
        .w(px(ART_W))
        .min_h(px(ART_H))
        .bg(colors().video)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match image {
            Some(image) => d.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            ),
            None => d.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path("icons/disc.svg")
                            .size(px(56.))
                            .text_color(colors().video_button_hover),
                    )
                    .when(reading, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(colors().on_video)
                                .child(t!("discs.reading_short")),
                        )
                    }),
            ),
        })
        .children(badge)
        .children(playing_badge)
}

/// Format and feature chips: 4K UHD / Blu-ray, 3D, menus, titles.
fn chips(s: &DiscSummary) -> impl IntoElement {
    let mut items: Vec<(SharedString, bool)> = Vec::new();
    if s.content_3d {
        items.push((t!("discs.chip_3d").into(), false));
    }
    match s.menus {
        Menus::Java { .. } => items.push((t!("discs.chip_java_menus").into(), false)),
        Menus::Standard => items.push((t!("discs.chip_menus").into(), false)),
        Menus::None => items.push((t!("discs.chip_no_menus").into(), false)),
    }
    if s.title_count > 1 {
        items.push((t!("discs.chip_titles", count = s.title_count).into(), false));
    }
    div()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .children(items.into_iter().map(|(text, _)| {
            div()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .bg(colors().control)
                .text_color(colors().muted)
                .child(text)
        }))
}

/// Length, video, audio, subtitles and decryption, one icon line each.
fn details(
    s: &DiscSummary,
    device: &Path,
    name: &SharedString,
    picker: &DiscPicker,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let mut lines: Vec<AnyElement> = Vec::new();
    if let Some(main) = &s.main {
        let mut length = format_length(main.duration);
        if main.chapters > 1 {
            length = t!(
                "discs.length_chapters",
                length = length,
                count = main.chapters
            )
            .into();
        }
        lines.push(fact("icons/clock.svg", length.into()));
        if let Some(v) = &main.video {
            let parts: Vec<&str> = [Some(short_codec(v.codec())), v.resolution(), v.frame_rate()]
                .into_iter()
                .flatten()
                .collect();
            lines.push(fact("icons/film.svg", parts.join(" · ").into()));
        }
        if !main.audio.is_empty() {
            lines.push(fact("icons/audio.svg", audio_summary(&main.audio).into()));
        }
        if !main.subtitles.is_empty() {
            let names: Vec<String> = main.subtitles.iter().map(|l| language_name(l)).collect();
            lines.push(fact("icons/subtitles.svg", names.join(", ").into()));
        }
    }
    lines.push(decryption_line(s).into_any_element());
    if let Some((_, notice)) = picker.key_notice.as_ref().filter(|(d, _)| d == device) {
        lines.push(
            div()
                .text_sm()
                .text_color(colors().success)
                .child(notice.clone())
                .into_any_element(),
        );
    }
    // Without a key, the Disc ID is what to look the disc up by, and a key
    // the user has can be added for it.
    if let (Decryption::NoKeys(_), Some(id)) = (s.decryption, &s.disc_id) {
        let copied = picker.copied_id.as_ref() == Some(id);
        lines.push(disc_id_line(id, copied, device, name, cx).into_any_element());
    }
    if let Menus::Java { java: false } = s.menus {
        lines.push(
            status_line(
                "icons/warning.svg",
                t!("discs.needs_java").into(),
                colors().muted,
            )
            .into_any_element(),
        );
    }
    div().flex().flex_col().gap_1p5().children(lines)
}

fn decryption_line(s: &DiscSummary) -> impl IntoElement {
    let (icon, text, color) = if s.bdplus_unsupported {
        ("icons/warning.svg", t!("discs.bdplus"), colors().error)
    } else {
        match s.decryption {
            Decryption::None => ("icons/shield.svg", t!("discs.unencrypted"), colors().muted),
            Decryption::Ready if s.dvd => {
                ("icons/shield.svg", t!("discs.css_ready"), colors().success)
            }
            Decryption::Ready => ("icons/shield.svg", t!("discs.keys_ready"), colors().success),
            Decryption::NoLibrary if s.dvd => (
                "icons/warning.svg",
                t!("discs.no_libdvdcss"),
                colors().error,
            ),
            Decryption::NoLibrary => ("icons/warning.svg", t!("discs.no_libaacs"), colors().error),
            Decryption::NoKeys(_) => ("icons/warning.svg", t!("discs.no_keys"), colors().error),
        }
    };
    status_line(icon, text.into(), color)
}

/// The disc's AACS Disc ID, with buttons to copy it and to add a key.
fn disc_id_line(
    id: &str,
    copied: bool,
    device: &Path,
    name: &SharedString,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let value = id.to_owned();
    let (device, disc_id, title) = (device.to_path_buf(), id.to_owned(), name.to_string());
    let (icon, label) = if copied {
        ("icons/check.svg", t!("discs.copied"))
    } else {
        ("icons/copy.svg", t!("discs.copy"))
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(colors().muted)
        .child(div().flex_none().child(t!("discs.disc_id")))
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .text_color(colors().text)
                .child(id.to_owned()),
        )
        .child(
            secondary_button(format!("discs-copy-{id}"), icon, label.into()).when(!copied, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| view.copy_disc_id(&value, cx)))
            }),
        )
        .child(
            secondary_button(
                format!("discs-add-key-{id}"),
                "icons/shield.svg",
                t!("add_key.button").into(),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_add_key(device.clone(), disc_id.clone(), title.clone(), window, cx)
            })),
        )
}

/// An icon and a line of text, both in `color`.
fn status_line(icon: &'static str, text: SharedString, color: gpui::Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(color)
        .child(svg().path(icon).size(px(14.)).flex_none().text_color(color))
        .child(text)
}

/// A muted icon and a line of detail.
fn fact(icon: &'static str, text: SharedString) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap_2()
        .text_sm()
        .child(
            // Level with the first line when the text wraps.
            div().h(px(20.)).flex().items_center().child(
                svg()
                    .path(icon)
                    .size(px(14.))
                    .flex_none()
                    .text_color(colors().muted),
            ),
        )
        .child(div().min_w(px(0.)).child(text))
        .into_any_element()
}

/// Make, model and device node of a drive.
fn drive_line(drive: &Drive) -> impl IntoElement {
    let mut parts = Vec::new();
    if let Some(m) = &drive.model {
        parts.push(m.clone());
    }
    parts.push(drive.device.display().to_string());
    div()
        .text_xs()
        .text_color(colors().faint)
        .truncate()
        .child(parts.join(" · "))
}

fn eject_button(drive: &Drive, ejecting: bool, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let device = drive.device.clone();
    secondary_button(
        format!("discs-eject-{}", drive.device.display()),
        "icons/eject.svg",
        if ejecting {
            t!("discs.ejecting").into()
        } else {
            t!("discs.eject").into()
        },
    )
    .when(!ejecting, |d| {
        d.on_click(cx.listener(move |view, _, _, cx| view.eject_drive(&device, cx)))
    })
}

fn secondary_button(id: String, icon: &'static str, label: SharedString) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().control)
        .hover(|s| s.bg(colors().hover))
        .child(svg().path(icon).size(px(14.)).text_color(colors().text))
        .child(label)
}

/// "2 h 36 min".
pub(super) fn format_length(d: Duration) -> String {
    let mins = (d.as_secs() + 30) / 60;
    if mins >= 60 {
        t!(
            "discs.hours_minutes",
            hours = mins / 60,
            minutes = mins % 60
        )
        .into_owned()
    } else {
        t!("discs.minutes", minutes = mins).into_owned()
    }
}

/// "H.265 / HEVC" → "HEVC".
fn short_codec(codec: &'static str) -> &'static str {
    codec.rsplit(" / ").next().unwrap_or(codec)
}

/// One entry per language, with its first (usually best) track's codec:
/// "English (Dolby TrueHD), French (DTS-HD MA) +1 more".
fn audio_summary(tracks: &[bloom_disc::AudioTrack]) -> String {
    let mut languages: Vec<(&str, &bloom_disc::AudioTrack)> = Vec::new();
    for t in tracks {
        if !languages.iter().any(|(l, _)| *l == t.language) {
            languages.push((&t.language, t));
        }
    }
    let shown: Vec<String> = languages
        .iter()
        .take(AUDIO_SHOWN)
        .map(|(l, t)| format!("{} ({})", language_name(l), t.codec()))
        .collect();
    let mut text = shown.join(", ");
    if languages.len() > AUDIO_SHOWN {
        text.push(' ');
        text.push_str(&t!("discs.more", count = languages.len() - AUDIO_SHOWN));
    }
    text
}
