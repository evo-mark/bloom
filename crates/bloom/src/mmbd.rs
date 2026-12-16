//! Decrypting with MakeMKV's `libmmbd` when the user's own keys can't
//! (Settings → Keys → "Use MakeMKV when needed").
//!
//! libmmbd stands in for both libaacs and libbdplus: libbluray loads it in
//! their place when `LIBAACS_PATH` / `LIBBDPLUS_PATH` name it. It decrypts
//! with MakeMKV's own keys (and LibreDrive), so discs missing from the user's
//! KEYDB play. Bloom tries every disc with the user's keys first and opens it
//! with libmmbd only if they don't unlock it (see `bloom_disc::decrypt`), so
//! the drive gets libaacs's authentication handshake whenever the KEYDB has
//! the disc. It's the user's own MakeMKV installation: Bloom ships nothing of
//! it.
//!
//! The variables libbluray reads are prepared once, at startup, while the
//! process has a single thread; turning the fallback on or off afterwards
//! takes effect at once.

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

/// The user's own `LIBAACS_PATH` names libmmbd: always in use.
static FORCED: AtomicBool = AtomicBool::new(false);
/// Bloom's fallback to libmmbd is on.
static FALLBACK: AtomicBool = AtomicBool::new(false);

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

/// Discs may be decrypted with libmmbd in this run.
pub fn in_use() -> bool {
    FORCED.load(Ordering::Relaxed) || FALLBACK.load(Ordering::Relaxed)
}

/// Prepare libbluray's library variables, and turn the fallback on if
/// `choice` asks for MakeMKV and it's installed. Leaves alone variables the
/// user has set themselves.
///
/// # Safety
/// Changes the process environment: call while the process has a single
/// thread (first thing in `main`).
pub unsafe fn init(choice: Decryption) {
    if std::env::var_os("LIBAACS_PATH").is_some_and(|v| names_mmbd(Path::new(&v))) {
        FORCED.store(true, Ordering::Relaxed);
        return;
    }
    if installed().is_none() {
        if choice == Decryption::MakeMkv {
            tracing::info!("MakeMKV's libmmbd isn't installed: decrypting with libaacs");
        }
        return;
    }
    // SAFETY: the caller guarantees a single thread.
    if !unsafe { bloom_disc::prepare_decryption() } {
        return;
    }
    apply(choice);
}

/// Use libmmbd for discs the user's keys can't open, or don't (takes effect
/// with the next disc opened).
pub fn apply(choice: Decryption) {
    let on = choice == Decryption::MakeMkv && installed().is_some();
    bloom_disc::set_decryption_fallback(on);
    FALLBACK.store(on && bloom_disc::fallback_enabled(), Ordering::Relaxed);
    if on {
        tracing::info!("discs the keys don't open are decrypted with MakeMKV's libmmbd");
    }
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
