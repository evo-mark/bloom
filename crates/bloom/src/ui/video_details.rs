//! "Edit details…" on a film's or show's right-click menu (Videos page):
//! your own title, year, edition or TheTVDB entry for it, kept locally
//! ([`crate::videos::overrides`]). An empty field is worked out as usual;
//! each shows what Bloom found, faintly, while it's empty.

use std::path::PathBuf;

use gpui::{
    Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    Pixels, Point, SharedString, anchored, deferred, div, prelude::*, px,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::drop_prompt::Media;
use super::image_cache::cached_img;
use super::overlay::{backdrop, card, close_button, text_button};
use super::playlists::NewItems;
use super::rating::RatingInput;
use super::text_field::TextField;
use super::theme::colors;
use super::video_menu::item;
use crate::playlists::PlaylistVideo;
use crate::videos::overrides::Override;
use crate::videos::ratings::{MAX_STARS, Rated};

/// What's being corrected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    /// A film, by its file or Blu-ray folder.
    Film(PathBuf),
    /// A show, by [`crate::videos::Show::override_key`].
    Show(String),
}

/// The right-click menu of a film, show or episode.
pub(super) struct ItemMenu {
    /// Its top left corner (window coordinates).
    pub at: Point<Pixels>,
    /// What its stars rate.
    pub rated: Rated,
    /// What "Edit details…" corrects (`None`: an episode, which has none).
    pub target: Option<Target>,
    /// What it's called now (for the dialog's heading).
    pub name: String,
    /// What "Add to playlist…" adds: the film, the show's episodes, or the
    /// episode.
    pub videos: Vec<PlaylistVideo>,
    /// The film's or episode's file (or Blu-ray folder), to hide or move to
    /// the Trash (`None`: a show, which is many).
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Title,
    Year,
    /// Films only.
    Edition,
    TvdbId,
}

impl Field {
    fn numeric(self) -> bool {
        matches!(self, Self::Year | Self::TvdbId)
    }

    fn label(self) -> SharedString {
        match self {
            Self::Title => t!("details.title_field"),
            Self::Year => t!("details.year"),
            Self::Edition => t!("details.edition"),
            Self::TvdbId => t!("details.tvdb_id"),
        }
        .into()
    }
}

pub(super) struct DetailsEditor {
    pub target: Target,
    pub name: String,
    pub fields: Vec<Field>,
    /// As typed, in `fields` order.
    pub values: Vec<String>,
    /// Each field's cursor and selection.
    pub text: Vec<TextField>,
    /// What Bloom found, shown while a field's empty.
    pub found: Vec<String>,
    pub focus: Vec<FocusHandle>,
    /// There are corrections saved (so they can be reset).
    pub saved: bool,
    pub error: Option<SharedString>,
    /// The picture you've chosen for its poster.
    pub poster: Option<PathBuf>,
    /// The poster it has now (what's shown while you haven't chosen one).
    pub found_poster: Option<PathBuf>,
}

impl DetailsEditor {
    /// The dialog for `target`, now called `name`, with `current`
    /// corrections and what Bloom `found` for each field.
    pub fn new(
        target: Target,
        name: String,
        current: Option<&Override>,
        found: impl Fn(Field) -> String,
        found_poster: Option<PathBuf>,
        cx: &mut Context<PlayerView>,
    ) -> Self {
        let fields = match target {
            Target::Film(_) => vec![Field::Title, Field::Year, Field::Edition, Field::TvdbId],
            Target::Show(_) => vec![Field::Title, Field::Year, Field::TvdbId],
        };
        let mine = current.cloned().unwrap_or_default();
        let values = fields
            .iter()
            .map(|f| match f {
                Field::Title => mine.title.clone().unwrap_or_default(),
                Field::Year => mine.year.map(|y| y.to_string()).unwrap_or_default(),
                Field::Edition => mine.edition.clone().unwrap_or_default(),
                Field::TvdbId => mine.tvdb_id.map(|i| i.to_string()).unwrap_or_default(),
            })
            .collect();
        Self {
            found: fields.iter().map(|&f| found(f)).collect(),
            focus: fields.iter().map(|_| cx.focus_handle()).collect(),
            text: fields.iter().map(|_| TextField::default()).collect(),
            fields,
            values,
            target,
            name,
            saved: current.is_some_and(|o| !o.is_empty()),
            error: None,
            poster: mine.poster.clone(),
            found_poster,
        }
    }

    /// What's typed, as corrections; an error to show if it doesn't make
    /// sense.
    pub fn corrections(&self) -> Result<Override, SharedString> {
        let mut out = Override {
            poster: self.poster.clone(),
            ..Override::default()
        };
        for (field, value) in self.fields.iter().zip(&self.values) {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match field {
                Field::Title => out.title = Some(value.to_string()),
                Field::Edition => out.edition = Some(value.to_string()),
                Field::Year => match value.parse::<u32>() {
                    Ok(y) if (1870..=2200).contains(&y) => out.year = Some(y),
                    _ => return Err(t!("details.bad_year").into()),
                },
                Field::TvdbId => match value.parse::<u64>() {
                    Ok(id) if id > 0 => out.tvdb_id = Some(id),
                    _ => return Err(t!("details.bad_tvdb_id").into()),
                },
            }
        }
        Ok(out)
    }

    /// Typing into field `i`: only digits go into the numbers.
    pub fn tidy(&mut self, i: usize) {
        if self.fields[i].numeric() {
            self.values[i].retain(|c| c.is_ascii_digit());
        }
    }
}

/// The right-click menu at `menu.at`; `stars` is its rating now.
pub(super) fn menu(menu: &ItemMenu, stars: u8, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let name = menu.name.clone();
    let at = menu.at;
    let rating = {
        let player = cx.entity().downgrade();
        let rated = menu.rated.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .pl(px(30.))
            .py_1p5()
            .text_sm()
            .text_color(colors().text)
            .child(t!("rating.label").to_string())
            .child(
                RatingInput::new("vim-rating", stars, t!("rating.label"))
                    .stars(MAX_STARS)
                    .on_change(move |stars, _, cx| {
                        let rated = rated.clone();
                        let _ = player.update(cx, |view, cx| view.rate_video(rated, stars, cx));
                    }),
            )
    };
    let edit = menu.target.clone().map(|target| {
        item(
            "vim-edit-details",
            t!("details.edit").into(),
            SharedString::default(),
            true,
            false,
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            view.close_video_item_menu(cx);
            view.open_details_editor(target.clone(), name.clone(), window, cx);
        }))
    });
    let videos = menu.videos.clone();
    let add = (!videos.is_empty()).then(|| {
        item(
            "vim-add-playlist",
            t!("playlists.add_to_ellipsis").into(),
            SharedString::default(),
            true,
            false,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.open_playlist_picker(NewItems::Videos(videos.clone()), at, cx);
        }))
    });
    let file_items = menu.file.clone().map(|file| {
        let hide = {
            let file = file.clone();
            item(
                "vim-hide",
                t!("files.hide").into(),
                SharedString::default(),
                true,
                false,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.close_video_item_menu(cx);
                view.hide_file(Media::Video, file.clone(), cx);
            }))
        };
        let name = menu.name.clone();
        let trash = item(
            "vim-trash",
            t!("files.trash").into(),
            SharedString::default(),
            true,
            false,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            view.close_video_item_menu(cx);
            view.ask_trash_file(Media::Video, file.clone(), name.clone(), cx);
        }));
        div()
            .flex()
            .flex_col()
            .child(div().my_1().h(px(1.)).bg(colors().border))
            .child(hide)
            .child(trash)
    });
    deferred(
        anchored().position(at).snap_to_window().child(
            card("video-item-menu")
                .menu(t!("a11y.menu"))
                .w(px(220.))
                .flex_col()
                .p_1()
                .child(rating)
                .child(div().my_1().h(px(1.)).bg(colors().border))
                .children(add)
                .children(edit)
                .children(file_items),
        ),
    )
    .with_priority(1)
}

/// The dialog; `focused` is the field with the keyboard.
pub(super) fn dialog(
    editor: &DetailsEditor,
    focused: Option<usize>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let field = |i: usize, cx: &mut Context<PlayerView>| {
        let on = focused == Some(i);
        let value = editor.values[i].clone();
        // What Bloom found, faintly, behind an empty field.
        let found = value.is_empty().then(|| {
            div()
                .absolute()
                .left_2()
                .right_2()
                .truncate()
                .text_color(colors().faint)
                .child(editor.found[i].clone())
        });
        let input = div()
            .id(("details-field", i))
            .key_context("TextInput")
            .field_stop(&editor.focus[i], editor.fields[i].label())
            .relative()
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
            .cursor_text()
            .hover(|s| s.border_color(colors().highlight))
            .text_sm()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
                    view.details_field_mouse_down(i, ev, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
                view.details_field_mouse_move(i, ev, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |view, _, _, _| view.details_field_mouse_up(i)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |view, _, _, _| view.details_field_mouse_up(i)),
            )
            .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, window, cx| {
                view.details_key(i, ev, window, cx)
            }))
            .children(found)
            .child(editor.text[i].element(&value, on));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w(px(0.))
            .child(
                div()
                    .text_xs()
                    .text_color(colors().muted)
                    .child(editor.fields[i].label()),
            )
            .child(input)
    };
    let fields: Vec<_> = (0..editor.fields.len()).map(|i| field(i, cx)).collect();

    // The poster: yours, else the one it has.
    let shown = editor
        .poster
        .clone()
        .or_else(|| editor.found_poster.clone());
    let poster_name: SharedString = match &editor.poster {
        Some(p) => p
            .file_name()
            .map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
            .into(),
        None => t!("details.automatic").into(),
    };
    let poster = div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex_none()
                .w(px(40.))
                .h(px(60.))
                .rounded_sm()
                .overflow_hidden()
                .bg(colors().field)
                .children(shown.map(|p| cached_img(p).size_full().object_fit(ObjectFit::Cover))),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("details.poster")),
                )
                .child(
                    div()
                        .text_sm()
                        .truncate()
                        .when(editor.poster.is_none(), |d| d.text_color(colors().faint))
                        .child(poster_name),
                ),
        )
        .when(editor.poster.is_some(), |d| {
            d.child(
                text_button("details-poster-auto", t!("details.poster_automatic"))
                    .py_1p5()
                    .on_click(cx.listener(|view, _, _, cx| view.clear_details_poster(cx))),
            )
        })
        .child(
            text_button("details-poster-choose", t!("details.choose_poster"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.choose_details_poster(cx))),
        );

    let reset = editor.saved;
    let buttons = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            text_button("details-reset", t!("details.reset"))
                .py_1p5()
                .when(!reset, |d| d.text_color(colors().disabled))
                .when(reset, |d| {
                    d.on_click(cx.listener(|view, _, _, cx| view.reset_details(cx)))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_sm()
                .text_color(colors().error)
                .children(editor.error.clone()),
        )
        .child(
            text_button("details-cancel", t!("tags.cancel"))
                .py_1p5()
                .on_click(cx.listener(|view, _, _, cx| view.close_details_editor(cx))),
        )
        .child(
            div()
                .id("details-save")
                .flex_none()
                .px_4()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(colors().accent)
                .text_color(colors().on_accent)
                .hover(|s| s.bg(colors().accent_hover))
                .child(t!("tags.save"))
                .on_click(cx.listener(|view, _, _, cx| view.save_details(cx))),
        );

    backdrop(
        "details-backdrop",
        true,
        |view, cx| view.close_details_editor(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("details-card")
            .dialog(t!("details.heading"))
            .w(px(480.))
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
                            .child(div().text_lg().child(t!("details.heading")))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(colors().muted)
                                    .truncate()
                                    .child(editor.name.clone()),
                            ),
                    )
                    .child(
                        close_button("details-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_details_editor(cx))),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("details.explain")),
            )
            .children(fields)
            .child(poster)
            .child(buttons),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(fields: Vec<Field>, values: &[&str]) -> DetailsEditor {
        DetailsEditor {
            target: Target::Show("x".into()),
            name: String::new(),
            values: values.iter().map(|v| v.to_string()).collect(),
            found: vec![String::new(); fields.len()],
            focus: Vec::new(),
            text: Vec::new(),
            fields,
            saved: false,
            error: None,
            poster: None,
            found_poster: None,
        }
    }

    #[test]
    fn empty_fields_stay_automatic() {
        let e = editor(
            vec![Field::Title, Field::Year, Field::Edition, Field::TvdbId],
            &[" Brazil ", "", "Director's Cut", "123"],
        );
        assert_eq!(
            e.corrections(),
            Ok(Override {
                title: Some("Brazil".into()),
                year: None,
                edition: Some("Director's Cut".into()),
                tvdb_id: Some(123),
                poster: None,
            })
        );
        let e = editor(vec![Field::Title, Field::Year], &["", ""]);
        assert!(e.corrections().unwrap().is_empty());
    }

    #[test]
    fn numbers_must_make_sense() {
        assert!(editor(vec![Field::Year], &["85"]).corrections().is_err());
        assert!(editor(vec![Field::TvdbId], &["0"]).corrections().is_err());
        let mut e = editor(vec![Field::Year], &["19a85"]);
        e.tidy(0);
        assert_eq!(e.values[0], "1985");
    }
}
