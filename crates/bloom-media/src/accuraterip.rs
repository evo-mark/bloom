//! AccurateRip: checking a rip against the checksums of other people's
//! rips of the same disc.
//!
//! A disc's record is found by IDs made from its table of contents. It
//! holds, for each pressing seen, each track's checksum and how many rips
//! agreed on it (the confidence). A track's checksum only matches once the
//! drive's read offset is corrected: every drive reads a fixed number of
//! samples early or late, found by trying offsets against the record
//! ([`find_offset`]).
//!
//! Two checksums are in use: v1 and v2 (which also counts the high bits of
//! each product). A record may hold either, so a rip's are compared with
//! both.

use crate::cd::Toc;

/// Samples (per channel) in a sector.
pub const SECTOR_SAMPLES: usize = 588;
/// The first and last tracks' checksums leave out their outer five
/// sectors (less one sample at the start), where drives disagree.
const SKIPPED: u32 = 5 * SECTOR_SAMPLES as u32;

/// The address of the disc's record.
pub fn url(toc: &Toc) -> String {
    let (id1, id2) = ids(toc);
    let audio = toc.audio_tracks().len();
    format!(
        "http://www.accuraterip.com/accuraterip/{:x}/{:x}/{:x}/dBAR-{audio:03}-{id1:08x}-{id2:08x}-{:08x}.bin",
        id1 & 0xF,
        (id1 >> 4) & 0xF,
        (id1 >> 8) & 0xF,
        toc.cddb_id()
    )
}

/// The disc's two AccurateRip IDs: sums of where its audio tracks start
/// (and where the audio ends), plainly and weighted by track number.
/// An Enhanced CD's data session isn't counted (but is in the CDDB ID).
fn ids(toc: &Toc) -> (u32, u32) {
    let (tracks, lead_out) = toc.counted();
    let audio: Vec<_> = tracks.iter().filter(|t| t.audio).collect();
    let mut id1 = 0u32;
    let mut id2 = 0u32;
    for (i, track) in audio.iter().enumerate() {
        id1 = id1.wrapping_add(track.start);
        id2 = id2.wrapping_add(track.start.max(1).wrapping_mul(i as u32 + 1));
    }
    id1 = id1.wrapping_add(lead_out);
    id2 = id2.wrapping_add(lead_out.wrapping_mul(audio.len() as u32 + 1));
    (id1, id2)
}

/// One pressing's checksums, by track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pressing {
    pub tracks: Vec<TrackSums>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackSums {
    /// How many rips agreed.
    pub confidence: u8,
    pub checksum: u32,
}

/// The pressings in a record (a `dBAR-….bin` file) for `toc`'s disc.
pub fn parse(record: &[u8], toc: &Toc) -> Vec<Pressing> {
    let (id1, id2) = ids(toc);
    let cddb = toc.cddb_id();
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let mut pressings = Vec::new();
    let mut rest = record;
    while rest.len() >= 13 {
        let count = usize::from(rest[0]);
        let size = 13 + count * 9;
        if rest.len() < size {
            break;
        }
        let ours = u32_at(rest, 1) == id1 && u32_at(rest, 5) == id2 && u32_at(rest, 9) == cddb;
        if ours {
            let tracks = (0..count)
                .map(|t| {
                    let at = 13 + t * 9;
                    TrackSums {
                        confidence: rest[at],
                        checksum: u32_at(rest, at + 1),
                    }
                })
                .collect();
            pressings.push(Pressing { tracks });
        }
        rest = &rest[size..];
    }
    pressings
}

/// How well track `index` (its v1 and v2 checksums) matches the record:
/// the highest confidence among the pressings it matches, `None` if none.
pub fn confidence(pressings: &[Pressing], index: usize, sums: Checksums) -> Option<u32> {
    pressings
        .iter()
        .filter_map(|p| p.tracks.get(index))
        .filter(|t| t.checksum == sums.v1 || t.checksum == sums.v2)
        .map(|t| u32::from(t.confidence))
        .max()
}

/// A track's checksums.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Checksums {
    pub v1: u32,
    pub v2: u32,
}

/// Works out a track's checksums from its samples, as they're ripped.
#[derive(Debug, Clone)]
pub struct Checksum {
    /// The next sample's position in the track, from 1.
    position: u32,
    start: u32,
    end: u32,
    low: u32,
    high: u32,
}

impl Checksum {
    /// For a track of `samples` samples; `first` and `last`: the disc's
    /// first or last track.
    pub fn new(samples: u32, first: bool, last: bool) -> Self {
        Self {
            position: 1,
            start: if first { SKIPPED - 1 } else { 0 },
            end: if last {
                samples.saturating_sub(SKIPPED)
            } else {
                samples
            },
            low: 0,
            high: 0,
        }
    }

    /// The next of the track's samples (16-bit stereo, little-endian).
    pub fn push(&mut self, pcm: &[u8]) {
        for sample in pcm.chunks_exact(4) {
            let value = u32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
            if self.position >= self.start && self.position <= self.end {
                let product = u64::from(value) * u64::from(self.position);
                self.low = self.low.wrapping_add(product as u32);
                self.high = self.high.wrapping_add((product >> 32) as u32);
            }
            self.position = self.position.wrapping_add(1);
        }
    }

    pub fn sums(&self) -> Checksums {
        Checksums {
            v1: self.low,
            v2: self.low.wrapping_add(self.high),
        }
    }
}

/// The read offset (in samples) at which a track's v1 checksum is one of
/// `wanted`. `samples` holds the track's samples (as `u32`s) with `most`
/// more either side, as the drive read them; the track is `len` long and
/// neither the disc's first nor last. Offsets from `-most` to `most` are
/// tried, each from the last in a step.
pub fn find_offset(samples: &[u32], most: usize, len: usize, wanted: &[u32]) -> Option<i32> {
    if samples.len() < len + 2 * most || len == 0 {
        return None;
    }
    let mut sum = 0u32;
    let mut plain = 0u32;
    for (m, &x) in samples[..len].iter().enumerate() {
        sum = sum.wrapping_add(x.wrapping_mul(m as u32 + 1));
        plain = plain.wrapping_add(x);
    }
    for k in 0..=2 * most {
        if wanted.contains(&sum) {
            return Some(k as i32 - most as i32);
        }
        if k == 2 * most {
            break;
        }
        // One sample on: everything's weight falls by one, the sample
        // leaving drops out, and the one arriving comes in at the end.
        let (leaving, arriving) = (samples[k], samples[k + len]);
        sum = sum
            .wrapping_sub(plain)
            .wrapping_add(arriving.wrapping_mul(len as u32));
        plain = plain.wrapping_sub(leaving).wrapping_add(arriving);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cd::TocEntry;

    fn pcm(samples: &[u32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn noise(n: usize) -> Vec<u32> {
        let mut x = 0x1234_5678u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x
            })
            .collect()
    }

    #[test]
    fn checksums_count_each_sample_by_its_position() {
        let mut sum = Checksum::new(3, false, false);
        sum.push(&pcm(&[1, 2, 3]));
        assert_eq!(sum.sums().v1, 1 + 4 + 9);
        // v2 adds the high halves: 0x8000_0000 × 2 = 1 << 32.
        let mut sum = Checksum::new(2, false, false);
        sum.push(&pcm(&[0, 0x8000_0000]));
        assert_eq!(sum.sums(), Checksums { v1: 0, v2: 1 });
    }

    #[test]
    fn first_and_last_tracks_leave_out_their_ends() {
        let samples = vec![1u32; 10_000];
        let mut first = Checksum::new(10_000, true, false);
        first.push(&pcm(&samples));
        // Positions 2939 to 10000.
        let expected: u64 = (2939..=10_000u64).sum();
        assert_eq!(first.sums().v1, expected as u32);
        let mut last = Checksum::new(10_000, false, true);
        last.push(&pcm(&samples));
        let expected: u64 = (1..=10_000 - 2940u64).sum();
        assert_eq!(last.sums().v1, expected as u32);
    }

    #[test]
    fn finds_the_read_offset() {
        let (most, len) = (50, 1000);
        let disc = noise(len + 2 * most);
        // The track as it really is: 17 samples on from where the drive
        // says it starts.
        let real = &disc[most + 17..most + 17 + len];
        let mut sum = Checksum::new(len as u32, false, false);
        sum.push(&pcm(real));
        let wanted = [12345, sum.sums().v1];
        assert_eq!(find_offset(&disc, most, len, &wanted), Some(17));
        assert_eq!(find_offset(&disc, most, len, &[1, 2]), None);
    }

    #[test]
    fn reads_records() {
        let toc = Toc {
            tracks: vec![
                TocEntry {
                    number: 1,
                    start: 0,
                    audio: true,
                },
                TocEntry {
                    number: 2,
                    start: 14_490,
                    audio: true,
                },
            ],
            lead_out: 29_822,
        };
        let (id1, id2) = ids(&toc);
        assert_eq!(id1, 14_490 + 29_822);
        assert_eq!(id2, 1 + 14_490 * 2 + 29_822 * 3);
        let mut record = Vec::new();
        for (ours, confidence) in [(false, 9u8), (true, 4)] {
            record.push(2);
            record.extend((if ours { id1 } else { 7 }).to_le_bytes());
            record.extend(id2.to_le_bytes());
            record.extend(toc.cddb_id().to_le_bytes());
            for checksum in [0xAAAA_AAAAu32, 0xBBBB_BBBB] {
                record.push(confidence);
                record.extend(checksum.to_le_bytes());
                record.extend(0u32.to_le_bytes());
            }
        }
        let pressings = parse(&record, &toc);
        assert_eq!(pressings.len(), 1);
        let sums = Checksums {
            v1: 1,
            v2: 0xBBBB_BBBB,
        };
        assert_eq!(confidence(&pressings, 1, sums), Some(4));
        assert_eq!(confidence(&pressings, 0, sums), None);
        assert!(url(&toc).contains(&format!("dBAR-002-{id1:08x}-{id2:08x}-")));
    }
}
