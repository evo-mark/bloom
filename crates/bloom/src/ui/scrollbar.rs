//! Overlay scrollbars, as on macOS: a thin thumb that shows while a list
//! scrolls and fades a moment after, and widens (with a faint track) when
//! the pointer comes to it. Drag the thumb to scroll; click the track to
//! move a page.
//!
//! [`Scrollbar`] is an element given a scroll area's [`ScrollHandle`]: put
//! it after the area's content (as its last child, or a sibling after it)
//! so it's drawn on top. It draws over the area's right edge (wherever the
//! element itself is laid out: it takes no space).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Position, Rgba, ScrollHandle, Style, Task, Window, fill, point, px, size,
};

use super::theme::colors;

/// How long it stays after scrolling stops, then how long it takes to fade.
const HOLD: Duration = Duration::from_millis(1000);
const FADE: Duration = Duration::from_millis(400);
/// How long it takes to widen or narrow.
const EXPAND: Duration = Duration::from_millis(120);
/// The thumb's width, thin and hovered.
const THIN: f32 = 4.;
const WIDE: f32 = 9.;
/// Gaps between the bar and the area's right edge, top and bottom.
const MARGIN: f32 = 2.;
/// Shortest the thumb gets.
const MIN_THUMB: f32 = 24.;

/// A scrollbar's state between frames (one for each scroll area).
pub(super) type Bar = Rc<RefCell<BarState>>;

#[derive(Default)]
pub(super) struct BarState {
    /// How far down the area was, last drawn.
    last_offset: Option<Pixels>,
    /// When it last scrolled (or the pointer left it).
    active_at: Option<Instant>,
    /// The pointer's over it (or dragging it).
    hovered: bool,
    /// When `hovered` last changed.
    hover_at: Option<Instant>,
    drag: Option<Drag>,
    /// Wakes it to start fading.
    wake: Option<Task<()>>,
}

#[derive(Clone, Copy)]
struct Drag {
    /// Where the pointer and the scroll position were when it was grabbed.
    from_y: Pixels,
    from_offset: Pixels,
}

/// What the scroll area's length and position work out as, on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Thumb {
    top: f32,
    len: f32,
}

/// The thumb on a track `track` long, for a viewport `viewport` long with
/// `max` more to scroll, scrolled `offset` (0 to `max`) down.
fn thumb(track: f32, viewport: f32, max: f32, offset: f32) -> Thumb {
    let len = (track * viewport / (viewport + max))
        .max(MIN_THUMB)
        .min(track);
    let top = if max > 0. {
        (track - len) * (offset / max).clamp(0., 1.)
    } else {
        0.
    };
    Thumb { top, len }
}

/// How visible it is (1 to 0) `since` it was last active.
fn visibility(since: Duration) -> f32 {
    if since <= HOLD {
        1.
    } else {
        1. - ((since - HOLD).as_secs_f32() / FADE.as_secs_f32()).min(1.)
    }
}

/// The scroll area's scrollbar. `on_grab` runs as the thumb or track is
/// pressed (to catch a fling).
pub(super) struct Scrollbar {
    handle: ScrollHandle,
    bar: Bar,
    on_grab: Option<OnGrab>,
}

type OnGrab = Rc<dyn Fn(&mut App)>;

impl Scrollbar {
    pub fn new(handle: ScrollHandle, bar: Bar) -> Self {
        Self {
            handle,
            bar,
            on_grab: None,
        }
    }

    pub fn on_grab(mut self, f: impl Fn(&mut App) + 'static) -> Self {
        self.on_grab = Some(Rc::new(f));
        self
    }
}

pub(super) struct Prepainted {
    hitbox: Hitbox,
    /// Where the bar runs, at its widest.
    track: Bounds<Pixels>,
    thumb: Thumb,
    viewport: Pixels,
    max: Pixels,
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepainted>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Out of the flow, taking no room: it draws where the area is.
        let style = Style {
            position: Position::Absolute,
            size: size(px(0.).into(), px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let area = self.handle.bounds();
        let max = self.handle.max_offset().y;
        let offset = -self.handle.offset().y;
        let mut bar = self.bar.borrow_mut();
        if max <= px(0.) || area.size.height <= px(0.) {
            bar.last_offset = None;
            bar.drag = None;
            return None;
        }
        // Scrolled since last time (not just shown).
        if bar.last_offset.is_some_and(|last| last != offset) {
            bar.active_at = Some(Instant::now());
        }
        bar.last_offset = Some(offset);

        let track = Bounds::new(
            point(area.right() - px(WIDE + MARGIN), area.top() + px(MARGIN)),
            size(px(WIDE), area.size.height - px(2. * MARGIN)),
        );
        let thumb = thumb(
            f32::from(track.size.height),
            f32::from(area.size.height),
            f32::from(max),
            f32::from(offset),
        );
        // Up to the edge, so the pointer meets it on its way out.
        let zone = Bounds::new(track.origin, size(px(WIDE + MARGIN), track.size.height));
        let hitbox = window.insert_hitbox(zone, HitboxBehavior::Normal);
        Some(Prepainted {
            hitbox,
            track,
            thumb,
            viewport: area.size.height,
            max,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(p) = prepaint.take() else {
            return;
        };
        let now = Instant::now();
        let view = window.current_view();
        let mut bar = self.bar.borrow_mut();

        let hovered = p.hitbox.is_hovered(window) || bar.drag.is_some();
        if hovered != bar.hovered {
            bar.hovered = hovered;
            bar.hover_at = Some(now);
            if !hovered {
                // Lingers a moment after the pointer leaves.
                bar.active_at = Some(now);
            }
        }
        let still = super::motion::reduced();
        let expanding = bar.hover_at.filter(|_| !still).map_or(1., |at| {
            (now.duration_since(at).as_secs_f32() / EXPAND.as_secs_f32()).min(1.)
        });
        let wide = if hovered { expanding } else { 1. - expanding };
        let since = bar.active_at.map(|at| now.duration_since(at));
        let shown = match since {
            _ if hovered => 1.,
            // Gone at once when the moment's up, rather than fading.
            Some(since) if still => f32::from(u8::from(since <= HOLD)),
            Some(since) => visibility(since),
            None => 0.,
        };

        // Keep it moving: frames while it fades or widens, and a wake for
        // the fade to start.
        if expanding < 1. || (shown > 0. && shown < 1.) {
            window.request_animation_frame();
        }
        bar.wake = match since {
            Some(since) if !hovered && since < HOLD => {
                let wait = HOLD - since;
                Some(window.spawn(cx, async move |cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = cx.update(|_, cx| cx.notify(view));
                }))
            }
            _ => None,
        };

        if shown > 0. {
            let width = px(THIN + (WIDE - THIN) * wide);
            let tint = |alpha: f32| {
                Hsla::from(Rgba {
                    a: alpha,
                    ..colors().text
                })
            };
            if wide > 0. {
                window.paint_quad(
                    fill(p.track, tint(0.06 * wide * shown)).corner_radii(px(WIDE / 2.)),
                );
            }
            let thumb = Bounds::new(
                point(p.track.right() - width, p.track.top() + px(p.thumb.top)),
                size(width, px(p.thumb.len)),
            );
            window.paint_quad(
                fill(thumb, tint((0.35 + 0.2 * wide) * shown)).corner_radii(width / 2.),
            );
        }
        drop(bar);

        let travel = p.track.size.height - px(p.thumb.len);
        // Hovering (or leaving): drawn again to widen (or narrow).
        window.on_mouse_event({
            let (bar, handle, hitbox) = (self.bar.clone(), self.handle.clone(), p.hitbox.clone());
            move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut bar = bar.borrow_mut();
                if let Some(drag) = bar.drag {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        bar.drag = None;
                    } else if travel > px(0.) {
                        let moved = (ev.position.y - drag.from_y) / travel * p.max;
                        let to = (drag.from_offset + moved).clamp(px(0.), p.max);
                        let x = handle.offset().x;
                        handle.set_offset(point(x, -to));
                    }
                    cx.notify(view);
                    cx.stop_propagation();
                } else if hitbox.is_hovered(window) != bar.hovered {
                    cx.notify(view);
                }
            }
        });
        // Grabbing the thumb, or a page up or down on the track.
        window.on_mouse_event({
            let (bar, handle, hitbox) = (self.bar.clone(), self.handle.clone(), p.hitbox.clone());
            let on_grab = self.on_grab.clone();
            let track = p.track;
            let thumb = p.thumb;
            move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || ev.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                if let Some(grab) = &on_grab {
                    grab(cx);
                }
                let offset = -handle.offset().y;
                let y = ev.position.y - track.top();
                let mut bar = bar.borrow_mut();
                if y < px(thumb.top) {
                    let to = (offset - p.viewport).max(px(0.));
                    handle.set_offset(point(handle.offset().x, -to));
                } else if y > px(thumb.top + thumb.len) {
                    let to = (offset + p.viewport).min(p.max);
                    handle.set_offset(point(handle.offset().x, -to));
                } else {
                    bar.drag = Some(Drag {
                        from_y: ev.position.y,
                        from_offset: offset,
                    });
                }
                cx.notify(view);
                cx.stop_propagation();
            }
        });
        window.on_mouse_event({
            let bar = self.bar.clone();
            move |ev: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                let mut bar = bar.borrow_mut();
                if bar.drag.take().is_some() {
                    bar.active_at = Some(Instant::now());
                    cx.notify(view);
                    cx.stop_propagation();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_shows_how_much_is_in_view_and_where() {
        // Half of it in view: half the track, at the top, then the bottom.
        assert_eq!(thumb(100., 200., 200., 0.), Thumb { top: 0., len: 50. });
        assert_eq!(thumb(100., 200., 200., 200.), Thumb { top: 50., len: 50. });
        assert_eq!(thumb(100., 200., 200., 100.), Thumb { top: 25., len: 50. });
        // Very long: no shorter than the minimum, still reaching the end.
        let long = thumb(100., 200., 100_000., 100_000.);
        assert_eq!(long.len, MIN_THUMB);
        assert_eq!(long.top + long.len, 100.);
        // Overscrolled either way stays on the track.
        assert_eq!(thumb(100., 200., 200., -10.).top, 0.);
        assert_eq!(thumb(100., 200., 200., 900.).top, 50.);
    }

    #[test]
    fn it_lingers_then_fades() {
        assert_eq!(visibility(Duration::ZERO), 1.);
        assert_eq!(visibility(HOLD), 1.);
        assert!((visibility(HOLD + FADE / 2) - 0.5).abs() < 0.01);
        assert_eq!(visibility(HOLD + FADE), 0.);
        assert_eq!(visibility(HOLD * 10), 0.);
    }
}
