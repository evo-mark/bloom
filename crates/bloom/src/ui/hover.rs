//! Mouse hover for disc menus.
//!
//! libbluray emulates mouse support on HDMV menus by selecting whatever
//! button is under the pointer. Menus are designed for remotes, though, and
//! may react to selection changes: e.g. on Interstellar, selecting a button on
//! the bottom bar closes the open "Scene Selections" panel, just like pressing
//! Down on a remote. Forwarding every pointer move therefore closes a submenu
//! as soon as the pointer twitches on the button that opened it, or passes
//! over another button on its way to the submenu.
//!
//! So hover is only forwarded once the pointer *rests* somewhere, and never
//! right around the spot that was just clicked. Clicks are always forwarded.

use std::time::Duration;

/// How long the pointer must rest before its position selects a button.
pub(super) const DWELL: Duration = Duration::from_millis(120);
/// Hover within this distance (video-frame pixels) of the last click is
/// ignored, so resting on the button just pressed doesn't re-select it.
const CLICK_RADIUS: f32 = 64.0;

#[derive(Debug, Default)]
pub(super) struct HoverFilter {
    last_click: Option<(u16, u16)>,
}

impl HoverFilter {
    pub(super) fn clicked(&mut self, at: (u16, u16)) {
        self.last_click = Some(at);
    }

    /// Whether a rested-on position should be sent to the disc.
    pub(super) fn should_hover(&self, at: (u16, u16)) -> bool {
        self.last_click
            .is_none_or(|c| distance(c, at) > CLICK_RADIUS)
    }

    pub(super) fn reset(&mut self) {
        self.last_click = None;
    }
}

fn distance(a: (u16, u16), b: (u16, u16)) -> f32 {
    let dx = f32::from(a.0) - f32::from(b.0);
    let dy = f32::from(a.1) - f32::from(b.1);
    dx.hypot(dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_hover_around_last_click() {
        let mut h = HoverFilter::default();
        assert!(h.should_hover((960, 950)), "no click yet");

        // Click "Scene Selections"; resting on it (with jitter) must not
        // re-select it, which would close the submenu it just opened.
        h.clicked((960, 950));
        assert!(!h.should_hover((960, 950)));
        assert!(!h.should_hover((975, 940)));

        // Resting on a thumbnail in the submenu is a real hover.
        assert!(h.should_hover((672, 740)));

        h.reset();
        assert!(h.should_hover((960, 950)));
    }
}
