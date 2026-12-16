//! Choosing which library decrypts a disc: the user's own keys (libaacs and
//! libbdplus), or, as a fallback, MakeMKV's `libmmbd`.
//!
//! libbluray loads the decryption libraries named by `LIBAACS_PATH` and
//! `LIBBDPLUS_PATH` each time it opens a disc. [`prepare`] points them at the
//! ordinary libraries once, at startup, while the process has one thread. With
//! the fallback on, [`Disc::open`](crate::Disc::open) then tries the disc with
//! those, and only if AACS can't be handled (no key for the disc) opens it
//! again with libmmbd. The variables always exist already by then, so
//! switching only overwrites their values in place.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

/// What libbluray loads when nothing is set.
const LIBAACS: &str = "libaacs";
const LIBBDPLUS: &str = "libbdplus";
/// MakeMKV's stand-in for both.
const LIBMMBD: &str = "libmmbd";

/// The variables were set up by [`prepare`] (and aren't the user's own).
static PREPARED: AtomicBool = AtomicBool::new(false);
/// Discs libaacs can't open are tried with libmmbd.
static FALLBACK: AtomicBool = AtomicBool::new(false);
/// One disc is opened at a time: the variables are process-wide.
static OPENING: Mutex<()> = Mutex::new(());

/// Name the ordinary libraries explicitly, so they can be swapped later.
/// Leaves alone variables the user has set. Returns whether the fallback can
/// work (neither was set).
///
/// # Safety
/// Changes the process environment: call while the process has a single
/// thread (first thing in `main`).
pub unsafe fn prepare() -> bool {
    if std::env::var_os("LIBAACS_PATH").is_some() || std::env::var_os("LIBBDPLUS_PATH").is_some() {
        return false;
    }
    // SAFETY: the caller guarantees a single thread.
    unsafe {
        std::env::set_var("LIBAACS_PATH", LIBAACS);
        std::env::set_var("LIBBDPLUS_PATH", LIBBDPLUS);
    }
    PREPARED.store(true, Ordering::Relaxed);
    true
}

/// Fall back to libmmbd for discs the user's keys can't open (after
/// [`prepare`]; takes effect for the next disc opened).
pub fn set_fallback(on: bool) {
    FALLBACK.store(on && PREPARED.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// The fallback is on.
pub fn fallback_enabled() -> bool {
    FALLBACK.load(Ordering::Relaxed)
}

/// Which libraries libbluray loads for the next disc it opens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backend {
    Own,
    MakeMkv,
}

/// Held while a disc is opened under a chosen backend.
pub(crate) fn lock() -> MutexGuard<'static, ()> {
    OPENING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Point libbluray at `backend`'s libraries (hold [`lock`]).
pub(crate) fn select(backend: Backend) {
    let (aacs, bdplus) = match backend {
        Backend::Own => (LIBAACS, LIBBDPLUS),
        Backend::MakeMkv => (LIBMMBD, LIBMMBD),
    };
    // SAFETY: both variables were set by `prepare` at startup, so these
    // replace a value in place: the environment itself isn't reallocated
    // under readers on other threads, and glibc keeps the old strings.
    unsafe {
        std::env::set_var("LIBAACS_PATH", aacs);
        std::env::set_var("LIBBDPLUS_PATH", bdplus);
    }
}
