//! Settings panel: a modal over the player with a category sidebar.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Div, ElementId, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, SharedString, Stateful, Transformation, anchored,
    canvas, deferred, div, ease_out_quint, point, prelude::*, px, radians, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::overlay::{backdrop, card, close_button, danger_button, info_icon, text_button};
use super::theme::colors;
use crate::bdplus::{self, BdplusInfo};
use crate::config::{
    AutoHide, Config, FitToVideo, Language, MAX_HIDE_AFTER_SECS, RestartPlayback, Theme,
};
use crate::keys::{self, KeyFileInfo};
use crate::screenshot;
use bloom_media::AudioDevice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsPage {
    #[default]
    General,
    Interface,
    Privacy,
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
pub(super) const LANGUAGE: &str = "language";
pub(super) const THEME: &str = "theme";
pub(super) const FIT_TO_VIDEO: &str = "fit-to-video";
pub(super) const AUTO_HIDE: &str = "auto-hide";
pub(super) const FRAME_BLENDING: &str = "frame-blending";
pub(super) const AUDIO_DEVICE: &str = "audio-device";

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
    pub audio_devices: &'a [AudioDevice],
    /// Which select has its option list open.
    pub open_select: Option<&'static str>,
    /// This page's "Advanced Options".
    pub advanced: Advanced,
    pub slider_bounds: &'a SliderBounds,
}

pub(super) fn panel(model: PanelModel<'_>, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let PanelModel {
        page,
        config,
        keys_state,
        audio_devices,
        open_select,
        advanced,
        slider_bounds,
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
                .child(section_heading(t!("settings.startup")))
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
            SettingsPage::Video => d.child(setting_row(
                "smooth-motion",
                t!("settings.smooth_motion"),
                t!("settings.smooth_motion_info"),
                select(
                    FRAME_BLENDING,
                    &[(t!("common.on"), true), (t!("common.off"), false)],
                    config.video.frame_blending,
                    open_select == Some(FRAME_BLENDING),
                    |view, value, cx| view.set_frame_blending(value, cx),
                    cx,
                ),
            )),
            SettingsPage::Recording => d.child(screenshot_row(config, cx)),
            SettingsPage::Interface => {
                let ui = &config.interface;
                d.child(section_heading(t!("settings.window")))
                    .child(setting_row(
                        "always-on-top",
                        t!("settings.always_on_top"),
                        t!("settings.always_on_top_info"),
                        switch(
                            "always-on-top-switch",
                            ui.always_on_top,
                            |view, on, cx| {
                                view.update_config(|c| c.interface.always_on_top = on, cx)
                            },
                            cx,
                        ),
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
            SettingsPage::Audio => d.child(setting_row(
                "sound-output",
                t!("settings.sound_output"),
                t!("settings.sound_output_info"),
                output_select(config, audio_devices, open_select == Some(AUDIO_DEVICE), cx),
            )),
            SettingsPage::Playback => d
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
                .child(div().h(px(1.)).bg(colors().border))
                // Decryption keys: what makes discs playable.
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
            .w(px(880.))
            // Never wider than the window.
            .max_w(gpui::relative(0.95))
            .h(px(540.))
            .flex_row()
            .child(sidebar)
            .child(content),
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
        .into_any_element()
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
const WIDE_SELECT_W: f32 = 260.;
/// Fits "English (British)" and similar language names.
const LANGUAGE_SELECT_W: f32 = 200.;
/// Fits "In Fullscreen Only".
const AUTO_HIDE_SELECT_W: f32 = 190.;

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

fn select_sized<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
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
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_select(id, cx)));

    let list = (open).then(|| {
        let items = options.iter().enumerate().map(|(i, (label, value))| {
            let (label, value): (SharedString, T) = (label.clone().into(), *value);
            let on_pick = on_pick.clone();
            let selected = value == current;
            div()
                .id(("select-option", i))
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .flex()
                .items_center()
                .hover(|s| s.bg(colors().hover))
                .child(div().flex_1().child(label))
                .when(selected, |d| {
                    d.child(div().text_color(colors().highlight).child("✓"))
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.close_select(cx);
                    on_pick(view, value, cx);
                }))
        });
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id("select-options")
                        .occlude()
                        .w(px(width))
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
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| view.close_select(cx))),
                ),
        )
        .with_priority(1)
    });

    // Column layout puts the anchored list's origin just below the button.
    div()
        .flex()
        .flex_col()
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
        .mx_3()
        .pb_1()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .text_color(colors().highlight)
        .child(title)
}

/// Shown name of a "Restart playback" choice.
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
        Theme::System => t!("settings.theme.system"),
    }
}

/// Switch track and knob sizes.
const SWITCH_W: f32 = 36.;
const SWITCH_H: f32 = 20.;
const SWITCH_KNOB: f32 = 14.;

/// On/off switch: an accent-coloured track with the knob on the right when
/// on, a plain track with it on the left when off. Clicking flips it.
fn switch(
    id: &'static str,
    on: bool,
    on_change: fn(&mut PlayerView, bool, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let inset = (SWITCH_H - SWITCH_KNOB) / 2.;
    div()
        .id(id)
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
fn advanced_panel(
    id: &'static str,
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
                .child(t!("settings.advanced")),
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
            .w(px(32.))
            .flex_none()
            .text_sm()
            .text_color(colors().muted)
            .child(value),
    )
}
