//! "Edit tags" (on a song's right-click menu): its title, artists, album,
//! track and disc numbers and year, written back to the file. The library
//! sees the file change and reads it again.

use std::path::PathBuf;

use gpui::{
    Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, SharedString,
    div, prelude::*, px,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, close_button, text_button};
use super::text_field::TextField;
use super::theme::colors;
use crate::tags::{Field, Tags};

pub(super) struct TagEditor {
    pub path: PathBuf,
    /// What the menu called the song (until the tags are read).
    pub title: String,
    /// The tags as read: `None` until they have been.
    pub before: Option<Tags>,
    /// The fields as edited.
    pub values: Tags,
    /// Each field's focus, in [`Field::ALL`] order.
    pub focus: [FocusHandle; Field::ALL.len()],
    /// Each field's cursor and selection, in [`Field::ALL`] order.
    pub fields: [TextField; Field::ALL.len()],
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Status {
    Reading,
    Ready,
    Saving,
    /// The tags couldn't be read: nothing can be saved.
    CantRead(String),
    /// Saving failed (the fields can be corrected and saved again).
    Error(String),
}

impl TagEditor {
    pub fn can_save(&self) -> bool {
        self.before.is_some() && matches!(self.status, Status::Ready | Status::Error(_))
    }
}

pub(super) fn field_label(field: Field) -> SharedString {
    match field {
        Field::Title => t!("tags.field.title"),
        Field::Artist => t!("tags.field.artist"),
        Field::AlbumArtist => t!("tags.field.album_artist"),
        Field::Album => t!("tags.field.album"),
        Field::Track => t!("tags.field.track"),
        Field::Disc => t!("tags.field.disc"),
        Field::Year => t!("tags.field.year"),
    }
    .into()
}

/// The dialog; `focused` is the field with the keyboard.
pub(super) fn dialog(
    editor: &TagEditor,
    focused: Option<usize>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let ready = editor.before.is_some();
    let field = |i: usize, cx: &mut Context<PlayerView>| {
        let f = Field::ALL[i];
        let on = focused == Some(i);
        let value = editor.values.get(f).to_string();
        let input = div()
            .id(("tag-field", i))
            .key_context("TextInput")
            .field_stop(&editor.focus[i], field_label(f))
            .h(px(32.))
            .px_2()
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded_md()
            .bg(colors().field)
            .border_1()
            .border_color(if on {
                colors().highlight
            } else {
                colors().border
            })
            .when(ready, |d| {
                d.cursor_text()
                    .hover(|s| s.border_color(colors().highlight))
            })
            .text_sm()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                    view.tag_field_mouse_down(i, ev, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
                view.tag_field_mouse_move(i, ev, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |view, _, _, _| view.tag_field_mouse_up(i)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |view, _, _, _| view.tag_field_mouse_up(i)),
            )
            .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, window, cx| {
                view.tag_editor_key(i, ev, window, cx)
            }))
            .child(editor.fields[i].element(&value, on && ready));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w(px(0.))
            .child(
                div()
                    .text_xs()
                    .text_color(colors().muted)
                    .child(field_label(f)),
            )
            .child(input)
    };

    // Title, artist, album artist and album each on a line; the numbers
    // side by side.
    let mut text_fields = Vec::new();
    let mut number_fields = Vec::new();
    for (i, f) in Field::ALL.into_iter().enumerate() {
        if f.numeric() {
            number_fields.push(field(i, cx).flex_1());
        } else {
            text_fields.push(field(i, cx));
        }
    }

    let status: Option<(SharedString, bool)> = match &editor.status {
        Status::Reading => Some((t!("tags.reading").into(), false)),
        Status::Saving => Some((t!("tags.saving").into(), false)),
        Status::CantRead(e) => Some((t!("tags.cant_read", error = e).into(), true)),
        Status::Error(e) => Some((e.clone().into(), true)),
        Status::Ready => None,
    };
    let can_save = editor.can_save();
    let file_name = editor
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let buttons = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_sm()
                .children(status.map(|(text, error)| {
                    div()
                        .text_color(if error {
                            colors().error
                        } else {
                            colors().muted
                        })
                        .child(text)
                })),
        )
        .child(
            text_button("tags-cancel", t!("tags.cancel"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.close_tag_editor(cx))),
        )
        .child(
            div()
                .id("tags-save")
                .flex_none()
                .px_4()
                .py_1p5()
                .rounded_md()
                .map(|d| {
                    if can_save {
                        d.cursor_pointer()
                            .bg(colors().accent)
                            .text_color(colors().on_accent)
                            .hover(|s| s.bg(colors().accent_hover))
                    } else {
                        d.bg(colors().field).text_color(colors().disabled)
                    }
                })
                .child(t!("tags.save"))
                .when(can_save, |d| {
                    d.on_click(cx.listener(|view, _, _, cx| view.save_tags(cx)))
                }),
        );

    backdrop(
        "tags-backdrop",
        true,
        |view, cx| view.close_tag_editor(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("tags-card")
            .dialog(t!("tags.title"))
            .w(px(520.))
            .flex_col()
            .gap_4()
            .p_6()
            .text_color(colors().text)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().text_lg().child(t!("tags.title")))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(colors().muted)
                                    .truncate()
                                    .child(file_name),
                            ),
                    )
                    .child(
                        close_button("tags-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_tag_editor(cx))),
                    ),
            )
            .children(text_fields)
            .child(div().flex().gap_3().children(number_fields))
            .child(buttons),
    )
}
