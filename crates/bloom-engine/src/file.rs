//! Playing a media file (MKV, MP4…) rather than a disc: no libbluray, the
//! sink reads the file itself, and this thread turns commands into seeks
//! and reports where playback is.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use bloom_disc::{DiscInfo, Event, PlaylistInfo};

use crate::StreamSink;
use crate::engine::{Command, Emit, EngineConfig, EngineEvent, PlaybackPosition, StartMode};
use crate::engine::{POSITION_INTERVAL, RESTART_CHAPTER_AFTER, Streams};

/// What a file's position is reported under: a file has one "title"…
pub const FILE_TITLE: u32 = 1;
/// …and one "playlist".
pub const FILE_PLAYLIST: u32 = 0;
/// Once the file's been read to the end, playback has finished when the
/// clock has stood still this long.
const END_WAIT: Duration = Duration::from_millis(800);

/// `path` is a media file to play as one, not a disc: a regular file that
/// isn't a disc image.
pub fn is_media_file(path: &Path) -> bool {
    path.is_file()
        && !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso"))
}

pub(crate) fn run(
    config: EngineConfig,
    mut sink: Box<dyn StreamSink>,
    commands: Receiver<Command>,
    emit: Emit,
) -> Result<(), String> {
    let start = match config.start {
        StartMode::Resume(p) => p.time,
        _ => Duration::ZERO,
    };
    let info = sink.open_file(&config.source, start)?;
    tracing::info!(
        file = %config.source.display(),
        duration = ?info.duration,
        chapters = info.chapters.len(),
        audio = info.audio.len(),
        "file opened"
    );
    let name = info.title.clone().or_else(|| {
        config
            .source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
    });
    emit(EngineEvent::Opened(DiscInfo {
        disc_name: name,
        no_menu_support: true,
        ..DiscInfo::default()
    }));
    emit(EngineEvent::Navigation(Event::Title(FILE_TITLE)));
    let playlist = PlaylistInfo {
        playlist: FILE_PLAYLIST,
        duration: info.duration,
        chapters: info.chapters.clone(),
        clips: Vec::new(),
        angle_count: 1,
    };
    emit(EngineEvent::Playlist(playlist));
    emit(EngineEvent::Streams(Streams {
        video: Vec::new(),
        audio: info.audio.clone(),
        subtitles: info.subtitles.clone(),
    }));
    // Subtitles in a preferred language if they're to show; else off, but
    // for forced ones in your language (signs, other languages spoken), as
    // a disc shows them.
    let chosen = config.subtitles.choose(
        info.subtitles.iter().map(|s| {
            let forced = info.forced_subtitles.contains(&s.number);
            (s.number, s.language.as_str(), forced)
        }),
        &config.settings.audio_language,
    );
    select_subtitle(&emit, chosen);
    // Film time for secondary audio files.
    sink.set_timeline(Some(-info.start_pts));

    let mut paused = false;
    let mut reverse = false;
    let mut secondary_mix = (1.0f32, 0i64);
    // Where playback is when the clock can't say (just after a seek).
    let mut target = start;
    let mut chapter = None;
    // The clock and when it last moved, to tell when playback has finished.
    let mut last_pts = None;
    let mut moved = Instant::now();
    let mut last_position = Instant::now();

    let time_now = |sink: &dyn StreamSink, target: Duration| {
        sink.pts()
            .map(|pts| ticks(pts - info.start_pts))
            .unwrap_or(target)
    };

    loop {
        let cmd = match commands.recv_timeout(POSITION_INTERVAL / 2) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        for cmd in cmd
            .into_iter()
            .chain(std::iter::from_fn(|| commands.try_recv().ok()))
        {
            match cmd {
                Command::Stop => return Ok(()),
                Command::SetVolume(gain) => sink.set_volume(gain),
                Command::SetSpeed(speed) => sink.set_speed(speed),
                Command::SetReverse(on) => {
                    if on != reverse {
                        reverse = on;
                        // Carries on from where it is, the other way.
                        let now = time_now(&*sink, target);
                        sink.set_reverse(on);
                        sink.seek_file(now);
                        target = now;
                        last_pts = None;
                        moved = Instant::now();
                        if paused {
                            paused = false;
                            emit(EngineEvent::Paused(false));
                        }
                    }
                }
                Command::SetAudioDevice(device) => sink.set_audio_device(device),
                Command::SelectAudio(n) => {
                    if let Some(track) = info.audio.iter().find(|a| a.number == n) {
                        tracing::info!(n, index = track.pid, "audio stream chosen");
                        sink.select_audio(Some(track.pid));
                    }
                }
                Command::SetSecondaryAudio(path) => {
                    let result = sink.set_secondary_audio(path.as_deref());
                    if let Ok(Some(_)) = &result {
                        sink.set_secondary_mix(secondary_mix.0, secondary_mix.1);
                    }
                    emit(EngineEvent::SecondaryAudio(result));
                }
                Command::SetSecondaryMix { gain, offset_ms } => {
                    secondary_mix = (gain, offset_ms);
                    sink.set_secondary_mix(gain, offset_ms);
                }
                Command::SetPaused(p) => {
                    if p != paused {
                        paused = p;
                        sink.set_paused(p);
                        emit(EngineEvent::Paused(p));
                    }
                }
                Command::Seek(_) | Command::NextChapter | Command::PreviousChapter => {
                    let now = time_now(&*sink, target);
                    let to = match cmd {
                        Command::Seek(t) => Some(t),
                        Command::NextChapter => next_chapter(&info.chapters, now),
                        _ => Some(previous_chapter(&info.chapters, now)),
                    };
                    let Some(to) = to else { continue };
                    let to = to.min(info.duration);
                    if paused {
                        paused = false;
                        emit(EngineEvent::Paused(false));
                    }
                    sink.seek_file(to);
                    target = to;
                    last_pts = None;
                    moved = Instant::now();
                    emit_position(&emit, to);
                }
                // Disc menus, stills and titles: a file has none.
                Command::Key(_)
                | Command::MouseMove { .. }
                | Command::MouseClick { .. }
                | Command::TopMenu
                | Command::PlayTitle(_)
                | Command::ListTitles
                | Command::PlayDirect(_)
                | Command::SelectAngle(_)
                | Command::SkipStill => {}
                // Every subtitle stream's decoded: the player shows the one
                // chosen.
                Command::SelectSubtitle(n) => {
                    let n = n.filter(|n| info.subtitles.iter().any(|s| s.number == *n));
                    select_subtitle(&emit, n);
                }
            }
        }

        let pts = sink.pts();
        if pts != last_pts || paused {
            last_pts = pts;
            moved = Instant::now();
        } else if sink.file_ended() && moved.elapsed() >= END_WAIT {
            tracing::info!("file finished");
            // Stopping says so: the player decides what follows.
            emit_position(&emit, info.duration);
            return Ok(());
        }

        let now = time_now(&*sink, target);
        let at = chapter_at(&info.chapters, now);
        if at.is_some() && at != chapter {
            chapter = at;
            emit(EngineEvent::Navigation(Event::Chapter(at.unwrap_or(1))));
        }
        if last_position.elapsed() >= POSITION_INTERVAL && !paused {
            last_position = Instant::now();
            emit_position(&emit, now);
        }
    }
}

/// Say subtitle track `n` is showing (or none is), as a disc would.
fn select_subtitle(emit: &Emit, n: Option<u32>) {
    if n.is_some() {
        emit(EngineEvent::Navigation(Event::PgTextStStream(n)));
    }
    emit(EngineEvent::Navigation(Event::PgTextStEnabled(n.is_some())));
}

fn emit_position(emit: &Emit, time: Duration) {
    emit(EngineEvent::Position(PlaybackPosition {
        title: FILE_TITLE,
        playlist: FILE_PLAYLIST,
        time,
    }));
}

/// 90 kHz ticks as a duration (0 for negative).
fn ticks(t: i64) -> Duration {
    Duration::from_micros(u64::try_from(t).unwrap_or(0) * 1_000 / 90)
}

/// The chapter (1-based) playing at `t`.
fn chapter_at(chapters: &[Duration], t: Duration) -> Option<u32> {
    let n = chapters.iter().take_while(|&&c| c <= t).count();
    (n > 0).then_some(n as u32)
}

/// The start of the chapter after the one at `t`, if there is one.
fn next_chapter(chapters: &[Duration], t: Duration) -> Option<Duration> {
    chapters.iter().copied().find(|&c| c > t)
}

/// The start of the chapter at `t` if it's been playing a while, else of
/// the one before (or the start of the file).
fn previous_chapter(chapters: &[Duration], t: Duration) -> Duration {
    let mut before = chapters.iter().copied().filter(|&c| c <= t).rev();
    match before.next() {
        Some(c) if t.saturating_sub(c) > RESTART_CHAPTER_AFTER => c,
        Some(_) => before.next().unwrap_or(Duration::ZERO),
        None => Duration::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn chapters_of_a_file() {
        let chapters = [s(0), s(60), s(120)];
        assert_eq!(chapter_at(&chapters, s(30)), Some(1));
        assert_eq!(chapter_at(&chapters, s(60)), Some(2));
        assert_eq!(chapter_at(&[], s(60)), None);
        assert_eq!(next_chapter(&chapters, s(61)), Some(s(120)));
        assert_eq!(next_chapter(&chapters, s(130)), None);
        // Well into a chapter: back to its start; just into it: the one before.
        assert_eq!(previous_chapter(&chapters, s(90)), s(60));
        assert_eq!(previous_chapter(&chapters, s(61)), s(0));
        assert_eq!(previous_chapter(&chapters, s(1)), s(0));
    }

    #[test]
    fn discs_are_not_media_files() {
        let dir = std::env::temp_dir().join(format!("bloom-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (film, image) = (dir.join("film.mkv"), dir.join("disc.ISO"));
        std::fs::write(&film, b"").unwrap();
        std::fs::write(&image, b"").unwrap();
        assert!(is_media_file(&film));
        assert!(!is_media_file(&image));
        assert!(!is_media_file(&dir), "a folder (BDMV) isn't");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
