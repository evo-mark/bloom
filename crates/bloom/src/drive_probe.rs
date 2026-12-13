//! What's in an optical drive, asked of the drive itself, for when udev's
//! database (`/run/udev/data`) can't be read (in a Flatpak sandbox).
//!
//! The kernel says whether there's a disc (`CDROM_DRIVE_STATUS`); the drive
//! says what kind it is (the current profile, from a SCSI GET CONFIGURATION:
//! a Blu-ray, DVD or CD); a CD's table of contents gives its audio tracks,
//! and a Blu-ray's or DVD's UDF file system its label, as udev would have recorded
//! them. A disc is only looked at once: what's found is kept until it's
//! taken out.

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::drives::{Media, OtherKind};

const CDROM_DRIVE_STATUS: libc::c_ulong = 0x5326;
/// `CDSL_CURRENT`: the drive itself, not a slot of a changer.
const CDSL_CURRENT: libc::c_int = libc::c_int::MAX;
const CDS_DISC_OK: libc::c_int = 4;
const CDROM_DISC_STATUS: libc::c_ulong = 0x5327;
const CDS_AUDIO: libc::c_int = 100;
const CDS_MIXED: libc::c_int = 105;
const SG_IO: libc::c_ulong = 0x2285;
const SG_DXFER_FROM_DEV: libc::c_int = -3;
/// A sector of a data disc.
const SECTOR: u64 = 2048;

/// What's been found in each drive since its disc went in.
static FOUND: Mutex<Option<HashMap<PathBuf, Media>>> = Mutex::new(None);

/// What `device` holds.
pub fn media(device: &Path) -> Media {
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(device)
    else {
        return Media::Empty;
    };
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let found = found.get_or_insert_with(HashMap::new);
    // SAFETY: the request takes a slot number, by value.
    let status = unsafe { libc::ioctl(file.as_raw_fd(), CDROM_DRIVE_STATUS as _, CDSL_CURRENT) };
    if status != CDS_DISC_OK {
        found.remove(device);
        return Media::Empty;
    }
    if let Some(media) = found.get(device) {
        return media.clone();
    }
    let media = look_at(&file);
    // Not yet known while the drive's still reading the disc in: ask again.
    if media
        != (Media::Other {
            kind: OtherKind::Unknown,
        })
    {
        found.insert(device.to_path_buf(), media.clone());
    }
    media
}

/// What the disc in `file`'s drive is.
fn look_at(file: &File) -> Media {
    match current_profile(file) {
        // BD-ROM, BD-R (sequential, random), BD-RE.
        Some(0x40..=0x43) => Media::BluRay {
            label: udf_label(|sector| {
                let mut buf = vec![0; SECTOR as usize];
                file.read_exact_at(&mut buf, u64::from(sector) * SECTOR)
                    .ok()?;
                Some(buf)
            }),
        },
        // DVD and HD DVD, of every kind.
        Some(0x10..=0x2B | 0x50..=0x5F) => Media::Dvd {
            label: udf_label(|sector| {
                let mut buf = vec![0; SECTOR as usize];
                file.read_exact_at(&mut buf, u64::from(sector) * SECTOR)
                    .ok()?;
                Some(buf)
            }),
        },
        Some(0x08..=0x0A) => cd(file),
        // The drive didn't say: the kernel can tell a CD with audio on it.
        _ => {
            // SAFETY: the request takes no argument.
            let disc = unsafe { libc::ioctl(file.as_raw_fd(), CDROM_DISC_STATUS as _) };
            if matches!(disc, CDS_AUDIO | CDS_MIXED) {
                cd(file)
            } else {
                Media::Other {
                    kind: OtherKind::Unknown,
                }
            }
        }
    }
}

/// A CD: audio if it has audio tracks.
fn cd(file: &File) -> Media {
    let path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    let tracks = bloom_media::cd::read_toc(&path)
        .map(|toc| toc.tracks.iter().filter(|t| t.audio).count() as u32)
        .unwrap_or(0);
    if tracks > 0 {
        Media::AudioCd { tracks }
    } else {
        Media::Other {
            kind: OtherKind::Cd,
        }
    }
}

/// `struct sg_io_hdr`.
#[repr(C)]
struct SgIoHdr {
    interface_id: libc::c_int,
    dxfer_direction: libc::c_int,
    cmd_len: u8,
    mx_sb_len: u8,
    iovec_count: u16,
    dxfer_len: u32,
    dxferp: *mut libc::c_void,
    cmdp: *const u8,
    sbp: *mut u8,
    timeout: u32,
    flags: u32,
    pack_id: libc::c_int,
    usr_ptr: *mut libc::c_void,
    status: u8,
    masked_status: u8,
    msg_status: u8,
    sb_len_wr: u8,
    host_status: u16,
    driver_status: u16,
    resid: libc::c_int,
    duration: u32,
    info: u32,
}

/// The drive's current profile (what kind of disc it's reading), from
/// GET CONFIGURATION; `None` if it didn't answer, 0 if there's no disc.
fn current_profile(file: &File) -> Option<u16> {
    // GET CONFIGURATION, just the header (8 bytes): bytes 6-7 are the
    // current profile.
    let cdb: [u8; 10] = [0x46, 0x02, 0, 0, 0, 0, 0, 0, 8, 0];
    let mut answer = [0u8; 8];
    let mut sense = [0u8; 32];
    let mut io = SgIoHdr {
        interface_id: libc::c_int::from(b'S'),
        dxfer_direction: SG_DXFER_FROM_DEV,
        cmd_len: cdb.len() as u8,
        mx_sb_len: sense.len() as u8,
        iovec_count: 0,
        dxfer_len: answer.len() as u32,
        dxferp: answer.as_mut_ptr().cast(),
        cmdp: cdb.as_ptr(),
        sbp: sense.as_mut_ptr(),
        timeout: 5000,
        flags: 0,
        pack_id: 0,
        usr_ptr: std::ptr::null_mut(),
        status: 0,
        masked_status: 0,
        msg_status: 0,
        sb_len_wr: 0,
        host_status: 0,
        driver_status: 0,
        resid: 0,
        duration: 0,
        info: 0,
    };
    // SAFETY: `io` is a `sg_io_hdr` whose buffers outlive the call.
    let done = unsafe { libc::ioctl(file.as_raw_fd(), SG_IO as _, &mut io) };
    (done == 0 && io.status == 0 && io.host_status == 0 && io.driver_status == 0)
        .then(|| u16::from_be_bytes([answer[6], answer[7]]))
}

/// A UDF disc's label (its logical volume's name, else its primary
/// volume's), as blkid gives it. `read` gives a sector.
fn udf_label(read: impl Fn(u32) -> Option<Vec<u8>>) -> Option<String> {
    let tag = |s: &[u8]| u16::from_le_bytes([s[0], s[1]]);
    let u32_at = |s: &[u8], i: usize| u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
    // The anchor, at sector 256, points to the volume descriptors.
    let anchor = read(256)?;
    if tag(&anchor) != 2 {
        return None;
    }
    let (length, start) = (u32_at(&anchor, 16), u32_at(&anchor, 20));
    let (mut primary, mut logical) = (None, None);
    for i in 0..(length / SECTOR as u32).min(64) {
        let sector = read(start + i)?;
        match tag(&sector) {
            1 => primary = dstring(&sector[24..56]),
            6 => logical = dstring(&sector[84..212]),
            // The terminating descriptor.
            8 => break,
            _ => {}
        }
    }
    logical.or(primary)
}

/// A UDF "dstring": a compression ID (8: one byte a character, 16: UTF-16,
/// big-endian), the text, and its length (with the ID) in the last byte.
fn dstring(field: &[u8]) -> Option<String> {
    let used = usize::from(*field.last()?).min(field.len() - 1);
    let text = field.get(1..used)?;
    let decoded: String = match field.first()? {
        8 => text.iter().map(|&b| char::from(b)).collect(),
        16 => char::decode_utf16(
            text.chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]])),
        )
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect(),
        _ => return None,
    };
    let trimmed = decoded.trim_end_matches(['\0', ' ']).to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dstring_of(text: &str, size: usize) -> Vec<u8> {
        let mut field = vec![0u8; size];
        field[0] = 8;
        field[1..=text.len()].copy_from_slice(text.as_bytes());
        field[size - 1] = text.len() as u8 + 1;
        field
    }

    #[test]
    fn reads_dstrings() {
        assert_eq!(
            dstring(&dstring_of("PROJECT_HAIL_MARY", 32)).as_deref(),
            Some("PROJECT_HAIL_MARY")
        );
        let mut wide = vec![16u8];
        wide.extend("Fïlm".encode_utf16().flat_map(u16::to_be_bytes));
        wide.resize(31, 0);
        wide.push(9);
        assert_eq!(dstring(&wide).as_deref(), Some("Fïlm"));
        assert_eq!(dstring(&[8, 0, 0, 1]), None);
    }

    #[test]
    fn reads_a_udf_label() {
        let mut sectors: HashMap<u32, Vec<u8>> = HashMap::new();
        let mut anchor = vec![0u8; 2048];
        anchor[0] = 2;
        anchor[16..20].copy_from_slice(&(3 * 2048u32).to_le_bytes());
        anchor[20..24].copy_from_slice(&32u32.to_le_bytes());
        sectors.insert(256, anchor);
        let mut primary = vec![0u8; 2048];
        primary[0] = 1;
        primary[24..56].copy_from_slice(&dstring_of("SHORT", 32));
        sectors.insert(32, primary);
        let mut logical = vec![0u8; 2048];
        logical[0] = 6;
        logical[84..212].copy_from_slice(&dstring_of("PROJECT_HAIL_MARY", 128));
        sectors.insert(33, logical);
        let mut end = vec![0u8; 2048];
        end[0] = 8;
        sectors.insert(34, end);
        let label = udf_label(|s| sectors.get(&s).cloned());
        assert_eq!(label.as_deref(), Some("PROJECT_HAIL_MARY"));
        assert_eq!(udf_label(|_| Some(vec![0; 2048])), None);
    }

    /// Asks each drive, as Bloom does in a sandbox: `cargo test -p bloom
    /// asks_the_drives -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn asks_the_drives() {
        for drive in crate::drives::drives() {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&drive.device)
                .unwrap();
            println!(
                "{}: udev {:?}; profile {:?}; asked {:?}",
                drive.device.display(),
                drive.media,
                current_profile(&file).map(|p| format!("{p:#06x}")),
                media(&drive.device)
            );
        }
    }
}
