//! Decrypting with MakeMKV's `libmmbd` instead of libaacs and libbdplus
//! (Settings → Keys → "Decrypt with MakeMKV").
//!
//! libmmbd stands in for both libraries: libbluray loads it in their place
//! when `LIBAACS_PATH` / `LIBBDPLUS_PATH` name it. It decrypts with
//! MakeMKV's own keys (and LibreDrive), so discs missing from the user's
//! KEYDB play, and the drive never gets libaacs's authentication handshake
//! (which some drives, behind some USB bridges, never answer). It's the
//! user's own MakeMKV installation: Bloom ships nothing of it.
//!
//! libbluray reads those variables as it opens each disc, so they're set
//! once, at startup, while the process has a single thread: a change in
//! Settings applies after a restart.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Decryption;

/// The library's name, as libbluray is told to load it.
const LIBRARY: &str = "libmmbd";
const FILE: &str = "libmmbd.so.0";

/// Where distributions (and MakeMKV's own installer) put libraries.
const LIBRARY_DIRS: &[&str] = &[
    "/usr/lib",
    "/usr/lib64",
    "/usr/local/lib",
    "/usr/local/lib64",
    "/lib",
    "/lib64",
    "/usr/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
];

/// libmmbd is in use (set at startup).
static IN_USE: AtomicBool = AtomicBool::new(false);

/// Where MakeMKV's libmmbd is installed, if it is (looked for once).
pub fn installed() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(find).as_deref()
}

fn find() -> Option<PathBuf> {
    let from_env = std::env::var_os("LD_LIBRARY_PATH")
        .map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
        .unwrap_or_default();
    from_env
        .into_iter()
        .chain(LIBRARY_DIRS.iter().map(PathBuf::from))
        .map(|dir| dir.join(FILE))
        .find(|p| p.is_file())
}

/// Discs are being decrypted with libmmbd in this run.
pub fn in_use() -> bool {
    IN_USE.load(Ordering::Relaxed)
}

/// Have libbluray load libmmbd, if `choice` asks for MakeMKV and it's
/// installed. Leaves alone variables the user has set themselves.
///
/// # Safety
/// Changes the process environment: call while the process has a single
/// thread (first thing in `main`).
pub unsafe fn choose(choice: Decryption) {
    let wanted = choice == Decryption::MakeMkv;
    let found = installed();
    let already = std::env::var_os("LIBAACS_PATH").is_some_and(|v| names_mmbd(Path::new(&v)));
    if already {
        IN_USE.store(true, Ordering::Relaxed);
        return;
    }
    if !wanted {
        return;
    }
    let Some(path) = found else {
        tracing::info!("MakeMKV's libmmbd isn't installed: decrypting with libaacs");
        return;
    };
    for var in ["LIBAACS_PATH", "LIBBDPLUS_PATH"] {
        if std::env::var_os(var).is_none() {
            // SAFETY: the caller guarantees a single thread.
            unsafe { std::env::set_var(var, LIBRARY) };
        }
    }
    tracing::info!(library = %path.display(), "decrypting with MakeMKV's libmmbd");
    IN_USE.store(true, Ordering::Relaxed);
}

/// `value` (of `LIBAACS_PATH`) names libmmbd.
fn names_mmbd(value: &Path) -> bool {
    value
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(LIBRARY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_libmmbd_however_its_named() {
        assert!(names_mmbd(Path::new("libmmbd")));
        assert!(names_mmbd(Path::new("/usr/lib/libmmbd.so.0")));
        assert!(!names_mmbd(Path::new("libaacs")));
    }
}
