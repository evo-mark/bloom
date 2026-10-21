//! Audio files in the folders chosen in Settings → Audio (commentaries,
//! isolated scores and the like, to play alongside a film), filtered by the
//! file types left ticked there.

use std::path::{Path, PathBuf};

/// File extensions counted as audio (lowercase).
pub const EXTENSIONS: &[&str] = &[
    "aac", "ac3", "aif", "aiff", "alac", "ape", "dts", "dtshd", "eac3", "flac", "m4a", "m4b",
    "mka", "mlp", "mp2", "mp3", "oga", "ogg", "opus", "thd", "tta", "w64", "wav", "wma", "wv",
];

/// How deep into a folder's subfolders to look.
const MAX_DEPTH: usize = 8;
/// Stop after this many files (a folder of everything, say).
const MAX_FILES: usize = 20_000;

/// `path`'s extension, lowercase, if it's an audio one.
pub fn audio_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// Every audio file in `folders` and their subfolders, sorted (a
/// "folder" may be a file of its own, added one by one). Hidden files and
/// folders are skipped. Blocks: call it off the UI thread.
pub fn scan(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for folder in folders {
        if folder.is_file() {
            if audio_extension(folder).is_some() {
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
        } else if audio_extension(&path).is_some() {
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
    fn finds_audio_in_subfolders_and_filters_by_type() {
        let dir = std::env::temp_dir().join(format!("bloom-audio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Film/Extras")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in [
            "Film/commentary.FLAC",
            "Film/Extras/score.wav",
            "Film/notes.txt",
            ".hidden/secret.mp3",
            "track.mp3",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }

        let found = scan(std::slice::from_ref(&dir));
        let names: Vec<_> = found
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["Film/Extras/score.wav", "Film/commentary.FLAC", "track.mp3"]
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
