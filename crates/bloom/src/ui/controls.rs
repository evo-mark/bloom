//! On-screen playback controller: fades in on mouse movement, out after
//! 3 s idle. Shows the source, a seek bar with chapter marks, and
//! previous-chapter / play-pause / stop / next-chapter buttons.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bloom_engine::PlaylistInfo;
use gpui::{
    Animation, AnimationExt, Bounds, Context, Div, MouseButton, MouseDownEvent, Pixels, Point,
    RenderImage, SharedString, Stateful, Window, canvas, div, img, linear_color_stop,
    linear_gradient, prelude::*, px, rgb, rgba, svg,
};

use super::PlayerView;
use super::media_menu::{self, MediaAnchor, MediaMenuModel, MediaTab};
use super::overlay::{MUTED, TEAL, TEXT};
use super::player::format_time;

/// Idle time before the controller hides.
pub(super) const HIDE_AFTER: Duration = Duration::from_secs(3);
/// Pointer travel (px) that counts as "the mouse moved".
const MOVE_THRESHOLD: f32 = 6.0;
const FADE_IN: Duration = Duration::from_millis(150);
const FADE_OUT: Duration = Duration::from_millis(300);
/// Approximate height of the controller (subtitles are raised by this much
/// while it's visible).
pub(super) const HEIGHT: f32 = 160.0;
/// Horizontal padding of the controller inside the video frame.
pub(super) const PAD_X: f32 = 16.0;

/// Visibility state machine for the controller.
#[derive(Debug, Default)]
pub(super) struct ControlsState {
    /// Set while shown (fading in or fully visible).
    shown_at: Option<Instant>,
    /// Set while fading out.
    hiding_at: Option<Instant>,
    last_activity: Option<Instant>,
    /// Pointer position at the last counted movement.
    anchor: Option<Point<Pixels>>,
    /// Pointer is over the controller (keeps it visible).
    pub(super) hovered: bool,
    /// A popover of the controller is open (keeps it visible).
    pub(super) pinned: bool,
}

impl ControlsState {
    /// Pointer moved to `pos`; returns `true` if that counts as activity.
    pub(super) fn pointer_moved(&mut self, pos: Point<Pixels>) -> bool {
        let moved = self.anchor.is_none_or(|a| {
            let (dx, dy) = (f32::from(pos.x - a.x), f32::from(pos.y - a.y));
            dx.hypot(dy) >= MOVE_THRESHOLD
        });
        if moved {
            self.anchor = Some(pos);
        }
        moved
    }

    /// Show (or keep showing) the controller.
    pub(super) fn activity(&mut self) {
        let now = Instant::now();
        if self.shown_at.is_none() || self.hiding_at.is_some() {
            // Fade in from the current opacity when interrupting a fade-out.
            let start = self.opacity_at(now);
            self.shown_at = Some(now - FADE_IN.mul_f32(start));
            self.hiding_at = None;
        }
        self.last_activity = Some(now);
    }

    /// Time until the controller should start hiding, or `None` if hidden.
    pub(super) fn hide_in(&self) -> Option<Duration> {
        self.shown_at?;
        if self.hiding_at.is_some() {
            return None;
        }
        if self.hovered || self.pinned {
            return Some(Duration::from_millis(500)); // recheck later
        }
        let idle = self.last_activity.map_or(HIDE_AFTER, |t| t.elapsed());
        Some(HIDE_AFTER.saturating_sub(idle))
    }

    pub(super) fn start_hiding(&mut self) {
        if self.shown_at.is_some() && self.hiding_at.is_none() {
            self.hiding_at = Some(Instant::now());
        }
    }

    pub(super) fn hide_now(&mut self) {
        self.shown_at = None;
        self.hiding_at = None;
        self.hovered = false;
    }

    /// Fully hidden (not showing or fading).
    pub(super) fn hidden(&self) -> bool {
        self.shown_at.is_none()
    }

    /// Current opacity (0 = hidden).
    pub(super) fn opacity_at(&self, now: Instant) -> f32 {
        let Some(shown) = self.shown_at else {
            return 0.0;
        };
        let fade_in =
            (now.saturating_duration_since(shown).as_secs_f32() / FADE_IN.as_secs_f32()).min(1.0);
        match self.hiding_at {
            Some(h) => {
                let out = now.saturating_duration_since(h).as_secs_f32() / FADE_OUT.as_secs_f32();
                (fade_in * (1.0 - out)).max(0.0)
            }
            None => fade_in,
        }
    }

    /// `true` while an opacity transition is running (needs repaints).
    pub(super) fn animating(&self, now: Instant) -> bool {
        match (self.shown_at, self.hiding_at) {
            (Some(_), Some(_)) => true,
            (Some(s), None) => now.saturating_duration_since(s) < FADE_IN,
            _ => false,
        }
    }

    /// Finish a completed fade-out.
    pub(super) fn settle(&mut self, now: Instant) {
        if self.hiding_at.is_some() && self.opacity_at(now) <= 0.0 {
            self.hide_now();
        }
    }
}

/// What the controller displays.
pub(super) struct ControlsModel<'a> {
    pub title: SharedString,
    pub paused: bool,
    /// Presented playlist time.
    pub time: Option<Duration>,
    pub playlist: Option<&'a PlaylistInfo>,
    /// Pointer position over the seek bar (0..=1), if hovering it.
    pub hover: Option<f32>,
    /// Preview thumbnails: `None` if unavailable, else the image for the
    /// hovered point (`None` while it loads).
    pub preview: Option<Option<Arc<RenderImage>>>,
    /// Seek bar width in pixels (for placing the hover bubble).
    pub bar_width: f32,
    /// Volume slider position 0..=1, and mute.
    pub volume: f32,
    pub muted: bool,
    pub fullscreen: bool,
    /// Picture-in-picture is available (shows its button).
    pub pip: bool,
    /// Receives the slider's on-screen bounds each frame (for dragging).
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Some subtitle track (disc or external) is showing.
    pub subtitles_on: bool,
    /// A secondary audio track is mixed in.
    pub secondary_on: bool,
    /// The open media popover and the button it hangs from.
    pub media_menu: Option<(MediaAnchor, MediaMenuModel)>,
}

pub(super) fn controller(
    model: ControlsModel<'_>,
    opacity: f32,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let duration = model.playlist.map(|p| p.duration).filter(|d| !d.is_zero());
    let time_label: SharedString = match (model.time, duration) {
        (Some(t), Some(d)) => format!("{} / {}", format_time(t), format_time(d)).into(),
        (Some(t), None) => format_time(t).into(),
        _ => "".into(),
    };
    let mut menu = model.media_menu;
    let bar = duration.map(|d| {
        seek_bar(
            model.time.unwrap_or_default(),
            d,
            model.playlist,
            model.hover,
            model.preview,
            model.bar_width,
            cx,
        )
    });

    div()
        .id("controls")
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .flex_col()
        .gap_2()
        .px(px(PAD_X))
        .pt_8()
        .pb_3()
        .opacity(opacity)
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgba(0x00000000), 0.),
            linear_color_stop(rgba(0x000000d8), 0.6),
        ))
        .text_color(rgb(TEXT))
        // Clicks on the controller must not reach the disc's menu.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            view.controls.hovered = *hovered;
            if !*hovered {
                view.controls_activity(cx);
            }
        }))
        .child(
            div()
                .flex()
                .items_end()
                .gap_3()
                .child(div().flex_1().min_w(px(0.)).truncate().child(model.title))
                .child(
                    div()
                        .flex_none()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(time_label),
                ),
        )
        .children(bar)
        .child(
            // Three zones so the play button sits exactly in the middle:
            // stop on the left, transport in the centre, chapter on the right.
            div()
                .flex()
                .items_center()
                .child(
                    div().flex_1().flex().child(
                        icon_button("stop", "icons/stop.svg", 18.)
                            .on_click(cx.listener(|view, _, _, cx| view.stop_from_controls(cx))),
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(
                            icon_button("prev-chapter", "icons/skip-back.svg", 20.)
                                .on_click(cx.listener(|view, _, _, cx| view.previous_chapter(cx))),
                        )
                        .child(
                            skip_button("skip-back", "icons/rewind-10.svg")
                                .on_click(cx.listener(|view, _, _, cx| view.skip(-SKIP_SECS, cx))),
                        )
                        .child(play_button(
                            model.paused,
                            cx.listener(|view, _, _, cx| view.toggle_pause(cx)),
                        ))
                        .child(
                            skip_button("skip-forward", "icons/forward-10.svg")
                                .on_click(cx.listener(|view, _, _, cx| view.skip(SKIP_SECS, cx))),
                        )
                        .child(
                            icon_button("next-chapter", "icons/skip-forward.svg", 20.)
                                .on_click(cx.listener(|view, _, _, cx| view.next_chapter(cx))),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_end()
                        .items_center()
                        .gap_1()
                        .child(
                            icon_button(
                                "mute",
                                if model.muted || model.volume <= 0.0 {
                                    "icons/volume-mute.svg"
                                } else {
                                    "icons/volume.svg"
                                },
                                20.,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.toggle_mute(cx))),
                        )
                        .child(volume_slider(
                            if model.muted { 0.0 } else { model.volume },
                            model.volume_bounds.clone(),
                            cx,
                        ))
                        .child(div().w(px(4.)))
                        .child(
                            // Columns so the popover opens just above its button.
                            media_button(
                                MediaAnchor::Audio,
                                "icons/audio.svg",
                                model.secondary_on,
                                &mut menu,
                                cx,
                            ),
                        )
                        .child(media_button(
                            MediaAnchor::Subtitles,
                            "icons/subtitles.svg",
                            model.subtitles_on,
                            &mut menu,
                            cx,
                        ))
                        .when(model.pip, |d| {
                            d.child(icon_button("pip", "icons/pip.svg", 18.).on_click(
                                cx.listener(|view, _, window, cx| view.toggle_pip(window, cx)),
                            ))
                        })
                        .child(
                            icon_button(
                                "fullscreen",
                                if model.fullscreen {
                                    "icons/minimize.svg"
                                } else {
                                    "icons/maximize.svg"
                                },
                                18.,
                            )
                            .on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.toggle_fullscreen(window, cx)
                                }),
                            ),
                        ),
                ),
        )
}

/// Diameter of the play/pause button, and the width of its gradient ring.
const PLAY_SIZE: f32 = 56.0;
const RING: f32 = 3.0;
/// Play button colours: teal face.
const PLAY_FACE: u32 = 0x0f9b8e;
const PLAY_FACE_HOVER: u32 = TEAL;
// Ring: split-complementary to the teal face (hue ~174°): hues 24° and 324°,
// either side of its complement (354°), which the gradient passes through.
// Lighter than the face so the ring reads as a highlight.
const RING_FROM: u32 = 0xf68f4c; // hsl(24°, 90%, 63%)
const RING_TO: u32 = 0xec55b0; // hsl(324°, 80%, 63%)
/// One full turn of the ring's gradient.
const RING_PERIOD: Duration = Duration::from_secs(4);

/// The prominent centre play/pause button: a solid disc inside a ring whose
/// gradient slowly rotates.
fn play_button(
    paused: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let icon = if paused {
        "icons/play.svg"
    } else {
        "icons/pause.svg"
    };
    let ring = |angle: f32| {
        linear_gradient(
            angle,
            linear_color_stop(rgb(RING_FROM), 0.),
            linear_color_stop(rgb(RING_TO), 1.),
        )
    };
    div()
        .id("play-pause")
        .size(px(PLAY_SIZE + 2. * RING))
        .flex_none()
        .rounded_full()
        .p(px(RING))
        .cursor_pointer()
        .bg(ring(0.))
        .on_click(on_click)
        .child(
            div()
                .id("play-pause-face")
                .size_full()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(PLAY_FACE))
                .hover(|s| s.bg(rgb(PLAY_FACE_HOVER)))
                .child(
                    svg()
                        .path(icon)
                        .size(px(24.))
                        // The triangle's visual centre sits left of its box.
                        .when(paused, |s| s.ml(px(3.)))
                        .text_color(rgb(0xffffff)),
                ),
        )
        .with_animation(
            "play-ring",
            Animation::new(RING_PERIOD).repeat(),
            move |el, t| el.bg(ring(t * 360.)),
        )
}

/// Audio / Subtitles button, with the media popover above it when it was
/// opened from this button.
fn media_button(
    anchor: MediaAnchor,
    icon: &'static str,
    active: bool,
    menu: &mut Option<(MediaAnchor, MediaMenuModel)>,
    cx: &mut Context<PlayerView>,
) -> Div {
    let popover = menu
        .take_if(|(a, _)| *a == anchor)
        .map(|(_, model)| media_menu::popover(model, 36., cx));
    let (id, tab) = match anchor {
        MediaAnchor::Audio => ("audio-button", MediaTab::Audio),
        MediaAnchor::Subtitles => ("subtitles-button", MediaTab::Subtitles),
    };
    div().flex().flex_col().children(popover).child(
        icon_button_tinted(id, icon, 20., if active { PLAY_FACE_HOVER } else { TEXT })
            .on_click(cx.listener(move |view, _, _, cx| view.toggle_media_menu(anchor, tab, cx))),
    )
}

/// How far the skip buttons jump.
pub(super) const SKIP_SECS: i64 = 10;

/// A circular-arrow button with the skip distance written inside it.
fn skip_button(id: &'static str, icon: &'static str) -> Stateful<Div> {
    icon_button(id, icon, 26.).child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.))
            .font_weight(gpui::FontWeight::BOLD)
            .child(SKIP_SECS.to_string()),
    )
}

fn icon_button(id: &'static str, icon: &'static str, size: f32) -> Stateful<Div> {
    icon_button_tinted(id, icon, size, TEXT)
}

/// Icon button with a custom icon colour (e.g. teal when a feature is on).
fn icon_button_tinted(
    id: &'static str,
    icon: &'static str,
    size: f32,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .text_color(rgb(TEXT))
        .hover(|s| s.bg(rgba(0xffffff1a)))
        .child(svg().path(icon).size(px(size)).text_color(rgb(color)))
}

/// Track with progress, chapter ticks and a knob. Clicking seeks.
const VOLUME_W: f32 = 96.0;
const THUMB: f32 = 12.0;

/// Volume slider: gradient fill matching the play ring, white thumb that
/// gains a ring on hover. Press and drag anywhere on it.
fn volume_slider(
    level: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let level = level.clamp(0.0, 1.0);
    div()
        .id("volume")
        .group("volume")
        .relative()
        .w(px(VOLUME_W))
        .h(px(20.))
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.begin_volume_drag(ev.position, cx);
            }),
        )
        // Records where the slider is on screen, for mapping drags.
        .child(
            canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(4.))
                .rounded_full()
                .bg(rgba(0xffffff33)),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(8.))
                .h(px(4.))
                .w(gpui::relative(level))
                .rounded_full()
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(rgb(RING_FROM), 0.),
                    linear_color_stop(rgb(RING_TO), 1.),
                )),
        )
        .child(
            div()
                .absolute()
                .left(gpui::relative(level))
                .top(px(10. - THUMB / 2.))
                .ml(px(-THUMB / 2.))
                .size(px(THUMB))
                .rounded_full()
                .bg(rgb(0xffffff))
                .shadow_md()
                .group_hover("volume", |s| s.border_2().border_color(rgb(RING_TO))),
        )
}

/// Width of the hover bubble above the seek bar.
const BUBBLE_W: f32 = 128.0;
/// Preview thumbnail size in the bubble (16:9, as Blu-ray video is).
const THUMB_W: f32 = 192.0;
const THUMB_H: f32 = 108.0;

/// 1-based chapter containing `t`, given chapter start times.
pub(super) fn chapter_at(chapters: &[Duration], t: Duration) -> Option<usize> {
    let n = chapters.iter().take_while(|&&start| start <= t).count();
    (n > 0).then_some(n)
}

/// Bubble above the seek bar at the hovered point: a preview thumbnail (if
/// available), then the chapter and time there.
fn hover_bubble(
    fraction: f32,
    duration: Duration,
    playlist: Option<&PlaylistInfo>,
    preview: Option<Option<Arc<RenderImage>>>,
    bar_width: f32,
) -> impl IntoElement {
    let bubble_w = if preview.is_some() {
        THUMB_W + 8.0
    } else {
        BUBBLE_W
    };
    let t = duration.mul_f32(fraction);
    let chapter = playlist
        .filter(|p| p.chapters.len() > 1)
        .and_then(|p| chapter_at(&p.chapters, t));
    // Centred on the pointer, but kept within the bar.
    let left = (fraction * bar_width - bubble_w / 2.).clamp(0., (bar_width - bubble_w).max(0.));
    div()
        .absolute()
        .bottom(px(22.))
        .left(px(left))
        .w(px(bubble_w))
        .flex()
        .flex_col()
        .items_center()
        .pb_1()
        .when(preview.is_none(), |d| d.pt_1())
        .children(preview.map(|image| {
            // A dark frame holds the place while the thumbnail loads.
            div()
                .mt(px(4.))
                .mb_1()
                .w(px(THUMB_W))
                .h(px(THUMB_H))
                .rounded_sm()
                .overflow_hidden()
                .bg(rgb(0x000000))
                .children(image.map(|i| img(i).size_full()))
        }))
        .rounded_md()
        .bg(rgba(0x16161ae8))
        .border_1()
        .border_color(rgba(0xffffff26))
        .shadow_lg()
        .children(chapter.map(|c| div().text_sm().child(format!("Chapter {c}"))))
        .child(div().text_xs().text_color(rgb(MUTED)).child(format_time(t)))
}

fn seek_bar(
    time: Duration,
    duration: Duration,
    playlist: Option<&PlaylistInfo>,
    hover: Option<f32>,
    preview: Option<Option<Arc<RenderImage>>>,
    bar_width: f32,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let fraction = (time.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    let ticks: Vec<f32> = playlist
        .map(|p| {
            p.chapters
                .iter()
                .skip(1) // chapter 1 starts at 0
                .map(|c| (c.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0))
                .collect()
        })
        .unwrap_or_default();

    div()
        .id("seek-bar")
        .relative()
        .w_full()
        .h(px(16.))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, window: &mut Window, cx| {
                cx.stop_propagation();
                view.seek_from_bar(ev.position, duration, window, cx);
            }),
        )
        .on_mouse_move(cx.listener(|view, ev: &gpui::MouseMoveEvent, _, cx| {
            view.hover_seek_bar(ev.position, cx);
        }))
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            if !*hovered {
                view.clear_seek_hover(cx);
            }
        }))
        .children(hover.map(|f| hover_bubble(f, duration, playlist, preview, bar_width)))
        // Track.
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(6.))
                .h(px(4.))
                .rounded_full()
                .bg(rgba(0xffffff40)),
        )
        // Progress.
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(6.))
                .h(px(4.))
                .w(gpui::relative(fraction))
                .rounded_full()
                .bg(rgb(TEAL)),
        )
        .children(ticks.into_iter().map(|t| {
            div()
                .absolute()
                .left(gpui::relative(t))
                .top(px(5.))
                .w(px(2.))
                .h(px(6.))
                .bg(rgba(0xffffffb0))
        }))
        // Knob.
        .child(
            div()
                .absolute()
                .left(gpui::relative(fraction))
                .top(px(2.))
                .ml(px(-6.))
                .size(px(12.))
                .rounded_full()
                .bg(rgb(0xffffff)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_in_then_out() {
        let mut c = ControlsState::default();
        let t0 = Instant::now();
        assert_eq!(c.opacity_at(t0), 0.0);
        assert_eq!(c.hide_in(), None, "hidden: no timer");

        c.activity();
        assert!(c.opacity_at(Instant::now() + FADE_IN) >= 1.0);
        assert!(c.hide_in().unwrap() > Duration::from_secs(2));

        c.hovered = true;
        assert_eq!(
            c.hide_in(),
            Some(Duration::from_millis(500)),
            "stays up while hovered"
        );
        c.hovered = false;

        c.start_hiding();
        let later = Instant::now() + FADE_IN + FADE_OUT;
        assert_eq!(c.opacity_at(later), 0.0);
        c.settle(later);
        assert_eq!(c.opacity_at(later), 0.0);
        assert!(!c.animating(later));
    }

    #[test]
    fn chapter_lookup() {
        let starts = [0, 600, 1200].map(Duration::from_secs);
        assert_eq!(chapter_at(&starts, Duration::ZERO), Some(1));
        assert_eq!(chapter_at(&starts, Duration::from_secs(599)), Some(1));
        assert_eq!(chapter_at(&starts, Duration::from_secs(600)), Some(2));
        assert_eq!(chapter_at(&starts, Duration::from_secs(9999)), Some(3));
        assert_eq!(chapter_at(&[], Duration::ZERO), None);
    }

    #[test]
    fn small_jitter_is_not_movement() {
        let mut c = ControlsState::default();
        let p = |x: f32, y: f32| Point::new(px(x), px(y));
        assert!(c.pointer_moved(p(100., 100.)), "first sighting counts");
        assert!(!c.pointer_moved(p(102., 101.)));
        assert!(c.pointer_moved(p(110., 100.)));
    }
}
