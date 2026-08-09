//! User-supplied AACS decryption keys (a libaacs `KEYDB.cfg`).
//!
//! Bloom ships no keys. Settings → Keys imports the user's file into Bloom's
//! data directory (`~/.local/share/bloom/keys/KEYDB.cfg`, owner-only), which
//! is handed to libaacs when a disc is opened.

use rust_i18n::t;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::project_dirs;

/// Bigger than any real key database; refuse anything larger.
const MAX_SIZE: u64 = 256 * 1024 * 1024;

/// What's in a key file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyFileInfo {
    /// Per-disc entries (`0x<disc id> = …`).
    pub discs: usize,
    /// Device / processing / host keys (`| DK |`, `| PK |`, `| HC |`).
    pub device_keys: usize,
    /// When it was imported (or last changed).
    pub modified: Option<SystemTime>,
}

/// Where imported keys are kept.
pub fn stored_path() -> Option<PathBuf> {
    project_dirs().map(|d| d.data_dir().join("keys").join("KEYDB.cfg"))
}

/// The key file to give libaacs: an explicit path (config / `--keydb`) wins,
/// else the imported file. `None` lets libaacs use its own default
/// (`~/.config/aacs/KEYDB.cfg`).
pub fn active(explicit: Option<&Path>) -> Option<PathBuf> {
    explicit
        .map(Path::to_path_buf)
        .or_else(|| stored_path().filter(|p| p.is_file()))
}

/// Summarise a key file on disk.
pub fn inspect(path: &Path) -> Result<KeyFileInfo, String> {
    let meta = fs::metadata(path)
        .map_err(|e| t!("keys.err.read", path = path.display(), error = e).into_owned())?;
    if !meta.is_file() {
        return Err(t!("keys.err.not_a_file", path = path.display()).into_owned());
    }
    if meta.len() > MAX_SIZE {
        return Err(t!("keys.err.too_large", path = path.display()).into_owned());
    }
    let bytes = fs::read(path)
        .map_err(|e| t!("keys.err.read", path = path.display(), error = e).into_owned())?;
    let mut info = parse(&String::from_utf8_lossy(&bytes));
    info.modified = meta.modified().ok();
    Ok(info)
}

/// Check `src` is a key database and copy it into Bloom's storage,
/// readable only by the user. Returns what was imported.
pub fn import(src: &Path) -> Result<KeyFileInfo, String> {
    let dest = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    import_to(src, &dest)
}

fn import_to(src: &Path, dest: &Path) -> Result<KeyFileInfo, String> {
    let info = inspect(src)?;
    if info.discs == 0 && info.device_keys == 0 {
        let name = src.file_name().map_or_else(
            || src.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        return Err(t!("keys.err.not_key_file", path = name).into_owned());
    }
    let bytes = fs::read(src)
        .map_err(|e| t!("keys.err.read", path = src.display(), error = e).into_owned())?;
    let dir = dest
        .parent()
        .ok_or_else(|| t!("keys.err.bad_path").into_owned())?;
    create_private_dir(dir)?;
    // Write a temporary file and rename, so a failure never leaves a
    // half-written key file in place.
    let tmp = dir.join(".KEYDB.cfg.tmp");
    let result = (|| {
        let mut file = private_file(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, dest)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(t!("keys.err.save", path = dest.display(), error = e).into_owned());
    }
    tracing::info!(
        discs = info.discs,
        device_keys = info.device_keys,
        "key file imported"
    );
    inspect(dest)
}

/// Delete the imported key file.
pub fn remove() -> Result<(), String> {
    let path = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(t!("keys.err.remove", path = path.display(), error = e).into_owned()),
    }
}

/// Count entries in KEYDB.cfg text. Disc entries look like
/// `0x<40 hex digits> = Title | D | … | V | 0x…`; device keys like
/// `| DK | DEVICE_KEY 0x… | …`. Comments start with `;`.
fn parse(text: &str) -> KeyFileInfo {
    let mut info = KeyFileInfo {
        discs: 0,
        device_keys: 0,
        modified: None,
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with(';') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("0x").or_else(|| line.strip_prefix("0X")) {
            let hex = rest.chars().take_while(char::is_ascii_hexdigit).count();
            if hex == 40 && rest[hex..].trim_start().starts_with('=') {
                info.discs += 1;
            }
        } else if let Some(rest) = line.strip_prefix('|') {
            let tag = rest.split('|').next().unwrap_or("").trim();
            if matches!(tag, "DK" | "PK" | "HC") {
                info.device_keys += 1;
            }
        }
    }
    info
}

pub(crate) fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| t!("keys.err.create", path = dir.display(), error = e).into_owned())?;
    // Tighten it if it already existed.
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| t!("keys.err.secure", path = dir.display(), error = e).into_owned())
}

pub(crate) fn private_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up values in the KEYDB.cfg layout; not real keys.
    const SAMPLE: &str = "; comment 0x0000000000000000000000000000000000000000 = no\n\
        | DK | DEVICE_KEY 0x00 | DEVICE_NODE 0x0\n\
        | PK | 0x00\n\
        0x0123456789ABCDEF0123456789ABCDEF01234567 = Example (2000) | D | 2000-01-01 | V | 0x00\n\
        0xabcdefabcdefabcdefabcdefabcdefabcdefabcd=Other | V | 0x00\n\
        0x1234 = too short\n";

    #[test]
    fn counts_entries() {
        let info = parse(SAMPLE);
        assert_eq!((info.discs, info.device_keys), (2, 2));
        assert_eq!(parse("hello\nworld").discs, 0);
    }

    #[test]
    fn imports_privately_and_rejects_junk() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bloom-keys-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("KEYDB.cfg");
        fs::write(&src, SAMPLE).unwrap();
        let junk = dir.join("notes.txt");
        fs::write(&junk, "nothing here").unwrap();
        let dest = dir.join("store").join("KEYDB.cfg");

        assert!(import_to(&junk, &dest).is_err());
        assert!(!dest.exists());

        let info = import_to(&src, &dest).unwrap();
        assert_eq!(info.discs, 2);
        assert_eq!(fs::read_to_string(&dest).unwrap(), SAMPLE);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dest), 0o600);
        assert_eq!(mode(dest.parent().unwrap()), 0o700);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explicit_path_wins() {
        let p = Path::new("/somewhere/KEYDB.cfg");
        assert_eq!(active(Some(p)).as_deref(), Some(p));
    }
}
