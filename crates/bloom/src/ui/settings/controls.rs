//! Settings → Controls.

use super::*;

/// Settings → Controls: keyboard shortcuts, skip lengths and the mouse.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        skip_fields,
        skip_focused,
        open_select,
        ..
    } = model;
    {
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
                    cx.listener(|view, _, window, cx| view.open_shortcut_editor(window, cx)),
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
                    |view, v, cx| view.update_config(|c| c.controls.horizontal_scroll = v, cx),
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
                    |view, on, cx| view.update_config(|c| c.controls.natural_scrolling = on, cx),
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
                    |view, on, cx| view.update_config(|c| c.controls.inertial_scrolling = on, cx),
                    cx,
                ),
            ))
    }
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
