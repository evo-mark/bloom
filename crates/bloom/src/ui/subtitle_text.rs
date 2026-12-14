//! Text subtitles (subtitle files, a file's text tracks) drawn in the
//! style chosen in Settings → Subtitles: font, size, colour, an outline,
//! a shadow and a box behind.
//!
//! gpui can't stroke text, so the outline is the text drawn again in the
//! outline colour, shifted a little each way round a circle, behind it.

use gpui::{Div, FontWeight, Hsla, Rgba, SharedString, div, prelude::*, px};

use crate::config::{Alignment, SubtitlesConfig};

/// The text size at 100%, as a fraction of the picture's height…
const SIZE: f32 = 0.045;
/// …and the least it's drawn at, on small and very small pictures.
const MIN_SIZE: f32 = 14.0;
const MIN_SIZE_SMALL: f32 = 10.0;
/// Below this picture height the smaller minimum applies.
const SMALL_PICTURE: f32 = 400.0;
/// How many copies make the outline: more for thick ones, so it stays
/// round.
const OUTLINE_STEPS: usize = 8;
const THICK_OUTLINE_STEPS: usize = 16;

/// `text` (lines split by `\n`) as subtitles on a picture `picture_h`
/// tall, raised `lift` above where `style` puts them (to clear the
/// controller). Absolutely placed across the picture's width.
pub(super) fn cue(text: &str, style: &SubtitlesConfig, picture_h: f32, lift: f32) -> Div {
    let min = if picture_h < SMALL_PICTURE {
        MIN_SIZE_SMALL
    } else {
        MIN_SIZE
    };
    let size = (picture_h * SIZE).max(min) * style.size as f32 / 100.0;
    let position = picture_h * style.position as f32 / 100.0;
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(position + lift))
        .flex()
        .map(|d| match style.alignment {
            Alignment::Left => d.justify_start(),
            Alignment::Centre => d.justify_center(),
            Alignment::Right => d.justify_end(),
        })
        .px_8()
        .child(block(text, style, size))
}

/// The lines of `text` at `size`, with their outline, shadow and box.
pub(super) fn block(text: &str, style: &SubtitlesConfig, size: f32) -> Div {
    let colour = colour(&style.colour, gpui::white());
    let outline = colour_or_black(&style.outline_colour);
    let thickness = (size * style.outline.fraction()).max(if style.outline.fraction() > 0.0 {
        1.0
    } else {
        0.0
    });
    let lines = |colour: Hsla| {
        let alignment = style.alignment;
        div()
            .text_color(colour)
            .map(|d| match alignment {
                Alignment::Left => d.text_left(),
                Alignment::Centre => d.text_center(),
                Alignment::Right => d.text_right(),
            })
            .children(
                text.lines()
                    .map(|l| div().child(SharedString::from(l.to_string())))
                    .collect::<Vec<_>>(),
            )
    };
    // A copy of the text in `colour`, `(dx, dy)` from it, behind it.
    let copy = |colour: Hsla, (dx, dy): (f32, f32)| {
        lines(colour).absolute().top(px(dy)).left(px(dx)).w_full()
    };
    let mut copies = Vec::new();
    if style.shadow {
        // Down and right, beyond the outline.
        let offset = thickness + (size * 0.06).max(1.0);
        let mut shadow = outline;
        shadow.a *= 0.6;
        copies.push(copy(shadow, (offset, offset)));
    }
    if thickness > 0.0 {
        let steps = if thickness > 2.5 {
            THICK_OUTLINE_STEPS
        } else {
            OUTLINE_STEPS
        };
        copies.extend((0..steps).map(|i| {
            let angle = i as f32 / steps as f32 * std::f32::consts::TAU;
            copy(outline, (angle.cos() * thickness, angle.sin() * thickness))
        }));
    }
    let mut background = colour_or_black(&style.background_colour);
    background.a = style.background_opacity.min(100) as f32 / 100.0;
    let font = style
        .font
        .clone()
        .map_or_else(super::ui_font, SharedString::from);
    div()
        .when(style.background, |d| {
            d.px(px(size * 0.4))
                .py(px(size * 0.15))
                .rounded_md()
                .bg(background)
        })
        .font_family(font)
        .when(style.bold, |d| d.font_weight(FontWeight::BOLD))
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .child(
            // The text sizes the block; the copies sit at its place.
            div()
                .relative()
                .children(copies)
                .child(lines(colour).relative()),
        )
}

/// How tall Settings' preview is…
const PREVIEW_H: f32 = 150.0;
/// …and the size of its text at 100%: as on a picture about 500 pixels
/// tall.
const PREVIEW_SIZE: f32 = 22.0;

/// Settings → Subtitles' preview: `text` in `style` over a backdrop
/// shading from `top` to `bottom` (a stand-in for a picture), placed as
/// it would be on one.
pub(super) fn preview(text: &str, style: &SubtitlesConfig, top: Rgba, bottom: Rgba) -> Div {
    use gpui::{linear_color_stop, linear_gradient};
    let size = PREVIEW_SIZE * style.size as f32 / 100.0;
    div()
        .relative()
        .w_full()
        .h(px(PREVIEW_H))
        .rounded_md()
        .overflow_hidden()
        .bg(linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        ))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(PREVIEW_H * style.position as f32 / 100.0))
                .flex()
                .map(|d| match style.alignment {
                    Alignment::Left => d.justify_start(),
                    Alignment::Centre => d.justify_center(),
                    Alignment::Right => d.justify_end(),
                })
                .px_4()
                .child(block(text, style, size)),
        )
}

/// `#rrggbb` (or `#rrggbbaa`) as a colour; `fallback` if it isn't one.
pub(super) fn colour(hex: &str, fallback: Hsla) -> Hsla {
    Rgba::try_from(hex.trim()).map_or(fallback, Hsla::from)
}

fn colour_or_black(hex: &str) -> Hsla {
    colour(hex, gpui::black())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(
            colour("#ff0000", gpui::black()),
            Hsla::from(gpui::rgb(0xff0000))
        );
        assert_eq!(colour("nonsense", gpui::white()), gpui::white());
    }
}
