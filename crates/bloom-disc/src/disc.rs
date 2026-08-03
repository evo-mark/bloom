//! The [`Disc`] handle: open, inspect, and drive navigation-mode playback.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;

use libbluray_sys as ffi;

use crate::overlay::{Command, Compositor, OverlaySink};
use crate::settings::{self, PlayerSettings};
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
    /// Disc is a UHD (2160p) disc.
    pub uhd: bool,
    pub content_3d: bool,
    pub aacs: EncryptionStatus,
    /// libbluray `BD_AACS_*` error code (0 = OK).
    pub aacs_error_code: i32,
    pub aacs_mkb_version: i32,
    pub bdplus: EncryptionStatus,
}

impl DiscInfo {
    /// Can on-disc menus be used at all?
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
        }
    }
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
}

// SAFETY: the BLURAY handle may be moved between threads; it is only ever
// used through `&mut self`, which prevents concurrent access.
unsafe impl Send for Disc {}

impl Disc {
    /// Open a device node (`/dev/sr0`), ISO image, or folder containing `BDMV/`.
    ///
    /// `keydb` is an optional user-supplied libaacs `KEYDB.cfg`; when `None`
    /// libaacs searches its default locations.
    pub fn open(path: impl AsRef<Path>, keydb: Option<&Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let c_path = to_cstring(&path)?;
        let c_keydb = keydb.map(to_cstring).transpose()?;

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
        unsafe {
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
        check(unsafe { ffi::bd_play(self.bd.as_ptr()) }, "bd_play")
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

    /// Current playback position.
    pub fn position(&mut self) -> Duration {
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
            1 => Command::Close,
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
