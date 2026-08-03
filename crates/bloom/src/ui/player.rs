//! Main player window: disc picker, video surface, menu overlays, status bar.

use std::path::PathBuf;
use std::sync::Arc;

use bloom_disc::overlay::{OverlayUpdate, Plane, PlaneImage};
use bloom_disc::{DiscInfo, Event, Key};
use bloom_engine::{Command, Engine, EngineConfig, EngineEvent, NullSink, StartMode};
use gpui::{
    Context, FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent, PathPromptOptions, Pixels,
    RenderImage, SharedString, Task, Window, div, img, prelude::*, px, rgb,
};
use image::{Frame, RgbaImage};

use super::*;
use crate::config::Config;

/// Blu-ray graphics planes are always addressed in 1920x1080 coordinates.
const FRAME_W: f32 = 1920.0;
const FRAME_H: f32 = 1080.0;
const HEADER_H: f32 = 36.0;

struct OverlayLayer {
    image: Arc<RenderImage>,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

/// Where the 16:9 video frame was last laid out, in window coordinates.
#[derive(Clone, Copy, Default)]
struct FrameRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl FrameRect {
    /// Window position → Blu-ray frame coordinates, if inside the frame.
    fn to_frame(self, pos: gpui::Point<Pixels>) -> Option<(u16, u16)> {
        let (px_, py_) = (f32::from(pos.x) - self.x, f32::from(pos.y) - self.y);
        if self.w <= 0.0 || px_ < 0.0 || py_ < 0.0 || px_ >= self.w || py_ >= self.h {
            return None;
        }
        Some((
            (px_ / self.w * FRAME_W) as u16,
            (py_ / self.h * FRAME_H) as u16,
        ))
    }
}

#[derive(Default)]
struct NavState {
    title: Option<u32>,
    chapter: Option<u32>,
    menu_active: bool,
    popup_available: bool,
}

pub struct PlayerView {
    config: Config,
    focus: FocusHandle,
    engine: Option<Engine>,
    _events: Option<Task<()>>,
    source: Option<PathBuf>,
    disc: Option<DiscInfo>,
    nav: NavState,
    error: Option<SharedString>,
    overlays: [Option<OverlayLayer>; 2],
    frame: FrameRect,
    last_mouse: Option<(u16, u16)>,
}

impl PlayerView {
    pub fn new(config: Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        Self {
            config,
            focus,
            engine: None,
            _events: None,
            source: None,
            disc: None,
            nav: NavState::default(),
            error: None,
            overlays: [None, None],
            frame: FrameRect::default(),
            last_mouse: None,
        }
    }

    /// Open a disc / folder / ISO and start playback from First Play (or a
    /// given title).
    pub fn open(&mut self, source: PathBuf, title: Option<u32>, cx: &mut Context<Self>) {
        self.stop(cx);

        let start = match title {
            None => StartMode::FirstPlay,
            Some(0) => StartMode::TopMenu,
            Some(t) => StartMode::Title(t),
        };
        let engine_config = EngineConfig {
            source: source.clone(),
            keydb: self.config.keydb.clone(),
            storage_root: Config::storage_root(),
            settings: self.config.player.to_settings(),
            start,
        };

        let (tx, rx) = async_channel::unbounded();
        // TODO: replace NullSink with the real demux/decode/present pipeline.
        let sink = Box::new(NullSink::default());
        match Engine::start(engine_config, sink, move |ev| {
            let _ = tx.try_send(ev);
        }) {
            Ok(engine) => self.engine = Some(engine),
            Err(e) => {
                self.error = Some(format!("failed to start playback thread: {e}").into());
                cx.notify();
                return;
            }
        }

        self._events = Some(cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this
                    .update(cx, |view, cx| view.on_engine_event(ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.source = Some(source);
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.engine = None; // joins the engine thread
        self._events = None;
        self.disc = None;
        self.source = None;
        self.nav = NavState::default();
        self.error = None;
        self.last_mouse = None;
        for slot in &mut self.overlays {
            if let Some(old) = slot.take() {
                cx.drop_image(old.image, None);
            }
        }
        cx.notify();
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Blu-ray folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |view, cx| view.open(path, None, cx)).ok();
                }
            }
        })
        .detach();
    }

    fn send(&self, cmd: Command) {
        if let Some(engine) = &self.engine {
            engine.send(cmd);
        }
    }

    fn key(&self, key: Key) {
        self.send(Command::Key(key));
    }

    fn on_engine_event(&mut self, ev: EngineEvent, cx: &mut Context<Self>) {
        match ev {
            EngineEvent::Opened(info) => self.disc = Some(info),
            EngineEvent::Navigation(nav) => match nav {
                Event::Title(t) => self.nav.title = Some(t),
                Event::Chapter(c) => self.nav.chapter = Some(c),
                Event::MenuActive(on) => self.nav.menu_active = on,
                Event::PopupAvailable(on) => self.nav.popup_available = on,
                _ => return, // nothing visible changed
            },
            EngineEvent::Overlay(OverlayUpdate::Frame(image)) => self.set_overlay(image, cx),
            EngineEvent::Overlay(OverlayUpdate::Closed(plane)) => {
                if let Some(old) = self.overlays[plane_index(plane)].take() {
                    cx.drop_image(old.image, None);
                }
            }
            EngineEvent::Error(message) => self.error = Some(message.into()),
            EngineEvent::Stopped => {
                self.engine = None;
                self._events = None;
            }
        }
        cx.notify();
    }

    fn set_overlay(&mut self, plane: PlaneImage, cx: &mut Context<Self>) {
        // libbluray pixels are 0xAARRGGBB words: little-endian bytes are
        // B, G, R, A, which is the BGRA layout gpui expects for RenderImage.
        let bytes: Vec<u8> = plane.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        let Some(buffer) = RgbaImage::from_raw(plane.width.into(), plane.height.into(), bytes)
        else {
            return;
        };
        let layer = OverlayLayer {
            image: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
            x: plane.x,
            y: plane.y,
            w: plane.width,
            h: plane.height,
        };
        if let Some(old) = self.overlays[plane_index(plane.plane)].replace(layer) {
            cx.drop_image(old.image, None);
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Some(pos) = self.frame.to_frame(ev.position) {
            if self.last_mouse != Some(pos) {
                self.last_mouse = Some(pos);
                self.send(Command::MouseMove { x: pos.0, y: pos.1 });
            }
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, _: &mut Context<Self>) {
        window.focus(&self.focus);
        if let Some((x, y)) = self.frame.to_frame(ev.position) {
            self.send(Command::MouseClick { x, y });
        }
    }

    fn header(&self) -> impl IntoElement {
        let name: SharedString = self
            .disc
            .as_ref()
            .and_then(|d| d.disc_name.clone().or_else(|| d.udf_volume_id.clone()))
            .or_else(|| self.source.as_ref().map(|p| p.display().to_string()))
            .unwrap_or_else(|| "Bloom".into())
            .into();

        let position: SharedString = match (&self.nav.title, &self.nav.chapter) {
            _ if self.nav.menu_active => "Menu".into(),
            (Some(0), _) => "Top Menu".into(),
            (Some(t), Some(c)) => format!("Title {t} · Chapter {c}").into(),
            (Some(t), None) => format!("Title {t}").into(),
            _ => "".into(),
        };

        let mut badges: Vec<&'static str> = Vec::new();
        if let Some(d) = &self.disc {
            if d.uhd {
                badges.push("UHD");
            }
            if d.bdj_detected {
                badges.push(if d.bdj_handled {
                    "BD-J"
                } else {
                    "BD-J (no JVM)"
                });
            }
            if d.aacs.detected {
                badges.push(if d.aacs.handled {
                    "AACS ✓"
                } else {
                    "AACS ✗"
                });
            }
            if d.bdplus.detected {
                badges.push(if d.bdplus.handled {
                    "BD+ ✓"
                } else {
                    "BD+ ✗"
                });
            }
        }

        div()
            .h(px(HEADER_H))
            .px_3()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .bg(rgb(0x16161a))
            .text_sm()
            .child(div().flex_1().truncate().child(name))
            .child(div().text_color(rgb(0xa0a0b0)).child(position))
            .children(badges.into_iter().map(|b| {
                div()
                    .px_2()
                    .rounded_sm()
                    .bg(rgb(0x2a2a33))
                    .text_xs()
                    .child(b)
            }))
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .child(div().text_2xl().child("Bloom"))
            .child(
                div()
                    .text_color(rgb(0xa0a0b0))
                    .child("Open a Blu-ray / UHD folder (containing BDMV) to begin."),
            )
            .child(
                div()
                    .id("open-folder")
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0x3b5bdb))
                    .hover(|s| s.bg(rgb(0x4c6ef5)))
                    .cursor_pointer()
                    .child("Open Folder…  (Ctrl+O)")
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
            )
    }

    fn video(&mut self, window: &Window) -> impl IntoElement {
        // Letterbox a 16:9 frame into the space under the header.
        let vp = window.viewport_size();
        let (aw, ah) = (
            f32::from(vp.width),
            (f32::from(vp.height) - HEADER_H).max(0.0),
        );
        let scale = (aw / FRAME_W).min(ah / FRAME_H);
        let (fw, fh) = (FRAME_W * scale, FRAME_H * scale);
        let (fx, fy) = ((aw - fw) / 2.0, (ah - fh) / 2.0);
        self.frame = FrameRect {
            x: fx,
            y: HEADER_H + fy,
            w: fw,
            h: fh,
        };

        let has_graphics = self.overlays.iter().any(Option::is_some);
        let layers = self.overlays.iter().flatten().map(|l| {
            img(l.image.clone())
                .absolute()
                .left(px(f32::from(l.x) * scale))
                .top(px(f32::from(l.y) * scale))
                .w(px(f32::from(l.w) * scale))
                .h(px(f32::from(l.h) * scale))
        });

        div().relative().flex_1().child(
            div()
                .absolute()
                .left(px(fx))
                .top(px(fy))
                .w(px(fw))
                .h(px(fh))
                .bg(rgb(0x000000))
                .when(!has_graphics, |d| {
                    d.flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(0x606070))
                        .child("Video output not implemented yet — menu graphics will appear here.")
                })
                .children(layers),
        )
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let playing = self.source.is_some();

        div()
            .id("player")
            .key_context("Player")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0b0b0e))
            .text_color(rgb(0xf0f0f5))
            .on_action(cx.listener(|this, _: &OpenFolder, _, cx| this.prompt_open(cx)))
            .on_action(cx.listener(|this, _: &StopPlayback, _, cx| this.stop(cx)))
            .on_action(cx.listener(|this, _: &MenuUp, _, _| this.key(Key::Up)))
            .on_action(cx.listener(|this, _: &MenuDown, _, _| this.key(Key::Down)))
            .on_action(cx.listener(|this, _: &MenuLeft, _, _| this.key(Key::Left)))
            .on_action(cx.listener(|this, _: &MenuRight, _, _| this.key(Key::Right)))
            .on_action(cx.listener(|this, _: &MenuEnter, _, _| this.key(Key::Enter)))
            .on_action(cx.listener(|this, _: &TopMenu, _, _| this.send(Command::TopMenu)))
            .on_action(cx.listener(|this, _: &PopupMenu, _, _| this.key(Key::Popup)))
            .on_action(cx.listener(|this, _: &ColorRed, _, _| this.key(Key::Red)))
            .on_action(cx.listener(|this, _: &ColorGreen, _, _| this.key(Key::Green)))
            .on_action(cx.listener(|this, _: &ColorYellow, _, _| this.key(Key::Yellow)))
            .on_action(cx.listener(|this, _: &ColorBlue, _, _| this.key(Key::Blue)))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(self.header())
            .when_some(self.error.clone(), |d, err| {
                d.child(div().px_3().py_2().bg(rgb(0x5c1d1d)).text_sm().child(err))
            })
            .map(|d| {
                if playing {
                    d.child(self.video(window))
                } else {
                    d.child(self.empty_state(cx))
                }
            })
    }
}

fn plane_index(plane: Plane) -> usize {
    match plane {
        Plane::Pg => 0,
        Plane::Ig => 1,
    }
}
