//! Moving files and folders to the desktop's Trash, so a deletion can be
//! undone from the file manager. In a Flatpak sandbox the Trash portal does
//! it (the sandbox's own data folder isn't the host's Trash); elsewhere the
//! freedesktop.org Trash is written directly.

use std::os::fd::AsFd;
use std::path::Path;

/// Move `path` (a file, or a folder and everything in it) to the Trash.
/// Blocks: not on the UI thread.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    if crate::flatpak::active() {
        portal(path)
    } else {
        trash::delete(path).map_err(|e| e.to_string())
    }
}

/// Ask `org.freedesktop.portal.Trash` to trash `path`, handing it the open
/// file (as the portal takes).
fn portal(path: &Path) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let connection = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Trash"),
            "TrashFile",
            &(zbus::zvariant::Fd::from(file.as_fd()),),
        )
        .map_err(|e| e.to_string())?;
    match reply.body().deserialize::<u32>() {
        Ok(1) => Ok(()),
        Ok(_) => Err("the Trash portal couldn't move it".into()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moves a scratch file to your real Trash: `cargo test -p bloom
    /// file_trash -- --ignored`.
    #[test]
    #[ignore]
    fn trash_live() {
        let path = std::env::temp_dir().join("bloom-trash-test.txt");
        std::fs::write(&path, "bloom").unwrap();
        move_to_trash(&path).unwrap();
        assert!(!path.exists());
    }
}
