//! Optical drives and the Blu-ray discs in them, read from udev's device
//! database (`/run/udev/data`), so no libudev is needed.
//!
//! The kernel polls drives for media changes (every 2 s by default) and udev
//! records what's loaded (`ID_CDROM_MEDIA_BD=1`, `ID_FS_LABEL=…`), so reading
//! these small files never wakes the drive.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A Blu-ray in a drive.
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

/// Reports Blu-rays as they're inserted.
#[derive(Debug, Default)]
pub struct InsertWatch {
    /// Drives holding a Blu-ray at the last poll.
    loaded: HashSet<PathBuf>,
}

impl InsertWatch {
    /// Starts from what's in the drives now: a disc already loaded when
    /// Bloom starts wasn't "inserted".
    pub fn new() -> Self {
        Self {
            loaded: blu_rays().into_iter().map(|m| m.device).collect(),
        }
    }

    /// Whether `device` held a Blu-ray at the last poll.
    pub fn is_loaded(&self, device: &Path) -> bool {
        self.loaded.contains(device)
    }

    /// Blu-rays inserted since the last poll.
    pub fn poll(&mut self) -> Vec<DriveMedia> {
        let now = blu_rays();
        let inserted = now
            .iter()
            .filter(|m| !self.loaded.contains(&m.device))
            .cloned()
            .collect();
        self.loaded = now.into_iter().map(|m| m.device).collect();
        inserted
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
    /// A DVD, CD or other disc Bloom doesn't play.
    Other { kind: OtherKind },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherKind {
    Dvd,
    Cd,
    Unknown,
}

/// Every optical drive, by device node.
pub fn drives() -> Vec<Drive> {
    let Ok(entries) = std::fs::read_dir("/sys/class/block") else {
        return Vec::new();
    };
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
            // "11:0" → udev's record "b11:0".
            let media = read("dev")
                .and_then(|dev| {
                    std::fs::read_to_string(Path::new("/run/udev/data").join(format!("b{dev}")))
                        .ok()
                })
                .map_or(Media::Empty, |record| media_of(&record));
            let model = match (read("device/vendor"), read("device/model")) {
                (Some(v), Some(m)) => Some(format!("{v} {m}")),
                (v, m) => v.or(m),
            };
            Some(Drive {
                device: Path::new("/dev").join(&name),
                model,
                firmware: read("device/rev"),
                media,
            })
        })
        .collect();
    found.sort_by(|a, b| a.device.cmp(&b.device));
    found
}

/// Every drive that holds a Blu-ray.
pub fn blu_rays() -> Vec<DriveMedia> {
    drives()
        .into_iter()
        .filter_map(|d| match d.media {
            Media::BluRay { label } => Some(DriveMedia {
                device: d.device,
                label,
            }),
            _ => None,
        })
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

/// What a udev record says is loaded.
fn media_of(record: &str) -> Media {
    let mut media = false;
    let mut blu_ray = false;
    let mut dvd = false;
    let mut cd = false;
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
            _ => {}
        }
    }
    if !media {
        Media::Empty
    } else if blu_ray {
        Media::BluRay { label }
    } else {
        Media::Other {
            kind: if dvd {
                OtherKind::Dvd
            } else if cd {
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
            Media::Other {
                kind: OtherKind::Dvd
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
    fn burnt_blu_ray_without_label() {
        assert_eq!(
            media_of("E:ID_CDROM_MEDIA=1\nE:ID_CDROM_MEDIA_BD_R=1\n"),
            Media::BluRay { label: None }
        );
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
