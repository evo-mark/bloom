//! Assets compiled into the binary (icons), served to gpui by path.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

const FILES: &[(&str, &[u8])] = &[
    (
        "icons/audio.svg",
        include_bytes!("../../assets/icons/audio.svg"),
    ),
    (
        "icons/disc.svg",
        include_bytes!("../../assets/icons/disc.svg"),
    ),
    (
        "icons/file.svg",
        include_bytes!("../../assets/icons/file.svg"),
    ),
    (
        "icons/folder.svg",
        include_bytes!("../../assets/icons/folder.svg"),
    ),
    (
        "icons/maximize.svg",
        include_bytes!("../../assets/icons/maximize.svg"),
    ),
    (
        "icons/minimize.svg",
        include_bytes!("../../assets/icons/minimize.svg"),
    ),
    (
        "icons/pause.svg",
        include_bytes!("../../assets/icons/pause.svg"),
    ),
    (
        "icons/forward-10.svg",
        include_bytes!("../../assets/icons/forward-10.svg"),
    ),
    (
        "icons/rewind-10.svg",
        include_bytes!("../../assets/icons/rewind-10.svg"),
    ),
    (
        "icons/pip.svg",
        include_bytes!("../../assets/icons/pip.svg"),
    ),
    (
        "icons/play.svg",
        include_bytes!("../../assets/icons/play.svg"),
    ),
    (
        "icons/skip-back.svg",
        include_bytes!("../../assets/icons/skip-back.svg"),
    ),
    (
        "icons/skip-forward.svg",
        include_bytes!("../../assets/icons/skip-forward.svg"),
    ),
    (
        "icons/stop.svg",
        include_bytes!("../../assets/icons/stop.svg"),
    ),
    (
        "icons/stream.svg",
        include_bytes!("../../assets/icons/stream.svg"),
    ),
    (
        "icons/subtitles.svg",
        include_bytes!("../../assets/icons/subtitles.svg"),
    ),
    (
        "icons/volume-mute.svg",
        include_bytes!("../../assets/icons/volume-mute.svg"),
    ),
    (
        "icons/volume.svg",
        include_bytes!("../../assets/icons/volume.svg"),
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, b)| Cow::Borrowed(*b)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| (*p).into())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_valid_svg() {
        for (path, bytes) in FILES {
            let text = std::str::from_utf8(bytes).unwrap();
            assert!(
                text.starts_with("<svg") && text.trim_end().ends_with("</svg>"),
                "{path}"
            );
        }
        assert!(Assets.load("icons/disc.svg").unwrap().is_some());
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
