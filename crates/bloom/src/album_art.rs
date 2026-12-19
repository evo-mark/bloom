//! Album art for audio files: a cover image in the file's folder if there
//! is one; otherwise art from Bloom's own cache, which holds covers taken
//! from the files themselves and covers downloaded from TheAudioDB.
//!
//! The cache is `$XDG_CACHE_HOME/bloom/album-art/`: one image per album,
//! named from a hash of its artist and title, so every track of an album
//! shares it. An album TheAudioDB didn't have is noted (`<hash>.none`) and
//! not asked about again for a while.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lofty::picture::PictureType;
use lofty::prelude::*;

use crate::theaudiodb::{self, Client};

/// Cover images looked for beside the audio, in order of preference.
const FOLDER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
/// Thumbnails' largest side, in pixels: sharp in a grid on a 2× screen.
const THUMBNAIL: u32 = 360;
/// How long a "not found online" lasts before asking again.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What a track's tags say it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumId {
    /// The album artist, else the track artist.
    pub artist: String,
    pub album: String,
}

/// A cover image in `folder` (`cover.jpg`, `folder.png`, …; any case).
pub fn folder_art(folder: &Path) -> Option<PathBuf> {
    let images: Vec<(String, PathBuf)> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.to_ascii_lowercase();
            Some((stem, p))
        })
        .collect();
    FOLDER_NAMES.iter().find_map(|name| {
        images
            .iter()
            .filter(|(stem, _)| stem == name)
            .map(|(_, p)| p.clone())
            .min()
    })
}

/// Where pictures the user chose for albums and artists are kept.
fn custom_dir() -> Option<PathBuf> {
    Some(crate::config::project_dirs()?.data_dir().join("custom-art"))
}

/// Keep a copy of `image`, chosen by the user for an album or artist (so
/// it stays if the original is moved), with its thumbnail. `None` if it
/// isn't a picture that can be read. Blocks: call it off the UI thread.
pub fn keep_custom(image: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let data = std::fs::read(image).ok()?;
    let decoded = image::load_from_memory(&data)
        .inspect_err(|e| tracing::warn!(error = %e, image = %image.display(), "not a picture"))
        .ok()?;
    // Kept as it is if gpui can show it; anything else (BMP, GIF…) as PNG.
    let (bytes, ext) = match image_extension(&data) {
        Some(ext) => (data, ext),
        None => {
            let mut png = std::io::Cursor::new(Vec::new());
            decoded.write_to(&mut png, image::ImageFormat::Png).ok()?;
            (png.into_inner(), "png")
        }
    };
    let dir = custom_dir()?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("{}-{stamp}.{ext}", hash_hex(&image.display().to_string()));
    let copy = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(&name), &bytes))
        .map(|()| dir.join(&name))
        .inspect_err(|e| tracing::warn!(error = %e, "couldn't keep a chosen picture"))
        .ok()?;
    let thumbnail = AlbumArt::new().and_then(|art| art.thumbnail(&copy));
    Some((copy, thumbnail))
}

/// Delete a copy made by [`keep_custom`] that's no longer wanted (anything
/// outside Bloom's folder for them is left alone).
pub fn forget_custom(copy: &Path) {
    if custom_dir().is_some_and(|dir| copy.starts_with(dir)) {
        let _ = std::fs::remove_file(copy);
    }
}

/// The front cover stored inside `track`, if any: (bytes, file extension).
fn embedded_art(track: &Path) -> Option<(Vec<u8>, &'static str)> {
    let file = lofty::read_from_path(track).ok()?;
    let pictures = file.tags().iter().flat_map(|t| t.pictures());
    let all: Vec<_> = pictures.collect();
    let picture = all
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| all.first())?;
    let data = picture.data().to_vec();
    let ext = image_extension(&data)?;
    Some((data, ext))
}

/// The image type, from its first bytes.
fn image_extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Finds and caches album art. Its methods block (reading files, and the
/// network): use it off the UI thread. Finding art on disk
/// ([`local_album`](Self::local_album), [`local_artist`](Self::local_artist))
/// and downloading it ([`download_album`](Self::download_album),
/// [`download_artist`](Self::download_artist)) are separate, so art on
/// disk never waits behind downloads, which are slow and rate limited.
pub struct AlbumArt {
    cache: PathBuf,
    client: Client,
}

impl AlbumArt {
    pub fn new() -> Option<Self> {
        let cache = crate::config::project_dirs()?.cache_dir().join("album-art");
        Some(Self::with_cache(cache))
    }

    fn with_cache(cache: PathBuf) -> Self {
        Self {
            cache,
            client: Client::new(),
        }
    }

    /// The cover for album `id`, of which `sample` is a track, if there's
    /// one on disk: in its folder, else in the cache, else in the file
    /// itself (then cached).
    pub fn local_album(&self, id: &AlbumId, sample: &Path) -> Option<PathBuf> {
        if let Some(art) = sample.parent().and_then(folder_art) {
            return Some(art);
        }
        let key = cache_key(id);
        if let Some(cached) = self.cached(&key) {
            return Some(cached);
        }
        let (data, ext) = embedded_art(sample)?;
        self.store(&key, ext, &data)
    }

    /// The cover for album `id` from TheAudioDB (then cached).
    pub fn download_album(&self, id: &AlbumId) -> Option<PathBuf> {
        self.download(
            &cache_key(id),
            &format!("{} – {}", id.artist, id.album),
            |client| {
                Ok(client
                    .find_album(&id.artist, &id.album)?
                    .and_then(|a| a.cover().map(str::to_string)))
            },
        )
    }

    /// A picture of `artist`, if one was downloaded before.
    pub fn local_artist(&self, artist: &str) -> Option<PathBuf> {
        self.cached(&artist_key(artist))
    }

    /// A picture of `artist` from TheAudioDB (then cached).
    pub fn download_artist(&self, artist: &str) -> Option<PathBuf> {
        self.download(&artist_key(artist), artist, |client| {
            client.find_artist_picture(artist)
        })
    }

    /// A copy of the image `art` at most [`THUMBNAIL`] pixels across, for
    /// lists and grids (made once, kept in the cache). `None` if it can't
    /// be read (then show `art` itself).
    pub fn thumbnail(&self, art: &Path) -> Option<PathBuf> {
        let meta = std::fs::metadata(art).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let key = hash_hex(&format!("{}\n{}\n{}", art.display(), meta.len(), modified));
        let dir = self.cache.join("thumbnails");
        let path = dir.join(format!("{key}.jpg"));
        if path.is_file() {
            return Some(path);
        }
        // By content, not extension: covers named .jpg are sometimes PNGs
        // or bitmaps.
        let image = image::ImageReader::open(art)
            .and_then(|r| r.with_guessed_format())
            .map_err(image::ImageError::IoError)
            .and_then(|r| r.decode())
            .inspect_err(
                |e| tracing::debug!(error = %e, art = %art.display(), "can't make a thumbnail"),
            )
            .ok()?;
        let small = if image.width() > THUMBNAIL || image.height() > THUMBNAIL {
            image.thumbnail(THUMBNAIL, THUMBNAIL)
        } else {
            image
        };
        let mut bytes = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85);
        small.to_rgb8().write_with_encoder(encoder).ok()?;
        self.store_in(&dir, &format!("{key}.jpg"), &bytes)
    }

    /// The cached cover for an album, if any.
    fn cached(&self, key: &str) -> Option<PathBuf> {
        IMAGE_EXTENSIONS
            .iter()
            .map(|ext| self.cache.join(format!("{key}.{ext}")))
            .find(|p| p.is_file())
    }

    /// Fetch art from TheAudioDB into the cache as `key`: `lookup` finds
    /// the image's address. `what` names it in the log.
    fn download(
        &self,
        key: &str,
        what: &str,
        lookup: impl FnOnce(&Client) -> Result<Option<String>, theaudiodb::Error>,
    ) -> Option<PathBuf> {
        let client = &self.client;
        let missing = self.cache.join(format!("{key}.none"));
        if recently_written(&missing) {
            return None;
        }
        let result = lookup(client).and_then(|url| match url {
            Some(url) => client.download(&url).map(Some),
            None => Ok(None),
        });
        match result {
            Ok(Some(data)) => match image_extension(&data) {
                Some(ext) => {
                    tracing::debug!(%what, "art downloaded");
                    let stored = self.store(key, ext, &data);
                    let _ = std::fs::remove_file(&missing);
                    stored
                }
                None => {
                    tracing::debug!(%what, "downloaded art isn't an image");
                    None
                }
            },
            Ok(None) => {
                tracing::debug!(%what, "no art online");
                let _ = std::fs::create_dir_all(&self.cache);
                let _ = std::fs::write(&missing, b"");
                None
            }
            // Not remembered: a bad key or no network is worth retrying.
            Err(e) => {
                tracing::warn!(error = %e, "couldn't get album art from TheAudioDB");
                None
            }
        }
    }

    /// Write `data` as the album's cover (atomically: a half-written file
    /// is never taken for a cover).
    fn store(&self, key: &str, ext: &str, data: &[u8]) -> Option<PathBuf> {
        self.store_in(&self.cache, &format!("{key}.{ext}"), data)
    }

    /// Write `data` to `dir/name`, atomically.
    fn store_in(&self, dir: &Path, name: &str, data: &[u8]) -> Option<PathBuf> {
        let path = dir.join(name);
        let partial = dir.join(format!("{name}.part"));
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&partial, data))
            .and_then(|()| std::fs::rename(&partial, &path));
        match written {
            Ok(()) => Some(path),
            Err(e) => {
                tracing::warn!(error = %e, "couldn't cache album art");
                let _ = std::fs::remove_file(&partial);
                None
            }
        }
    }
}

/// Written less than [`RETRY_AFTER`] ago.
fn recently_written(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < RETRY_AFTER)
}

/// An album's name in the cache: the same however its tags are spelt
/// ("The Beatles" / "Beatles, The").
fn cache_key(id: &AlbumId) -> String {
    hash_hex(&format!(
        "{}\n{}",
        theaudiodb::normalise(&id.artist),
        theaudiodb::normalise(&id.album)
    ))
}

/// The cache name for an artist's picture.
fn artist_key(artist: &str) -> String {
    hash_hex(&format!("artist\n{}", theaudiodb::normalise(artist)))
}

/// 64-bit FNV-1a, in hex: stable between runs and Rust versions (unlike
/// the standard library's hasher).
fn hash_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bloom-art-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10];

    #[test]
    fn prefers_a_cover_in_the_folder() {
        let dir = scratch("folder");
        std::fs::write(dir.join("Back.jpg"), JPEG).unwrap();
        assert_eq!(folder_art(&dir), None, "only cover-like names count");
        std::fs::write(dir.join("Folder.PNG"), b"").unwrap();
        std::fs::write(dir.join("cover.jpg"), JPEG).unwrap();
        assert_eq!(folder_art(&dir), Some(dir.join("cover.jpg")));

        // Offline, and a track with no tags: the folder's cover.
        std::fs::write(dir.join("track.flac"), b"not really flac").unwrap();
        let art = AlbumArt::with_cache(dir.join("cache"));
        let id = AlbumId {
            artist: "Someone".into(),
            album: "Something".into(),
        };
        assert_eq!(
            art.local_album(&id, &dir.join("track.flac")),
            Some(dir.join("cover.jpg"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn uses_and_writes_the_cache() {
        let dir = scratch("cache");
        let art = AlbumArt::with_cache(dir.join("cache"));
        let id = AlbumId {
            artist: "The Beatles".into(),
            album: "Abbey Road".into(),
        };
        let key = cache_key(&id);
        assert_eq!(
            key,
            cache_key(&AlbumId {
                artist: "Beatles, The".into(),
                album: "abbey road".into()
            })
        );
        assert_eq!(art.cached(&key), None);
        let stored = art.store(&key, "jpg", JPEG).unwrap();
        assert_eq!(art.cached(&key), Some(stored.clone()));
        assert_eq!(std::fs::read(&stored).unwrap(), JPEG);
        assert!(!dir.join("cache").join(format!("{key}.jpg.part")).exists());
        // Nothing on disk yet for the artist.
        assert_eq!(art.local_artist("The Beatles"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn knows_images_by_their_bytes() {
        assert_eq!(image_extension(JPEG), Some("jpg"));
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_extension(b"<html>"), None);
    }

    #[test]
    fn stable_hash() {
        // Changing this would orphan every cached cover.
        assert_eq!(hash_hex(""), "cbf29ce484222325");
        assert_eq!(hash_hex("a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn remembers_not_found_for_a_while() {
        let dir = scratch("none");
        let marker = dir.join("x.none");
        assert!(!recently_written(&marker));
        std::fs::write(&marker, b"").unwrap();
        assert!(recently_written(&marker));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
