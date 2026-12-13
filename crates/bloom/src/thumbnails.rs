//! Seek-bar preview thumbnails.
//!
//! A worker thread opens its own libbluray handle on the disc (separate
//! from the playing engine's), selects the playing playlist, and for each
//! request seeks there, reads a little of the stream and decodes the first
//! key frame. Only the newest request is served: while the pointer sweeps
//! the bar, requests it has already passed are skipped.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use bloom_disc::{ALIGNED_UNIT_SIZE, Disc, ReadOutcome};
use bloom_media::VideoFrame;

/// Decoded thumbnail width in pixels (shown at half that on HiDPI).
pub const WIDTH: u32 = 320;
/// Stream read after a seek before the first decode attempt. A key frame
/// sits at every seek point, so this is normally plenty.
const FIRST_READ: usize = ALIGNED_UNIT_SIZE * 512; // 3 MB
/// Read this much in total before giving up on a position.
const MAX_READ: usize = ALIGNED_UNIT_SIZE * 2048; // 12 MB
/// Reads that return no data (events) before giving up.
const MAX_IDLE_READS: usize = 64;

pub struct Thumbnailer {
    playlist: u32,
    requests: Sender<Duration>,
}

impl Thumbnailer {
    /// Start a worker for `playlist` of the disc at `source`. Results go to
    /// `on_result` (`None` if that position couldn't be decoded). Returns
    /// `None` for physical drives, where a second reader would make the
    /// drive seek back and forth under the playing film.
    pub fn start(
        source: &Path,
        keydb: Option<PathBuf>,
        playlist: u32,
        on_result: impl Fn(Duration, Option<VideoFrame>) + Send + 'static,
    ) -> Option<Self> {
        // Not from a drive (it'd seek back and forth under the film), nor a
        // DVD (libbluray can't read one).
        if !(source.is_dir() || source.is_file()) || bloom_dvd::is_dvd(source) {
            return None;
        }
        let source = source.to_path_buf();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("bloom-thumbs".into())
            .spawn(move || run(&source, keydb.as_deref(), playlist, rx, on_result))
            .ok()?;
        Some(Self {
            playlist,
            requests: tx,
        })
    }

    /// Start a worker for the media file at `path` (seen as playlist
    /// `playlist`). Results go to `on_result`, as for discs.
    pub fn start_file(
        path: &Path,
        playlist: u32,
        on_result: impl Fn(Duration, Option<VideoFrame>) + Send + 'static,
    ) -> Option<Self> {
        let path = path.to_path_buf();
        let (tx, rx) = mpsc::channel::<Duration>();
        std::thread::Builder::new()
            .name("bloom-thumbs".into())
            .spawn(move || {
                let mut file = None;
                while let Ok(mut time) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        time = newer;
                    }
                    if file.is_none() {
                        file = bloom_media::FileThumbnails::open(&path);
                    }
                    let Some(f) = file.as_mut() else {
                        tracing::warn!(file = %path.display(), "thumbnails unavailable");
                        on_result(time, None);
                        return;
                    };
                    on_result(time, f.grab(time, WIDTH));
                }
            })
            .ok()?;
        Some(Self {
            playlist,
            requests: tx,
        })
    }

    pub fn playlist(&self) -> u32 {
        self.playlist
    }

    /// Ask for the frame at `time` (playlist time).
    pub fn request(&self, time: Duration) {
        let _ = self.requests.send(time);
    }
}

fn run(
    source: &Path,
    keydb: Option<&Path>,
    playlist: u32,
    requests: Receiver<Duration>,
    on_result: impl Fn(Duration, Option<VideoFrame>),
) {
    let mut disc: Option<Disc> = None;
    // Ends when the Thumbnailer is dropped (its sender closes).
    while let Ok(mut time) = requests.recv() {
        while let Ok(newer) = requests.try_recv() {
            time = newer;
        }
        if disc.is_none() {
            match Disc::open(source, keydb).and_then(|mut d| d.play_playlist(playlist).map(|()| d))
            {
                Ok(d) => disc = Some(d),
                Err(e) => {
                    tracing::warn!(error = %e, "thumbnails unavailable");
                    on_result(time, None);
                    return;
                }
            }
        }
        let disc = disc.as_mut().expect("opened above");
        let frame = grab(disc, time);
        if frame.is_none() {
            tracing::debug!(?time, "no thumbnail");
        }
        on_result(time, frame);
    }
}

/// Seek to `time` and decode the first frame there.
fn grab(disc: &mut Disc, time: Duration) -> Option<VideoFrame> {
    disc.seek_time(time).ok()?;
    let mut ts = Vec::with_capacity(FIRST_READ);
    let mut idle = 0;
    for target in [FIRST_READ, MAX_READ] {
        let mut ended = false;
        while ts.len() < target {
            let start = ts.len();
            ts.resize(start + ALIGNED_UNIT_SIZE * 32, 0);
            match disc.read(&mut ts[start..]) {
                Ok(ReadOutcome::Data(n)) => ts.truncate(start + n),
                Ok(ReadOutcome::Event(_)) => {
                    ts.truncate(start);
                    idle += 1;
                }
                Ok(ReadOutcome::Empty) | Err(_) => {
                    ts.truncate(start);
                    ended = true;
                }
            }
            if ended || idle > MAX_IDLE_READS {
                ended = true;
                break;
            }
        }
        if let Some(frame) = bloom_media::thumbnail(ts.clone(), WIDTH) {
            return Some(frame);
        }
        if ended {
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a disc: `BLOOM_TEST_DISC=/path/to/disc cargo test -p bloom
    /// thumbnails -- --ignored --nocapture`. Writes PNGs to
    /// `$BLOOM_TEST_OUT` (if set) to look at.
    #[test]
    #[ignore]
    fn grabs_frames_from_a_disc() {
        let source = PathBuf::from(std::env::var("BLOOM_TEST_DISC").expect("BLOOM_TEST_DISC"));
        let mut disc = Disc::open(&source, None).unwrap();
        let title = disc
            .titles(bloom_disc::TitleFilter::Relevant, Duration::from_secs(600))
            .into_iter()
            .max_by_key(|t| t.duration)
            .expect("a feature-length title");
        disc.play_playlist(title.playlist).unwrap();
        let out = std::env::var_os("BLOOM_TEST_OUT").map(PathBuf::from);
        for i in 1..=8u32 {
            let t = title.duration * i / 9;
            let started = std::time::Instant::now();
            let frame = grab(&mut disc, t).expect("a frame");
            println!(
                "{t:?}: {}x{} in {:?}",
                frame.width,
                frame.height,
                started.elapsed()
            );
            if let Some(dir) = &out {
                let mut rgba = frame.bgra.clone();
                rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                image::RgbaImage::from_raw(frame.width, frame.height, rgba)
                    .unwrap()
                    .save(dir.join(format!("thumb{i}.png")))
                    .unwrap();
            }
        }
    }
}
