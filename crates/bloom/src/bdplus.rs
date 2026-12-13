//! User-supplied BD+ files for libbdplus (its `vm0` folder).
//!
//! libbluray gives libbdplus no configuration path; libbdplus looks for
//! `bdplus/vm0/` under `$XDG_CONFIG_HOME` (`~/.config`) and then each entry
//! of `$XDG_CONFIG_DIRS`. Bloom imports the folder to
//! `~/.local/share/bloom/keys/bdplus/vm0/` (owner-only) and puts
//! `~/.local/share/bloom/keys` first in `XDG_CONFIG_DIRS` at startup, so the
//! copy is found without writing to `~/.config`. A `~/.config/bdplus/vm0`
//! the user set up themselves still takes precedence.

use rust_i18n::t;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::project_dirs;
use crate::keys::{create_private_dir, private_file};

/// Files libbdplus can't start without.
const REQUIRED: [&str; 3] = ["memory.map", "aes_keys.bin", "ecdsa_keys.txt"];
/// Far beyond a real vm0 folder; refuse anything larger.
const MAX_FILES: usize = 512;
const MAX_TOTAL: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BdplusInfo {
    pub files: usize,
    pub modified: Option<SystemTime>,
}

/// The directory added to `XDG_CONFIG_DIRS` (holds `bdplus/vm0`).
fn search_root() -> Option<PathBuf> {
    project_dirs().map(|d| d.data_dir().join("keys"))
}

/// Where the imported `vm0` folder lives.
pub fn stored_path() -> Option<PathBuf> {
    search_root().map(|r| r.join("bdplus").join("vm0"))
}

/// A `vm0` set up outside Bloom (`~/.config/bdplus/vm0`), which libbdplus
/// prefers over Bloom's copy.
pub fn user_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    // In a Flatpak sandbox, the user's own ~/.config too.
    [home, crate::flatpak::host_config_dir()]
        .into_iter()
        .flatten()
        .map(|dir| dir.join("bdplus").join("vm0"))
        .find(|p| p.join("memory.map").is_file())
}

/// Let libbdplus find the imported folder (and, in a Flatpak sandbox,
/// libaacs and libbdplus the user's own `~/.config/aacs` and `bdplus`).
/// Must run at startup, before any other thread exists (it changes the
/// process environment).
pub fn register_search_path() {
    let Some(root) = search_root() else { return };
    let existing = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into()); // the XDG default when unset
    let host = crate::flatpak::host_config_dir()
        .map(|dir| format!("{}:", dir.display()))
        .unwrap_or_default();
    let value = format!("{}:{host}{existing}", root.display());
    // SAFETY: called first thing in `main`, while the process is
    // single-threaded, so nothing reads the environment concurrently.
    unsafe { std::env::set_var("XDG_CONFIG_DIRS", value) };
}

/// Summarise an imported (or candidate) `vm0` folder.
pub fn inspect(vm0: &Path) -> Result<BdplusInfo, String> {
    if let Some(missing) = REQUIRED.iter().find(|f| !vm0.join(f).is_file()) {
        return Err(t!(
            "bdplus.err.missing_file",
            path = vm0.display(),
            file = missing
        )
        .into_owned());
    }
    let files = list_files(vm0)?;
    let modified = fs::metadata(vm0.join("memory.map"))
        .and_then(|m| m.modified())
        .ok();
    Ok(BdplusInfo {
        files: files.len(),
        modified,
    })
}

/// Copy the chosen folder (`vm0` itself, or a folder containing `vm0` or
/// `bdplus/vm0`) into Bloom's storage, replacing any earlier import.
pub fn import(src: &Path) -> Result<BdplusInfo, String> {
    let dest = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    import_to(src, &dest)
}

fn import_to(src: &Path, dest: &Path) -> Result<BdplusInfo, String> {
    let vm0 = [
        src.to_path_buf(),
        src.join("vm0"),
        src.join("bdplus").join("vm0"),
    ]
    .into_iter()
    .find(|p| p.join("memory.map").is_file())
    .ok_or_else(|| t!("bdplus.err.not_found", path = src.display()).into_owned())?;
    inspect(&vm0)?;
    let files = list_files(&vm0)?;

    let parent = dest
        .parent()
        .ok_or_else(|| t!("keys.err.bad_path").into_owned())?;
    create_private_dir(parent)?;
    // Build the copy beside the destination, then swap it in, so a failed
    // import leaves the previous files untouched.
    let tmp = parent.join(".vm0.tmp");
    let _ = fs::remove_dir_all(&tmp);
    let copy = || -> Result<(), String> {
        create_private_dir(&tmp)?;
        for rel in &files {
            let to = tmp.join(rel);
            if let Some(dir) = to.parent() {
                create_private_dir(dir)?;
            }
            let bytes = fs::read(vm0.join(rel)).map_err(|e| {
                t!("bdplus.err.read", path = vm0.join(rel).display(), error = e).into_owned()
            })?;
            use std::io::Write;
            private_file(&to)
                .and_then(|mut f| f.write_all(&bytes))
                .map_err(|e| t!("bdplus.err.write", path = to.display(), error = e).into_owned())?;
        }
        if dest.exists() {
            fs::remove_dir_all(dest).map_err(|e| {
                t!("bdplus.err.replace", path = dest.display(), error = e).into_owned()
            })?;
        }
        fs::rename(&tmp, dest)
            .map_err(|e| t!("bdplus.err.save", path = dest.display(), error = e).into_owned())
    };
    if let Err(e) = copy() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    tracing::info!(files = files.len(), "BD+ files imported");
    inspect(dest)
}

/// Delete the imported folder.
pub fn remove() -> Result<(), String> {
    let path = stored_path().ok_or_else(|| t!("keys.err.no_data_dir").into_owned())?;
    match fs::remove_dir_all(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(t!("keys.err.remove", path = path.display(), error = e).into_owned()),
    }
}

/// Regular files under `dir` (relative paths), within the size limits.
/// Symlinks are skipped so an import can't pull in files from elsewhere.
fn list_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        let entries = fs::read_dir(dir.join(&rel)).map_err(|e| {
            t!(
                "bdplus.err.read",
                path = dir.join(&rel).display(),
                error = e
            )
            .into_owned()
        })?;
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = rel.join(entry.file_name());
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                total += entry.metadata().map_or(0, |m| m.len());
                out.push(path);
                if out.len() > MAX_FILES || total > MAX_TOTAL {
                    return Err(t!("bdplus.err.too_large", path = dir.display()).into_owned());
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path) {
        let vm0 = root.join("bdplus").join("vm0");
        fs::create_dir_all(vm0.join("sub")).unwrap();
        for f in REQUIRED {
            fs::write(vm0.join(f), f).unwrap();
        }
        fs::write(vm0.join("sub").join("extra.bin"), "x").unwrap();
    }

    #[test]
    fn imports_from_parent_folders_privately() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bloom-bdplus-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("download");
        fixture(&src);
        let dest = dir.join("store").join("bdplus").join("vm0");

        // Picking the download folder finds bdplus/vm0 inside it.
        let info = import_to(&src, &dest).unwrap();
        assert_eq!(info.files, 4);
        assert_eq!(
            fs::read_to_string(dest.join("sub").join("extra.bin")).unwrap(),
            "x"
        );
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dest.join("memory.map")), 0o600);
        assert_eq!(mode(&dest), 0o700);

        // Re-importing vm0 itself replaces the copy.
        fs::remove_file(src.join("bdplus/vm0/sub/extra.bin")).unwrap();
        assert_eq!(import_to(&src.join("bdplus/vm0"), &dest).unwrap().files, 3);
        assert!(!dest.join("sub").join("extra.bin").exists());

        // Incomplete folders are refused and leave the copy alone.
        fs::remove_file(src.join("bdplus/vm0/ecdsa_keys.txt")).unwrap();
        let err = import_to(&src, &dest).unwrap_err();
        assert!(err.contains("ecdsa_keys.txt"), "{err}");
        assert!(dest.join("ecdsa_keys.txt").is_file());
        assert!(import_to(&dir.join("nothing"), &dest).is_err());

        fs::remove_dir_all(&dir).unwrap();
    }
}
