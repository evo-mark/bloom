//! Settings → Privacy.

use super::*;

/// Settings → Privacy: what Bloom remembers of what's played.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        privacy,
        privacy_focused,
        open_select,
        ..
    } = model;
    d.child(section_heading(t!("settings.history")))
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
        ))
}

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
        &state.field,
        |view| Some(view.exclusion_parts()),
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

/// Fits "Text" / "Regex".
const EXCLUSION_KIND_W: f32 = 100.;
