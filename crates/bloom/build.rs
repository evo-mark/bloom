//! Records the resolved versions of notable dependencies (from Cargo.lock)
//! for the About dialog.

use std::path::PathBuf;

/// Crates listed in About. What each is used for is translated:
/// `about.crate.<name>` in `locales/app.yml`.
const CRATES: &[&str] = &[
    "gpui",
    "libbluray-sys",
    "ffmpeg-next",
    "cpal",
    "image",
    "async-channel",
    "clap",
    "serde",
    "toml",
    "directories",
    "tracing",
    "anyhow",
    "thiserror",
    "rust-i18n",
    "lofty",
    "notify",
    "rayon",
    "jiff",
    "ureq",
    "serde_json",
    "zbus",
    "ksni",
    "resvg",
    "subparse",
    "isolang",
    "encoding_rs",
    "dolby_vision",
];

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let lock_path = manifest.join("../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    // rust-i18n reads these while compiling, without telling Cargo: rebuild
    // when they change.
    println!("cargo:rerun-if-changed=locales");
    let lock = std::fs::read_to_string(&lock_path).unwrap_or_default();

    let mut out = String::from("pub const CRATES: &[(&str, &str)] = &[\n");
    for name in CRATES {
        let version = locked_version(&lock, name).unwrap_or_else(|| "?".into());
        out.push_str(&format!("    ({name:?}, {version:?}),\n"));
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("crates.rs");
    std::fs::write(dest, out).unwrap();
}

/// Highest version of `name` in Cargo.lock. Older duplicates come from other
/// crates' dependencies; Bloom's own (direct) dependency is the newest.
fn locked_version(lock: &str, name: &str) -> Option<String> {
    let mut best: Option<(Vec<u64>, String)> = None;
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() != format!("name = \"{name}\"") {
            continue;
        }
        let Some(version) = lines
            .next()
            .and_then(|l| l.trim().strip_prefix("version = \""))
        else {
            continue;
        };
        let version = version.trim_end_matches('"').to_string();
        let key: Vec<u64> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        if best.as_ref().is_none_or(|(k, _)| key > *k) {
            best = Some((key, version));
        }
    }
    best.map(|(_, v)| v)
}
