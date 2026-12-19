//! Small icon buttons in the header: the "more" menu and the sidebar toggle
//! beside the logo, and picture-in-picture and fullscreen on the right.

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, Div, ElementId, Rgba, Stateful, div, ease_out_quint, prelude::*, px,
    svg,
};

use rust_i18n::t;

use super::a11y::Accessible;
use super::theme::colors;

/// Side of the header's icon buttons.
const BUTTON: f32 = 28.0;

/// State of the sidebar toggle.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct SidebarToggle {
    pub open: bool,
    /// Bumped on every toggle so the icon animates (0: never toggled, so
    /// draw the resting state without animating).
    pub generation: u32,
    /// When it last opened or closed (the rail slides for [`ANIMATION`]).
    pub toggled_at: Option<Instant>,
}

impl SidebarToggle {
    pub(super) fn toggle(&mut self) {
        self.open = !self.open;
        self.generation = self.generation.wrapping_add(1).max(1);
        self.toggled_at = Some(Instant::now());
    }

    /// Open or close it: sliding, unless it's never been drawn yet (e.g.
    /// at start-up), when it's simply shown that way.
    pub(super) fn set_open(&mut self, open: bool, animate: bool) {
        if self.open == open {
            return;
        }
        if animate {
            self.toggle();
        } else {
            self.open = open;
        }
    }

    /// How far open the rail is at `now`, 0 (closed) to 1 (open), and
    /// whether it's still sliding.
    pub(super) fn openness(&self, now: Instant) -> (f32, bool) {
        let target = if self.open { 1.0 } else { 0.0 };
        let Some(at) = self.toggled_at.filter(|_| !super::motion::reduced()) else {
            return (target, false);
        };
        let t =
            (now.saturating_duration_since(at).as_secs_f32() / ANIMATION.as_secs_f32()).min(1.0);
        let eased = ease_out_quint()(t);
        let shown = if self.open { eased } else { 1.0 - eased };
        (shown, t < 1.0)
    }
}

fn icon_button(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
}

/// Three horizontal dots, for the (upcoming) quick menu.
pub(super) fn more_button(open: bool) -> Stateful<Div> {
    icon_button("more-button")
        .button(t!("a11y.menu"))
        .aria_expanded(open)
        .child(
            svg()
                .path("icons/more.svg")
                .size(px(16.))
                .text_color(colors().muted),
        )
}

/// Picture-in-picture (the mini-player); highlighted while it's open.
pub(super) fn pip_button(active: bool) -> Stateful<Div> {
    icon_button("pip-button")
        .toggle_button(t!("a11y.mini_player"), active)
        .when(active, |d| d.bg(colors().hover))
        .child(
            svg()
                .path("icons/pip.svg")
                .size(px(16.))
                .text_color(if active {
                    colors().highlight
                } else {
                    colors().muted
                }),
        )
}

/// Enter fullscreen, or leave it.
pub(super) fn fullscreen_button(fullscreen: bool) -> Stateful<Div> {
    icon_button("fullscreen-button")
        .toggle_button(t!("playback.fullscreen"), fullscreen)
        .child(
            svg()
                .path(if fullscreen {
                    "icons/minimize.svg"
                } else {
                    "icons/maximize.svg"
                })
                .size(px(16.))
                .text_color(colors().muted),
        )
}

/// Panel outline.
const ICON_W: f32 = 18.0;
const ICON_H: f32 = 14.0;
const STROKE: f32 = 1.5;
/// Width of the sidebar pane inside the icon: a thin strip when closed,
/// a wider filled pane when open.
const PANE_CLOSED: f32 = 5.0;
const PANE_OPEN: f32 = 8.0;
const ANIMATION: Duration = Duration::from_millis(220);

/// A window outline whose left pane widens and fills in when the sidebar
/// is open, animating between the two.
pub(super) fn sidebar_button(state: SidebarToggle) -> Stateful<Div> {
    let target = if state.open { 1.0 } else { 0.0 };
    let pane = |t: f32| {
        // Fill fades in with the slide (icon colour, mostly opaque at `t` = 1).
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(PANE_CLOSED + (PANE_OPEN - PANE_CLOSED) * t))
            .border_r(px(STROKE))
            .border_color(colors().muted)
            .bg(Rgba {
                a: t * 0.8,
                ..colors().muted
            })
    };
    let pane = if state.generation == 0 {
        pane(target).into_any_element()
    } else {
        // Keyed by generation so each toggle starts a fresh animation.
        pane(1.0 - target)
            .with_animation(
                ElementId::NamedInteger("sidebar-pane".into(), state.generation as u64),
                Animation::new(ANIMATION).with_easing(ease_out_quint()),
                move |_, t| pane((1.0 - target) + (2.0 * target - 1.0) * t),
            )
            .into_any_element()
    };
    icon_button("sidebar-button")
        .toggle_button(t!("a11y.sidebar"), state.open)
        .child(
            div()
                .relative()
                .w(px(ICON_W))
                .h(px(ICON_H))
                .rounded(px(3.))
                .overflow_hidden()
                .border(px(STROKE))
                .border_color(colors().muted)
                .child(pane),
        )
}

/// Thin vertical rule separating groups of header items.
pub(super) fn divider() -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(18.))
        .mx_1()
        .bg(colors().border)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_slides_open_and_shut() {
        let mut s = SidebarToggle::default();
        assert_eq!(s.openness(Instant::now()), (0.0, false), "starts shut");
        s.toggle();
        let at = s.toggled_at.unwrap();
        let (half, sliding) = s.openness(at + ANIMATION / 2);
        assert!(sliding && half > 0.5 && half < 1.0, "eases out: {half}");
        assert_eq!(s.openness(at + ANIMATION), (1.0, false));
        s.toggle();
        let at = s.toggled_at.unwrap();
        assert_eq!(s.openness(at).0, 1.0, "closing starts from open");
        assert_eq!(s.openness(at + ANIMATION * 2), (0.0, false));
    }
}
