//! What was playing when Bloom last ran, for Settings → General →
//! "Restart playback". Stored at `$XDG_STATE_HOME/bloom/session.toml`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bloom_engine::PlaybackPosition;
use serde::{Deserialize, Serialize};

use crate::config::{project_dirs, write_atomic};

/// Resume this far before the saved position: the saved time is libbluray's
/// read position (slightly ahead of the screen), and a little overlap helps
/// viewers pick the story back up.
const REWIND: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Disc root, ISO or device.
    pub source: PathBuf,
    /// Position in a title; absent when last seen in menus.
    pub position: Option<SavedPosition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedPosition {
    pub title: u32,
    pub playlist: u32,
    pub seconds: f64,
}

impl SavedPosition {
    /// `None` for positions not worth resuming (menus, First Play).
    pub fn from_position(p: PlaybackPosition) -> Option<Self> {
        p.is_resumable().then(|| Self {
            title: p.title,
            playlist: p.playlist,
            seconds: p.time.saturating_sub(REWIND).as_secs_f64(),
        })
    }

    pub fn to_position(self) -> PlaybackPosition {
        PlaybackPosition {
            title: self.title,
            playlist: self.playlist,
            time: Duration::from_secs_f64(self.seconds.max(0.0)),
        }
    }
}

impl Session {
    pub fn new(source: PathBuf, position: Option<PlaybackPosition>) -> Self {
        Self {
            source,
            position: position.and_then(SavedPosition::from_position),
        }
    }

    /// The position to resume at, if any.
    pub fn resume_at(&self) -> Option<PlaybackPosition> {
        self.position.map(SavedPosition::to_position)
    }

    pub fn default_path() -> Option<PathBuf> {
        let dirs = project_dirs()?;
        let dir = dirs.state_dir().unwrap_or(dirs.data_local_dir());
        Some(dir.join("session.toml"))
    }

    /// The saved session, if there is one and its source still exists.
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let session: Self = toml::from_str(&text)
            .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable session file"))
            .ok()?;
        session.source.exists().then_some(session)
    }

    pub fn save(&self, path: &Path) {
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, &text));
        if let Err(e) = result {
            tracing::warn!(error = %e, path = %path.display(), "could not save session");
        }
    }

    pub fn clear(path: &Path) {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(error = %e, "could not remove session file"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewinds_and_skips_menus() {
        let src = PathBuf::from("/x");
        let film = PlaybackPosition {
            title: 1,
            playlist: 100,
            time: Duration::from_secs(600),
        };
        let s = Session::new(src.clone(), Some(film));
        assert_eq!(s.resume_at().unwrap().time, Duration::from_secs(595));

        let menu = PlaybackPosition {
            title: 0,
            playlist: 120,
            time: Duration::from_secs(9),
        };
        assert_eq!(Session::new(src.clone(), Some(menu)).position, None);
        let early = PlaybackPosition {
            time: Duration::from_secs(2),
            ..film
        };
        assert_eq!(
            Session::new(src, Some(early)).resume_at().unwrap().time,
            Duration::ZERO
        );
    }

    #[test]
    fn save_load_requires_existing_source() {
        let dir = std::env::temp_dir().join(format!("bloom-session-{}", std::process::id()));
        let path = dir.join("session.toml");
        let film = PlaybackPosition {
            title: 1,
            playlist: 100,
            time: Duration::from_secs(60),
        };

        Session::new(dir.clone(), Some(film)).save(&path);
        let loaded = Session::load(&path).unwrap();
        assert_eq!(loaded.resume_at().unwrap().playlist, 100);

        Session::new(dir.join("gone"), None).save(&path);
        assert!(
            Session::load(&path).is_none(),
            "missing source is not resumed"
        );

        Session::clear(&path);
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
