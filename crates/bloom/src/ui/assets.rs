//! Assets compiled into the binary (icons), served to gpui by path.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

const FILES: &[(&str, &[u8])] = &[
    // The app logo (also the desktop icon).
    ("logo.svg", include_bytes!("../../../../logo.svg")),
    // ListenBrainz's own logo (Settings → Integrations), in its colours.
    (
        "logos/listenbrainz.svg",
        include_bytes!("../../assets/logos/listenbrainz.svg"),
    ),
    (
        "icons/eject.svg",
        include_bytes!("../../assets/icons/eject.svg"),
    ),
    (
        "icons/plug.svg",
        include_bytes!("../../assets/icons/plug.svg"),
    ),
    (
        "icons/eye.svg",
        include_bytes!("../../assets/icons/eye.svg"),
    ),
    (
        "icons/eye-off.svg",
        include_bytes!("../../assets/icons/eye-off.svg"),
    ),
    (
        "icons/chevron-down.svg",
        include_bytes!("../../assets/icons/chevron-down.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../../assets/icons/search.svg"),
    ),
    (
        "icons/chevron-up.svg",
        include_bytes!("../../assets/icons/chevron-up.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/clock.svg",
        include_bytes!("../../assets/icons/clock.svg"),
    ),
    (
        "icons/cog.svg",
        include_bytes!("../../assets/icons/cog.svg"),
    ),
    (
        "icons/info.svg",
        include_bytes!("../../assets/icons/info.svg"),
    ),
    (
        "icons/keyboard.svg",
        include_bytes!("../../assets/icons/keyboard.svg"),
    ),
    (
        "icons/film.svg",
        include_bytes!("../../assets/icons/film.svg"),
    ),
    (
        "icons/gauge.svg",
        include_bytes!("../../assets/icons/gauge.svg"),
    ),
    (
        "icons/globe.svg",
        include_bytes!("../../assets/icons/globe.svg"),
    ),
    (
        "icons/layout.svg",
        include_bytes!("../../assets/icons/layout.svg"),
    ),
    (
        "icons/library.svg",
        include_bytes!("../../assets/icons/library.svg"),
    ),
    (
        "icons/play-circle.svg",
        include_bytes!("../../assets/icons/play-circle.svg"),
    ),
    (
        "icons/record.svg",
        include_bytes!("../../assets/icons/record.svg"),
    ),
    (
        "icons/remote.svg",
        include_bytes!("../../assets/icons/remote.svg"),
    ),
    (
        "icons/shield.svg",
        include_bytes!("../../assets/icons/shield.svg"),
    ),
    (
        "icons/sliders.svg",
        include_bytes!("../../assets/icons/sliders.svg"),
    ),
    (
        "icons/warning.svg",
        include_bytes!("../../assets/icons/warning.svg"),
    ),
    ("icons/x.svg", include_bytes!("../../assets/icons/x.svg")),
    (
        "icons/home.svg",
        include_bytes!("../../assets/icons/home.svg"),
    ),
    (
        "icons/folder-play.svg",
        include_bytes!("../../assets/icons/folder-play.svg"),
    ),
    (
        "icons/folder-music.svg",
        include_bytes!("../../assets/icons/folder-music.svg"),
    ),
    (
        "icons/playlist.svg",
        include_bytes!("../../assets/icons/playlist.svg"),
    ),
    (
        "icons/layout-grid.svg",
        include_bytes!("../../assets/icons/layout-grid.svg"),
    ),
    (
        "icons/list.svg",
        include_bytes!("../../assets/icons/list.svg"),
    ),
    (
        "icons/loader.svg",
        include_bytes!("../../assets/icons/loader.svg"),
    ),
    (
        "icons/user.svg",
        include_bytes!("../../assets/icons/user.svg"),
    ),
    (
        "icons/music.svg",
        include_bytes!("../../assets/icons/music.svg"),
    ),
    (
        "icons/history.svg",
        include_bytes!("../../assets/icons/history.svg"),
    ),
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
        "icons/more.svg",
        include_bytes!("../../assets/icons/more.svg"),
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
        "icons/queue.svg",
        include_bytes!("../../assets/icons/queue.svg"),
    ),
    (
        "icons/settings.svg",
        include_bytes!("../../assets/icons/settings.svg"),
    ),
    (
        "icons/play.svg",
        include_bytes!("../../assets/icons/play.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../../assets/icons/check.svg"),
    ),
    (
        "icons/copy.svg",
        include_bytes!("../../assets/icons/copy.svg"),
    ),
    (
        "icons/shuffle.svg",
        include_bytes!("../../assets/icons/shuffle.svg"),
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
        "icons/star.svg",
        include_bytes!("../../assets/icons/star.svg"),
    ),
    (
        "icons/star-fill.svg",
        include_bytes!("../../assets/icons/star-fill.svg"),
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
