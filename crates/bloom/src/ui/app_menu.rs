//! The "Bloom" header menu (now playing, version, About) and the About dialog.

use bloom_disc::DiscInfo;
use std::path::PathBuf;

use bloom_engine::PlaybackPosition;
use gpui::{Context, Div, SharedString, Stateful, div, prelude::*, px, rgb, svg};

use super::PlayerView;
use super::overlay::{ACCENT, BORDER, HOVER, MUTED, TEXT, backdrop, card, text_button};

mod deps {
    include!(concat!(env!("OUT_DIR"), "/crates.rs"));
}

pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the dropdown shows under "Now playing".
pub(super) struct NowPlaying {
    pub title: SharedString,
    /// Source path.
    pub source: Option<SharedString>,
    /// e.g. "Title 1 · Chapter 3 · 0:10:05" or "In menus".
    pub detail: Option<SharedString>,
}

/// A row of the "Recent" list.
pub(super) struct RecentItem {
    pub source: PathBuf,
    pub name: SharedString,
    /// Where playback got to.
    pub detail: SharedString,
    /// Asset path of the source-kind icon.
    pub icon: &'static str,
    pub resume: Option<PlaybackPosition>,
}

/// Dropdown anchored under the "Bloom" button.
pub(super) fn dropdown(
    now: NowPlaying,
    recent: Vec<RecentItem>,
    top: f32,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let section_label = |s: &'static str| div().text_xs().text_color(rgb(MUTED)).child(s);
    let recent_rows: Vec<_> = recent
        .into_iter()
        .enumerate()
        .map(|(i, item)| recent_row(i, item, cx))
        .collect();

    let menu = card("app-menu")
        .absolute()
        .top(px(top))
        .left(px(8.))
        .w(px(320.))
        .flex_col()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .child(section_label("Now playing"))
                .child(div().text_color(rgb(TEXT)).child(now.title))
                .when_some(now.detail, |d, s| {
                    d.child(div().text_sm().text_color(rgb(MUTED)).child(s))
                })
                .when_some(now.source, |d, s| {
                    d.child(div().text_xs().text_color(rgb(MUTED)).truncate().child(s))
                }),
        )
        .when(!recent_rows.is_empty(), |d| {
            d.child(div().h(px(1.)).bg(rgb(BORDER))).child(
                div()
                    .flex()
                    .flex_col()
                    .p_1()
                    .child(div().px_2().pt_1().pb_1().child(section_label("Recent")))
                    .children(recent_rows),
            )
        })
        .child(div().h(px(1.)).bg(rgb(BORDER)))
        .child(
            div()
                .flex()
                .flex_col()
                .p_1()
                .child(
                    div()
                        .id("menu-about")
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(HOVER)))
                        .child("About Bloom…")
                        .on_click(cx.listener(|view, _, _, cx| view.open_about(cx))),
                )
                .child(
                    div()
                        .px_3()
                        .py_1p5()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(format!("Version {VERSION}")),
                ),
        );

    backdrop(
        "app-menu-backdrop",
        false,
        |view, cx| view.close_app_menu(cx),
        cx,
    )
    .child(menu)
}

fn recent_row(i: usize, item: RecentItem, cx: &mut Context<PlayerView>) -> Stateful<Div> {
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
        .hover(|s| s.bg(rgb(HOVER)))
        .child(
            svg()
                .path(icon)
                .size(px(18.))
                .flex_none()
                .text_color(rgb(MUTED)),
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
                        .text_color(rgb(MUTED))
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
            Some(true) => "loaded".into(),
            Some(false) => "not found".into(),
            None => "loaded on demand".into(),
        }
    };
    let mut system: Vec<(SharedString, SharedString, &str)> = vec![(
        "libbluray".into(),
        bloom_disc::libbluray_version().into(),
        "Disc access, menus (HDMV / BD-J)",
    )];
    system.extend(
        bloom_media::ffmpeg_versions()
            .into_iter()
            .map(|(lib, v)| (lib.into(), v.into(), "Demuxing, decoding, conversion")),
    );
    system.push((
        "libaacs".into(),
        loaded(disc.map(|d| d.aacs.library_found)),
        "AACS decryption with your own keys",
    ));
    system.push((
        "libbdplus".into(),
        loaded(disc.map(|d| d.bdplus.library_found)),
        "BD+ decryption with your own keys",
    ));
    system.push((
        "Java (libbluray BD-J)".into(),
        loaded(disc.map(|d| d.bdj_handled)),
        "BD-J menus",
    ));
    system.push(("PipeWire / ALSA".into(), "system".into(), "Audio output"));

    let crates = deps::CRATES
        .iter()
        .map(|(name, version, purpose)| ((*name).into(), (*version).into(), *purpose));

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
                .child(div().text_color(rgb(MUTED)).child(format!("Version {VERSION}")))
                .child(
                    div()
                        .pt_2()
                        .text_sm()
                        .child("Blu-ray and UHD Blu-ray player for Linux with full menu support."),
                )
                .child(div().text_sm().text_color(rgb(MUTED)).child(
                    "Bloom does not include decryption keys. libaacs and libbdplus use keys you provide.",
                )),
        )
        .child(table("System libraries", system))
        .child(table("Rust crates", crates.collect()));

    let dialog = card("about-card")
        .w(px(640.))
        .h(px(540.))
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .px_6()
                .pt_4()
                .child(div().flex_1().text_lg().child("About"))
                .child(
                    text_button("close-about", "Close  (Esc)")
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
    heading: &'static str,
    rows: Vec<(SharedString, SharedString, &'static str)>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .pb_1()
                .mb_1()
                .border_b_1()
                .border_color(rgb(BORDER))
                .text_sm()
                .text_color(rgb(ACCENT))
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
                        .text_color(rgb(MUTED))
                        .child(version),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(rgb(MUTED))
                        .child(purpose),
                )
        }))
}
