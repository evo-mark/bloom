//! Settings → Library.

use super::*;

/// Settings → Library: the video and music folders, and what's shown of them.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        audio_types,
        video_types,
        open_select,
        ..
    } = model;
    d.child(section_heading(t!("settings.library_videos")))
        .child(folder_list(
            FolderList {
                id: "video-folders",
                add_id: "video-folder-add",
                remove_id: "video-folder-remove",
                title: t!("settings.video_folders"),
                info: t!("settings.video_folders_info"),
                add: t!("settings.video_folders_add"),
                none: t!("settings.video_folders_none"),
            },
            &config.video.folders,
            |view, cx| view.choose_video_folders(cx),
            |view, i, cx| view.remove_video_folder(i, cx),
            cx,
        ))
        .when(!config.video.added.is_empty(), |d| {
            d.child(path_list(
                "video-added",
                added_strings(),
                &config.video.added,
                |view, i, cx| view.remove_added(Media::Video, i, cx),
                cx,
            ))
        })
        .when(!config.video.hidden_files.is_empty(), |d| {
            d.child(path_list(
                "video-hidden",
                hidden_strings(),
                &config.video.hidden_files,
                |view, i, cx| view.unhide_file(Media::Video, i, cx),
                cx,
            ))
        })
        .when(!config.video.roots().is_empty(), |d| {
            d.child(setting_row(
                "video-types",
                t!("settings.video_types"),
                t!("settings.video_types_info"),
                type_select(
                    VIDEO_TYPES,
                    &config.video.hidden_extensions,
                    video_types,
                    t!("settings.video_types_none_found"),
                    |view, ext, cx| view.toggle_video_extension(ext, cx),
                    open_select == Some(VIDEO_TYPES),
                    cx,
                ),
            ))
            .child(setting_row(
                "download-video-info",
                t!("settings.download_video_info"),
                t!("settings.download_video_info_info"),
                switch(
                    "download-video-info-switch",
                    config.video.download_info,
                    |view, on, cx| view.set_download_video_info(on, cx),
                    cx,
                ),
            ))
        })
        .child(section_heading(t!("settings.library_audio")))
        .child(folder_list(
            FolderList {
                id: "audio-folders",
                add_id: "audio-folder-add",
                remove_id: "audio-folder-remove",
                title: t!("settings.audio_folders"),
                info: t!("settings.audio_folders_info"),
                add: t!("settings.audio_folders_add"),
                none: t!("settings.audio_folders_none"),
            },
            &config.audio.folders,
            |view, cx| view.choose_audio_folders(cx),
            |view, i, cx| view.remove_audio_folder(i, cx),
            cx,
        ))
        .when(!config.audio.added.is_empty(), |d| {
            d.child(path_list(
                "audio-added",
                added_strings(),
                &config.audio.added,
                |view, i, cx| view.remove_added(Media::Audio, i, cx),
                cx,
            ))
        })
        .when(!config.audio.hidden_files.is_empty(), |d| {
            d.child(path_list(
                "audio-hidden",
                hidden_strings(),
                &config.audio.hidden_files,
                |view, i, cx| view.unhide_file(Media::Audio, i, cx),
                cx,
            ))
        })
        .when(!config.audio.roots().is_empty(), |d| {
            d.child(setting_row(
                "audio-types",
                t!("settings.audio_types"),
                t!("settings.audio_types_info"),
                type_select(
                    AUDIO_TYPES,
                    &config.audio.hidden_extensions,
                    audio_types,
                    t!("settings.audio_types_none_found"),
                    |view, ext, cx| view.toggle_audio_extension(ext, cx),
                    open_select == Some(AUDIO_TYPES),
                    cx,
                ),
            ))
        })
        .child(setting_row(
            "ignore-duplicates",
            t!("settings.ignore_duplicates"),
            t!("settings.ignore_duplicates_info"),
            switch(
                "ignore-duplicates-switch",
                config.audio.ignore_duplicates,
                |view, on, cx| view.set_ignore_duplicates(on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "download-art",
            t!("settings.download_art"),
            t!("settings.download_art_info"),
            switch(
                "download-art-switch",
                config.audio.download_art,
                |view, on, cx| view.set_download_art(on, cx),
                cx,
            ),
        ))
}

/// The strings and ids for a list of library folders (Settings → Library
/// → "Video folders" / "Audio folders": the folders so far, and a button to
/// choose more).
struct FolderList {
    id: &'static str,
    add_id: &'static str,
    remove_id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    add: Cow<'static, str>,
    none: Cow<'static, str>,
}

fn folder_list(
    strings: FolderList,
    folders: &[std::path::PathBuf],
    on_add: fn(&mut PlayerView, &mut Context<PlayerView>),
    on_remove: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let add = add_button(strings.add_id, strings.add, on_add, cx);
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(title_with_info(strings.id, strings.title, strings.info))
        .child(add);

    let list = div()
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(colors().border)
        .map(|d| {
            if folders.is_empty() {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(strings.none),
                )
            } else {
                d.children(folders.iter().enumerate().map(|(i, folder)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .when(i > 0, |d| d.border_t_1().border_color(colors().border))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_sm()
                                .child(folder.display().to_string()),
                        )
                        .child(
                            text_button((strings.remove_id, i), t!("common.remove"))
                                .text_sm()
                                .on_click(
                                    cx.listener(move |view, _, _, cx| on_remove(view, i, cx)),
                                ),
                        )
                }))
            }
        });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(header)
        .child(list)
}

fn added_strings() -> PathListStrings {
    PathListStrings {
        title: t!("settings.manually_added"),
        info: t!("settings.manually_added_info"),
        button: t!("common.remove"),
    }
}

fn hidden_strings() -> PathListStrings {
    PathListStrings {
        title: t!("settings.hidden_files"),
        info: t!("settings.hidden_files_info"),
        button: t!("settings.hidden_files_show"),
    }
}

/// What a [`path_list`] is called, and its rows' button.
struct PathListStrings {
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    button: Cow<'static, str>,
}

/// Settings → Library → "Manually added" (files and folders dropped on the
/// window with "Add to library", each with Remove) or "Hidden" (hidden
/// from the library, each with Show).
fn path_list(
    id: &'static str,
    strings: PathListStrings,
    items: &[std::path::PathBuf],
    on_remove: fn(&mut PlayerView, usize, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let rows = items.iter().enumerate().map(|(i, path)| {
        let icon = if path.is_dir() {
            "icons/folder.svg"
        } else {
            "icons/file.svg"
        };
        let missing = !path.exists();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .when(i > 0, |d| d.border_t_1().border_color(colors().border))
            .child(
                svg()
                    .flex_none()
                    .path(icon)
                    .size(px(14.))
                    .text_color(colors().muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_sm()
                    .when(missing, |d| d.text_color(colors().muted))
                    .child(path.display().to_string()),
            )
            .when(missing, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("settings.added_missing")),
                )
            })
            .child(
                text_button((id, i), strings.button.clone())
                    .text_sm()
                    .on_click(cx.listener(move |view, _, _, cx| on_remove(view, i, cx))),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(title_with_info(
            id,
            strings.title.clone(),
            strings.info.clone(),
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(colors().border)
                .children(rows),
        )
}

/// Settings → Library → "Show video types" / "Show audio types": the
/// types `found` in the folders (`None` while looking), each with a tick;
/// unticked (`hidden`) ones are left out.
fn type_select(
    id: &'static str,
    hidden: &[String],
    found: Option<&BTreeMap<String, usize>>,
    none_found: Cow<'static, str>,
    on_toggle: fn(&mut PlayerView, &str, &mut Context<PlayerView>),
    open: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let Some(found) = found else {
        return div()
            .text_color(colors().muted)
            .child(t!("settings.audio_types_looking"))
            .into_any_element();
    };
    let mut counts = found.clone();
    // Unticked types stay listed (to tick again) even if none are found now.
    for ext in hidden {
        counts.entry(ext.clone()).or_insert(0);
    }
    if counts.is_empty() {
        return div()
            .text_color(colors().muted)
            .child(none_found)
            .into_any_element();
    }
    let options: Vec<(SharedString, String, bool)> = counts
        .into_iter()
        .map(|(ext, n)| {
            let label = t!(
                "settings.audio_type",
                ext = ext.to_ascii_uppercase(),
                count = n
            );
            let shown = !hidden.contains(&ext);
            (label.into(), ext, shown)
        })
        .collect();
    let label: SharedString = if options.iter().all(|(_, _, on)| *on) {
        t!("settings.audio_types_all").into()
    } else if options.iter().all(|(_, _, on)| !*on) {
        t!("settings.audio_types_nothing").into()
    } else {
        options
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(_, ext, _)| ext.to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(", ")
            .into()
    };
    multi_select(id, AUDIO_TYPES_W, label, &options, open, on_toggle, cx)
}

/// Wide enough for a few file types ("FLAC, WAV, MP3").
const AUDIO_TYPES_W: f32 = 200.;
