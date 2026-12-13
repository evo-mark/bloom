//! A DVD opened with libdvdnav: its titles and streams, the blocks and
//! events of playback, and the viewer's input to its menus.

use std::ffi::{CStr, CString, c_void};
use std::path::Path;
use std::time::Duration;

use crate::ffi::{self, Api};

/// A DVD sector, and one MPEG program stream pack.
pub const BLOCK: usize = 2048;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("DVD playback needs libdvdnav, which isn't installed ({0})")]
    NoLibrary(&'static str),
    #[error("can't open the DVD: {0}")]
    Open(String),
    #[error("DVD read failed: {0}")]
    Read(String),
}

/// Where the DVD's virtual machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    FirstPlay,
    /// A title: the film, an extra…
    Title,
    /// The disc's own menus (video manager)…
    VideoManagerMenu,
    /// …or a title set's.
    TitleSetMenu,
}

impl Domain {
    fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::FirstPlay,
            2 => Self::Title,
            4 => Self::VideoManagerMenu,
            _ => Self::TitleSetMenu,
        }
    }

    pub fn is_menu(self) -> bool {
        matches!(self, Self::VideoManagerMenu | Self::TitleSetMenu)
    }
}

/// What playback produced: stream data, or news from the navigator.
#[derive(Debug)]
pub enum Read<'a> {
    /// An MPEG-PS pack to decode. `nav` packs carry the navigation data
    /// that [`Dvd::nav_timing`] and the menu buttons read.
    Block {
        data: &'a [u8],
        nav: bool,
    },
    Event(Event),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Show the last picture for this long (`None`: until the viewer acts),
    /// then [`Dvd::skip_still`]. Repeated on every read while it lasts.
    Still(Option<Duration>),
    /// The subpicture stream to show changed (physical stream numbers for
    /// each display shape; bit 7 set: only forced subpictures).
    SpuStream {
        wide: i32,
        letterbox: i32,
    },
    /// The audio stream to play changed (physical number).
    AudioStream(i32),
    /// Another title set or domain: its streams may differ.
    TitleSet {
        domain: Domain,
    },
    Cell(Cell),
    /// The disc has finished.
    Stop,
    /// The selected button changed (or was hidden).
    Highlight {
        shown: bool,
        button: u32,
    },
    /// The subpicture palette: 16 colours as `0x00YYCrCb`.
    Palette([u32; 16]),
    /// A jump: what's buffered is stale.
    Jump,
    /// Wait for what's buffered to play, then [`Dvd::skip_wait`].
    Wait,
    /// Nothing happened (read again).
    Nothing,
}

/// A new cell (a stretch of a program chain) began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub number: u32,
    /// Where it starts in its program chain, as libdvdnav says (not to be
    /// relied on: wrong on some discs; [`Dvd::read_time`] is right).
    pub start: Duration,
    pub length: Duration,
    /// The program chain's length (a title's, in the Title domain).
    pub chain_length: Duration,
}

/// A NAV packet's timing: the stream time of its video and the title time
/// it's at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavTiming {
    /// The first video presentation time of the VOBU (90 kHz).
    pub start_ptm: u32,
    pub end_ptm: u32,
    /// How far into its cell the VOBU starts.
    pub cell_elapsed: Duration,
}

/// A title of the disc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleInfo {
    /// From 1.
    pub number: u32,
    pub duration: Duration,
    /// Chapter start times.
    pub chapters: Vec<Duration>,
    pub angles: u32,
}

/// An audio stream of the current title set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioStream {
    /// Logical number, from 0 (as menus and remotes count them).
    pub logical: u8,
    /// Physical number in the stream (0..=7).
    pub physical: u8,
    /// ISO 639-1 code, if given.
    pub language: Option<String>,
    pub format: AudioFormat,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Ac3,
    Mpeg,
    Lpcm,
    Dts,
    Sdds,
    Unknown,
}

impl AudioStream {
    /// The MPEG-PS stream id FFmpeg gives the stream: private stream 1's
    /// substream for AC-3, DTS and LPCM, else the MPEG audio stream's own.
    pub fn stream_id(&self) -> u16 {
        let n = u16::from(self.physical);
        match self.format {
            AudioFormat::Dts => 0x88 + n,
            AudioFormat::Lpcm => 0xa0 + n,
            AudioFormat::Mpeg => 0x1c0 + n,
            AudioFormat::Ac3 | AudioFormat::Sdds | AudioFormat::Unknown => 0x80 + n,
        }
    }
}

/// A subpicture (subtitle) stream of the current title set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpuStream {
    pub logical: u8,
    /// Physical number of its widescreen version (0..=31).
    pub physical: u8,
    pub language: Option<String>,
}

/// An open DVD. libdvdnav's handle isn't thread-safe: keep it on one thread
/// (it may move between threads).
pub struct Dvd {
    api: &'static Api,
    nav: *mut ffi::dvdnav_t,
    buf: Box<[u8; BLOCK]>,
}

// SAFETY: the handle is only used through `&mut self`.
unsafe impl Send for Dvd {}

impl Drop for Dvd {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe { (self.api.close)(self.nav) };
    }
}

/// libdvdnav's two-letter language code (`0xffff` or 0: none).
fn language(code: u16) -> Option<String> {
    let [a, b] = code.to_be_bytes();
    (a.is_ascii_alphabetic() && b.is_ascii_alphabetic())
        .then(|| String::from_utf8(vec![a.to_ascii_lowercase(), b.to_ascii_lowercase()]).ok())
        .flatten()
}

impl Dvd {
    /// Open the DVD in a drive, a `VIDEO_TS` folder (or the one above it) or
    /// an image. Reads its menus' information: quick from a file, a few
    /// seconds from a drive.
    pub fn open(source: &Path) -> Result<Self, Error> {
        let api = ffi::api().map_err(Error::NoLibrary)?;
        let path = CString::new(source.as_os_str().as_encoded_bytes())
            .map_err(|e| Error::Open(e.to_string()))?;
        let mut nav = std::ptr::null_mut();
        // SAFETY: valid out-pointer and path.
        let status = unsafe { (api.open)(&mut nav, path.as_ptr()) };
        if status != ffi::STATUS_OK || nav.is_null() {
            let why = if nav.is_null() {
                "not a DVD-Video disc".to_string()
            } else {
                // SAFETY: a handle open() made (it fills one in on failure
                // too, to say why), closed after.
                let why = unsafe { error_string(api, nav) };
                unsafe { (api.close)(nav) };
                why
            };
            return Err(Error::Open(why));
        }
        let mut dvd = Self {
            api,
            nav,
            buf: Box::new([0; BLOCK]),
        };
        // SAFETY: open handle.
        unsafe {
            (api.set_readahead_flag)(nav, 1);
            // Program-chain (title) timing, not cell timing, for seeks.
            (api.set_PGC_positioning_flag)(nav, 1);
            // A player of every region: the disc's own region check passes.
            (api.set_region_mask)(nav, 0xff);
        }
        dvd.set_languages("en", "en", "en");
        Ok(dvd)
    }

    fn error(&self) -> String {
        // SAFETY: open handle.
        unsafe { error_string(self.api, self.nav) }
    }

    fn check(&self, status: ffi::Status) -> Result<(), Error> {
        if status == ffi::STATUS_OK {
            Ok(())
        } else {
            Err(Error::Read(self.error()))
        }
    }

    /// Languages (ISO 639-1) to choose menus, audio and subtitles by, where
    /// the disc offers a choice.
    pub fn set_languages(&mut self, menu: &str, audio: &str, subtitles: &str) {
        for (code, f) in [
            (menu, self.api.menu_language_select),
            (audio, self.api.audio_language_select),
            (subtitles, self.api.spu_language_select),
        ] {
            let Ok(mut code) = CString::new(code).map(CString::into_bytes_with_nul) else {
                continue;
            };
            // SAFETY: open handle; a NUL-terminated code it only reads.
            unsafe { f(self.nav, code.as_mut_ptr().cast()) };
        }
    }

    /// The disc's own name for itself (often its volume label).
    pub fn title_string(&self) -> Option<String> {
        let mut s = std::ptr::null();
        // SAFETY: open handle; the string is libdvdnav's, copied at once.
        unsafe {
            if (self.api.get_title_string)(self.nav, &mut s) != ffi::STATUS_OK || s.is_null() {
                return None;
            }
            let s = CStr::from_ptr(s).to_string_lossy().trim().to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    /// The disc's serial number, if it has one: with the title, enough to
    /// tell discs apart.
    pub fn serial_string(&self) -> Option<String> {
        let mut s = std::ptr::null();
        // SAFETY: as `title_string`.
        unsafe {
            if (self.api.get_serial_string)(self.nav, &mut s) != ffi::STATUS_OK || s.is_null() {
                return None;
            }
            let s = CStr::from_ptr(s).to_string_lossy().trim().to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    /// Next block or event. The block borrows the handle's buffer.
    pub fn read(&mut self) -> Result<Read<'_>, Error> {
        let (mut event, mut len) = (0i32, 0i32);
        // SAFETY: open handle; the buffer holds a block.
        let status = unsafe {
            (self.api.get_next_block)(self.nav, self.buf.as_mut_ptr(), &mut event, &mut len)
        };
        self.check(status)?;
        let buf = &self.buf[..];
        let read = |len: usize| &buf[..len.min(BLOCK)];
        let event = match event {
            ffi::BLOCK_OK | ffi::NAV_PACKET => {
                return Ok(Read::Block {
                    data: read(usize::try_from(len).unwrap_or(0)),
                    nav: event == ffi::NAV_PACKET,
                });
            }
            ffi::STILL_FRAME => {
                let e: ffi::StillEvent = event_data::<ffi::StillEvent>(buf);
                Event::Still(
                    (e.length != 0xff)
                        .then(|| Duration::from_secs(u64::try_from(e.length).unwrap_or(0))),
                )
            }
            ffi::SPU_STREAM_CHANGE => {
                let e: ffi::SpuStreamChangeEvent = event_data::<ffi::SpuStreamChangeEvent>(buf);
                Event::SpuStream {
                    wide: e.physical_wide,
                    letterbox: e.physical_letterbox,
                }
            }
            ffi::AUDIO_STREAM_CHANGE => {
                let e: ffi::AudioStreamChangeEvent = event_data::<ffi::AudioStreamChangeEvent>(buf);
                Event::AudioStream(e.physical)
            }
            ffi::VTS_CHANGE => {
                let e: ffi::VtsChangeEvent = event_data::<ffi::VtsChangeEvent>(buf);
                Event::TitleSet {
                    domain: Domain::from_raw(e.new_domain),
                }
            }
            ffi::CELL_CHANGE => {
                let e: ffi::CellChangeEvent = event_data::<ffi::CellChangeEvent>(buf);
                Event::Cell(Cell {
                    number: u32::try_from(e.cell).unwrap_or(0),
                    start: ticks(e.cell_start),
                    length: ticks(e.cell_length),
                    chain_length: ticks(e.pgc_length),
                })
            }
            ffi::STOP => Event::Stop,
            ffi::HIGHLIGHT => {
                // dvdnav_highlight_event_t: display, palette, sx, sy, ex, ey,
                // pts, buttonN.
                let shown = i32::from_ne_bytes(buf[0..4].try_into().unwrap_or_default());
                let button = u32::from_ne_bytes(buf[20..24].try_into().unwrap_or_default());
                Event::Highlight {
                    shown: shown != 0,
                    button,
                }
            }
            ffi::SPU_CLUT_CHANGE => {
                let mut palette = [0u32; 16];
                for (i, c) in palette.iter_mut().enumerate() {
                    *c = u32::from_ne_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap_or_default());
                }
                Event::Palette(palette)
            }
            ffi::HOP_CHANNEL => Event::Jump,
            ffi::WAIT => Event::Wait,
            ffi::NOP => Event::Nothing,
            other => {
                tracing::debug!(event = other, "unknown libdvdnav event");
                Event::Nothing
            }
        };
        Ok(Read::Event(event))
    }

    /// End a still early (or when its time is up).
    pub fn skip_still(&mut self) {
        // SAFETY: open handle.
        unsafe { (self.api.still_skip)(self.nav) };
    }

    /// Carry on after [`Event::Wait`].
    pub fn skip_wait(&mut self) {
        // SAFETY: open handle.
        unsafe { (self.api.wait_skip)(self.nav) };
    }

    /// The disc's titles.
    pub fn titles(&mut self) -> Vec<TitleInfo> {
        let mut count = 0;
        // SAFETY: open handle.
        if unsafe { (self.api.get_number_of_titles)(self.nav, &mut count) } != ffi::STATUS_OK {
            return Vec::new();
        }
        (1..=count)
            .filter_map(|n| {
                let (duration, chapters) = self.describe_title(n)?;
                let mut angles = 1;
                // SAFETY: open handle.
                unsafe { (self.api.get_number_of_angles)(self.nav, n, &mut angles) };
                Some(TitleInfo {
                    number: n as u32,
                    duration,
                    chapters,
                    angles: angles.max(1) as u32,
                })
            })
            .collect()
    }

    /// Title `n`'s length and chapter starts.
    pub fn describe_title(&mut self, n: i32) -> Option<(Duration, Vec<Duration>)> {
        unsafe extern "C" {
            fn free(p: *mut c_void);
        }
        let mut times: *mut u64 = std::ptr::null_mut();
        let mut duration = 0u64;
        // SAFETY: open handle; `times` is malloc'd by libdvdnav, freed here.
        let ends: Vec<u64> = unsafe {
            let count = (self.api.describe_title_chapters)(self.nav, n, &mut times, &mut duration);
            if times.is_null() {
                return None;
            }
            let ends = std::slice::from_raw_parts(times, count as usize).to_vec();
            free(times.cast());
            ends
        };
        Some((ticks(duration as i64), chapter_starts(&ends)))
    }

    /// The title playing and its chapter (from 1), or `None` in menus.
    pub fn title_and_chapter(&self) -> Option<(u32, u32)> {
        let (mut title, mut part) = (0, 0);
        // SAFETY: open handle.
        let ok = unsafe { (self.api.current_title_info)(self.nav, &mut title, &mut part) };
        (ok == ffi::STATUS_OK && title > 0).then(|| (title as u32, part.max(1) as u32))
    }

    /// The domain playback is in.
    pub fn in_title(&self) -> bool {
        // SAFETY: open handle.
        unsafe { (self.api.is_domain_vts)(self.nav) == 1 }
    }

    /// Where reading is in the title (ahead of what's shown).
    pub fn read_time(&self) -> Duration {
        // SAFETY: open handle.
        ticks(unsafe { (self.api.get_current_time)(self.nav) })
    }

    /// The NAV packet last read's timing.
    pub fn nav_timing(&self) -> Option<NavTiming> {
        // SAFETY: open handle; the packets are libdvdread's `pci_t` and
        // `dsi_t`, packed, numbers in host order: `pci_gi.vobu_s_ptm` and
        // `vobu_e_ptm` at bytes 12 and 16, `dsi_gi.c_eltm` (BCD time) at 28.
        unsafe {
            let pci = (self.api.get_current_nav_pci)(self.nav).cast::<u8>();
            let dsi = (self.api.get_current_nav_dsi)(self.nav).cast::<u8>();
            if pci.is_null() || dsi.is_null() {
                return None;
            }
            let start_ptm = pci.add(12).cast::<u32>().read_unaligned();
            let end_ptm = pci.add(16).cast::<u32>().read_unaligned();
            let mut eltm = [0u8; 4];
            std::ptr::copy_nonoverlapping(dsi.add(28), eltm.as_mut_ptr(), 4);
            Some(NavTiming {
                start_ptm,
                end_ptm,
                cell_elapsed: bcd_time(eltm),
            })
        }
    }

    /// Video size (720×480 or ×576, or smaller) and whether it's 16:9.
    pub fn video_format(&self) -> ((u32, u32), bool) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: open handle.
        unsafe {
            (self.api.get_video_resolution)(self.nav, &mut w, &mut h);
            let wide = (self.api.get_video_aspect)(self.nav) == 3;
            ((w, h), wide)
        }
    }

    /// The current title set's (or menu's) audio streams.
    pub fn audio_streams(&self) -> Vec<AudioStream> {
        (0..8u8)
            .filter_map(|logical| {
                // SAFETY: open handle.
                unsafe {
                    let physical = (self.api.get_audio_logical_stream)(self.nav, logical);
                    let physical = u8::try_from(physical).ok()?;
                    let format = match (self.api.audio_stream_format)(self.nav, logical) {
                        ffi::FORMAT_AC3 => AudioFormat::Ac3,
                        ffi::FORMAT_MPEGAUDIO => AudioFormat::Mpeg,
                        ffi::FORMAT_LPCM => AudioFormat::Lpcm,
                        ffi::FORMAT_DTS => AudioFormat::Dts,
                        ffi::FORMAT_SDDS => AudioFormat::Sdds,
                        _ => AudioFormat::Unknown,
                    };
                    Some(AudioStream {
                        logical,
                        physical: physical & 0x07,
                        language: language((self.api.audio_stream_to_lang)(self.nav, logical)),
                        format,
                        channels: (self.api.audio_stream_channels)(self.nav, logical),
                    })
                }
            })
            .collect()
    }

    /// The current title set's (or menu's) subpicture streams.
    pub fn spu_streams(&self) -> Vec<SpuStream> {
        (0..32u8)
            .filter_map(|logical| {
                // SAFETY: open handle.
                unsafe {
                    let physical = (self.api.get_spu_logical_stream)(self.nav, logical);
                    let physical = u8::try_from(physical).ok()?;
                    Some(SpuStream {
                        logical,
                        physical: physical & 0x1f,
                        language: language((self.api.spu_stream_to_lang)(self.nav, logical)),
                    })
                }
            })
            .collect()
    }

    /// The physical audio stream the disc has chosen, if any.
    pub fn active_audio(&self) -> Option<u8> {
        // SAFETY: open handle.
        u8::try_from(unsafe { (self.api.get_active_audio_stream)(self.nav) }).ok()
    }

    /// The physical subpicture stream the disc has chosen, and whether it's
    /// shown (else only its forced subpictures are).
    pub fn active_spu(&self) -> Option<(u8, bool)> {
        // SAFETY: open handle.
        let raw = unsafe { (self.api.get_active_spu_stream)(self.nav) };
        // -1: none; bit 7: chosen but hidden.
        (raw != -1).then_some(((raw as u8) & 0x1f, raw as u8 & 0x80 == 0))
    }

    /// Camera angle shown (from 1) and how many there are.
    pub fn angle(&self) -> (u32, u32) {
        let (mut current, mut count) = (0, 0);
        // SAFETY: open handle.
        unsafe { (self.api.get_angle_info)(self.nav, &mut current, &mut count) };
        (current.max(1) as u32, count.max(1) as u32)
    }

    pub fn set_angle(&mut self, angle: u32) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.angle_change)(self.nav, angle as i32) };
        self.check(status)
    }

    pub fn play_title(&mut self, title: u32) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.title_play)(self.nav, title as i32) };
        self.check(status)
    }

    /// Play `title` from chapter `chapter` (from 1).
    pub fn play_chapter(&mut self, title: u32, chapter: u32) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.part_play)(self.nav, title as i32, chapter as i32) };
        self.check(status)
    }

    /// Go to `time` in the title playing.
    pub fn seek(&mut self, time: Duration) -> Result<(), Error> {
        let ticks = (time.as_micros() * 9 / 100) as u64;
        // SAFETY: open handle. The time map is exact where the disc has one.
        let status = unsafe { (self.api.jump_to_sector_by_time)(self.nav, ticks, ffi::SEEK_SET) };
        if status == ffi::STATUS_OK {
            return Ok(());
        }
        // SAFETY: open handle.
        let status = unsafe { (self.api.time_search)(self.nav, ticks) };
        self.check(status)
    }

    /// Where reading is in the program chain, in blocks from its start.
    pub fn position(&self) -> Option<u32> {
        let (mut pos, mut len) = (0, 0);
        // SAFETY: open handle.
        let status = unsafe { (self.api.get_position)(self.nav, &mut pos, &mut len) };
        (status == ffi::STATUS_OK).then_some(pos)
    }

    /// Go to the VOBU at or before `block` in the program chain (as
    /// [`Self::position`] counts), by the disc's address map.
    pub fn seek_block(&mut self, block: u32) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.sector_search)(self.nav, i64::from(block), ffi::SEEK_SET) };
        self.check(status)
    }

    pub fn next_chapter(&mut self) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.next_pg_search)(self.nav) };
        self.check(status)
    }

    pub fn previous_chapter(&mut self) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.prev_pg_search)(self.nav) };
        self.check(status)
    }

    /// The title menu (the disc's main menu), else its root menu.
    pub fn title_menu(&mut self) -> Result<(), Error> {
        // SAFETY: open handle.
        if unsafe { (self.api.menu_call)(self.nav, ffi::MENU_TITLE) } == ffi::STATUS_OK {
            return Ok(());
        }
        self.root_menu()
    }

    /// The title's own menu (chapters, languages…), else the title menu.
    pub fn root_menu(&mut self) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.menu_call)(self.nav, ffi::MENU_ROOT) };
        self.check(status)
    }

    /// Leave a menu: back to where it was called from.
    pub fn resume(&mut self) -> Result<(), Error> {
        // SAFETY: open handle.
        let status = unsafe { (self.api.menu_call)(self.nav, ffi::MENU_ESCAPE) };
        self.check(status)
    }

    /// The menu's buttons are there to press.
    fn pci(&self) -> Option<*mut ffi::pci_t> {
        // SAFETY: open handle.
        let pci = unsafe { (self.api.get_current_nav_pci)(self.nav) };
        (!pci.is_null()).then_some(pci)
    }

    /// Move the selection, press it, or pick a button by number.
    pub fn press(&mut self, button: Button) -> Result<(), Error> {
        let pci = self.pci().ok_or_else(|| Error::Read("no menu".into()))?;
        let api = self.api;
        // SAFETY: open handle and its current NAV packet.
        let status = unsafe {
            match button {
                Button::Up => (api.upper_button_select)(self.nav, pci),
                Button::Down => (api.lower_button_select)(self.nav, pci),
                Button::Left => (api.left_button_select)(self.nav, pci),
                Button::Right => (api.right_button_select)(self.nav, pci),
                Button::Activate => (api.button_activate)(self.nav, pci),
                Button::Number(n) => (api.button_select_and_activate)(self.nav, pci, n as i32),
            }
        };
        self.check(status)
    }

    /// Select the button under the pointer (in video pixels).
    pub fn mouse_select(&mut self, x: u32, y: u32) -> Result<(), Error> {
        let pci = self.pci().ok_or_else(|| Error::Read("no menu".into()))?;
        // SAFETY: open handle and its current NAV packet.
        let status = unsafe { (self.api.mouse_select)(self.nav, pci, x as i32, y as i32) };
        self.check(status)
    }

    /// Press the button under the pointer (in video pixels).
    pub fn mouse_activate(&mut self, x: u32, y: u32) -> Result<(), Error> {
        let pci = self.pci().ok_or_else(|| Error::Read("no menu".into()))?;
        // SAFETY: open handle and its current NAV packet.
        let status = unsafe { (self.api.mouse_activate)(self.nav, pci, x as i32, y as i32) };
        self.check(status)
    }

    /// The selected button and how it's drawn, if the menu has buttons.
    /// `pressed`: as it's drawn while being pressed.
    pub fn highlight(&self, pressed: bool) -> Option<crate::spu::Highlight> {
        let pci = self.pci()?;
        let mut button = 0;
        let mut area = ffi::HighlightArea::default();
        // SAFETY: open handle and its current NAV packet.
        unsafe {
            if (self.api.get_current_highlight)(self.nav, &mut button) != ffi::STATUS_OK
                || button <= 0
                || (self.api.get_highlight_area)(pci, button, i32::from(pressed), &mut area)
                    != ffi::STATUS_OK
            {
                return None;
            }
        }
        Some(crate::spu::Highlight {
            x0: area.sx,
            y0: area.sy,
            x1: area.ex,
            y1: area.ey,
            colors: crate::spu::nibbles((area.palette >> 16) as u16),
            alpha: crate::spu::nibbles(area.palette as u16),
        })
    }
}

/// Menu buttons and remote keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    Activate,
    /// Press button `n` (from 1), as a remote's number keys do.
    Number(u32),
}

/// # Safety
/// `nav` must be a handle `open` returned.
unsafe fn error_string(api: &Api, nav: *mut ffi::dvdnav_t) -> String {
    // SAFETY: per the contract; the string is the handle's own.
    unsafe {
        let s = (api.err_to_string)(nav);
        if s.is_null() {
            "unknown error".into()
        } else {
            CStr::from_ptr(s).to_string_lossy().into_owned()
        }
    }
}

/// An event's data, which libdvdnav leaves in the block buffer as a `T`.
fn event_data<T: Copy + Default>(buf: &[u8]) -> T {
    if buf.len() < std::mem::size_of::<T>() {
        return T::default();
    }
    // SAFETY: long enough, and `T` is plain C data (any bytes are valid).
    unsafe { buf.as_ptr().cast::<T>().read_unaligned() }
}

/// 90 kHz ticks as a duration (0 for negative).
pub fn ticks(t: i64) -> Duration {
    Duration::from_micros(u64::try_from(t).unwrap_or(0) * 100 / 9)
}

/// libdvdnav gives each chapter's end: the starts are 0 and all but the
/// last end.
fn chapter_starts(ends: &[u64]) -> Vec<Duration> {
    std::iter::once(0)
        .chain(ends.iter().copied().take(ends.len().saturating_sub(1)))
        .map(|t| ticks(t as i64))
        .take(ends.len().max(1))
        .collect()
}

/// A DVD time (`dvd_time_t`): hours, minutes, seconds in BCD, then the
/// frame number (BCD, low 6 bits) and frame rate (top 2: 1 = 25, 3 = 30).
fn bcd_time([h, m, s, f]: [u8; 4]) -> Duration {
    let bcd = |b: u8| u64::from(b >> 4) * 10 + u64::from(b & 0x0f);
    let fps = if f >> 6 == 1 { 25 } else { 30 };
    let frames = bcd(f & 0x3f);
    Duration::from_secs(bcd(h) * 3600 + bcd(m) * 60 + bcd(s))
        + Duration::from_millis(frames * 1000 / fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes() {
        assert_eq!(language(u16::from_be_bytes(*b"en")), Some("en".into()));
        assert_eq!(language(0xffff), None);
        assert_eq!(language(0), None);
    }

    #[test]
    fn dvd_times() {
        assert_eq!(
            bcd_time([0x01, 0x23, 0x45, 0x40 | 0x12]),
            Duration::from_secs(3600 + 23 * 60 + 45) + Duration::from_millis(480)
        );
    }

    #[test]
    fn chapters_from_ends() {
        let s = |secs: u64| secs * 90_000;
        assert_eq!(
            chapter_starts(&[s(60), s(120), s(200)]),
            [0, 60, 120].map(Duration::from_secs)
        );
        assert_eq!(chapter_starts(&[]), [Duration::ZERO]);
    }

    #[test]
    fn audio_stream_ids() {
        let stream = |format, physical| AudioStream {
            logical: 0,
            physical,
            language: None,
            format,
            channels: 2,
        };
        assert_eq!(stream(AudioFormat::Ac3, 1).stream_id(), 0x81);
        assert_eq!(stream(AudioFormat::Dts, 0).stream_id(), 0x88);
        assert_eq!(stream(AudioFormat::Lpcm, 2).stream_id(), 0xa2);
        assert_eq!(stream(AudioFormat::Mpeg, 0).stream_id(), 0x1c0);
    }
}
