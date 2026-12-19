//! Recent-item rows (for the quick menu's "Open Recent") and the About
//! dialog.

use std::borrow::Cow;

use bloom_disc::DiscInfo;
use rust_i18n::t;
use std::path::PathBuf;

use bloom_engine::PlaybackPosition;
use gpui::{Context, Div, SharedString, Stateful, div, prelude::*, px, svg};

use super::PlayerView;
use super::a11y::Accessible;
use super::inertia::{Inertial, ScrollArea};
use super::overlay::{backdrop, card, close_button};
use super::theme::colors;

mod deps {
    include!(concat!(env!("OUT_DIR"), "/crates.rs"));
}

pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Whose design Bloom's interface is based on.
const DESIGNER_URL: &str = "https://www.juxtopposed.com";
/// Bloom's licence, the GNU GPL version 3 (or later).
const LICENCE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

/// A row of the "Open Recent" list.
pub(super) struct RecentItem {
    pub source: PathBuf,
    pub name: SharedString,
    /// Where playback got to.
    pub detail: SharedString,
    /// Asset path of the source-kind icon.
    pub icon: &'static str,
    pub resume: Option<PlaybackPosition>,
}

pub(super) fn recent_row(
    i: usize,
    item: RecentItem,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let (name, detail, icon) = (item.name.clone(), item.detail.clone(), item.icon);
    div()
        .id(("recent", i))
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .child(
            svg()
                .path(icon)
                .size(px(18.))
                .flex_none()
                .text_color(colors().muted),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().truncate().child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .truncate()
                        .child(detail),
                ),
        )
        .on_click(cx.listener(move |view, _, _, cx| view.open_recent(&item, cx)))
}

/// Modal listing the libraries Bloom uses.
pub(super) fn about(disc: Option<&DiscInfo>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    // Runtime status of libraries libbluray loads on demand, known once a
    // disc has been opened.
    let loaded = |found: Option<bool>| -> SharedString {
        match found {
            Some(true) => t!("about.loaded").into(),
            Some(false) => t!("about.not_found").into(),
            None => t!("about.on_demand").into(),
        }
    };
    let mut system: Vec<(SharedString, SharedString, SharedString)> = vec![(
        "libbluray".into(),
        bloom_disc::libbluray_version().into(),
        t!("about.lib.libbluray").into(),
    )];
    system.extend(
        bloom_media::ffmpeg_versions()
            .into_iter()
            .map(|(lib, v)| (lib.into(), v.into(), t!("about.lib.ffmpeg").into())),
    );
    system.push((
        "libaacs".into(),
        loaded(disc.map(|d| d.aacs.library_found)),
        t!("about.lib.libaacs").into(),
    ));
    system.push((
        "libbdplus".into(),
        loaded(disc.map(|d| d.bdplus.library_found)),
        t!("about.lib.libbdplus").into(),
    ));
    system.push((
        "Java (libbluray BD-J)".into(),
        loaded(disc.map(|d| d.bdj_handled)),
        t!("about.lib.java").into(),
    ));
    system.push((
        "libcdio-paranoia".into(),
        t!("about.system").into(),
        t!("about.lib.cdio").into(),
    ));
    system.push((
        "PipeWire / ALSA".into(),
        t!("about.system").into(),
        t!("about.lib.audio").into(),
    ));

    let crates = deps::CRATES.iter().map(|(name, version)| {
        let purpose = t!(format!("about.crate.{name}"));
        ((*name).into(), (*version).into(), purpose.into())
    });

    let body = div()
        .id("about-body")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_4()
        .p_6()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_2xl().child("Bloom"))
                .child(
                    div()
                        .text_color(colors().muted)
                        .child(t!("about.version", version = VERSION)),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("about.design_credit"))
                        .child(
                            div()
                                .id("about-designer")
                                .text_color(colors().highlight)
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child("juxtopposed")
                                .on_click(|_, _, cx| cx.open_url(DESIGNER_URL)),
                        ),
                )
                .child(div().pt_2().text_sm().child(t!("about.tagline")))
                .child(
                    div()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("about.no_keys")),
                )
                .child(
                    div()
                        .id("about-licence")
                        .text_sm()
                        .text_color(colors().muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(colors().highlight))
                        .child(t!("about.licence"))
                        .on_click(|_, _, cx| cx.open_url(LICENCE_URL)),
                ),
        )
        .child(table(t!("about.system_libraries"), system))
        .child(table(t!("about.rust_crates"), crates.collect()))
        .child(table(
            t!("about.online_services"),
            vec![
                (
                    "TheAudioDB".into(),
                    "theaudiodb.com".into(),
                    t!("about.service.theaudiodb").into(),
                ),
                (
                    "TheTVDB".into(),
                    "thetvdb.com".into(),
                    t!("about.service.thetvdb").into(),
                ),
                (
                    "OpenSubtitles".into(),
                    "opensubtitles.com".into(),
                    t!("about.service.opensubtitles").into(),
                ),
                (
                    "MusicBrainz".into(),
                    "musicbrainz.org".into(),
                    t!("about.service.musicbrainz").into(),
                ),
                (
                    "Cover Art Archive".into(),
                    "coverartarchive.org".into(),
                    t!("about.service.coverartarchive").into(),
                ),
                (
                    "GnuDB".into(),
                    "gnudb.org".into(),
                    t!("about.service.gnudb").into(),
                ),
                (
                    "AccurateRip".into(),
                    "accuraterip.com".into(),
                    t!("about.service.accuraterip").into(),
                ),
            ],
        ))
        .inertial(ScrollArea::About, cx);

    let dialog = card("about-card")
        .dialog(t!("about.title"))
        .w(px(640.))
        .h(px(540.))
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .px_6()
                .pt_4()
                .child(div().flex_1().text_lg().child(t!("about.title")))
                .child(
                    close_button("close-about")
                        .on_click(cx.listener(|view, _, _, cx| view.close_about(cx))),
                ),
        )
        .child(body);

    backdrop("about-backdrop", true, |view, cx| view.close_about(cx), cx)
        .flex()
        .items_center()
        .justify_center()
        .child(dialog)
}

fn table(
    heading: Cow<'static, str>,
    rows: Vec<(SharedString, SharedString, SharedString)>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .pb_1()
                .mb_1()
                .border_b_1()
                .border_color(colors().border)
                .text_sm()
                .text_color(colors().highlight)
                .child(heading),
        )
        .children(rows.into_iter().map(|(name, version, purpose)| {
            div()
                .flex()
                .gap_3()
                .py_1()
                .text_sm()
                .child(div().w(px(170.)).flex_none().child(name))
                .child(
                    div()
                        .w(px(110.))
                        .flex_none()
                        .text_color(colors().muted)
                        .child(version),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(colors().muted)
                        .child(purpose),
                )
        }))
}
