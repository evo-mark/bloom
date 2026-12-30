//! Settings → Integrations: scrobbling to ListenBrainz and Libre.fm.

use super::*;

/// Settings → Integrations: ListenBrainz and Libre.fm.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        integrations,
        token_focused,
        listenbrainz_rejected,
        librefm_rejected,
        advanced,
        ..
    } = model;
    {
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
        .children(librefm_rows(config, integrations, librefm_rejected, cx))
    }
}

/// The heading over one service's settings, with its logo if Bloom has
/// one.
fn integration_heading(
    logo: Option<&'static str>,
    title: Cow<'static, str>,
) -> impl IntoElement {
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
