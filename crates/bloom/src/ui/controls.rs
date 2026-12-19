//! On-screen playback controller: slides up from the bottom edge on mouse
//! movement, back down after 3 s idle. One row: step back / play-pause / step forward, elapsed time,
//! seek bar, total (or remaining) time, then volume and media buttons.

use rust_i18n::t;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bloom_engine::PlaylistInfo;
use bloom_engine::disc::{Uo, UoMask};
use gpui::{
    Bounds, Context, Div, MouseButton, MouseDownEvent, Pixels, Point, RenderImage, SharedString,
    Stateful, Window, canvas, div, img, linear_color_stop, linear_gradient, prelude::*, px, svg,
};

use super::PlayerView;
use super::a11y::Accessible;
use super::image_cache::cached_img;
use super::media_menu::{self, MediaAnchor, MediaMenuModel, MediaTab};
use super::player::format_time;
use super::queue_panel::{self, QueueModel};
use super::theme::colors;

/// Shortest idle time before hiding: tells "the pointer stopped" apart
/// from the gaps between its movement events (a 0 s setting uses this).
pub(super) const MIN_HIDE_AFTER: Duration = Duration::from_millis(250);
/// Pointer travel (px) that counts as "the mouse moved".
pub(super) const MOVE_THRESHOLD: f32 = 6.0;
const SLIDE_IN: Duration = Duration::from_millis(200);
const SLIDE_OUT: Duration = Duration::from_millis(250);
/// Height of the controller: the distance it slides, and how far subtitles
/// are raised while it's up.
pub(super) const HEIGHT: f32 = 60.0;
/// Horizontal padding of the controller inside the video frame.
pub(super) const PAD_X: f32 = 16.0;

/// Visibility state machine for the controller.
#[derive(Debug, Default)]
pub(super) struct ControlsState {
    /// Set while shown (sliding up or fully visible).
    shown_at: Option<Instant>,
    /// Set while sliding out.
    hiding_at: Option<Instant>,
    last_activity: Option<Instant>,
    /// Pointer position at the last counted movement.
    anchor: Option<Point<Pixels>>,
    /// Pointer is over the controller (keeps it visible).
    pub(super) hovered: bool,
    /// A popover of the controller is open (keeps it visible).
    pub(super) pinned: bool,
    /// Show time remaining instead of the total duration.
    pub(super) remaining: bool,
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
            // Slide up from the current position when interrupting a slide-out.
            let start = self.visibility_at(now);
            self.shown_at = Some(now - SLIDE_IN.mul_f32(start));
            self.hiding_at = None;
        }
        self.last_activity = Some(now);
    }

    /// Time until the controller should start hiding after `hide_after`
    /// idle, or `None` if it's hidden or doesn't hide (`hide_after` `None`).
    pub(super) fn hide_in(&self, hide_after: Option<Duration>) -> Option<Duration> {
        self.shown_at?;
        if self.hiding_at.is_some() {
            return None;
        }
        let hide_after = hide_after?.max(MIN_HIDE_AFTER);
        if self.hovered || self.pinned {
            return Some(Duration::from_millis(500)); // recheck later
        }
        let idle = self.last_activity.map_or(hide_after, |t| t.elapsed());
        Some(hide_after.saturating_sub(idle))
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

    /// Fully hidden (not showing or sliding).
    pub(super) fn hidden(&self) -> bool {
        self.shown_at.is_none()
    }

    /// How far the controller is shown, linearly: 0 = hidden (off screen),
    /// 1 = fully up. See [`ease`] for the slide's position.
    pub(super) fn visibility_at(&self, now: Instant) -> f32 {
        let Some(shown) = self.shown_at else {
            return 0.0;
        };
        if super::motion::reduced() {
            // No sliding: up, or (once hiding starts) gone.
            return if self.hiding_at.is_some() { 0.0 } else { 1.0 };
        }
        let rise =
            (now.saturating_duration_since(shown).as_secs_f32() / SLIDE_IN.as_secs_f32()).min(1.0);
        match self.hiding_at {
            Some(h) => {
                let out = now.saturating_duration_since(h).as_secs_f32() / SLIDE_OUT.as_secs_f32();
                (rise * (1.0 - out)).max(0.0)
            }
            None => rise,
        }
    }

    /// `true` while a slide is running (needs repaints).
    pub(super) fn animating(&self, now: Instant) -> bool {
        if super::motion::reduced() {
            return false;
        }
        match (self.shown_at, self.hiding_at) {
            (Some(_), Some(_)) => true,
            (Some(s), None) => now.saturating_duration_since(s) < SLIDE_IN,
            _ => false,
        }
    }

    /// Finish a completed slide-out.
    pub(super) fn settle(&mut self, now: Instant) {
        if self.hiding_at.is_some() && self.visibility_at(now) <= 0.0 {
            self.hide_now();
        }
    }
}

/// Ease-out cubic: maps [`ControlsState::visibility_at`] to how far up the
/// controller has slid.
pub(super) fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The song playing, shown at the controller's left (music only).
pub(super) struct NowPlaying {
    pub title: SharedString,
    pub artist: SharedString,
    pub cover: Option<std::path::PathBuf>,
    /// Its album's in the library (so the cover and artist link to it).
    pub in_library: bool,
}

/// What the controller displays.
pub(super) struct ControlsModel<'a> {
    /// What the disc forbids right now: those controls are greyed out.
    pub blocked: UoMask,
    pub paused: bool,
    /// Presented playlist time.
    pub time: Option<Duration>,
    pub playlist: Option<&'a PlaylistInfo>,
    /// Length, when there's no playlist (music).
    pub duration: Option<Duration>,
    /// A song's shape, drawn on the seek bar.
    pub waveform: Option<Arc<[f32]>>,
    /// Music: what's playing. The disc's audio and subtitle buttons make
    /// way for it.
    pub now_playing: Option<NowPlaying>,
    /// Show time remaining instead of the total duration.
    pub remaining: bool,
    /// Pointer position over the seek bar (0..=1), if hovering it.
    pub hover: Option<f32>,
    /// Preview thumbnails: `None` if unavailable, else the image for the
    /// hovered point (`None` while it loads).
    pub preview: Option<Option<Arc<RenderImage>>>,
    /// Seek bar width in pixels (for placing the hover bubble).
    pub bar_width: f32,
    /// Receives the seek bar's on-screen bounds each frame (for clicks).
    pub seek_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Volume slider position 0..=1, and mute.
    pub volume: f32,
    pub muted: bool,
    /// The volume slider is being dragged (keeps its % bubble up).
    pub volume_dragging: bool,
    /// Receives the slider's on-screen bounds each frame (for dragging).
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Some subtitle track (disc or external) is showing.
    pub subtitles_on: bool,
    /// A secondary audio track is mixed in.
    pub secondary_on: bool,
    /// Playback isn't as usual: another speed, backwards, or a sleep timer.
    pub playback_on: bool,
    /// The open media popover and the button it hangs from.
    pub media_menu: Option<(MediaAnchor, MediaMenuModel)>,
    /// How many songs or videos are queued after this one.
    pub queued: usize,
    /// The queue panel, when open.
    pub queue: Option<QueueModel>,
    /// Video: the small floating controls rather than the full bar.
    pub compact: bool,
}

/// Height of every control in the bar (buttons, seek bar).
const ROW_H: f32 = 36.0;

/// The controller: one row of transport, time + seek bar, and media
/// buttons.
pub(super) fn controller(
    model: ControlsModel<'_>,
    visibility: f32,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let duration = model
        .playlist
        .map(|p| p.duration)
        .or(model.duration)
        .filter(|d| !d.is_zero());
    let time = model.time.unwrap_or_default();
    // Songs: m:ss unless they run past an hour.
    let short = model.now_playing.is_some() && duration.is_none_or(|d| d.as_secs() < 3600);
    let clock = |d: Duration| {
        if short {
            format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
        } else {
            format_time(d)
        }
    };
    let elapsed: SharedString = model.time.map(clock).unwrap_or_default().into();
    let total: SharedString = match duration {
        Some(d) if model.remaining => format!("-{}", clock(d.saturating_sub(time))).into(),
        Some(d) => clock(d).into(),
        None => "".into(),
    };
    let music = model.now_playing.is_some();
    // Music keeps its docked bar.
    let compact = model.compact && !music;
    let now_playing = model.now_playing.map(|song| now_playing(song, cx));
    let track = match model.waveform {
        Some(levels) => SeekTrack::Waveform(levels),
        None => SeekTrack::for_playlist(model.playlist, duration),
    };
    let mut menu = model.media_menu;
    let blocked = model.blocked;
    let pause_uo = if model.paused {
        Uo::PauseOff
    } else {
        Uo::PauseOn
    };

    let transport = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .child(
            icon_button("step-back", "icons/skip-back.svg", 20.)
                .button(t!("playback.previous_chapter"))
                .map(|d| greyed(d, blocked.blocks(Uo::SkipToPrevPoint)))
                .when(!blocked.blocks(Uo::SkipToPrevPoint), |d| {
                    d.on_click(cx.listener(|view, _, _, cx| view.previous_chapter(cx)))
                }),
        )
        .child(play_button(
            model.paused,
            !blocked.blocks(pause_uo),
            cx.listener(|view, _, _, cx| view.toggle_pause(cx)),
        ))
        .child(
            icon_button("step-forward", "icons/skip-forward.svg", 20.)
                .button(t!("playback.next_chapter"))
                .map(|d| greyed(d, blocked.blocks(Uo::SkipToNextPoint)))
                .when(!blocked.blocks(Uo::SkipToNextPoint), |d| {
                    d.on_click(cx.listener(|view, _, _, cx| view.next_chapter(cx)))
                }),
        )
        // Stop (and empty the queue: songs, or the videos to follow).
        .when(!compact, |d| {
            d.child(
                icon_button("stop", "icons/stop.svg", 18.)
                    .button(t!("playback.stop"))
                    .tooltip(super::overlay::tooltip(t!("playback.stop")))
                    .on_click(cx.listener(|view, _, _, cx| view.stop_by_user(cx))),
            )
        });

    let timeline = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap_3()
        .child(time_label(elapsed).justify_end())
        .child(
            seek_bar(
                time,
                duration,
                track,
                model.playlist,
                model.hover,
                model.preview,
                model.bar_width,
                model.seek_bounds,
                cx,
            )
            .when(blocked.blocks(Uo::TimeSearch), |d| {
                d.opacity(DISABLED_OPACITY).cursor_default()
            }),
        )
        .child(
            time_label(total.clone())
                .id("time-total")
                .button(if model.remaining {
                    t!("a11y.show_total_time", time = total)
                } else {
                    t!("a11y.show_time_left", time = total)
                })
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(colors().overlay_hover))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.controls.remaining = !view.controls.remaining;
                    cx.notify();
                })),
        );

    if compact {
        return compact_controller(
            transport,
            timeline,
            &mut menu,
            model.playback_on,
            visibility,
            cx,
        );
    }

    let media = div()
        .flex_none()
        .flex()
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
            .toggle_button(t!("a11y.mute"), model.muted)
            .on_click(cx.listener(|view, _, _, cx| view.toggle_mute(cx))),
        )
        .child(volume_slider(
            if model.muted { 0.0 } else { model.volume },
            model.volume_dragging,
            model.volume_bounds,
            cx,
        ))
        .child(div().w(px(4.)))
        // Columns so the popover opens just above its button.
        .when(!music, |d| {
            d.child(media_button(
                MediaAnchor::Audio,
                "icons/audio.svg",
                model.secondary_on,
                &mut menu,
                cx,
            ))
            .child(media_button(
                MediaAnchor::Subtitles,
                "icons/subtitles.svg",
                model.subtitles_on,
                &mut menu,
                cx,
            ))
            .child(media_button(
                MediaAnchor::Playback,
                "icons/settings.svg",
                model.playback_on,
                &mut menu,
                cx,
            ))
        })
        .child(queue_button(model.queued, model.queue, cx))
        .when(!music, |d| d.child(compact_toggle(true, cx)));

    div()
        .id("controls")
        .region(t!("a11y.playback_controls"))
        .absolute()
        .left_0()
        .right_0()
        // Slides up from just below the window's bottom edge.
        .bottom(px(-HEIGHT * (1.0 - ease(visibility))))
        .h(px(HEIGHT))
        .flex()
        .items_center()
        .gap_4()
        .px(px(PAD_X))
        // Same as the header and the sidebar rail.
        .bg(colors().header)
        .text_color(colors().overlay_text)
        // Clicks on the controller must not reach the disc's menu.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            view.controls.hovered = *hovered;
            if !*hovered {
                view.controls_activity(cx);
            }
        }))
        .children(now_playing)
        .child(transport)
        .child(timeline)
        .child(media)
}

/// Height of the compact controls, and their gap from the window's
/// bottom edge.
const PILL_H: f32 = 48.0;
const PILL_MARGIN: f32 = 12.0;
/// Width of the compact controls, at most and at least (they take most of
/// a narrow window).
const PILL_MAX_W: f32 = 680.0;
const PILL_MIN_W: f32 = 360.0;

/// The compact controls: transport, times and seek bar in a small bar
/// floating over the picture's lower centre. The disc's audio, subtitle
/// and playback choices are behind "More", in the usual popover.
fn compact_controller(
    transport: Div,
    timeline: Div,
    menu: &mut Option<(MediaAnchor, MediaMenuModel)>,
    playback_on: bool,
    visibility: f32,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let pill = div()
        .id("controls-pill")
        .w(gpui::relative(0.7))
        .max_w(px(PILL_MAX_W))
        .min_w(px(PILL_MIN_W))
        .h(px(PILL_H))
        .flex()
        .items_center()
        .gap_2()
        .pl_2()
        .pr_1()
        .rounded_full()
        .bg(colors().header)
        .shadow_lg()
        .text_color(colors().overlay_text)
        // Clicks on the controller must not reach the disc's menu.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
            view.controls.hovered = *hovered;
            if !*hovered {
                view.controls_activity(cx);
            }
        }))
        .child(transport)
        .child(timeline)
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .child(media_button(
                    MediaAnchor::Playback,
                    "icons/more.svg",
                    playback_on,
                    menu,
                    cx,
                ))
                .child(compact_toggle(false, cx)),
        );
    // Only the bar itself takes the pointer: the strip it sits in lets
    // clicks through to the picture (and the disc's menus).
    div()
        .id("controls")
        .region(t!("a11y.playback_controls"))
        .absolute()
        .left_0()
        .right_0()
        // Slides up from just below the window's bottom edge.
        .bottom(px(
            PILL_MARGIN - (PILL_H + PILL_MARGIN) * (1.0 - ease(visibility))
        ))
        .h(px(PILL_H))
        .flex()
        .justify_center()
        .child(pill)
}

/// Switch between the full and compact controls (`to_compact`: from the
/// full bar).
fn compact_toggle(to_compact: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let (id, icon, tip) = if to_compact {
        (
            "compact-controls",
            "icons/chevron-down.svg",
            t!("controls.compact"),
        )
    } else {
        ("full-controls", "icons/chevron-up.svg", t!("controls.full"))
    };
    icon_button(id, icon, 18.)
        .button(tip.clone())
        .tooltip(super::overlay::tooltip(SharedString::from(tip)))
        .on_click(cx.listener(|view, _, _, cx| view.toggle_compact_controls(cx)))
}

/// Width of the song's details at the controller's left.
const NOW_PLAYING_W: f32 = 240.0;
const NOW_PLAYING_ART: f32 = 40.0;

/// The song's cover, title and artist.
/// Clicking the cover goes to its album (on the artist's page), and the
/// artist's name to their page.
fn now_playing(song: NowPlaying, cx: &mut Context<PlayerView>) -> impl IntoElement + use<> {
    let linked = song.in_library;
    let cover = div()
        .id("now-playing-cover")
        .flex_none()
        .size(px(NOW_PLAYING_ART))
        .rounded_sm()
        .overflow_hidden()
        .bg(colors().surface)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match song.cover {
            Some(path) => d.child(
                cached_img(path)
                    .size_full()
                    .rounded_sm()
                    .object_fit(gpui::ObjectFit::Cover),
            ),
            None => d.child(
                svg()
                    .path("icons/music.svg")
                    .size(px(18.))
                    .text_color(colors().overlay_muted),
            ),
        })
        .when(linked, |d| {
            d.cursor_pointer()
                .hover(|s| s.opacity(0.8))
                .tooltip(super::overlay::tooltip(SharedString::from(t!(
                    "controls.go_to_album"
                ))))
                .on_click(cx.listener(|view, _, _, cx| view.show_song_page(true, cx)))
        });
    let artist = div()
        .id("now-playing-artist")
        .min_w(px(0.))
        .text_xs()
        .truncate()
        .text_color(colors().overlay_muted)
        .child(song.artist)
        .when(linked, |d| {
            d.cursor_pointer()
                .hover(|s| s.text_color(colors().overlay_text))
                .tooltip(super::overlay::tooltip(SharedString::from(t!(
                    "controls.go_to_artist"
                ))))
                .on_click(cx.listener(|view, _, _, cx| view.show_song_page(false, cx)))
        });
    div()
        .flex_none()
        .w(px(NOW_PLAYING_W))
        .flex()
        .items_center()
        .gap_3()
        .child(cover)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().text_sm().truncate().child(song.title))
                .child(div().flex().min_w(px(0.)).child(artist)),
        )
}

/// Width of the time labels either side of the seek bar (fits `-1:23:45`).
const TIME_W: f32 = 64.0;

fn time_label(text: SharedString) -> Div {
    div()
        .flex_none()
        .w(px(TIME_W))
        .h(px(ROW_H))
        .flex()
        .items_center()
        .text_sm()
        .text_color(colors().overlay_muted)
        .child(text)
}

/// Width of the play/pause button.
const PLAY_W: f32 = 52.0;

/// The play/pause button: a filled teal rectangle, row height.
/// How strongly a control the disc forbids right now shows.
const DISABLED_OPACITY: f32 = 0.35;

/// `button` faded and inert when `disabled` (the disc forbids it here).
fn greyed(button: Stateful<Div>, disabled: bool) -> Stateful<Div> {
    if disabled {
        button.opacity(DISABLED_OPACITY).cursor_default()
    } else {
        button
    }
}

fn play_button(
    paused: bool,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let icon = if paused {
        "icons/play.svg"
    } else {
        "icons/pause.svg"
    };
    div()
        .id("play-pause")
        .button(if paused {
            t!("playback.play")
        } else {
            t!("playback.pause")
        })
        .w(px(PLAY_W))
        .h(px(ROW_H))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(colors().play)
        .map(|d| {
            if enabled {
                d.cursor_pointer()
                    .hover(|s| s.bg(colors().play_hover))
                    .on_click(on_click)
            } else {
                d.opacity(DISABLED_OPACITY)
            }
        })
        .child(
            svg()
                .path(icon)
                .size(px(20.))
                // The triangle's visual centre sits left of its box.
                .when(paused, |s| s.ml(px(2.)))
                .text_color(colors().play_icon),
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
        .map(|(_, model)| media_menu::popover(model, ROW_H, cx));
    let (id, tab, label) = match anchor {
        MediaAnchor::Playback => ("playback-button", MediaTab::Playback, t!("media.playback")),
        MediaAnchor::Audio => ("audio-button", MediaTab::Audio, t!("media.audio")),
        MediaAnchor::Subtitles => (
            "subtitles-button",
            MediaTab::Subtitles,
            t!("media.subtitles"),
        ),
    };
    let open = popover.is_some();
    div().flex().flex_col().children(popover).child(
        icon_button_tinted(
            id,
            icon,
            20.,
            if active {
                colors().highlight
            } else {
                colors().overlay_text
            },
        )
        .button(label)
        .aria_expanded(open)
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_media_menu(anchor, tab, cx))),
    )
}

/// The queue button (teal while something's queued), with its panel above
/// it when open.
fn queue_button(queued: usize, open: Option<QueueModel>, cx: &mut Context<PlayerView>) -> Div {
    let panel = open.map(|model| queue_panel::popover(model, ROW_H, cx));
    let expanded = panel.is_some();
    div().flex().flex_col().children(panel).child(
        icon_button_tinted(
            "queue",
            "icons/queue.svg",
            20.,
            if queued > 0 {
                colors().highlight
            } else {
                colors().overlay_text
            },
        )
        .button(t!("queue.button"))
        .aria_expanded(expanded)
        .tooltip(super::overlay::tooltip(t!("queue.button")))
        .on_click(cx.listener(|view, _, _, cx| view.toggle_queue(cx))),
    )
}

fn icon_button(id: &'static str, icon: &'static str, size: f32) -> Stateful<Div> {
    icon_button_tinted(id, icon, size, colors().overlay_text)
}

/// Icon button with a custom icon colour (e.g. teal when a feature is on).
fn icon_button_tinted(
    id: &'static str,
    icon: &'static str,
    size: f32,
    color: gpui::Rgba,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(ROW_H))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().overlay_hover))
        .child(svg().path(icon).size(px(size)).text_color(color))
}

const VOLUME_W: f32 = 96.0;
const THUMB: f32 = 12.0;
/// Width of the percentage bubble above the volume thumb.
const VOLUME_BUBBLE_W: f32 = 44.0;

/// Volume slider: gradient fill, white thumb that gains a ring on hover,
/// with the percentage in a bubble above it while hovered or dragged.
/// Press and drag anywhere on it.
fn volume_slider(
    level: f32,
    dragging: bool,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let level = level.clamp(0.0, 1.0);
    let percent = (level * 100.0).round();
    let nudge = |delta: f32, cx: &mut Context<PlayerView>| {
        let player = cx.entity().downgrade();
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut gpui::App| {
            let _ = player.update(cx, |view, cx| view.nudge_volume(delta, cx));
        }
    };
    div()
        .id("volume")
        .slider(
            t!("a11y.volume"),
            f64::from(percent),
            (0.0, 100.0),
            format!("{percent}%"),
        )
        .on_a11y_action(gpui::AccessibleAction::Increment, nudge(0.05, cx))
        .on_a11y_action(gpui::AccessibleAction::Decrement, nudge(-0.05, cx))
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
                .bg(colors().volume_track),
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
                    linear_color_stop(colors().volume_from, 0.),
                    linear_color_stop(colors().volume_to, 1.),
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
                .bg(colors().knob)
                .shadow_md()
                .group_hover("volume", |s| s.border_2().border_color(colors().volume_to)),
        )
        .child(
            div()
                .absolute()
                .bottom(px(20. + 6.))
                .left(gpui::relative(level))
                .ml(px(-VOLUME_BUBBLE_W / 2.))
                .w(px(VOLUME_BUBBLE_W))
                .py(px(2.))
                .flex()
                .justify_center()
                .rounded_md()
                .bg(colors().popover)
                .border_1()
                .border_color(colors().popover_border)
                .shadow_lg()
                .text_xs()
                .child(format!("{}%", (level * 100.).round() as u32))
                .when(!dragging, |d| {
                    d.invisible().group_hover("volume", |s| s.visible())
                }),
        )
}

/// What the seek bar draws behind the playhead, by kind of media.
pub(super) enum SeekTrack {
    /// A plain progress bar.
    Plain,
    /// Blu-ray: one segment per chapter; holds each chapter boundary after
    /// the first as a fraction (0..=1) of the duration.
    Chapters(Vec<f32>),
    /// Audio: level (0..=1) per equal slice of the duration.
    Waveform(Arc<[f32]>),
}

impl SeekTrack {
    fn for_playlist(playlist: Option<&PlaylistInfo>, duration: Option<Duration>) -> Self {
        let (Some(p), Some(d)) = (playlist, duration) else {
            return Self::Plain;
        };
        if p.chapters.len() < 2 {
            return Self::Plain;
        }
        Self::Chapters(
            p.chapters
                .iter()
                .skip(1) // chapter 1 starts at 0
                .map(|c| (c.as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0))
                .collect(),
        )
    }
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
        .bottom(px(ROW_H + 8.))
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
                .bg(colors().video)
                .children(image.map(|i| img(i).size_full()))
        }))
        .rounded_md()
        .bg(colors().popover)
        .border_1()
        .border_color(colors().popover_border)
        .shadow_lg()
        .children(chapter.map(|c| div().text_sm().child(t!("controls.chapter", chapter = c))))
        .child(
            div()
                .text_xs()
                .text_color(colors().overlay_muted)
                .child(format_time(t)),
        )
}

/// Room per waveform bar (bar and gap), and the share of it the bar takes.
const WAVE_PITCH: f32 = 4.0;
const WAVE_BAR: f32 = 0.6;
/// Quietest bar height, and the share of the bar's height the loudest
/// fills.
const WAVE_MIN_H: f32 = 2.0;
const WAVE_FILL: f32 = 0.7;

/// A song's waveform across the seek bar: one bar per [`WAVE_PITCH`]
/// pixels (`levels` merged to fit), centred, teal up to `played`.
fn waveform_bars(levels: &[f32], played: f32, bar_width: f32) -> impl IntoElement + use<> {
    let bars = wave_levels(levels, (bar_width / WAVE_PITCH) as usize);
    let n = bars.len().max(1) as f32;
    let max_h = ROW_H * WAVE_FILL;
    div()
        .absolute()
        .inset_0()
        .children(bars.into_iter().enumerate().map(move |(i, level)| {
            let start = i as f32 / n;
            let h = (level * max_h).max(WAVE_MIN_H);
            // How much of this bar the playhead has passed: the one it's
            // on fills gradually.
            let filled = ((played - start) / (WAVE_BAR / n)).clamp(0.0, 1.0);
            div()
                .absolute()
                .left(gpui::relative(start))
                .w(gpui::relative(WAVE_BAR / n))
                .top(px((ROW_H - h) / 2.))
                .h(px(h))
                .rounded_full()
                .overflow_hidden()
                .bg(if filled >= 1.0 {
                    colors().waveform_played
                } else {
                    colors().waveform
                })
                .when(filled > 0.0 && filled < 1.0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(gpui::relative(filled))
                            // Clipping is square: round it too.
                            .rounded_full()
                            .bg(colors().waveform_played),
                    )
                })
        }))
}

/// `levels` merged into at most `bars` (the loudest of each run).
pub(super) fn wave_levels(levels: &[f32], bars: usize) -> Vec<f32> {
    let bars = bars.clamp(1, levels.len().max(1));
    if levels.is_empty() {
        return Vec::new();
    }
    (0..bars)
        .map(|i| {
            levels[i * levels.len() / bars
                ..((i + 1) * levels.len() / bars).max(i * levels.len() / bars + 1)]
                .iter()
                .copied()
                .fold(0.0, f32::max)
        })
        .collect()
}

/// Width of the gaps between chapter segments.
const SEGMENT_GAP: f32 = 2.0;

/// Seek bar: a row-height block filled up to the playhead, drawn over its
/// [`SeekTrack`]. Clicking seeks; hovering shows a bubble. Inert (empty)
/// when there's no duration.
#[allow(clippy::too_many_arguments)]
fn seek_bar(
    time: Duration,
    duration: Option<Duration>,
    track: SeekTrack,
    playlist: Option<&PlaylistInfo>,
    hover: Option<f32>,
    preview: Option<Option<Arc<RenderImage>>>,
    bar_width: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let fraction = duration.map_or(0.0, |d| {
        (time.as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0)
    });
    // A song's waveform: bars, teal up to the playhead.
    let waveform = match &track {
        SeekTrack::Waveform(levels) => Some(waveform_bars(levels, fraction, bar_width)),
        _ => None,
    };
    let has_waveform = waveform.is_some();
    // Segment edges (0..=1): one segment per chapter, separated by gaps
    // that show the overlay behind.
    let mut edges = vec![0.0];
    match track {
        SeekTrack::Chapters(starts) => edges.extend(starts),
        SeekTrack::Waveform(_) | SeekTrack::Plain => {}
    }
    edges.push(1.0);
    let last = edges.len() - 2;
    let segments = edges.windows(2).enumerate().map(move |(i, w)| {
        let (start, end) = (w[0], w[1]);
        let width = end - start;
        // Share of this segment that has been played.
        let played = if width > 0.0 {
            ((fraction - start) / width).clamp(0.0, 1.0)
        } else {
            0.0
        };
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(gpui::relative(start))
            .w(gpui::relative(width))
            .when(i > 0, |d| d.pl(px(SEGMENT_GAP / 2.)))
            .when(i < last, |d| d.pr(px(SEGMENT_GAP / 2.)))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .bg(colors().seek_track)
                    // Under a waveform, its bars show progress.
                    .when(!has_waveform, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(gpui::relative(played))
                                .bg(colors().seek_fill),
                        )
                    }),
            )
    });

    let skip = |secs: i64, cx: &mut Context<PlayerView>| {
        let player = cx.entity().downgrade();
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut gpui::App| {
            let _ = player.update(cx, |view, cx| view.skip(secs, cx));
        }
    };
    let spoken_time = match duration {
        Some(d) => t!(
            "a11y.time_of",
            time = format_time(time),
            total = format_time(d)
        ),
        None => format_time(time).into(),
    };
    let bar = div()
        .id("seek-bar")
        .slider(
            t!("a11y.seek"),
            time.as_secs_f64(),
            (0.0, duration.map_or(0.0, |d| d.as_secs_f64())),
            spoken_time,
        )
        .on_a11y_action(gpui::AccessibleAction::Increment, skip(10, cx))
        .on_a11y_action(gpui::AccessibleAction::Decrement, skip(-10, cx))
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h(px(ROW_H))
        // Records where the bar is on screen, for mapping clicks.
        .child(
            canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_md()
                .overflow_hidden()
                .children(segments)
                .children(waveform)
                // Hover position.
                .children(hover.map(|f| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(gpui::relative(f))
                        .w(px(1.))
                        .bg(colors().seek_hover_line)
                }))
                // Playhead.
                .when(duration.is_some(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(gpui::relative(fraction))
                            .ml(px(-1.))
                            .w(px(2.))
                            .bg(colors().playhead),
                    )
                }),
        );
    let Some(duration) = duration else {
        return bar;
    };
    bar.cursor_pointer()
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_in_then_out() {
        let mut c = ControlsState::default();
        let t0 = Instant::now();
        assert_eq!(c.visibility_at(t0), 0.0);
        let after = Some(Duration::from_secs(3));
        assert_eq!(c.hide_in(after), None, "hidden: no timer");

        c.activity();
        assert!(c.visibility_at(Instant::now() + SLIDE_IN) >= 1.0);
        assert!(c.hide_in(after).unwrap() > Duration::from_secs(2));
        assert_eq!(c.hide_in(None), None, "auto-hide off: no timer");
        assert!(
            c.hide_in(Some(Duration::ZERO)).unwrap() > Duration::from_millis(200),
            "0 s still waits for the pointer to stop"
        );

        c.hovered = true;
        assert_eq!(
            c.hide_in(after),
            Some(Duration::from_millis(500)),
            "stays up while hovered"
        );
        c.hovered = false;

        c.start_hiding();
        let later = Instant::now() + SLIDE_IN + SLIDE_OUT;
        assert_eq!(c.visibility_at(later), 0.0);
        c.settle(later);
        assert_eq!(c.visibility_at(later), 0.0);
        assert!(!c.animating(later));
    }

    #[test]
    fn waveform_fits_the_bar() {
        let levels = [0.1, 0.9, 0.2, 0.4, 1.0, 0.0];
        assert_eq!(
            wave_levels(&levels, 3),
            [0.9, 0.4, 1.0],
            "loudest of each pair"
        );
        assert_eq!(
            wave_levels(&levels, 100),
            levels,
            "never more bars than levels"
        );
        assert_eq!(wave_levels(&levels, 0), [1.0], "at least one");
        assert!(wave_levels(&[], 10).is_empty());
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
