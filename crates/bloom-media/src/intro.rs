//! Finding a TV episode's opening titles, for "Skip Intro".
//!
//! A chapter called "Intro" or "Opening" says where it is outright
//! ([`intro_chapter`]). Otherwise two episodes of the same show are
//! compared: the start of each is fingerprinted by ear (Chromaprint,
//! [`fingerprint`]) and the longest stretch of sound they share, of a
//! plausible length for titles, is taken to be the intro in both
//! ([`shared_intro`]). Recaps and cold opens differ from episode to
//! episode, so they aren't mistaken for it.

use std::path::Path;
use std::time::Duration;

use ffmpeg::media;
use ffmpeg_next as ffmpeg;
use rusty_chromaprint::{Configuration, Fingerprinter, match_fingerprints};

use crate::audio::OutputFormat;
use crate::audio_decode::Resampler;
use crate::decode::to_90k;
use crate::file::{start_pts, ticks};

/// Shorter than this, a shared sound is a logo or a jingle, not titles
/// (some shows' are barely longer).
const MIN_INTRO: Duration = Duration::from_secs(10);
/// Longer than this, it's not titles either (or it's the same episode).
const MAX_INTRO: Duration = Duration::from_secs(150);
/// The most of an episode's start that's listened to.
const MAX_SEARCH: Duration = Duration::from_secs(10 * 60);
/// A chapter longer than this isn't an intro, whatever it's called.
const MAX_CHAPTER: Duration = Duration::from_secs(5 * 60);
/// Shared stretches this close together are one (a line spoken over the
/// titles in one episode splits them).
const JOIN_GAP: Duration = Duration::from_secs(3);

/// Where an intro starts and ends, in file time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: Duration,
    pub end: Duration,
}

impl Span {
    pub fn len(&self) -> Duration {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len().is_zero()
    }
}

/// An episode's start, fingerprinted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Print {
    /// Where the first item begins, in file time (audio can start after
    /// the file does).
    pub offset: Duration,
    pub items: Vec<u32>,
}

fn config() -> Configuration {
    Configuration::preset_test2()
}

/// The chapter named as the intro ("Intro", "Opening", "Opening
/// Credits", "OP"…), if the file has one of a believable length.
pub fn intro_chapter(path: &Path) -> Option<Span> {
    ffmpeg::init().ok()?;
    let input = ffmpeg::format::input(path).ok()?;
    let start_pts = start_pts(&input);
    input.chapters().find_map(|c| {
        let title = c.metadata().get("title")?.to_string();
        if !is_intro_title(&title) {
            return None;
        }
        let at = |t: i64| ticks(to_90k(t, c.time_base()) - start_pts);
        let span = Span {
            start: at(c.start()),
            end: at(c.end()),
        };
        (!span.is_empty() && span.len() <= MAX_CHAPTER).then_some(span)
    })
}

fn is_intro_title(title: &str) -> bool {
    let title = title.trim().to_lowercase();
    title == "op"
        || title.starts_with("intro")
        || title.starts_with("opening")
        || title.contains("title sequence")
        || title.contains("main title")
}

/// How much of an episode `duration` long is listened to: the first
/// third, as a cold open can run for several minutes.
fn search_length(duration: Duration) -> Duration {
    (duration / 3).clamp(Duration::from_secs(3 * 60), MAX_SEARCH)
}

/// Fingerprints the start of `path`'s main audio (see [`search_length`]).
/// Reads that much of the file, video and all (a couple of seconds for an
/// episode), so run it off the UI thread.
pub fn fingerprint(path: &Path) -> Result<Print, String> {
    ffmpeg::init().map_err(|e| e.to_string())?;
    let mut input = ffmpeg::format::input(path).map_err(|e| e.to_string())?;
    let start_pts = start_pts(&input);
    let within = match u64::try_from(input.duration()) {
        Ok(us) if us > 0 => search_length(Duration::from_micros(us)),
        _ => MAX_SEARCH,
    };
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or("no audio in this file")?;
    let index = stream.index();
    let time_base = stream.time_base();
    let mut decoder = ffmpeg::codec::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().audio())
        .map_err(|e| e.to_string())?;
    let config = config();
    let mono = OutputFormat {
        rate: config.sample_rate(),
        channels: 1,
    };
    let mut printer = Fingerprinter::new(&config);
    printer.start(mono.rate, 1).map_err(|e| format!("{e:?}"))?;
    let mut resampler = Resampler::default();
    let mut frame = ffmpeg::frame::Audio::empty();
    let mut offset = None;
    let mut drain = |decoder: &mut ffmpeg::decoder::Audio, printer: &mut Fingerprinter| {
        while decoder.receive_frame(&mut frame).is_ok() {
            if let Ok(samples) = resampler.run(&mut frame, mono) {
                let pcm: Vec<i16> = samples
                    .iter()
                    .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
                    .collect();
                printer.consume(&pcm);
            }
        }
    };
    let limit = to_90k(within.as_millis() as i64, ffmpeg::Rational::new(1, 1000));
    for (packet_stream, packet) in input.packets() {
        if packet_stream.index() != index {
            continue;
        }
        let at = packet.pts().map(|p| to_90k(p, time_base) - start_pts);
        if offset.is_none() {
            offset = Some(at.unwrap_or(0).max(0));
        }
        if at.is_some_and(|t| t > limit) {
            break;
        }
        if decoder.send_packet(&packet).is_ok() {
            drain(&mut decoder, &mut printer);
        }
    }
    let _ = decoder.send_eof();
    drain(&mut decoder, &mut printer);
    printer.finish();
    Ok(Print {
        offset: ticks(offset.unwrap_or(0)),
        items: printer.fingerprint().to_vec(),
    })
}

/// The intro two episodes share: where it is in `a`, and in `b`.
pub fn shared_intro(a: &Print, b: &Print) -> Option<(Span, Span)> {
    let config = config();
    let item = config.item_duration_in_seconds();
    let segments = match_fingerprints(&a.items, &b.items, &config).ok()?;
    let at = |offset: Duration, items: usize| offset + Duration::from_secs_f32(item * items as f32);
    let mut spans: Vec<(Span, Span)> = segments
        .iter()
        .map(|s| {
            (
                Span {
                    start: at(a.offset, s.offset1),
                    end: at(a.offset, s.offset1 + s.items_count),
                },
                Span {
                    start: at(b.offset, s.offset2),
                    end: at(b.offset, s.offset2 + s.items_count),
                },
            )
        })
        .collect();
    spans.sort_by_key(|(a, _)| a.start);
    longest_intro(&join(spans))
}

/// Neighbouring stretches (in both episodes) merged into one.
fn join(spans: Vec<(Span, Span)>) -> Vec<(Span, Span)> {
    let mut joined: Vec<(Span, Span)> = Vec::new();
    for (a, b) in spans {
        if let Some((la, lb)) = joined.last_mut()
            && a.start <= la.end + JOIN_GAP
            && b.start <= lb.end + JOIN_GAP
        {
            la.end = la.end.max(a.end);
            lb.end = lb.end.max(b.end);
            continue;
        }
        joined.push((a, b));
    }
    joined
}

fn longest_intro(spans: &[(Span, Span)]) -> Option<(Span, Span)> {
    spans
        .iter()
        .filter(|(a, _)| (MIN_INTRO..=MAX_INTRO).contains(&a.len()))
        .max_by_key(|(a, _)| a.len())
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(start: u64, end: u64) -> Span {
        Span {
            start: Duration::from_secs(start),
            end: Duration::from_secs(end),
        }
    }

    #[test]
    fn knows_intro_chapters() {
        for t in ["Intro", "Opening Credits", "OP", " opening ", "Main Titles"] {
            assert!(is_intro_title(t), "{t}");
        }
        for t in ["Chapter 2", "Prologue", "Ending", "Topic"] {
            assert!(!is_intro_title(t), "{t}");
        }
    }

    #[test]
    fn joins_split_titles_and_keeps_plausible_lengths() {
        // Titles split by a line spoken over them in one episode, a logo
        // before them, and the same episode twice (far too long).
        let spans = vec![
            (s(0, 5), s(0, 5)),
            (s(60, 80), s(95, 115)),
            (s(82, 100), s(116, 135)),
        ];
        let joined = join(spans);
        assert_eq!(joined.len(), 2);
        assert_eq!(longest_intro(&joined), Some((s(60, 100), s(95, 135))));
        assert_eq!(longest_intro(&[(s(0, 600), s(0, 600))]), None);
    }

    /// `BLOOM_INTRO_A=… BLOOM_INTRO_B=… cargo test -p bloom-media real_episodes -- --ignored --nocapture`
    #[test]
    #[ignore = "needs two episodes of a show"]
    fn real_episodes() {
        let (Ok(a), Ok(b)) = (
            std::env::var("BLOOM_INTRO_A"),
            std::env::var("BLOOM_INTRO_B"),
        ) else {
            panic!("set BLOOM_INTRO_A and BLOOM_INTRO_B");
        };
        let started = std::time::Instant::now();
        let (a, b) = (
            fingerprint(Path::new(&a)).unwrap(),
            fingerprint(Path::new(&b)).unwrap(),
        );
        println!("fingerprinted in {:?}", started.elapsed());
        let config = config();
        for s in match_fingerprints(&a.items, &b.items, &config).unwrap() {
            println!(
                "  {:.1}–{:.1} / {:.1}–{:.1} score {:.2}",
                s.start1(&config),
                s.end1(&config),
                s.start2(&config),
                s.end2(&config),
                s.score
            );
        }
        println!("intro: {:?}", shared_intro(&a, &b));
    }

    #[test]
    fn listens_to_a_third_within_bounds() {
        let min = Duration::from_secs;
        assert_eq!(search_length(min(22 * 60)), min(22 * 60 / 3));
        assert_eq!(search_length(min(6 * 60)), min(3 * 60));
        assert_eq!(search_length(min(90 * 60)), MAX_SEARCH);
    }
}
