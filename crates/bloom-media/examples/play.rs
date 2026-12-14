//! Headless playback test.
//!
//! `cargo run -p bloom-media --example play -- <disc> [--secs N] [--title N] [--resume TITLE:PLAYLIST:SECS] [--enter-at SECS] [--skip-menus] [--dump DIR]`
//!
//! Environment: `BLOOM_OUT=WxH` sizes frames as for a window that big; `BLOOM_NO_HWDEC` decodes on the CPU; `BLOOM_HDR_CPU` tone maps on the CPU; `BLOOM_NO_DOVI` ignores Dolby Vision metadata; `BLOOM_REGION=A|B|C` sets the player's region.
//!
//! Runs the engine with the FFmpeg sink, logs presented frames, and with
//! `--dump` writes one frame per second as a PPM image.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bloom_engine::disc::Key;
use bloom_engine::disc::{PlayerSettings, find_discs};
use bloom_engine::{Engine, EngineConfig, EngineEvent, StartMode};
use bloom_media::FfmpegSink;

fn main() {
    // SAFETY: the first thing in `main`, while single-threaded.
    let java = unsafe { bloom_engine::disc::java::prefer_compatible_java() };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    if let Some(java) = &java {
        tracing::info!(home = %java.home.display(), version = java.version, "Java for disc menus");
    }

    let mut source = None;
    let mut secs: u64 = 20;
    let mut start = StartMode::FirstPlay;
    let mut dump: Option<PathBuf> = None;
    let mut enter_at: Option<u64> = None;
    let mut skip_menus = bloom_engine::SkipMenus::default();
    // e.g. "3:pause,5:resume,7:next,9:prev,11:seek=3600"
    let mut script: Vec<(u64, String)> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--secs" => secs = args.next().and_then(|s| s.parse().ok()).unwrap_or(secs),
            "--title" => {
                start = StartMode::Title(args.next().and_then(|s| s.parse().ok()).unwrap_or(1))
            }
            "--dump" => dump = args.next().map(PathBuf::from),
            "--resume" => {
                let v: Vec<u64> = args
                    .next()
                    .unwrap_or_default()
                    .split(':')
                    .filter_map(|x| x.parse().ok())
                    .collect();
                if let [title, playlist, secs] = v[..] {
                    start = StartMode::Resume(bloom_engine::PlaybackPosition {
                        title: title as u32,
                        playlist: playlist as u32,
                        time: Duration::from_secs(secs),
                    });
                }
            }
            "--script" => {
                script = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|s| {
                        let (t, cmd) = s.split_once(':')?;
                        Some((t.parse().ok()?, cmd.to_string()))
                    })
                    .collect();
            }
            "--enter-at" => enter_at = args.next().and_then(|s| s.parse().ok()),
            "--skip-menus" => {
                skip_menus = bloom_engine::SkipMenus {
                    bluray: true,
                    uhd: true,
                    dvd: true,
                }
            }
            _ => source = Some(PathBuf::from(a)),
        }
    }
    let source =
        find_discs(&source.expect("usage: play <disc> [--secs N] [--title N] [--dump DIR]"))
            .into_iter()
            .next()
            .expect("no disc found");
    if let Some(d) = &dump {
        std::fs::create_dir_all(d).unwrap();
    }

    let t0 = Instant::now();
    let overlay_dump = dump.clone();
    // PTS of the frame on screen, to compare overlay timing against.
    let shown_pts = Arc::new(std::sync::atomic::AtomicI64::new(-1));
    let shown_pts_ov = shown_pts.clone();
    let overlay_n = Arc::new(AtomicU64::new(0));
    let count = Arc::new(AtomicU64::new(0));
    let next_dump = Arc::new(Mutex::new(0u64));
    let sink = {
        let count = count.clone();
        let shown_pts = shown_pts.clone();
        let control = bloom_media::VideoControl::new(
            bloom_media::ToneMapping {
                processing: if std::env::var_os("BLOOM_HDR_CPU").is_some() {
                    bloom_media::HdrProcessing::Cpu
                } else {
                    bloom_media::HdrProcessing::Gpu
                },
                dolby_vision: std::env::var_os("BLOOM_NO_DOVI").is_none(),
                ..Default::default()
            },
            std::env::var_os("BLOOM_NO_HWDEC").is_none(),
        );
        // BLOOM_OUT=WxH: frames as for a window that size.
        if let Some((w, h)) = std::env::var("BLOOM_OUT").ok().and_then(|v| {
            Some((
                v.split_once('x')?.0.parse().ok()?,
                v.split_once('x')?.1.parse().ok()?,
            ))
        }) {
            control.set_output_size(Some((w, h)));
        }
        FfmpegSink::new(None, control, move |f: bloom_media::VideoFrame| {
            shown_pts.store(f.pts, Ordering::Relaxed);
            let n = count.fetch_add(1, Ordering::Relaxed);
            let el = t0.elapsed().as_secs();
            let mut nd = next_dump.lock().unwrap();
            if el >= *nd {
                println!(
                    "{:>6.2}s  frame #{n}  {}x{}  pts {:.3}s",
                    t0.elapsed().as_secs_f32(),
                    f.width,
                    f.height,
                    f.pts as f64 / 90_000.0
                );
                if let Some(d) = &dump {
                    write_ppm(&d.join(format!("frame-{el:03}.ppm")), &f);
                }
                *nd = el + 1;
            }
        })
        .expect("ffmpeg init")
    };

    let engine = Engine::start(
        EngineConfig {
            source,
            keydb: None,
            storage_root: None,
            settings: PlayerSettings {
                region: std::env::var("BLOOM_REGION")
                    .ok()
                    .and_then(|r| bloom_engine::disc::Region::from_letter(&r))
                    .unwrap_or_default(),
                ..PlayerSettings::default()
            },
            start,
            disc_regions: Default::default(),
            subtitles: Default::default(),
            skip_menus,
        },
        Box::new(sink),
        move |ev| match ev {
            EngineEvent::Navigation(e) => tracing::debug!(?e, "nav"),
            EngineEvent::Overlay(bloom_engine::disc::overlay::OverlayUpdate::Frame(p)) => {
                if let Some(d) = &overlay_dump {
                    let n = overlay_n.fetch_add(1, Ordering::Relaxed);
                    let mut out = format!("P6\n{} {}\n255\n", p.width, p.height).into_bytes();
                    for px in p.pixels.iter() {
                        let a = px >> 24;
                        // Composite over mid grey so transparent areas are visible.
                        let mix = |c: u32| ((c * a + 0x40 * (255 - a)) / 255) as u8;
                        out.extend_from_slice(&[
                            mix((px >> 16) & 0xff),
                            mix((px >> 8) & 0xff),
                            mix(px & 0xff),
                        ]);
                    }
                    std::fs::write(d.join(format!("overlay-{n:03}.ppm")), out).unwrap();
                }
                // Bounding box of visible pixels, to see what the menu draws.
                let w = usize::from(p.width);
                let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0);
                for (i, px) in p.pixels.iter().enumerate() {
                    if px >> 24 != 0 {
                        let (x, y) = (i % w, i / w);
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                        n += 1;
                    }
                }
                let on_screen = shown_pts_ov.load(Ordering::Relaxed);
                let lead_ms = (p.pts - on_screen) / 90;
                if n == 0 {
                    tracing::info!(plane = ?p.plane, pts = p.pts, lead_ms, "overlay: empty");
                } else {
                    tracing::info!(plane = ?p.plane, n, pts = p.pts, lead_ms, "overlay: ({x0},{y0})-({x1},{y1})");
                }
            }
            EngineEvent::Overlay(u) => tracing::info!(?u, "overlay"),
            EngineEvent::Streams(st) => tracing::info!(
                video = ?st.video.iter().map(|v| format!("{} {:?} {:?}", v.codec(), v.resolution(), v.frame_rate())).collect::<Vec<_>>(),
                audio = ?st.audio.iter().map(|a| format!("{}:{} {} {:?}", a.number, a.language, a.codec(), a.channels())).collect::<Vec<_>>(),
                subtitles = st.subtitles.len(),
                "streams"
            ),
            EngineEvent::SecondaryAudio(r) => tracing::info!(?r, "secondary audio"),
            EngineEvent::Position(p) => tracing::debug!(?p, "position"),
            EngineEvent::Playlist(i) => tracing::info!(
                playlist = i.playlist,
                duration = ?i.duration,
                chapters = i.chapters.len(),
                "playlist"
            ),
            other => tracing::info!(?other, "engine"),
        },
    )
    .unwrap();

    if !script.is_empty() {
        let mut elapsed: u64 = 0;
        for (at, cmd) in &script {
            std::thread::sleep(Duration::from_secs(at.saturating_sub(elapsed)));
            elapsed = *at;
            println!("{:>6.2}s  script: {cmd}", t0.elapsed().as_secs_f32());
            use bloom_engine::Command;
            let c = match cmd.as_str() {
                "pause" => Command::SetPaused(true),
                "resume" => Command::SetPaused(false),
                "next" => Command::NextChapter,
                "prev" => Command::PreviousChapter,
                "up" => Command::Key(Key::Up),
                "down" => Command::Key(Key::Down),
                "left" => Command::Key(Key::Left),
                "right" => Command::Key(Key::Right),
                "enter" => Command::Key(Key::Enter),
                "menu" => Command::TopMenu,
                "popup" => Command::Key(Key::Popup),
                "suboff" => Command::SelectSubtitle(None),
                s => {
                    let xy = |v: &str| -> Option<(u16, u16)> {
                        let (x, y) = v.split_once('x')?;
                        Some((x.parse().ok()?, y.parse().ok()?))
                    };
                    if let Some(n) = s.strip_prefix("audio=").and_then(|v| v.parse().ok()) {
                        Command::SelectAudio(n)
                    } else if let Some(p) = s.strip_prefix("sec=") {
                        Command::SetSecondaryAudio(Some(PathBuf::from(p)))
                    } else if let Some((g, o)) =
                        s.strip_prefix("secmix=").and_then(|v| v.split_once(':'))
                    {
                        match (g.parse(), o.parse()) {
                            (Ok(gain), Ok(offset_ms)) => {
                                Command::SetSecondaryMix { gain, offset_ms }
                            }
                            _ => continue,
                        }
                    } else if let Some(n) = s.strip_prefix("sub=").and_then(|v| v.parse().ok()) {
                        Command::SelectSubtitle(Some(n))
                    } else if let Some(secs) = s.strip_prefix("seek=").and_then(|v| v.parse().ok())
                    {
                        Command::Seek(Duration::from_secs(secs))
                    } else if let Some((x, y)) = s.strip_prefix("move=").and_then(xy) {
                        Command::MouseMove { x, y }
                    } else if let Some((x, y)) = s.strip_prefix("click=").and_then(xy) {
                        Command::MouseClick { x, y }
                    } else {
                        continue;
                    }
                }
            };
            engine.send(c);
        }
        std::thread::sleep(Duration::from_secs(secs.saturating_sub(elapsed)));
        drop(engine);
        let n = count.load(Ordering::Relaxed);
        println!("{n} frames in {secs}s");
        return;
    }

    // Optionally press Enter (e.g. "Play" on the top menu) after N seconds.
    match enter_at {
        Some(at) if at < secs => {
            std::thread::sleep(Duration::from_secs(at));
            println!("{:>6.2}s  pressing Enter", t0.elapsed().as_secs_f32());
            engine.send(bloom_engine::Command::Key(bloom_engine::disc::Key::Enter));
            std::thread::sleep(Duration::from_secs(secs - at));
        }
        _ => std::thread::sleep(Duration::from_secs(secs)),
    }
    drop(engine);
    let n = count.load(Ordering::Relaxed);
    println!("{n} frames in {secs}s ({:.2} fps)", n as f64 / secs as f64);
}

fn write_ppm(path: &std::path::Path, f: &bloom_media::VideoFrame) {
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    out.reserve(f.bgra.len() / 4 * 3);
    for px in f.bgra.chunks_exact(4) {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write(path, out).unwrap();
}
