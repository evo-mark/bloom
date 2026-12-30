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
use super::theme::colors;
use super::update_prompt::UpdateState;
use crate::bdplus::{self, BdplusInfo};
use crate::config::{
    AUTO_REGION, Alignment, AutoHide, CdFormat, CdImportMode, CdSilentTracks, ClickAction, Config,
    ContrastRecovery, ControlsConfig, Decryption, DoubleClickAction, EqPreset, FitToVideo,
    GamutMapping, HdrProcessing, HorizontalScrollAction, Language, MAX_HIDE_AFTER_SECS, Outline,
    PlayOnInsert, ReduceMotion, RestartPlayback, SUBTITLE_POSITION, SUBTITLE_SIZE, ScrollAction,
    SdUpscaling, SubtitleEncoding, TextSize, Theme, ToneMapping, UnlockDrive, WhilePlaying,
};
use crate::keys::{self, KeyFileInfo};
use crate::mmbd;
use crate::screenshot;
use bloom_media::AudioDevice;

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
    let PanelModel {
        page,
        config,
        keys_state,
        privacy,
        privacy_focused,
        subtitle_font,
        subtitle_font_focused,
        audio_types,
        video_types,
        integrations,
        token_focused,
        listenbrainz_rejected,
        librefm_rejected,
        keep_on_top_supported,
        skip_fields,
        skip_focused,
        audio_devices,
        open_select,
        advanced,
        slider_bounds,
        update,
        updates_shown,
    } = model;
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
            SettingsPage::General => d
                .child(section_heading(t!("settings.appearance")))
                .child(setting_row(
                    "language",
                    t!("settings.language"),
                    t!("settings.language_info"),
                    select_sized(
                        LANGUAGE,
                        LANGUAGE_SELECT_W,
                        &Language::ALL.map(|v| (v.label(), v)),
                        config.general.language,
                        open_select == Some(LANGUAGE),
                        |view, value, cx| view.set_language(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "theme",
                    t!("settings.theme"),
                    t!("settings.theme_info"),
                    select(
                        THEME,
                        &Theme::ALL.map(|v| (theme_label(v), v)),
                        config.general.theme,
                        open_select == Some(THEME),
                        |view, value, cx| view.set_theme(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "text-size",
                    t!("settings.text_size"),
                    t!("settings.text_size_info"),
                    select(
                        TEXT_SIZE,
                        &TextSize::ALL.map(|v| (text_size_label(v), v)),
                        config.general.text_size,
                        open_select == Some(TEXT_SIZE),
                        |view, value, cx| view.set_text_size(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "reduce-motion",
                    t!("settings.reduce_motion"),
                    t!("settings.reduce_motion_info"),
                    select(
                        REDUCE_MOTION,
                        &ReduceMotion::ALL.map(|v| (reduce_motion_label(v), v)),
                        config.general.reduce_motion,
                        open_select == Some(REDUCE_MOTION),
                        |view, value, cx| view.set_reduce_motion(value, cx),
                        cx,
                    ),
                ))
                .when(updates_shown, |d| {
                    d.child(section_heading(t!("settings.updates")))
                        .child(setting_row(
                            "check-updates",
                            t!("settings.check_updates"),
                            t!("settings.check_updates_info"),
                            switch(
                                "check-updates-switch",
                                config.general.check_for_updates,
                                |view, on, cx| view.set_check_for_updates(on, cx),
                                cx,
                            ),
                        ))
                        .child(update_row(update, cx))
                })
                .child(advanced_panel(
                    "general-advanced",
                    advanced,
                    vec![
                        setting_row(
                            "reset-all",
                            t!("settings.reset_all"),
                            t!("settings.reset_all_info"),
                            danger_button("reset-all-button", t!("settings.reset")).on_click(
                                cx.listener(|view, _, _, cx| view.ask_reset_settings(cx)),
                            ),
                        )
                        .into_any_element(),
                    ],
                    cx,
                )),
            SettingsPage::Video => {
                let v = &config.video;
                d.child(setting_row(
                    "smooth-motion",
                    t!("settings.smooth_motion"),
                    t!("settings.smooth_motion_info"),
                    select(
                        FRAME_BLENDING,
                        &[(t!("common.on"), true), (t!("common.off"), false)],
                        v.frame_blending,
                        open_select == Some(FRAME_BLENDING),
                        |view, value, cx| view.set_frame_blending(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "sd-upscaling",
                    t!("settings.sd_upscaling"),
                    t!("settings.sd_upscaling_info"),
                    select(
                        SD_UPSCALING,
                        &SdUpscaling::ALL.map(|v| (upscaling_label(v), v)),
                        v.sd_upscaling,
                        open_select == Some(SD_UPSCALING),
                        |view, value, cx| view.set_sd_upscaling(value, cx),
                        cx,
                    ),
                ))
                .child(section_heading(t!("settings.hdr")))
                .child(setting_row(
                    "tone-mapping",
                    t!("settings.tone_mapping"),
                    t!("settings.tone_mapping_info"),
                    select(
                        TONE_MAPPING,
                        &ToneMapping::ALL.map(|v| (tone_mapping_label(v), v)),
                        v.tone_mapping,
                        open_select == Some(TONE_MAPPING),
                        |view, value, cx| view.update_hdr(|v| v.tone_mapping = value, cx),
                        cx,
                    ),
                ))
                .child(advanced_panel(
                    "video-advanced",
                    advanced,
                    vec![
                        setting_row(
                            "hdr-peak-detection",
                            t!("settings.hdr_peak_detection"),
                            t!("settings.hdr_peak_detection_info"),
                            switch(
                                "hdr-peak-detection-switch",
                                v.hdr_peak_detection,
                                |view, on, cx| view.update_hdr(|v| v.hdr_peak_detection = on, cx),
                                cx,
                            ),
                        )
                        .into_any_element(),
                        setting_row(
                            "hdr-dolby-vision",
                            t!("settings.hdr_dolby_vision"),
                            t!("settings.hdr_dolby_vision_info"),
                            switch(
                                "hdr-dolby-vision-switch",
                                v.hdr_dolby_vision,
                                |view, on, cx| view.update_hdr(|v| v.hdr_dolby_vision = on, cx),
                                cx,
                            ),
                        )
                        .into_any_element(),
                        setting_row(
                            "hdr-contrast",
                            t!("settings.hdr_contrast"),
                            t!("settings.hdr_contrast_info"),
                            select(
                                HDR_CONTRAST,
                                &ContrastRecovery::ALL.map(|v| (contrast_label(v), v)),
                                v.hdr_contrast_recovery,
                                open_select == Some(HDR_CONTRAST),
                                |view, value, cx| {
                                    view.update_hdr(|v| v.hdr_contrast_recovery = value, cx)
                                },
                                cx,
                            ),
                        )
                        .into_any_element(),
                        setting_row(
                            "hdr-gamut",
                            t!("settings.hdr_gamut"),
                            t!("settings.hdr_gamut_info"),
                            select(
                                HDR_GAMUT,
                                &GamutMapping::ALL.map(|v| (gamut_label(v), v)),
                                v.hdr_gamut_mapping,
                                open_select == Some(HDR_GAMUT),
                                |view, value, cx| {
                                    view.update_hdr(|v| v.hdr_gamut_mapping = value, cx)
                                },
                                cx,
                            ),
                        )
                        .into_any_element(),
                        setting_row(
                            "hdr-processing",
                            t!("settings.hdr_processing"),
                            t!("settings.hdr_processing_info"),
                            select(
                                HDR_PROCESSING,
                                &HdrProcessing::ALL.map(|v| (processing_label(v), v)),
                                v.hdr_processing,
                                open_select == Some(HDR_PROCESSING),
                                |view, value, cx| view.update_hdr(|v| v.hdr_processing = value, cx),
                                cx,
                            ),
                        )
                        .into_any_element(),
                    ],
                    cx,
                ))
            }
            SettingsPage::Recording => d.child(screenshot_row(config, cx)),
            SettingsPage::Subtitles => subtitles_page(
                d,
                config,
                (subtitle_font, subtitle_font_focused),
                open_select,
                advanced,
                slider_bounds,
                cx,
            ),
            SettingsPage::Performance => d.child(setting_row(
                "hardware-decoding",
                t!("settings.hardware_decoding"),
                t!("settings.hardware_decoding_info"),
                switch(
                    "hardware-decoding-switch",
                    config.video.hardware_decoding,
                    |view, on, cx| view.set_hardware_decoding(on, cx),
                    cx,
                ),
            )),
            SettingsPage::Controls => {
                let c = &config.controls;
                let skip_rows: Vec<AnyElement> = SkipLength::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, &length)| {
                        let text: SharedString = match &skip_fields.editing {
                            Some(e) if e.index == i && skip_focused[i] => e.text.clone().into(),
                            _ => length.secs(c).to_string().into(),
                        };
                        setting_row(
                            length.id(),
                            length.label(),
                            length.info(),
                            skip_field(i, text, &skip_fields.focus[i], skip_focused[i], cx),
                        )
                        .into_any_element()
                    })
                    .collect();
                d.child(section_heading(t!("settings.keyboard_shortcuts")))
                    .child(setting_row(
                        "shortcuts-defaults",
                        t!("settings.shortcuts_defaults"),
                        t!("settings.shortcuts_defaults_info"),
                        secondary_button("edit-shortcuts", t!("settings.edit_shortcuts")).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.open_shortcut_editor(window, cx)
                            }),
                        ),
                    ))
                    .child(setting_row(
                        "reset-shortcuts",
                        t!("settings.reset_shortcuts"),
                        t!("settings.reset_shortcuts_info"),
                        danger_button("reset-shortcuts-button", t!("settings.reset"))
                            .on_click(cx.listener(|view, _, _, cx| view.reset_all_shortcuts(cx))),
                    ))
                    .child(section_heading(t!("settings.skip_amounts")))
                    .children(skip_rows)
                    .child(section_heading(t!("settings.mouse")))
                    .child(setting_row(
                        "click",
                        t!("settings.click"),
                        t!("settings.click_info"),
                        select_sized(
                            CLICK,
                            MOUSE_SELECT_W,
                            &ClickAction::ALL.map(|v| (click_label(v), v)),
                            c.click,
                            open_select == Some(CLICK),
                            |view, v, cx| view.update_config(|c| c.controls.click = v, cx),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "double-click",
                        t!("settings.double_click"),
                        t!("settings.double_click_info"),
                        select_sized(
                            DOUBLE_CLICK,
                            MOUSE_SELECT_W,
                            &DoubleClickAction::ALL.map(|v| (double_click_label(v), v)),
                            c.double_click,
                            open_select == Some(DOUBLE_CLICK),
                            |view, v, cx| view.update_config(|c| c.controls.double_click = v, cx),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "scroll",
                        t!("settings.scroll"),
                        t!("settings.scroll_info"),
                        select_sized(
                            SCROLL,
                            MOUSE_SELECT_W,
                            &ScrollAction::ALL.map(|v| (scroll_label(v), v)),
                            c.scroll,
                            open_select == Some(SCROLL),
                            |view, v, cx| view.update_config(|c| c.controls.scroll = v, cx),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "horizontal-scroll",
                        t!("settings.horizontal_scroll"),
                        t!("settings.horizontal_scroll_info"),
                        select_sized(
                            HORIZONTAL_SCROLL,
                            MOUSE_SELECT_W,
                            &HorizontalScrollAction::ALL.map(|v| (horizontal_scroll_label(v), v)),
                            c.horizontal_scroll,
                            open_select == Some(HORIZONTAL_SCROLL),
                            |view, v, cx| {
                                view.update_config(|c| c.controls.horizontal_scroll = v, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "natural-scrolling",
                        t!("settings.natural_scrolling"),
                        t!("settings.natural_scrolling_info"),
                        switch(
                            "natural-scrolling-switch",
                            c.natural_scrolling,
                            |view, on, cx| {
                                view.update_config(|c| c.controls.natural_scrolling = on, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "inertial-scrolling",
                        t!("settings.inertial_scrolling"),
                        t!("settings.inertial_scrolling_info"),
                        switch(
                            "inertial-scrolling-switch",
                            c.inertial_scrolling,
                            |view, on, cx| {
                                view.update_config(|c| c.controls.inertial_scrolling = on, cx)
                            },
                            cx,
                        ),
                    ))
            }
            SettingsPage::Integrations => {
                let lb = &config.integrations.listenbrainz;
                d.child(integration_heading(
                    Some("logos/listenbrainz.svg"),
                    t!("settings.listenbrainz"),
                ))
                .child(setting_row(
                    "listenbrainz-scrobble",
                    t!("settings.scrobble"),
                    t!("settings.scrobble_info"),
                    switch(
                        "listenbrainz-scrobble-switch",
                        lb.scrobble,
                        |view, on, cx| {
                            view.update_config(|c| c.integrations.listenbrainz.scrobble = on, cx)
                        },
                        cx,
                    ),
                ))
                .child(setting_row_with_detail(
                    "listenbrainz-token",
                    t!("settings.user_token"),
                    t!("settings.user_token_info"),
                    (listenbrainz_rejected && lb.scrobble).then(|| {
                        div()
                            .text_color(colors().error)
                            .child(t!("settings.listenbrainz_rejected"))
                            .into_any_element()
                    }),
                    token_field(
                        lb.token.as_deref().unwrap_or_default(),
                        integrations,
                        token_focused,
                        cx,
                    ),
                ))
                .child(expansion_panel(
                    "listenbrainz-help",
                    t!("settings.token_help"),
                    advanced,
                    vec![token_help(cx).into_any_element()],
                    cx,
                ))
                .child(div().h(px(16.)))
                .child(integration_heading(None, t!("settings.librefm")))
                .children(librefm_rows(
                    config,
                    integrations,
                    librefm_rejected,
                    cx,
                ))
            }
            SettingsPage::Privacy => d
                .child(section_heading(t!("settings.history")))
                .child(setting_row(
                    "save-recent",
                    t!("settings.save_recent"),
                    t!("settings.save_recent_info"),
                    switch(
                        "save-recent-switch",
                        config.privacy.save_recent,
                        |view, on, cx| view.set_save_recent(on, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "remember-position",
                    t!("settings.remember_position"),
                    t!("settings.remember_position_info"),
                    switch(
                        "remember-position-switch",
                        config.privacy.remember_position,
                        |view, on, cx| view.set_remember_position(on, cx),
                        cx,
                    ),
                ))
                .child(never_remember(
                    config,
                    privacy,
                    privacy_focused,
                    open_select == Some(EXCLUSION_KIND),
                    cx,
                ))
                .child(setting_row_with_detail(
                    "clear-history",
                    t!("settings.clear_history"),
                    t!("settings.clear_history_info"),
                    privacy.cleared.then(|| {
                        div()
                            .text_color(colors().success)
                            .child(t!("settings.history_cleared"))
                            .into_any_element()
                    }),
                    danger_button("clear-history-button", t!("settings.clear"))
                        .on_click(cx.listener(|view, _, _, cx| view.clear_history(cx))),
                )),
            SettingsPage::Interface => {
                let ui = &config.interface;
                d.child(section_heading(t!("settings.window")))
                    .child(setting_row_with_detail(
                        "always-on-top",
                        t!("settings.always_on_top"),
                        t!("settings.always_on_top_info"),
                        // Wayland has no way for a program to ask.
                        (!keep_on_top_supported)
                            .then(|| t!("settings.always_on_top_wayland").into_any_element()),
                        div()
                            .when(!keep_on_top_supported, |d| {
                                d.opacity(0.4).block_mouse_except_scroll()
                            })
                            .child(switch(
                                "always-on-top-switch",
                                keep_on_top_supported && ui.always_on_top,
                                |view, on, cx| {
                                    view.update_config(|c| c.interface.always_on_top = on, cx)
                                },
                                cx,
                            )),
                    ))
                    .child(setting_row(
                        "filename-in-title",
                        t!("settings.filename_in_title"),
                        t!("settings.filename_in_title_info"),
                        switch(
                            "filename-in-title-switch",
                            ui.filename_in_title,
                            |view, on, cx| {
                                view.update_config(|c| c.interface.filename_in_title = on, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "remember-window",
                        t!("settings.remember_window"),
                        t!("settings.remember_window_info"),
                        switch(
                            "remember-window-switch",
                            ui.remember_window,
                            |view, on, cx| {
                                view.update_config(|c| c.interface.remember_window = on, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "close-to-tray",
                        t!("settings.close_to_tray"),
                        t!("settings.close_to_tray_info"),
                        switch(
                            "close-to-tray-switch",
                            ui.close_to_tray,
                            |view, on, cx| view.set_close_to_tray(on, cx),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "monochrome-tray-icon",
                        t!("settings.monochrome_tray_icon"),
                        t!("settings.monochrome_tray_icon_info"),
                        switch(
                            "monochrome-tray-icon-switch",
                            ui.monochrome_tray_icon,
                            |view, on, cx| view.set_monochrome_tray_icon(on, cx),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "song-notifications",
                        t!("settings.song_notifications"),
                        t!("settings.song_notifications_info"),
                        switch(
                            "song-notifications-switch",
                            ui.song_notifications,
                            |view, on, cx| {
                                view.update_config(|c| c.interface.song_notifications = on, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "fit-to-video",
                        t!("settings.fit_to_video"),
                        t!("settings.fit_to_video_info"),
                        select(
                            FIT_TO_VIDEO,
                            &FitToVideo::ALL.map(|v| (fit_label(v), v)),
                            ui.fit_to_video,
                            open_select == Some(FIT_TO_VIDEO),
                            |view, value, cx| {
                                view.update_config(|c| c.interface.fit_to_video = value, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(section_heading(t!("settings.playback_controls")))
                    .child(setting_row(
                        "start-compact",
                        t!("settings.start_compact"),
                        t!("settings.start_compact_info"),
                        switch(
                            "start-compact-switch",
                            ui.start_compact,
                            |view, on, cx| {
                                view.update_config(|c| c.interface.start_compact = on, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "auto-hide",
                        t!("settings.auto_hide"),
                        t!("settings.auto_hide_info"),
                        select_sized(
                            AUTO_HIDE,
                            AUTO_HIDE_SELECT_W,
                            &AutoHide::ALL.map(|v| (auto_hide_label(v), v)),
                            ui.auto_hide,
                            open_select == Some(AUTO_HIDE),
                            |view, value, cx| {
                                view.update_config(|c| c.interface.auto_hide = value, cx)
                            },
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "hide-after",
                        t!("settings.hide_after"),
                        t!("settings.hide_after_info"),
                        slider(
                            SliderDrag {
                                id: "hide-after",
                                apply: |c, f| {
                                    c.interface.hide_after_secs =
                                        (f * MAX_HIDE_AFTER_SECS as f32).round() as u32;
                                },
                            },
                            ui.hide_after_secs as f32 / MAX_HIDE_AFTER_SECS as f32,
                            t!("settings.seconds", n = ui.hide_after_secs),
                            slider_bounds,
                            cx,
                        ),
                    ))
                    .child(advanced_panel(
                        "interface-advanced",
                        advanced,
                        vec![
                            setting_row(
                                "pause-minimised",
                                t!("settings.pause_minimised"),
                                t!("settings.pause_minimised_info"),
                                switch(
                                    "pause-minimised-switch",
                                    ui.pause_when_minimised,
                                    |view, on, cx| {
                                        view.update_config(
                                            |c| c.interface.pause_when_minimised = on,
                                            cx,
                                        )
                                    },
                                    cx,
                                ),
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ))
            }
            SettingsPage::Audio => d
                .child(section_heading(t!("settings.appearance")))
                .child(setting_row(
                    "waveform",
                    t!("settings.waveform"),
                    t!("settings.waveform_info"),
                    switch(
                        "waveform-switch",
                        config.audio.waveform,
                        |view, on, cx| view.set_show_waveform(on, cx),
                        cx,
                    ),
                ))
                .child(section_heading(t!("settings.output")))
                .child(setting_row(
                    "sound-output",
                    t!("settings.sound_output"),
                    t!("settings.sound_output_info"),
                    output_select(config, audio_devices, open_select == Some(AUDIO_DEVICE), cx),
                ))
                .child(setting_row(
                    "equaliser",
                    t!("settings.equaliser"),
                    t!("settings.equaliser_info"),
                    select(
                        EQ_PRESET,
                        &EqPreset::ALL.map(|v| (eq_preset_label(v), v)),
                        config.audio.equaliser.preset,
                        open_select == Some(EQ_PRESET),
                        |view, value, cx| {
                            view.update_config(|c| c.audio.equaliser.preset = value, cx)
                        },
                        cx,
                    ),
                ))
                .when(config.audio.equaliser.preset != EqPreset::Off, |d| {
                    d.child(equaliser_editor(config, slider_bounds, cx))
                })
                .child(setting_row(
                    "normalise",
                    t!("settings.normalise"),
                    t!("settings.normalise_info"),
                    switch(
                        "normalise-switch",
                        config.audio.normalise,
                        |view, on, cx| view.set_normalise(on, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "pause-for-others",
                    t!("settings.pause_for_others"),
                    t!("settings.pause_for_others_info"),
                    switch(
                        "pause-for-others-switch",
                        config.audio.pause_for_other_players,
                        |view, on, cx| {
                            view.update_config(|c| c.audio.pause_for_other_players = on, cx)
                        },
                        cx,
                    ),
                ))
                .child(section_heading(t!("settings.audio_cds")))
                .child(setting_row(
                    "cd-import",
                    t!("settings.cd_import"),
                    t!("settings.cd_import_info"),
                    select(
                        CD_IMPORT,
                        &CdImportMode::ALL.map(|v| (cd_import_label(v), v)),
                        config.audio.cd_import,
                        open_select == Some(CD_IMPORT),
                        |view, value, cx| view.update_config(|c| c.audio.cd_import = value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "cd-format",
                    t!("settings.cd_format"),
                    t!("settings.cd_format_info"),
                    select(
                        CD_FORMAT,
                        &CdFormat::ALL.map(|v| (cd_format_label(v), v)),
                        config.audio.cd_format,
                        open_select == Some(CD_FORMAT),
                        |view, value, cx| view.update_config(|c| c.audio.cd_format = value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "cd-silent-tracks",
                    t!("settings.cd_silent_tracks"),
                    t!("settings.cd_silent_tracks_info"),
                    select(
                        CD_SILENT_TRACKS,
                        &CdSilentTracks::ALL.map(|v| (cd_silent_tracks_label(v), v)),
                        config.audio.cd_silent_tracks,
                        open_select == Some(CD_SILENT_TRACKS),
                        |view, value, cx| {
                            view.update_config(|c| c.audio.cd_silent_tracks = value, cx)
                        },
                        cx,
                    ),
                )),
            SettingsPage::Library => d
                .child(section_heading(t!("settings.library_videos")))
                .child(folder_list(
                    FolderList {
                        id: "video-folders",
                        add_id: "video-folder-add",
                        remove_id: "video-folder-remove",
                        title: t!("settings.video_folders"),
                        info: t!("settings.video_folders_info"),
                        add: t!("settings.video_folders_add"),
                        none: t!("settings.video_folders_none"),
                    },
                    &config.video.folders,
                    |view, cx| view.choose_video_folders(cx),
                    |view, i, cx| view.remove_video_folder(i, cx),
                    cx,
                ))
                .when(!config.video.added.is_empty(), |d| {
                    d.child(path_list(
                        "video-added",
                        added_strings(),
                        &config.video.added,
                        |view, i, cx| view.remove_added(Media::Video, i, cx),
                        cx,
                    ))
                })
                .when(!config.video.hidden_files.is_empty(), |d| {
                    d.child(path_list(
                        "video-hidden",
                        hidden_strings(),
                        &config.video.hidden_files,
                        |view, i, cx| view.unhide_file(Media::Video, i, cx),
                        cx,
                    ))
                })
                .when(!config.video.roots().is_empty(), |d| {
                    d.child(setting_row(
                        "video-types",
                        t!("settings.video_types"),
                        t!("settings.video_types_info"),
                        type_select(
                            VIDEO_TYPES,
                            &config.video.hidden_extensions,
                            video_types,
                            t!("settings.video_types_none_found"),
                            |view, ext, cx| view.toggle_video_extension(ext, cx),
                            open_select == Some(VIDEO_TYPES),
                            cx,
                        ),
                    ))
                    .child(setting_row(
                        "download-video-info",
                        t!("settings.download_video_info"),
                        t!("settings.download_video_info_info"),
                        switch(
                            "download-video-info-switch",
                            config.video.download_info,
                            |view, on, cx| view.set_download_video_info(on, cx),
                            cx,
                        ),
                    ))
                })
                .child(section_heading(t!("settings.library_audio")))
                .child(folder_list(
                    FolderList {
                        id: "audio-folders",
                        add_id: "audio-folder-add",
                        remove_id: "audio-folder-remove",
                        title: t!("settings.audio_folders"),
                        info: t!("settings.audio_folders_info"),
                        add: t!("settings.audio_folders_add"),
                        none: t!("settings.audio_folders_none"),
                    },
                    &config.audio.folders,
                    |view, cx| view.choose_audio_folders(cx),
                    |view, i, cx| view.remove_audio_folder(i, cx),
                    cx,
                ))
                .when(!config.audio.added.is_empty(), |d| {
                    d.child(path_list(
                        "audio-added",
                        added_strings(),
                        &config.audio.added,
                        |view, i, cx| view.remove_added(Media::Audio, i, cx),
                        cx,
                    ))
                })
                .when(!config.audio.hidden_files.is_empty(), |d| {
                    d.child(path_list(
                        "audio-hidden",
                        hidden_strings(),
                        &config.audio.hidden_files,
                        |view, i, cx| view.unhide_file(Media::Audio, i, cx),
                        cx,
                    ))
                })
                .when(!config.audio.roots().is_empty(), |d| {
                    d.child(setting_row(
                        "audio-types",
                        t!("settings.audio_types"),
                        t!("settings.audio_types_info"),
                        type_select(
                            AUDIO_TYPES,
                            &config.audio.hidden_extensions,
                            audio_types,
                            t!("settings.audio_types_none_found"),
                            |view, ext, cx| view.toggle_audio_extension(ext, cx),
                            open_select == Some(AUDIO_TYPES),
                            cx,
                        ),
                    ))
                })
                .child(setting_row(
                    "ignore-duplicates",
                    t!("settings.ignore_duplicates"),
                    t!("settings.ignore_duplicates_info"),
                    switch(
                        "ignore-duplicates-switch",
                        config.audio.ignore_duplicates,
                        |view, on, cx| view.set_ignore_duplicates(on, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "download-art",
                    t!("settings.download_art"),
                    t!("settings.download_art_info"),
                    switch(
                        "download-art-switch",
                        config.audio.download_art,
                        |view, on, cx| view.set_download_art(on, cx),
                        cx,
                    ),
                )),
            SettingsPage::Playback => d
                .child(section_heading(t!("settings.starting_playback")))
                .child(setting_row(
                    "restart-playback",
                    t!("settings.restart_playback"),
                    t!("settings.restart_playback_info"),
                    select(
                        RESTART_PLAYBACK,
                        &RestartPlayback::ALL.map(|v| (restart_label(v), v)),
                        config.general.restart_playback,
                        open_select == Some(RESTART_PLAYBACK),
                        |view, value, cx| view.set_restart_playback(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "play-on-insert",
                    t!("settings.play_on_insert"),
                    t!("settings.play_on_insert_info"),
                    select(
                        PLAY_ON_INSERT,
                        &PlayOnInsert::ALL.map(|v| (play_on_insert_label(v), v)),
                        config.general.play_on_insert,
                        open_select == Some(PLAY_ON_INSERT),
                        |view, value, cx| view.set_play_on_insert(value, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "while-playing",
                    t!("settings.while_playing"),
                    t!("settings.while_playing_info"),
                    select(
                        WHILE_PLAYING,
                        &WhilePlaying::ALL.map(|v| (while_playing_label(v), v)),
                        config.general.while_playing,
                        open_select == Some(WHILE_PLAYING),
                        |view, value, cx| view.set_while_playing(value, cx),
                        cx,
                    ),
                ))
                .child(section_heading(t!("settings.music_playback")))
                .child(setting_row(
                    "queue-album",
                    t!("settings.queue_album"),
                    t!("settings.queue_album_info"),
                    switch(
                        "queue-album-switch",
                        config.general.queue_album,
                        |view, on, cx| view.set_queue_album(on, cx),
                        cx,
                    ),
                ))
                .child(section_heading(t!("settings.bluray_discs")))
                .child(setting_row(
                    "region",
                    t!("settings.region"),
                    t!("settings.region_info"),
                    select(
                        REGION,
                        &[AUTO_REGION, "A", "B", "C"]
                            .map(|v| (t!(format!("settings.region_{v}")), v)),
                        config
                            .player
                            .fixed_region()
                            .map_or(AUTO_REGION, |r| r.letter()),
                        open_select == Some(REGION),
                        |view, value, cx| {
                            view.update_config(|c| c.player.region = value.into(), cx)
                        },
                        cx,
                    ),
                ))
                .child(setting_row(
                    "skip-menus-bluray",
                    t!("settings.skip_menus_bluray"),
                    t!("settings.skip_menus_bluray_info"),
                    switch(
                        "skip-menus-bluray-switch",
                        config.player.skip_menus_bluray,
                        |view, on, cx| view.set_skip_menus_bluray(on, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "skip-menus-uhd",
                    t!("settings.skip_menus_uhd"),
                    t!("settings.skip_menus_uhd_info"),
                    switch(
                        "skip-menus-uhd-switch",
                        config.player.skip_menus_uhd,
                        |view, on, cx| view.set_skip_menus_uhd(on, cx),
                        cx,
                    ),
                ))
                .child(setting_row(
                    "skip-menus-dvd",
                    t!("settings.skip_menus_dvd"),
                    t!("settings.skip_menus_dvd_info"),
                    switch(
                        "skip-menus-dvd-switch",
                        config.player.skip_menus_dvd,
                        |view, on, cx| view.set_skip_menus_dvd(on, cx),
                        cx,
                    ),
                ))
                // Decryption keys: what makes discs playable.
                .child(section_heading(t!("settings.decryption")))
                .child(setting_row(
                    "unlock-drive",
                    t!("settings.unlock_drive"),
                    t!("settings.unlock_drive_info"),
                    select(
                        UNLOCK_DRIVE,
                        &UnlockDrive::ALL.map(|v| (unlock_drive_label(v), v)),
                        config.player.unlock_drive,
                        open_select == Some(UNLOCK_DRIVE),
                        |view, value, cx| view.update_config(|c| c.player.unlock_drive = value, cx),
                        cx,
                    ),
                ))
                .child(keys_page(config, keys_state, cx)),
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

fn keys_page(config: &Config, state: &KeysState, cx: &mut Context<PlayerView>) -> AnyElement {
    let aacs_status: SharedString = match (&config.keydb, &state.aacs.imported) {
        (Some(path), _) => t!("keys.aacs_from_config", path = path.display()).into(),
        (None, Some(info)) => {
            let when = added_when(info.modified);
            let count = info.discs;
            if count == 1 {
                t!("keys.aacs_added.one", when = when, count = count)
            } else {
                t!("keys.aacs_added.other", when = when, count = count)
            }
            .into()
        }
        (None, None) => t!("keys.aacs_none").into(),
    };
    let user_vm0 = bdplus::user_config_path();
    let bdplus_status: SharedString = match (&state.bdplus.imported, &user_vm0) {
        (Some(_), Some(path)) => t!("keys.bdplus_overridden", path = path.display()).into(),
        (Some(info), None) => {
            let when = added_when(info.modified);
            let count = info.files;
            if count == 1 {
                t!("keys.bdplus_added.one", when = when, count = count)
            } else {
                t!("keys.bdplus_added.other", when = when, count = count)
            }
            .into()
        }
        (None, Some(path)) => t!("keys.bdplus_system", path = path.display()).into(),
        (None, None) => t!("keys.bdplus_none").into(),
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(key_section(
            t!("keys.aacs_title"),
            t!("keys.aacs_info"),
            aacs_status,
            &state.aacs,
            ("aacs", t!("keys.add_key_file"), t!("keys.replace_key_file")),
            keys::stored_path(),
            |view, cx| view.import_keys(cx),
            |view, cx| view.remove_keys(cx),
            cx,
        ))
        // Keys added in Bloom aren't used while the config names a file.
        .children(
            state
                .aacs
                .imported
                .as_ref()
                .filter(|info| !info.added.is_empty() && config.keydb.is_none())
                .map(|info| added_keys(info, cx)),
        )
        .child(div().h(px(1.)).bg(colors().border))
        .child(key_section(
            t!("keys.bdplus_title"),
            t!("keys.bdplus_info"),
            bdplus_status,
            &state.bdplus,
            ("bdplus", t!("keys.add_folder"), t!("keys.replace_folder")),
            bdplus::stored_path(),
            |view, cx| view.import_bdplus(cx),
            |view, cx| view.remove_bdplus(cx),
            cx,
        ))
        .child(
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(t!("keys.private_copy")),
        )
        .child(div().h(px(1.)).bg(colors().border))
        .child(makemkv_row(config, cx))
        .into_any_element()
}

/// Settings → Keys: the disc keys added in Bloom (Open Disc → Add Key…),
/// each with a Remove button.
fn added_keys(info: &KeyFileInfo, cx: &mut Context<PlayerView>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .child(div().text_sm().child(t!("add_key.added_title")))
        .children(info.added.iter().map(|key| {
            let (disc_id, title) = (key.disc_id.clone(), key.title.clone());
            div()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(key.title.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(colors().muted)
                                .child(key.disc_id.clone()),
                        ),
                )
                .child(
                    text_button(
                        SharedString::from(format!("added-key-remove-{}", key.disc_id)),
                        t!("common.remove"),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.remove_added_key(&disc_id, &title, cx)
                    })),
                )
        }))
}

/// "Use MakeMKV when needed": its libmmbd for discs the user's keys don't open.
fn makemkv_row(config: &Config, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let installed = mmbd::installed().is_some();
    let wanted = config.decryption == Decryption::MakeMkv;
    let (detail, colour): (SharedString, _) = if !installed {
        (t!("keys.makemkv_not_installed").into(), colors().muted)
    } else if mmbd::in_use() {
        (t!("keys.makemkv_in_use").into(), colors().success)
    } else {
        (t!("keys.makemkv_off").into(), colors().muted)
    };
    let control = switch(
        "decrypt-makemkv-switch",
        installed && wanted,
        |view, on, cx| view.set_decrypt_with_makemkv(on, cx),
        cx,
    );
    setting_row_with_detail(
        "decrypt-makemkv",
        t!("keys.makemkv"),
        t!("keys.makemkv_info"),
        Some(div().text_color(colour).child(detail).into_any_element()),
        div()
            .when(!installed, |d| d.opacity(0.4).block_mouse_except_scroll())
            .child(control),
    )
}

#[allow(clippy::too_many_arguments)]
fn key_section<T>(
    title: Cow<'static, str>,
    description: Cow<'static, str>,
    status: SharedString,
    state: &KeySection<T>,
    (id, add, replace): (&'static str, Cow<'static, str>, Cow<'static, str>),
    stored: Option<std::path::PathBuf>,
    on_import: fn(&mut PlayerView, &mut Context<PlayerView>),
    on_remove: fn(&mut PlayerView, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let label = if state.busy {
        t!("keys.adding")
    } else if state.imported.is_some() {
        replace
    } else {
        add
    };
    let buttons = div()
        .flex()
        .gap_2()
        .child(
            text_button(SharedString::from(format!("{id}-import")), label).when(!state.busy, |b| {
                b.on_click(cx.listener(move |view, _, _, cx| on_import(view, cx)))
            }),
        )
        .when(state.imported.is_some() && !state.busy, |d| {
            d.child(
                text_button(
                    SharedString::from(format!("{id}-remove")),
                    t!("common.remove"),
                )
                .on_click(cx.listener(move |view, _, _, cx| on_remove(view, cx))),
            )
        });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .child(title_with_info(id, title, description))
        .child(div().text_sm().child(status))
        .children(state.message.clone().map(|(ok, text)| {
            div()
                .text_sm()
                .text_color(if ok { colors().success } else { colors().error })
                .child(text)
        }))
        .child(buttons)
        .children(stored.filter(|_| state.imported.is_some()).map(|p| {
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(t!("keys.saved_in", path = p.display()))
        }))
}

/// When something was imported: "today", "yesterday", "5 days ago", or
/// "earlier" if unknown.
fn added_when(at: Option<std::time::SystemTime>) -> String {
    let Some(at) = at else {
        return t!("common.earlier").into_owned();
    };
    let days = at.elapsed().map_or(0, |d| d.as_secs() / 86_400);
    match days {
        0 => t!("common.today").into_owned(),
        1 => t!("common.yesterday").into_owned(),
        n => t!("common.days_ago", n = n).into_owned(),
    }
}

/// Settings → Video: where Take Screenshot saves.
fn screenshot_row(config: &Config, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let custom = config.video.screenshot_dir.clone();
    let current = custom.clone().or_else(screenshot::default_folder);
    let folder = div()
        .text_color(colors().text)
        .child(current.map_or_else(
            || t!("settings.no_folder").into_owned(),
            |p| screenshot::tilde(&p),
        ))
        .when(custom.is_none(), |d| {
            d.child(
                div()
                    .text_color(colors().muted)
                    .child(t!("settings.default")),
            )
        });
    let control = div()
        .flex()
        .gap_2()
        .when(custom.is_some(), |d| {
            d.child(
                text_button("screenshot-dir-default", t!("settings.use_default"))
                    .on_click(cx.listener(|view, _, _, cx| view.set_screenshot_dir(None, cx))),
            )
        })
        .child(
            text_button("screenshot-dir-change", t!("settings.change"))
                .on_click(cx.listener(|view, _, _, cx| view.choose_screenshot_dir(cx))),
        );
    setting_row_with_detail(
        "screenshot-folder",
        t!("settings.screenshot_folder"),
        t!("settings.screenshot_folder_info"),
        Some(folder.into_any_element()),
        control,
    )
}

/// Fits "Toggle Fullscreen".
const MOUSE_SELECT_W: f32 = 180.;

/// A skip length: digits with an "s" after them, and up / down arrows.
/// Typing, the arrow keys and the arrows all change it.
fn skip_field(
    index: usize,
    text: SharedString,
    focus: &FocusHandle,
    focused: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let field = div()
        .id(("skip-field", index))
        .key_context("TextInput")
        .field_stop(focus, SkipLength::ALL[index].label())
        .aria_value(text.clone())
        .w(px(84.))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .justify_end()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .on_click(cx.listener(move |view, _, window, cx| view.focus_skip_field(index, window, cx)))
        .on_key_down(
            cx.listener(move |view, ev: &KeyDownEvent, _, cx| view.skip_field_key(index, ev, cx)),
        )
        .child(text)
        .when(focused, |d| {
            d.child(
                div()
                    .flex_none()
                    .ml(px(1.))
                    .w(px(2.))
                    .h(px(16.))
                    .bg(colors().text),
            )
        })
        .child(
            div()
                .ml_1()
                .text_color(colors().muted)
                .child(t!("settings.seconds_suffix")),
        );
    let arrow = |id: &'static str, up: bool| {
        div()
            .id((id, index))
            .w(px(20.))
            .h(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .hover(|s| s.bg(colors().hover))
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(12.))
                    .text_color(colors().muted)
                    .when(up, |s| {
                        s.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
                    }),
            )
            .on_click(
                cx.listener(move |view, _, _, cx| {
                    view.step_skip(index, if up { 1 } else { -1 }, cx)
                }),
            )
    };
    div().flex().items_center().gap_1().child(field).child(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(arrow("skip-up", true))
            .child(arrow("skip-down", false)),
    )
}

/// Shown name of a single-click choice.
fn click_label(value: ClickAction) -> Cow<'static, str> {
    match value {
        ClickAction::PlayPause => t!("settings.mouse.play_pause"),
        ClickAction::Nothing => t!("settings.mouse.nothing"),
    }
}

/// Shown name of a double-click choice.
fn double_click_label(value: DoubleClickAction) -> Cow<'static, str> {
    match value {
        DoubleClickAction::Fullscreen => t!("settings.mouse.fullscreen"),
        DoubleClickAction::Nothing => t!("settings.mouse.nothing"),
    }
}

/// Shown name of a scroll wheel choice.
fn scroll_label(value: ScrollAction) -> Cow<'static, str> {
    match value {
        ScrollAction::Volume => t!("settings.mouse.volume"),
        ScrollAction::Nothing => t!("settings.mouse.nothing"),
    }
}

/// Shown name of a horizontal scroll choice.
fn horizontal_scroll_label(value: HorizontalScrollAction) -> Cow<'static, str> {
    match value {
        HorizontalScrollAction::Seek => t!("settings.mouse.seek"),
        HorizontalScrollAction::Nothing => t!("settings.mouse.nothing"),
    }
}

/// The heading over one service's settings, with its logo if Bloom has
/// one.
fn integration_heading(logo: Option<&'static str>, title: Cow<'static, str>) -> impl IntoElement {
    div()
        .mx_3()
        .pb_1()
        .flex()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(colors().border)
        .children(logo.map(|logo| img(logo).flex_none().w(px(14.)).h(px(16.))))
        .child(div().text_sm().text_color(colors().highlight).child(title))
}

/// Settings → Integrations → Libre.fm: the account (and connecting or
/// disconnecting it), then, once connected, whether to scrobble.
fn librefm_rows(
    config: &Config,
    state: &IntegrationsState,
    rejected: bool,
    cx: &mut Context<PlayerView>,
) -> Vec<AnyElement> {
    if !crate::scrobble::librefm_available() {
        return vec![
            setting_row_with_detail(
                "librefm-account",
                t!("settings.librefm.account"),
                t!("settings.librefm.account_info"),
                Some(t!("settings.librefm.unavailable").into_any_element()),
                div(),
            )
            .into_any_element(),
        ];
    }
    let lfm = &config.integrations.librefm;
    let connected = lfm.session.is_some();
    let detail_text =
        |text: Cow<'static, str>, colour| div().text_color(colour).child(text).into_any_element();
    let (detail, control): (AnyElement, AnyElement) = match &state.librefm {
        LibreFmLink::Starting => (
            detail_text(t!("settings.librefm.connecting"), colors().muted),
            secondary_button("librefm-cancel", t!("common.cancel"))
                .on_click(cx.listener(|view, _, _, cx| view.cancel_librefm(cx)))
                .into_any_element(),
        ),
        LibreFmLink::Waiting { url } => {
            let url = url.clone();
            (
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(t!("settings.librefm.waiting"))
                    .child(
                        div()
                            .id("librefm-open-again")
                            .text_color(colors().highlight)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child(t!("settings.librefm.open_again"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                    )
                    .into_any_element(),
                secondary_button("librefm-cancel", t!("common.cancel"))
                    .on_click(cx.listener(|view, _, _, cx| view.cancel_librefm(cx)))
                    .into_any_element(),
            )
        }
        _ if connected => {
            let user = lfm.username.clone().unwrap_or_default();
            let detail = if rejected && lfm.scrobble {
                detail_text(t!("settings.librefm.rejected"), colors().error)
            } else {
                detail_text(
                    t!("settings.librefm.connected_as", user = user),
                    colors().success,
                )
            };
            let buttons = div()
                .flex()
                .gap_2()
                .when(rejected && lfm.scrobble, |d| {
                    d.child(add_button(
                        "librefm-reconnect",
                        t!("settings.librefm.reconnect"),
                        |view, cx| view.connect_librefm(cx),
                        cx,
                    ))
                })
                .child(
                    secondary_button("librefm-disconnect", t!("settings.librefm.disconnect"))
                        .on_click(cx.listener(|view, _, _, cx| view.disconnect_librefm(cx))),
                );
            (detail, buttons.into_any_element())
        }
        link => {
            let detail = match link {
                LibreFmLink::Failed(e) => detail_text(e.to_string().into(), colors().error),
                _ => detail_text(t!("settings.librefm.not_connected"), colors().muted),
            };
            (
                detail,
                add_button(
                    "librefm-connect",
                    t!("settings.librefm.connect"),
                    |view, cx| view.connect_librefm(cx),
                    cx,
                )
                .into_any_element(),
            )
        }
    };
    let mut rows = vec![
        setting_row_with_detail(
            "librefm-account",
            t!("settings.librefm.account"),
            t!("settings.librefm.account_info"),
            Some(detail),
            control,
        )
        .into_any_element(),
    ];
    if connected {
        rows.push(
            setting_row(
                "librefm-scrobble",
                t!("settings.scrobble"),
                t!("settings.librefm.scrobble_info"),
                switch(
                    "librefm-scrobble-switch",
                    lfm.scrobble,
                    |view, on, cx| view.update_config(|c| c.integrations.librefm.scrobble = on, cx),
                    cx,
                ),
            )
            .into_any_element(),
        );
    }
    rows
}

/// Width of the ListenBrainz token field (a token is 36 characters).
const TOKEN_FIELD_W: f32 = 260.;

/// Settings → Integrations → ListenBrainz "User token": a password field
/// with a button that shows or hides what's in it.
fn token_field(
    token: &str,
    state: &IntegrationsState,
    focused: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let focus = state.token_focus.clone();
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let shown: SharedString = if state.show_token {
        token.to_string().into()
    } else {
        "•".repeat(token.chars().count()).into()
    };
    let toggle = div()
        .id("listenbrainz-token-toggle")
        .flex_none()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .tooltip(tooltip(if state.show_token {
            t!("settings.hide_token")
        } else {
            t!("settings.show_token")
        }))
        .child(
            svg()
                .path(if state.show_token {
                    "icons/eye-off.svg"
                } else {
                    "icons/eye.svg"
                })
                .size(px(16.))
                .text_color(colors().muted),
        )
        .on_click(cx.listener(|view, _, _, cx| view.toggle_token_visible(cx)));
    div()
        .id("listenbrainz-token-field")
        .key_context("TextInput")
        .field_stop(&state.token_focus, t!("settings.user_token"))
        .w(px(TOKEN_FIELD_W))
        .h(px(30.))
        .pl_3()
        .pr_1()
        .flex()
        .items_center()
        .gap_1()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .on_click(move |_, window, cx| window.focus(&focus, cx))
        .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.token_key(ev, cx)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .overflow_hidden()
                .map(|d| {
                    if token.is_empty() {
                        d.when(focused, |d| d.child(caret())).child(
                            div()
                                .truncate()
                                .text_color(colors().muted)
                                .child(t!("settings.user_token_hint")),
                        )
                    } else {
                        d.child(div().min_w(px(0.)).truncate().child(shown))
                            .when(focused, |d| d.child(caret().ml(px(1.))))
                    }
                }),
        )
        .child(toggle)
}

/// How to get a ListenBrainz user token (from the ListenBrainz API docs),
/// with links to the pages it mentions.
fn token_help(cx: &mut Context<PlayerView>) -> impl IntoElement {
    let link = |id: &'static str, url: &'static str| {
        div()
            .id(id)
            .text_color(colors().highlight)
            .cursor_pointer()
            .hover(|s| s.underline())
            .child(url.trim_start_matches("https://").trim_end_matches('/'))
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
    };
    let step = |n: usize, text: Cow<'static, str>, link: Option<Stateful<Div>>| {
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
                    .text_color(colors().muted)
                    .child(format!("{n}.")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(text)
                    .children(link),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .text_sm()
        .child(step(
            1,
            t!("settings.token_help.sign_in"),
            Some(link("listenbrainz-login", LISTENBRAINZ_LOGIN)),
        ))
        .child(step(
            2,
            t!("settings.token_help.settings"),
            Some(link("listenbrainz-settings", LISTENBRAINZ_SETTINGS)),
        ))
        .child(step(3, t!("settings.token_help.copy"), None))
        .child(
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(t!("settings.token_help.reset")),
        )
}

const LISTENBRAINZ_LOGIN: &str = "https://listenbrainz.org/login/";
const LISTENBRAINZ_SETTINGS: &str = "https://listenbrainz.org/settings/";

/// Settings → Privacy → "Never remember items matching": a field for a
/// pattern, whether it's text or a regular expression, and the patterns so
/// far.
fn never_remember(
    config: &Config,
    state: &PrivacyState,
    focused: bool,
    kind_open: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let field = text_field(
        "never-remember-field",
        &state.focus,
        &state.text,
        if state.regex {
            t!("settings.never_remember_regex_hint")
        } else {
            t!("settings.never_remember_text_hint")
        },
        focused,
        |view, ev, cx| view.exclusion_key(ev, cx),
        cx,
    );
    let add = add_button(
        "never-remember-add",
        t!("settings.add"),
        |view, cx| view.add_exclusion(cx),
        cx,
    );
    let input = div()
        .flex()
        .items_center()
        .gap_2()
        .child(field)
        .child(select_sized(
            EXCLUSION_KIND,
            EXCLUSION_KIND_W,
            &[
                (t!("settings.match.text"), false),
                (t!("settings.match.regex"), true),
            ],
            state.regex,
            kind_open,
            |view, regex, cx| view.set_exclusion_regex(regex, cx),
            cx,
        ))
        .child(add);

    let patterns = &config.privacy.never_remember;
    let list = div()
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(colors().border)
        .map(|d| {
            if patterns.is_empty() {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("settings.never_remember_none")),
                )
            } else {
                d.children(patterns.iter().enumerate().map(|(i, p)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .when(i > 0, |d| d.border_t_1().border_color(colors().border))
                        .child(
                            div()
                                .w(px(48.))
                                .flex_none()
                                .text_xs()
                                .text_color(colors().muted)
                                .child(if p.regex {
                                    t!("settings.match.regex")
                                } else {
                                    t!("settings.match.text")
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_sm()
                                .child(p.pattern.clone()),
                        )
                        .child(
                            text_button(("never-remember-remove", i), t!("common.remove"))
                                .text_sm()
                                .on_click(
                                    cx.listener(move |view, _, _, cx| view.remove_exclusion(i, cx)),
                                ),
                        )
                }))
            }
        });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(title_with_info(
            "never-remember",
            t!("settings.never_remember"),
            t!("settings.never_remember_info"),
        ))
        .child(input)
        .children(
            state
                .error
                .clone()
                .map(|e| div().text_sm().text_color(colors().error).child(e)),
        )
        .child(list)
}

/// A one-line text field (as in "Never remember items matching"): `hint`
/// shows while it's empty; key presses go to `on_key`.
fn text_field(
    id: &'static str,
    focus: &FocusHandle,
    text: &str,
    hint: Cow<'static, str>,
    focused: bool,
    on_key: impl Fn(&mut PlayerView, &KeyDownEvent, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let to_focus = focus.clone();
    div()
        .id(id)
        .key_context("TextInput")
        .track_focus(&focus.clone().tab_stop(true))
        .text_input(
            SharedString::from(hint.clone()),
            SharedString::from(text.to_string()),
        )
        .focus_visible(|s| s.border_color(colors().highlight))
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .on_click(move |_, window, cx| window.focus(&to_focus, cx))
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, _, cx| on_key(view, ev, cx)))
        .map(|d| {
            if text.is_empty() {
                d.when(focused, |d| d.child(caret()))
                    .child(div().truncate().text_color(colors().muted).child(hint))
            } else {
                d.child(div().min_w(px(0.)).truncate().child(text.to_string()))
                    .when(focused, |d| d.child(caret().ml(px(1.))))
            }
        })
}

/// The "Add" button beside a [`text_field`] (or `label` for another add).
fn add_button(
    id: &'static str,
    label: Cow<'static, str>,
    on_add: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px_4()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .cursor_pointer()
        .hover(|s| s.bg(colors().accent_hover))
        .child(label)
        .on_click(cx.listener(move |view, _, _, cx| on_add(view, cx)))
}

/// The strings and ids for a list of library folders (Settings → Library
/// → "Video folders" / "Audio folders": the folders so far, and a button to
/// choose more).
struct FolderList {
    id: &'static str,
    add_id: &'static str,
    remove_id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    add: Cow<'static, str>,
    none: Cow<'static, str>,
}

fn folder_list(
    strings: FolderList,
    folders: &[std::path::PathBuf],
    on_add: fn(&mut PlayerView, &mut Context<PlayerView>),
    on_remove: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let add = add_button(strings.add_id, strings.add, on_add, cx);
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(title_with_info(strings.id, strings.title, strings.info))
        .child(add);

    let list = div()
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(colors().border)
        .map(|d| {
            if folders.is_empty() {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(strings.none),
                )
            } else {
                d.children(folders.iter().enumerate().map(|(i, folder)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .when(i > 0, |d| d.border_t_1().border_color(colors().border))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_sm()
                                .child(folder.display().to_string()),
                        )
                        .child(
                            text_button((strings.remove_id, i), t!("common.remove"))
                                .text_sm()
                                .on_click(
                                    cx.listener(move |view, _, _, cx| on_remove(view, i, cx)),
                                ),
                        )
                }))
            }
        });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(header)
        .child(list)
}

fn added_strings() -> PathListStrings {
    PathListStrings {
        title: t!("settings.manually_added"),
        info: t!("settings.manually_added_info"),
        button: t!("common.remove"),
    }
}

fn hidden_strings() -> PathListStrings {
    PathListStrings {
        title: t!("settings.hidden_files"),
        info: t!("settings.hidden_files_info"),
        button: t!("settings.hidden_files_show"),
    }
}

/// What a [`path_list`] is called, and its rows' button.
struct PathListStrings {
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    button: Cow<'static, str>,
}

/// Settings → Library → "Manually added" (files and folders dropped on the
/// window with "Add to library", each with Remove) or "Hidden" (hidden
/// from the library, each with Show).
fn path_list(
    id: &'static str,
    strings: PathListStrings,
    items: &[std::path::PathBuf],
    on_remove: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let rows = items.iter().enumerate().map(|(i, path)| {
        let icon = if path.is_dir() {
            "icons/folder.svg"
        } else {
            "icons/file.svg"
        };
        let missing = !path.exists();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .when(i > 0, |d| d.border_t_1().border_color(colors().border))
            .child(
                svg()
                    .flex_none()
                    .path(icon)
                    .size(px(14.))
                    .text_color(colors().muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_sm()
                    .when(missing, |d| d.text_color(colors().muted))
                    .child(path.display().to_string()),
            )
            .when(missing, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("settings.added_missing")),
                )
            })
            .child(
                text_button((id, i), strings.button.clone())
                    .text_sm()
                    .on_click(cx.listener(move |view, _, _, cx| on_remove(view, i, cx))),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(title_with_info(id, strings.title.clone(), strings.info.clone()))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(colors().border)
                .children(rows),
        )
}

/// Settings → Library → "Show video types" / "Show audio types": the
/// types `found` in the folders (`None` while looking), each with a tick;
/// unticked (`hidden`) ones are left out.
fn type_select(
    id: &'static str,
    hidden: &[String],
    found: Option<&BTreeMap<String, usize>>,
    none_found: Cow<'static, str>,
    on_toggle: fn(&mut PlayerView, &str, &mut Context<PlayerView>),
    open: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let Some(found) = found else {
        return div()
            .text_color(colors().muted)
            .child(t!("settings.audio_types_looking"))
            .into_any_element();
    };
    let mut counts = found.clone();
    // Unticked types stay listed (to tick again) even if none are found now.
    for ext in hidden {
        counts.entry(ext.clone()).or_insert(0);
    }
    if counts.is_empty() {
        return div()
            .text_color(colors().muted)
            .child(none_found)
            .into_any_element();
    }
    let options: Vec<(SharedString, String, bool)> = counts
        .into_iter()
        .map(|(ext, n)| {
            let label = t!(
                "settings.audio_type",
                ext = ext.to_ascii_uppercase(),
                count = n
            );
            let shown = !hidden.contains(&ext);
            (label.into(), ext, shown)
        })
        .collect();
    let label: SharedString = if options.iter().all(|(_, _, on)| *on) {
        t!("settings.audio_types_all").into()
    } else if options.iter().all(|(_, _, on)| !*on) {
        t!("settings.audio_types_nothing").into()
    } else {
        options
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(_, ext, _)| ext.to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(", ")
            .into()
    };
    multi_select(id, AUDIO_TYPES_W, label, &options, open, on_toggle, cx)
}

fn multi_select(
    id: &'static str,
    width: f32,
    label: SharedString,
    options: &[(SharedString, String, bool)],
    open: bool,
    on_toggle: fn(&mut PlayerView, &str, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let button = div()
        .id(id)
        .w(px(width))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(if open {
            colors().highlight
        } else {
            colors().border
        })
        .bg(colors().field)
        .cursor_pointer()
        .hover(|s| s.border_color(colors().highlight))
        .gap_2()
        .role(gpui::Role::ComboBox)
        .aria_value(label.clone())
        .aria_expanded(open)
        .tab_stop_ringed()
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_select(id, cx)));

    let list = open.then(|| {
        let items = options
            .iter()
            .enumerate()
            .map(|(i, (label, value, on))| {
                let value = value.clone();
                div()
                    .id(("multi-select-option", i))
                    .checkbox(label.clone(), *on)
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(colors().hover))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(if *on {
                                colors().highlight
                            } else {
                                colors().border
                            })
                            .when(*on, |d| {
                                d.bg(colors().accent)
                                    .text_color(colors().on_accent)
                                    .text_xs()
                                    .child("✓")
                            }),
                    )
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label.clone()))
                    .on_click(cx.listener(move |view, _, _, cx| on_toggle(view, &value, cx)))
            })
            .collect::<Vec<_>>();
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id("multi-select-options")
                        .track_focus(&Scopes::scope("multi-select-options".into(), cx))
                        .role(gpui::Role::List)
                        .occlude()
                        .min_w(px(width))
                        .max_w(px(SELECT_LIST_MAX_W.max(width)))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p_1()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .bg(colors().surface)
                        .border_1()
                        .border_color(colors().border)
                        .shadow_lg()
                        .text_color(colors().text)
                        .children(items)
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| view.close_select(cx)))
                        .inertial(ScrollArea::SettingsOptions, cx),
                ),
        )
        .with_priority(1)
    });

    div()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(list)
        .into_any_element()
}

/// A setting with its title (and an "i" explaining it) on the left and its
/// control on the right.
/// `id` is a stable name for the row's elements; `title` and `info` are
/// shown.
fn setting_row(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    control: impl IntoElement,
) -> impl IntoElement {
    setting_row_with_detail(id, title, info, None, control)
}

/// [`setting_row`] with a line under the title (e.g. the current value).
fn setting_row_with_detail(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    detail: Option<AnyElement>,
    control: impl IntoElement,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("row-{id}")))
        // Names the control in it, for screen readers.
        .role(gpui::Role::Group)
        .aria_label(SharedString::from(title.clone()))
        .aria_description(SharedString::from(info.clone()))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_6()
        .p_3()
        .child(
            // Takes the remaining width and may shrink below its text's
            // natural width, so the detail wraps instead of overflowing.
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(title_with_info(id, title, info))
                .children(detail.map(|d| div().text_sm().text_color(colors().muted).child(d))),
        )
        .child(div().flex_none().child(control))
}

const SELECT_W: f32 = 150.;
/// Wide enough for a few file types ("FLAC, WAV, MP3").
const AUDIO_TYPES_W: f32 = 200.;
/// The widest a drop-down's option list grows to fit its options.
const SELECT_LIST_MAX_W: f32 = 640.0;
/// The tallest a drop-down's option list grows before it scrolls.
const SELECT_LIST_MAX_H: f32 = 320.0;
const WIDE_SELECT_W: f32 = 260.;
/// Fits "English (British)" and similar language names.
const LANGUAGE_SELECT_W: f32 = 200.;
/// Fits "In Fullscreen Only".
const AUTO_HIDE_SELECT_W: f32 = 190.;
/// Fits "Text" / "Regex".
const EXCLUSION_KIND_W: f32 = 100.;

/// Settings → Audio: "System default" plus each output device. A chosen
/// device that's unplugged stays listed (and selected) by name.
fn output_select(
    config: &Config,
    devices: &[AudioDevice],
    open: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let mut choices: Vec<(SharedString, Option<AudioDevice>)> =
        vec![(t!("settings.system_default").into(), None)];
    choices.extend(
        devices
            .iter()
            .map(|d| (d.name.clone().into(), Some(d.clone()))),
    );
    if let Some(id) = &config.audio.device
        && !devices.iter().any(|d| &d.id == id)
    {
        let name = config
            .audio
            .device_name
            .clone()
            .unwrap_or_else(|| id.clone());
        choices.push((
            t!("settings.not_connected", name = name).into(),
            Some(AudioDevice {
                id: id.clone(),
                name,
            }),
        ));
    }
    let current = choices
        .iter()
        .position(|(_, d)| d.as_ref().map(|d| &d.id) == config.audio.device.as_ref())
        .unwrap_or(0);
    let options: Vec<(SharedString, usize)> = choices
        .iter()
        .enumerate()
        .map(|(i, (label, _))| (label.clone(), i))
        .collect();
    select_sized(
        AUDIO_DEVICE,
        WIDE_SELECT_W,
        &options,
        current,
        open,
        move |view, i, cx| view.set_audio_device(choices[i].1.clone(), cx),
        cx,
    )
}

/// A drop-down select. The option list is drawn above everything else and
/// closes on an outside click or Esc.
fn select<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(L, T)],
    current: T,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    select_sized(id, SELECT_W, options, current, open, on_pick, cx)
}

pub(super) fn select_sized<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    width: f32,
    options: &[(L, T)],
    current: T,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let label: SharedString = options
        .iter()
        .find(|(_, v)| *v == current)
        .map_or_else(SharedString::default, |(l, _)| l.clone().into());
    labelled_select(id, width, label, options, Some(current), open, on_pick, cx)
}

/// A drop-down whose button says `label` whatever's picked (e.g. "Add
/// language"), ticking `current` in the list if it's given.
#[allow(clippy::too_many_arguments)]
fn labelled_select<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    width: f32,
    label: SharedString,
    options: &[(L, T)],
    current: Option<T>,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let button = div()
        .id(id)
        .w(px(width))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(if open {
            colors().highlight
        } else {
            colors().border
        })
        .bg(colors().field)
        .cursor_pointer()
        .hover(|s| s.border_color(colors().highlight))
        .gap_2()
        .role(gpui::Role::ComboBox)
        .aria_value(label.clone())
        .aria_expanded(open)
        .tab_stop_ringed()
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_select(id, cx)));

    let list = (open).then(|| {
        let items = options
            .iter()
            .enumerate()
            .map(|(i, (label, value))| {
                let (label, value): (SharedString, T) = (label.clone().into(), *value);
                let on_pick = on_pick.clone();
                let selected = current == Some(value);
                div()
                    .id(("select-option", i))
                    .option(label.clone(), selected)
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(colors().hover))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .when(selected, |d| {
                        d.child(div().text_color(colors().highlight).child("✓"))
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_select(cx);
                        on_pick(view, value, cx);
                    }))
            })
            .collect::<Vec<_>>();
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id("select-options")
                        // Takes the focus as it opens; Tab keeps to it.
                        .track_focus(&Scopes::scope("select-options".into(), cx))
                        .role(gpui::Role::ListBox)
                        .occlude()
                        // As wide as the longest option (e.g. a long sound
                        // device name), within reason.
                        .min_w(px(width))
                        .max_w(px(SELECT_LIST_MAX_W.max(width)))
                        // Long lists (fonts, languages) scroll.
                        .max_h(px(SELECT_LIST_MAX_H))
                        .overflow_y_scroll()
                        .p_1()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .bg(colors().surface)
                        .border_1()
                        .border_color(colors().border)
                        .shadow_lg()
                        .text_color(colors().text)
                        .children(items)
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| view.close_select(cx)))
                        .inertial(ScrollArea::SettingsOptions, cx),
                ),
        )
        .with_priority(1)
    });

    // Column layout puts the anchored list just below the button, its
    // right edge lined up with the button's: lists wider than the button
    // grow leftwards, into the dialog rather than out of it.
    div()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(list)
        .into_any_element()
}

/// A setting's title followed by its "i" tooltip.
fn title_with_info(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(title)
        .child(info_icon(SharedString::from(format!("info-{id}")), info))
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

/// Heading over a group of settings on a page.
fn section_heading(title: Cow<'static, str>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("heading-{title}")))
        .heading(SharedString::from(title.to_string()), 2)
        .mx_3()
        .pb_1()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .text_color(colors().highlight)
        .child(title)
}

/// Shown name of a "Restart playback" choice.
fn unlock_drive_label(value: UnlockDrive) -> Cow<'static, str> {
    match value {
        UnlockDrive::Never => t!("settings.restart.never"),
        UnlockDrive::Ask => t!("settings.restart.ask"),
        UnlockDrive::Always => t!("settings.restart.always"),
    }
}

fn play_on_insert_label(value: PlayOnInsert) -> Cow<'static, str> {
    match value {
        PlayOnInsert::Never => t!("settings.restart.never"),
        PlayOnInsert::Ask => t!("settings.restart.ask"),
        PlayOnInsert::Always => t!("settings.restart.always"),
    }
}

fn cd_format_label(value: CdFormat) -> Cow<'static, str> {
    match value {
        CdFormat::Flac => t!("settings.cd_format.flac"),
        CdFormat::Mp3Cbr320 => t!("settings.cd_format.mp3_320"),
        CdFormat::Mp3V0 => t!("settings.cd_format.mp3_v0"),
    }
}

fn cd_silent_tracks_label(value: CdSilentTracks) -> Cow<'static, str> {
    match value {
        CdSilentTracks::Remove => t!("settings.cd_silent_tracks.remove"),
        CdSilentTracks::Combine => t!("settings.cd_silent_tracks.combine"),
        CdSilentTracks::Keep => t!("settings.cd_silent_tracks.keep"),
    }
}

fn cd_import_label(value: CdImportMode) -> Cow<'static, str> {
    match value {
        CdImportMode::Secure => t!("settings.cd_import.secure"),
        CdImportMode::Fast => t!("settings.cd_import.fast"),
    }
}

fn while_playing_label(value: WhilePlaying) -> Cow<'static, str> {
    match value {
        WhilePlaying::Play => t!("settings.while_playing.play"),
        WhilePlaying::Queue => t!("settings.while_playing.queue"),
        WhilePlaying::Ask => t!("settings.while_playing.ask"),
        WhilePlaying::Ignore => t!("settings.while_playing.ignore"),
    }
}

fn restart_label(value: RestartPlayback) -> Cow<'static, str> {
    match value {
        RestartPlayback::Always => t!("settings.restart.always"),
        RestartPlayback::Ask => t!("settings.restart.ask"),
        RestartPlayback::Never => t!("settings.restart.never"),
    }
}

/// Shown name of a theme choice.
fn theme_label(value: Theme) -> Cow<'static, str> {
    match value {
        Theme::Dark => t!("settings.theme.dark"),
        Theme::Light => t!("settings.theme.light"),
        Theme::HighContrast => t!("settings.theme.high_contrast"),
        Theme::System => t!("settings.theme.system"),
    }
}

fn text_size_label(value: TextSize) -> Cow<'static, str> {
    match value {
        TextSize::System => t!("settings.text_size.system"),
        TextSize::Normal => "100%".into(),
        TextSize::Large => "115%".into(),
        TextSize::Larger => "130%".into(),
        TextSize::Largest => "150%".into(),
    }
}

fn reduce_motion_label(value: ReduceMotion) -> Cow<'static, str> {
    match value {
        ReduceMotion::System => t!("settings.reduce_motion.system"),
        ReduceMotion::On => t!("common.on"),
        ReduceMotion::Off => t!("common.off"),
    }
}

/// Switch track and knob sizes.
const SWITCH_W: f32 = 36.;
const SWITCH_H: f32 = 20.;
const SWITCH_KNOB: f32 = 14.;

/// On/off switch: an accent-coloured track with the knob on the right when
/// on, a plain track with it on the left when off. Clicking flips it.
pub(super) fn switch(
    id: &'static str,
    on: bool,
    on_change: fn(&mut PlayerView, bool, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let inset = (SWITCH_H - SWITCH_KNOB) / 2.;
    div()
        .id(id)
        .role(gpui::Role::Switch)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .tab_stop_ringed()
        .flex_none()
        .relative()
        .w(px(SWITCH_W))
        .h(px(SWITCH_H))
        .rounded_full()
        .cursor_pointer()
        .bg(if on {
            colors().accent
        } else {
            colors().control
        })
        .border_1()
        .border_color(if on { colors().accent } else { colors().border })
        .hover(|s| s.border_color(colors().highlight))
        .child(
            div()
                .absolute()
                .top(px(inset - 1.))
                .when(on, |d| d.right(px(inset - 1.)))
                .when(!on, |d| d.left(px(inset - 1.)))
                .size(px(SWITCH_KNOB))
                .rounded_full()
                .bg(colors().knob)
                .shadow_sm(),
        )
        .on_click(cx.listener(move |view, _, _, cx| on_change(view, !on, cx)))
}

/// How long the "Advanced Options" panel takes to open or close.
pub(super) const ADVANCED_ANIMATION: Duration = Duration::from_millis(220);
/// How far the content slides while it fades in or out.
const ADVANCED_SLIDE: f32 = 8.0;

/// Whether a page's "Advanced Options" are expanded, and the opening or
/// closing animation to play (bumped `generation` per toggle; `None` when
/// settled).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Advanced {
    pub open: bool,
    pub animation: Option<u32>,
}

/// Full-width "Advanced Options" section at the bottom of a page: a header
/// with a chevron that expands to show `rows`, fading and sliding in.
/// See [`expansion_panel`].
fn advanced_panel(
    id: &'static str,
    state: Advanced,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    expansion_panel(id, t!("settings.advanced"), state, rows, cx)
}

/// A full-width section that expands to show `rows` when its header
/// (`title` and a chevron) is clicked. Each page has one, its state being
/// [`Advanced`].
fn expansion_panel(
    id: &'static str,
    title: Cow<'static, str>,
    state: Advanced,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let group: SharedString = format!("{id}-header").into();
    // Rotation of the chevron (0 = down, 1 = up) and the content's
    // visibility, for animation progress `t`.
    let open = state.open;
    let shown = move |t: f32| if open { t } else { 1.0 - t };
    let animation = || Animation::new(ADVANCED_ANIMATION).with_easing(ease_out_quint());

    let chevron = |shown: f32| {
        svg()
            .path("icons/chevron-down.svg")
            .flex_none()
            .size(px(16.))
            .text_color(colors().muted)
            .group_hover(group.clone(), |s| s.text_color(colors().highlight))
            // Turns to point up as the panel opens.
            .with_transformation(Transformation::rotate(radians(
                std::f32::consts::PI * shown,
            )))
    };
    let chevron = match state.animation {
        Some(generation) => chevron(shown(0.0))
            .with_animation(
                ElementId::NamedInteger(format!("{id}-chevron").into(), generation as u64),
                animation(),
                move |el, t| {
                    el.with_transformation(Transformation::rotate(radians(
                        std::f32::consts::PI * shown(t),
                    )))
                },
            )
            .into_any_element(),
        None => chevron(if open { 1.0 } else { 0.0 }).into_any_element(),
    };

    let header = div()
        .id(id)
        .group(group.clone())
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .cursor_pointer()
        .bg(colors().hover)
        .child(
            div()
                .flex_1()
                .group_hover(group.clone(), |s| s.text_color(colors().highlight))
                .child(title),
        )
        .child(chevron)
        .on_click(cx.listener(|view, _, _, cx| view.toggle_advanced(cx)));

    // While closing, the content stays until its fade-out finishes.
    let body = (open || state.animation.is_some()).then(|| {
        let body = |shown: f32| {
            div()
                .relative()
                .top(px(-ADVANCED_SLIDE * (1.0 - shown)))
                .opacity(shown)
                .border_t_1()
                .border_color(colors().border)
        };
        match state.animation {
            Some(generation) => body(shown(0.0))
                .children(rows)
                .with_animation(
                    ElementId::NamedInteger(format!("{id}-body").into(), generation as u64),
                    animation(),
                    move |el, t| {
                        let v = shown(t);
                        el.top(px(-ADVANCED_SLIDE * (1.0 - v))).opacity(v)
                    },
                )
                .into_any_element(),
            None => body(1.0).children(rows).into_any_element(),
        }
    });

    div()
        .w_full()
        // Full height in the page's column, which then scrolls: as it clips
        // (`overflow_hidden`), flex would otherwise squeeze it to fit,
        // cutting off its last rows.
        .flex_none()
        .flex()
        .flex_col()
        .mt_2()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(colors().border)
        .child(header)
        .children(body)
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

/// Shown name of an HDR tone-mapping choice.
fn tone_mapping_label(value: ToneMapping) -> Cow<'static, str> {
    match value {
        ToneMapping::Auto => t!("settings.tone.auto"),
        ToneMapping::Bt2390 => t!("settings.tone.bt2390"),
        ToneMapping::Bt2446a => t!("settings.tone.bt2446a"),
        ToneMapping::Spline => t!("settings.tone.spline"),
        ToneMapping::Filmic => t!("settings.tone.filmic"),
        ToneMapping::Mobius => t!("settings.tone.mobius"),
        ToneMapping::Reinhard => t!("settings.tone.reinhard"),
        ToneMapping::Off => t!("settings.tone.off"),
    }
}

fn contrast_label(value: ContrastRecovery) -> Cow<'static, str> {
    match value {
        ContrastRecovery::Off => t!("common.off"),
        ContrastRecovery::Low => t!("settings.contrast.low"),
        ContrastRecovery::Medium => t!("settings.contrast.medium"),
        ContrastRecovery::High => t!("settings.contrast.high"),
    }
}

fn gamut_label(value: GamutMapping) -> Cow<'static, str> {
    match value {
        GamutMapping::Perceptual => t!("settings.gamut.perceptual"),
        GamutMapping::Relative => t!("settings.gamut.relative"),
        GamutMapping::Saturation => t!("settings.gamut.saturation"),
        GamutMapping::Desaturate => t!("settings.gamut.desaturate"),
        GamutMapping::Clip => t!("settings.gamut.clip"),
    }
}

/// What's known about updates, and the button to look (or to see the one
/// found).
fn update_row(update: &UpdateState, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let button = if update.has_dialog() {
        secondary_button("update-show", t!("settings.update_show"))
            .on_click(cx.listener(|view, _, _, cx| view.show_update(cx)))
    } else if matches!(update, UpdateState::Checking) {
        secondary_button("update-check", t!("settings.update_check")).opacity(0.5)
    } else {
        secondary_button("update-check", t!("settings.update_check"))
            .on_click(cx.listener(|view, _, _, cx| view.check_for_update(true, cx)))
    };
    setting_row(
        "update-now",
        t!("settings.update_version"),
        update.status(),
        button,
    )
}

fn upscaling_label(value: SdUpscaling) -> Cow<'static, str> {
    match value {
        SdUpscaling::Standard => t!("settings.sd_upscaling_standard"),
        SdUpscaling::HighQuality => t!("settings.sd_upscaling_high"),
    }
}

fn processing_label(value: HdrProcessing) -> Cow<'static, str> {
    match value {
        HdrProcessing::Gpu => t!("settings.hdr_processing_gpu"),
        HdrProcessing::Cpu => t!("settings.hdr_processing_cpu"),
    }
}

/// Shown name of a "Resize window to fit video" choice.
fn fit_label(value: FitToVideo) -> Cow<'static, str> {
    match value {
        FitToVideo::Never => t!("settings.fit.never"),
        FitToVideo::Always => t!("settings.fit.always"),
    }
}

/// Shown name of an "Auto-hide controls" choice.
fn auto_hide_label(value: AutoHide) -> Cow<'static, str> {
    match value {
        AutoHide::Fullscreen => t!("settings.auto_hide.fullscreen"),
        AutoHide::Always => t!("settings.auto_hide.always"),
        AutoHide::Never => t!("settings.auto_hide.never"),
    }
}

/// Shown name of an equaliser preset.
fn eq_preset_label(value: EqPreset) -> Cow<'static, str> {
    match value {
        EqPreset::Off => t!("common.off"),
        EqPreset::BassBoost => t!("settings.eq.bass_boost"),
        EqPreset::TrebleBoost => t!("settings.eq.treble_boost"),
        EqPreset::Rock => t!("settings.eq.rock"),
        EqPreset::Pop => t!("settings.eq.pop"),
        EqPreset::Jazz => t!("settings.eq.jazz"),
        EqPreset::Classical => t!("settings.eq.classical"),
        EqPreset::Electronic => t!("settings.eq.electronic"),
        EqPreset::Acoustic => t!("settings.eq.acoustic"),
        EqPreset::Vocal => t!("settings.eq.vocal"),
        EqPreset::Loudness => t!("settings.eq.loudness"),
        EqPreset::Custom => t!("settings.eq.custom"),
    }
}

/// The equaliser's bands' slider ids…
const EQ_SLIDERS: [&str; 10] = [
    "eq-band-0",
    "eq-band-1",
    "eq-band-2",
    "eq-band-3",
    "eq-band-4",
    "eq-band-5",
    "eq-band-6",
    "eq-band-7",
    "eq-band-8",
    "eq-band-9",
];
/// …and what dragging each does: its gain, from -12 dB at the bottom to
/// +12 dB at the top.
const EQ_APPLY: [fn(&mut Config, f32); 10] = [
    |c, f| set_eq_band(c, 0, f),
    |c, f| set_eq_band(c, 1, f),
    |c, f| set_eq_band(c, 2, f),
    |c, f| set_eq_band(c, 3, f),
    |c, f| set_eq_band(c, 4, f),
    |c, f| set_eq_band(c, 5, f),
    |c, f| set_eq_band(c, 6, f),
    |c, f| set_eq_band(c, 7, f),
    |c, f| set_eq_band(c, 8, f),
    |c, f| set_eq_band(c, 9, f),
];

fn set_eq_band(c: &mut Config, band: usize, fraction: f32) {
    let db = (fraction * 2.0 - 1.0) * bloom_media::EQ_MAX_GAIN;
    c.audio.equaliser.set_band(band, db);
}

/// A band's frequency, short: "31", "1k", "16k".
fn band_label(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{}k", hz / 1000.0)
    } else {
        format!("{hz}")
    }
}

/// A gain, with its sign: "+3", "−1.5", "0".
fn gain_label(db: f32) -> String {
    if db.abs() < 0.05 {
        "0".into()
    } else if db > 0.0 {
        format!("+{db}")
    } else {
        format!("\u{2212}{}", -db)
    }
}

const EQ_TRACK_H: f32 = 120.;

/// Settings → Audio → "Equaliser": a vertical slider for each band, showing
/// the curve in use. Moving one adjusts it (as "Custom").
fn equaliser_editor(
    config: &Config,
    slider_bounds: &SliderBounds,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let eq = &config.audio.equaliser;
    let gains = eq.gains().unwrap_or_default();
    let max = bloom_media::EQ_MAX_GAIN;
    let scale = div()
        .flex_none()
        .h(px(EQ_TRACK_H))
        .mt(px(20.))
        .flex()
        .flex_col()
        .justify_between()
        .items_end()
        .text_xs()
        .text_color(colors().muted)
        .child(format!("+{max} dB"))
        .child("0 dB")
        .child(format!("\u{2212}{max} dB"));
    let bands = bloom_media::EQ_BANDS.iter().enumerate().map(|(i, hz)| {
        let fraction = (gains[i] / max + 1.0) / 2.0;
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .h(px(16.))
                    .text_xs()
                    .text_color(colors().muted)
                    .child(gain_label(gains[i])),
            )
            .child(vertical_slider(
                SliderDrag {
                    id: EQ_SLIDERS[i],
                    apply: EQ_APPLY[i],
                },
                fraction,
                slider_bounds,
                cx,
            ))
            .child(div().text_xs().child(band_label(*hz)))
    });
    div()
        .mx_3()
        .mb_2()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(colors().border)
        .child(
            div()
                .flex()
                .gap_3()
                .child(scale)
                .child(div().flex_1().flex().children(bands)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("settings.eq.hint")),
                )
                .child(
                    secondary_button("eq-reset", t!("settings.eq.reset")).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.update_config(
                                |c| {
                                    c.audio.equaliser.preset = EqPreset::Custom;
                                    c.audio.equaliser.custom = Default::default();
                                },
                                cx,
                            )
                        },
                    )),
                ),
        )
}

/// A slider standing up, at `fraction` (0 at the bottom, 1 at the top),
/// its fill running from the middle. Dragged like [`slider`].
fn vertical_slider(
    drag: SliderDrag,
    fraction: f32,
    bounds: &SliderBounds,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let fraction = fraction.clamp(0.0, 1.0);
    let group: SharedString = format!("{}-slider", drag.id).into();
    let bounds = bounds.clone();
    let (fill_top, fill_h) = if fraction >= 0.5 {
        (1.0 - fraction, fraction - 0.5)
    } else {
        (0.5, 0.5 - fraction)
    };
    div()
        .id(drag.id)
        .map(|d| {
            let spoken = SharedString::from(format!("{}%", (fraction * 100.0).round()));
            keyboard_slider(d, drag, fraction, spoken, cx)
        })
        .group(group.clone())
        .relative()
        .w(px(20.))
        .h(px(EQ_TRACK_H))
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.begin_slider_drag(drag, ev.position, cx);
            }),
        )
        .child(
            canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(drag.id, b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(8.))
                .w(px(4.))
                .rounded_full()
                .bg(colors().control),
        )
        // The 0 dB line.
        .child(
            div()
                .absolute()
                .top(gpui::relative(0.5))
                .left(px(4.))
                .w(px(12.))
                .h(px(1.))
                .bg(colors().border),
        )
        .child(
            div()
                .absolute()
                .top(gpui::relative(fill_top))
                .h(gpui::relative(fill_h))
                .left(px(8.))
                .w(px(4.))
                .rounded_full()
                .bg(colors().accent),
        )
        .child(
            div()
                .absolute()
                .top(gpui::relative(1.0 - fraction))
                .mt(px(-SLIDER_KNOB / 2.))
                .left(px(10. - SLIDER_KNOB / 2.))
                .size(px(SLIDER_KNOB))
                .rounded_full()
                .bg(colors().knob)
                .border_1()
                .border_color(colors().border)
                .shadow_sm()
                .group_hover(group, |s| s.border_2().border_color(colors().highlight)),
        )
}

/// Where each settings slider was last drawn, by id (for mapping drags).
pub(super) type SliderBounds = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

/// A settings slider being dragged: which one, and how a position along it
/// (0..=1) changes the config.
#[derive(Clone, Copy)]
pub(super) struct SliderDrag {
    pub id: &'static str,
    pub apply: fn(&mut Config, f32),
}

const SLIDER_W: f32 = 160.;
const SLIDER_KNOB: f32 = 14.;

/// How far one press of an arrow key (or a screen reader's step) moves a
/// slider.
const SLIDER_STEP: f32 = 0.05;

/// A slider's role and value for screen readers, and its keys: arrows (and
/// a screen reader's increment and decrement) step it.
fn keyboard_slider(
    d: Stateful<Div>,
    drag: SliderDrag,
    fraction: f32,
    spoken: SharedString,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let step = |by: f32, cx: &mut Context<PlayerView>| {
        let player = cx.entity().downgrade();
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = player.update(cx, |view, cx| view.set_slider(drag, fraction + by, cx));
        }
    };
    d.role(gpui::Role::Slider)
        .aria_numeric_value(f64::from((fraction * 100.0).round()))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .aria_value(spoken)
        .tab_stop_ringed()
        .on_a11y_action(gpui::AccessibleAction::Increment, step(SLIDER_STEP, cx))
        .on_a11y_action(gpui::AccessibleAction::Decrement, step(-SLIDER_STEP, cx))
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, _, cx| {
            let by = match ev.keystroke.key.as_str() {
                "right" | "up" => SLIDER_STEP,
                "left" | "down" => -SLIDER_STEP,
                "home" => -1.0,
                "end" => 1.0,
                _ => return,
            };
            view.set_slider(drag, fraction + by, cx);
            cx.stop_propagation();
        }))
}

/// Horizontal slider at `fraction` (0..=1) with its value shown beside it.
/// Press anywhere on it and drag; the panel follows the drag.
fn slider(
    drag: SliderDrag,
    fraction: f32,
    value: Cow<'static, str>,
    bounds: &SliderBounds,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let fraction = fraction.clamp(0.0, 1.0);
    let group: SharedString = format!("{}-slider", drag.id).into();
    let bounds = bounds.clone();
    let track = div()
        .id(drag.id)
        .map(|d| keyboard_slider(d, drag, fraction, SharedString::from(value.clone()), cx))
        .group(group.clone())
        .relative()
        .w(px(SLIDER_W))
        .h(px(20.))
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.begin_slider_drag(drag, ev.position, cx);
            }),
        )
        // Records where the slider is on screen, for mapping drags.
        .child(
            canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(drag.id, b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(4.))
                .rounded_full()
                .bg(colors().control),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(8.))
                .h(px(4.))
                .w(gpui::relative(fraction))
                .rounded_full()
                .bg(colors().accent),
        )
        .child(
            div()
                .absolute()
                .left(gpui::relative(fraction))
                .top(px(10. - SLIDER_KNOB / 2.))
                .ml(px(-SLIDER_KNOB / 2.))
                .size(px(SLIDER_KNOB))
                .rounded_full()
                .bg(colors().knob)
                .border_1()
                .border_color(colors().border)
                .shadow_sm()
                .group_hover(group, |s| s.border_2().border_color(colors().highlight)),
        );
    div().flex().items_center().gap_3().child(track).child(
        div()
            .w(px(40.))
            .flex_none()
            .text_sm()
            .text_color(colors().muted)
            .child(value),
    )
}

/// Settings → Subtitles: which subtitles show, and how text subtitles look.
fn subtitles_page(
    d: Stateful<Div>,
    config: &Config,
    font: (&AutocompleteState, bool),
    open_select: Option<&'static str>,
    advanced: Advanced,
    slider_bounds: &SliderBounds,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let s = &config.subtitles;
    d.child(section_heading(t!("settings.subtitles_choosing")))
        .child(subtitle_languages(
            config,
            open_select == Some(SUBTITLE_LANGUAGE),
            cx,
        ))
        .child(setting_row(
            "subtitles-show",
            t!("settings.subtitles_show"),
            t!("settings.subtitles_show_info"),
            switch(
                "subtitles-show-switch",
                s.show_by_default,
                |view, on, cx| view.update_config(|c| c.subtitles.show_by_default = on, cx),
                cx,
            ),
        ))
        .child(section_heading(t!("settings.subtitles_style")))
        .child(
            div()
                .px_3()
                .text_sm()
                .text_color(colors().muted)
                .child(t!("settings.subtitles_style_note")),
        )
        .child(div().p_3().child(super::subtitle_text::preview(
            &t!("settings.subtitles_preview"),
            s,
            colors().subtitle_preview,
            colors().subtitle_preview_alt,
        )))
        .child(setting_row(
            "subtitles-font",
            t!("settings.subtitles_font"),
            t!("settings.subtitles_font_info"),
            font_field(s.font.as_deref(), font, cx),
        ))
        .child(setting_row(
            "subtitles-size",
            t!("settings.subtitles_size"),
            t!("settings.subtitles_size_info"),
            slider(
                SliderDrag {
                    id: "subtitles-size",
                    apply: |c, f| c.subtitles.size = in_range(SUBTITLE_SIZE, 5, f),
                },
                fraction_of(SUBTITLE_SIZE, s.size),
                t!("settings.percent", n = s.size),
                slider_bounds,
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-colour",
            t!("settings.subtitles_colour"),
            t!("settings.subtitles_colour_info"),
            swatches(
                "subtitles-colour",
                &s.colour,
                |c, hex| c.subtitles.colour = hex,
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-outline",
            t!("settings.subtitles_outline"),
            t!("settings.subtitles_outline_info"),
            select(
                SUBTITLE_OUTLINE,
                &Outline::ALL.map(|v| (outline_label(v), v)),
                s.outline,
                open_select == Some(SUBTITLE_OUTLINE),
                |view, v, cx| view.update_config(|c| c.subtitles.outline = v, cx),
                cx,
            ),
        ))
        .when(s.outline != Outline::None || s.shadow, |d| {
            d.child(setting_row(
                "subtitles-outline-colour",
                t!("settings.subtitles_outline_colour"),
                t!("settings.subtitles_outline_colour_info"),
                swatches(
                    "subtitles-outline-colour",
                    &s.outline_colour,
                    |c, hex| c.subtitles.outline_colour = hex,
                    cx,
                ),
            ))
        })
        .child(setting_row(
            "subtitles-shadow",
            t!("settings.subtitles_shadow"),
            t!("settings.subtitles_shadow_info"),
            switch(
                "subtitles-shadow-switch",
                s.shadow,
                |view, on, cx| view.update_config(|c| c.subtitles.shadow = on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-background",
            t!("settings.subtitles_background"),
            t!("settings.subtitles_background_info"),
            switch(
                "subtitles-background-switch",
                s.background,
                |view, on, cx| view.update_config(|c| c.subtitles.background = on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-position",
            t!("settings.subtitles_position"),
            t!("settings.subtitles_position_info"),
            slider(
                SliderDrag {
                    id: "subtitles-position",
                    apply: |c, f| c.subtitles.position = in_range(SUBTITLE_POSITION, 1, f),
                },
                fraction_of(SUBTITLE_POSITION, s.position),
                t!("settings.percent", n = s.position),
                slider_bounds,
                cx,
            ),
        ))
        .child(advanced_panel(
            "subtitles-advanced",
            advanced,
            vec![
                setting_row(
                    "subtitles-forced",
                    t!("settings.subtitles_forced"),
                    t!("settings.subtitles_forced_info"),
                    switch(
                        "subtitles-forced-switch",
                        s.forced,
                        |view, on, cx| view.update_config(|c| c.subtitles.forced = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-find-files",
                    t!("settings.subtitles_find_files"),
                    t!("settings.subtitles_find_files_info"),
                    switch(
                        "subtitles-find-files-switch",
                        s.find_files,
                        |view, on, cx| view.update_config(|c| c.subtitles.find_files = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-encoding",
                    t!("settings.subtitles_encoding"),
                    t!("settings.subtitles_encoding_info"),
                    select_sized(
                        SUBTITLE_ENCODING,
                        WIDE_SELECT_W,
                        &SubtitleEncoding::ALL.map(|v| (encoding_label(v), v)),
                        s.encoding,
                        open_select == Some(SUBTITLE_ENCODING),
                        |view, v, cx| view.update_config(|c| c.subtitles.encoding = v, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-bold",
                    t!("settings.subtitles_bold"),
                    t!("settings.subtitles_bold_info"),
                    switch(
                        "subtitles-bold-switch",
                        s.bold,
                        |view, on, cx| view.update_config(|c| c.subtitles.bold = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-alignment",
                    t!("settings.subtitles_alignment"),
                    t!("settings.subtitles_alignment_info"),
                    select(
                        SUBTITLE_ALIGNMENT,
                        &Alignment::ALL.map(|v| (alignment_label(v), v)),
                        s.alignment,
                        open_select == Some(SUBTITLE_ALIGNMENT),
                        |view, v, cx| view.update_config(|c| c.subtitles.alignment = v, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-background-colour",
                    t!("settings.subtitles_background_colour"),
                    t!("settings.subtitles_background_colour_info"),
                    swatches(
                        "subtitles-background-colour",
                        &s.background_colour,
                        |c, hex| c.subtitles.background_colour = hex,
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-background-opacity",
                    t!("settings.subtitles_background_opacity"),
                    t!("settings.subtitles_background_opacity_info"),
                    slider(
                        SliderDrag {
                            id: "subtitles-background-opacity",
                            apply: |c, f| c.subtitles.background_opacity = in_range(0..=100, 5, f),
                        },
                        s.background_opacity as f32 / 100.0,
                        t!("settings.percent", n = s.background_opacity),
                        slider_bounds,
                        cx,
                    ),
                )
                .into_any_element(),
            ],
            cx,
        ))
}

/// A slider position (0..=1) as a value in `range`, to the nearest `step`.
fn in_range(range: std::ops::RangeInclusive<u32>, step: u32, fraction: f32) -> u32 {
    let (lo, hi) = (*range.start() as f32, *range.end() as f32);
    let value = lo + fraction.clamp(0.0, 1.0) * (hi - lo);
    let step = step.max(1) as f32;
    ((value / step).round() * step).clamp(lo, hi) as u32
}

/// Where `value` sits in `range`, 0..=1.
fn fraction_of(range: std::ops::RangeInclusive<u32>, value: u32) -> f32 {
    let (lo, hi) = (*range.start(), *range.end());
    (value.clamp(lo, hi) - lo) as f32 / (hi - lo).max(1) as f32
}

/// Languages offered for subtitles (ISO 639-3): those discs and files
/// most often carry.
const SUBTITLE_LANGUAGES: [&str; 46] = [
    "ara", "bul", "cat", "ces", "cym", "dan", "deu", "ell", "eng", "est", "eus", "fas", "fil",
    "fin", "fra", "gle", "glg", "heb", "hin", "hrv", "hun", "ind", "isl", "ita", "jpn", "kor",
    "lav", "lit", "msa", "nld", "nor", "pol", "por", "ron", "rus", "slk", "slv", "spa", "srp",
    "swe", "tam", "tel", "tha", "tur", "ukr", "vie",
];

/// "Preferred languages": the subtitle languages wanted, most wanted
/// first, each to move up or remove, and a drop-down to add another. With
/// none chosen, the system's language.
fn subtitle_languages(
    config: &Config,
    open: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    use super::media_menu::language_name;
    let chosen = &config.subtitles.languages;
    let mut options: Vec<(SharedString, &'static str)> = SUBTITLE_LANGUAGES
        .iter()
        // Chinese: a disc's tracks say "zho" (or "chi").
        .chain(&["zho"])
        .filter(|code| !chosen.iter().any(|c| c == *code))
        .map(|&code| (language_name(code).into(), code))
        .collect();
    options.sort_by(|a, b| a.0.cmp(&b.0));
    let add = labelled_select(
        SUBTITLE_LANGUAGE,
        LANGUAGE_SELECT_W,
        t!("settings.subtitles_add_language").into(),
        &options,
        None,
        open,
        |view, code: &'static str, cx| {
            view.update_config(
                |c| {
                    let languages = &mut c.subtitles.languages;
                    // The system's language was the one wanted till now:
                    // it stays first.
                    if languages.is_empty() {
                        let system = bloom_engine::languages::system();
                        if system != code {
                            languages.push(system.to_string());
                        }
                    }
                    languages.push(code.to_string());
                },
                cx,
            )
        },
        cx,
    );
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(title_with_info(
            "subtitle-languages",
            t!("settings.subtitles_languages"),
            t!("settings.subtitles_languages_info"),
        ))
        .child(add);

    let row = |i: usize| {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .when(i > 0, |d| d.border_t_1().border_color(colors().border))
    };
    let rows: Vec<AnyElement> = if chosen.is_empty() {
        vec![
            row(0)
                .child(div().flex_1().text_sm().child(t!(
                    "settings.subtitles_system_language",
                    name = language_name(bloom_engine::languages::system())
                )))
                .into_any_element(),
        ]
    } else {
        chosen
            .iter()
            .enumerate()
            .map(|(i, code)| {
                row(i)
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .text_sm()
                            .text_color(colors().muted)
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_sm()
                            .child(language_name(code)),
                    )
                    .when(i > 0, |d| {
                        d.child(
                            text_button(("subtitle-language-up", i), t!("settings.move_up"))
                                .text_sm()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.update_config(|c| c.subtitles.languages.swap(i - 1, i), cx)
                                })),
                        )
                    })
                    .child(
                        text_button(("subtitle-language-remove", i), t!("common.remove"))
                            .text_sm()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.update_config(
                                    |c| {
                                        if i < c.subtitles.languages.len() {
                                            c.subtitles.languages.remove(i);
                                        }
                                    },
                                    cx,
                                )
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    };
    div().flex().flex_col().gap_2().p_3().child(header).child(
        div()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(colors().border)
            .children(rows),
    )
}

/// Width of the subtitle font drop-down.
const FONT_SELECT_W: f32 = 220.;

/// The subtitle font: an [`autocomplete`] field over "Default" (the
/// interface's font) and every installed font, gathered when it opens.
fn font_field(
    current: Option<&str>,
    (state, focused): (&AutocompleteState, bool),
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let default = t!("settings.subtitles_font_default");
    autocomplete(
        Autocomplete {
            id: "subtitles-font-field",
            width: FONT_SELECT_W,
            value: current.map_or_else(|| default.clone().into(), |f| f.to_string().into()),
            placeholder: t!("settings.subtitles_font_search").into(),
            state: |view| &mut view.subtitle_font,
            on_open: |view, cx| view.open_subtitle_font(cx),
            on_pick: |view, index, cx| view.pick_subtitle_font(index, cx),
        },
        state,
        focused,
        cx,
    )
}

/// Colours offered for subtitle text, outlines and boxes (`#rrggbb`, and
/// the name's translation key).
const SWATCHES: [(&str, &str); 9] = [
    ("#ffffff", "settings.colour.white"),
    ("#ffff00", "settings.colour.yellow"),
    ("#00ffff", "settings.colour.cyan"),
    ("#00ff00", "settings.colour.green"),
    ("#ff00ff", "settings.colour.magenta"),
    ("#ff0000", "settings.colour.red"),
    ("#0080ff", "settings.colour.blue"),
    ("#808080", "settings.colour.grey"),
    ("#000000", "settings.colour.black"),
];
const SWATCH: f32 = 20.;

/// A row of colour swatches, `current` ringed; picking one sets it with
/// `set`.
fn swatches(
    id: &'static str,
    current: &str,
    set: fn(&mut Config, String),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .children(SWATCHES.iter().enumerate().map(|(i, &(hex, name))| {
            let selected = current.trim().eq_ignore_ascii_case(hex);
            let colour = super::subtitle_text::colour(hex, gpui::black());
            div()
                .id((id, i))
                .size(px(SWATCH))
                .flex_none()
                .rounded_full()
                .cursor_pointer()
                .bg(colour)
                .border_1()
                .border_color(colors().border)
                .when(selected, |d| d.border_2().border_color(colors().highlight))
                .hover(|s| s.border_color(colors().highlight))
                .tooltip(tooltip(t!(name)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_config(|c| set(c, hex.to_string()), cx)
                }))
        }))
}

fn outline_label(value: Outline) -> Cow<'static, str> {
    match value {
        Outline::None => t!("settings.outline.none"),
        Outline::Thin => t!("settings.outline.thin"),
        Outline::Normal => t!("settings.outline.normal"),
        Outline::Thick => t!("settings.outline.thick"),
    }
}

fn alignment_label(value: Alignment) -> Cow<'static, str> {
    match value {
        Alignment::Left => t!("settings.alignment.left"),
        Alignment::Centre => t!("settings.alignment.centre"),
        Alignment::Right => t!("settings.alignment.right"),
    }
}

fn encoding_label(value: SubtitleEncoding) -> Cow<'static, str> {
    use SubtitleEncoding as E;
    match value {
        E::Auto => t!("settings.encoding.auto"),
        E::Utf8 => t!("settings.encoding.utf8"),
        E::Windows1252 => t!("settings.encoding.western"),
        E::Windows1250 => t!("settings.encoding.central_european"),
        E::Windows1251 => t!("settings.encoding.cyrillic", name = "Windows-1251"),
        E::Koi8R => t!("settings.encoding.cyrillic", name = "KOI8-R"),
        E::Windows1253 => t!("settings.encoding.greek"),
        E::Windows1254 => t!("settings.encoding.turkish"),
        E::Windows1255 => t!("settings.encoding.hebrew"),
        E::Windows1256 => t!("settings.encoding.arabic"),
        E::Windows1257 => t!("settings.encoding.baltic"),
        E::Windows874 => t!("settings.encoding.thai"),
        E::Gbk => t!("settings.encoding.chinese_simplified"),
        E::Big5 => t!("settings.encoding.chinese_traditional"),
        E::ShiftJis => t!("settings.encoding.japanese"),
        E::EucKr => t!("settings.encoding.korean"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_snap_to_steps() {
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 0.0), 50);
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 1.0), 200);
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 1.0 / 3.0), 100);
        assert_eq!(in_range(0..=100, 5, 0.66), 65);
        assert!((fraction_of(SUBTITLE_SIZE, 100) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(fraction_of(SUBTITLE_POSITION, 500), 1.0);
    }

    #[test]
    fn offered_languages_have_names() {
        for code in SUBTITLE_LANGUAGES {
            assert!(
                isolang::Language::from_639_3(code).is_some(),
                "{code} isn't a language"
            );
        }
    }

    #[test]
    fn swatches_are_colours() {
        for (hex, _) in SWATCHES {
            assert!(gpui::Rgba::try_from(hex).is_ok(), "{hex}");
        }
    }
}
