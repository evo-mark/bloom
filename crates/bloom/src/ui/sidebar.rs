//! The sidebar rail: a full-height column of sections (Home, Videos, …)
//! down the left of the window, opened and closed by the header's sidebar
//! toggle.

use gpui::{Context, div, prelude::*, px, svg};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::theme::colors;

/// Width of the open rail.
pub(super) const RAIL_W: f32 = 56.0;
/// Each item's (square) button.
const ITEM: f32 = 40.0;

/// A section of the library, one per rail item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SidebarItem {
    #[default]
    Home,
    Videos,
    Music,
    /// While an audio CD's in a drive.
    AudioCd,
    Playlists,
    Recent,
}

impl SidebarItem {
    pub(super) const ALL: [Self; 6] = [
        Self::Home,
        Self::Videos,
        Self::Music,
        Self::AudioCd,
        Self::Playlists,
        Self::Recent,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Videos => "videos",
            Self::Music => "music",
            Self::AudioCd => "audio-cd",
            Self::Playlists => "playlists",
            Self::Recent => "recent",
        }
    }

    pub(super) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Home => t!("sidebar.home"),
            Self::Videos => t!("sidebar.videos"),
            Self::Music => t!("sidebar.music"),
            Self::AudioCd => t!("sidebar.audio_cd"),
            Self::Playlists => t!("sidebar.playlists"),
            Self::Recent => t!("sidebar.recent"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Home => "icons/home.svg",
            Self::Videos => "icons/folder-play.svg",
            Self::Music => "icons/folder-music.svg",
            Self::AudioCd => "icons/disc.svg",
            Self::Playlists => "icons/playlist.svg",
            Self::Recent => "icons/history.svg",
        }
    }
}

/// The rail, `width` wide (less than [`RAIL_W`] while it slides), with the
/// Audio CD item if `audio_cd`. Its items scroll if the window is too short
/// for them.
pub(super) fn rail(
    selected: SidebarItem,
    width: f32,
    audio_cd: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let shown = SidebarItem::ALL
        .into_iter()
        .filter(|&item| item != SidebarItem::AudioCd || audio_cd);
    let items: Vec<_> = shown
        .map(|item| {
            let on = item == selected;
            div()
                .id(item.id())
                // Not reachable while the rail's closed.
                .when(width > 0.0, |d| d.tab(item.label(), on))
                .flex_none()
                .size(px(ITEM))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                // Tinted behind the selected section.
                .map(|d| {
                    if on {
                        d.bg(colors().highlight_tint)
                    } else {
                        d.hover(|s| s.bg(colors().hover))
                    }
                })
                .child(svg().path(item.icon()).size(px(20.)).text_color(if on {
                    colors().highlight
                } else {
                    colors().muted
                }))
                .tooltip(super::overlay::tooltip(item.label()))
                .on_click(cx.listener(move |view, _, _, cx| view.select_sidebar(item, cx)))
        })
        .collect();

    div()
        .id("sidebar")
        .flex_none()
        .h_full()
        .w(px(width))
        // Clips the rail while it slides.
        .overflow_hidden()
        // Same as the header and the playback controller.
        .bg(colors().header)
        .border_r_1()
        .border_color(colors().border)
        .child(
            div()
                .id("sidebar-items")
                .tab_list(t!("a11y.sections"))
                .w(px(RAIL_W))
                .h_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .py_2()
                .children(items),
        )
}
