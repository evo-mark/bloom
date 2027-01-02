//! Settings panel: a modal over the player with a category sidebar.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Div, ElementId, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, SharedString, Stateful,
    Transformation, anchored, canvas, deferred, div, ease_out_quint, img, point, prelude::*, px,
    radians, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, Scopes};
use super::autocomplete::{Autocomplete, AutocompleteState, autocomplete};
use super::drop_prompt::Media;
use super::inertia::{Inertial, ScrollArea};
use super::overlay::{
    backdrop, card, close_button, danger_button, info_icon, secondary_button, text_button, tooltip,
};
use super::text_field::{self, TextField};
use super::theme::colors;
use super::update_prompt::UpdateState;
use crate::bdplus::{self, BdplusInfo};
use crate::config::{
    AUTO_REGION, Alignment, AutoHide, CdFormat, CdImportMode, CdSilentTracks, ClickAction, Config,
    ContrastRecovery, ControlsConfig, Decryption, DoubleClickAction, EqPreset, FitToVideo,
    GamutMapping, HdrProcessing, HorizontalScrollAction, Language, MAX_HIDE_AFTER_SECS, Outline,
    PlayOnInsert, ReduceMotion, RestartPlayback, SUBTITLE_POSITION, SUBTITLE_SIZE, ScrollAction,
    SdUpscaling, SkipIntros, SubtitleEncoding, TextSize, Theme, ToneMapping, UnlockDrive,
    WhilePlaying,
};
use crate::keys::{self, KeyFileInfo};
use crate::mmbd;
use crate::screenshot;
use bloom_media::AudioDevice;

mod audio;
mod controls;
mod decryption;
mod general;
mod integrations;
mod interface;
mod library;
mod playback;
mod privacy;
mod subtitles;
mod system;
mod video;
mod widgets;

use widgets::*;
pub(in crate::ui) use widgets::{
    ADVANCED_ANIMATION, Advanced, SliderBounds, SliderDrag, select_sized, switch,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsPage {
    #[default]
    General,
    Interface,
    Privacy,
    Integrations,
    Controls,
    Playback,
    Video,
    Audio,
    Subtitles,
    Library,
    Network,
    Performance,
    Recording,
}

impl SettingsPage {
    /// The sidebar: subheadings (translation keys) and their pages.
    const GROUPS: [(&'static str, &'static [Self]); 3] = [
        (
            "settings.group.app",
            &[
                Self::General,
                Self::Interface,
                Self::Privacy,
                Self::Integrations,
                Self::Controls,
            ],
        ),
        (
            "settings.group.media",
            &[
                Self::Playback,
                Self::Video,
                Self::Audio,
                Self::Subtitles,
                Self::Library,
            ],
        ),
        (
            "settings.group.system",
            &[Self::Network, Self::Performance, Self::Recording],
        ),
    ];

    /// Stable name, for element ids.
    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Interface => "interface",
            Self::Privacy => "privacy",
            Self::Integrations => "integrations",
            Self::Controls => "controls",
            Self::Playback => "playback",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitles => "subtitles",
            Self::Library => "library",
            Self::Network => "network",
            Self::Performance => "performance",
            Self::Recording => "recording",
        }
    }

    fn label(self) -> Cow<'static, str> {
        t!(format!("settings.page.{}", self.id()))
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => "icons/sliders.svg",
            Self::Interface => "icons/layout.svg",
            Self::Privacy => "icons/shield.svg",
            Self::Integrations => "icons/plug.svg",
            Self::Controls => "icons/remote.svg",
            Self::Playback => "icons/play-circle.svg",
            Self::Video => "icons/film.svg",
            Self::Audio => "icons/audio.svg",
            Self::Subtitles => "icons/subtitles.svg",
            Self::Library => "icons/library.svg",
            Self::Network => "icons/globe.svg",
            Self::Performance => "icons/gauge.svg",
            Self::Recording => "icons/record.svg",
        }
    }
}

/// Identifies which select's option list is open.
pub(super) const RESTART_PLAYBACK: &str = "restart-playback";
pub(super) const PLAY_ON_INSERT: &str = "play-on-insert";
pub(super) const WHILE_PLAYING: &str = "while-playing";
pub(super) const CD_IMPORT: &str = "cd-import";
pub(super) const EQ_PRESET: &str = "eq-preset";
pub(super) const CD_FORMAT: &str = "cd-format";
pub(super) const CD_SILENT_TRACKS: &str = "cd-silent-tracks";
pub(super) const UNLOCK_DRIVE: &str = "unlock-drive";
pub(super) const REGION: &str = "region";
pub(super) const SKIP_INTROS: &str = "skip-intros";
pub(super) const LANGUAGE: &str = "language";
pub(super) const THEME: &str = "theme";
pub(super) const TEXT_SIZE: &str = "text-size";
pub(super) const REDUCE_MOTION: &str = "reduce-motion";
pub(super) const FIT_TO_VIDEO: &str = "fit-to-video";
pub(super) const AUTO_HIDE: &str = "auto-hide";
pub(super) const FRAME_BLENDING: &str = "frame-blending";
pub(super) const SD_UPSCALING: &str = "sd-upscaling";
pub(super) const TONE_MAPPING: &str = "tone-mapping";
pub(super) const HDR_CONTRAST: &str = "hdr-contrast";
pub(super) const HDR_GAMUT: &str = "hdr-gamut";
pub(super) const HDR_PROCESSING: &str = "hdr-processing";
pub(super) const AUDIO_DEVICE: &str = "audio-device";
pub(super) const AUDIO_TYPES: &str = "audio-types";
pub(super) const VIDEO_TYPES: &str = "video-types";
pub(super) const EXCLUSION_KIND: &str = "never-remember-kind";
pub(super) const CLICK: &str = "click";
pub(super) const DOUBLE_CLICK: &str = "double-click";
pub(super) const SCROLL: &str = "scroll";
pub(super) const HORIZONTAL_SCROLL: &str = "horizontal-scroll";
pub(super) const SUBTITLE_LANGUAGE: &str = "subtitle-language";
pub(super) const SUBTITLE_OUTLINE: &str = "subtitle-outline";
pub(super) const SUBTITLE_ALIGNMENT: &str = "subtitle-alignment";
pub(super) const SUBTITLE_ENCODING: &str = "subtitle-encoding";

/// The Settings → Controls skip lengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SkipLength {
    Micro,
    Short,
    Medium,
    Long,
}

impl SkipLength {
    pub const ALL: [Self; 4] = [Self::Micro, Self::Short, Self::Medium, Self::Long];

    pub fn secs(self, controls: &ControlsConfig) -> u32 {
        match self {
            Self::Micro => controls.micro_skip_secs,
            Self::Short => controls.short_skip_secs,
            Self::Medium => controls.medium_skip_secs,
            Self::Long => controls.long_skip_secs,
        }
    }

    pub fn field(self, controls: &mut ControlsConfig) -> &mut u32 {
        match self {
            Self::Micro => &mut controls.micro_skip_secs,
            Self::Short => &mut controls.short_skip_secs,
            Self::Medium => &mut controls.medium_skip_secs,
            Self::Long => &mut controls.long_skip_secs,
        }
    }

    /// Stable name, for element ids and translation keys.
    fn id(self) -> &'static str {
        match self {
            Self::Micro => "micro-skip",
            Self::Short => "short-skip",
            Self::Medium => "medium-skip",
            Self::Long => "long-skip",
        }
    }

    fn label(self) -> Cow<'static, str> {
        match self {
            Self::Micro => t!("settings.micro_skip"),
            Self::Short => t!("settings.short_skip"),
            Self::Medium => t!("settings.medium_skip"),
            Self::Long => t!("settings.long_skip"),
        }
    }

    fn info(self) -> Cow<'static, str> {
        match self {
            Self::Micro => t!("settings.micro_skip_info"),
            Self::Short => t!("settings.short_skip_info"),
            Self::Medium => t!("settings.medium_skip_info"),
            Self::Long => t!("settings.long_skip_info"),
        }
    }
}

/// The skip length fields' state, kept by the player.
pub(super) struct SkipFields {
    /// One per [`SkipLength::ALL`].
    pub focus: [FocusHandle; 4],
    /// The field being typed in, if any.
    pub editing: Option<SkipEdit>,
}

pub(super) struct SkipEdit {
    /// Into [`SkipLength::ALL`].
    pub index: usize,
    pub text: String,
    /// The next digit replaces the text (as if it were selected).
    pub replace: bool,
}

/// Settings → Integrations state, kept by the player.
pub(super) struct IntegrationsState {
    /// The ListenBrainz user token field.
    pub token_focus: FocusHandle,
    pub token_field: TextField,
    /// Show the token as typed rather than as dots.
    pub show_token: bool,
    /// Signing in to Libre.fm.
    pub librefm: LibreFmLink,
}

/// Where signing in to Libre.fm has got to.
pub(super) enum LibreFmLink {
    Idle,
    /// Asking Libre.fm for a token.
    Starting,
    /// Waiting for the user to allow Bloom on the page at `url`.
    Waiting {
        url: String,
    },
    /// It didn't work, and why.
    Failed(SharedString),
}

/// Settings → Privacy state, kept by the player.
pub(super) struct PrivacyState {
    /// The "Never remember items matching" field's text.
    pub text: String,
    pub field: TextField,
    /// The field's text is a regular expression (else plain text).
    pub regex: bool,
    pub focus: FocusHandle,
    /// Why the field's pattern couldn't be added.
    pub error: Option<SharedString>,
    /// "Clear history now" was pressed since settings opened.
    pub cleared: bool,
}

impl PrivacyState {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            text: String::new(),
            field: TextField::default(),
            regex: false,
            focus,
            error: None,
            cleared: false,
        }
    }
}

/// One import section of Settings → Keys.
pub(super) struct KeySection<T> {
    /// What's imported, if anything (refreshed when settings open).
    pub imported: Option<T>,
    /// Result of the last import / removal: (success, message).
    pub message: Option<(bool, SharedString)>,
    /// An import is running.
    pub busy: bool,
}

impl<T> Default for KeySection<T> {
    fn default() -> Self {
        Self {
            imported: None,
            message: None,
            busy: false,
        }
    }
}

/// Settings → Keys state, kept by the player.
#[derive(Default)]
pub(super) struct KeysState {
    pub aacs: KeySection<KeyFileInfo>,
    pub bdplus: KeySection<BdplusInfo>,
}

/// What the settings panel shows.
pub(super) struct PanelModel<'a> {
    pub page: SettingsPage,
    pub config: &'a Config,
    pub keys_state: &'a KeysState,
    pub privacy: &'a PrivacyState,
    /// The "Never remember" field has keyboard focus.
    pub privacy_focused: bool,
    /// Settings → Subtitles → "Font", and whether it has keyboard focus.
    pub subtitle_font: &'a AutocompleteState,
    pub subtitle_font_focused: bool,
    /// How many audio files of each type the folders hold; `None` while
    /// first looking.
    pub audio_types: Option<&'a BTreeMap<String, usize>>,
    /// The same for video files; `None` while counting.
    pub video_types: Option<&'a BTreeMap<String, usize>>,
    pub integrations: &'a IntegrationsState,
    /// The ListenBrainz token field has keyboard focus.
    pub token_focused: bool,
    /// ListenBrainz turned down the token…
    pub listenbrainz_rejected: bool,
    /// …or Libre.fm the session.
    pub librefm_rejected: bool,
    /// The window's an X11 one, which can be kept on top.
    pub keep_on_top_supported: bool,
    pub skip_fields: &'a SkipFields,
    /// Which skip length field has keyboard focus.
    pub skip_focused: [bool; 4],
    pub audio_devices: &'a [AudioDevice],
    /// Which select has its option list open.
    pub open_select: Option<&'static str>,
    /// This page's "Advanced Options".
    pub advanced: Advanced,
    pub slider_bounds: &'a SliderBounds,
    /// Looking for and installing updates…
    pub update: &'a UpdateState,
    /// …which Bloom does itself (not in a Flatpak).
    pub updates_shown: bool,
}

pub(super) fn panel(model: PanelModel<'_>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let page = model.page;
    let sidebar = div()
        .id("settings-sidebar")
        .w(px(190.))
        .flex_none()
        .flex()
        .flex_col()
        .gap_0p5()
        .p_3()
        .overflow_y_scroll()
        .tab_list(t!("a11y.settings_pages"))
        .bg(colors().sidebar)
        .child(div().px_2().pb_2().text_lg().child(t!("settings.title")))
        .children(SettingsPage::GROUPS.iter().map(|(heading, pages)| {
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!(*heading)),
                )
                .children(pages.iter().map(|&p| sidebar_item(p, p == page, cx)))
        }));

    let content = div()
        .id("settings-content")
        .flex_1()
        // Long pages (Playback: keys) scroll inside the card.
        .overflow_y_scroll()
        // Without this the pane is as wide as its longest unwrapped text,
        // which pushes controls past the card's edge.
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap_4()
        .p_6()
        .child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().text_xl().child(page.label()))
                .child(
                    close_button("close-settings")
                        .on_click(cx.listener(|view, _, _, cx| view.close_settings(cx))),
                ),
        )
        .map(|d| match page {
            SettingsPage::General => general::page(d, &model, cx),
            SettingsPage::Video => video::page(d, &model, cx),
            SettingsPage::Controls => controls::page(d, &model, cx),
            SettingsPage::Integrations => integrations::page(d, &model, cx),
            SettingsPage::Privacy => privacy::page(d, &model, cx),
            SettingsPage::Interface => interface::page(d, &model, cx),
            SettingsPage::Audio => audio::page(d, &model, cx),
            SettingsPage::Library => library::page(d, &model, cx),
            SettingsPage::Playback => playback::page(d, &model, cx),
            SettingsPage::Performance => system::performance(d, &model, cx),
            SettingsPage::Recording => system::recording(d, &model, cx),
            SettingsPage::Subtitles => subtitles::page(d, &model, cx),
            _ => d.child(div().text_color(colors().muted).child(t!("settings.empty"))),
        });

    backdrop(
        "settings-backdrop",
        true,
        |view, cx| view.close_settings(cx),
        cx,
    )
    // Slider drags continue anywhere over the panel.
    .on_mouse_move(cx.listener(|view, ev: &MouseMoveEvent, _, cx| {
        if ev.pressed_button == Some(MouseButton::Left) {
            view.drag_slider(ev.position, cx);
        } else {
            view.end_slider_drag(); // released outside the window
        }
    }))
    .on_mouse_up(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.end_slider_drag()),
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("settings-card")
            .dialog(t!("settings.title"))
            .w(px(880.))
            // Never wider than the window.
            .max_w(gpui::relative(0.95))
            .h(px(540.))
            .flex_row()
            .child(sidebar.inertial(ScrollArea::SettingsSidebar, cx))
            .child(content.inertial(ScrollArea::SettingsPage, cx)),
    )
}

/// A page in the sidebar: icon and label; teal when selected.
fn sidebar_item(page: SettingsPage, selected: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    div()
        .id(page.id())
        .tab(page.label(), selected)
        .flex()
        .items_center()
        .gap_2p5()
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .map(|d| {
            if selected {
                d.bg(colors().accent).text_color(colors().on_accent)
            } else {
                d.text_color(colors().muted)
                    .hover(|s| s.bg(colors().hover).text_color(colors().text))
            }
        })
        .child(
            svg()
                .path(page.icon())
                .flex_none()
                .size(px(16.))
                .text_color(if selected {
                    colors().on_accent
                } else {
                    colors().muted
                }),
        )
        .child(page.label())
        .on_click(cx.listener(move |view, _, _, cx| view.set_settings_page(page, cx)))
}

/// Warning shown before "Reset all settings" goes ahead.
pub(super) fn reset_dialog(cx: &mut Context<PlayerView>) -> impl IntoElement {
    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("reset-cancel", t!("reset.cancel"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.cancel_reset_settings(cx))),
        )
        .child(
            danger_button("reset-confirm", t!("reset.confirm"))
                .on_click(cx.listener(|view, _, _, cx| view.reset_settings(cx))),
        );
    backdrop(
        "reset-backdrop",
        true,
        |view, cx| view.cancel_reset_settings(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("reset-card")
            .dialog(t!("reset.title"))
            .w(px(440.))
            .flex_col()
            .gap_4()
            .p_6()
            .text_color(colors().text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path("icons/warning.svg")
                            .size(px(20.))
                            .text_color(colors().danger),
                    )
                    .child(div().text_lg().child(t!("reset.title"))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("reset.body")),
            )
            .child(buttons),
    )
}
