//! Picture-in-picture: a small always-on-top player window.
//!
//! Wayland doesn't let an app keep its own window on top, or place it. The
//! mini-player is therefore a layer-shell surface (`zwlr_layer_shell_v1`,
//! offered by COSMIC, KDE, Sway, Hyprland and others, but not GNOME) in the
//! overlay layer of a chosen monitor, anchored to the top-left of its usable
//! area at a margin Bloom chooses.
//!
//! A layer surface can't be moved while open. While the user drags it, a
//! transparent overlay across that monitor shows an outline where it will
//! land; on release the mini-player reopens there. The spot and monitor are
//! saved and used next time.
//!
//! For a film it shows the picture; for music, a small card with the song
//! and the basic transport buttons.

use rust_i18n::t;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::{
    App, Bounds, Context, DisplayId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Render, Size, Task, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, canvas, div, point, prelude::*, px, size, svg,
};
use serde::{Deserialize, Serialize};

use super::PlayerView;
use super::controls::{MIN_HIDE_AFTER, MOVE_THRESHOLD};
use super::theme::colors;
use crate::config::project_dirs;

/// Mini-player size for a film (16:9).
pub(super) const WIDTH: f32 = 400.0;
pub(super) const HEIGHT: f32 = 225.0;
/// Mini-player size for music.
const MUSIC_WIDTH: f32 = 340.0;
const MUSIC_HEIGHT: f32 = 92.0;
const MUSIC_COVER: f32 = 68.0;
/// Gap from the screen edge for the first placement.
const EDGE: f32 = 24.0;
/// Pointer travel before a press on the video becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;

/// What the mini-player shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The film's picture.
    Video,
    /// The song playing, and play/pause, back, forward and stop.
    Music,
}

impl Kind {
    fn size(self) -> (f32, f32) {
        match self {
            Kind::Video => (WIDTH, HEIGHT),
            Kind::Music => (MUSIC_WIDTH, MUSIC_HEIGHT),
        }
    }
}

/// The song, for the music mini-player.
pub(super) struct PipSong {
    pub title: gpui::SharedString,
    pub artist: gpui::SharedString,
    pub cover: Option<std::path::PathBuf>,
    pub paused: bool,
}

/// Whether the mini-player can open here: Bloom is on Wayland and the
/// compositor offers layer shell.
pub(super) fn supported(cx: &App) -> bool {
    static LAYER_SHELL: OnceLock<bool> = OnceLock::new();
    cx.compositor_name() == "Wayland" && *LAYER_SHELL.get_or_init(has_layer_shell)
}

fn has_layer_shell() -> bool {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _queue)) = registry_queue_init::<Probe>(&conn) else {
        return false;
    };
    let found = globals
        .contents()
        .with_list(|list| list.iter().any(|g| g.interface == "zwlr_layer_shell_v1"));
    tracing::debug!(layer_shell = found, "picture-in-picture support");
    found
}

/// Where the mini-player sits: its top-left corner, in logical pixels from
/// the top-left of a monitor's usable area (inside panels).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Placement {
    pub x: f32,
    pub y: f32,
    /// Which monitor (gpui's stable display id), if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// That monitor's usable size, measured by the drag overlay. Keeps
    /// the mini-player on screen (the size gpui reports for a monitor can
    /// be off under fractional scaling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<(f32, f32)>,
}

/// A monitor to put the mini-player on, and Bloom's best guess at its size.
pub(super) struct Screen {
    pub id: Option<DisplayId>,
    pub uuid: Option<String>,
    pub size: Size<Pixels>,
}

impl Screen {
    /// The saved monitor if it's connected, else `fallback` (the main
    /// window's), else whatever the compositor picks.
    pub(super) fn choose(saved: Option<&str>, fallback: Option<DisplayId>, cx: &App) -> Self {
        let displays = cx.displays();
        let uuid = |d: &Rc<dyn gpui::PlatformDisplay>| d.uuid().ok().map(|u| u.to_string());
        let display = saved
            .and_then(|s| displays.iter().find(|d| uuid(d).as_deref() == Some(s)))
            .or_else(|| fallback.and_then(|id| displays.iter().find(|d| d.id() == id)));
        match display {
            Some(d) => Self {
                id: Some(d.id()),
                uuid: uuid(d),
                size: d.bounds().size,
            },
            None => Self {
                id: None,
                uuid: None,
                size: size(px(1920.), px(1080.)),
            },
        }
    }
}

impl Placement {
    fn path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("pip.toml"))
    }

    pub(super) fn load() -> Option<Self> {
        let text = std::fs::read_to_string(Self::path()?).ok()?;
        toml::from_str(&text).ok()
    }

    /// Where to open a `kind` mini-player on `screen`: the saved spot if it
    /// was on that monitor, else its bottom-right corner.
    pub(super) fn for_screen(saved: Option<Self>, screen: &Screen, kind: Kind) -> Self {
        let (w, h) = kind.size();
        let same = |p: &Self| p.display.is_some() && p.display == screen.uuid;
        let mut p = match saved.filter(same) {
            Some(p) => p,
            None => Self {
                x: f32::from(screen.size.width) - w - EDGE,
                y: f32::from(screen.size.height) - h - EDGE,
                display: screen.uuid.clone(),
                area: None,
            },
        };
        let area = p
            .area
            .map(|(w, h)| size(px(w), px(h)))
            .unwrap_or(screen.size);
        (p.x, p.y) = clamp(p.x, p.y, area, kind);
        p
    }

    pub(super) fn save(&self) {
        let Some(path) = Self::path() else { return };
        let result = toml::to_string(self)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, text).map_err(|e| e.to_string())
            });
        if let Err(e) = result {
            tracing::warn!(error = %e, "cannot save picture-in-picture position");
        }
    }
}

/// Keep a `kind` mini-player at (`x`, `y`) wholly inside `area`.
fn clamp(x: f32, y: f32, area: Size<Pixels>, kind: Kind) -> (f32, f32) {
    let (w, h) = kind.size();
    let max_x = (f32::from(area.width) - w).max(0.0);
    let max_y = (f32::from(area.height) - h).max(0.0);
    (x.clamp(0.0, max_x), y.clamp(0.0, max_y))
}

/// Open a `kind` mini-player at `placement` on `display` (asynchronously).
pub(super) fn open(
    player: WeakEntity<PlayerView>,
    kind: Kind,
    placement: Placement,
    display: Option<DisplayId>,
    screen_size: Size<Pixels>,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<MiniPlayer>>> {
    let (w, h) = kind.size();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(w), px(h)),
        ))),
        titlebar: None,
        focus: false,
        display_id: display,
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "bloom-pip".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT,
            // CSS order: top, right, bottom, left.
            margin: Some((px(placement.y), px(0.), px(0.), px(placement.x))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        app_id: Some(crate::APP_ID.into()),
        window_background: WindowBackgroundAppearance::Opaque,
        // Video needs every refresh, though this window is never focused.
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| {
        cx.new(|_| MiniPlayer {
            player,
            kind,
            placement,
            display,
            screen_size,
            press: None,
            dragging: None,
            hovered: false,
            idle: Idle::default(),
            target: None,
            area: Rc::new(Cell::new(None)),
        })
    })
}

pub(super) struct MiniPlayer {
    player: WeakEntity<PlayerView>,
    kind: Kind,
    placement: Placement,
    display: Option<DisplayId>,
    /// Size gpui reports for the monitor (until the overlay measures it).
    screen_size: Size<Pixels>,
    /// Where the left button went down on the video.
    press: Option<Point<Pixels>>,
    /// Pointer offset from `press` once it's a drag.
    dragging: Option<Point<Pixels>>,
    hovered: bool,
    /// Hides the buttons when the pointer rests (Settings → Interface →
    /// Auto-hide controls).
    idle: Idle,
    /// The drag overlay, once open.
    target: Option<Target>,
    /// The monitor's usable size, as the overlay measured it.
    area: Rc<Cell<Option<Size<Pixels>>>>,
}

/// Pointer activity over the mini-player.
#[derive(Default)]
struct Idle {
    /// Where the pointer last counted as moving (small nudges don't).
    anchor: Option<Point<Pixels>>,
    last_activity: Option<Instant>,
    /// The buttons have hidden for lack of movement.
    hidden: bool,
    /// The pointer is on a button (keeps them up).
    over_button: bool,
    /// Wakes up to hide the buttons.
    timer: Option<Task<()>>,
}

enum Target {
    /// Kept so the open request isn't cancelled.
    Opening {
        _task: Task<()>,
    },
    Open(WindowHandle<DragTarget>),
}

impl MiniPlayer {
    fn area(&self) -> Size<Pixels> {
        self.area.get().unwrap_or(self.screen_size)
    }

    /// Where the mini-player would land for the current drag.
    fn landing(&self, offset: Point<Pixels>) -> (f32, f32) {
        clamp(
            self.placement.x + f32::from(offset.x),
            self.placement.y + f32::from(offset.y),
            self.area(),
            self.kind,
        )
    }

    /// The pointer entered or left the mini-player.
    fn hover_changed(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.hovered = hovered;
        if hovered {
            self.activity(cx);
        } else {
            // Shown again next time the pointer comes in.
            self.idle = Idle::default();
        }
        cx.notify();
    }

    /// The pointer moved over the mini-player (not dragging it).
    fn pointer_moved_over(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let moved = self.idle.anchor.is_none_or(|a| {
            let (dx, dy) = (f32::from(pos.x - a.x), f32::from(pos.y - a.y));
            dx.hypot(dy) >= MOVE_THRESHOLD
        });
        if moved {
            self.idle.anchor = Some(pos);
            self.activity(cx);
        } else if self.idle.hidden {
            // A nudge too small to bring the buttons back keeps the pointer
            // hidden too.
            super::hide_pointer();
        }
    }

    /// Show the buttons and (re)start the countdown to hiding them.
    fn activity(&mut self, cx: &mut Context<Self>) {
        self.idle.last_activity = Some(Instant::now());
        if std::mem::take(&mut self.idle.hidden) {
            cx.notify();
        }
        if self.idle.timer.is_some() {
            return;
        }
        self.idle.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |view, cx| view.hide_in(cx)) else {
                    return;
                };
                match wait {
                    Some(d) if !d.is_zero() => cx.background_executor().timer(d).await,
                    Some(_) => {
                        let _ = this.update(cx, |view, cx| {
                            view.idle.hidden = true;
                            view.idle.timer = None;
                            super::hide_pointer();
                            cx.notify();
                        });
                        return;
                    }
                    None => {
                        let _ = this.update(cx, |view, _| view.idle.timer = None);
                        return;
                    }
                }
            }
        }));
    }

    /// Time until the buttons should hide (zero: now), or `None` if they
    /// shouldn't by themselves: "Auto-hide controls" is Never or In
    /// Fullscreen Only (the mini-player is never fullscreen), or the pointer
    /// isn't over it.
    fn hide_in(&self, cx: &App) -> Option<Duration> {
        if !self.hovered || self.idle.hidden {
            return None;
        }
        let after = self
            .player
            .upgrade()?
            .read(cx)
            .auto_hide_after(false)?
            .max(MIN_HIDE_AFTER);
        if self.idle.over_button || self.press.is_some() {
            return Some(Duration::from_millis(500));
        }
        let idle = self.idle.last_activity.map_or(after, |t| t.elapsed());
        Some(after.saturating_sub(idle))
    }

    fn pointer_moved(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(start) = self.press else { return };
        let offset = pos - start;
        let far = f32::from(offset.x).hypot(f32::from(offset.y)) >= DRAG_THRESHOLD;
        if self.dragging.is_none() && !far {
            return;
        }
        self.dragging = Some(offset);
        if self.target.is_none() {
            let (x, y) = self.landing(offset);
            self.open_target(x, y, cx);
        } else {
            self.pointer_moved_to_offset(offset, cx);
        }
        cx.notify();
    }

    /// Show the landing spot on a transparent overlay across the monitor.
    fn open_target(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let options = WindowOptions {
            // The compositor stretches it to the usable area (all anchors).
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                self.screen_size,
            ))),
            titlebar: None,
            focus: false,
            display_id: self.display,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "bloom-pip-target".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            app_id: Some(crate::APP_ID.into()),
            window_background: WindowBackgroundAppearance::Transparent,
            inactive_frame_interval: None,
            ..Default::default()
        };
        let area = self.area.clone();
        let pip = cx.entity().downgrade();
        let kind = self.kind;
        let opening = cx.open_window(options, move |_, cx| {
            cx.new(|_| DragTarget {
                at: point(px(x), px(y)),
                kind,
                area,
                pip,
            })
        });
        let task = cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |view, cx| match opened {
                // The drag may have ended while it opened.
                Ok(handle) if view.dragging.is_some() => {
                    view.target = Some(Target::Open(handle));
                    if let Some(offset) = view.dragging {
                        view.pointer_moved_to_offset(offset, cx);
                    }
                }
                Ok(handle) => close(handle, cx),
                Err(e) => {
                    tracing::debug!(error = %e, "no drag overlay");
                    view.target = None;
                }
            });
        });
        self.target = Some(Target::Opening { _task: task });
    }

    fn pointer_moved_to_offset(&mut self, offset: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = self.landing(offset);
        if let Some(Target::Open(handle)) = &self.target {
            let _ = handle.update(cx, |target, _, cx| {
                target.at = point(px(x), px(y));
                cx.notify();
            });
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        if let Some(Target::Open(handle)) = self.target.take() {
            close(handle, cx);
        }
        let Some(offset) = self.dragging.take() else {
            return;
        };
        cx.notify();
        let (x, y) = self.landing(offset);
        let area = self
            .area
            .get()
            .map(|a| (f32::from(a.width), f32::from(a.height)));
        let placement = Placement {
            x,
            y,
            display: self.placement.display.clone(),
            area: area.or(self.placement.area),
        };
        if (placement.x, placement.y) == (self.placement.x, self.placement.y) {
            return;
        }
        placement.save();
        // Reopen there: a layer surface can't move while it's open.
        let player = self.player.clone();
        let kind = self.kind;
        cx.defer(move |cx| {
            let _ = player.update(cx, |view, cx| view.move_pip(placement, kind, cx));
        });
    }
}

fn close<V: 'static>(handle: WindowHandle<V>, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    });
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind;
        let (picture, song, paused, current) = self
            .player
            .update(cx, |view, cx| {
                let picture = match kind {
                    Kind::Video => view.pip_picture(WIDTH, HEIGHT, window, cx),
                    Kind::Music => None,
                };
                (picture, view.pip_song(), view.is_paused(), view.pip_kind())
            })
            .unwrap_or((None, None, false, None));
        if current != Some(kind) {
            // What it was showing has stopped (or a film has started in
            // place of the music): back to Bloom.
            let player = self.player.clone();
            cx.defer(move |cx| {
                let _ = player.update(cx, |view, cx| view.exit_pip(cx));
            });
        }
        let this = cx.entity();

        div()
            .id("pip")
            .relative()
            .size_full()
            .overflow_hidden()
            .map(|d| match kind {
                Kind::Video => d.bg(colors().video).text_color(colors().on_video),
                Kind::Music => d
                    .bg(colors().surface)
                    .text_color(colors().text)
                    .border_1()
                    .border_color(colors().border),
            })
            .font_family(super::ui_font())
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                view.hover_changed(*hovered, cx);
            }))
            .on_mouse_move(cx.listener(|view, ev: &MouseMoveEvent, _, cx| {
                if view.press.is_none() {
                    view.pointer_moved_over(ev.position, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, ev: &gpui::MouseDownEvent, _, _| {
                    view.press = Some(ev.position);
                    view.dragging = None;
                }),
            )
            .children(picture)
            .children(song.map(|song| music_card(song, cx)))
            // While pressed, follow the pointer even outside the window (the
            // compositor keeps sending its motion to us until release).
            .when(self.press.is_some(), |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let on_move = this.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, _, _, cx| {
                                on_move.update(cx, |view, cx| view.pointer_moved(ev.position, cx));
                            });
                            let on_up = this.clone();
                            window.on_mouse_event(move |ev: &MouseUpEvent, _, _, cx| {
                                if ev.button == MouseButton::Left {
                                    on_up.update(cx, |view, cx| view.released(cx));
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .map(|d| match self.dragging {
                // The overlay shows where it's going; dim the original.
                Some(_) => d.child(div().absolute().inset_0().bg(colors().video_scrim)),
                None if kind == Kind::Video && self.hovered && !self.idle.hidden => {
                    d.child(hover_controls(paused, cx))
                }
                None => d,
            })
    }
}

/// Transparent overlay across the monitor during a drag, outlining where
/// the mini-player will land.
pub(super) struct DragTarget {
    /// Top-left of the outline, in the usable area.
    at: Point<Pixels>,
    kind: Kind,
    /// Receives the usable area's size (this window fills it).
    area: Rc<Cell<Option<Size<Pixels>>>>,
    pip: WeakEntity<MiniPlayer>,
}

impl Render for DragTarget {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let area = window.viewport_size();
        if area.width > px(0.) && area.height > px(0.) {
            self.area.set(Some(area));
        }
        let (x, y) = clamp(f32::from(self.at.x), f32::from(self.at.y), area, self.kind);
        let (w, h) = self.kind.size();
        let pip = self.pip.clone();
        div()
            .size_full()
            .relative()
            // If the drag ends here (or the release went missing), don't
            // leave a full-screen overlay catching clicks.
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                let _ = pip.update(cx, |view, cx| view.released(cx));
            })
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .rounded_lg()
                    .border_2()
                    .border_color(colors().highlight)
                    .bg(colors().highlight_tint)
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(super::ui_font())
                    .text_sm()
                    .text_color(colors().on_video)
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(colors().video_scrim)
                            .child(t!("pip.release_here")),
                    ),
            )
    }
}

/// Play/pause and "back to Bloom", over the video while the pointer's on it.
fn hover_controls(paused: bool, cx: &mut Context<MiniPlayer>) -> impl IntoElement {
    let button = |id: &'static str, icon: &'static str, size: f32| {
        div()
            .id(id)
            // Pointing at a button keeps them all up.
            .on_hover(cx.listener(|view, hovered: &bool, _, _| {
                view.idle.over_button = *hovered;
            }))
            .p_2()
            .rounded_full()
            .cursor_pointer()
            .bg(colors().video_button)
            .hover(|s| s.bg(colors().video_button_hover))
            // A press on a button isn't the start of a drag.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                svg()
                    .path(icon)
                    .size(px(size))
                    .text_color(colors().on_video),
            )
    };
    let back = button("pip-back", "icons/pip.svg", 16.).on_click(cx.listener(|view, _, _, cx| {
        let player = view.player.clone();
        cx.defer(move |cx| {
            let _ = player.update(cx, |view, cx| view.exit_pip(cx));
        });
    }));
    let play = button(
        "pip-play",
        if paused {
            "icons/play.svg"
        } else {
            "icons/pause.svg"
        },
        24.,
    )
    .on_click(cx.listener(|view, _, _, cx| {
        let _ = view.player.update(cx, |view, cx| view.toggle_pause_any(cx));
    }));
    div()
        .absolute()
        .inset_0()
        .bg(colors().video_shade)
        .child(div().absolute().top_2().right_2().child(back))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(play),
        )
}

/// The music mini-player: the cover, the song and artist, and back,
/// play/pause, forward and stop; "back to Bloom" in the corner.
fn music_card(song: PipSong, cx: &mut Context<MiniPlayer>) -> impl IntoElement + use<> {
    // Run `f` on the player (deferred: the player may be mid-update).
    fn on_player(
        f: fn(&mut PlayerView, &mut Context<PlayerView>),
        cx: &mut Context<MiniPlayer>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |view, _, _, cx| {
            let player = view.player.clone();
            cx.defer(move |cx| {
                let _ = player.update(cx, f);
            });
        })
    }
    let button = |id: &'static str, icon: &'static str, size: f32| {
        div()
            .id(id)
            .flex_none()
            .p_1p5()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(colors().hover))
            // A press on a button isn't the start of a drag.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(svg().path(icon).size(px(size)).text_color(colors().text))
    };
    let play = div()
        .id("pip-music-play")
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(colors().play)
        .hover(|s| s.bg(colors().play_hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_player(|view, cx| view.toggle_pause(cx), cx))
        .child(
            svg()
                .path(if song.paused {
                    "icons/play.svg"
                } else {
                    "icons/pause.svg"
                })
                .size(px(16.))
                .text_color(colors().play_icon),
        );
    let cover = div()
        .flex_none()
        .size(px(MUSIC_COVER))
        .rounded_md()
        .overflow_hidden()
        .bg(colors().control)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match song.cover {
            Some(path) => d.child(
                gpui::img(path)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover),
            ),
            None => d.child(
                svg()
                    .path("icons/music.svg")
                    .size(px(24.))
                    .text_color(colors().muted),
            ),
        });
    div()
        .absolute()
        .inset_0()
        .p_3()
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
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(div().text_sm().truncate().child(song.title))
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(colors().muted)
                                        .child(song.artist),
                                ),
                        )
                        .child(
                            button("pip-music-back", "icons/pip.svg", 12.)
                                .on_click(on_player(|view, cx| view.exit_pip(cx), cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            button("pip-music-previous", "icons/skip-back.svg", 16.)
                                .on_click(on_player(|view, cx| view.previous_chapter(cx), cx)),
                        )
                        .child(play)
                        .child(
                            button("pip-music-next", "icons/skip-forward.svg", 16.)
                                .on_click(on_player(|view, cx| view.next_chapter(cx), cx)),
                        )
                        .child(
                            button("pip-music-stop", "icons/stop.svg", 14.)
                                .on_click(on_player(|view, cx| view.stop_by_user(cx), cx)),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_screen() {
        let area = size(px(1920.), px(1080.));
        assert_eq!(clamp(150., 80., area, Kind::Video), (150., 80.));
        assert_eq!(clamp(5000., -500., area, Kind::Video), (1920. - WIDTH, 0.));
        assert_eq!(
            clamp(5000., 5000., area, Kind::Music),
            (1920. - MUSIC_WIDTH, 1080. - MUSIC_HEIGHT)
        );
    }

    #[test]
    fn saved_spot_only_on_its_monitor() {
        let screen = |uuid: &str| Screen {
            id: None,
            uuid: Some(uuid.into()),
            size: size(px(1920.), px(1080.)),
        };
        let saved = Placement {
            x: 3000.,
            y: 100.,
            display: Some("left".into()),
            area: Some((2560., 1400.)),
        };
        // Same monitor: kept, and clamped by the measured area.
        let p = Placement::for_screen(Some(saved.clone()), &screen("left"), Kind::Video);
        assert_eq!((p.x, p.y), (2560. - WIDTH, 100.));
        // Another monitor: its bottom-right corner instead.
        let p = Placement::for_screen(Some(saved), &screen("right"), Kind::Video);
        assert_eq!((p.x, p.y), (1920. - WIDTH - EDGE, 1080. - HEIGHT - EDGE));
        assert_eq!(p.display.as_deref(), Some("right"));
    }
}
