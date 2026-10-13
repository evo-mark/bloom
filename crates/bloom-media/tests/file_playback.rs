//! Playing a media file through `FfmpegSink`: needs the `ffmpeg` command to
//! make one (skipped without it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bloom_engine::StreamSink;
use bloom_media::{
    CueContent, FfmpegSink, FileThumbnails, SubtitleEvent, ToneMapping, VideoControl,
};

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

/// A 6 s film with English SRT subtitles called "SDH", and forced French
/// ASS ones.
fn make_subtitled(dir: &Path) -> Option<PathBuf> {
    let srt = dir.join("subs.srt");
    std::fs::write(
        &srt,
        "1\n00:00:01,000 --> 00:00:02,000\n<i>Hello</i> there\n\n\
         2\n00:00:04,000 --> 00:00:05,500\nLater on\n",
    )
    .ok()?;
    let film = dir.join("subtitled.mkv");
    let made = Command::new("ffmpeg")
        .env_remove("LD_LIBRARY_PATH")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc=size=320x240:rate=25")
        .arg("-i")
        .arg(&srt)
        .args(["-map", "0:v", "-map", "1:s", "-map", "1:s"])
        .args([
            "-t", "6", "-c:v", "libx264", "-c:s:0", "srt", "-c:s:1", "ass",
        ])
        .args([
            "-metadata:s:s:0",
            "language=eng",
            "-metadata:s:s:0",
            "title=SDH",
        ])
        .args([
            "-metadata:s:s:1",
            "language=fre",
            "-disposition:s:1",
            "forced",
        ])
        .arg(&film)
        .status()
        .ok()?
        .success();
    made.then_some(film)
}

#[test]
fn reads_subtitles_and_thumbnails() {
    let dir = std::env::temp_dir().join(format!("bloom-subs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some(film) = make_subtitled(&dir) else {
        eprintln!("no ffmpeg command: skipped");
        return;
    };
    let control = VideoControl::new(ToneMapping::default(), false);
    let mut sink = FfmpegSink::new(None, control, |_| {}).unwrap();
    sink.set_volume(0.0);
    let events = Arc::new(Mutex::new(Vec::new()));
    sink.on_subtitles({
        let events = events.clone();
        move |e| events.lock().unwrap().push(e)
    });

    let info = sink.open_file(&film, Duration::ZERO).unwrap();
    let tracks: Vec<_> = info
        .subtitles
        .iter()
        .map(|s| (s.number, s.language.as_str(), s.text, s.title.as_deref()))
        .collect();
    assert_eq!(
        tracks,
        [(1, "eng", true, Some("SDH")), (2, "fre", true, None)]
    );
    assert_eq!(info.forced_subtitles, [2]);

    let deadline = Instant::now() + Duration::from_secs(10);
    while !sink.file_ended() {
        assert!(Instant::now() < deadline, "timed out reading the file");
        std::thread::sleep(Duration::from_millis(20));
    }
    let events = events.lock().unwrap().clone();
    assert_eq!(events.first(), Some(&SubtitleEvent::Reset));
    let cues: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            SubtitleEvent::Cue(c) => Some(c),
            SubtitleEvent::Reset => None,
        })
        .collect();
    let srt_stream = usize::from(info.subtitles[0].pid);
    let srt: Vec<_> = cues.iter().filter(|c| c.stream == srt_stream).collect();
    assert_eq!(srt.len(), 2, "{cues:?}");
    assert_eq!(srt[0].start, Duration::from_secs(1));
    assert_eq!(srt[0].end, Some(Duration::from_secs(2)));
    assert!(
        matches!(&srt[0].content, CueContent::Text(t) if t.contains("Hello") && t.contains("there")),
        "{:?}",
        srt[0].content
    );
    assert_eq!(srt[1].end, Some(Duration::from_millis(5500)));
    let ass_stream = usize::from(info.subtitles[1].pid);
    let ass: Vec<_> = cues.iter().filter(|c| c.stream == ass_stream).collect();
    assert!(
        matches!(&ass[1].content, CueContent::Text(t) if t == "Later on"),
        "the ASS event's fields are taken off: {:?}",
        ass[1].content
    );

    let mut thumbs = FileThumbnails::open(&film).expect("thumbnails");
    let frame = thumbs.grab(Duration::from_secs(3), 160).expect("a frame");
    assert_eq!((frame.width, frame.height), (160, 120));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Needs a film with subtitles: `BLOOM_TEST_FILM=/path/film.mkv cargo test
/// -p bloom-media --test file_playback real_subtitles -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_subtitles() {
    let film = PathBuf::from(std::env::var("BLOOM_TEST_FILM").expect("BLOOM_TEST_FILM"));
    let control = VideoControl::new(ToneMapping::default(), false);
    let mut sink = FfmpegSink::new(None, control, |_| {}).unwrap();
    sink.set_volume(0.0);
    let events = Arc::new(Mutex::new(Vec::new()));
    sink.on_subtitles({
        let events = events.clone();
        move |e| events.lock().unwrap().push(e)
    });
    let info = sink.open_file(&film, Duration::from_secs(600)).unwrap();
    for s in &info.subtitles {
        println!(
            "track {} {} {:?} text={}",
            s.number, s.language, s.title, s.text
        );
    }
    std::thread::sleep(Duration::from_secs(8));
    let events = events.lock().unwrap();
    let first = usize::from(info.subtitles[0].pid);
    for e in events.iter() {
        if let SubtitleEvent::Cue(c) = e
            && c.stream == first
        {
            println!("{:?}–{:?} {:?}", c.start, c.end, c.content);
        }
    }
    assert!(events.len() > 1, "cues were read");
}
