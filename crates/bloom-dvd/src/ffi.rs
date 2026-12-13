//! libdvdnav's C interface (6.1), loaded at runtime: Bloom starts (and
//! plays everything else) without it, and says what's missing when a DVD
//! is opened. libdvdnav reads the disc with libdvdread, which in turn
//! loads libdvdcss for encrypted (CSS) discs if it's installed.

#![allow(non_camel_case_types, non_snake_case)]

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

pub type dvdnav_t = c_void;
/// libdvdread's `pci_t` (a NAV packet's presentation control info).
pub type pci_t = c_void;
/// libdvdread's `dsi_t` (a NAV packet's search info).
pub type dsi_t = c_void;
pub type Status = i32;

pub const STATUS_OK: Status = 1;

// `get_next_block` events.
pub const BLOCK_OK: i32 = 0;
pub const NOP: i32 = 1;
pub const STILL_FRAME: i32 = 2;
pub const SPU_STREAM_CHANGE: i32 = 3;
pub const AUDIO_STREAM_CHANGE: i32 = 4;
pub const VTS_CHANGE: i32 = 5;
pub const CELL_CHANGE: i32 = 6;
pub const NAV_PACKET: i32 = 7;
pub const STOP: i32 = 8;
pub const HIGHLIGHT: i32 = 9;
pub const SPU_CLUT_CHANGE: i32 = 10;
pub const HOP_CHANNEL: i32 = 12;
pub const WAIT: i32 = 13;

// `DVDMenuID_t`.
pub const MENU_ESCAPE: c_int = 0;
pub const MENU_TITLE: c_int = 2;
pub const MENU_ROOT: c_int = 3;

// `dvdnav_audio_stream_format` results.
pub const FORMAT_AC3: u16 = 0;
pub const FORMAT_MPEGAUDIO: u16 = 3;
pub const FORMAT_LPCM: u16 = 4;
pub const FORMAT_DTS: u16 = 5;
pub const FORMAT_SDDS: u16 = 6;

/// `SEEK_SET`, for `jump_to_sector_by_time`.
pub const SEEK_SET: i32 = 0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct StillEvent {
    /// Seconds; 0xff = until the viewer acts.
    pub length: c_int,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SpuStreamChangeEvent {
    pub physical_wide: i32,
    pub physical_letterbox: i32,
    pub physical_pan_scan: i32,
    pub logical: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioStreamChangeEvent {
    pub physical: i32,
    pub logical: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct VtsChangeEvent {
    pub old_vts: c_int,
    pub old_domain: c_int,
    pub new_vts: c_int,
    pub new_domain: c_int,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CellChangeEvent {
    pub cell: c_int,
    pub pg: c_int,
    /// 90 kHz ticks, like the rest.
    pub cell_length: i64,
    pub pg_length: i64,
    pub pgc_length: i64,
    /// Where the cell starts in its program chain.
    pub cell_start: i64,
    pub pg_start: i64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct HighlightArea {
    /// Colour (high 16 bits) and contrast (low 16) nibbles, one per
    /// subpicture pixel value (0 at the bottom of each half).
    pub palette: u32,
    pub sx: u16,
    pub sy: u16,
    pub ex: u16,
    pub ey: u16,
    pub pts: u32,
    pub button: u32,
}

/// Declares the function table and its loader.
macro_rules! api {
    ($($name:ident : fn($($arg:ty),*) -> $ret:ty;)*) => {
        pub struct Api {
            _lib: libloading::Library,
            $(pub $name: unsafe extern "C" fn($($arg),*) -> $ret,)*
        }

        impl Api {
            fn load(lib: libloading::Library) -> Result<Self, String> {
                // SAFETY: the signatures are libdvdnav 6's.
                unsafe {
                    Ok(Self {
                        $($name: *lib
                            .get(concat!("dvdnav_", stringify!($name), "\0").as_bytes())
                            .map_err(|e| e.to_string())?,)*
                        _lib: lib,
                    })
                }
            }
        }
    };
}

api! {
    open: fn(*mut *mut dvdnav_t, *const c_char) -> Status;
    close: fn(*mut dvdnav_t) -> Status;
    err_to_string: fn(*mut dvdnav_t) -> *const c_char;
    set_readahead_flag: fn(*mut dvdnav_t, i32) -> Status;
    set_PGC_positioning_flag: fn(*mut dvdnav_t, i32) -> Status;
    set_region_mask: fn(*mut dvdnav_t, i32) -> Status;
    menu_language_select: fn(*mut dvdnav_t, *mut c_char) -> Status;
    audio_language_select: fn(*mut dvdnav_t, *mut c_char) -> Status;
    spu_language_select: fn(*mut dvdnav_t, *mut c_char) -> Status;
    get_next_block: fn(*mut dvdnav_t, *mut u8, *mut i32, *mut i32) -> Status;
    still_skip: fn(*mut dvdnav_t) -> Status;
    wait_skip: fn(*mut dvdnav_t) -> Status;
    get_number_of_titles: fn(*mut dvdnav_t, *mut i32) -> Status;
    get_number_of_angles: fn(*mut dvdnav_t, i32, *mut i32) -> Status;
    describe_title_chapters: fn(*mut dvdnav_t, i32, *mut *mut u64, *mut u64) -> u32;
    title_play: fn(*mut dvdnav_t, i32) -> Status;
    part_play: fn(*mut dvdnav_t, i32, i32) -> Status;
    time_search: fn(*mut dvdnav_t, u64) -> Status;
    jump_to_sector_by_time: fn(*mut dvdnav_t, u64, i32) -> Status;
    sector_search: fn(*mut dvdnav_t, i64, i32) -> Status;
    get_position: fn(*mut dvdnav_t, *mut u32, *mut u32) -> Status;
    prev_pg_search: fn(*mut dvdnav_t) -> Status;
    next_pg_search: fn(*mut dvdnav_t) -> Status;
    menu_call: fn(*mut dvdnav_t, c_int) -> Status;
    current_title_info: fn(*mut dvdnav_t, *mut i32, *mut i32) -> Status;
    get_current_time: fn(*mut dvdnav_t) -> i64;
    get_current_nav_pci: fn(*mut dvdnav_t) -> *mut pci_t;
    get_current_nav_dsi: fn(*mut dvdnav_t) -> *mut dsi_t;
    get_current_highlight: fn(*mut dvdnav_t, *mut i32) -> Status;
    get_highlight_area: fn(*mut pci_t, i32, i32, *mut HighlightArea) -> Status;
    upper_button_select: fn(*mut dvdnav_t, *mut pci_t) -> Status;
    lower_button_select: fn(*mut dvdnav_t, *mut pci_t) -> Status;
    left_button_select: fn(*mut dvdnav_t, *mut pci_t) -> Status;
    right_button_select: fn(*mut dvdnav_t, *mut pci_t) -> Status;
    button_activate: fn(*mut dvdnav_t, *mut pci_t) -> Status;
    button_select_and_activate: fn(*mut dvdnav_t, *mut pci_t, i32) -> Status;
    mouse_select: fn(*mut dvdnav_t, *mut pci_t, i32, i32) -> Status;
    mouse_activate: fn(*mut dvdnav_t, *mut pci_t, i32, i32) -> Status;
    get_title_string: fn(*mut dvdnav_t, *mut *const c_char) -> Status;
    get_serial_string: fn(*mut dvdnav_t, *mut *const c_char) -> Status;
    get_video_aspect: fn(*mut dvdnav_t) -> u8;
    get_video_resolution: fn(*mut dvdnav_t, *mut u32, *mut u32) -> c_int;
    audio_stream_to_lang: fn(*mut dvdnav_t, u8) -> u16;
    audio_stream_format: fn(*mut dvdnav_t, u8) -> u16;
    audio_stream_channels: fn(*mut dvdnav_t, u8) -> u16;
    spu_stream_to_lang: fn(*mut dvdnav_t, u8) -> u16;
    get_audio_logical_stream: fn(*mut dvdnav_t, u8) -> i8;
    get_spu_logical_stream: fn(*mut dvdnav_t, u8) -> i8;
    get_active_audio_stream: fn(*mut dvdnav_t) -> i8;
    get_active_spu_stream: fn(*mut dvdnav_t) -> i8;
    angle_change: fn(*mut dvdnav_t, i32) -> Status;
    get_angle_info: fn(*mut dvdnav_t, *mut i32, *mut i32) -> Status;
    is_domain_vts: fn(*mut dvdnav_t) -> i8;
}

/// libdvdnav's sonames, newest first.
const LIBRARIES: [&str; 2] = ["libdvdnav.so.4", "libdvdnav.so"];

/// libdvdnav, loaded on first use; the error says why it couldn't be.
pub fn api() -> Result<&'static Api, &'static str> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| {
        // Before libdvdread looks for libdvdcss (when a disc is opened).
        css_available();
        let mut why = String::from("libdvdnav not found");
        for name in LIBRARIES {
            // SAFETY: loading libdvdnav runs no initialisers with
            // preconditions of ours.
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => return Api::load(lib),
                Err(e) => why = e.to_string(),
            }
        }
        Err(why)
    })
    .as_ref()
    .map_err(String::as_str)
}

/// Where the libdvdcss shipped with Bloom is, from the executable's folder:
/// `bin/bloom` beside `lib/bloom/libdvdcss.so.2` (as its Java runtime is).
const BUNDLED_CSS: &str = "../lib/bloom/libdvdcss.so.2";

/// Whether libdvdcss (which libdvdread loads to read encrypted discs) can
/// be found: the system's, else the copy shipped with Bloom.
///
/// libdvdread asks for it by name (`libdvdcss.so.2`), which finds only a
/// system copy; so the shipped one is loaded here, and kept loaded: the
/// dynamic loader then hands libdvdread that one, as a library already
/// loaded under the name it asks for.
pub fn css_available() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // SAFETY: loading libdvdcss runs no initialisers with preconditions
        // of ours; the system's is closed again straight away.
        if ["libdvdcss.so.2", "libdvdcss.so"]
            .iter()
            .any(|name| unsafe { libloading::Library::new(name) }.is_ok())
        {
            return true;
        }
        let Some(path) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join(BUNDLED_CSS)))
            .filter(|p| p.is_file())
        else {
            return false;
        };
        // SAFETY: as above. Never closed: libdvdread uses it from now on.
        match unsafe { libloading::Library::new(&path) } {
            Ok(lib) => {
                tracing::info!(path = %path.display(), "using the libdvdcss shipped with Bloom");
                std::mem::forget(lib);
                true
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "shipped libdvdcss not loaded");
                false
            }
        }
    })
}
