use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("path contains an interior NUL byte: {0}")]
    InvalidPath(PathBuf),
    #[error("libbluray could not open {0}")]
    Open(PathBuf),
    #[error("not a Blu-ray disc or BDMV folder: {0}")]
    NotBluray(PathBuf),
    #[error("libbluray call `{0}` failed")]
    Call(&'static str),
    #[error("fatal playback error reported by libbluray")]
    Fatal,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
