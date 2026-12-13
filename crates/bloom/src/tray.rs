//! Bloom's icon in the panel's tray (a StatusNotifierItem), shown while
//! Settings → Interface → "Minimise to tray on close" is on.
//!
//! Hovering over it shows what's playing (the item's tooltip). Clicking it
//! brings the window back, and its menu plays, pauses, skips, stops or
//! quits. Its requests arrive as [`MediaCommand`]s, the same as the
//! desktop's media keys.
//!
//! A thread of its own owns the D-Bus connection, so the UI thread never
//! waits on the bus.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use rust_i18n::t;

use crate::desktop::MediaCommand;

/// Match the installed icons (`packaging/linux/install.sh`).
const ICON_NAME: &str = crate::APP_ID;
/// The logo in one colour, which the panel recolours to suit itself.
const SYMBOLIC_ICON_NAME: &str = "uk.co.evomark.bloom-symbolic";
/// Drawn for the tray when the icon theme has no Bloom icon (e.g. not
/// installed).
const LOGO: &str = include_str!("../../../logo.svg");
/// The logo's colour, in [`LOGO`].
const LOGO_COLOUR: &str = "#0f9b8e";
const PIXMAP_SIZES: [u32; 3] = [22, 32, 64];

/// How the tray icon looks (Settings → Interface → "Monochrome tray
/// icon").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayIcon {
    /// The logo in its colour.
    #[default]
    Colour,
    /// The logo in one colour, to suit a monochrome panel: white on a dark
    /// desktop, near black on a light one, when the panel can't recolour
    /// the symbolic icon itself.
    Monochrome { light: bool },
}

impl TrayIcon {
    fn name(self) -> &'static str {
        match self {
            Self::Colour => ICON_NAME,
            Self::Monochrome { .. } => SYMBOLIC_ICON_NAME,
        }
    }

    /// The colour the logo's drawn in.
    fn colour(self) -> &'static str {
        match self {
            Self::Colour => LOGO_COLOUR,
            Self::Monochrome { light: false } => "#ffffff",
            // The usual colour of symbolic icons.
            Self::Monochrome { light: true } => "#2e3436",
        }
    }
}

/// What's playing, as the tray shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrayState {
    /// The song or film's title (`None`: nothing's playing).
    pub title: Option<String>,
    /// A song's artist and album.
    pub detail: Option<String>,
    pub paused: bool,
    pub icon: TrayIcon,
}

/// Handle to the tray's thread. Dropping it takes the icon away.
pub struct Tray {
    tx: mpsc::Sender<TrayState>,
    /// The panel has a tray and the icon's in it.
    shown: Arc<AtomicBool>,
    last: Option<TrayState>,
}

impl Tray {
    pub fn start(commands: async_channel::Sender<MediaCommand>) -> Self {
        let (tx, rx) = mpsc::channel();
        let shown = Arc::new(AtomicBool::new(false));
        let thread_shown = shown.clone();
        let started = std::thread::Builder::new()
            .name("bloom-tray".into())
            .spawn(move || run(rx, commands, thread_shown));
        if let Err(e) = started {
            tracing::warn!(error = %e, "cannot start the tray icon");
        }
        Self {
            tx,
            shown,
            last: None,
        }
    }

    /// The icon's in a tray (so the window can be closed to it).
    pub fn shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }

    /// Show `state` (only changes go out).
    pub fn update(&mut self, state: TrayState) {
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            let _ = self.tx.send(state);
        }
    }
}

fn run(
    rx: mpsc::Receiver<TrayState>,
    commands: async_channel::Sender<MediaCommand>,
    shown: Arc<AtomicBool>,
) {
    let item = BloomTray {
        state: TrayState::default(),
        commands,
        shown: shown.clone(),
        pixmaps: (TrayIcon::Colour, logo_pixmaps(LOGO_COLOUR)),
    };
    let handle = match item.spawn() {
        Ok(handle) => handle,
        Err(e) => {
            tracing::info!(error = %e, "no tray to put an icon in");
            return;
        }
    };
    shown.store(true, Ordering::Relaxed);
    // Until the `Tray` is dropped.
    while let Ok(mut state) = rx.recv() {
        // Only the latest matters.
        while let Ok(newer) = rx.try_recv() {
            state = newer;
        }
        if handle
            .update(|tray| {
                if tray.pixmaps.0 != state.icon {
                    tray.pixmaps = (state.icon, logo_pixmaps(state.icon.colour()));
                }
                tray.state = state;
            })
            .is_none()
        {
            break;
        }
    }
    shown.store(false, Ordering::Relaxed);
    handle.shutdown().wait();
}

struct BloomTray {
    state: TrayState,
    commands: async_channel::Sender<MediaCommand>,
    shown: Arc<AtomicBool>,
    /// The logo drawn for an icon style.
    pixmaps: (TrayIcon, Vec<ksni::Icon>),
}

impl BloomTray {
    fn send(&self, command: MediaCommand) {
        let _ = self.commands.try_send(command);
    }
}

impl ksni::Tray for BloomTray {
    fn id(&self) -> String {
        "bloom".into()
    }

    fn title(&self) -> String {
        "Bloom".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn icon_name(&self) -> String {
        self.state.icon.name().into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmaps.1.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let (title, description) = tooltip(&self.state);
        ksni::ToolTip {
            icon_name: ICON_NAME.into(),
            icon_pixmap: Vec::new(),
            title,
            description,
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(MediaCommand::Raise);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(MediaCommand::PlayPause);
    }

    fn watcher_online(&self) {
        self.shown.store(true, Ordering::Relaxed);
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        // Keep going: the panel may come back (e.g. restarted).
        self.shown.store(false, Ordering::Relaxed);
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let playing = self.state.title.is_some();
        let item = |label: String, enabled: bool, command: MediaCommand| {
            StandardItem {
                label: escape_mnemonics(&label),
                enabled,
                activate: Box::new(move |tray: &mut Self| tray.send(command.clone())),
                ..Default::default()
            }
            .into()
        };
        let mut menu = Vec::new();
        // What's playing, at the top.
        if let Some(title) = &self.state.title {
            menu.push(
                StandardItem {
                    label: escape_mnemonics(title),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            if let Some(detail) = &self.state.detail {
                menu.push(
                    StandardItem {
                        label: escape_mnemonics(detail),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            menu.push(MenuItem::Separator);
        }
        menu.push(item(t!("tray.show").into(), true, MediaCommand::Raise));
        menu.push(MenuItem::Separator);
        menu.push(item(
            if playing && !self.state.paused {
                t!("tray.pause")
            } else {
                t!("tray.play")
            }
            .into(),
            playing,
            MediaCommand::PlayPause,
        ));
        menu.push(item(
            t!("tray.previous").into(),
            playing,
            MediaCommand::Previous,
        ));
        menu.push(item(t!("tray.next").into(), playing, MediaCommand::Next));
        menu.push(item(t!("tray.stop").into(), playing, MediaCommand::Stop));
        menu.push(MenuItem::Separator);
        menu.push(item(t!("tray.quit").into(), true, MediaCommand::Quit));
        menu
    }
}

/// The tooltip's title and description (which may hold a little HTML).
fn tooltip(state: &TrayState) -> (String, String) {
    let Some(title) = &state.title else {
        return ("Bloom".into(), escape_html(&t!("tray.nothing_playing")));
    };
    let mut lines = Vec::new();
    if let Some(detail) = &state.detail {
        lines.push(escape_html(detail));
    }
    if state.paused {
        lines.push(format!("<i>{}</i>", escape_html(&t!("tray.paused"))));
    }
    (title.clone(), lines.join("<br/>"))
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Menu labels take "_" as the start of a keyboard mnemonic.
fn escape_mnemonics(text: &str) -> String {
    text.replace('_', "__")
}

/// The logo in `colour` at a few sizes, as ARGB in network byte order.
fn logo_pixmaps(colour: &str) -> Vec<ksni::Icon> {
    use resvg::{tiny_skia, usvg};
    let svg = LOGO.replace(LOGO_COLOUR, colour);
    let Ok(tree) = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()) else {
        return Vec::new();
    };
    PIXMAP_SIZES
        .iter()
        .filter_map(|&side| {
            let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
            let scale = side as f32 / tree.size().width().max(tree.size().height());
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale),
                &mut pixmap.as_mut(),
            );
            let data = pixmap
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.alpha(), c.red(), c.green(), c.blue()]
                })
                .collect();
            Some(ksni::Icon {
                width: side as i32,
                height: side as i32,
                data,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_shows_whats_playing() {
        let state = TrayState {
            title: Some("Rock & Roll".into()),
            detail: Some("Led Zeppelin – IV".into()),
            paused: true,
            ..TrayState::default()
        };
        let (title, description) = tooltip(&state);
        assert_eq!(title, "Rock & Roll");
        assert!(description.starts_with("Led Zeppelin – IV<br/><i>"));
        assert_eq!(tooltip(&TrayState::default()).0, "Bloom");
    }

    #[test]
    fn draws_the_logo() {
        let icons = logo_pixmaps(LOGO_COLOUR);
        assert_eq!(icons.len(), PIXMAP_SIZES.len());
        let big = icons.last().unwrap();
        assert_eq!(big.data.len(), 64 * 64 * 4);
        assert!(big.data.chunks(4).any(|p| p[0] == 255), "something opaque");
    }

    #[test]
    fn monochrome_icons_are_one_colour() {
        let teal = [0x0f, 0x9b, 0x8e];
        let opaque = |icons: Vec<ksni::Icon>| -> Vec<[u8; 3]> {
            let big = icons.last().unwrap().data.clone();
            big.chunks(4)
                .filter(|p| p[0] == 255)
                .map(|p| [p[1], p[2], p[3]])
                .collect()
        };
        assert!(opaque(logo_pixmaps(LOGO_COLOUR)).contains(&teal));
        let dark = TrayIcon::Monochrome { light: false };
        assert_eq!(dark.name(), "uk.co.evomark.bloom-symbolic");
        assert!(
            opaque(logo_pixmaps(dark.colour()))
                .iter()
                .all(|c| *c == [255; 3])
        );
        let light = TrayIcon::Monochrome { light: true };
        assert!(
            opaque(logo_pixmaps(light.colour()))
                .iter()
                .all(|c| *c == [0x2e, 0x34, 0x36])
        );
        assert_eq!(TrayIcon::Colour.name(), "uk.co.evomark.bloom");
    }

    #[test]
    fn menu_labels_keep_underscores() {
        assert_eq!(escape_mnemonics("a_b"), "a__b");
        assert_eq!(escape_html("<b>&"), "&lt;b&gt;&amp;");
    }
}
