//! Settings → Interface.

use super::*;

/// Settings → Interface: the window and the playback controls.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        keep_on_top_supported,
        open_select,
        advanced,
        slider_bounds,
        ..
    } = model;
    {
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
                        |view, on, cx| view.update_config(|c| c.interface.always_on_top = on, cx),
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
                    |view, on, cx| view.update_config(|c| c.interface.filename_in_title = on, cx),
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
                    |view, on, cx| view.update_config(|c| c.interface.remember_window = on, cx),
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
                    |view, on, cx| view.update_config(|c| c.interface.song_notifications = on, cx),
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
                    |view, value, cx| view.update_config(|c| c.interface.fit_to_video = value, cx),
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
                    |view, on, cx| view.update_config(|c| c.interface.start_compact = on, cx),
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
                    |view, value, cx| view.update_config(|c| c.interface.auto_hide = value, cx),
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
                                view.update_config(|c| c.interface.pause_when_minimised = on, cx)
                            },
                            cx,
                        ),
                    )
                    .into_any_element(),
                ],
                cx,
            ))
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

/// Fits "In Fullscreen Only".
const AUTO_HIDE_SELECT_W: f32 = 190.;
