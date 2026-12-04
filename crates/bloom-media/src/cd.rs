//! Audio CDs: the table of contents (read from the drive with the kernel's
//! CD-ROM ioctls), the disc's MusicBrainz ID, tracks to play, and ripping
//! tracks to FLAC.
//!
//! Audio is read through FFmpeg's `libcdio` input (libavdevice), which
//! gives the whole disc as one stream of 16-bit stereo PCM, a sector
//! (1/75 s, 588 samples) a packet, timed in sectors from the disc's
//! start. Ripping turns on libcdio-paranoia's error correction; playing
//! doesn't (a click is better than a stall).

use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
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
    fn counted(&self) -> (&[TocEntry], u32) {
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
}

/// Rip `tracks` from `device` to FLAC, one after another, calling
/// `progress` with the track being ripped (an index into `tracks`) and how
/// far through it is (0..=1), and `finished` with each once its file is in
/// place. Each file is written beside its place and moved in once it's
/// whole. Stops (leaving nothing half-written) if `cancel` is set. Slow:
/// not on the UI thread.
pub fn rip(
    device: &Path,
    tracks: &[Rip],
    progress: &mut dyn FnMut(usize, f32),
    finished: &mut dyn FnMut(usize),
    cancel: &AtomicBool,
) -> Result<(), String> {
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let mut input = open_input(device, true)?;
    let index = input
        .streams()
        .best(ffmpeg::media::Type::Audio)
        .ok_or("no audio on the CD")?
        .index();
    for (i, rip) in tracks.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if let Some(dir) = rip.out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let part = rip.out.with_extension("flac.part");
        let result = rip_track(
            &mut input,
            index,
            rip.track,
            &part,
            &mut |f| progress(i, f),
            cancel,
        )
        .and_then(|()| std::fs::rename(&part, &rip.out).map_err(|e| e.to_string()));
        if let Err(e) = result {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        finished(i);
    }
    Ok(())
}

fn rip_track(
    input: &mut Input,
    index: usize,
    track: CdTrack,
    out: &Path,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut flac = FlacWriter::create(out)?;
    seek(input, track.start)?;
    let total = track.sectors as usize * SECTOR_BYTES;
    let mut done = 0;
    let mut last_report = 0;
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let Some((stream, packet)) = input.packets().next() else {
            return Err("the CD ended early".into());
        };
        if stream.index() != index {
            continue;
        }
        let data = packet.data().unwrap_or_default();
        let take = data.len().min(total - done);
        flac.push(&data[..take])?;
        done += take;
        // Every second's worth.
        if done - last_report >= SECTOR_BYTES * SECTORS_PER_SEC as usize {
            last_report = done;
            progress(done as f32 / total as f32);
        }
    }
    flac.finish()?;
    progress(1.0);
    Ok(())
}

/// A FLAC file being written from 16-bit stereo PCM.
struct FlacWriter {
    output: format::context::Output,
    encoder: ffmpeg::encoder::Audio,
    /// Samples (per channel) a frame takes.
    frame_size: usize,
    /// Bytes not yet a whole frame.
    pending: Vec<u8>,
    /// Samples sent so far: the next frame's timestamp.
    sent: i64,
    stream_time_base: ffmpeg::Rational,
}

impl FlacWriter {
    fn create(path: &Path) -> Result<Self, String> {
        let codec = ffmpeg::encoder::find(codec::Id::FLAC).ok_or("no FLAC encoder")?;
        let mut output = format::output_as(path, "flac").map_err(|e| e.to_string())?;
        let mut encoder = codec::context::Context::new_with_codec(codec)
            .encoder()
            .audio()
            .map_err(|e| e.to_string())?;
        encoder.set_rate(RATE);
        encoder.set_format(format::Sample::I16(format::sample::Type::Packed));
        encoder.set_channel_layout(ChannelLayout::STEREO);
        encoder.set_time_base((1, RATE));
        let mut options = Dictionary::new();
        // Smallest files: ripping waits on the drive, not the encoder.
        options.set("compression_level", "8");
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
        let mut frame = ffmpeg::frame::Audio::new(
            format::Sample::I16(format::sample::Type::Packed),
            samples,
            ChannelLayout::STEREO,
        );
        frame.set_rate(RATE as u32);
        frame.set_pts(Some(self.sent));
        frame.data_mut(0)[..pcm.len()].copy_from_slice(pcm);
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

    /// Rips the first 20 seconds of track 1 of the CD in /dev/sr0:
    /// `BLOOM_TEST_OUT=/tmp/t1.flac cargo test -p bloom-media rips_a_track
    /// -- --ignored --nocapture`.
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
            &[Rip {
                track,
                out: out.clone(),
            }],
            &mut |_, f| println!("{:.0}%", f * 100.),
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        println!("{:?}", started.elapsed());
        assert!(out.is_file());
    }
}
