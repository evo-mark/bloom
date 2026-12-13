//! Optical drives and the Blu-rays, DVDs and audio CDs in them, read from udev's device
//! database (`/run/udev/data`), so no libudev is needed.
//!
//! The kernel polls drives for media changes (every 2 s by default) and udev
//! records what's loaded (`ID_CDROM_MEDIA_BD=1`, `ID_FS_LABEL=…`), so reading
//! these small files never wakes the drive. Where the database can't be
//! read (in a Flatpak sandbox), the drives are asked instead
//! ([`crate::drive_probe`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A Blu-ray or DVD in a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveMedia {
    /// Device node, e.g. `/dev/sr0`.
    pub device: PathBuf,
    /// File-system label, e.g. `PROJECT_HAIL_MARY`.
    pub label: Option<String>,
}

impl DriveMedia {
    /// The label as a title ("PROJECT_HAIL_MARY" → "Project Hail Mary"),
    /// else the device node.
    pub fn display_name(&self) -> String {
        match self
            .label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            Some(label) => title_case(label),
            None => self.device.display().to_string(),
        }
    }
}

/// Reports Blu-rays and DVDs as they're inserted, and which drives hold audio CDs.
#[derive(Debug, Default)]
pub struct InsertWatch {
    /// Drives holding a Blu-ray or DVD at the last poll.
    loaded: HashSet<PathBuf>,
    /// Those discs.
    media: Vec<DriveMedia>,
    /// Drives holding an audio CD at the last poll.
    audio_cds: Vec<PathBuf>,
}

impl InsertWatch {
    /// Starts from what's in the drives now: a disc already loaded when
    /// Bloom starts wasn't "inserted".
    pub fn new() -> Self {
        let all = drives();
        let media = video_discs_in(&all);
        Self {
            loaded: media.iter().map(|m| m.device.clone()).collect(),
            media,
            audio_cds: audio_cds_in(&all),
        }
    }

    /// The drives holding audio CDs at the last poll.
    pub fn audio_cds(&self) -> &[PathBuf] {
        &self.audio_cds
    }

    /// The Blu-rays and DVDs in the drives at the last poll.
    pub fn media(&self) -> &[DriveMedia] {
        &self.media
    }

    /// Whether `device` held a Blu-ray or DVD at the last poll.
    pub fn is_loaded(&self, device: &Path) -> bool {
        self.loaded.contains(device)
    }

    /// Blu-rays and DVDs inserted since the last poll, and drives whose disc was
    /// taken out (or ejected).
    pub fn poll(&mut self) -> (Vec<DriveMedia>, Vec<PathBuf>) {
        let all = drives();
        self.audio_cds = audio_cds_in(&all);
        let now = video_discs_in(&all);
        let inserted = now
            .iter()
            .filter(|m| !self.loaded.contains(&m.device))
            .cloned()
            .collect();
        let devices: HashSet<PathBuf> = now.iter().map(|m| m.device.clone()).collect();
        let removed = self.loaded.difference(&devices).cloned().collect();
        self.loaded = devices;
        self.media = now;
        (inserted, removed)
    }
}

/// An optical drive and what's in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Device node, e.g. `/dev/sr0`.
    pub device: PathBuf,
    /// Make and model, e.g. "HL-DT-ST BD-RE BU40N".
    pub model: Option<String>,
    /// Firmware version, e.g. "1.03".
    pub firmware: Option<String>,
    pub media: Media,
}

/// What a drive holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Media {
    /// Nothing (or the tray is open).
    Empty,
    /// A Blu-ray (pressed, BD-R or BD-RE), with its file-system label.
    BluRay { label: Option<String> },
    /// A DVD (pressed or burnt), with its file-system label: a DVD-Video,
    /// most likely.
    Dvd { label: Option<String> },
    /// An audio CD (or a mixed one: audio and data), with how many audio
    /// tracks it has.
    AudioCd { tracks: u32 },
    /// A data CD or other disc Bloom doesn't play.
    Other { kind: OtherKind },
}

impl Media {
    /// A Blu-ray's or DVD's label (`Some(None)` if it has none); `None` for
    /// anything else.
    pub fn video_disc(&self) -> Option<Option<&str>> {
        match self {
            Self::BluRay { label } | Self::Dvd { label } => Some(label.as_deref()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherKind {
    Cd,
    Unknown,
}

/// udev's device database.
const UDEV_DATA: &str = "/run/udev/data";

/// Every optical drive, by device node.
pub fn drives() -> Vec<Drive> {
    let Ok(entries) = std::fs::read_dir("/sys/class/block") else {
        return Vec::new();
    };
    let udev = Path::new(UDEV_DATA).is_dir();
    let mut found: Vec<Drive> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.starts_with("sr") {
                return None;
            }
            let sys = e.path();
            let read = |file: &str| {
                std::fs::read_to_string(sys.join(file))
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            let device = Path::new("/dev").join(&name);
            let media = if udev {
                // "11:0" → udev's record "b11:0".
                read("dev")
                    .and_then(|dev| {
                        std::fs::read_to_string(Path::new(UDEV_DATA).join(format!("b{dev}"))).ok()
                    })
                    .map_or(Media::Empty, |record| media_of(&record))
            } else {
                crate::drive_probe::media(&device)
            };
            let model = match (read("device/vendor"), read("device/model")) {
                (Some(v), Some(m)) => Some(format!("{v} {m}")),
                (v, m) => v.or(m),
            };
            Some(Drive {
                device,
                model,
                firmware: read("device/rev"),
                media,
            })
        })
        .collect();
    found.sort_by(|a, b| a.device.cmp(&b.device));
    found
}

/// Every drive that holds a Blu-ray or DVD.
pub fn video_discs() -> Vec<DriveMedia> {
    video_discs_in(&drives())
}

fn video_discs_in(drives: &[Drive]) -> Vec<DriveMedia> {
    drives
        .iter()
        .filter_map(|d| {
            Some(DriveMedia {
                device: d.device.clone(),
                label: d.media.video_disc()?.map(str::to_owned),
            })
        })
        .collect()
}

fn audio_cds_in(drives: &[Drive]) -> Vec<PathBuf> {
    drives
        .iter()
        .filter(|d| matches!(d.media, Media::AudioCd { .. }))
        .map(|d| d.device.clone())
        .collect()
}

/// Open the drive's tray (unmounting the disc first, as the desktop's own
/// eject does). Blocks until done.
pub fn eject(device: &Path) -> Result<(), String> {
    let out = std::process::Command::new("eject")
        .arg(device)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The optical drive `source` is read from: the device node itself, or the
/// drive whose disc is mounted where `source` lies (e.g.
/// `/media/me/FILM/BDMV`). `None` for files and folders on other disks.
pub fn drive_of(source: &Path) -> Option<PathBuf> {
    if is_optical(source) {
        return Some(source.to_path_buf());
    }
    let source = source.canonicalize().ok()?;
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    optical_mount_of(&mounts, &source)
}

/// `/dev/sr0`, `/dev/sr1`, …
fn is_optical(path: &Path) -> bool {
    path.parent() == Some(Path::new("/dev"))
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("sr"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The optical drive mounted deepest above `path`, from `mountinfo`
/// (`/proc/self/mountinfo` format).
fn optical_mount_of(mountinfo: &str, path: &Path) -> Option<PathBuf> {
    mountinfo
        .lines()
        .filter_map(|line| {
            // id parent major:minor root mount-point options… - type source …
            let mount_point = unescape(line.split(' ').nth(4)?);
            let (_, after) = line.split_once(" - ")?;
            let device = PathBuf::from(unescape(after.split(' ').nth(1)?));
            Some((PathBuf::from(mount_point), device))
        })
        .filter(|(mount_point, _)| path.starts_with(mount_point))
        .max_by_key(|(mount_point, _)| mount_point.components().count())
        .map(|(_, device)| device)
        .filter(|device| is_optical(device))
}

/// mountinfo escapes space, tab, newline and backslash as `\ooo` octal.
fn unescape(field: &str) -> String {
    let mut out = Vec::with_capacity(field.len());
    let bytes = field.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let octal = bytes
            .get(i + 1..i + 4)
            .filter(|d| bytes[i] == b'\\' && d.iter().all(|b| (b'0'..=b'7').contains(b)))
            .and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok());
        match octal {
            Some(b) => {
                out.push(b);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a udev record says is loaded.
fn media_of(record: &str) -> Media {
    let mut media = false;
    let mut blu_ray = false;
    let mut dvd = false;
    let mut cd = false;
    let mut audio_tracks = 0;
    let mut label = None;
    for line in record.lines() {
        let Some((key, value)) = line.strip_prefix("E:").and_then(|l| l.split_once('=')) else {
            continue;
        };
        let on = value == "1";
        match key {
            "ID_CDROM_MEDIA" => media = on,
            // ID_CDROM_MEDIA_BD, _BD_R, _BD_RE
            k if k.starts_with("ID_CDROM_MEDIA_BD") => blu_ray |= on,
            k if k.starts_with("ID_CDROM_MEDIA_DVD") || k.starts_with("ID_CDROM_MEDIA_HDDVD") => {
                dvd |= on
            }
            k if k.starts_with("ID_CDROM_MEDIA_CD") => cd |= on,
            "ID_FS_LABEL" => label = Some(value.to_string()),
            "ID_CDROM_MEDIA_TRACK_COUNT_AUDIO" => audio_tracks = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if !media {
        Media::Empty
    } else if blu_ray {
        Media::BluRay { label }
    } else if cd && !dvd && audio_tracks > 0 {
        Media::AudioCd {
            tracks: audio_tracks,
        }
    } else if dvd {
        Media::Dvd { label }
    } else {
        Media::Other {
            kind: if cd {
                OtherKind::Cd
            } else {
                OtherKind::Unknown
            },
        }
    }
}

/// "PROJECT_HAIL_MARY" → "Project Hail Mary". Labels already in mixed case
/// are kept as they are.
pub fn title_case(label: &str) -> String {
    let spaced = label.replace('_', " ");
    if spaced.chars().any(|c| c.is_lowercase()) {
        return spaced;
    }
    spaced
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_blu_ray_from_udev_record() {
        let record = "S:cdrom\nE:ID_CDROM=1\nE:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_BD=1\n\
                      E:ID_FS_LABEL=PROJECT_HAIL_MARY\nE:ID_FS_TYPE=udf\n";
        assert_eq!(
            media_of(record),
            Media::BluRay {
                label: Some("PROJECT_HAIL_MARY".into())
            }
        );
    }

    #[test]
    fn empty_drive_and_other_discs() {
        // The drive can play Blu-rays, but holds nothing.
        assert_eq!(media_of("E:ID_CDROM=1\nE:ID_CDROM_BD=1\n"), Media::Empty);
        assert_eq!(
            media_of("E:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_DVD=1\nE:ID_FS_LABEL=FILM\n"),
            Media::Dvd {
                label: Some("FILM".into())
            }
        );
        assert_eq!(
            media_of("E:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_CD=1\n"),
            Media::Other {
                kind: OtherKind::Cd
            }
        );
    }

    #[test]
    fn audio_cd() {
        // As udev records the CD in the drive now.
        let record = "E:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_CD=1\n\
                      E:ID_CDROM_MEDIA_TRACK_COUNT=12\nE:ID_CDROM_MEDIA_TRACK_COUNT_AUDIO=12\n";
        assert_eq!(media_of(record), Media::AudioCd { tracks: 12 });
    }

    #[test]
    fn burnt_blu_ray_without_label() {
        assert_eq!(
            media_of("E:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_BD_R=1\n"),
            Media::BluRay { label: None }
        );
    }

    #[test]
    fn drive_of_device_and_mounted_disc() {
        assert!(is_optical(Path::new("/dev/sr0")));
        assert!(is_optical(Path::new("/dev/sr12")));
        assert!(!is_optical(Path::new("/dev/sda")));
        assert!(!is_optical(Path::new("/dev/sr")));
        assert!(!is_optical(Path::new("/media/sr0")));

        let mountinfo = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
30 22 0:40 / /media/me rw shared:2 - tmpfs tmpfs rw
91 30 11:0 / /media/me/PROJECT_HAIL_MARY ro,nosuid shared:3 - udf /dev/sr0 ro,uid=1000
92 30 11:1 / /media/me/My\\040Film ro shared:4 - udf /dev/sr1 ro
";
        let of = |p: &str| optical_mount_of(mountinfo, Path::new(p));
        assert_eq!(
            of("/media/me/PROJECT_HAIL_MARY/BDMV"),
            Some(PathBuf::from("/dev/sr0"))
        );
        assert_eq!(of("/media/me/My Film"), Some(PathBuf::from("/dev/sr1")));
        // Folders on other disks, including beside a mounted disc.
        assert_eq!(of("/home/me/Rips/FILM"), None);
        assert_eq!(of("/media/me/PROJECT_HAIL_MARY_COPY"), None);
    }

    #[test]
    fn display_names() {
        let media = |label: Option<&str>| DriveMedia {
            device: "/dev/sr0".into(),
            label: label.map(Into::into),
        };
        assert_eq!(
            media(Some("PROJECT_HAIL_MARY")).display_name(),
            "Project Hail Mary"
        );
        assert_eq!(
            media(Some("Interstellar_Disc_1")).display_name(),
            "Interstellar Disc 1"
        );
        assert_eq!(media(None).display_name(), "/dev/sr0");
    }
}
