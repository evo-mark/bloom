//! The [`Disc`] handle: open, inspect, and drive navigation-mode playback.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;

use libbluray_sys as ffi;

use crate::overlay::{Command, Compositor, OverlaySink, decode_rle, ycbcr_to_argb};
use crate::settings::{self, PlayerSettings};
use crate::uo::PlaylistUo;
use crate::{CLOCK_HZ, Error, Event, Key, Result};

/// `bd_video_format_e::BLURAY_VIDEO_FORMAT_2160P`
const VIDEO_FORMAT_2160P: u8 = 8;

/// Status of one protection scheme (AACS or BD+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EncryptionStatus {
    /// The disc uses this protection.
    pub detected: bool,
    /// The corresponding decryption library (libaacs / libbdplus) was found.
    pub library_found: bool,
    /// The protection can be handled with the available library + keys.
    pub handled: bool,
}

impl EncryptionStatus {
    /// `true` if content is either unprotected or can be decrypted.
    pub fn playable(&self) -> bool {
        !self.detected || self.handled
    }
}

/// Owned snapshot of `BLURAY_DISC_INFO`.
#[derive(Debug, Clone, Default)]
pub struct DiscInfo {
    pub disc_name: Option<String>,
    pub udf_volume_id: Option<String>,
    pub bluray_detected: bool,
    pub no_menu_support: bool,
    pub first_play_supported: bool,
    pub top_menu_supported: bool,
    pub num_titles: u32,
    pub num_hdmv_titles: u32,
    pub num_bdj_titles: u32,
    pub num_unsupported_titles: u32,
    /// Disc uses BD-J (Java) titles/menus.
    pub bdj_detected: bool,
    /// A Java VM was found.
    pub libjvm_detected: bool,
    /// A Java VM and `libbluray-j2se-*.jar` were found; BD-J menus will work.
    pub bdj_handled: bool,
    /// The disc's index declares 2160p video. Some UHD discs declare their
    /// (1080p) menus' format instead: check the main title's video too.
    pub uhd: bool,
    pub content_3d: bool,
    pub aacs: EncryptionStatus,
    /// libbluray `BD_AACS_*` error code (0 = OK).
    pub aacs_error_code: i32,
    pub aacs_mkb_version: i32,
    pub bdplus: EncryptionStatus,
    /// A DVD, not a Blu-ray (only the names, titles and menu support are
    /// filled in).
    pub dvd: bool,
}

impl DiscInfo {
    /// Can on-disc menus be used at all?
    /// Identifies the disc (not the drive it's in) well enough to remember
    /// things about it: its name and volume label.
    pub fn key(&self) -> Option<String> {
        if self.disc_name.is_none() && self.udf_volume_id.is_none() {
            return None;
        }
        Some(format!(
            "{}|{}",
            self.udf_volume_id.as_deref().unwrap_or_default(),
            self.disc_name.as_deref().unwrap_or_default()
        ))
    }

    pub fn menus_playable(&self) -> bool {
        !self.no_menu_support && (!self.bdj_detected || self.bdj_handled)
    }

    fn from_raw(raw: &ffi::BLURAY_DISC_INFO) -> Self {
        Self {
            disc_name: unsafe { opt_string(raw.disc_name) },
            udf_volume_id: unsafe { opt_string(raw.udf_volume_id) },
            bluray_detected: raw.bluray_detected != 0,
            no_menu_support: raw.no_menu_support != 0,
            first_play_supported: raw.first_play_supported != 0,
            top_menu_supported: raw.top_menu_supported != 0,
            num_titles: raw.num_titles,
            num_hdmv_titles: raw.num_hdmv_titles,
            num_bdj_titles: raw.num_bdj_titles,
            num_unsupported_titles: raw.num_unsupported_titles,
            bdj_detected: raw.bdj_detected != 0,
            libjvm_detected: raw.libjvm_detected != 0,
            bdj_handled: raw.bdj_handled != 0,
            uhd: raw.video_format == VIDEO_FORMAT_2160P,
            content_3d: raw.content_exist_3D != 0,
            aacs: EncryptionStatus {
                detected: raw.aacs_detected != 0,
                library_found: raw.libaacs_detected != 0,
                handled: raw.aacs_handled != 0,
            },
            aacs_error_code: raw.aacs_error_code,
            aacs_mkb_version: raw.aacs_mkbv,
            bdplus: EncryptionStatus {
                detected: raw.bdplus_detected != 0,
                library_found: raw.libbdplus_detected != 0,
                handled: raw.bdplus_handled != 0,
            },
            dvd: false,
        }
    }
}

/// A primary audio stream of a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrack {
    /// 1-based stream number (as libbluray selects it).
    pub number: u32,
    /// MPEG-TS PID carrying the stream.
    pub pid: u16,
    /// ISO 639-2 language code, e.g. `"eng"`.
    pub language: String,
    /// Blu-ray stream coding type (0x80 LPCM, 0x81 AC-3, 0x82 DTS, 0x83 TrueHD,
    /// 0x84 E-AC-3, 0x85/0x86 DTS-HD, …).
    pub coding_type: u8,
    /// Channel layout code (1 mono, 3 stereo, 6 multichannel, 12 stereo +
    /// multichannel).
    pub format: u8,
}

impl AudioTrack {
    /// Codec name for display.
    pub fn codec(&self) -> &'static str {
        match self.coding_type {
            0x80 => "LPCM",
            0x81 => "Dolby Digital",
            0x82 => "DTS",
            0x83 => "Dolby TrueHD",
            0x84 | 0xa1 => "Dolby Digital Plus",
            0x85 => "DTS-HD HRA",
            0x86 => "DTS-HD MA",
            0xa2 => "DTS Express",
            // MPEG-TS stream types of audio in media files.
            0x03 | 0x04 => "MPEG Audio",
            0x0f => "AAC",
            _ => "Audio",
        }
    }

    /// Channel layout for display.
    pub fn channels(&self) -> Option<&'static str> {
        match self.format {
            1 => Some("Mono"),
            3 => Some("Stereo"),
            6 | 12 => Some("Surround"),
            _ => None,
        }
    }
}

/// The primary video stream of a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoTrack {
    pub coding_type: u8,
    /// Resolution code (`bd_video_format_e`).
    pub format: u8,
    /// Frame-rate code (`bd_video_rate_e`).
    pub rate: u8,
}

impl VideoTrack {
    /// 2160p video, i.e. a 4K UHD title.
    pub fn is_uhd(&self) -> bool {
        self.format == VIDEO_FORMAT_2160P
    }

    pub fn codec(&self) -> &'static str {
        match self.coding_type {
            0x02 => "MPEG-2",
            0x1b => "H.264 / AVC",
            0x20 => "H.264 / MVC (3D)",
            0x24 => "H.265 / HEVC",
            0xea => "VC-1",
            _ => "Video",
        }
    }

    pub fn resolution(&self) -> Option<&'static str> {
        Some(match self.format {
            1 => "480i",
            2 => "576i",
            3 => "480p",
            4 => "1080i",
            5 => "720p",
            6 => "1080p",
            7 => "576p",
            8 => "2160p",
            _ => return None,
        })
    }

    pub fn frame_rate(&self) -> Option<&'static str> {
        Some(match self.rate {
            1 => "23.976 fps",
            2 => "24 fps",
            3 => "25 fps",
            4 => "29.97 fps",
            6 => "50 fps",
            7 => "59.94 fps",
            _ => return None,
        })
    }
}

/// Timing of one clip (play item) within a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipTiming {
    /// Where the clip starts on the playlist timeline (90 kHz).
    pub start_time: u64,
    /// First PTS of the clip's stream (90 kHz).
    pub in_time: u64,
    /// End PTS of the clip's stream (90 kHz).
    pub out_time: u64,
}

/// Duration, chapters and clip timing of a playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistInfo {
    pub playlist: u32,
    pub duration: Duration,
    /// Chapter start times on the playlist timeline.
    pub chapters: Vec<Duration>,
    pub clips: Vec<ClipTiming>,
    /// Camera angles (1 if it has only the one).
    pub angle_count: u8,
}

impl PlaylistInfo {
    /// Map a stream PTS of play item `clip` to playlist time. Returns `None`
    /// if the PTS is outside that clip (e.g. right around a clip change).
    pub fn playlist_time(&self, clip: u32, pts: i64) -> Option<Duration> {
        let c = self.clips.get(clip as usize)?;
        let pts = u64::try_from(pts).ok()?;
        if pts < c.in_time || pts > c.out_time {
            return None;
        }
        Some(ticks(c.start_time + (pts - c.in_time)))
    }
}

/// A subtitle stream of a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrack {
    /// 1-based stream number (as libbluray selects it).
    pub number: u32,
    pub pid: u16,
    /// ISO 639-2 language code, e.g. `"eng"`.
    pub language: String,
    /// Text subtitles (TextST) rather than bitmap (PG).
    pub text: bool,
    /// The stream's own name, if it has one (a file's "SDH", "Forced"…).
    pub title: Option<String>,
}

/// A playlist ("title" in libbluray's non-menu API).
#[derive(Debug, Clone)]
pub struct TitleInfo {
    pub index: u32,
    /// `xxxxx.mpls` number.
    pub playlist: u32,
    pub duration: Duration,
    pub chapters: Vec<Duration>,
    pub angle_count: u8,
}

/// The disc library metadata (`BDMV/META/DL`): the disc's own title and
/// artwork, in the menu language.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscMeta {
    pub name: Option<String>,
    pub alternative: Option<String>,
    /// Discs in the set (0 if not given).
    pub num_sets: u8,
    /// This disc's place in the set, 1-based (0 if not given).
    pub set_number: u8,
    pub thumbnails: Vec<MetaThumbnail>,
}

/// Artwork listed in [`DiscMeta`]; read it with [`Disc::meta_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaThumbnail {
    /// File name in `BDMV/META/DL`.
    pub path: String,
    /// Declared size; often missing (`u32::MAX`) or wrong.
    pub width: u32,
    pub height: u32,
}

/// Which playlists [`Disc::titles`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitleFilter {
    All,
    /// Remove duplicate titles and clips (`TITLES_RELEVANT`).
    #[default]
    Relevant,
}

/// Result of [`Disc::read`].
#[derive(Debug)]
pub enum ReadOutcome {
    /// `n` bytes of BDAV transport stream were written to the buffer.
    Data(usize),
    /// No data; an event must be handled before reading continues.
    Event(Event),
    /// Nothing to do right now (e.g. idle menu); poll again shortly.
    Empty,
}

/// An open Blu-ray disc, ISO image or BDMV folder.
///
/// libbluray is not thread-safe per handle, so `Disc` is `Send` but not
/// `Sync`: drive it from a single (playback) thread.
pub struct Disc {
    bd: NonNull<ffi::BLURAY>,
    path: PathBuf,
    /// Kept alive for as long as libbluray may call the overlay callback.
    compositor: Option<Box<Compositor>>,
    /// Event returned by libbluray together with data, delivered next read.
    pending: Option<Event>,
    /// `true` in navigation (menu) mode, `false` when playing a playlist
    /// directly; selects `bd_read_ext` vs `bd_read` + `bd_get_event`.
    navigation: bool,
}

// SAFETY: the BLURAY handle may be moved between threads; it is only ever
// used through `&mut self`, which prevents concurrent access.
unsafe impl Send for Disc {}

impl Disc {
    /// Open a device node (`/dev/sr0`), ISO image, or folder containing `BDMV/`.
    ///
    /// `keydb` is an optional user-supplied libaacs `KEYDB.cfg`; when `None`
    /// libaacs searches its default locations.
    ///
    /// With the MakeMKV fallback on (see [`crate::set_decryption_fallback`]),
    /// a disc whose AACS keys libaacs can't find is opened again with
    /// libmmbd.
    pub fn open(path: impl AsRef<Path>, keydb: Option<&Path>) -> Result<Self> {
        use crate::decrypt::{self, Backend};
        if !decrypt::fallback_enabled() {
            return Self::open_once(path.as_ref(), keydb);
        }
        let _one_at_a_time = decrypt::lock();
        decrypt::select(Backend::Own);
        let disc = Self::open_once(path.as_ref(), keydb)?;
        let info = disc.info();
        if !info.aacs.detected || info.aacs.handled {
            return Ok(disc);
        }
        tracing::info!(
            error_code = info.aacs_error_code,
            "no usable key for this disc: trying MakeMKV's libmmbd"
        );
        drop(disc);
        decrypt::select(Backend::MakeMkv);
        // Left selected: anything libbluray loads later for this disc matches.
        Self::open_once(path.as_ref(), keydb)
    }

    fn open_once(path: &Path, keydb: Option<&Path>) -> Result<Self> {
        let path = path.to_path_buf();
        let c_path = to_cstring(&path)?;
        let c_keydb = keydb.map(to_cstring).transpose()?;
        crate::log::install();

        // SAFETY: both strings are valid NUL-terminated C strings for the call.
        let raw = unsafe {
            ffi::bd_open(
                c_path.as_ptr(),
                c_keydb.as_ref().map_or(std::ptr::null(), |k| k.as_ptr()),
            )
        };
        let bd = NonNull::new(raw).ok_or_else(|| Error::Open(path.clone()))?;
        let disc = Self {
            bd,
            path,
            compositor: None,
            pending: None,
            navigation: true,
        };

        if !disc.info().bluray_detected {
            return Err(Error::NotBluray(disc.path.clone()));
        }
        Ok(disc)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn info(&self) -> DiscInfo {
        // SAFETY: the returned pointer is owned by libbluray and valid while
        // the handle is open; we copy everything out immediately.
        unsafe { ffi::bd_get_disc_info(self.bd.as_ptr()).as_ref() }
            .map(DiscInfo::from_raw)
            .unwrap_or_default()
    }

    /// Primary audio streams of clip `clip` (play item index) of `playlist`,
    /// in stream-number order: libbluray's `AudioStream(n)` event refers to
    /// element `n - 1`.
    pub fn audio_tracks(&mut self, playlist: u32, clip: u32) -> Vec<AudioTrack> {
        self.clip_streams(playlist, clip, |c| (c.audio_streams, c.audio_stream_count))
            .into_iter()
            .zip(1..)
            .map(|(s, number)| AudioTrack {
                number,
                pid: s.pid,
                language: lang(&s.lang),
                coding_type: s.coding_type,
                format: s.format,
            })
            .collect()
    }

    /// Video streams of clip `clip` of `playlist` (the first is primary).
    pub fn video_tracks(&mut self, playlist: u32, clip: u32) -> Vec<VideoTrack> {
        self.clip_streams(playlist, clip, |c| (c.video_streams, c.video_stream_count))
            .into_iter()
            .map(|s| VideoTrack {
                coding_type: s.coding_type,
                format: s.format,
                rate: s.rate,
            })
            .collect()
    }

    /// Switch to primary audio stream `number` (1-based).
    pub fn select_audio(&mut self, number: u32) {
        // BLURAY_AUDIO_STREAM
        const AUDIO: u32 = 0;
        // SAFETY: valid handle.
        unsafe { ffi::bd_select_stream(self.bd.as_ptr(), AUDIO, number, 1) };
    }

    /// Subtitle (PG / TextST) streams of clip `clip` of `playlist`, in
    /// stream-number order: `Event::PgTextStStream(Some(n))` and
    /// [`Disc::select_subtitle`] refer to [`SubtitleTrack::number`] `n`.
    pub fn subtitle_tracks(&mut self, playlist: u32, clip: u32) -> Vec<SubtitleTrack> {
        self.clip_streams(playlist, clip, |c| (c.pg_streams, c.pg_stream_count))
            .into_iter()
            .zip(1..)
            .map(|(s, number)| SubtitleTrack {
                number,
                pid: s.pid,
                language: lang(&s.lang),
                // 0x92: text subtitles; 0x90: bitmap (PG).
                text: s.coding_type == 0x92,
                title: None,
            })
            .collect()
    }

    /// Show subtitle stream `number` (1-based), or hide subtitles (`None`).
    pub fn select_subtitle(&mut self, number: Option<u32>) {
        // BLURAY_PG_TEXTST_STREAM
        const PG_TEXTST: u32 = 1;
        let (id, enable) = number.map_or((1, 0), |n| (n, 1));
        // SAFETY: valid handle.
        unsafe { ffi::bd_select_stream(self.bd.as_ptr(), PG_TEXTST, id, enable) };
    }

    /// Copies one kind of stream list out of a clip's info.
    fn clip_streams(
        &mut self,
        playlist: u32,
        clip: u32,
        pick: impl Fn(&ffi::BLURAY_CLIP_INFO) -> (*mut ffi::BLURAY_STREAM_INFO, u8),
    ) -> Vec<ffi::BLURAY_STREAM_INFO> {
        // SAFETY: valid handle; result freed below.
        let raw = unsafe { ffi::bd_get_playlist_info(self.bd.as_ptr(), playlist, 0) };
        let Some(info) = (unsafe { raw.as_ref() }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if clip < info.clip_count && !info.clips.is_null() {
            // SAFETY: `clips` has `clip_count` entries; each stream list has
            // the count libbluray reports alongside it.
            let clip = unsafe { &*info.clips.add(clip as usize) };
            let (ptr, count) = pick(clip);
            if !ptr.is_null() {
                out = unsafe { std::slice::from_raw_parts(ptr, usize::from(count)) }.to_vec();
            }
        }
        unsafe { ffi::bd_free_title_info(raw) };
        out
    }

    /// Duration, chapters and clip timing of `playlist` (`xxxxx.mpls`).
    pub fn playlist_info(&mut self, playlist: u32) -> Option<PlaylistInfo> {
        // SAFETY: valid handle; result freed below.
        let raw = unsafe { ffi::bd_get_playlist_info(self.bd.as_ptr(), playlist, 0) };
        let info = unsafe { raw.as_ref() }?;
        // SAFETY: libbluray guarantees `chapter_count` / `clip_count` entries.
        let chapters = if info.chapters.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(info.chapters, info.chapter_count as usize) }
                .iter()
                .map(|c| ticks(c.start))
                .collect()
        };
        let clips = if info.clips.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(info.clips, info.clip_count as usize) }
                .iter()
                .map(|c| ClipTiming {
                    start_time: c.start_time,
                    in_time: c.in_time,
                    out_time: c.out_time,
                })
                .collect()
        };
        let result = PlaylistInfo {
            playlist,
            duration: ticks(info.duration),
            chapters,
            clips,
            angle_count: info.angle_count.max(1),
        };
        unsafe { ffi::bd_free_title_info(raw) };
        Some(result)
    }

    /// Switch to camera angle `angle` (0-based, as in `Event::Angle`). Takes
    /// effect as the disc allows: at once where the angles are seamless,
    /// else at the next angle change point.
    pub fn select_angle(&mut self, angle: u32) -> Result<()> {
        check(
            unsafe { ffi::bd_select_angle(self.bd.as_ptr(), angle) },
            "bd_select_angle",
        )
    }

    /// Seek to a chapter (0-based; `Event::Chapter` numbers are 1-based).
    pub fn seek_chapter(&mut self, chapter: u32) -> Result<()> {
        // SAFETY: valid handle.
        let r = unsafe { ffi::bd_seek_chapter(self.bd.as_ptr(), chapter) };
        if r < 0 {
            Err(Error::Call("bd_seek_chapter"))
        } else {
            Ok(())
        }
    }

    /// Enumerate playlists, e.g. for a "play without menus" title list.
    pub fn titles(&mut self, filter: TitleFilter, min_length: Duration) -> Vec<TitleInfo> {
        let flags = match filter {
            TitleFilter::All => 0,
            TitleFilter::Relevant => 0x03,
        };
        let min_secs = u32::try_from(min_length.as_secs()).unwrap_or(u32::MAX);
        // SAFETY: valid handle.
        let count = unsafe { ffi::bd_get_titles(self.bd.as_ptr(), flags, min_secs) };

        (0..count)
            .filter_map(|idx| {
                // SAFETY: valid handle; result freed below.
                let raw = unsafe { ffi::bd_get_title_info(self.bd.as_ptr(), idx, 0) };
                let info = unsafe { raw.as_ref() }?;
                let chapters = if info.chapters.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: libbluray guarantees `chapter_count` entries.
                    unsafe {
                        std::slice::from_raw_parts(info.chapters, info.chapter_count as usize)
                    }
                    .iter()
                    .map(|c| ticks(c.start))
                    .collect()
                };
                let title = TitleInfo {
                    index: idx,
                    playlist: info.playlist,
                    duration: ticks(info.duration),
                    chapters,
                    angle_count: info.angle_count,
                };
                unsafe { ffi::bd_free_title_info(raw) };
                Some(title)
            })
            .collect()
    }

    /// The disc library metadata, if the disc has any.
    pub fn meta(&mut self) -> Option<DiscMeta> {
        // SAFETY: valid handle; libbluray owns the result until the handle
        // is closed (or the menu language changes).
        let raw = unsafe { ffi::bd_get_meta(self.bd.as_ptr()).as_ref() }?;
        let thumbnails = if raw.thumbnails.is_null() {
            Vec::new()
        } else {
            // SAFETY: libbluray guarantees `thumb_count` entries.
            unsafe { std::slice::from_raw_parts(raw.thumbnails, usize::from(raw.thumb_count)) }
                .iter()
                .filter_map(|t| {
                    Some(MetaThumbnail {
                        path: unsafe { opt_string(t.path) }?,
                        width: t.xres,
                        height: t.yres,
                    })
                })
                .collect()
        };
        Some(DiscMeta {
            name: unsafe { opt_string(raw.di_name) }.filter(|n| !n.trim().is_empty()),
            alternative: unsafe { opt_string(raw.di_alternative) }.filter(|n| !n.trim().is_empty()),
            num_sets: raw.di_num_sets,
            set_number: raw.di_set_number,
            thumbnails,
        })
    }

    /// Read a file from `BDMV/META/DL` (e.g. a [`MetaThumbnail`]'s
    /// artwork). Works on unmounted discs too.
    pub fn meta_file(&mut self, name: &str) -> Option<Vec<u8>> {
        unsafe extern "C" {
            fn free(p: *mut c_void);
        }
        let name = CString::new(name).ok()?;
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut size: i64 = 0;
        // SAFETY: valid handle and C string; on success `data` is a malloc'd
        // buffer of `size` bytes that we own.
        let ok =
            unsafe { ffi::bd_get_meta_file(self.bd.as_ptr(), name.as_ptr(), &mut data, &mut size) };
        if ok == 0 || data.is_null() {
            return None;
        }
        let bytes = usize::try_from(size)
            .ok()
            // SAFETY: `size` bytes at `data`, freed right after copying.
            .map(|n| unsafe { std::slice::from_raw_parts(data.cast::<u8>(), n) }.to_vec());
        unsafe { free(data) };
        bytes
    }

    /// What playlist `playlist` (`xxxxx.mpls`) forbids the viewer to do,
    /// throughout and in each play item.
    pub fn playlist_uo(&mut self, playlist: u32) -> Option<PlaylistUo> {
        let bytes = self.read_file(&format!("BDMV/PLAYLIST/{playlist:05}.mpls"))?;
        PlaylistUo::parse(&bytes)
    }

    /// The disc's AACS Disc ID: the SHA-1 of `AACS/Unit_Key_RO.inf`, as
    /// libaacs computes it to look the disc up in a `KEYDB.cfg`. The file
    /// isn't encrypted, so this works without keys. Falls back to the copy
    /// in `AACS/DUPLICATE/`, as libaacs does. `None` if the disc has no
    /// AACS directory.
    pub fn aacs_disc_id(&mut self) -> Option<[u8; 20]> {
        let bytes = self
            .read_file("AACS/Unit_Key_RO.inf")
            .or_else(|| self.read_file("AACS/DUPLICATE/Unit_Key_RO.inf"))?;
        Some(sha1_smol::Sha1::from(&bytes).digest().bytes())
    }

    /// Read a file from the disc (`path` from its root, e.g.
    /// `BDMV/PLAYLIST/00001.mpls`). Works on unmounted discs and images
    /// too.
    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        unsafe extern "C" {
            fn free(p: *mut c_void);
        }
        let path = CString::new(path).ok()?;
        let mut data: *mut c_void = std::ptr::null_mut();
        let mut size: i64 = 0;
        // SAFETY: valid handle and C string; on success `data` is a malloc'd
        // buffer of `size` bytes that we own.
        let ok =
            unsafe { ffi::bd_read_file(self.bd.as_ptr(), path.as_ptr(), &mut data, &mut size) };
        if ok == 0 || data.is_null() {
            return None;
        }
        let bytes = usize::try_from(size)
            .ok()
            // SAFETY: `size` bytes at `data`, freed right after copying.
            .map(|n| unsafe { std::slice::from_raw_parts(data.cast::<u8>(), n) }.to_vec());
        unsafe { free(data) };
        bytes
    }

    /// The main feature, by libbluray's heuristic (`bd_get_main_title`:
    /// longest, then most chapters / angles among relevant playlists), for
    /// playing without menus.
    pub fn main_title(&mut self) -> Option<TitleInfo> {
        // `bd_get_main_title` indexes the list from the last `bd_get_titles`.
        let titles = self.titles(TitleFilter::Relevant, Duration::ZERO);
        // SAFETY: valid handle; titles were just listed.
        let main = unsafe { ffi::bd_get_main_title(self.bd.as_ptr()) };
        let main = u32::try_from(main).ok()?;
        titles.into_iter().find(|t| t.index == main)
    }

    /// Apply player settings. Must be called before [`Disc::play`].
    ///
    /// `storage_root` holds BD-J persistent storage and cache directories.
    pub fn apply_settings(
        &mut self,
        s: &PlayerSettings,
        storage_root: Option<&Path>,
    ) -> Result<()> {
        use settings::id;
        let profile = if s.uhd {
            settings::PROFILE_UHD
        } else {
            settings::PROFILE_BD
        };
        self.set_int(id::REGION_CODE, s.region.raw())?;
        self.set_int(id::PARENTAL, s.parental_age)?;
        self.set_int(id::PLAYER_PROFILE, profile)?;
        self.set_int(id::DECODE_PG, u32::from(s.decode_pg))?;
        self.set_str(id::AUDIO_LANG, &s.audio_language)?;
        self.set_str(id::PG_LANG, &s.subtitle_language)?;
        self.set_str(id::MENU_LANG, &s.menu_language)?;
        self.set_str(id::COUNTRY_CODE, &s.country_code)?;
        if let Some(root) = storage_root {
            self.set_str(
                id::PERSISTENT_ROOT,
                &root.join("persistent").to_string_lossy(),
            )?;
            self.set_str(id::CACHE_ROOT, &root.join("cache").to_string_lossy())?;
        }
        Ok(())
    }

    /// Receive menu / subtitle graphics. Must be called before [`Disc::play`].
    pub fn set_overlay_sink(&mut self, sink: OverlaySink) {
        let compositor = Box::new(Compositor::new(sink));
        let handle = (&*compositor as *const Compositor)
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `compositor` is heap-allocated and stored in `self`, so the
        // pointer stays valid until `bd_close` in `Drop`, after which libbluray
        // no longer calls back. Passing a null buffer selects callback mode.
        //
        // Both callbacks are needed: HDMV menus and PG subtitles arrive only
        // as indexed (YUV) overlays, BD-J graphics only as ARGB.
        unsafe {
            ffi::bd_register_overlay_proc(self.bd.as_ptr(), handle, Some(yuv_overlay_cb));
            ffi::bd_register_argb_overlay_proc(
                self.bd.as_ptr(),
                handle,
                Some(argb_overlay_cb),
                std::ptr::null_mut(),
            );
        }
        self.compositor = Some(compositor);
    }

    /// Start navigation-mode playback from the First Play title (full menus).
    pub fn play(&mut self) -> Result<()> {
        check(unsafe { ffi::bd_play(self.bd.as_ptr()) }, "bd_play")?;
        self.navigation = true;
        Ok(())
    }

    /// Play a playlist directly, without menus (e.g. to resume a bookmark).
    /// Menu functions are unavailable until [`Disc::play`] is called again.
    pub fn play_playlist(&mut self, playlist: u32) -> Result<()> {
        // SAFETY: valid handle; a null event initialises the event queue,
        // which non-navigation playback needs for `bd_get_event`.
        unsafe { ffi::bd_get_event(self.bd.as_ptr(), std::ptr::null_mut()) };
        check(
            unsafe { ffi::bd_select_playlist(self.bd.as_ptr(), playlist) },
            "bd_select_playlist",
        )?;
        self.navigation = false;
        self.pending = None;
        Ok(())
    }

    /// `true` while playing with menus ([`Disc::play`]).
    pub fn is_navigation(&self) -> bool {
        self.navigation
    }

    /// Jump to a title from the disc index (0 = Top Menu) in navigation mode.
    pub fn play_title(&mut self, title: u32) -> Result<()> {
        check(
            unsafe { ffi::bd_play_title(self.bd.as_ptr(), title) },
            "bd_play_title",
        )
    }

    /// Open the Top Menu. `pts` is the current position, used for resume.
    pub fn menu_call(&mut self, pts: Option<i64>) -> Result<()> {
        check(
            unsafe { ffi::bd_menu_call(self.bd.as_ptr(), pts.unwrap_or(-1)) },
            "bd_menu_call",
        )
    }

    /// Send a remote-control key to the menu engine.
    pub fn user_input(&mut self, pts: Option<i64>, key: Key) -> Result<()> {
        let r = unsafe { ffi::bd_user_input(self.bd.as_ptr(), pts.unwrap_or(-1), key.raw()) };
        if r < 0 {
            Err(Error::Call("bd_user_input"))
        } else {
            Ok(())
        }
    }

    /// Mouse move/hover over the menu, in video-frame coordinates.
    pub fn mouse_select(&mut self, pts: Option<i64>, x: u16, y: u16) -> Result<()> {
        let r = unsafe { ffi::bd_mouse_select(self.bd.as_ptr(), pts.unwrap_or(-1), x, y) };
        if r < 0 {
            Err(Error::Call("bd_mouse_select"))
        } else {
            Ok(())
        }
    }

    /// Continue after a still-mode clip.
    pub fn skip_still(&mut self) -> Result<()> {
        check(
            unsafe { ffi::bd_read_skip_still(self.bd.as_ptr()) },
            "bd_read_skip_still",
        )
    }

    /// Seek within the current playlist.
    pub fn seek_time(&mut self, time: Duration) -> Result<()> {
        let tick =
            u64::try_from(time.as_micros() * u128::from(CLOCK_HZ) / 1_000_000).unwrap_or(u64::MAX);
        // SAFETY: valid handle.
        let r = unsafe { ffi::bd_seek_time(self.bd.as_ptr(), tick) };
        if r < 0 {
            Err(Error::Call("bd_seek_time"))
        } else {
            Ok(())
        }
    }

    /// Current playback position.
    pub fn position(&self) -> Duration {
        ticks(unsafe { ffi::bd_tell_time(self.bd.as_ptr()) })
    }

    /// Read transport-stream data in navigation mode.
    ///
    /// `buf` should be a multiple of [`ALIGNED_UNIT_SIZE`](crate::ALIGNED_UNIT_SIZE).
    /// Pending events are always returned before more data.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<ReadOutcome> {
        if let Some(event) = self.pending.take() {
            return Ok(ReadOutcome::Event(event));
        }
        if !self.navigation {
            return self.read_direct(buf);
        }
        let len = i32::try_from(buf.len()).unwrap_or(i32::MAX);
        let mut ev = ffi::BD_EVENT { event: 0, param: 0 };
        // SAFETY: `buf` is valid for `len` bytes; `ev` is a valid out-param.
        let n = unsafe { ffi::bd_read_ext(self.bd.as_ptr(), buf.as_mut_ptr(), len, &mut ev) };

        if n < 0 {
            return Err(Error::Fatal);
        }
        let event = Event::from_raw(ev.event, ev.param);
        Ok(match (n, event) {
            (0, Some(event)) => ReadOutcome::Event(event),
            (0, None) => ReadOutcome::Empty,
            (n, event) => {
                self.pending = event;
                ReadOutcome::Data(n as usize)
            }
        })
    }

    /// Non-navigation read: events come from a separate queue.
    fn read_direct(&mut self, buf: &mut [u8]) -> Result<ReadOutcome> {
        let mut ev = ffi::BD_EVENT { event: 0, param: 0 };
        // SAFETY: valid handle and out-param.
        if unsafe { ffi::bd_get_event(self.bd.as_ptr(), &mut ev) } != 0 {
            if let Some(event) = Event::from_raw(ev.event, ev.param) {
                return Ok(ReadOutcome::Event(event));
            }
        }
        let len = i32::try_from(buf.len()).unwrap_or(i32::MAX);
        // SAFETY: `buf` is valid for `len` bytes.
        match unsafe { ffi::bd_read(self.bd.as_ptr(), buf.as_mut_ptr(), len) } {
            n if n < 0 => Err(Error::Fatal),
            0 => Ok(ReadOutcome::Empty), // end of playlist
            n => Ok(ReadOutcome::Data(n as usize)),
        }
    }

    fn set_int(&mut self, id: u32, value: u32) -> Result<()> {
        check(
            unsafe { ffi::bd_set_player_setting(self.bd.as_ptr(), id, value) },
            "bd_set_player_setting",
        )
    }

    fn set_str(&mut self, id: u32, value: &str) -> Result<()> {
        let c = CString::new(value).map_err(|_| Error::Call("bd_set_player_setting_str"))?;
        check(
            unsafe { ffi::bd_set_player_setting_str(self.bd.as_ptr(), id, c.as_ptr()) },
            "bd_set_player_setting_str",
        )
    }
}

impl Drop for Disc {
    fn drop(&mut self) {
        // SAFETY: handle is valid and closed exactly once. The compositor is
        // dropped afterwards (field drop order), once callbacks have stopped.
        unsafe { ffi::bd_close(self.bd.as_ptr()) };
    }
}

impl std::fmt::Debug for Disc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Disc")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

unsafe extern "C" fn yuv_overlay_cb(handle: *mut c_void, ev: *const ffi::bd_overlay_s) {
    // Never unwind across the FFI boundary.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: as in `argb_overlay_cb`.
        let (Some(compositor), Some(ev)) =
            (unsafe { handle.cast::<Compositor>().as_ref() }, unsafe {
                ev.as_ref()
            })
        else {
            return;
        };
        let (x, y, w, h) = (ev.x, ev.y, ev.w, ev.h);
        let cmd = match ev.cmd {
            0 => Command::Init { x, y, w, h },
            1 => Command::Close { pts: ev.pts },
            2 => Command::Clear,
            3 => {
                let palette = (!ev.palette.is_null()).then(|| {
                    // SAFETY: libbluray palettes always have 256 entries.
                    let entries = unsafe { std::slice::from_raw_parts(ev.palette, 256) };
                    let mut out = [0u32; 256];
                    for (o, e) in out.iter_mut().zip(entries) {
                        *o = ycbcr_to_argb(e.Y, e.Cb, e.Cr, e.T);
                    }
                    out
                });
                let indices = (!ev.img.is_null()).then(|| {
                    let (wu, hu) = (usize::from(w), usize::from(h));
                    // Upper bound on runs: one per pixel plus an EOL per row.
                    let max_runs = wu * hu + hu;
                    let img = ev.img;
                    // SAFETY: libbluray's RLE buffer covers the whole `w`x`h`
                    // image (plus EOL markers); `decode_rle` stops once the
                    // image is full (never reading past it), and `max_runs`
                    // bounds the walk regardless.
                    let runs = (0..max_runs).map(move |i| {
                        let e = unsafe { &*img.add(i) };
                        (e.len, e.color)
                    });
                    decode_rle(runs, wu, hu)
                });
                let cmd = Command::DrawIndexed {
                    x,
                    y,
                    w,
                    h,
                    indices: indices.as_deref(),
                    palette: palette.as_ref(),
                };
                compositor.apply(ev.plane, cmd);
                return;
            }
            4 => Command::Wipe { x, y, w, h },
            5 => Command::Hide { pts: ev.pts },
            6 => Command::Flush { pts: ev.pts },
            _ => return,
        };
        compositor.apply(ev.plane, cmd);
    }));
}

unsafe extern "C" fn argb_overlay_cb(handle: *mut c_void, ev: *const ffi::bd_argb_overlay_s) {
    // Never unwind across the FFI boundary.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `handle` is the `Compositor` registered in `set_overlay_sink`
        // and `ev` is valid for the duration of the callback.
        let (Some(compositor), Some(ev)) =
            (unsafe { handle.cast::<Compositor>().as_ref() }, unsafe {
                ev.as_ref()
            })
        else {
            return;
        };
        let cmd = match ev.cmd {
            0 => Command::Init {
                x: ev.x,
                y: ev.y,
                w: ev.w,
                h: ev.h,
            },
            1 => Command::Close { pts: ev.pts },
            3 => {
                let stride = usize::from(ev.stride);
                let argb = (!ev.argb.is_null() && ev.h > 0).then(|| {
                    let len = stride * (usize::from(ev.h) - 1) + usize::from(ev.w);
                    // SAFETY: libbluray provides `h` lines of `stride` pixels.
                    unsafe { std::slice::from_raw_parts(ev.argb, len) }
                });
                Command::Draw {
                    x: ev.x,
                    y: ev.y,
                    w: ev.w,
                    h: ev.h,
                    stride,
                    argb,
                }
            }
            6 => Command::Flush { pts: ev.pts },
            _ => return,
        };
        compositor.apply(ev.plane, cmd);
    }));
}

fn check(ret: i32, call: &'static str) -> Result<()> {
    if ret == 0 {
        Err(Error::Call(call))
    } else {
        Ok(())
    }
}

fn ticks(t: u64) -> Duration {
    Duration::from_micros(t.saturating_mul(1_000_000) / CLOCK_HZ)
}

fn lang(raw: &[u8; 4]) -> String {
    raw.iter()
        .take_while(|&&b| b != 0)
        .map(|&b| char::from(b))
        .collect()
}

fn to_cstring(p: &Path) -> Result<CString> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| Error::InvalidPath(p.to_path_buf()))
}

unsafe fn opt_string(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        // SAFETY: caller guarantees `p` is a valid C string.
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_pts_to_playlist_time() {
        let info = PlaylistInfo {
            playlist: 100,
            duration: Duration::from_secs(20),
            chapters: vec![],
            angle_count: 1,
            clips: vec![
                ClipTiming {
                    start_time: 0,
                    in_time: 900_000,
                    out_time: 1_800_000,
                },
                ClipTiming {
                    start_time: 900_000,
                    in_time: 90_000,
                    out_time: 990_000,
                },
            ],
        };
        assert_eq!(
            info.playlist_time(0, 900_000 + 90_000),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            info.playlist_time(1, 90_000 + 180_000),
            Some(Duration::from_secs(12))
        );
        assert_eq!(info.playlist_time(0, 10), None, "before clip start");
        assert_eq!(info.playlist_time(5, 0), None, "no such clip");
    }
}
