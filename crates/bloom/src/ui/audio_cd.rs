//! The Audio CD page (in the sidebar while a CD's in a drive): the disc's
//! tracks, to play, and importing it to the music library as FLAC.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{AnyElement, Context, ElementId, SharedString, div, prelude::*, px, relative, svg};
use rust_i18n::t;

use super::PlayerView;
use super::inertia::{Inertial, ScrollArea};
use super::music::{art, duration, tracks};
use super::overlay::{backdrop, card, secondary_button, text_button};
use super::theme::colors;
use crate::audio_cd::AudioCd;

/// The cover's size.
const COVER: f32 = 200.;
/// Space round the page.
const PAD: f32 = 32.;

/// A disc being imported.
pub(super) struct CdImport {
    pub device: PathBuf,
    /// The album's folder.
    pub folder: PathBuf,
    /// The track being ripped (an index), and how far through it is.
    pub track: usize,
    pub fraction: f32,
    pub tracks: usize,
    pub cancel: Arc<AtomicBool>,
}

impl CdImport {
    /// How far through the whole disc (0..=1).
    fn overall(&self) -> f32 {
        ((self.track as f32 + self.fraction) / self.tracks.max(1) as f32).clamp(0., 1.)
    }
}

/// What the import thread says.
pub(super) enum ImportEvent {
    /// Ripping track `.0` (an index), this far through it.
    Progress(usize, f32),
    Done(Result<(), String>),
}

pub(super) struct CdModel<'a> {
    pub cd: &'a AudioCd,
    /// The song playing, if any.
    pub playing: Option<&'a Path>,
    /// This disc being imported.
    pub import: Option<&'a CdImport>,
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
            text_button(
                "cd-eject",
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        svg()
                            .path("icons/eject.svg")
                            .size(px(14.))
                            .text_color(colors().muted),
                    )
                    .child(t!("cd.eject")),
            )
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
        .map(|i| track_row(cd, i, model.playing, model.import, cx))
        .collect();
    div()
        .id("audio-cd-page")
        .size_full()
        .overflow_y_scroll()
        .inertial(ScrollArea::AudioCd, cx)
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
        .into_any_element()
}

/// How the import's going, with a button to stop it.
fn progress(import: &CdImport, cx: &mut Context<PlayerView>) -> AnyElement {
    let label = t!(
        "cd.importing",
        n = import.track + 1,
        count = import.tracks,
        folder = crate::screenshot::tilde(&import.folder)
    );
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
                        .w(relative(import.overall()))
                        .bg(colors().seek_fill),
                ),
        )
        .into_any_element()
}

/// Track `i`: click to play the disc from there. The one playing is
/// highlighted; those imported have a tick.
fn track_row(
    cd: &AudioCd,
    i: usize,
    playing: Option<&Path>,
    import: Option<&CdImport>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let track = cd.tracks[i];
    let path = bloom_media::cd::track_path(&cd.device, track.number);
    let on = playing == Some(path.as_path());
    let imported = import.is_some_and(|im| i < im.track);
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
        .on_click(cx.listener(move |view, _, _, cx| view.play_cd(i, cx)))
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
        .when(imported, |d| {
            d.child(
                svg()
                    .path("icons/check.svg")
                    .size(px(14.))
                    .text_color(colors().highlight),
            )
        })
        .child(
            div()
                .flex_none()
                .text_color(colors().muted)
                .child(duration(track.duration().as_millis() as u64)),
        )
        .into_any_element()
}

/// Which library folder to import to, when there's more than one.
pub(super) fn folder_dialog(roots: &[PathBuf], cx: &mut Context<PlayerView>) -> impl IntoElement {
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
            .w(px(460.))
            .flex_col()
            .gap_4()
            .p_6()
            .text_color(colors().text)
            .child(div().text_lg().child(t!("cd.import_to")))
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("cd.import_to_body")),
            )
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
