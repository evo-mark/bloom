//! Running in a Flatpak sandbox.
//!
//! There, `XDG_CONFIG_HOME` and the other base directories are the app's
//! own (under `~/.var/app/<id>`), not the user's: settings start fresh, and
//! libaacs and libbdplus don't look in the user's `~/.config` for keys. The
//! sandbox is given read access to those folders (see the manifest), and
//! this module finds them: as the host had them (`HOST_XDG_*`, which
//! Flatpak passes on), else the XDG defaults.

use std::path::{Path, PathBuf};

/// Bloom is running in a Flatpak sandbox.
pub fn active() -> bool {
    Path::new("/.flatpak-info").is_file()
}

/// One of the user's own base directories (outside the sandbox): the
/// host's `$XDG_…_HOME` if it was set, else `~/<default>`.
fn host_dir(var: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(format!("HOST_{var}"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(default)))
}

/// The user's own `~/.config`, when it isn't `XDG_CONFIG_HOME` (in a
/// Flatpak sandbox).
pub fn host_config_dir() -> Option<PathBuf> {
    if !active() {
        return None;
    }
    host_dir("XDG_CONFIG_HOME", ".config")
}

/// First run in a Flatpak sandbox: bring in the settings, library, keys and
/// history of a Bloom installed outside it, by copying its folders (left
/// as they are). Nothing's done once the sandbox has settings of its own.
/// Call before the config is loaded.
pub fn import_native_settings() {
    if !active() {
        return;
    }
    let Some(dirs) = crate::config::project_dirs() else {
        return;
    };
    // (The folder may be there, empty: Flatpak makes it for mounts.)
    if dirs.config_dir().join("config.toml").exists() {
        return;
    }
    let state = dirs.state_dir().unwrap_or(dirs.data_local_dir());
    let pairs = [
        (host_dir("XDG_CONFIG_HOME", ".config"), dirs.config_dir()),
        (host_dir("XDG_DATA_HOME", ".local/share"), dirs.data_dir()),
        (host_dir("XDG_STATE_HOME", ".local/state"), state),
    ];
    for (host, ours) in pairs {
        let Some(from) = host.map(|h| h.join("bloom")) else {
            continue;
        };
        if !from.is_dir() || from == ours {
            continue;
        }
        match copy_tree(&from, ours) {
            Ok(files) => tracing::info!(
                from = %from.display(),
                to = %ours.display(),
                files,
                "brought in settings from Bloom outside the sandbox"
            ),
            Err(e) => tracing::warn!(
                from = %from.display(),
                error = %e,
                "can't bring in settings from Bloom outside the sandbox"
            ),
        }
    }
}

/// Copy the folder `from` (files and folders; links left out) to `to`.
/// How many files were copied.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut files = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if kind.is_dir() {
            files += copy_tree(&entry.path(), &dest)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &dest)?;
            files += 1;
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_folders() {
        let root = std::env::temp_dir().join(format!("bloom-flatpak-{}", std::process::id()));
        let from = root.join("from");
        std::fs::create_dir_all(from.join("keys")).unwrap();
        std::fs::write(from.join("config.toml"), "a").unwrap();
        std::fs::write(from.join("keys/KEYDB.cfg"), "b").unwrap();
        let to = root.join("to");
        assert_eq!(copy_tree(&from, &to).unwrap(), 2);
        assert_eq!(
            std::fs::read_to_string(to.join("keys/KEYDB.cfg")).unwrap(),
            "b"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
