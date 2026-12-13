//! Find Blu-ray disc roots (folders containing `BDMV/index.bdmv`) under a
//! user-chosen path, e.g. a box-set folder holding several discs.

use std::path::{Path, PathBuf};

/// How many directory levels below the chosen folder to search.
const MAX_DEPTH: usize = 2;

/// Resolve `path` to the disc root(s) libbluray can open.
///
/// - A file or device node (ISO, `/dev/sr0`) is returned as-is.
/// - A disc root is returned as-is.
/// - A `BDMV` folder resolves to its parent.
/// - Otherwise sub-folders are searched (up to two levels deep) and every
///   disc root found is returned, sorted by path. Empty if none.
pub fn find_discs(path: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![path.to_path_buf()];
    }
    if is_disc_root(path) {
        return vec![path.to_path_buf()];
    }
    if path
        .file_name()
        .is_some_and(|n| n == "BDMV" || n.eq_ignore_ascii_case("VIDEO_TS"))
    {
        if let Some(parent) = path.parent().filter(|p| is_disc_root(p)) {
            return vec![parent.to_path_buf()];
        }
    }

    let mut found = Vec::new();
    search(path, MAX_DEPTH, &mut found);
    found.sort();
    found
}

/// `true` if `dir` directly contains `BDMV/index.bdmv` (or its backup), or
/// a DVD's `VIDEO_TS/VIDEO_TS.IFO`.
pub fn is_disc_root(dir: &Path) -> bool {
    let bdmv = dir.join("BDMV");
    bdmv.join("index.bdmv").is_file()
        || bdmv.join("BACKUP").join("index.bdmv").is_file()
        || is_dvd_root(dir)
}

/// `true` if `dir` directly contains a DVD-Video `VIDEO_TS` folder.
pub fn is_dvd_root(dir: &Path) -> bool {
    [("VIDEO_TS", "VIDEO_TS.IFO"), ("video_ts", "video_ts.ifo")]
        .iter()
        .any(|(folder, ifo)| dir.join(folder).join(ifo).is_file())
}

fn search(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue; // skip files and symlinks (avoids loops)
        }
        let child = entry.path();
        if is_disc_root(&child) {
            found.push(child);
        } else {
            search(&child, depth - 1, found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_disc(root: &Path) {
        fs::create_dir_all(root.join("BDMV")).unwrap();
        fs::write(root.join("BDMV/index.bdmv"), b"INDX0200").unwrap();
    }

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bloom-locate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn disc_root_and_bdmv_folder() {
        let t = tempdir("root");
        make_disc(&t);
        assert_eq!(find_discs(&t), vec![t.clone()]);
        assert_eq!(find_discs(&t.join("BDMV")), vec![t.clone()]);
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn nested_box_set() {
        let t = tempdir("boxset");
        make_disc(&t.join("DISC_2"));
        make_disc(&t.join("DISC_1"));
        make_disc(&t.join("Extras/DISC_3"));
        fs::create_dir_all(t.join("Too/Deep/DISC_4/BDMV")).unwrap();
        fs::write(t.join("Too/Deep/DISC_4/BDMV/index.bdmv"), b"").unwrap();

        assert_eq!(
            find_discs(&t),
            vec![t.join("DISC_1"), t.join("DISC_2"), t.join("Extras/DISC_3")]
        );
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn dvd_folders() {
        let t = tempdir("dvd");
        fs::create_dir_all(t.join("FILM/VIDEO_TS")).unwrap();
        fs::write(t.join("FILM/VIDEO_TS/VIDEO_TS.IFO"), b"").unwrap();
        assert_eq!(find_discs(&t), vec![t.join("FILM")]);
        assert_eq!(find_discs(&t.join("FILM/VIDEO_TS")), vec![t.join("FILM")]);
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn empty_folder_and_file() {
        let t = tempdir("empty");
        assert!(find_discs(&t).is_empty());
        let iso = t.join("movie.iso");
        fs::write(&iso, b"").unwrap();
        assert_eq!(find_discs(&iso), vec![iso.clone()]);
        fs::remove_dir_all(&t).unwrap();
    }
}
