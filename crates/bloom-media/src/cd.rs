//! Audio CDs: the table of contents (read from the drive with the kernel's
//! CD-ROM ioctls), the disc's MusicBrainz ID, tracks to play, and ripping
//! tracks to FLAC.
//!
//! Audio is read through FFmpeg's `libcdio` input (libavdevice), which
//! gives the whole disc as one stream of 16-bit stereo PCM, a sector
//! (1/75 s, 588 samples) a packet, timed in sectors from the disc's
//! start. Ripping can turn on libcdio-paranoia's error correction;
//! playing doesn't (a click is better than a stall).

use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;

use crate::accuraterip::{self, Checksum, Checksums, Pressing, SECTOR_SAMPLES};
use ffmpeg::format::context::Input;
use ffmpeg::{ChannelLayout, Dictionary, codec, format};
use ffmpeg_next as ffmpeg;

/// Sectors a second.
pub const SECTORS_PER_SEC: u32 = 75;
/// Bytes of audio in a sector: 588 stereo 16-bit samples.
pub(crate) const SECTOR_BYTES: usize = 2352;
const RATE: i32 = 44_100;
/// The gap the Red Book leaves between an Enhanced CD's audio and its data
/// session (in sectors), left out of the last audio track.
const SESSION_GAP: u32 = 11_400;
/// The two seconds before the first track, which MusicBrainz counts.
const PREGAP: u32 = 150;

/// What's on a disc: every track, audio or data, and where the last ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toc {
    pub tracks: Vec<TocEntry>,
    /// The sector after the last track.
    pub lead_out: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TocEntry {
    pub number: u8,
    /// Its first sector (LBA).
    pub start: u32,
    pub audio: bool,
}

/// An audio track, to play or rip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CdTrack {
    pub number: u8,
    /// Its first sector.
    pub start: u32,
    pub sectors: u32,
}

impl CdTrack {
    pub fn duration(&self) -> Duration {
        Duration::from_millis(u64::from(self.sectors) * 1000 / u64::from(SECTORS_PER_SEC))
    }
}

impl Toc {
    /// The tracks MusicBrainz counts: all but an Enhanced CD's data
    /// session at the end.
    pub(crate) fn counted(&self) -> (&[TocEntry], u32) {
        let mut tracks = self.tracks.as_slice();
        let mut lead_out = self.lead_out;
        while let Some((last, rest)) = tracks.split_last() {
            if last.audio || rest.is_empty() {
                break;
            }
            lead_out = last.start.saturating_sub(SESSION_GAP);
            tracks = rest;
        }
        (tracks, lead_out)
    }

    /// The audio tracks, each running to the next track (or the end of the
    /// audio).
    pub fn audio_tracks(&self) -> Vec<CdTrack> {
        let (counted, lead_out) = self.counted();
        counted
            .iter()
            .enumerate()
            .filter(|(_, t)| t.audio)
            .map(|(i, t)| {
                let end = counted.get(i + 1).map_or(lead_out, |next| {
                    if next.audio {
                        next.start
                    } else {
                        next.start.saturating_sub(SESSION_GAP)
                    }
                });
                CdTrack {
                    number: t.number,
                    start: t.start,
                    sectors: end.saturating_sub(t.start),
                }
            })
            .collect()
    }

    /// The disc's CDDB (freedb) ID: every track, data too.
    pub fn cddb_id(&self) -> u32 {
        let secs = |lba: u32| (lba + PREGAP) / SECTORS_PER_SEC;
        let digits = |mut n: u32| {
            let mut sum = 0;
            while n > 0 {
                sum += n % 10;
                n /= 10;
            }
            sum
        };
        let n: u32 = self.tracks.iter().map(|t| digits(secs(t.start))).sum();
        let first = self.tracks.first().map_or(0, |t| secs(t.start));
        let length = secs(self.lead_out).saturating_sub(first);
        ((n % 0xff) << 24) | (length << 8) | self.tracks.len() as u32
    }

    /// The disc's MusicBrainz disc ID (as libdiscid makes it).
    pub fn musicbrainz_id(&self) -> String {
        use std::fmt::Write;
        let (tracks, lead_out) = self.counted();
        let (Some(first), Some(last)) = (tracks.first(), tracks.last()) else {
            return String::new();
        };
        let mut text = format!(
            "{:02X}{:02X}{:08X}",
            first.number,
            last.number,
            lead_out + PREGAP
        );
        for n in 1..=99u8 {
            let offset = tracks
                .iter()
                .find(|t| t.number == n)
                .map_or(0, |t| t.start + PREGAP);
            let _ = write!(text, "{offset:08X}");
        }
        let digest = sha1_smol::Sha1::from(text.as_bytes()).digest().bytes();
        base64::engine::general_purpose::STANDARD
            .encode(digest)
            .replace('+', ".")
            .replace('/', "_")
            .replace('=', "-")
    }
}

/// `struct cdrom_tochdr`.
#[repr(C)]
#[derive(Default)]
struct TocHeader {
    first: u8,
    last: u8,
}

/// `struct cdrom_tocentry`, asking for the address as an LBA.
#[repr(C)]
#[derive(Default)]
struct TocEntryRaw {
    track: u8,
    /// `cdte_adr:4` (low bits), `cdte_ctrl:4`.
    adr_ctrl: u8,
    format: u8,
    lba: i32,
    datamode: u8,
}

const CDROMREADTOCHDR: libc::c_ulong = 0x5305;
const CDROMREADTOCENTRY: libc::c_ulong = 0x5306;
const CDROM_LBA: u8 = 0x01;
const CDROM_LEADOUT: u8 = 0xAA;
/// The control bit for a data track.
const CDROM_DATA_TRACK: u8 = 0x04;

/// The table of contents of the disc in `device`. Quick: the drive keeps
/// it, so nothing's read from the disc.
pub fn read_toc(device: &Path) -> Result<Toc, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(device)
        .map_err(|e| e.to_string())?;
    let fd = file.as_raw_fd();
    let mut header = TocHeader::default();
    // SAFETY: the request's argument is a `cdrom_tochdr`.
    if unsafe { libc::ioctl(fd, CDROMREADTOCHDR as _, &mut header) } < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let entry = |track: u8| -> Result<TocEntryRaw, String> {
        let mut raw = TocEntryRaw {
            track,
            format: CDROM_LBA,
            ..Default::default()
        };
        // SAFETY: the request's argument is a `cdrom_tocentry`.
        if unsafe { libc::ioctl(fd, CDROMREADTOCENTRY as _, &mut raw) } < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(raw)
    };
    let mut tracks = Vec::new();
    for number in header.first..=header.last {
        let raw = entry(number)?;
        tracks.push(TocEntry {
            number,
            start: raw.lba.max(0) as u32,
            audio: (raw.adr_ctrl >> 4) & CDROM_DATA_TRACK == 0,
        });
    }
    let lead_out = entry(CDROM_LEADOUT)?.lba.max(0) as u32;
    drop(file);
    Ok(Toc { tracks, lead_out })
}

/// The path a CD track is played by: the drive, and the track number.
pub fn track_path(device: &Path, number: u8) -> PathBuf {
    PathBuf::from(format!("{}#track={number}", device.display()))
}

/// The drive and track number of a [`track_path`].
pub fn parse_track_path(path: &Path) -> Option<(PathBuf, u8)> {
    let text = path.to_str()?;
    let (device, number) = text.rsplit_once("#track=")?;
    Some((PathBuf::from(device), number.parse().ok()?))
}

/// The drive's audio, from the start of the disc, as one PCM stream.
/// `paranoia`: libcdio-paranoia's error correction (slow; for ripping).
pub(crate) fn open_input(device: &Path, paranoia: bool) -> Result<Input, String> {
    static DEVICES: Once = Once::new();
    ffmpeg::init().map_err(|e| e.to_string())?;
    DEVICES.call_once(ffmpeg::device::register_all);
    // SAFETY: a static, NUL-terminated name; FFmpeg's demuxers are static.
    let found = unsafe { ffmpeg::ffi::av_find_input_format(c"libcdio".as_ptr()) };
    if found.is_null() {
        return Err("this FFmpeg can't read CDs (no libcdio input)".into());
    }
    // SAFETY: a demuxer FFmpeg gave out, which lives as long as it does.
    let input_format = unsafe { format::Input::wrap(found as *mut _) };
    let mut options = Dictionary::new();
    options.set(
        "paranoia_mode",
        if paranoia {
            "verify+overlap"
        } else {
            "disable"
        },
    );
    match format::open_with(device, &ffmpeg::Format::Input(input_format), options) {
        Ok(format::context::Context::Input(input)) => Ok(input),
        Ok(_) => Err("not an input".into()),
        Err(e) => Err(format!("can't read the CD: {e}")),
    }
}

/// Move `input` (from [`open_input`]) to `sector`.
pub(crate) fn seek(input: &mut Input, sector: u32) -> Result<(), String> {
    // In microseconds: FFmpeg turns it back into sectors.
    let ts = i64::from(sector) * 1_000_000 / i64::from(SECTORS_PER_SEC);
    input.seek(ts, ..ts + 1).map_err(|e| format!("seek: {e}"))
}

/// A track to rip, and the file to write.
#[derive(Debug, Clone)]
pub struct Rip {
    pub track: CdTrack,
    pub out: PathBuf,
    /// The disc's first or last audio track (whose checksums leave out
    /// their ends).
    pub first: bool,
    pub last: bool,
}

/// What ripped tracks are written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioFormat {
    /// FLAC: lossless.
    #[default]
    Flac,
    /// MP3 at a constant 320 kbit/s.
    Mp3Cbr320,
    /// MP3 at LAME's best variable bit rate (V0, around 245 kbit/s).
    Mp3V0,
}

impl AudioFormat {
    /// The files' extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3Cbr320 | Self::Mp3V0 => "mp3",
        }
    }
}

/// How tracks are ripped.
#[derive(Debug, Clone, Copy, Default)]
pub struct RipOptions {
    /// With libcdio-paranoia's error correction.
    pub secure: bool,
    pub format: AudioFormat,
    /// The drive's read offset, in samples: how far on from where the
    /// drive says a track starts it really does (AccurateRip's figure).
    pub offset: i32,
}

/// Rip `tracks` from `device` (to FLAC or MP3), one after another, calling
/// `progress` with the track being ripped (an index into `tracks`) and how
/// far through it is (0..=1), and `finished` with each (and its
/// AccurateRip checksums) once its file is in place. Each file is written
/// beside its place and moved in once it's whole. Stops (leaving nothing
/// half-written) if `cancel` is set. Slow: not on the UI thread.
pub fn rip(
    device: &Path,
    options: RipOptions,
    tracks: &[Rip],
    progress: &mut dyn FnMut(usize, f32),
    finished: &mut dyn FnMut(usize, Checksums),
    cancel: &AtomicBool,
) -> Result<(), String> {
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    // Past the last track's end (and before the disc's start) the drive
    // has nothing: an offset reads silence there.
    let end = tracks
        .iter()
        .filter(|r| r.last)
        .map(|r| r.track.start + r.track.sectors)
        .min()
        .unwrap_or(u32::MAX);
    let mut reader = DiscReader::open(device, options.secure, end)?;
    for (i, rip) in tracks.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if let Some(dir) = rip.out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let part = rip
            .out
            .with_extension(format!("{}.part", options.format.extension()));
        let result = rip_track(
            &mut reader,
            rip,
            options,
            &part,
            &mut |f| progress(i, f),
            cancel,
        )
        .and_then(|sums| {
            std::fs::rename(&part, &rip.out).map_err(|e| e.to_string())?;
            Ok(sums)
        });
        match result {
            Ok(sums) => finished(i, sums),
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(e);
            }
        }
    }
    Ok(())
}

fn rip_track(
    reader: &mut DiscReader,
    rip: &Rip,
    options: RipOptions,
    out: &Path,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Checksums, String> {
    let offset = options.offset;
    let mut file = AudioWriter::create(out, options.format)?;
    let samples = rip.track.sectors as usize * SECTOR_SAMPLES;
    let mut sum = Checksum::new(samples as u32, rip.first, rip.last);
    let from = i64::from(rip.track.start) * SECTOR_SAMPLES as i64 + i64::from(offset);
    let mut done = 0;
    let mut last_report = 0;
    reader.read(
        from,
        samples,
        &mut |pcm| {
            file.push(pcm)?;
            sum.push(pcm);
            done += pcm.len() / 4;
            // Every second's worth.
            if done - last_report >= RATE as usize {
                last_report = done;
                progress(done as f32 / samples as f32);
            }
            Ok(())
        },
        cancel,
    )?;
    file.finish()?;
    progress(1.0);
    Ok(sum.sums())
}

/// Measure `tracks`' waveforms (as [`crate::waveform`] does a file's, in
/// `slices` slices), reading the disc straight through without error
/// correction, and calling `measured` with each track's number and levels
/// as it's done. Stops between sectors when `cancel` is set (an error).
/// Slow (the whole disc read at the drive's speed): not on the UI thread.
pub fn waveforms(
    device: &Path,
    tracks: &[CdTrack],
    slices: usize,
    measured: &mut dyn FnMut(u8, Vec<f32>),
    cancel: &AtomicBool,
) -> Result<(), String> {
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let end = tracks
        .iter()
        .map(|t| t.start + t.sectors)
        .max()
        .unwrap_or(0);
    let mut reader = DiscReader::open(device, false, end)?;
    for track in tracks {
        let mut levels = crate::music::Levels::default();
        let mut mono = Vec::with_capacity(SECTOR_SAMPLES);
        reader.read(
            i64::from(track.start) * SECTOR_SAMPLES as i64,
            track.sectors as usize * SECTOR_SAMPLES,
            &mut |pcm| {
                mono.clear();
                mono.extend(pcm.chunks_exact(4).map(|frame| {
                    let left = i16::from_le_bytes([frame[0], frame[1]]);
                    let right = i16::from_le_bytes([frame[2], frame[3]]);
                    (f32::from(left) + f32::from(right)) / (2.0 * 32_768.0)
                }));
                levels.take(&mono);
                Ok(())
            },
            cancel,
        )?;
        measured(track.number, levels.finish(slices));
    }
    Ok(())
}

/// The loudest a sample of a silent track gets (about −60 dBFS): pressed
/// silence is all zeros, but a little dither still counts.
const SILENCE_PEAK: i16 = 32;
/// What [`silent_tracks`]' reader returns once it hears something.
const HEARD: &str = "\0heard";

/// Whether 16-bit stereo `pcm` is all silence.
fn silent(pcm: &[u8]) -> bool {
    pcm.chunks_exact(2)
        .all(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() <= SILENCE_PEAK as u16)
}

/// Which of `tracks` are silent all through: the filler some discs put
/// before a hidden track. Each is read only until it makes a sound, so a
/// track of music costs a moment and a silent one its length. Calls
/// `progress` with the track being read (an index into `tracks`). Stops
/// between sectors when `cancel` is set (an error). Slow: not on the UI
/// thread.
pub fn silent_tracks(
    device: &Path,
    tracks: &[CdTrack],
    progress: &mut dyn FnMut(usize, f32),
    cancel: &AtomicBool,
) -> Result<Vec<bool>, String> {
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let end = tracks
        .iter()
        .map(|t| t.start + t.sectors)
        .max()
        .unwrap_or(0);
    let mut reader = DiscReader::open(device, false, end)?;
    let mut found = Vec::with_capacity(tracks.len());
    for (i, track) in tracks.iter().enumerate() {
        progress(i, 0.);
        let samples = track.sectors as usize * SECTOR_SAMPLES;
        let mut done = 0;
        let result = reader.read(
            i64::from(track.start) * SECTOR_SAMPLES as i64,
            samples,
            &mut |pcm| {
                if !silent(pcm) {
                    return Err(HEARD.into());
                }
                done += pcm.len() / 4;
                if done % (RATE as usize) < SECTOR_SAMPLES {
                    progress(i, done as f32 / samples as f32);
                }
                Ok(())
            },
            cancel,
        );
        match result {
            Ok(()) => found.push(true),
            Err(e) if e == HEARD => found.push(false),
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// How far either way a drive's read offset is looked for (in samples).
const OFFSET_RANGE: usize = 3000;
/// How many tracks are tried when looking for it.
const OFFSET_TRIES: usize = 3;

/// The drive's read offset (see [`RipOptions::offset`]), found by reading
/// a track (the shortest that isn't first or last) and finding where its
/// checksum matches one of `pressings`. `None` if none did (the disc's
/// too short, too scratched, or a pressing AccurateRip doesn't have). Slow
/// (a track read at full speed): not on the UI thread.
pub fn find_drive_offset(
    device: &Path,
    toc: &Toc,
    pressings: &[Pressing],
    cancel: &AtomicBool,
) -> Result<Option<i32>, String> {
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let tracks = toc.audio_tracks();
    let Some(end) = tracks.last().map(|t| t.start + t.sectors) else {
        return Ok(None);
    };
    let mut middle: Vec<(usize, CdTrack)> = tracks
        .iter()
        .copied()
        .enumerate()
        .skip(1)
        .take(tracks.len().saturating_sub(2))
        .collect();
    middle.sort_by_key(|(_, t)| t.sectors);
    let mut reader = None;
    let mut tries = 0;
    for (index, track) in middle {
        let wanted: Vec<u32> = pressings
            .iter()
            .filter_map(|p| p.tracks.get(index))
            .filter(|t| t.confidence > 0)
            .map(|t| t.checksum)
            .collect();
        if wanted.is_empty() {
            continue;
        }
        let reader = match &mut reader {
            Some(reader) => reader,
            None => reader.insert(DiscReader::open(device, false, end)?),
        };
        let len = track.sectors as usize * SECTOR_SAMPLES;
        let from = i64::from(track.start) * SECTOR_SAMPLES as i64 - OFFSET_RANGE as i64;
        let mut samples = Vec::with_capacity(len + 2 * OFFSET_RANGE);
        reader.read(
            from,
            len + 2 * OFFSET_RANGE,
            &mut |pcm| {
                samples.extend(
                    pcm.chunks_exact(4)
                        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])),
                );
                Ok(())
            },
            cancel,
        )?;
        if let Some(offset) = accuraterip::find_offset(&samples, OFFSET_RANGE, len, &wanted) {
            return Ok(Some(offset));
        }
        tries += 1;
        if tries == OFFSET_TRIES {
            break;
        }
    }
    Ok(None)
}

/// The disc's audio, read a sector at a time, seeking only when it must.
struct DiscReader {
    input: Input,
    index: usize,
    /// The sector after the audio: there, and before the disc's start,
    /// there's only silence.
    end: u32,
    /// The sector the input gives next, if that's known.
    next: Option<u32>,
}

impl DiscReader {
    fn open(device: &Path, secure: bool, end: u32) -> Result<Self, String> {
        let input = open_input(device, secure)?;
        let index = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .ok_or("no audio on the CD")?
            .index();
        Ok(Self {
            input,
            index,
            end,
            next: None,
        })
    }

    /// Sector `sector` (counted from the disc's start) into `buf`.
    fn sector(&mut self, sector: i64, buf: &mut [u8; SECTOR_BYTES]) -> Result<(), String> {
        let Some(wanted) = u32::try_from(sector).ok().filter(|&s| s < self.end) else {
            buf.fill(0);
            return Ok(());
        };
        if self.next != Some(wanted) {
            self.next = None;
            seek(&mut self.input, wanted)?;
        }
        loop {
            let Some((stream, packet)) = self.input.packets().next() else {
                self.next = None;
                return Err("the CD ended early".into());
            };
            if stream.index() != self.index {
                continue;
            }
            let data = packet.data().unwrap_or_default();
            let n = data.len().min(SECTOR_BYTES);
            buf[..n].copy_from_slice(&data[..n]);
            buf[n..].fill(0);
            self.next = Some(wanted + 1);
            return Ok(());
        }
    }

    /// `count` samples from sample `from` (counted from the disc's start),
    /// to `sink` a piece at a time.
    fn read(
        &mut self,
        from: i64,
        count: usize,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let per_sector = SECTOR_SAMPLES as i64;
        let mut buf = [0u8; SECTOR_BYTES];
        let end = from + count as i64;
        let mut at = from;
        while at < end {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            self.sector(at.div_euclid(per_sector), &mut buf)?;
            let within = at.rem_euclid(per_sector) as usize;
            let take = (SECTOR_SAMPLES - within).min((end - at) as usize);
            sink(&buf[within * 4..(within + take) * 4])?;
            at += take as i64;
        }
        Ok(())
    }
}

/// An audio file (FLAC or MP3) being written from 16-bit stereo PCM.
struct AudioWriter {
    output: format::context::Output,
    /// The encoder takes each channel separately (MP3).
    planar: bool,
    encoder: ffmpeg::encoder::Audio,
    /// Samples (per channel) a frame takes.
    frame_size: usize,
    /// Bytes not yet a whole frame.
    pending: Vec<u8>,
    /// Samples sent so far: the next frame's timestamp.
    sent: i64,
    stream_time_base: ffmpeg::Rational,
}

impl AudioWriter {
    fn create(path: &Path, audio: AudioFormat) -> Result<Self, String> {
        let (codec, muxer) = match audio {
            AudioFormat::Flac => (
                ffmpeg::encoder::find(codec::Id::FLAC).ok_or("no FLAC encoder")?,
                "flac",
            ),
            AudioFormat::Mp3Cbr320 | AudioFormat::Mp3V0 => (
                ffmpeg::encoder::find_by_name("libmp3lame")
                    .ok_or("this FFmpeg can't write MP3 (no LAME encoder)")?,
                "mp3",
            ),
        };
        let planar = audio != AudioFormat::Flac;
        let mut output = format::output_as(path, muxer).map_err(|e| e.to_string())?;
        let mut encoder = codec::context::Context::new_with_codec(codec)
            .encoder()
            .audio()
            .map_err(|e| e.to_string())?;
        encoder.set_rate(RATE);
        encoder.set_format(format::Sample::I16(if planar {
            format::sample::Type::Planar
        } else {
            format::sample::Type::Packed
        }));
        encoder.set_channel_layout(ChannelLayout::STEREO);
        encoder.set_time_base((1, RATE));
        let mut options = Dictionary::new();
        match audio {
            // Smallest files: ripping waits on the drive, not the encoder.
            AudioFormat::Flac => options.set("compression_level", "8"),
            AudioFormat::Mp3Cbr320 => encoder.set_bit_rate(320_000),
            AudioFormat::Mp3V0 => {
                // Variable bit rate at quality 0 (`-q:a 0`).
                encoder.set_flags(codec::Flags::QSCALE);
                encoder.set_quality(0);
            }
        }
        let encoder = encoder.open_with(options).map_err(|e| e.to_string())?;
        let frame_size = match encoder.frame_size() {
            0 => 4608,
            n => n as usize,
        };
        {
            let mut stream = output.add_stream(codec).map_err(|e| e.to_string())?;
            stream.set_parameters(&encoder);
            stream.set_time_base((1, RATE));
        }
        output.write_header().map_err(|e| e.to_string())?;
        let stream_time_base = output.stream(0).ok_or("no stream")?.time_base();
        Ok(Self {
            output,
            planar,
            encoder,
            frame_size,
            pending: Vec::new(),
            sent: 0,
            stream_time_base,
        })
    }

    fn push(&mut self, pcm: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(pcm);
        let frame_bytes = self.frame_size * 4;
        while self.pending.len() >= frame_bytes {
            let rest = self.pending.split_off(frame_bytes);
            let whole = std::mem::replace(&mut self.pending, rest);
            self.encode(&whole)?;
        }
        Ok(())
    }

    fn encode(&mut self, pcm: &[u8]) -> Result<(), String> {
        let samples = pcm.len() / 4;
        let kind = if self.planar {
            format::sample::Type::Planar
        } else {
            format::sample::Type::Packed
        };
        let mut frame =
            ffmpeg::frame::Audio::new(format::Sample::I16(kind), samples, ChannelLayout::STEREO);
        frame.set_rate(RATE as u32);
        frame.set_pts(Some(self.sent));
        if self.planar {
            // Left samples to the first plane, right to the second.
            for channel in 0..2 {
                let plane = frame.data_mut(channel);
                for (i, sample) in pcm.chunks_exact(4).enumerate() {
                    plane[i * 2..i * 2 + 2].copy_from_slice(&sample[channel * 2..channel * 2 + 2]);
                }
            }
        } else {
            frame.data_mut(0)[..pcm.len()].copy_from_slice(pcm);
        }
        self.sent += samples as i64;
        self.encoder.send_frame(&frame).map_err(|e| e.to_string())?;
        self.write_packets()
    }

    fn write_packets(&mut self) -> Result<(), String> {
        let mut packet = ffmpeg::Packet::empty();
        while self.encoder.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            packet.rescale_ts((1, RATE), self.stream_time_base);
            packet
                .write_interleaved(&mut self.output)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        let rest = std::mem::take(&mut self.pending);
        // A track is whole sectors, so whole samples.
        if rest.len() >= 4 {
            self.encode(&rest[..rest.len() / 4 * 4])?;
        }
        self.encoder.send_eof().map_err(|e| e.to_string())?;
        self.write_packets()?;
        self.output.write_trailer().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(number: u8, start: u32) -> TocEntry {
        TocEntry {
            number,
            start,
            audio: true,
        }
    }

    #[test]
    fn hears_silence() {
        let pcm = |v: i16| [v.to_le_bytes(), v.wrapping_neg().to_le_bytes()].concat();
        assert!(silent(&[pcm(0), pcm(SILENCE_PEAK)].concat()));
        assert!(!silent(&[pcm(0), pcm(SILENCE_PEAK + 1)].concat()));
        assert!(!silent(&pcm(i16::MIN)));
    }

    /// The example from MusicBrainz's disc ID documentation.
    #[test]
    fn makes_musicbrainz_disc_ids() {
        let starts = [15363, 32314, 46592, 63414, 80489];
        let mut tracks = vec![audio(1, 0)];
        tracks.extend(
            starts
                .iter()
                .enumerate()
                .map(|(i, s)| audio(i as u8 + 2, s - PREGAP)),
        );
        let toc = Toc {
            tracks,
            lead_out: 95462 - PREGAP,
        };
        assert_eq!(toc.musicbrainz_id(), "49HHV7Eb8UKF3aQiNmu1GR8vKTY-");
        let last = toc.audio_tracks()[5];
        assert_eq!(last.start, 80489 - PREGAP);
        assert_eq!(last.sectors, 95462 - 80489);
    }

    #[test]
    fn leaves_out_an_enhanced_cds_data() {
        let toc = Toc {
            tracks: vec![
                audio(1, 0),
                audio(2, 20_000),
                TocEntry {
                    number: 3,
                    start: 50_000,
                    audio: false,
                },
            ],
            lead_out: 60_000,
        };
        let tracks = toc.audio_tracks();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].sectors, 50_000 - SESSION_GAP - 20_000);
        assert_eq!(toc.counted().1, 50_000 - SESSION_GAP);
    }

    #[test]
    fn track_paths_round_trip() {
        let path = track_path(Path::new("/dev/sr0"), 7);
        assert_eq!(path, PathBuf::from("/dev/sr0#track=7"));
        assert_eq!(parse_track_path(&path), Some(("/dev/sr0".into(), 7)));
        assert_eq!(parse_track_path(Path::new("/music/a#b.flac")), None);
    }

    /// Two seconds of a tone, written in each format, read back.
    #[test]
    fn writes_each_format() {
        // `BLOOM_TEST_KEEP`: a folder to leave the files in.
        let keep = std::env::var_os("BLOOM_TEST_KEEP").map(PathBuf::from);
        let dir = keep.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("bloom-cd-formats-{}", std::process::id()))
        });
        std::fs::create_dir_all(&dir).unwrap();
        let pcm: Vec<u8> = (0..2 * RATE)
            .flat_map(|i| {
                let v =
                    ((i as f32 * 440. * std::f32::consts::TAU / RATE as f32).sin() * 8000.) as i16;
                // Left louder than right.
                [v.to_le_bytes(), (v / 2).to_le_bytes()].concat()
            })
            .collect();
        for format in [
            AudioFormat::Flac,
            AudioFormat::Mp3Cbr320,
            AudioFormat::Mp3V0,
        ] {
            let path = dir.join(format!("tone-{format:?}.{}", format.extension()));
            let mut file = AudioWriter::create(&path, format).unwrap();
            // In odd-sized pieces, as sectors come.
            for piece in pcm.chunks(SECTOR_BYTES) {
                file.push(piece).unwrap();
            }
            file.finish().unwrap();
            let input = format::input(&path).unwrap();
            let stream = input.streams().best(ffmpeg::media::Type::Audio).unwrap();
            let params = stream.parameters();
            let expected = match format {
                AudioFormat::Flac => codec::Id::FLAC,
                _ => codec::Id::MP3,
            };
            assert_eq!(params.id(), expected, "{format:?}");
            let seconds = input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
            assert!((seconds - 2.).abs() < 0.1, "{format:?}: {seconds} s");
            let bytes = std::fs::metadata(&path).unwrap().len();
            println!("{format:?}: {bytes} bytes, {seconds:.3} s");
        }
        if keep.is_none() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Needs an audio CD in /dev/sr0: `cargo test -p bloom-media reads_a_cd
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reads_a_cd() {
        let toc = read_toc(Path::new("/dev/sr0")).unwrap();
        println!("{toc:?}\n{}", toc.musicbrainz_id());
        for t in toc.audio_tracks() {
            println!("{} {:?}", t.number, t.duration());
        }
        let mut input = open_input(Path::new("/dev/sr0"), false).unwrap();
        let stream = input.streams().best(ffmpeg::media::Type::Audio).unwrap();
        println!("time base {:?}", stream.time_base());
        let second = toc.audio_tracks()[1];
        seek(&mut input, second.start).unwrap();
        let (_, packet) = input.packets().next().unwrap();
        println!("packet {} bytes, pts {:?}", packet.size(), packet.pts());
    }

    /// Lists the silent tracks of the CD in /dev/sr0: `cargo test -p
    /// bloom-media finds_silent_tracks -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn finds_silent_tracks() {
        let tracks = read_toc(Path::new("/dev/sr0")).unwrap().audio_tracks();
        let started = std::time::Instant::now();
        let silent = silent_tracks(
            Path::new("/dev/sr0"),
            &tracks,
            &mut |_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        let numbers: Vec<u8> = tracks
            .iter()
            .zip(&silent)
            .filter(|(_, s)| **s)
            .map(|(t, _)| t.number)
            .collect();
        println!("silent: {numbers:?} in {:?}", started.elapsed());
    }

    /// Rips the first 20 seconds of track 1 of the CD in /dev/sr0:
    /// `BLOOM_TEST_OUT=/tmp/t1.flac cargo test -p bloom-media rips_a_track
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measures_a_waveform() {
        let toc = read_toc(Path::new("/dev/sr0")).unwrap();
        let shortest = toc
            .audio_tracks()
            .into_iter()
            .min_by_key(|t| t.sectors)
            .unwrap();
        let mut got = Vec::new();
        let started = std::time::Instant::now();
        waveforms(
            Path::new("/dev/sr0"),
            &[shortest],
            600,
            &mut |n, levels| got.push((n, levels)),
            &AtomicBool::new(false),
        )
        .unwrap();
        let (number, levels) = &got[0];
        println!(
            "track {number} ({:?}) in {:?}: {:?}…",
            shortest.duration(),
            started.elapsed(),
            &levels[..12]
        );
        assert_eq!(*number, shortest.number);
        assert_eq!(levels.len(), 600);
        assert!(levels.iter().any(|&l| l == 1.0), "scaled to the loudest");
        assert!(levels.iter().all(|l| (0.0..=1.0).contains(l)));
    }

    #[test]
    #[ignore]
    fn rips_a_track() {
        let out = PathBuf::from(std::env::var("BLOOM_TEST_OUT").expect("BLOOM_TEST_OUT"));
        let toc = read_toc(Path::new("/dev/sr0")).unwrap();
        let mut track = toc.audio_tracks()[0];
        track.sectors = track.sectors.min(20 * SECTORS_PER_SEC);
        let started = std::time::Instant::now();
        rip(
            Path::new("/dev/sr0"),
            RipOptions {
                secure: true,
                offset: 0,
                format: std::env::var("BLOOM_TEST_MP3")
                    .map_or(AudioFormat::Flac, |_| AudioFormat::Mp3V0),
            },
            &[Rip {
                track,
                out: out.clone(),
                first: true,
                last: false,
            }],
            &mut |_, f| println!("{:.0}%", f * 100.),
            &mut |_, sums| println!("{sums:?}"),
            &AtomicBool::new(false),
        )
        .unwrap();
        println!("{:?}", started.elapsed());
        assert!(out.is_file());
    }
}
