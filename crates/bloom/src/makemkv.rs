//! Putting a drive into LibreDrive mode with the user's own MakeMKV.
//!
//! 4K (UHD) discs are bus-encrypted between drive and computer; drives that
//! can run in LibreDrive mode send the data without it, which libaacs then
//! decrypts with the user's keys. MakeMKV switches the mode on when it opens
//! a disc, and it lasts until the disc comes out or the drive resets. Bloom
//! doesn't do this itself: it asks MakeMKV, if installed, to read the disc.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = "makemkvcon";
/// Reading a 4K disc's titles can take a while; past this, give up.
const TIME_LIMIT: Duration = Duration::from_secs(150);

#[derive(Debug)]
pub enum UnlockError {
    /// `makemkvcon` isn't installed (or isn't on the PATH).
    NotInstalled,
    /// It ran and failed: its last message, if any.
    Failed(Option<String>),
    /// It read the disc without switching LibreDrive on: the drive (or its
    /// firmware) doesn't support it.
    NoLibreDrive,
    TimedOut,
}

/// Whether MakeMKV's command-line program is available.
pub fn installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(PROGRAM).is_file()))
}

/// Have MakeMKV open the disc in `device` (e.g. `/dev/sr0`), which puts a
/// drive that supports it into LibreDrive mode. Blocks: call it off the UI
/// thread.
pub fn unlock(device: &Path) -> Result<(), UnlockError> {
    let started = Instant::now();
    let mut child = Command::new(PROGRAM)
        // Robot (machine-readable) output; only this drive.
        .args(["-r", "--noscan", "info"])
        .arg(format!("dev:{}", device.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                UnlockError::NotInstalled
            } else {
                UnlockError::Failed(Some(e.to_string()))
            }
        })?;
    // Read its output as it comes, so a full pipe never stalls it.
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_string(&mut out);
        }
        out
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > TIME_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(UnlockError::TimedOut);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(e) => return Err(UnlockError::Failed(Some(e.to_string()))),
        }
    };
    let output = reader.join().unwrap_or_default();
    let libredrive = uses_libredrive(&output);
    tracing::info!(
        ?status,
        secs = started.elapsed().as_secs(),
        libredrive,
        "MakeMKV read the disc"
    );
    // MakeMKV switches the mode on as it opens the drive, before (and
    // whether or not) it can decrypt the disc itself: that's what counts.
    if libredrive {
        Ok(())
    } else if status.success() {
        Err(UnlockError::NoLibreDrive)
    } else {
        Err(UnlockError::Failed(last_message(&output)))
    }
}

/// Whether MakeMKV said it put the drive in LibreDrive mode
/// (`MSG:1011,…,"Using LibreDrive mode (…)"`).
fn uses_libredrive(output: &str) -> bool {
    output.lines().any(|l| {
        l.starts_with("MSG:1011,") || (l.starts_with("MSG:") && l.contains("Using LibreDrive mode"))
    })
}

/// The text of the last `MSG:` line of robot output:
/// `MSG:code,flags,count,"text","format",…`.
fn last_message(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let rest = line.strip_prefix("MSG:")?;
        let start = rest.find('"')? + 1;
        let len = rest[start..].find('"')?;
        Some(rest[start..start + len].to_string()).filter(|m| !m.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_libredrive_switched_on() {
        let on = "MSG:1005,0,1,\"MakeMKV v2.1.0 started\",\"%1 started\",\"x\"\n\
                  MSG:1011,0,1,\"Using LibreDrive mode (v06.3 id=0)\",\"%1\",\"x\"\n\
                  MSG:5010,0,0,\"Failed to open disc\",\"Failed to open disc\"\n";
        assert!(
            uses_libredrive(on),
            "even if MakeMKV can't decrypt it itself"
        );
        assert!(!uses_libredrive(
            "MSG:5010,0,0,\"Failed to open disc\",\"x\"\n"
        ));
    }

    #[test]
    fn last_robot_message() {
        let out = "DRV:0,2,999,1,\"BD-RE\",\"FILM\",\"/dev/sr0\"\n\
                   MSG:1005,0,1,\"MakeMKV v1.17 started\",\"%1 started\",\"MakeMKV v1.17\"\n\
                   MSG:5021,260,1,\"This application version is too old.\",\"%1\",\"x\"\n";
        assert_eq!(
            last_message(out).as_deref(),
            Some("This application version is too old.")
        );
        assert_eq!(last_message("DRV:0,0,999,0,\"\",\"\",\"\"\n"), None);
    }
}
