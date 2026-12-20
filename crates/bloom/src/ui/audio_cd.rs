//! The Audio CD page (in the sidebar while a CD's in a drive): the disc's
//! tracks, to play, and importing it to the music library (as FLAC or
//! MP3).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{
    AnyElement, ClickEvent, Context, ElementId, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, anchored, deferred, div, prelude::*, px, relative, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, row_click, with_menu_key};
use super::inertia::{Inertial, ScrollArea};
use super::music::{art, duration, tracks};
use super::overlay::{backdrop, card, explanation, secondary_button, text_button};
use super::theme::colors;
use super::video_menu::item;
use crate::audio_cd::{AudioCd, TrackCheck};

/// The cover's size.
const COVER: f32 = 200.;
/// Space round the page.
const PAD: f32 = 32.;

/// A disc being imported.
pub(super) struct CdImport {
    pub device: PathBuf,
    /// The album's folder.
    pub folder: PathBuf,
    /// The tracks being imported (indexes), in order.
    pub indexes: Vec<usize>,
    pub phase: ImportPhase,
    /// The track being read (an index into those the phase reads), and
    /// how far through it is.
    pub track: usize,
    pub fraction: f32,
    pub tracks: usize,
    /// How many tracks the disc has.
    pub tracks_on_disc: usize,
    /// The whole disc is being imported (though silent tracks may be left
    /// out).
    pub whole: bool,
    pub cancel: Arc<AtomicBool>,
}

/// What an import is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ImportPhase {
    /// Asking AccurateRip about the disc.
    Preparing,
    /// Reading a track to find the drive's read offset.
    FindingOffset,
    /// Reading every track to find any that are silent all through.
    FindingSilence,
    /// Ripping every track.
    Ripping,
    /// Reading these tracks (indexes) again with error correction: they
    /// didn't match AccurateRip when read fast.
    Rereading(Vec<usize>),
}

impl CdImport {
    /// How far through the phase (0..=1); `None` while there's no telling.
    fn overall(&self) -> Option<f32> {
        let count = match &self.phase {
            ImportPhase::Preparing | ImportPhase::FindingOffset => return None,
            ImportPhase::FindingSilence => self.tracks_on_disc,
            ImportPhase::Ripping => self.tracks,
            ImportPhase::Rereading(again) => again.len(),
        };
        Some(((self.track as f32 + self.fraction) / count.max(1) as f32).clamp(0., 1.))
    }
}

/// What the import thread says.
pub(super) enum ImportEvent {
    Phase(ImportPhase),
    /// The phase's track `.0` (an index into those it reads), this far
    /// through.
    Progress(usize, f32),
    /// Track `.0` (an index) is in place, and checked out like this.
    Checked(usize, TrackCheck),
    /// The drive's read offset was found.
    Offset(i32),
    /// What's ripped, now the silent tracks are known: each file's first
    /// track (indexes).
    Planned(Vec<usize>),
    Done(Result<(), String>),
}

pub(super) struct CdModel<'a> {
    pub cd: &'a AudioCd,
    /// The song playing, if any.
    pub playing: Option<&'a Path>,
    /// This disc being imported.
    pub import: Option<&'a CdImport>,
    /// The tracks selected (indexes).
    pub selected: &'a BTreeSet<usize>,
}

/// The right-click menu for the selected tracks.
pub(super) struct CdMenu {
    /// Its top left corner (window coordinates).
    pub at: Point<Pixels>,
}

/// The album's name, or "Audio CD" if it's not known.
pub(super) fn album_name(cd: &AudioCd) -> String {
    cd.release
        .as_ref()
        .map(|r| r.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| t!("cd.unknown_album").into_owned())
}

/// The album's artist, or "Unknown artist".
pub(super) fn artist_name(cd: &AudioCd) -> String {
    cd.release
        .as_ref()
        .map(|r| r.artist.clone())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| t!("cd.unknown_artist").into_owned())
}

/// Track `i`'s title, or "Track 3".
pub(super) fn track_title(cd: &AudioCd, i: usize) -> String {
    cd.title(i).map(str::to_string).unwrap_or_else(|| {
        let n = cd.tracks.get(i).map_or(i + 1, |t| usize::from(t.number));
        t!("cd.track", n = n).into_owned()
    })
}

/// A button in the accent colour, for the page's main action.
fn primary_button(
    id: &'static str,
    icon: &'static str,
    label: SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
                .path(icon)
                .size(px(14.))
                .text_color(colors().on_accent),
        )
        .child(label)
}

pub(super) fn page(model: CdModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let cd = model.cd;
    let mut detail = vec![artist_name(cd)];
    if let Some(year) = cd.year() {
        detail.push(year.to_string());
    }
    detail.push(tracks(cd.tracks.len()));
    detail.push(duration(cd.duration().as_millis() as u64));
    let actions = div()
        .flex()
        .items_center()
        .gap_2()
        .pt_3()
        .child(
            primary_button("cd-play", "icons/play.svg", t!("cd.play").into())
                .on_click(cx.listener(|view, _, _, cx| view.play_cd(0, cx))),
        )
        .when(model.import.is_none(), |d| {
            d.child(
                secondary_button("cd-import", t!("cd.import"))
                    .on_click(cx.listener(|view, _, _, cx| view.import_cd(cx))),
            )
        })
        .child(
            super::overlay::icon_text_button("cd-eject", "icons/eject.svg", t!("cd.eject"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.eject_cd(cx))),
        );
    let header = div()
        .flex()
        .items_end()
        .gap_6()
        .child(art(cd.cover.as_deref(), COVER, false, "icons/disc.svg"))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("cd.label").to_uppercase()),
                )
                .child(div().text_3xl().line_clamp(2).child(album_name(cd)))
                .child(div().text_color(colors().muted).child(detail.join(" · ")))
                .when(cd.looking_up, |d| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(colors().faint)
                            .child(t!("cd.looking_up")),
                    )
                })
                .when(cd.lookup_failed && !cd.looking_up, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .text_color(colors().faint)
                            .child(t!("cd.lookup_failed"))
                            .child(
                                text_button("cd-lookup-retry", t!("cd.try_again")).on_click(
                                    cx.listener(|view, _, _, cx| view.retry_cd_lookup(cx)),
                                ),
                            ),
                    )
                })
                .child(actions),
        );
    let rows: Vec<AnyElement> = (0..cd.tracks.len())
        .map(|i| track_row(cd, i, model.playing, model.selected.contains(&i), cx))
        .collect();
    div()
        .id("audio-cd-page")
        .size_full()
        .overflow_y_scroll()
        .bg(colors().background)
        .px(px(PAD))
        .pt_6()
        .pb_12()
        .flex()
        .flex_col()
        .gap_6()
        .child(header.flex_none())
        .children(model.import.map(|import| progress(import, cx)))
        .child(div().flex_none().flex().flex_col().children(rows))
        .inertial(ScrollArea::AudioCd, cx)
        .into_any_element()
}

/// How the import's going, with a button to stop it.
fn progress(import: &CdImport, cx: &mut Context<PlayerView>) -> AnyElement {
    let folder = crate::screenshot::tilde(&import.folder);
    let label = match &import.phase {
        ImportPhase::Preparing => t!("cd.preparing", folder = folder),
        ImportPhase::FindingOffset => t!("cd.finding_offset"),
        ImportPhase::FindingSilence => t!(
            "cd.finding_silence",
            k = import.track + 1,
            count = import.tracks_on_disc
        ),
        ImportPhase::Ripping if import.indexes.len() == import.tracks_on_disc => t!(
            "cd.importing",
            n = import.track + 1,
            count = import.tracks,
            folder = folder
        ),
        ImportPhase::Ripping => t!(
            "cd.importing_some",
            n = import.indexes.get(import.track).map_or(0, |i| i + 1),
            k = import.track + 1,
            count = import.tracks,
            folder = folder
        ),
        ImportPhase::Rereading(again) => t!(
            "cd.rereading",
            n = again.get(import.track).map_or(0, |i| i + 1),
            k = import.track + 1,
            count = again.len()
        ),
    };
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .bg(colors().surface)
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_sm()
                        .truncate()
                        .child(label),
                )
                .child(
                    text_button("cd-import-cancel", t!("cd.cancel"))
                        .on_click(cx.listener(|view, _, _, cx| view.cancel_cd_import(cx))),
                ),
        )
        .child(
            div()
                .h(px(4.))
                .rounded_full()
                .bg(colors().seek_track)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(import.overall().unwrap_or(0.)))
                        .bg(colors().seek_fill),
                ),
        )
        .into_any_element()
}

/// Track `i`: click to select it (Ctrl- or Shift-click to add it, or a run
/// of tracks), double-click or Enter to play the disc from there,
/// right-click for a menu.
/// The one playing is highlighted; those imported have a tick (or a
/// warning, if they don't match other rips).
fn track_row(
    cd: &AudioCd,
    i: usize,
    playing: Option<&Path>,
    selected: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let track = cd.tracks[i];
    let path = bloom_media::cd::track_path(&cd.device, track.number);
    let on = playing == Some(path.as_path());
    let check = cd.checks.get(i).copied().flatten();
    let number = div()
        .w(px(28.))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(colors().muted);
    let number = if on {
        number.child(
            svg()
                .path("icons/volume.svg")
                .size(px(14.))
                .text_color(colors().highlight),
        )
    } else {
        number.child(track.number.to_string())
    };
    div()
        .id(ElementId::Name(format!("cd-track-{i}").into()))
        .list_item(track_title(cd, i))
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_sm()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(selected, |d| d.bg(colors().highlight_tint))
        .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
            view.click_cd_track(i, row_click(ev), cx)
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.open_cd_track_menu(i, ev.position, cx);
            }),
        )
        .map(|d| {
            let player = cx.entity().downgrade();
            with_menu_key(d, move |at, _, cx| {
                let _ = player.update(cx, |view, cx| view.open_cd_track_menu(i, at, cx));
            })
        })
        .child(number)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .when(on, |d| d.text_color(colors().highlight))
                        .child(track_title(cd, i)),
                )
                .children(cd.guest_artist(i).map(|artist| {
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(artist.to_string())
                })),
        )
        .children(check.map(|check| {
            let (icon, colour, text) = match check {
                TrackCheck::Accurate(n) => (
                    "icons/check.svg",
                    colors().highlight,
                    t!("cd.accurate", n = n),
                ),
                TrackCheck::Mismatch => ("icons/warning.svg", colors().error, t!("cd.mismatch")),
                TrackCheck::Unchecked => ("icons/check.svg", colors().muted, t!("cd.unchecked")),
            };
            div()
                .id(ElementId::Name(format!("cd-check-{i}").into()))
                .flex_none()
                .child(svg().path(icon).size(px(14.)).text_color(colour))
                .tooltip(explanation(text))
        }))
        .child(
            div()
                .flex_none()
                .text_color(colors().muted)
                .child(duration(track.duration().as_millis() as u64)),
        )
        .into_any_element()
}

/// Which library folder to import to, when there's more than one.
pub(super) fn folder_dialog(
    roots: &[PathBuf],
    format: crate::config::CdFormat,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let folders: Vec<AnyElement> = roots
        .iter()
        .enumerate()
        .map(|(i, root)| {
            let to = root.clone();
            div()
                .id(ElementId::Name(format!("cd-folder-{i}").into()))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .border_1()
                .border_color(colors().border)
                .hover(|s| s.border_color(colors().highlight).bg(colors().hover))
                .child(
                    svg()
                        .path("icons/folder-music.svg")
                        .size(px(18.))
                        .text_color(colors().muted),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .text_sm()
                        .child(crate::screenshot::tilde(root)),
                )
                .on_click(cx.listener(move |view, _, _, cx| view.start_cd_import(to.clone(), cx)))
                .into_any_element()
        })
        .collect();
    backdrop(
        "cd-folder-backdrop",
        true,
        |view, cx| view.close_cd_folder_dialog(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("cd-folder-card")
            .dialog(t!("cd.import_to"))
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .text_color(colors().text)
            .child(div().text_lg().child(t!("cd.import_to")))
            .child(div().text_sm().text_color(colors().muted).child(t!(
                "cd.import_to_body",
                format = match format {
                    crate::config::CdFormat::Flac => "FLAC",
                    _ => "MP3",
                }
            )))
            .child(div().flex().flex_col().gap_2().children(folders))
            .child(
                div().flex().justify_end().child(
                    text_button("cd-folder-cancel", t!("cd.cancel"))
                        .py_1p5()
                        .on_click(cx.listener(|view, _, _, cx| view.close_cd_folder_dialog(cx))),
                ),
            ),
    )
}

/// The menu for the selected tracks (`selected`, of the disc's `count`):
/// play them, import them, or select every track. `importing`: an import's
/// under way, so another can't start.
pub(super) fn track_menu(
    menu: &CdMenu,
    selected: &BTreeSet<usize>,
    count: usize,
    importing: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let n = selected.len();
    let play = if n == 1 {
        t!("cd.play_from_here")
    } else {
        t!("cd.play_selected")
    };
    let import = if n == 1 {
        t!("cd.import_track")
    } else {
        t!("cd.import_tracks", count = n)
    };
    let separator = || div().my_1().h(px(1.)).bg(colors().border);
    deferred(
        anchored().position(menu.at).snap_to_window().child(
            card("cd-track-menu")
                .menu(t!("a11y.menu"))
                .w(px(240.))
                .flex_col()
                .p_1()
                .child(
                    item(
                        "cdm-play",
                        play.into(),
                        SharedString::default(),
                        true,
                        false,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.close_cd_menu(cx);
                        view.play_selected_cd_tracks(cx);
                    })),
                )
                .child(
                    item(
                        "cdm-import",
                        import.into(),
                        SharedString::default(),
                        !importing,
                        false,
                    )
                    .when(!importing, |d| {
                        d.on_click(cx.listener(|view, _, _, cx| {
                            view.close_cd_menu(cx);
                            view.import_selected_cd_tracks(cx);
                        }))
                    }),
                )
                .child(separator())
                .child(
                    item(
                        "cdm-select-all",
                        t!("cd.select_all").into(),
                        SharedString::default(),
                        n < count,
                        false,
                    )
                    .when(n < count, |d| {
                        d.on_click(cx.listener(|view, _, _, cx| {
                            view.close_cd_menu(cx);
                            view.select_all_cd_tracks(cx);
                        }))
                    }),
                ),
        ),
    )
    .with_priority(1)
}
