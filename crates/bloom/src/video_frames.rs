//! A picture for a played video file that has none of its own (no poster
//! or still from the Videos page): a frame from the video itself, kept at
//! `$XDG_CACHE_HOME/bloom/frames/`, named after the file's path.
//!
//! The frame comes from a tenth of the way in, past any opening titles;
//! if that one's nearly black (a fade, a night scene), a little further on.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bloom_media::{FileThumbnails, VideoFrame};

/// The picture's width (tiles are drawn at up to about half that, on a
/// HiDPI screen at full size).
const WIDTH: u32 = 640;
/// Where to look, as fractions of the file's length.
const TRIES: [f64; 4] = [0.10, 0.20, 0.30, 0.05];
/// Where to look in a file that doesn't say how long it is.
const UNKNOWN_LENGTH_AT: Duration = Duration::from_secs(60);
/// A frame darker than this on average (0..=255) is passed over, if
/// there's another to try.
const DARK: f64 = 24.;

fn dir() -> Option<PathBuf> {
    crate::config::project_dirs().map(|d| d.cache_dir().join("frames"))
}

/// Where `video`'s frame is kept.
fn path_for(video: &Path) -> Option<PathBuf> {
    Some(dir()?.join(format!(
        "{:016x}.jpg",
        fnv1a(video.as_os_str().as_encoded_bytes())
    )))
}

/// `video`'s frame, if one's been taken.
pub fn cached(video: &Path) -> Option<PathBuf> {
    path_for(video).filter(|p| p.is_file())
}

/// Take `video`'s frame and keep it: where it's kept, or `None` if the
/// file can't be read. Slow (it decodes video): not on the UI thread.
pub fn capture(video: &Path) -> Option<PathBuf> {
    let out = path_for(video)?;
    capture_to(video, &out).then_some(out)
}

/// Take `video`'s frame and write it to `out`: whether it was.
fn capture_to(video: &Path, out: &Path) -> bool {
    let Some(mut file) = FileThumbnails::open(video) else {
        return false;
    };
    let times: Vec<Duration> = match file.duration() {
        Some(length) => TRIES.iter().map(|f| length.mul_f64(*f)).collect(),
        None => vec![UNKNOWN_LENGTH_AT, Duration::ZERO],
    };
    let mut best: Option<(f64, VideoFrame)> = None;
    for at in times {
        let Some(frame) = file.grab(at, WIDTH) else {
            continue;
        };
        let light = brightness(&frame);
        if light >= DARK {
            best = Some((light, frame));
            break;
        }
        if best.as_ref().is_none_or(|(b, _)| light > *b) {
            best = Some((light, frame));
        }
    }
    let Some((_, frame)) = best else {
        return false;
    };
    save(&frame, out)
        .inspect_err(|e| tracing::warn!(error = %e, file = %out.display(), "can't keep a frame"))
        .is_ok()
}

/// Forget every frame (the history's been cleared).
pub fn clear() {
    let Some(dir) = dir() else { return };
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "can't remove the video frames"),
    }
}

/// Average brightness (0..=255), from a sample of the pixels.
fn brightness(frame: &VideoFrame) -> f64 {
    let pixels = frame.bgra.chunks_exact(4).step_by(7);
    let (sum, n) = pixels.fold((0u64, 0u64), |(sum, n), p| {
        // Rec. 601 luma, near enough.
        let luma = (u64::from(p[2]) * 299 + u64::from(p[1]) * 587 + u64::from(p[0]) * 114) / 1000;
        (sum + luma, n + 1)
    });
    if n == 0 { 0. } else { sum as f64 / n as f64 }
}

/// Write `frame` as a JPEG, at its proper shape (SD video's pixels aren't
/// square).
fn save(frame: &VideoFrame, out: &Path) -> Result<(), String> {
    let rgb: Vec<u8> = frame
        .bgra
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let image = image::RgbImage::from_raw(frame.width, frame.height, rgb)
        .ok_or("the frame's the wrong size")?;
    let height = if frame.aspect > 0. {
        ((frame.width as f32 / frame.aspect).round() as u32).max(1)
    } else {
        frame.height
    };
    let image = if height == frame.height {
        image
    } else {
        image::imageops::resize(
            &image,
            frame.width,
            height,
            image::imageops::FilterType::Triangle,
        )
    };
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Written beside it and moved into place, so a half-written file is
    // never shown.
    let part = out.with_extension("part");
    image
        .save_with_format(&part, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&part, out).map_err(|e| e.to_string())
}

/// FNV-1a: a stable name for a path (the standard hasher's may change
/// between Rust versions).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: u8) -> VideoFrame {
        VideoFrame {
            width: 4,
            height: 2,
            aspect: 2.,
            pts: 0,
            bgra: [value, value, value, 255].repeat(8),
        }
    }

    #[test]
    fn names_are_stable() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(
            path_for(Path::new("/films/a.mkv")),
            path_for(Path::new("/films/b.mkv"))
        );
    }

    /// Needs a video file: `BLOOM_TEST_VIDEO=/path/to/film.mkv
    /// BLOOM_TEST_OUT=/tmp/frame.jpg cargo test -p bloom video_frames --
    /// --ignored`.
    #[test]
    #[ignore]
    fn takes_a_frame_from_a_file() {
        let video = PathBuf::from(std::env::var("BLOOM_TEST_VIDEO").expect("BLOOM_TEST_VIDEO"));
        let out = PathBuf::from(std::env::var("BLOOM_TEST_OUT").expect("BLOOM_TEST_OUT"));
        let started = std::time::Instant::now();
        assert!(capture_to(&video, &out));
        let image = image::open(&out).unwrap();
        println!(
            "{}x{} in {:?}",
            image.width(),
            image.height(),
            started.elapsed()
        );
        assert_eq!(image.width(), WIDTH);
    }

    #[test]
    fn measures_brightness() {
        assert!(brightness(&frame(0)) < DARK);
        assert!((brightness(&frame(200)) - 200.).abs() < 1.);
    }
}
