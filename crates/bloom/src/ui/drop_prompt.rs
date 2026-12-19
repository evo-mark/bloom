//! Files and folders dropped on the window: what they are (a disc image,
//! a Blu-ray folder, a video or audio file, or a folder of them), then a
//! prompt to play them now or add them to the queue, and to add them to
//! the library if they aren't in it already.

use std::path::{Path, PathBuf};

use gpui::{Context, SharedString, div, prelude::*, px, svg};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::Accessible;
use super::overlay::{backdrop, card, text_button};
use super::theme::colors;
use crate::library::Track;

/// What a dropped item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DropKind {
    DiscImage,
    DiscFolder,
    VideoFile,
    AudioFile,
    /// A folder of videos (or discs), or of songs.
    Folder,
}

/// Which library a dropped item would join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Media {
    Video,
    Audio,
}

#[derive(Debug, Clone)]
pub(super) struct DroppedItem {
    pub path: PathBuf,
    pub kind: DropKind,
    pub media: Media,
}

/// What was dropped, sorted out (off the UI thread: folders are looked
/// through and songs' tags read).
#[derive(Debug, Default)]
pub(super) struct Dropped {
    /// What's playable, in the order dropped.
    pub items: Vec<DroppedItem>,
    /// The discs, disc images and video files to play, in order.
    pub videos: Vec<PathBuf>,
    /// The songs to play, in order, with their tags (if readable).
    pub songs: Vec<(PathBuf, Option<Track>)>,
    /// Dropped things that aren't anything Bloom plays.
    pub ignored: usize,
}

impl Dropped {
    /// Sort out `paths`. Blocks: call it off the UI thread.
    pub(super) fn sort_out(paths: Vec<PathBuf>) -> Self {
        let mut dropped = Self::default();
        for path in paths {
            dropped.add(path);
        }
        dropped
    }

    fn add(&mut self, path: PathBuf) {
        use crate::{audio_files, video_files};
        let lower_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let (kind, media) = if path.is_dir() {
            if bloom_disc::is_disc_root(&path) {
                self.videos.push(path.clone());
                (DropKind::DiscFolder, Media::Video)
            } else {
                // A folder of discs, else of videos, else of songs.
                let discs = bloom_disc::find_discs(&path);
                let videos = if discs.is_empty() {
                    video_files::scan(std::slice::from_ref(&path))
                } else {
                    discs
                };
                if !videos.is_empty() {
                    self.videos.extend(videos);
                    (DropKind::Folder, Media::Video)
                } else {
                    let songs = audio_files::scan(std::slice::from_ref(&path));
                    if songs.is_empty() {
                        self.ignored += 1;
                        return;
                    }
                    self.add_songs(songs);
                    (DropKind::Folder, Media::Audio)
                }
            }
        } else if lower_ext.as_deref() == Some("iso") {
            self.videos.push(path.clone());
            (DropKind::DiscImage, Media::Video)
        } else if video_files::video_extension(&path).is_some() {
            self.videos.push(path.clone());
            (DropKind::VideoFile, Media::Video)
        } else if audio_files::audio_extension(&path).is_some() {
            self.add_songs(vec![path.clone()]);
            (DropKind::AudioFile, Media::Audio)
        } else {
            self.ignored += 1;
            return;
        };
        self.items.push(DroppedItem { path, kind, media });
    }

    fn add_songs(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let tags = crate::library::read_tags(&path);
            self.songs.push((path, tags));
        }
    }

    /// Videos and songs both: only one kind plays (that of the first
    /// item), the other is left out.
    pub(super) fn first_media(&self) -> Option<Media> {
        self.items.first().map(|i| i.media)
    }
}

/// The prompt, open while it's being answered.
pub(super) struct DropPrompt {
    pub dropped: Dropped,
    /// Which kind plays (see [`Dropped::first_media`]).
    pub media: Media,
    /// The items not yet in their library, which "Add to library" adds.
    pub outside: Vec<DroppedItem>,
    /// "Add to library" is ticked.
    pub add_to_library: bool,
}

/// What the prompt was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DropAnswer {
    Play,
    Queue,
    Cancel,
}

pub(super) fn dialog(prompt: &DropPrompt, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let items: Vec<&DroppedItem> = prompt
        .dropped
        .items
        .iter()
        .filter(|i| i.media == prompt.media)
        .collect();
    let left_out = prompt.dropped.items.len() - items.len() + prompt.dropped.ignored;
    let (title, detail): (SharedString, SharedString) = match items.as_slice() {
        [item] => (
            display_name(&item.path).into(),
            match item.kind {
                DropKind::Folder => match prompt.media {
                    Media::Video => t!("drop.folder_videos", count = prompt.dropped.videos.len()),
                    Media::Audio => t!("drop.folder_songs", count = prompt.dropped.songs.len()),
                },
                kind => kind_label(kind),
            }
            .into(),
        ),
        _ => match prompt.media {
            Media::Video => (
                t!("drop.videos", count = prompt.dropped.videos.len()).into(),
                names(&items).into(),
            ),
            Media::Audio => (
                t!("drop.songs", count = prompt.dropped.songs.len()).into(),
                names(&items).into(),
            ),
        },
    };
    let icon = match items.first().map(|i| i.kind) {
        Some(DropKind::DiscImage | DropKind::DiscFolder) => "icons/disc.svg",
        Some(DropKind::Folder) => "icons/folder.svg",
        _ => match prompt.media {
            Media::Video => "icons/film.svg",
            Media::Audio => "icons/music.svg",
        },
    };

    let answer = |a: DropAnswer| cx.listener(move |view, _, _, cx| view.answer_drop(a, cx));
    let play = div()
        .id("drop-play")
        .px_4()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .hover(|s| s.bg(colors().accent_hover))
        .child(t!("drop.play"))
        .on_click(answer(DropAnswer::Play));
    let buttons = div()
        .flex()
        .justify_end()
        .gap_2()
        .child(
            text_button("drop-cancel", t!("common.cancel"))
                .py_1p5()
                .on_click(answer(DropAnswer::Cancel)),
        )
        .child(
            text_button("drop-queue", t!("drop.queue"))
                .py_1p5()
                .on_click(answer(DropAnswer::Queue)),
        )
        .child(play);

    // "Add to library": only for what isn't in it.
    let library = if prompt.outside.is_empty() {
        div()
            .text_sm()
            .text_color(colors().muted)
            .child(t!("drop.in_library"))
            .into_any_element()
    } else {
        let on = prompt.add_to_library;
        div()
            .id("drop-add-to-library")
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .border_1()
                    .map(|d| {
                        if on {
                            d.bg(colors().accent).border_color(colors().accent)
                        } else {
                            d.bg(colors().field).border_color(colors().border)
                        }
                    })
                    .when(on, |d| {
                        d.child(
                            svg()
                                .path("icons/check.svg")
                                .size(px(12.))
                                .text_color(colors().on_accent),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_sm().child(match prompt.media {
                        Media::Video => t!("drop.add_to_videos"),
                        Media::Audio => t!("drop.add_to_music"),
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors().muted)
                            .child(t!("drop.add_to_library_info")),
                    ),
            )
            .on_click(cx.listener(|view, _, _, cx| view.toggle_drop_library(cx)))
            .into_any_element()
    };

    backdrop(
        "drop-backdrop",
        true,
        |view, cx| view.answer_drop(DropAnswer::Cancel, cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("drop-card")
            .dialog(title.clone())
            .w(px(480.))
            .flex_col()
            .gap_4()
            .p_6()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .size(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(colors().control)
                            .child(
                                svg()
                                    .path(icon)
                                    .size(px(20.))
                                    .text_color(colors().highlight),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().text_lg().truncate().child(title))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(colors().muted)
                                    .truncate()
                                    .child(detail),
                            ),
                    ),
            )
            .when(left_out > 0, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(t!("drop.left_out", count = left_out)),
                )
            })
            .child(library)
            .child(buttons),
    )
}

/// The overlay shown while files are dragged over the window: invisible
/// until then (`drag_over` shows it).
pub(super) fn drop_target() -> impl IntoElement {
    div()
        .id("drop-target")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .text_color(gpui::transparent_black())
        .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
            s.bg(colors().video_scrim)
                .border_2()
                .border_color(colors().highlight)
                .text_color(colors().overlay_text)
        })
        .child(div().text_xl().child(t!("drop.hint")))
}

fn kind_label(kind: DropKind) -> std::borrow::Cow<'static, str> {
    match kind {
        DropKind::DiscImage => t!("drop.kind.disc_image"),
        DropKind::DiscFolder => t!("drop.kind.disc_folder"),
        DropKind::VideoFile => t!("drop.kind.video_file"),
        DropKind::AudioFile => t!("drop.kind.audio_file"),
        DropKind::Folder => t!("drop.kind.folder"),
    }
}

/// The items' names, as a line ("Heat.mkv, Ronin.mkv, …").
fn names(items: &[&DroppedItem]) -> String {
    const SHOWN: usize = 3;
    let mut names: Vec<String> = items
        .iter()
        .take(SHOWN)
        .map(|i| display_name(&i.path))
        .collect();
    if items.len() > SHOWN {
        names.push("…".into());
    }
    names.join(", ")
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_out_what_was_dropped() {
        let dir = std::env::temp_dir().join(format!("bloom-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Album")).unwrap();
        std::fs::create_dir_all(dir.join("Heat (1995)/BDMV")).unwrap();
        std::fs::write(dir.join("Heat (1995)/BDMV/index.bdmv"), b"").unwrap();
        for f in [
            "Film.mkv",
            "Disc.ISO",
            "notes.txt",
            "Album/01.flac",
            "Album/02.flac",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let dropped = Dropped::sort_out(
            ["Film.mkv", "Disc.ISO", "Heat (1995)", "Album", "notes.txt"]
                .iter()
                .map(|f| dir.join(f))
                .collect(),
        );
        let kinds: Vec<(DropKind, Media)> =
            dropped.items.iter().map(|i| (i.kind, i.media)).collect();
        assert_eq!(
            kinds,
            [
                (DropKind::VideoFile, Media::Video),
                (DropKind::DiscImage, Media::Video),
                (DropKind::DiscFolder, Media::Video),
                (DropKind::Folder, Media::Audio),
            ]
        );
        assert_eq!(dropped.videos.len(), 3);
        assert_eq!(dropped.songs.len(), 2, "the album's songs, in order");
        assert!(dropped.songs[0].0.ends_with("01.flac"));
        assert_eq!(dropped.ignored, 1);
        assert_eq!(dropped.first_media(), Some(Media::Video));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
