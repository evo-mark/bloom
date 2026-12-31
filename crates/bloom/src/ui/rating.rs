//! A star rating: a row of stars, picked with the pointer (hovering shows
//! what a click would give) or the keyboard (arrows, Home, End, or the
//! number), and spoken as a slider. Without [`RatingInput::on_change`]
//! it only shows the rating.
//!
//! Values count steps, not stars: with [`RatingInput::halves`] a star is
//! two steps, so 7 is three and a half stars.

use std::rc::Rc;

use gpui::{
    App, ElementId, IntoElement, KeyDownEvent, RenderOnce, SharedString, Window, div, prelude::*,
    px, relative, svg,
};
use rust_i18n::t;

use super::a11y::Accessible;
use super::theme::colors;

type OnChange = Rc<dyn Fn(u8, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(super) struct RatingInput {
    id: ElementId,
    value: u8,
    stars: u8,
    halves: bool,
    size: f32,
    label: SharedString,
    on_change: Option<OnChange>,
}

impl RatingInput {
    /// `value` (in steps; 0: not rated) out of five whole stars, named
    /// `label` for screen readers.
    pub fn new(id: impl Into<ElementId>, value: u8, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value,
            stars: 5,
            halves: false,
            size: 16.,
            label: label.into(),
            on_change: None,
        }
    }

    pub fn stars(mut self, stars: u8) -> Self {
        self.stars = stars.max(1);
        self
    }

    /// Half stars can be picked.
    #[allow(dead_code, reason = "Bloom rates in whole stars")]
    pub fn halves(mut self, halves: bool) -> Self {
        self.halves = halves;
        self
    }

    /// Each star's size, in pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Makes it pickable; called with the new value. Picking the rating
    /// it already has takes it away (0).
    pub fn on_change(mut self, f: impl Fn(u8, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    fn steps(&self) -> u8 {
        if self.halves { 2 } else { 1 }
    }
}

/// The rating as spoken: "Not rated", "3 of 5 stars", "2.5 of 5 stars".
pub(super) fn spoken(value: u8, stars: u8, halves: bool) -> SharedString {
    if value == 0 {
        return t!("rating.none").into();
    }
    let n = if halves && value % 2 == 1 {
        format!("{}.5", value / 2)
    } else if halves {
        (value / 2).to_string()
    } else {
        value.to_string()
    };
    if n == "1" {
        t!("rating.one_star", max = stars).into()
    } else {
        t!("rating.stars", n = n, max = stars).into()
    }
}

/// The value after `key`, if it changes it.
fn keyed(key: &str, value: u8, total: u8, steps: u8, stars: u8) -> Option<u8> {
    let new = match key {
        "left" | "down" => value.saturating_sub(1),
        "right" | "up" => value.saturating_add(1).min(total),
        "home" => 0,
        "end" => total,
        _ => match key.parse::<u8>() {
            Ok(n) if n <= stars => n * steps,
            _ => return None,
        },
    };
    (new != value).then_some(new)
}

/// How much of star `i` (from 0) is filled at `value`: 0, ½ or 1.
fn fill(i: u8, value: u8, steps: u8) -> f32 {
    f32::from(value.saturating_sub(i * steps).min(steps)) / f32::from(steps)
}

impl RenderOnce for RatingInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let steps = self.steps();
        let total = self.stars * steps;
        let value = self.value.min(total);
        let size = self.size;
        let text = spoken(value, self.stars, self.halves);
        let hover = self.on_change.as_ref().map(|_| {
            window.use_keyed_state(
                ElementId::NamedChild(self.id.clone().into(), "hover".into()),
                cx,
                |_, _| None::<u8>,
            )
        });
        let shown = hover.as_ref().and_then(|h| *h.read(cx)).unwrap_or(value);

        let star = |i: u8| {
            let filled = fill(i, shown, steps);
            div()
                .relative()
                .flex_none()
                .size(px(size))
                .child(
                    svg()
                        .path("icons/star.svg")
                        .size(px(size))
                        .text_color(colors().faint),
                )
                .when(filled > 0., |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .w(relative(filled))
                            .overflow_hidden()
                            .child(
                                svg()
                                    .path("icons/star-fill.svg")
                                    .size(px(size))
                                    .text_color(colors().rating),
                            ),
                    )
                })
        };

        let row = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .gap(px((size * 0.15).round()));
        let Some(on_change) = self.on_change else {
            return row.aria_label(text).children((0..self.stars).map(star));
        };
        let hover = hover.expect("made with on_change");
        let set_hover = {
            let hover = hover.clone();
            move |to: Option<u8>, cx: &mut App| {
                hover.update(cx, |h, cx| {
                    if *h != to {
                        *h = to;
                        cx.notify();
                    }
                })
            }
        };
        let nudge = |by: i8| {
            let on_change = on_change.clone();
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                let new = value.saturating_add_signed(by).min(total);
                if new != value {
                    on_change(new, window, cx);
                }
            }
        };
        let stars = self.stars;
        row.slider(self.label, f64::from(value), (0., f64::from(total)), text)
            .aria_numeric_value_step(1.)
            .on_a11y_action(gpui::AccessibleAction::Increment, nudge(1))
            .on_a11y_action(gpui::AccessibleAction::Decrement, nudge(-1))
            .rounded_sm()
            .on_hover({
                let set_hover = set_hover.clone();
                move |on, _, cx| {
                    if !on {
                        set_hover(None, cx);
                    }
                }
            })
            .on_key_down({
                let on_change = on_change.clone();
                move |ev: &KeyDownEvent, window, cx| {
                    let k = &ev.keystroke;
                    if k.modifiers.modified() {
                        return;
                    }
                    if let Some(new) = keyed(&k.key, value, total, steps, stars) {
                        cx.stop_propagation();
                        on_change(new, window, cx);
                    }
                }
            })
            .children((0..stars).map(|i| {
                // One spot to click per step of the star: its halves, or all of it.
                let zones = (0..steps).map(|k| {
                    let to = i * steps + k + 1;
                    let (on_change, set_hover) = (on_change.clone(), set_hover.clone());
                    div()
                        .id(ElementId::NamedChild(
                            self.id.clone().into(),
                            format!("step-{to}").into(),
                        ))
                        .h_full()
                        .flex_1()
                        .cursor_pointer()
                        .on_hover({
                            let set_hover = set_hover.clone();
                            move |on, _, cx| {
                                if *on {
                                    set_hover(Some(to), cx);
                                }
                            }
                        })
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            // Shows what it is now, not what it would become again.
                            set_hover(None, cx);
                            on_change(if to == value { 0 } else { to }, window, cx);
                        })
                });
                star(i).child(div().absolute().inset_0().flex().children(zones))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_whole_and_half_stars() {
        assert_eq!(fill(0, 3, 1), 1.);
        assert_eq!(fill(2, 3, 1), 1.);
        assert_eq!(fill(3, 3, 1), 0.);
        // 3½ of 5 in halves.
        assert_eq!(fill(2, 7, 2), 1.);
        assert_eq!(fill(3, 7, 2), 0.5);
        assert_eq!(fill(4, 7, 2), 0.);
    }

    #[test]
    fn keys_move_within_bounds() {
        assert_eq!(keyed("right", 2, 5, 1, 5), Some(3));
        assert_eq!(keyed("right", 5, 5, 1, 5), None);
        assert_eq!(keyed("left", 0, 5, 1, 5), None);
        assert_eq!(keyed("home", 4, 5, 1, 5), Some(0));
        assert_eq!(keyed("end", 1, 10, 2, 5), Some(10));
        assert_eq!(keyed("3", 0, 10, 2, 5), Some(6), "a number is whole stars");
        assert_eq!(keyed("7", 0, 5, 1, 5), None);
        assert_eq!(keyed("a", 0, 5, 1, 5), None);
    }
}
