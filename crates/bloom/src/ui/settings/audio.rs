//! Settings → Audio, with its equaliser.

use super::*;

/// Settings → Audio: the waveform, output, equaliser and audio CDs.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        audio_devices,
        open_select,
        slider_bounds,
        ..
    } = model;
    d.child(section_heading(t!("settings.appearance")))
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
                |view, value, cx| view.update_config(|c| c.audio.equaliser.preset = value, cx),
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
                |view, on, cx| view.update_config(|c| c.audio.pause_for_other_players = on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "audio-delay",
            t!("settings.audio_delay"),
            t!("settings.audio_delay_info"),
            slider(
                SliderDrag {
                    id: "audio-delay",
                    apply: |c, f| {
                        let ms = (f * 2.0 - 1.0) * DEFAULT_DELAY_RANGE_MS as f32;
                        c.audio.delay_ms = (ms / 10.0).round() as i64 * 10;
                    },
                },
                (config.audio.delay_ms as f32 / DEFAULT_DELAY_RANGE_MS as f32 + 1.0) / 2.0,
                crate::ui::player::format_delay(config.audio.delay_ms).into(),
                slider_bounds,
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
                |view, value, cx| view.update_config(|c| c.audio.cd_silent_tracks = value, cx),
                cx,
            ),
        ))
}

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

/// The default audio delay's slider runs this far either way, in milliseconds
/// (the menu goes further, for the odd file that's badly out).
const DEFAULT_DELAY_RANGE_MS: i64 = 1_000;
