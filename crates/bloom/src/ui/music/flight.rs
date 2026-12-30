//! The artist's picture flying between the grid or list and their page.

use super::*;

/// Starts fast so the picture reacts to the click immediately, then settles gently.
pub(super) fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

pub(super) fn lerp_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| px(f32::from(a) + (f32::from(b) - f32::from(a)) * t);
    Bounds {
        origin: point(mix(a.origin.x, b.origin.x), mix(a.origin.y, b.origin.y)),
        size: size(
            mix(a.size.width, b.size.width),
            mix(a.size.height, b.size.height),
        ),
    }
}

/// Drawn over everything at `frame.bounds`.
pub(in crate::ui) fn flying_picture(frame: FlightFrame) -> impl IntoElement {
    let side = f32::from(frame.bounds.size.width);
    div()
        .absolute()
        .left(frame.bounds.origin.x)
        .top(frame.bounds.origin.y)
        .child(art(frame.picture.as_deref(), side, true, "icons/user.svg"))
}

/// Reports where it was laid out. It fills its parent and draws nothing.
pub(super) fn probe(record: impl Fn(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| record(bounds), |_, _, _, _| {})
        .absolute()
        .size_full()
}
