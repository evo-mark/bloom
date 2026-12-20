//! "Hide from library" and "Move to Trash…" on a song's, film's or
//! episode's right-click menu: what's asked before a file goes to the Trash.

use std::path::PathBuf;

use gpui::{Context, div, prelude::*, px, svg};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::drop_prompt::Media;
use super::overlay::{backdrop, card, danger_button, text_button};
use super::theme::colors;

/// The files "Move to Trash…" is asking about.
pub(super) struct TrashConfirm {
    pub paths: Vec<PathBuf>,
    /// What it's called in the library (its title), or "12 songs".
    pub name: String,
    pub media: Media,
}

/// How many files' names the dialog lists before "and N more".
const LISTED: usize = 5;

/// "Move “Name” to the Trash?" (or "Move 12 songs…"), with the file's path
/// (or the first few files' names), Cancel and Move to Trash.
pub(super) fn trash_dialog(confirm: &TrashConfirm, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let what = match confirm.paths.as_slice() {
        [one] if one.is_dir() => t!("files.trash_folder_body"),
        [_] => t!("files.trash_body"),
        _ => t!("files.trash_many_body"),
    };
    // The one file's path, or the files' names.
    let mut listed: Vec<String> = match confirm.paths.as_slice() {
        [one] => vec![one.display().to_string()],
        many => many
            .iter()
            .take(LISTED)
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect(),
    };
    if confirm.paths.len() > LISTED {
        listed.push(t!("files.and_more", n = confirm.paths.len() - LISTED).into_owned());
    }
    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("trash-cancel", t!("common.cancel"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.cancel_trash_file(cx))),
        )
        .child(
            danger_button("trash-confirm", t!("files.trash_confirm"))
                .on_click(cx.listener(|view, _, _, cx| view.trash_file(cx))),
        );
    let title = match confirm.paths.len() {
        1 => t!("files.trash_title", name = confirm.name),
        n => t!("files.trash_title_many", count = n),
    };
    backdrop("trash-backdrop", true, |view, cx| view.cancel_trash_file(cx), cx)
        .flex()
        .items_center()
        .justify_center()
        .child(
            card("trash-card")
                .dialog(title.clone())
                .w(px(460.))
                .flex_col()
                .gap_4()
                .p_6()
                .text_color(colors().text)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            svg()
                                .flex_none()
                                .path("icons/warning.svg")
                                .size(px(20.))
                                .text_color(colors().danger),
                        )
                        .child(div().min_w(px(0.)).text_lg().child(title)),
                )
                .child(div().text_sm().text_color(colors().muted).child(what))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .text_xs()
                        .text_color(colors().muted)
                        .overflow_hidden()
                        .children(listed.into_iter().map(|l| div().truncate().child(l))),
                )
                .child(buttons),
        )
}
