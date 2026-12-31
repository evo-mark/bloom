//! Your star ratings of films, shows and episodes, kept in
//! `$XDG_CONFIG_HOME/bloom/video-ratings.toml` (hand-editable, like
//! [`super::overrides`]):
//!
//! ```toml
//! [files]
//! "/home/me/Videos/Brazil.mkv" = 5
//! "/home/me/TV/Buffy/S02E03.mkv" = 4
//!
//! [shows]
//! buffythevampireslayer = 5
//! ```
//!
//! Films and episodes go by their file (or Blu-ray folder), shows by
//! [`crate::videos::Show::override_key`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most stars a video can have.
pub const MAX_STARS: u8 = 5;

/// What's rated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rated {
    /// A film or an episode.
    File(PathBuf),
    Show(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ratings {
    pub files: BTreeMap<String, u8>,
    pub shows: BTreeMap<String, u8>,
}

impl Ratings {
    pub fn default_path() -> Option<PathBuf> {
        crate::config::project_dirs().map(|d| d.config_dir().join("video-ratings.toml"))
    }

    /// The ratings at `path` (none if it isn't there or can't be read).
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&text)
            .inspect_err(|e| tracing::warn!(error = %e, "ignoring unreadable video ratings"))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::config::write_atomic(path, &text)
    }

    /// Its stars, if it's rated (a hand-edited number past the most is
    /// taken as the most).
    pub fn get(&self, what: &Rated) -> Option<u8> {
        match what {
            Rated::File(path) => self.file(path),
            Rated::Show(key) => self.show(key),
        }
    }

    pub fn file(&self, path: &Path) -> Option<u8> {
        tidy(self.files.get(path.to_string_lossy().as_ref()).copied())
    }

    pub fn show(&self, key: &str) -> Option<u8> {
        tidy(self.shows.get(key).copied())
    }

    /// Rate it `stars` (0 takes its rating away).
    pub fn set(&mut self, what: &Rated, stars: u8) {
        let (map, key) = match what {
            Rated::File(path) => (&mut self.files, path.to_string_lossy().into_owned()),
            Rated::Show(key) => (&mut self.shows, key.clone()),
        };
        if stars == 0 {
            map.remove(&key);
        } else {
            map.insert(key, stars.min(MAX_STARS));
        }
    }
}

fn tidy(stars: Option<u8>) -> Option<u8> {
    stars.filter(|&s| s > 0).map(|s| s.min(MAX_STARS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_reads_back_and_unrates() {
        let dir = std::env::temp_dir().join(format!("bloom-ratings-{}", std::process::id()));
        let path = dir.join("video-ratings.toml");
        let film = Rated::File("/v/Brazil.mkv".into());
        let show = Rated::Show("buffy".into());
        let mut ratings = Ratings::default();
        ratings.set(&film, 4);
        ratings.set(&show, 9);
        ratings.save(&path).unwrap();

        let mut back = Ratings::load(&path);
        assert_eq!(back, ratings);
        assert_eq!(back.get(&film), Some(4));
        assert_eq!(back.get(&show), Some(MAX_STARS), "kept to the most");

        back.set(&film, 0);
        assert_eq!(back.get(&film), None);
        assert!(back.files.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
