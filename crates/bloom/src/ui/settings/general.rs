//! Settings → General.

use super::*;

/// Settings → General: appearance, updates, and resetting everything.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        open_select,
        advanced,
        update,
        updates_shown,
        ..
    } = model;
    d.child(section_heading(t!("settings.appearance")))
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
                    danger_button("reset-all-button", t!("settings.reset"))
                        .on_click(cx.listener(|view, _, _, cx| view.ask_reset_settings(cx))),
                )
                .into_any_element(),
            ],
            cx,
        ))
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
