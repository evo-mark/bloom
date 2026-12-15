//! The main window's size and place, kept between runs (Settings →
//! Interface → "Remember size and position"), at
//! `$XDG_STATE_HOME/bloom/window.json`; and keeping it above other
//! windows ("Keep on top"), which only X11 lets a program ask for.

use std::path::PathBuf;

use gpui::{App, Bounds, Pixels, Size, Window, WindowBounds, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};

/// Smallest size a saved window is opened at.
const SMALLEST: (f32, f32) = (480.0, 320.0);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedWindow {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    maximized: bool,
}

impl SavedWindow {
    /// The window as it is now. Maximised and fullscreen windows keep the
    /// size they go back to; fullscreen reopens as a window.
    pub(super) fn of(bounds: WindowBounds) -> Self {
        let (b, maximized) = match bounds {
            WindowBounds::Windowed(b) | WindowBounds::Fullscreen(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
        };
        Self {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            width: f32::from(b.size.width),
            height: f32::from(b.size.height),
            maximized,
        }
    }

    /// Where to open the window: the saved size (no bigger than the
    /// screen), at the saved place if it's on a screen still there, else
    /// centred. (Wayland decides where windows go: only the size counts.)
    pub(super) fn bounds(&self, cx: &App) -> WindowBounds {
        let screen = cx
            .primary_display()
            .map(|d| d.bounds().size)
            .unwrap_or(size(px(1920.), px(1080.)));
        let size: Size<Pixels> = size(
            px(self
                .width
                .clamp(SMALLEST.0, f32::from(screen.width).max(SMALLEST.0))),
            px(self
                .height
                .clamp(SMALLEST.1, f32::from(screen.height).max(SMALLEST.1))),
        );
        let origin = point(px(self.x), px(self.y));
        let on_screen = cx.displays().iter().any(|d| d.bounds().contains(&origin));
        let bounds = if on_screen {
            Bounds::new(origin, size)
        } else {
            Bounds::centered(None, size, cx)
        };
        if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }
}

fn path() -> Option<PathBuf> {
    let dirs = project_dirs()?;
    Some(
        dirs.state_dir()
            .unwrap_or(dirs.data_local_dir())
            .join("window.json"),
    )
}

/// The window as it was last time, if it was saved.
pub(super) fn load() -> Option<SavedWindow> {
    let text = std::fs::read_to_string(path()?).ok()?;
    serde_json::from_str(&text)
        .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable window state"))
        .ok()
}

/// Keep the window as it is. Writes a file: not on the UI thread.
pub(super) fn save(window: SavedWindow) {
    let Some(path) = path() else {
        return;
    };
    let text = serde_json::to_string(&window).unwrap_or_default();
    if let Err(e) = write_atomic(&path, &text) {
        tracing::warn!(error = %e, "could not save the window's size and place");
    }
}

/// The window's X11 id: `None` on Wayland, which has no way for a program
/// to keep its window on top.
pub(super) fn x11_id(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok(),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

/// Ask the window manager to keep X11 window `id` above others, or not
/// (EWMH's `_NET_WM_STATE_ABOVE`).
pub(super) fn keep_above(id: u32, above: bool) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = conn.setup().roots[screen].root;
    let atom = |name: &[u8]| -> Result<u32, String> {
        Ok(conn
            .intern_atom(false, name)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .atom)
    };
    let state = atom(b"_NET_WM_STATE")?;
    let on_top = atom(b"_NET_WM_STATE_ABOVE")?;
    // 1 adds the state, 0 removes it; the last 1 says a program asked.
    let event = ClientMessageEvent::new(32, id, state, [u32::from(above), on_top, 0, 1, 0]);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )
    .map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximised_windows_keep_their_restore_size() {
        let b = Bounds::new(point(px(10.), px(20.)), size(px(800.), px(600.)));
        let saved = SavedWindow::of(WindowBounds::Maximized(b));
        assert!(saved.maximized);
        assert_eq!((saved.width, saved.height), (800., 600.));
        let full = SavedWindow::of(WindowBounds::Fullscreen(b));
        assert!(!full.maximized, "fullscreen reopens as a window");
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<SavedWindow>(&text).unwrap(), saved);
    }
}
