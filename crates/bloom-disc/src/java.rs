//! Choosing the Java runtime for BD-J (Java) disc menus.
//!
//! libbluray loads a JVM from `JAVA_HOME`, else from a fixed list that starts
//! with the distribution's `default-java`. libbluray 1.3 redirects the menu
//! program's file reads to the disc by patching a private field of
//! `java.io.File`, which Java 21 no longer has: the patch fails and menus
//! that read their own files from the disc crash on start
//! ("Hooking FileSystem class failed"). Java 17 and older still work, so
//! Bloom's packages ship a Java 17 runtime, and failing that an installed
//! one is preferred.

use std::path::{Path, PathBuf};

/// Newest Java version libbluray's file-system hook works with.
pub const NEWEST_COMPATIBLE_JAVA: u32 = 17;

/// Where system JVMs are installed.
const JVM_ROOT: &str = "/usr/lib/jvm";
/// Where the Java runtime shipped with Bloom (in the AppImage, the tarball
/// and the .deb) is, from the executable's folder: `bin/bloom` beside
/// `lib/bloom/jre`.
const BUNDLED: &str = "../lib/bloom/jre";

/// An installed Java runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRuntime {
    pub home: PathBuf,
    /// Feature version: 8, 11, 17, 21, …
    pub version: u32,
}

/// Point libbluray at a compatible JVM (see the module docs): the one
/// shipped with Bloom, else the newest installed one that works, unless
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
    let compatible = |r: &JavaRuntime| r.version <= NEWEST_COMPATIBLE_JAVA;
    let runtime = bundled_runtime().filter(compatible).or_else(|| {
        installed_runtimes(Path::new(JVM_ROOT))
            .into_iter()
            .filter(compatible)
            .max_by_key(|r| r.version)
    })?;
    // SAFETY: the caller guarantees no other thread is running.
    unsafe { std::env::set_var("JAVA_HOME", &runtime.home) };
    Some(runtime)
}

/// The Java runtime shipped with Bloom, if this is a package that has one.
pub fn bundled_runtime() -> Option<JavaRuntime> {
    let exe = std::env::current_exe().ok()?;
    runtime_at(&exe.parent()?.join(BUNDLED))
}

/// Runtimes under `root` that libbluray can load, once each
/// (distributions add symlinked aliases).
pub fn installed_runtimes(root: &Path) -> Vec<JavaRuntime> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<JavaRuntime> = Vec::new();
    for entry in entries.flatten() {
        if let Some(runtime) = runtime_at(&entry.path())
            && !found.iter().any(|r| r.home == runtime.home)
        {
            found.push(runtime);
        }
    }
    found.sort_by(|a, b| a.home.cmp(&b.home));
    found
}

/// The runtime at `home`, if libbluray can load it (it has `libjvm.so`)
/// and its version is known.
fn runtime_at(home: &Path) -> Option<JavaRuntime> {
    let home = home.canonicalize().ok()?;
    if !has_libjvm(&home) {
        return None;
    }
    let version = release_version(&std::fs::read_to_string(home.join("release")).ok()?)?;
    Some(JavaRuntime { home, version })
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

    #[test]
    fn finds_runtimes() {
        let root = std::env::temp_dir().join(format!("bloom-java-{}", std::process::id()));
        let home = root.join("jre");
        std::fs::create_dir_all(home.join("lib/server")).unwrap();
        std::fs::write(home.join("lib/server/libjvm.so"), "").unwrap();
        std::fs::write(home.join("release"), "JAVA_VERSION=\"17.0.21\"\n").unwrap();
        std::os::unix::fs::symlink(&home, root.join("alias")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        let found = installed_runtimes(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, 17);
        assert_eq!(runtime_at(&root.join("empty")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
