//! Inspect a disc.
//!
//! `cargo run -p bloom-disc --example probe -- <path> [--keydb KEYDB.cfg] [--nav SECONDS]`
//!
//! Prints disc info and titles. With `--nav`, also runs navigation-mode
//! playback (First Play → menus) for N seconds, discarding stream data at
//! ~real-time pace, and logs events and overlay updates.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bloom_disc::overlay::OverlayUpdate;
use bloom_disc::{Disc, Event, PlayerSettings, ReadOutcome, TitleFilter, find_discs};

fn main() {
    let mut path = None;
    let mut keydb = None;
    let mut nav = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--keydb") => keydb = args.next().map(PathBuf::from),
            Some("--nav") => nav = args.next().and_then(|s| s.to_str()?.parse::<u64>().ok()),
            _ => path = Some(PathBuf::from(a)),
        }
    }
    let path = path.expect("usage: probe <path> [--keydb PATH] [--nav SECONDS]");

    for root in find_discs(&path) {
        println!("== {}", root.display());
        let mut disc = match Disc::open(&root, keydb.as_deref()) {
            Ok(d) => d,
            Err(e) => {
                println!("   error: {e}");
                continue;
            }
        };
        println!("{:#?}", disc.info());
        for t in disc.titles(TitleFilter::Relevant, Duration::from_secs(60)) {
            println!(
                "   title {:>3}  {:05}.mpls  {:>8}  {:>3} chapters",
                t.index,
                t.playlist,
                hms(t.duration),
                t.chapters.len()
            );
            if t.duration >= Duration::from_secs(30 * 60) {
                for (i, a) in disc.audio_tracks(t.playlist, 0).iter().enumerate() {
                    println!(
                        "         audio {}: pid {:#06x} {} type {:#04x}",
                        i + 1,
                        a.pid,
                        a.language,
                        a.coding_type
                    );
                }
            }
        }
        if let Some(secs) = nav {
            run_nav(&mut disc, Duration::from_secs(secs));
        }
    }
}

fn run_nav(disc: &mut Disc, limit: Duration) {
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let start = Instant::now();
    {
        let log = log.clone();
        disc.set_overlay_sink(Box::new(move |u| {
            let line = match u {
                OverlayUpdate::Frame(p) => format!(
                    "overlay {:?} {}x{} @({},{}) opaque={}",
                    p.plane,
                    p.width,
                    p.height,
                    p.x,
                    p.y,
                    p.pixels.iter().filter(|px| *px >> 24 != 0).count()
                ),
                OverlayUpdate::Closed { plane, .. } => format!("overlay {plane:?} closed"),
            };
            log.lock().unwrap().push(line);
        }));
    }
    disc.apply_settings(&PlayerSettings::default(), None)
        .unwrap();
    disc.play().expect("bd_play");

    let mut buf = vec![0u8; bloom_disc::ALIGNED_UNIT_SIZE * 32];
    let mut bytes = 0u64;
    let mut in_still = false;
    let rate = 48_000_000.0 / 8.0;
    while start.elapsed() < limit {
        match disc.read(&mut buf) {
            Ok(ReadOutcome::Data(n)) => {
                in_still = false;
                bytes += n as u64;
                let due = Duration::from_secs_f64(bytes as f64 / rate);
                if let Some(w) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(w);
                }
            }
            Ok(ReadOutcome::Event(e)) => {
                // StillTime repeats on every read during a still: log once, then wait.
                let repeat = matches!(e, Event::StillTime(_)) && in_still;
                if !repeat {
                    println!("{:>6.2}s  event {e:?}", start.elapsed().as_secs_f32());
                }
                if let Event::StillTime(_) = e {
                    in_still = true;
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            Ok(ReadOutcome::Empty) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => {
                println!("read error: {e}");
                break;
            }
        }
        for line in log.lock().unwrap().drain(..) {
            println!("{:>6.2}s  {line}", start.elapsed().as_secs_f32());
        }
    }
    println!(
        "read {:.1} MiB in {:?}",
        bytes as f64 / 1048576.0,
        start.elapsed()
    );
}

fn hms(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
