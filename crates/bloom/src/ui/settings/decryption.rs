//! Settings → Playback → decryption keys: AACS, BD+ and MakeMKV.

use super::*;

pub(super) fn keys_page(
    config: &Config,
    state: &KeysState,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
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
        // Keys added in Bloom aren't used while the config names a file.
        .children(
            state
                .aacs
                .imported
                .as_ref()
                .filter(|info| !info.added.is_empty() && config.keydb.is_none())
                .map(|info| added_keys(info, cx)),
        )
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
        .child(div().h(px(1.)).bg(colors().border))
        .child(makemkv_row(config, cx))
        .into_any_element()
}

/// Settings → Keys: the disc keys added in Bloom (Open Disc → Add Key…),
/// each with a Remove button.
fn added_keys(info: &KeyFileInfo, cx: &mut Context<PlayerView>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .child(div().text_sm().child(t!("add_key.added_title")))
        .children(info.added.iter().map(|key| {
            let (disc_id, title) = (key.disc_id.clone(), key.title.clone());
            div()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(key.title.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(colors().muted)
                                .child(key.disc_id.clone()),
                        ),
                )
                .child(
                    text_button(
                        SharedString::from(format!("added-key-remove-{}", key.disc_id)),
                        t!("common.remove"),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.remove_added_key(&disc_id, &title, cx)
                    })),
                )
        }))
}

/// "Use MakeMKV when needed": its libmmbd for discs the user's keys don't open.
fn makemkv_row(config: &Config, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let installed = mmbd::installed().is_some();
    let wanted = config.decryption == Decryption::MakeMkv;
    let (detail, colour): (SharedString, _) = if !installed {
        (t!("keys.makemkv_not_installed").into(), colors().muted)
    } else if mmbd::in_use() {
        (t!("keys.makemkv_in_use").into(), colors().success)
    } else {
        (t!("keys.makemkv_off").into(), colors().muted)
    };
    let control = switch(
        "decrypt-makemkv-switch",
        installed && wanted,
        |view, on, cx| view.set_decrypt_with_makemkv(on, cx),
        cx,
    );
    setting_row_with_detail(
        "decrypt-makemkv",
        t!("keys.makemkv"),
        t!("keys.makemkv_info"),
        Some(div().text_color(colour).child(detail).into_any_element()),
        div()
            .when(!installed, |d| d.opacity(0.4).block_mouse_except_scroll())
            .child(control),
    )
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
