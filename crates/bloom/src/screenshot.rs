//! Saving the current video frame as a PNG.

use rust_i18n::t;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The default screenshot folder: `Bloom` in the XDG pictures folder
/// (`XDG_PICTURES_DIR` from `user-dirs.dirs`, usually `~/Pictures`).
pub fn default_folder() -> Option<PathBuf> {
    directories::UserDirs::new()
        .and_then(|u| {
            u.picture_dir()
                .map(Path::to_path_buf)
                .or_else(|| Some(u.home_dir().join("Pictures")))
        })
        .map(|p| p.join("Bloom"))
}

/// `path` with the home folder shown as `~`.
pub fn tilde(path: &Path) -> String {
    std::env::var_os("HOME")
        .and_then(|h| {
            path.strip_prefix(h)
                .ok()
                .map(|p| format!("~/{}", p.display()))
        })
        .unwrap_or_else(|| path.display().to_string())
}

/// Save a BGRA frame in `dir`, named after the title and playback
/// position. Returns the file written.
pub fn save_in(
    dir: &Path,
    bgra: &[u8],
    width: u32,
    height: u32,
    title: &str,
    at: Option<Duration>,
) -> Result<PathBuf, String> {
    if bgra.len() != width as usize * height as usize * 4 {
        return Err(t!("screenshot.err.frame_size").into_owned());
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| t!("screenshot.err.create", path = dir.display(), error = e).into_owned())?;
    // Video is opaque: drop alpha and reorder to RGB.
    let rgb: Vec<u8> = bgra
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let path = unique(dir, &file_stem(title, at));
    image::save_buffer(&path, &rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| t!("screenshot.err.save", path = path.display(), error = e).into_owned())?;
    Ok(path)
}

/// `Title 01-02-03` (position as h-mm-ss), safe as a file name.
fn file_stem(title: &str, at: Option<Duration>) -> String {
    let clean: String = title
        .chars()
        .map(|c| if c == '/' || c.is_control() { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    let clean = if clean.is_empty() { "Bloom" } else { clean };
    match at {
        Some(t) => {
            let s = t.as_secs();
            format!("{clean} {}-{:02}-{:02}", s / 3600, s / 60 % 60, s % 60)
        }
        None => clean.to_string(),
    }
}

/// `stem.png`, or `stem (2).png` etc. if taken.
fn unique(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.png"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).png")))
        .find(|p| !p.exists())
        .expect("some free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_saves() {
        assert_eq!(
            file_stem("A/B", Some(Duration::from_secs(3723))),
            "A_B 1-02-03"
        );
        assert_eq!(file_stem("  ", None), "Bloom");

        let dir = std::env::temp_dir().join(format!("bloom-shot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 2x1: blue, red in BGRA.
        let px = [255, 0, 0, 255, 0, 0, 255, 255];
        let a = save_in(&dir, &px, 2, 1, "Film", Some(Duration::ZERO)).unwrap();
        let b = save_in(&dir, &px, 2, 1, "Film", Some(Duration::ZERO)).unwrap();
        assert_eq!(a.file_name().unwrap(), "Film 0-00-00.png");
        assert_eq!(b.file_name().unwrap(), "Film 0-00-00 (2).png");
        let img = image::open(&a).unwrap().to_rgb8();
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [255, 0, 0]);
        assert!(save_in(&dir, &px, 3, 1, "Film", None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
