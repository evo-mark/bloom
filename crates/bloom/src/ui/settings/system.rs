//! Settings → Performance and Recording, each a single setting so far.

use super::*;

pub(super) fn performance(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel { config, .. } = model;
    d.child(setting_row(
        "hardware-decoding",
        t!("settings.hardware_decoding"),
        t!("settings.hardware_decoding_info"),
        switch(
            "hardware-decoding-switch",
            config.video.hardware_decoding,
            |view, on, cx| view.set_hardware_decoding(on, cx),
            cx,
        ),
    ))
}

pub(super) fn recording(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel { config, .. } = model;
    d.child(screenshot_row(config, cx))
}

/// Where Take Screenshot saves.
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
