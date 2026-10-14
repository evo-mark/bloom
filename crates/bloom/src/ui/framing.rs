//! How the picture is framed in the window: Video → Aspect Ratio (the
//! shape to show it at) and Video → Crop (the part of it to show), as in
//! VLC, plus "Auto" crop, which finds the black bars above and below a
//! film and fits the picture between them to the window, so on a wider
//! screen it fills more of it without losing anything.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rust_i18n::t;

/// Video → Aspect Ratio (VLC's list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum AspectRatio {
    /// The video's own shape.
    #[default]
    Default,
    R16x9,
    R4x3,
    R1x1,
    R16x10,
    R221,
    R235,
    R239,
    R5x4,
}

impl AspectRatio {
    pub(super) const ALL: [Self; 9] = [
        Self::Default,
        Self::R16x9,
        Self::R4x3,
        Self::R1x1,
        Self::R16x10,
        Self::R221,
        Self::R235,
        Self::R239,
        Self::R5x4,
    ];

    /// What the history calls it (stable: not translated).
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::R16x9 => "16:9",
            Self::R4x3 => "4:3",
            Self::R1x1 => "1:1",
            Self::R16x10 => "16:10",
            Self::R221 => "2.21:1",
            Self::R235 => "2.35:1",
            Self::R239 => "2.39:1",
            Self::R5x4 => "5:4",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Width ÷ height, or `None` for the video's own.
    pub(super) fn value(self) -> Option<f32> {
        Some(match self {
            Self::Default => return None,
            Self::R16x9 => 16.0 / 9.0,
            Self::R4x3 => 4.0 / 3.0,
            Self::R1x1 => 1.0,
            Self::R16x10 => 16.0 / 10.0,
            Self::R221 => 2.21,
            Self::R235 => 2.35,
            Self::R239 => 2.39,
            Self::R5x4 => 5.0 / 4.0,
        })
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Default => t!("framing.default").into_owned(),
            Self::R16x9 => "16:9".into(),
            Self::R4x3 => "4:3".into(),
            Self::R1x1 => "1:1".into(),
            Self::R16x10 => "16:10".into(),
            Self::R221 => "2.21:1".into(),
            Self::R235 => "2.35:1".into(),
            Self::R239 => "2.39:1".into(),
            Self::R5x4 => "5:4".into(),
        }
    }
}

/// Video → Crop (VLC's list, with Auto first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CropMode {
    /// Leave out black bars above and below the picture.
    #[default]
    Auto,
    /// The whole picture.
    None,
    R16x10,
    R16x9,
    R4x3,
    R185,
    R221,
    R235,
    R239,
    R5x3,
    R5x4,
    R1x1,
}

impl CropMode {
    pub(super) const ALL: [Self; 12] = [
        Self::Auto,
        Self::None,
        Self::R16x10,
        Self::R16x9,
        Self::R4x3,
        Self::R185,
        Self::R221,
        Self::R235,
        Self::R239,
        Self::R5x3,
        Self::R5x4,
        Self::R1x1,
    ];

    /// What the history calls it (stable: not translated).
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::R16x10 => "16:10",
            Self::R16x9 => "16:9",
            Self::R4x3 => "4:3",
            Self::R185 => "1.85:1",
            Self::R221 => "2.21:1",
            Self::R235 => "2.35:1",
            Self::R239 => "2.39:1",
            Self::R5x3 => "5:3",
            Self::R5x4 => "5:4",
            Self::R1x1 => "1:1",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    /// The shape to cut the picture to (width ÷ height), if a fixed one.
    fn ratio(self) -> Option<f32> {
        Some(match self {
            Self::Auto | Self::None => return None,
            Self::R16x10 => 16.0 / 10.0,
            Self::R16x9 => 16.0 / 9.0,
            Self::R4x3 => 4.0 / 3.0,
            Self::R185 => 1.85,
            Self::R221 => 2.21,
            Self::R235 => 2.35,
            Self::R239 => 2.39,
            Self::R5x3 => 5.0 / 3.0,
            Self::R5x4 => 5.0 / 4.0,
            Self::R1x1 => 1.0,
        })
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Auto => t!("framing.auto").into_owned(),
            Self::None => t!("framing.none").into_owned(),
            Self::R16x10 => "16:10".into(),
            Self::R16x9 => "16:9".into(),
            Self::R4x3 => "4:3".into(),
            Self::R185 => "1.85:1".into(),
            Self::R221 => "2.21:1".into(),
            Self::R235 => "2.35:1".into(),
            Self::R239 => "2.39:1".into(),
            Self::R5x3 => "5:3".into(),
            Self::R5x4 => "5:4".into(),
            Self::R1x1 => "1:1".into(),
        }
    }

    /// The part of a picture shown at `aspect` (width ÷ height) to keep,
    /// for a fixed shape (centred); the whole of it otherwise.
    pub(super) fn fixed_crop(self, aspect: f32) -> Crop {
        let Some(ratio) = self.ratio().filter(|_| aspect > 0.0) else {
            return Crop::NONE;
        };
        if ratio > aspect {
            // Wider: cut the top and bottom.
            let cut = (1.0 - aspect / ratio) / 2.0;
            Crop {
                top: cut,
                bottom: cut,
                ..Crop::NONE
            }
        } else {
            let cut = (1.0 - ratio / aspect) / 2.0;
            Crop {
                left: cut,
                right: cut,
                ..Crop::NONE
            }
        }
    }
}

/// How much of each side of the picture to leave out (fractions of its
/// height or width).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Crop {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

impl Crop {
    pub(super) const NONE: Self = Self {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };

    fn width(self) -> f32 {
        (1.0 - self.left - self.right).max(0.01)
    }

    fn height(self) -> f32 {
        (1.0 - self.top - self.bottom).max(0.01)
    }

    /// Part way from `self` to `to` (`t` 0..=1).
    pub(super) fn toward(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            top: mix(self.top, to.top),
            bottom: mix(self.bottom, to.bottom),
            left: mix(self.left, to.left),
            right: mix(self.right, to.right),
        }
    }

    pub(super) fn is_close(self, other: Self) -> bool {
        (self.top - other.top).abs() < 0.001
            && (self.bottom - other.bottom).abs() < 0.001
            && (self.left - other.left).abs() < 0.001
            && (self.right - other.right).abs() < 0.001
    }
}

/// A rectangle: `x`, `y` from the picture area's top left.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(super) fn bottom(self) -> f32 {
        self.y + self.h
    }
}

/// Where everything goes in the picture area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// The whole picture (parts of it may be outside `visible`).
    pub picture: Rect,
    /// The part of it showing: what's left after cropping.
    pub visible: Rect,
    /// The 16:9 Blu-ray frame menus and subtitles are drawn on, moved and
    /// scaled with the picture.
    pub frame: Rect,
}

/// Lay out a picture whose own shape is `own_aspect` in an area `aw`×`ah`
/// with the 16:9 frame (`frame_aspect`) around it: shown at `aspect` if
/// given, `crop` left out, and what's left as large as fits, centred.
pub(super) fn layout(
    (aw, ah): (f32, f32),
    frame_aspect: f32,
    own_aspect: f32,
    aspect: Option<f32>,
    crop: Crop,
) -> Layout {
    let shape = |a: f32| a.is_finite() && a > 0.0;
    let own = if shape(own_aspect) {
        own_aspect
    } else {
        frame_aspect
    };
    let shown = aspect.filter(|&a| shape(a)).unwrap_or(own);
    // Unchanged, the picture sits at its own shape in the frame, which is
    // as large as fits.
    let frame0 = fit(aw, ah, frame_aspect);
    let p = fit(frame0.w, frame0.h, own);
    let picture0 = Rect {
        x: frame0.x + p.x,
        y: frame0.y + p.y,
        ..p
    };
    // The part showing, as large as fits; the whole picture around it.
    let visible = fit(aw, ah, shown * crop.width() / crop.height());
    let picture = Rect {
        w: visible.w / crop.width(),
        h: visible.h / crop.height(),
        x: 0.0,
        y: 0.0,
    };
    let picture = Rect {
        x: visible.x - crop.left * picture.w,
        y: visible.y - crop.top * picture.h,
        ..picture
    };
    // The frame moves and scales with the picture.
    let (sx, sy) = if picture0.w > 0.0 && picture0.h > 0.0 {
        (picture.w / picture0.w, picture.h / picture0.h)
    } else {
        (1.0, 1.0)
    };
    let frame = Rect {
        x: picture.x + (frame0.x - picture0.x) * sx,
        y: picture.y + (frame0.y - picture0.y) * sy,
        w: frame0.w * sx,
        h: frame0.h * sy,
    };
    Layout {
        picture,
        visible,
        frame,
    }
}

/// A shape `aspect` wide, as large as fits in `aw`×`ah`, centred.
fn fit(aw: f32, ah: f32, aspect: f32) -> Rect {
    let (aw, ah) = (aw.max(0.0), ah.max(0.0));
    if !(aspect.is_finite() && aspect > 0.0) || aw <= 0.0 || ah <= 0.0 {
        return Rect {
            x: 0.0,
            y: 0.0,
            w: aw,
            h: ah,
        };
    }
    let (w, h) = if aw / ah > aspect {
        (ah * aspect, ah)
    } else {
        (aw, aw / aspect)
    };
    Rect {
        x: (aw - w) / 2.0,
        y: (ah - h) / 2.0,
        w,
        h,
    }
}

/// Points looked at across each row.
const SAMPLES: usize = 96;
/// A channel this bright or less is black (video black is 16 of 255 in
/// limited range, plus noise).
const BLACK_LEVEL: u8 = 40;
/// Rows with no more than this share of brighter points are black.
const BRIGHT_SHARE: usize = 32;

/// The black bars above and below a picture (`bgra`, `w`×`h`), as
/// fractions of its height; `None` if it's too dark to tell.
pub(super) fn letterbox(bgra: &[u8], w: u32, h: u32) -> Option<(f32, f32)> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h < 8 || bgra.len() < w * h * 4 {
        return None;
    }
    let samples = SAMPLES.min(w);
    let black = |y: usize| {
        let row = &bgra[y * w * 4..(y + 1) * w * 4];
        let bright = (0..samples)
            .map(|i| (i * w + w / 2) / samples)
            .filter(|&x| row[x * 4..x * 4 + 3].iter().any(|&c| c > BLACK_LEVEL))
            .count();
        bright <= samples / BRIGHT_SHARE
    };
    let top = (0..h).take_while(|&y| black(y)).count();
    if top >= h / 2 {
        return None; // a dark picture
    }
    let bottom = (0..h).rev().take_while(|&y| black(y)).count();
    Some((top as f32 / h as f32, bottom as f32 / h as f32))
}

/// How often frames are looked at for bars.
pub(super) const DETECT_EVERY: Duration = Duration::from_millis(200);
/// Bars must stay the same this long before the picture is cut closer…
const GROW_AFTER: Duration = Duration::from_secs(3);
/// …in this many looks…
const GROW_LOOKS: usize = 10;
/// …varying by no more than this (a share of the height).
const STEADY: f32 = 0.004;
/// Bars thinner than this aren't bars (a share of the height).
const MIN_BAR: f32 = 0.01;
/// No film is wider than this: a narrower strip is a title on black.
const WIDEST_FILM: f32 = 2.8;

/// "Auto" crop: the bars found so far, made steady. Bars that shrink
/// (picture where a bar was) are followed at once, so nothing is lost;
/// bars that grow only once they've stayed put for a while, so a dark
/// scene doesn't cut the picture.
#[derive(Debug, Default)]
pub(super) struct AutoCrop {
    /// Top and bottom, as fractions of the height.
    bars: (f32, f32),
    looks: VecDeque<(Instant, (f32, f32))>,
    last_look: Option<Instant>,
}

impl AutoCrop {
    /// Time to look at another frame.
    pub(super) fn due(&self, now: Instant) -> bool {
        self.last_look
            .is_none_or(|t| now.duration_since(t) >= DETECT_EVERY)
    }

    /// Take a look's result (`found`, from [`letterbox`]) for a picture
    /// shown at `aspect`. Returns whether the crop changed.
    pub(super) fn look(&mut self, found: Option<(f32, f32)>, aspect: f32, now: Instant) -> bool {
        self.last_look = Some(now);
        let Some((top, bottom)) = found else {
            return false;
        };
        let snap = |b: f32| if b < MIN_BAR { 0.0 } else { b };
        let (top, bottom) = (snap(top), snap(bottom));
        let left = (1.0 - top - bottom).max(0.01);
        if aspect / left > WIDEST_FILM {
            return false; // a title or credits on black
        }
        let before = self.bars;
        // Picture in a bar: show it, now.
        self.bars = (self.bars.0.min(top), self.bars.1.min(bottom));
        self.looks.push_back((now, (top, bottom)));
        while self
            .looks
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > GROW_AFTER)
        {
            self.looks.pop_front();
        }
        let steady = |pick: fn(&(f32, f32)) -> f32| {
            let values = self.looks.iter().map(|(_, b)| pick(b));
            let (lo, hi) = values.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            (hi - lo <= STEADY).then_some(lo)
        };
        let spanned = self
            .looks
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) >= GROW_AFTER - DETECT_EVERY * 2);
        if self.looks.len() >= GROW_LOOKS && spanned {
            if let (Some(t), Some(b)) = (steady(|b| b.0), steady(|b| b.1)) {
                self.bars = (self.bars.0.max(t), self.bars.1.max(b));
            }
        }
        self.bars != before
    }

    pub(super) fn crop(&self) -> Crop {
        Crop {
            top: self.bars.0,
            bottom: self.bars.1,
            ..Crop::NONE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_keep_their_names() {
        for a in AspectRatio::ALL {
            assert_eq!(AspectRatio::from_id(a.id()), Some(a));
        }
        for c in CropMode::ALL {
            assert_eq!(CropMode::from_id(c.id()), Some(c));
        }
        assert_eq!(CropMode::from_id("nonsense"), None);
    }

    fn close(a: Rect, b: Rect) -> bool {
        [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
            .iter()
            .all(|(p, q)| (p - q).abs() < 0.01)
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    const HD: f32 = 16.0 / 9.0;

    #[test]
    fn unchanged_by_default() {
        let l = layout((1600.0, 900.0), HD, HD, None, Crop::NONE);
        assert!(close(l.picture, rect(0.0, 0.0, 1600.0, 900.0)));
        assert!(close(l.frame, l.picture));
        assert!(close(l.visible, l.picture));
        // 4:3 SD pillarboxed in the 16:9 frame.
        let l = layout((1600.0, 900.0), HD, 4.0 / 3.0, None, Crop::NONE);
        assert!(close(l.picture, rect(200.0, 0.0, 1200.0, 900.0)));
        assert!(close(l.frame, rect(0.0, 0.0, 1600.0, 900.0)));
    }

    #[test]
    fn bars_cropped_fill_a_wide_screen() {
        // A 2.39:1 film in a 16:9 frame, on a screen wider than that.
        let bar = (1.0 - HD / 2.39) / 2.0;
        let crop = Crop {
            top: bar,
            bottom: bar,
            ..Crop::NONE
        };
        let l = layout((2800.0, 1080.0), HD, HD, None, crop);
        // The film fills the screen's height…
        assert!((l.visible.h - 1080.0).abs() < 0.5, "{l:?}");
        assert!((l.visible.w - 1080.0 * 2.39).abs() < 1.0);
        // …the bars beyond it, and the frame (for subtitles) with it.
        assert!(l.picture.y < 0.0 && l.picture.bottom() > 1080.0);
        // A little narrower than the film (2560×1080 is 2.37:1): fills
        // the width instead, still far larger than without the crop.
        let l = layout((2560.0, 1080.0), HD, HD, None, crop);
        assert!((l.visible.w - 2560.0).abs() < 0.5 && l.picture.h > 1400.0);
        assert!(close(l.frame, l.picture));
        // On a 16:9 screen there's nothing to gain: same size as before.
        let l = layout((1920.0, 1080.0), HD, HD, None, crop);
        assert!(close(l.picture, rect(0.0, 0.0, 1920.0, 1080.0)));
    }

    #[test]
    fn aspect_ratio_reshapes_the_picture() {
        let l = layout((1600.0, 900.0), HD, HD, Some(4.0 / 3.0), Crop::NONE);
        assert!(close(l.picture, rect(200.0, 0.0, 1200.0, 900.0)));
        assert!(close(l.frame, l.picture), "the frame squeezes with it");
    }

    #[test]
    fn fixed_crops() {
        let c = CropMode::R235.fixed_crop(HD);
        assert!((c.top - (1.0 - HD / 2.35) / 2.0).abs() < 1e-6 && c.left == 0.0);
        let c = CropMode::R4x3.fixed_crop(HD);
        assert!((c.left - 0.125).abs() < 1e-6 && c.top == 0.0);
        assert_eq!(CropMode::None.fixed_crop(HD), Crop::NONE);
        assert_eq!(CropMode::Auto.fixed_crop(HD), Crop::NONE);
    }

    /// A `w`×`h` grey picture with black bars `top` and `bottom` rows deep.
    fn picture(w: u32, h: u32, top: u32, bottom: u32) -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..h {
            let black = y < top || y >= h - bottom;
            for _ in 0..w {
                let v = if black { 8 } else { 120 };
                px.extend_from_slice(&[v, v, v, 255]);
            }
        }
        px
    }

    #[test]
    fn finds_the_bars() {
        let px = picture(320, 180, 25, 25);
        let (t, b) = letterbox(&px, 320, 180).unwrap();
        assert!((t - 25.0 / 180.0).abs() < 1e-6 && (b - 25.0 / 180.0).abs() < 1e-6);
        assert_eq!(
            letterbox(&picture(320, 180, 180, 0), 320, 180),
            None,
            "all black"
        );
    }

    #[test]
    fn steady_bars_crop_and_picture_in_them_uncrops_at_once() {
        let mut auto = AutoCrop::default();
        let start = Instant::now();
        let at = |n: u32| start + DETECT_EVERY * n;
        // One look isn't enough: it could be a dark scene.
        assert!(!auto.look(Some((0.12, 0.12)), HD, at(0)));
        let mut changed = false;
        for n in 1..=16 {
            changed |= auto.look(Some((0.12, 0.12)), HD, at(n));
        }
        assert!(changed);
        assert_eq!(auto.crop().top, 0.12);
        // Picture in the bottom bar (subtitles there): shown at once.
        assert!(auto.look(Some((0.12, 0.05)), HD, at(17)));
        assert_eq!(auto.crop().bottom, 0.05);
        // A dark scene, its edges darker, varying: no closer crop.
        for n in 18..40 {
            let wobble = if n % 2 == 0 { 0.2 } else { 0.3 };
            auto.look(Some((wobble, wobble)), HD, at(n));
        }
        assert_eq!(auto.crop().bottom, 0.05);
        // A title on black is ignored.
        let mut auto = AutoCrop::default();
        for n in 0..20 {
            auto.look(Some((0.4, 0.4)), HD, at(n));
        }
        assert_eq!(auto.crop(), Crop::NONE);
    }
}
