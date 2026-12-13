//! A desktop notification as each song starts while Bloom's in the tray
//! (Settings → Interface → "Song notifications in the tray"): its cover,
//! title, artist and album, through the desktop's notification service
//! (`org.freedesktop.Notifications`).
//!
//! A thread of its own talks to the bus and reads the cover, so the UI
//! thread never waits. Each song's notification takes the place of the
//! last one, so skipping through songs doesn't pile them up.
//!
//! Its Skip and Pause buttons come back as [`MediaCommand`]s, the same as
//! the desktop's media keys.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

use rust_i18n::t;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

use crate::desktop::MediaCommand;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The buttons' names, as the service hands them back.
const SKIP: &str = "skip";
const PAUSE: &str = "pause";

/// Match the installed icon and desktop file (`packaging/linux/install.sh`).
const APP_ICON: &str = crate::APP_ID;
const DESKTOP_ENTRY: &str = crate::APP_ID;
/// The cover's largest size in the notification, in pixels.
const COVER: u32 = 128;

/// One song's notification.
#[derive(Debug, Clone, PartialEq)]
pub struct SongNotice {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Option<PathBuf>,
}

pub struct Notifier {
    tx: mpsc::Sender<SongNotice>,
}

impl Notifier {
    /// Button presses go to `commands`.
    pub fn start(commands: async_channel::Sender<MediaCommand>) -> Self {
        let (tx, rx) = mpsc::channel::<SongNotice>();
        // The notification showing, so only its buttons count.
        let shown = Arc::new(AtomicU32::new(0));
        let _ = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                let mut conn: Option<Connection> = None;
                let mut last_id = 0;
                while let Ok(mut notice) = rx.recv() {
                    // Only the latest of songs skipped through quickly.
                    while let Ok(later) = rx.try_recv() {
                        notice = later;
                    }
                    if conn.is_none() {
                        conn = Connection::session()
                            .inspect_err(
                                |e| tracing::warn!(error = %e, "no session bus for notifications"),
                            )
                            .ok();
                        if let Some(c) = &conn {
                            listen(c.clone(), shown.clone(), commands.clone());
                        }
                    }
                    let Some(c) = &conn else { continue };
                    match notify(c, &notice, last_id) {
                        Ok(id) => {
                            last_id = id;
                            shown.store(id, Ordering::Release);
                        }
                        Err(e) => tracing::warn!(error = %e, "can't show a notification"),
                    }
                }
            });
        Self { tx }
    }

    pub fn show(&self, notice: SongNotice) {
        let _ = self.tx.send(notice);
    }
}

/// Hear the buttons pressed on the notification `shown`, on a thread of
/// its own (it waits on the bus).
fn listen(conn: Connection, shown: Arc<AtomicU32>, commands: async_channel::Sender<MediaCommand>) {
    let _ = std::thread::Builder::new()
        .name("notification-buttons".into())
        .spawn(move || {
            let signals = zbus::blocking::Proxy::new(&conn, SERVICE, PATH, SERVICE)
                .and_then(|p| p.receive_signal("ActionInvoked"));
            let signals = match signals {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "can't hear notification buttons");
                    return;
                }
            };
            for message in signals {
                let Ok((id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                if id != shown.load(Ordering::Acquire) {
                    continue; // another app's, or an old one of ours
                }
                if let Some(command) = command_for(&action) {
                    let _ = commands.try_send(command);
                }
            }
        });
}

/// What pressing the button called `action` does.
fn command_for(action: &str) -> Option<MediaCommand> {
    match action {
        SKIP => Some(MediaCommand::Next),
        PAUSE => Some(MediaCommand::PlayPause),
        _ => None,
    }
}

fn notify(conn: &Connection, notice: &SongNotice, replaces: u32) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from(DESKTOP_ENTRY));
    // Not kept in the notification list afterwards.
    hints.insert("transient", Value::from(true));
    hints.insert("category", Value::from("x-bloom.song"));
    if let Some(image) = notice.cover.as_ref().and_then(|p| cover_data(p)) {
        hints.insert("image-data", image);
    }
    // Button names and labels, in pairs.
    let (pause, skip) = (t!("notify.pause"), t!("notify.skip"));
    let actions = [PAUSE, pause.as_ref(), SKIP, skip.as_ref()];
    let reply = conn.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "Notify",
        &(
            "Bloom",
            replaces,
            APP_ICON,
            notice.title.as_str(),
            body(notice),
            actions.as_slice(),
            hints,
            -1i32,
        ),
    )?;
    reply.body().deserialize::<u32>()
}

/// The artist on one line and the album on the next (as plain text: the
/// service may read the body as markup).
fn body(notice: &SongNotice) -> String {
    [notice.artist.as_str(), notice.album.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(escape)
        .collect::<Vec<_>>()
        .join("\n")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The cover at `path`, made small, as the spec's `image-data`: width,
/// height, row stride, alpha, bits per sample, channels and the pixels.
fn cover_data(path: &std::path::Path) -> Option<Value<'static>> {
    let image = image::open(path)
        .inspect_err(|e| tracing::debug!(error = %e, path = %path.display(), "can't read cover"))
        .ok()?
        .thumbnail(COVER, COVER)
        .to_rgba8();
    let (w, h) = image.dimensions();
    let (w, h) = (i32::try_from(w).ok()?, i32::try_from(h).ok()?);
    Some(Value::from((
        w,
        h,
        w * 4,
        true,
        8i32,
        4i32,
        image.into_raw(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_media_commands() {
        assert_eq!(command_for(SKIP), Some(MediaCommand::Next));
        assert_eq!(command_for(PAUSE), Some(MediaCommand::PlayPause));
        assert_eq!(
            command_for("default"),
            None,
            "clicking the notification itself"
        );
    }

    #[test]
    fn body_is_artist_then_album_as_plain_text() {
        let notice = |artist: &str, album: &str| SongNotice {
            title: "Song".into(),
            artist: artist.into(),
            album: album.into(),
            cover: None,
        };
        assert_eq!(
            body(&notice("Simon & Garfunkel", "Bookends")),
            "Simon &amp; Garfunkel\nBookends"
        );
        assert_eq!(body(&notice("", "<Untitled>")), "&lt;Untitled&gt;");
    }

    #[test]
    fn cover_is_image_data() {
        let path = std::env::temp_dir().join(format!("bloom-cover-{}.png", std::process::id()));
        image::RgbImage::new(300, 200).save(&path).unwrap();
        let value = cover_data(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(value.value_signature().to_string(), "(iiibiiay)");
        let (w, h, stride, alpha, bits, channels, pixels): (
            i32,
            i32,
            i32,
            bool,
            i32,
            i32,
            Vec<u8>,
        ) = value.try_into().unwrap();
        assert_eq!(
            (w, h, stride, alpha, bits, channels),
            (128, 85, 512, true, 8, 4)
        );
        assert_eq!(pixels.len(), 128 * 85 * 4);
    }
}
