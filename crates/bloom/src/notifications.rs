//! A desktop notification as each song starts while Bloom's in the tray
//! (Settings → Interface → "Song notifications in the tray"): its cover,
//! title, artist and album, through the desktop's notification service
//! (`org.freedesktop.Notifications`).
//!
//! A thread of its own talks to the bus and reads the cover, so the UI
//! thread never waits. Each song's notification takes the place of the
//! last one, so skipping through songs doesn't pile them up.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// Match the installed icon and desktop file (`packaging/linux/install.sh`).
const APP_ICON: &str = "bloom";
const DESKTOP_ENTRY: &str = "bloom";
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
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<SongNotice>();
        let _ = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                let mut conn = None;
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
                    }
                    let Some(c) = &conn else { continue };
                    match notify(c, &notice, last_id) {
                        Ok(id) => last_id = id,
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

fn notify(conn: &Connection, notice: &SongNotice, replaces: u32) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from(DESKTOP_ENTRY));
    // Not kept in the notification list afterwards.
    hints.insert("transient", Value::from(true));
    hints.insert("category", Value::from("x-bloom.song"));
    if let Some(image) = notice.cover.as_ref().and_then(|p| cover_data(p)) {
        hints.insert("image-data", image);
    }
    let reply = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Bloom",
            replaces,
            APP_ICON,
            notice.title.as_str(),
            body(notice),
            Vec::<&str>::new(),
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
