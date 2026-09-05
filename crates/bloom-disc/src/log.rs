//! libbluray's log, into Bloom's (`tracing`, target `libbluray`), and a
//! count of the units it couldn't decrypt.
//!
//! A UHD disc whose drive sends bus-encrypted data (a drive that isn't in
//! "LibreDrive" mode) can't be decrypted at all: libbluray logs a failure
//! for every unit and plays on with garbage. Counting them lets the player
//! notice and say so.

use std::ffi::{CStr, c_char};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};

use libbluray_sys as ffi;

static DECRYPT_FAILURES: AtomicU64 = AtomicU64::new(0);

/// Units libbluray has failed to decrypt, in this process so far. Watch it
/// grow while reading rather than reading it once.
pub fn decrypt_failures() -> u64 {
    DECRYPT_FAILURES.load(Ordering::Relaxed)
}

/// Route libbluray's log through ours. Once per process; before any disc
/// is opened.
pub(crate) fn install() {
    static INSTALLED: Once = Once::new();
    // SAFETY: `handle` matches BD_LOG_FUNC and is valid for the process.
    INSTALLED.call_once(|| unsafe { ffi::bd_set_debug_handler(Some(handle)) });
}

unsafe extern "C" fn handle(msg: *const c_char) {
    if msg.is_null() {
        return;
    }
    // SAFETY: libbluray passes a NUL-terminated message.
    let msg = unsafe { CStr::from_ptr(msg) }.to_string_lossy();
    if is_decrypt_failure(&msg) {
        DECRYPT_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
    tracing::debug!(target: "libbluray", "{}", msg.trim_end());
}

fn is_decrypt_failure(msg: &str) -> bool {
    msg.contains("Unable decrypt unit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_decrypt_failures() {
        assert!(is_decrypt_failure(
            "aacs.c:255: Unable decrypt unit (AACS)!\n"
        ));
        assert!(!is_decrypt_failure("bluray.c:761: m2ts filter error\n"));
    }
}
