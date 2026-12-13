//! User-supplied AACS decryption keys (a libaacs `KEYDB.cfg`).
//!
//! Bloom ships no keys. Settings → Keys imports the user's file into Bloom's
//! data directory (`~/.local/share/bloom/keys/KEYDB.cfg`, owner-only), which
//! is handed to libaacs when a disc is opened.
//!
//! Keys for single discs can also be added in Bloom (Open Disc → Add Key).
//! They go in a section at the end of the stored file, after
//! [`ADDED_MARKER`], which is kept when a new file is imported. An imported
//! entry for the same disc is commented out (with [`REPLACED_PREFIX`]) while
//! the added key exists, so libaacs only ever sees one entry per disc.

use rust_i18n::t;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::project_dirs;
use crate::key_input::{self, DiscKey};

/// Starts the section of keys added in Bloom.
const ADDED_MARKER: &str =
    "; ---- Keys added in Bloom (listed in Settings → Keys; Bloom rewrites this section) ----";
/// Marks an imported entry set aside for a key added in Bloom.
const REPLACED_PREFIX: &str = "; [replaced by a key added in Bloom] ";

/// Bigger than any real key database; refuse anything larger.
const MAX_SIZE: u64 = 256 * 1024 * 1024;

/// What's in a key file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyFileInfo {
    /// Per-disc entries (`0x<disc id> = …`).
    pub discs: usize,
    /// Device / processing / host keys (`| DK |`, `| PK |`, `| HC |`).
    pub device_keys: usize,
    /// Keys added in Bloom, in the order added.
    pub added: Vec<AddedKey>,
    /// When it was imported (or last changed).
    pub modified: Option<SystemTime>,
}

/// A disc key added in Bloom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedKey {
    /// `0x` and 40 upper-case hex digits.
    pub disc_id: String,
    pub title: String,
}

/// What adding a key did.
#[derive(Debug, Clone)]
pub struct AddResult {
    pub info: KeyFileInfo,
    /// There was no stored file, so libaacs's own one (at this path) was
    /// copied in first: its keys keep working.
    pub seeded_from: Option<PathBuf>,
    /// A key added earlier for this disc was replaced.
    pub replaced: bool,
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
    let mut bytes = fs::read(src)
        .map_err(|e| t!("keys.err.read", path = src.display(), error = e).into_owned())?;
    // Keep the keys added in Bloom (the new file's own added section, if it
    // has one, gives way to them).
    let (_, kept) = if dest.is_file() {
        split_sections(&read_text(dest)?)
    } else {
        Default::default()
    };
    if !kept.is_empty() {
        let (base, _) = split_sections(&String::from_utf8_lossy(&bytes));
        bytes = assemble(&base, &kept).into_bytes();
    }
    write_private(dest, &bytes)?;
    tracing::info!(
        discs = info.discs,
        device_keys = info.device_keys,
        kept = kept.len(),
        "key file imported"
    );
    inspect(dest)
}

/// Delete the imported key file. Keys added in Bloom stay.
pub fn remove() -> Result<(), String> {
    let path = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    remove_from(&path)
}

fn remove_from(path: &Path) -> Result<(), String> {
    if path.is_file() {
        let (_, added) = split_sections(&read_text(path)?);
        if !added.is_empty() {
            return write_private(path, assemble(&[], &added).as_bytes());
        }
    }
    delete(path)
}

/// Add `key` for the disc `disc_id` (titled `title`) to the stored file,
/// replacing any key added for it before. Refused when the config names a
/// key file (`explicit`): Bloom doesn't change the user's own files.
pub fn add_disc_key(
    explicit: Option<&Path>,
    disc_id: &str,
    title: &str,
    key: &DiscKey,
) -> Result<AddResult, String> {
    if let Some(path) = explicit {
        return Err(t!("add_key.err.config_keydb", path = path.display()).into_owned());
    }
    let dest = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    add_disc_key_to(
        &dest,
        libaacs_default_path().as_deref(),
        disc_id,
        title,
        key,
    )
}

/// [`add_disc_key`] into `dest`. With no file there yet, `fallback` (the
/// file libaacs would otherwise use) is copied in first, since once Bloom
/// has a file libaacs no longer looks at its own.
fn add_disc_key_to(
    dest: &Path,
    fallback: Option<&Path>,
    disc_id: &str,
    title: &str,
    key: &DiscKey,
) -> Result<AddResult, String> {
    let (Some(line), Some(id)) = (
        key_input::entry_line(disc_id, title, key),
        key_input::normalise_disc_id(disc_id),
    ) else {
        return Err(key_input::KeyInputError::BadDiscId.message());
    };
    let (text, seeded_from) = if dest.is_file() {
        (read_text(dest)?, None)
    } else if let Some(f) = fallback.filter(|f| f.is_file()) {
        (read_text(f)?, Some(f.to_path_buf()))
    } else {
        (String::new(), None)
    };
    let (base, mut added) = split_sections(&text);
    let before = added.len();
    added.retain(|l| entry_id(l).as_deref() != Some(id.as_str()));
    let replaced = added.len() != before;
    added.push(line);
    write_private(dest, assemble(&base, &added).as_bytes())?;
    tracing::info!(
        disc_id,
        replaced,
        seeded = seeded_from.is_some(),
        "disc key added"
    );
    Ok(AddResult {
        info: inspect(dest)?,
        seeded_from,
        replaced,
    })
}

/// Remove the key added in Bloom for `disc_id`, putting back any imported
/// entry it replaced. Returns what's left (`None`: nothing, file removed).
pub fn remove_added_key(disc_id: &str) -> Result<Option<KeyFileInfo>, String> {
    let path = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    remove_added_key_from(&path, disc_id)
}

fn remove_added_key_from(path: &Path, disc_id: &str) -> Result<Option<KeyFileInfo>, String> {
    let id = key_input::normalise_disc_id(disc_id);
    let (base, mut added) = split_sections(&read_text(path)?);
    added.retain(|l| entry_id(l) != id);
    if added.is_empty() && base.iter().all(|l| l.trim().is_empty()) {
        delete(path)?;
        return Ok(None);
    }
    write_private(path, assemble(&base, &added).as_bytes())?;
    inspect(path).map(Some)
}

/// The key file libaacs reads when it isn't given one (in a Flatpak
/// sandbox, the user's own in `~/.config` if the sandbox has none).
fn libaacs_default_path() -> Option<PathBuf> {
    let file = |dir: PathBuf| dir.join("aacs").join("KEYDB.cfg");
    let own = directories::BaseDirs::new().map(|d| file(d.config_dir().to_path_buf()));
    let host = crate::flatpak::host_config_dir().map(file);
    match (own, host) {
        (Some(own), Some(host)) if !own.is_file() && host.is_file() => Some(host),
        (own, _) => own,
    }
}

/// A key file's text (size-checked; bytes that aren't UTF-8 replaced).
fn read_text(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path)
        .map_err(|e| t!("keys.err.read", path = path.display(), error = e).into_owned())?;
    if meta.len() > MAX_SIZE {
        return Err(t!("keys.err.too_large", path = path.display()).into_owned());
    }
    let bytes = fs::read(path)
        .map_err(|e| t!("keys.err.read", path = path.display(), error = e).into_owned())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Write `bytes` to `dest`, readable only by the user: to a temporary file
/// first, then renamed, so a failure never leaves a half-written key file.
fn write_private(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = dest
        .parent()
        .ok_or_else(|| t!("keys.err.bad_path").into_owned())?;
    create_private_dir(dir)?;
    let tmp = dir.join(".KEYDB.cfg.tmp");
    let result = (|| {
        let mut file = private_file(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, dest)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        t!("keys.err.save", path = dest.display(), error = e).into_owned()
    })
}

fn delete(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(t!("keys.err.remove", path = path.display(), error = e).into_owned()),
    }
}

/// Split a stored file into its imported lines (with entries set aside for
/// added keys put back) and the entry lines added in Bloom.
fn split_sections(text: &str) -> (Vec<String>, Vec<String>) {
    let mut base = Vec::new();
    let mut added = Vec::new();
    let mut in_added = false;
    for line in text.lines() {
        if line.trim() == ADDED_MARKER {
            in_added = true;
        } else if in_added {
            if entry_id(line).is_some() {
                added.push(line.trim().to_owned());
            }
        } else {
            base.push(
                line.strip_prefix(REPLACED_PREFIX)
                    .unwrap_or(line)
                    .to_owned(),
            );
        }
    }
    (base, added)
}

/// The stored file's text: the imported lines, with entries for discs that
/// have an added key commented out, then the added section.
fn assemble(base: &[String], added: &[String]) -> String {
    let ids: HashSet<String> = added.iter().filter_map(|l| entry_id(l)).collect();
    let mut out = String::new();
    for line in base {
        if entry_id(line).is_some_and(|id| ids.contains(&id)) {
            out.push_str(REPLACED_PREFIX);
        }
        out.push_str(line);
        out.push('\n');
    }
    if !added.is_empty() {
        while out.ends_with("\n\n") {
            out.pop();
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(ADDED_MARKER);
        out.push('\n');
        for line in added {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The disc ID (40 upper-case hex digits) of an entry line `0x<id> = …`.
fn entry_id(line: &str) -> Option<String> {
    let (id, _) = line.trim().split_once('=')?;
    let id = id.trim();
    if !(id.starts_with("0x") || id.starts_with("0X")) {
        return None;
    }
    key_input::normalise_disc_id(id)
}

/// Count entries in KEYDB.cfg text. Disc entries look like
/// `0x<40 hex digits> = Title | D | … | V | 0x…`; device keys like
/// `| DK | DEVICE_KEY 0x… | …`. Comments start with `;`.
fn parse(text: &str) -> KeyFileInfo {
    let mut info = KeyFileInfo {
        discs: 0,
        device_keys: 0,
        added: Vec::new(),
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
    info.added = split_sections(text)
        .1
        .iter()
        .filter_map(|line| {
            let id = entry_id(line)?;
            let (_, rest) = line.split_once('=')?;
            let title = rest.split('|').next().unwrap_or("").trim().to_owned();
            Some(AddedKey {
                disc_id: format!("0x{id}"),
                title,
            })
        })
        .collect();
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

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bloom-keys-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const ID: &str = "0x0123456789ABCDEF0123456789ABCDEF01234567";
    const ID2: &str = "0x1111111111111111111111111111111111111111";

    fn key(hex: &str) -> DiscKey {
        DiscKey {
            vuk: Some(hex.repeat(32)),
            unit_keys: Vec::new(),
        }
    }

    #[test]
    fn adds_keys_without_losing_imported_ones() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("add");
        let dest = dir.join("store").join("KEYDB.cfg");
        let fallback = dir.join("aacs-KEYDB.cfg");
        fs::write(&fallback, SAMPLE).unwrap();

        // No stored file yet: libaacs's own is copied in, then the key added.
        let r = add_disc_key_to(&dest, Some(&fallback), ID, "Buffy | S1", &key("A")).unwrap();
        assert_eq!(r.seeded_from.as_deref(), Some(fallback.as_path()));
        assert!(!r.replaced);
        assert_eq!(r.info.device_keys, 2);
        assert_eq!(r.info.discs, 2); // the sample's entry for ID is set aside
        assert_eq!(
            r.info.added,
            vec![AddedKey {
                disc_id: ID.to_owned(),
                title: "Buffy S1".to_owned()
            }]
        );
        let text = fs::read_to_string(&dest).unwrap();
        assert!(text.contains(&format!("{REPLACED_PREFIX}{ID}")));
        assert!(text.contains(&format!("{ID} = Buffy S1 | V | 0x{}", "A".repeat(32))));
        assert_eq!(
            fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Again for the same disc: replaced, not duplicated.
        let r = add_disc_key_to(&dest, Some(&fallback), ID, "Buffy S1", &key("B")).unwrap();
        assert!(r.replaced && r.seeded_from.is_none());
        assert_eq!(r.info.added.len(), 1);
        assert!(!fs::read_to_string(&dest).unwrap().contains(&"A".repeat(32)));

        // A new import keeps the added keys.
        add_disc_key_to(&dest, None, ID2, "Other", &key("C")).unwrap();
        let fresh = dir.join("new-KEYDB.cfg");
        fs::write(
            &fresh,
            format!("| PK | 0x00\n{ID} = From file | V | 0x{}\n", "D".repeat(32)),
        )
        .unwrap();
        let info = import_to(&fresh, &dest).unwrap();
        assert_eq!(info.added.len(), 2);
        assert_eq!(info.device_keys, 1);
        let text = fs::read_to_string(&dest).unwrap();
        assert!(text.contains(&format!("{REPLACED_PREFIX}{ID} = From file")));

        // Removing the added key brings the imported entry back.
        let info = remove_added_key_from(&dest, ID).unwrap().unwrap();
        assert_eq!(info.added.len(), 1);
        let text = fs::read_to_string(&dest).unwrap();
        assert!(
            text.lines()
                .any(|l| l.starts_with(&format!("{ID} = From file")))
        );
        assert!(!text.contains(REPLACED_PREFIX));

        // Removing the imported file keeps the added key; removing that
        // leaves nothing.
        remove_from(&dest).unwrap();
        let info = inspect(&dest).unwrap();
        assert_eq!((info.discs, info.device_keys, info.added.len()), (1, 0, 1));
        assert!(remove_added_key_from(&dest, ID2).unwrap().is_none());
        assert!(!dest.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adds_to_nothing() {
        let dir = temp_dir("fresh");
        let dest = dir.join("KEYDB.cfg");
        let r = add_disc_key_to(&dest, Some(&dir.join("missing")), ID, "", &key("1")).unwrap();
        assert!(r.seeded_from.is_none());
        assert_eq!(r.info.discs, 1);
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            format!(
                "{ADDED_MARKER}\n{ID} = Untitled | V | 0x{}\n",
                "1".repeat(32)
            )
        );
        assert!(add_disc_key_to(&dest, None, "0x12", "t", &key("1")).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explicit_path_wins() {
        let p = Path::new("/somewhere/KEYDB.cfg");
        assert_eq!(active(Some(p)).as_deref(), Some(p));
    }
}
