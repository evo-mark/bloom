//! Video files in the folders chosen in Settings → Library → Videos:
//! which types are there, and how many of each, for "Show video types".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// File extensions counted as video (lowercase).
pub const EXTENSIONS: &[&str] = &[
    "avi", "iso", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogv", "ts", "webm",
    "wmv",
];

/// How deep into a folder's subfolders to look.
const MAX_DEPTH: usize = 8;
/// Stop after this many files (a folder of everything, say).
const MAX_FILES: usize = 20_000;

/// `path`'s extension, lowercase, if it's a video one.
pub fn video_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// Every video file in `folders` and their subfolders, sorted (a
/// "folder" may be a file of its own, added one by one). Hidden files and
/// folders are skipped. Blocks: call it off the UI thread.
pub fn scan(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for folder in folders {
        if folder.is_file() {
            if video_extension(folder).is_some() {
                found.push(folder.clone());
            }
        } else {
            walk(folder, 0, &mut found);
        }
    }
    found.sort();
    found.dedup();
    found
}

/// How many video files of each type are in `folders` and their
/// subfolders. Hidden files and folders are skipped. Blocks: call it off
/// the UI thread.
pub fn count_types(folders: &[PathBuf]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for path in &scan(folders) {
        if let Some(ext) = video_extension(path) {
            *counts.entry(ext).or_insert(0) += 1;
        }
    }
    counts
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || found.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        // Follows links, so a linked folder is searched too (the depth
        // limit stops loops).
        if path.is_dir() {
            walk(&path, depth + 1, found);
        } else if video_extension(&path).is_some() {
            if found.len() >= MAX_FILES {
                return;
            }
            found.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_video_types_in_subfolders() {
        let dir = std::env::temp_dir().join(format!("bloom-video-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Films/Extras")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in [
            "Films/one.MKV",
            "Films/two.mkv",
            "Films/Extras/trailer.mp4",
            "Films/poster.jpg",
            ".hidden/secret.mkv",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        // The same folder twice counts once.
        let counts = count_types(&[dir.clone(), dir.join("Films")]);
        assert_eq!(
            counts.into_iter().collect::<Vec<_>>(),
            [("mkv".to_string(), 2), ("mp4".to_string(), 1)]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
