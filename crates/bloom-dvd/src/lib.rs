//! DVD-Video for Bloom: navigation and menus through libdvdnav (loaded at
//! runtime; libdvdread under it loads libdvdcss for encrypted discs, if
//! the viewer has installed it), plus what the decoder pipeline doesn't
//! do for a DVD: its subpictures, which are both its subtitles and the
//! graphics of its menu buttons.

mod ffi;
mod nav;
pub mod ps;
pub mod spu;

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

pub use ffi::css_available;
pub use nav::{
    AudioFormat, AudioStream, BLOCK, Button, Cell, Domain, Dvd, Error, Event, NavTiming, Read,
    SpuStream, TitleInfo, ticks,
};

/// A DVD language (ISO 639-1, as the disc gives it) as Bloom keeps them:
/// ISO 639-2/T, `"und"` if unknown.
pub fn to_639_2(code: Option<&str>) -> String {
    code.and_then(isolang::Language::from_639_1)
        .map_or_else(|| "und".to_string(), |l| l.to_639_3().to_string())
}

/// An ISO 639-2/T language as a DVD names it (ISO 639-1).
pub fn to_639_1(code: &str) -> Option<&'static str> {
    isolang::Language::from_639_3(&code.to_ascii_lowercase())?.to_639_1()
}

/// Whether libdvdnav can be loaded (and DVDs played).
pub fn available() -> Result<(), &'static str> {
    ffi::api().map(|_| ())
}

/// Whether `path` is a DVD-Video: a disc (drive or image) whose file
/// system has a `VIDEO_TS` folder (and no `BDMV`), or such a folder (or
/// the one holding it).
pub fn is_dvd(path: &Path) -> bool {
    if path.is_dir() {
        let has_ifo = |dir: &Path| {
            ["VIDEO_TS.IFO", "video_ts.ifo"]
                .iter()
                .any(|f| dir.join(f).is_file())
        };
        let named_video_ts = path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("VIDEO_TS"));
        return (named_video_ts && has_ifo(path))
            || ["VIDEO_TS", "video_ts"]
                .iter()
                .any(|d| has_ifo(&path.join(d)));
    }
    root_entries(path).is_some_and(|names| {
        names.iter().any(|n| n == "VIDEO_TS") && !names.iter().any(|n| n == "BDMV")
    })
}

/// Whether the DVD in the drive `device` is CSS-encrypted, as the drive
/// says (its copyright information). `None` for images and folders, or if
/// the drive doesn't say.
pub fn css_protected(device: &Path) -> Option<bool> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    unsafe extern "C" {
        fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
    }
    /// `DVD_READ_STRUCT`, and its `DVD_STRUCT_COPYRIGHT` kind.
    const DVD_READ_STRUCT: std::ffi::c_ulong = 0x5390;
    const DVD_STRUCT_COPYRIGHT: u8 = 0x01;
    if !device.starts_with("/dev") {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(0o4000) // O_NONBLOCK: don't wait for the tray
        .open(device)
        .ok()?;
    // `union dvd_struct` (its largest member is a 2048-byte key, after a
    // 4-byte header); `struct dvd_copyright`: type, layer, cpst, rmi.
    let mut request = [0u8; 2052];
    request[0] = DVD_STRUCT_COPYRIGHT;
    // SAFETY: the buffer is as large as the union the kernel fills in.
    let ok = unsafe { ioctl(file.as_raw_fd(), DVD_READ_STRUCT, request.as_mut_ptr()) } == 0;
    ok.then_some(request[2] != 0)
}

/// A data sector.
const SECTOR: u64 = 2048;

/// The names in the root folder of a disc's ISO 9660 file system (which
/// DVD-Video discs carry beside UDF), upper case.
fn root_entries(path: &Path) -> Option<Vec<String>> {
    let file = File::open(path).ok()?;
    let mut pvd = [0u8; SECTOR as usize];
    // The primary volume descriptor, at sector 16.
    file.read_exact_at(&mut pvd, 16 * SECTOR).ok()?;
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return None;
    }
    // Its root directory record, at byte 156: extent and size, little-endian.
    let root = &pvd[156..190];
    let extent = u64::from(u32::from_le_bytes(root[2..6].try_into().ok()?));
    let size = u32::from_le_bytes(root[10..14].try_into().ok()?).min(64 * 1024) as usize;
    let mut dir = vec![0u8; size];
    file.read_exact_at(&mut dir, extent * SECTOR).ok()?;
    Some(directory_names(&dir))
}

/// The names in an ISO 9660 directory's records.
fn directory_names(dir: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while i < dir.len() {
        let len = usize::from(dir[i]);
        if len == 0 {
            // Records don't cross sectors: on to the next.
            i = (i / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        let Some(record) = dir.get(i..i + len) else {
            break;
        };
        let name_len = usize::from(*record.get(32).unwrap_or(&0));
        if let Some(name) = record.get(33..33 + name_len) {
            // Files end ";1"; "\0" and "\1" are the folder itself and its parent.
            let name = String::from_utf8_lossy(name);
            let name = name
                .split(';')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            if !name.is_empty() && !name.starts_with(['\0', '\u{1}']) {
                names.push(name);
            }
        }
        i += len;
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &[u8]) -> Vec<u8> {
        let len = 33 + name.len() + (1 - name.len() % 2);
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r
    }

    #[test]
    fn reads_root_folder_names() {
        let mut dir = Vec::new();
        for name in [
            &b"\0"[..],
            b"\x01",
            b"AUDIO_TS",
            b"VIDEO_TS",
            b"README.TXT;1",
        ] {
            dir.extend(record(name));
        }
        assert_eq!(
            directory_names(&dir),
            ["AUDIO_TS", "VIDEO_TS", "README.TXT"]
        );
    }

    #[test]
    fn video_ts_folders() {
        let root = std::env::temp_dir().join(format!("bloom-dvd-{}", std::process::id()));
        let video_ts = root.join("VIDEO_TS");
        std::fs::create_dir_all(&video_ts).unwrap();
        assert!(!is_dvd(&root));
        std::fs::write(video_ts.join("VIDEO_TS.IFO"), b"").unwrap();
        assert!(is_dvd(&root));
        assert!(is_dvd(&video_ts));
        let _ = std::fs::remove_dir_all(&root);
    }
}
