//! Playing a media file through `FfmpegSink`: needs the `ffmpeg` command to
//! make one (skipped without it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bloom_engine::StreamSink;
use bloom_media::{FfmpegSink, ToneMapping, VideoControl};

/// A 6 s 320×240 film with a tone, and chapters at 0 s and 3 s.
fn make_film(dir: &Path) -> Option<PathBuf> {
    let meta = dir.join("chapters.txt");
    std::fs::write(
        &meta,
        ";FFMETADATA1\ntitle=Test Film\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=3000\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=3000\nEND=6000\n",
    )
    .ok()?;
    let film = dir.join("film.mkv");
    let made = Command::new("ffmpeg")
        .env_remove("LD_LIBRARY_PATH")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=25",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .arg("-i")
        .arg(&meta)
        .args([
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map_metadata",
            "2",
            "-map_chapters",
            "2",
        ])
        .args(["-t", "6", "-c:v", "libx264", "-g", "250", "-c:a", "aac"])
        .arg(&film)
        .status()
        .ok()?
        .success();
    made.then_some(film)
}

#[test]
fn plays_seeks_and_ends() {
    let dir = std::env::temp_dir().join(format!("bloom-film-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some(film) = make_film(&dir) else {
        eprintln!("no ffmpeg command: skipped");
        return;
    };
    let frames = Arc::new(Mutex::new(Vec::new()));
    let control = VideoControl::new(ToneMapping::default(), false);
    let mut sink = FfmpegSink::new(None, control, {
        let frames = frames.clone();
        move |f| frames.lock().unwrap().push(f.pts)
    })
    .unwrap();
    sink.set_volume(0.0);

    let info = sink.open_file(&film, Duration::ZERO).unwrap();
    assert_eq!(info.title.as_deref(), Some("Test Film"));
    assert!(
        (info.duration.as_secs_f64() - 6.0).abs() < 0.2,
        "{:?}",
        info.duration
    );
    assert_eq!(info.chapters, [Duration::ZERO, Duration::from_secs(3)]);
    assert_eq!(info.audio.len(), 1);
    assert_eq!(info.audio[0].codec(), "AAC");

    let wait_for = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait_for("frames", &|| frames.lock().unwrap().len() >= 5);

    // A seek past the only key frame still starts where it was asked to.
    frames.lock().unwrap().clear();
    sink.seek_file(Duration::from_secs(4));
    wait_for("frames after the seek", &|| {
        !frames.lock().unwrap().is_empty()
    });
    let first = frames.lock().unwrap()[0] - info.start_pts;
    assert!(
        (4 * 90_000..=4 * 90_000 + 9_000).contains(&first),
        "first frame at {first}"
    );
    assert!(!sink.file_ended() || first > 0);
    wait_for("the end", &|| sink.file_ended());
    wait_for("the last frame", &|| {
        frames
            .lock()
            .unwrap()
            .last()
            .is_some_and(|&p| p - info.start_pts > 5 * 90_000)
    });
    let _ = std::fs::remove_dir_all(&dir);
}
