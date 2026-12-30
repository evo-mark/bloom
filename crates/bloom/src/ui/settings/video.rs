//! Settings → Video.

use super::*;

/// Settings → Video: smooth motion, upscaling and HDR.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        open_select,
        advanced,
        ..
    } = model;
    {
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
                        |view, value, cx| view.update_hdr(|v| v.hdr_contrast_recovery = value, cx),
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
                        |view, value, cx| view.update_hdr(|v| v.hdr_gamut_mapping = value, cx),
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
