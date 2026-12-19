//! Settings → General → "Reduce motion": with it on (or, set to "System",
//! when the desktop asks), things change at once instead of sliding,
//! flying or fading. gpui's own animations (`with_animation`) jump to
//! their end; Bloom's hand-made ones check [`reduced`].

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::App;

use crate::config::ReduceMotion;

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Animations are cut out.
pub(super) fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// Apply the setting, given whether the desktop asks for less motion.
pub(super) fn apply(setting: ReduceMotion, desktop: bool, cx: &mut App) {
    let on = match setting {
        ReduceMotion::On => true,
        ReduceMotion::Off => false,
        ReduceMotion::System => desktop,
    };
    REDUCED.store(on, Ordering::Relaxed);
    // Redraws every window if it changed.
    cx.set_reduce_motion(on);
}
