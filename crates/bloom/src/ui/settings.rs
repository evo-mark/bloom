//! Settings panel: a modal over the player with a category sidebar.

use gpui::{
    AnyElement, Context, SharedString, anchored, deferred, div, point, prelude::*, px, rgb,
};

use super::PlayerView;
use super::overlay::{
    ACCENT, BORDER, HOVER, MUTED, SURFACE, TEAL, TEXT, backdrop, card, text_button,
};
use crate::bdplus::{self, BdplusInfo};
use crate::config::{Config, RestartPlayback};
use crate::keys::{self, KeyFileInfo};
use crate::screenshot;
use bloom_media::AudioDevice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsPage {
    #[default]
    General,
    Video,
    Audio,
    Subtitles,
    Keys,
}

impl SettingsPage {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Video,
        Self::Audio,
        Self::Subtitles,
        Self::Keys,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Keys => "Keys",
        }
    }
}

/// Identifies which select's option list is open.
pub(super) const RESTART_PLAYBACK: &str = "restart-playback";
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

pub(super) fn panel(
    page: SettingsPage,
    config: &Config,
    keys_state: &KeysState,
    audio_devices: &[AudioDevice],
    open_select: Option<&'static str>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let sidebar = div()
        .w(px(180.))
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .bg(rgb(0x15151a))
        .child(div().px_2().pb_3().text_lg().child("Settings"))
        .children(SettingsPage::ALL.into_iter().map(|p| {
            div()
                .id(p.label())
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .map(|d| {
                    if p == page {
                        d.bg(rgb(ACCENT))
                    } else {
                        d.text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                    }
                })
                .child(p.label())
                .on_click(cx.listener(move |view, _, _, cx| view.set_settings_page(p, cx)))
        }));

    let content = div()
        .id("settings-content")
        .flex_1()
        // Long pages (Keys) scroll inside the card.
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
                    text_button("close-settings", "Close  (Esc)")
                        .on_click(cx.listener(|view, _, _, cx| view.close_settings(cx))),
                ),
        )
        .map(|d| match page {
            SettingsPage::General => d.child(setting_row(
                "Restart playback",
                "Pick up where you left off when you open Bloom. \"Ask\" lets you choose each time.",
                select(
                    RESTART_PLAYBACK,
                    &RestartPlayback::ALL.map(|v| (v.label(), v)),
                    config.general.restart_playback,
                    open_select == Some(RESTART_PLAYBACK),
                    |view, value, cx| view.set_restart_playback(value, cx),
                    cx,
                ),
            )),
            SettingsPage::Video => d
                .child(setting_row(
                    "Smooth motion",
                    "Makes movement look smoother, especially when the camera pans. Turn it off if \
                     the picture looks blurry to you.",
                    select(
                        FRAME_BLENDING,
                        &[("On", true), ("Off", false)],
                        config.video.frame_blending,
                        open_select == Some(FRAME_BLENDING),
                        |view, value, cx| view.set_frame_blending(value, cx),
                        cx,
                    ),
                ))
                .child(screenshot_row(config, cx)),
            SettingsPage::Audio => d.child(setting_row(
                "Sound output",
                "Choose which speakers or headphones Bloom plays through. \"System default\" \
                 follows your computer's sound settings.",
                output_select(config, audio_devices, open_select == Some(AUDIO_DEVICE), cx),
            )),
            SettingsPage::Keys => d.child(keys_page(config, keys_state, cx)),
            _ => d.child(div().text_color(rgb(MUTED)).child("No settings here yet.")),
        });

    backdrop(
        "settings-backdrop",
        true,
        |view, cx| view.close_settings(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("settings-card")
            .w(px(760.))
            .h(px(480.))
            .flex_row()
            .child(sidebar)
            .child(content),
    )
}

fn keys_page(config: &Config, state: &KeysState, cx: &mut Context<PlayerView>) -> AnyElement {
    let aacs_status: SharedString = match (&config.keydb, &state.aacs.imported) {
        (Some(path), _) => format!("Using {} (set in Bloom's config file).", path.display()).into(),
        (None, Some(info)) => format!(
            "Added {}. Contains keys for {} disc{}.",
            info.modified
                .map_or_else(|| "earlier".into(), imported_when),
            info.discs,
            plural(info.discs),
        )
        .into(),
        (None, None) => {
            "No key file added yet. Most shop-bought discs won't play without one.".into()
        }
    };
    let user_vm0 = bdplus::user_config_path();
    let bdplus_status: SharedString = match (&state.bdplus.imported, &user_vm0) {
        (Some(_), Some(path)) => format!(
            "Added, but the files in {} are being used instead.",
            path.display()
        )
        .into(),
        (Some(info), None) => format!(
            "Added {}. Contains {} file{}.",
            info.modified
                .map_or_else(|| "earlier".into(), imported_when),
            info.files,
            plural(info.files)
        )
        .into(),
        (None, Some(path)) => format!("Using the files in {}.", path.display()).into(),
        (None, None) => "Not added. A few discs need these to play.".into(),
    };

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(key_section(
            "AACS key file",
            "Most Blu-ray discs are copy-protected and need a key file to play. Bloom doesn't \
             come with one: add your own KEYDB.cfg file here.",
            aacs_status,
            &state.aacs,
            ("aacs", "key file"),
            keys::stored_path(),
            |view, cx| view.import_keys(cx),
            |view, cx| view.remove_keys(cx),
            cx,
        ))
        .child(div().h(px(1.)).bg(rgb(BORDER)))
        .child(key_section(
            "BD+ files",
            "Some discs have an extra layer of protection called BD+. To play them, add \
             your vm0 folder here.",
            bdplus_status,
            &state.bdplus,
            ("bdplus", "folder"),
            bdplus::stored_path(),
            |view, cx| view.import_bdplus(cx),
            |view, cx| view.remove_bdplus(cx),
            cx,
        ))
        .child(div().text_xs().text_color(rgb(MUTED)).child(
            "Bloom keeps its own private copy, so you can delete or move the original. \
             Changes apply the next time you open a disc.",
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn key_section<T>(
    title: &'static str,
    description: &'static str,
    status: SharedString,
    state: &KeySection<T>,
    (id, noun): (&'static str, &'static str),
    stored: Option<std::path::PathBuf>,
    on_import: fn(&mut PlayerView, &mut Context<PlayerView>),
    on_remove: fn(&mut PlayerView, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let label: SharedString = if state.busy {
        "Adding…".into()
    } else if state.imported.is_some() {
        format!("Replace {noun}…").into()
    } else {
        format!("Add {noun}…").into()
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
                text_button(SharedString::from(format!("{id}-remove")), "Remove")
                    .on_click(cx.listener(move |view, _, _, cx| on_remove(view, cx))),
            )
        });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .child(div().child(title))
        .child(div().text_sm().text_color(rgb(MUTED)).child(description))
        .child(div().text_sm().child(status))
        .children(state.message.clone().map(|(ok, text)| {
            div()
                .text_sm()
                .text_color(rgb(if ok { 0x5eead4 } else { 0xf87171 }))
                .child(text)
        }))
        .child(buttons)
        .children(stored.filter(|_| state.imported.is_some()).map(|p| {
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(format!("Saved in {}", p.display()))
        }))
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// "today", "yesterday", "5 days ago".
fn imported_when(at: std::time::SystemTime) -> String {
    let days = at.elapsed().map_or(0, |d| d.as_secs() / 86_400);
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

/// Settings → Video: where Take Screenshot saves.
fn screenshot_row(config: &Config, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let custom = config.video.screenshot_dir.clone();
    let current = custom.clone().or_else(screenshot::default_folder);
    let description = div()
        .flex()
        .flex_col()
        .gap_1()
        .child("Where screenshots are saved. Press S while watching to take one.")
        .child(
            div()
                .text_color(rgb(TEXT))
                .child(
                    current.map_or_else(|| "No folder available".into(), |p| screenshot::tilde(&p)),
                )
                .when(custom.is_none(), |d| {
                    d.child(div().text_color(rgb(MUTED)).child("(default)"))
                }),
        );
    let control = div()
        .flex()
        .gap_2()
        .when(custom.is_some(), |d| {
            d.child(
                text_button("screenshot-dir-default", "Use Default")
                    .on_click(cx.listener(|view, _, _, cx| view.set_screenshot_dir(None, cx))),
            )
        })
        .child(
            text_button("screenshot-dir-change", "Change…")
                .on_click(cx.listener(|view, _, _, cx| view.choose_screenshot_dir(cx))),
        );
    setting_row("Screenshot folder", description, control)
}

/// A setting with a title and wrapping description on the left and its
/// control on the right.
fn setting_row(
    title: &'static str,
    description: impl IntoElement,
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
            // natural width, so the description wraps instead of overflowing.
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(title)
                .child(div().text_sm().text_color(rgb(MUTED)).child(description)),
        )
        .child(div().flex_none().child(control))
}

const SELECT_W: f32 = 150.;
const WIDE_SELECT_W: f32 = 260.;

/// Settings → Audio: "System default" plus each output device. A chosen
/// device that's unplugged stays listed (and selected) by name.
fn output_select(
    config: &Config,
    devices: &[AudioDevice],
    open: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let mut choices: Vec<(SharedString, Option<AudioDevice>)> =
        vec![("System default".into(), None)];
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
            format!("{name} (not connected)").into(),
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
        .border_color(rgb(if open { TEAL } else { BORDER }))
        .bg(rgb(0x22222a))
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(TEAL)))
        .gap_2()
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(rgb(MUTED)).child("▾"))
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
                .hover(|s| s.bg(rgb(HOVER)))
                .child(div().flex_1().child(label))
                .when(selected, |d| {
                    d.child(div().text_color(rgb(TEAL)).child("✓"))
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
                        .bg(rgb(SURFACE))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .shadow_lg()
                        .text_color(rgb(TEXT))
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
