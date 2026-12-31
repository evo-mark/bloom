//! A film's or show's details, shown after hovering over it on the Videos
//! page for a moment: its poster, title, year, genres and overview, then
//! what's known of watching it (how often, when, how far) and its files.
//!
//! What it shows is gathered only when it's about to show (by
//! [`PlayerView::video_card`]), so drawing the page costs nothing extra.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, Context, IntoElement, ObjectFit, Render, SharedString, WeakEntity, Window, div,
    prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::image_cache::cached_img;
use super::rating::RatingInput;
use super::theme::colors;
use super::video_details::Target;

/// How long the pointer rests on a film or show before its card shows.
pub(super) const DELAY: Duration = Duration::from_secs(1);
const WIDTH: f32 = 440.;
const POSTER_W: f32 = 84.;

/// Everything a card shows, gathered by the player.
#[derive(Debug, Clone, Default)]
pub(super) struct VideoCard {
    pub title: String,
    /// "1985 · Director's Cut", "3 seasons · 24 episodes".
    pub subtitle: String,
    pub genres: Vec<String>,
    pub overview: Option<String>,
    pub poster: Option<PathBuf>,
    /// Your stars, if you've rated it.
    pub rating: Option<u8>,
    /// Watching it: "Played" → "3 times", "Last watched" → "Yesterday, 21:10"…
    pub stats: Vec<(SharedString, String)>,
    /// Its file(s): "File" → "~/Videos/Brazil.mkv", "Size" → "2.3 GB"…
    pub file: Vec<(SharedString, String)>,
}

/// The tooltip builder for `target`'s card.
pub(super) fn tooltip(
    player: WeakEntity<PlayerView>,
    target: Target,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_, cx| {
        let card = player
            .upgrade()
            .and_then(|view| view.read(cx).video_card(&target));
        cx.new(|_| CardView(card)).into()
    }
}

struct CardView(Option<VideoCard>);

impl Render for CardView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Some(card) = &self.0 else {
            return div();
        };
        let poster = div()
            .flex_none()
            .w(px(POSTER_W))
            .h(px(POSTER_W * 1.5))
            .rounded_md()
            .overflow_hidden()
            .bg(colors().control)
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match &card.poster {
                Some(path) => d.child(
                    cached_img(path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
                None => d.child(
                    svg()
                        .path("icons/film.svg")
                        .size(px(28.))
                        .text_color(colors().muted),
                ),
            });
        let heading =
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_lg()
                        .line_clamp(2)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(card.title.clone()),
                )
                .when(!card.subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(colors().muted)
                            .child(card.subtitle.clone()),
                    )
                })
                .children(card.rating.map(|stars| {
                    RatingInput::new("card-rating", stars, t!("rating.label"))
                        .stars(crate::videos::ratings::MAX_STARS)
                        .size(14.)
                }))
                .when(!card.genres.is_empty(), |d| {
                    d.child(div().flex().flex_wrap().gap_1().pt_1().children(
                        card.genres.iter().map(|g| {
                            div()
                                .px_2()
                                .rounded_full()
                                .border_1()
                                .border_color(colors().border)
                                .text_xs()
                                .text_color(colors().muted)
                                .child(g.clone())
                        }),
                    ))
                });
        let facts = |rows: &[(SharedString, String)]| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(rows.iter().map(|(name, value)| {
                    div()
                        .flex()
                        .gap_3()
                        .text_sm()
                        .child(
                            div()
                                .flex_none()
                                .w(px(112.))
                                .text_color(colors().muted)
                                .child(name.clone()),
                        )
                        .child(div().flex_1().min_w(px(0.)).truncate().child(value.clone()))
                }))
        };
        let divider = || div().h(px(1.)).bg(colors().border);
        div()
            .font_family(super::ui_font())
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(colors().surface)
            .border_1()
            .border_color(colors().border)
            .shadow_lg()
            .text_color(colors().text)
            .child(div().flex().gap_4().child(poster).child(heading))
            .children(card.overview.clone().map(|o| {
                div()
                    .text_sm()
                    .line_clamp(5)
                    .text_color(colors().text)
                    .child(o)
            }))
            .when(!card.stats.is_empty(), |d| {
                d.child(divider()).child(facts(&card.stats))
            })
            .when(!card.file.is_empty(), |d| {
                d.child(divider()).child(facts(&card.file))
            })
    }
}

/// A file's size: "812 MB", "2.3 GB".
pub(super) fn size(bytes: u64) -> String {
    const MB: f64 = 1_000_000.;
    const GB: f64 = 1_000_000_000.;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else {
        format!("{:.0} MB", (b / MB).max(1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_easily() {
        assert_eq!(size(812_000_000), "812 MB");
        assert_eq!(size(2_345_000_000), "2.3 GB");
        assert_eq!(size(10), "1 MB");
    }
}
