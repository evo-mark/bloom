//! Choosing the Java runtime for BD-J (Java) disc menus.
//!
//! libbluray loads a JVM from `JAVA_HOME`, else from a fixed list that starts
//! with the distribution's `default-java`. libbluray 1.3 redirects the menu
//! program's file reads to the disc by patching a private field of
//! `java.io.File`, which Java 21 no longer has: the patch fails and menus
//! that read their own files from the disc crash on start
//! ("Hooking FileSystem class failed"). Java 17 and older still work, so when
//! one is installed it's preferred.

use std::path::{Path, PathBuf};

/// Newest Java version libbluray's file-system hook works with.
pub const NEWEST_COMPATIBLE_JAVA: u32 = 17;

/// Where system JVMs are installed.
const JVM_ROOT: &str = "/usr/lib/jvm";

/// An installed Java runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRuntime {
    pub home: PathBuf,
    /// Feature version: 8, 11, 17, 21, …
    pub version: u32,
}

/// Point libbluray at a compatible JVM (see the module docs), unless
/// `JAVA_HOME` is already set. Returns the runtime chosen, if any.
///
/// # Safety
///
/// Changes the process environment: call it at startup, before any other
/// thread exists.
pub unsafe fn prefer_compatible_java() -> Option<JavaRuntime> {
    if std::env::var_os("JAVA_HOME").is_some_and(|v| !v.is_empty()) {
        return None; // the user's choice
    }
    let runtime = installed_runtimes(Path::new(JVM_ROOT))
        .into_iter()
        .filter(|r| r.version <= NEWEST_COMPATIBLE_JAVA)
        .max_by_key(|r| r.version)?;
    // SAFETY: the caller guarantees no other thread is running.
    unsafe { std::env::set_var("JAVA_HOME", &runtime.home) };
    Some(runtime)
}

/// Runtimes under `root` that libbluray can load (they have `libjvm.so`),
/// once each (distributions add symlinked aliases).
pub fn installed_runtimes(root: &Path) -> Vec<JavaRuntime> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<JavaRuntime> = Vec::new();
    for entry in entries.flatten() {
        let Ok(home) = entry.path().canonicalize() else {
            continue;
        };
        if found.iter().any(|r| r.home == home) || !has_libjvm(&home) {
            continue;
        }
        if let Some(version) = std::fs::read_to_string(home.join("release"))
            .ok()
            .as_deref()
            .and_then(release_version)
        {
            found.push(JavaRuntime { home, version });
        }
    }
    found.sort_by(|a, b| a.home.cmp(&b.home));
    found
}

fn has_libjvm(home: &Path) -> bool {
    [
        "lib/server/libjvm.so",
        "jre/lib/amd64/server/libjvm.so",
        "lib/amd64/server/libjvm.so",
    ]
    .iter()
    .any(|p| home.join(p).is_file())
}

/// The feature version from a JDK `release` file: `JAVA_VERSION="17.0.21"`
/// → 17, `JAVA_VERSION="1.8.0_412"` → 8.
fn release_version(release: &str) -> Option<u32> {
    let value = release
        .lines()
        .find_map(|l| l.strip_prefix("JAVA_VERSION="))?
        .trim()
        .trim_matches('"');
    let mut parts = value.split(['.', '_', '+', '-']);
    match parts.next()?.parse().ok()? {
        1 => parts.next()?.parse().ok(),
        v => Some(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_versions() {
        assert_eq!(
            release_version("IMPLEMENTOR=\"Ubuntu\"\nJAVA_VERSION=\"21.0.13.1\"\n"),
            Some(21)
        );
        assert_eq!(release_version("JAVA_VERSION=\"17.0.21\""), Some(17));
        assert_eq!(release_version("JAVA_VERSION=\"1.8.0_412\""), Some(8));
        assert_eq!(release_version("JAVA_VERSION=\"11\""), Some(11));
        assert_eq!(release_version("OS_NAME=Linux"), None);
    }
}
