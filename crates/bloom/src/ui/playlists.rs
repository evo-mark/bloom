//! The Playlists page (sidebar): music and video playlists on two tabs, as
//! the queues are. A playlist plays like an album: click an item and it
//! plays, with the rest of the playlist after it.
//!
//! Also the pieces for filling them: the "Add to playlist" picker (from a
//! song's, film's, show's or episode's right-click menu), the menu of an
//! item in a playlist, and the dialog that names a playlist.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, Div, ElementId, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    ObjectFit, Pixels, Point, SharedString, Stateful, anchored, deferred, div, prelude::*, px, svg,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, with_menu_key};
use super::image_cache::cached_img;
use super::inertia::{Inertial, ScrollArea};
use super::music::duration;
use super::overlay::{backdrop, card, close_button, text_button};
use super::queue_panel::length;
use super::theme::colors;
use crate::playlists::{PlaylistKind, PlaylistVideo, Playlists};
use crate::queues::SavedSong;
use crate::videos::{Episode, Film, Show};

const PAD: f32 = 24.;
const LIST_ART: f32 = 44.;
const HERO: f32 = 160.;
/// The longest name a playlist can have, in characters.
const MAX_NAME: usize = 120;

/// Songs or videos on their way into a playlist.
#[derive(Debug, Clone)]
pub(super) enum NewItems {
    Songs(Vec<SavedSong>),
    Videos(Vec<PlaylistVideo>),
}

impl NewItems {
    pub fn kind(&self) -> PlaylistKind {
        match self {
            Self::Songs(_) => PlaylistKind::Music,
            Self::Videos(_) => PlaylistKind::Videos,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Songs(s) => s.len(),
            Self::Videos(v) => v.len(),
        }
    }

    fn paths(&self) -> Vec<&Path> {
        match self {
            Self::Songs(s) => s.iter().map(|s| s.path.as_path()).collect(),
            Self::Videos(v) => v.iter().map(|v| v.path.as_path()).collect(),
        }
    }

    /// Put them in playlist `id`: how many went in (those already there
    /// are left out), and its name; `None` if it's gone.
    pub fn add_to(self, lists: &mut Playlists, id: u64) -> Option<(usize, String)> {
        match self {
            Self::Songs(songs) => lists.music_mut(id).map(|p| (p.add(songs), p.name.clone())),
            Self::Videos(videos) => lists
                .videos_mut(id)
                .map(|p| (p.add(videos), p.name.clone())),
        }
    }
}

/// A film, as a playlist item.
pub(super) fn film_item(film: &Film) -> PlaylistVideo {
    PlaylistVideo {
        path: film.path.clone(),
        title: match &film.edition {
            Some(edition) => format!("{} · {edition}", film.title),
            None => film.title.clone(),
        },
        detail: film.year.map(|y| y.to_string()).unwrap_or_default(),
        picture: film.poster.clone(),
        wide: false,
    }
}

/// An episode of `show`'s season `season`, as a playlist item: its still,
/// else the show's poster.
pub(super) fn episode_item(show: &Show, season: u32, episode: &Episode) -> PlaylistVideo {
    let title = episode.title.clone().unwrap_or_else(|| {
        episode
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let code = match (season, episode.number) {
        (0, Some(n)) => Some(t!("videos.special_n", n = n)),
        (s, Some(n)) => Some(t!("videos.episode_code", season = s, n = n)),
        _ => None,
    };
    let detail = match code {
        Some(code) => format!("{} · {code}", show.name),
        None => show.name.clone(),
    };
    PlaylistVideo {
        path: episode.path.clone(),
        title,
        detail,
        wide: episode.still.is_some(),
        picture: episode.still.clone().or_else(|| show.poster.clone()),
    }
}

/// Every episode of `show`, in order (specials last), as playlist items.
pub(super) fn show_items(show: &Show) -> Vec<PlaylistVideo> {
    show.seasons
        .iter()
        .flat_map(|season| {
            season
                .episodes
                .iter()
                .map(move |e| episode_item(show, season.number, e))
        })
        .collect()
}

/// "Add to playlist": the playlists of the items' kind, and "New
/// playlist…".
pub(super) struct Picker {
    /// Its top left corner (window coordinates).
    pub at: Point<Pixels>,
    pub items: NewItems,
}

/// What the name dialog is for.
pub(super) enum Naming {
    /// A new playlist, and what to put in it.
    New {
        kind: PlaylistKind,
        items: Option<NewItems>,
    },
    Rename {
        kind: PlaylistKind,
        id: u64,
    },
}

pub(super) struct NameDialog {
    pub naming: Naming,
    pub input: String,
    pub focus: FocusHandle,
}

impl NameDialog {
    /// Apply a key press. Returns `Some(true)` to save, `Some(false)` if
    /// the key was handled, `None` if it isn't an editing key (Esc
    /// closes).
    pub fn key(
        &mut self,
        ev: &KeyDownEvent,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> Option<bool> {
        let k = &ev.keystroke;
        let m = k.modifiers;
        match k.key.as_str() {
            "enter" => return Some(true),
            "backspace" if m.control => {
                let cut = self
                    .input
                    .trim_end()
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| i + 1);
                self.input.truncate(cut);
            }
            "backspace" => {
                self.input.pop();
            }
            "v" if m.control => {
                // Its first line.
                if let Some(text) = clipboard() {
                    self.push(text.lines().next().unwrap_or_default());
                }
            }
            _ if m.control || m.alt || m.platform => return None,
            _ => match &k.key_char {
                Some(ch) if !ch.chars().any(char::is_control) => self.push(ch),
                _ => return None,
            },
        }
        Some(false)
    }

    fn push(&mut self, text: &str) {
        push_capped(&mut self.input, text);
    }

    /// The name to save, if there is one.
    pub fn name(&self) -> Option<String> {
        trimmed(&self.input)
    }
}

/// Add `text` to `input`, up to [`MAX_NAME`] characters in all.
fn push_capped(input: &mut String, text: &str) {
    let room = MAX_NAME.saturating_sub(input.chars().count());
    input.extend(text.chars().take(room));
}

fn trimmed(input: &str) -> Option<String> {
    let name = input.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The right-click menu of an item in the playlist open.
pub(super) struct ItemMenu {
    pub at: Point<Pixels>,
    pub index: usize,
}

/// Everything the page shows.
pub(super) struct PageModel<'a> {
    pub tab: PlaylistKind,
    pub lists: &'a Playlists,
    /// The playlist open (of `tab`'s kind), if one is.
    pub open: Option<u64>,
    /// The song or film playing.
    pub playing: Option<&'a Path>,
    /// The item whose menu is open.
    pub menu_for: Option<usize>,
    /// "Delete" was pressed: asking to be sure.
    pub confirm_delete: bool,
    /// Frames from played files with no picture of their own.
    pub frames: &'a HashMap<PathBuf, PathBuf>,
}

/// One item as the page shows it.
struct Row {
    path: PathBuf,
    title: String,
    detail: String,
    picture: Option<PathBuf>,
    wide: bool,
    /// Songs only.
    duration_ms: u64,
}

impl Row {
    fn song(s: &SavedSong) -> Self {
        Self {
            path: s.path.clone(),
            title: s.title.clone(),
            detail: t!("playlists.song_detail", artist = s.artist, album = s.album).into_owned(),
            picture: s.cover.clone(),
            wide: false,
            duration_ms: s.duration_ms,
        }
    }

    /// `v`, with `frame` for its picture if it has none.
    fn video(v: &PlaylistVideo, frame: Option<&PathBuf>) -> Self {
        let (picture, wide) = match (&v.picture, frame) {
            (Some(p), _) => (Some(p.clone()), v.wide),
            (None, Some(f)) => (Some(f.clone()), true),
            (None, None) => (None, false),
        };
        Self {
            path: v.path.clone(),
            title: v.title.clone(),
            detail: v.detail.clone(),
            picture,
            wide,
            duration_ms: 0,
        }
    }
}

/// A playlist as the page shows it.
struct Summary {
    id: u64,
    name: String,
    count: usize,
    /// Songs' lengths, added up.
    length_ms: u64,
    /// The first picture among its items, and whether it's wide.
    picture: (Option<PathBuf>, bool),
    /// Its items, only for the playlist open (it's redrawn often while a
    /// song plays: no copying every item of every playlist each time).
    rows: Vec<Row>,
}

impl Summary {
    fn all(
        lists: &Playlists,
        kind: PlaylistKind,
        frames: &HashMap<PathBuf, PathBuf>,
        open: Option<u64>,
    ) -> Vec<Self> {
        match kind {
            PlaylistKind::Music => lists
                .music
                .iter()
                .map(|p| Self {
                    id: p.id,
                    name: p.name.clone(),
                    count: p.items.len(),
                    length_ms: p.items.iter().map(|s| s.duration_ms).sum(),
                    picture: (p.items.iter().find_map(|s| s.cover.clone()), false),
                    rows: if open == Some(p.id) {
                        p.items.iter().map(Row::song).collect()
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
            PlaylistKind::Videos => lists
                .videos
                .iter()
                .map(|p| Self {
                    id: p.id,
                    name: p.name.clone(),
                    count: p.items.len(),
                    length_ms: 0,
                    picture: p
                        .items
                        .iter()
                        .find_map(|v| match (&v.picture, frames.get(&v.path)) {
                            (Some(pic), _) => Some((Some(pic.clone()), v.wide)),
                            (None, Some(frame)) => Some((Some(frame.clone()), true)),
                            (None, None) => None,
                        })
                        .unwrap_or((None, false)),
                    rows: if open == Some(p.id) {
                        p.items
                            .iter()
                            .map(|v| Row::video(v, frames.get(&v.path)))
                            .collect()
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
        }
    }

    /// "12 songs · 48 min", "3 videos".
    fn detail(&self, kind: PlaylistKind) -> String {
        let n = self.count;
        let count = match (kind, n) {
            (PlaylistKind::Music, 1) => t!("playlists.songs.one", count = n),
            (PlaylistKind::Music, _) => t!("playlists.songs.other", count = n),
            (PlaylistKind::Videos, 1) => t!("playlists.videos.one", count = n),
            (PlaylistKind::Videos, _) => t!("playlists.videos.other", count = n),
        };
        if self.length_ms > 0 {
            format!("{count} · {}", length(self.length_ms))
        } else {
            count.into_owned()
        }
    }

    /// The first item's picture stands for the playlist.
    fn picture(&self) -> (Option<PathBuf>, bool) {
        self.picture.clone()
    }
}

fn stand_in(kind: PlaylistKind) -> &'static str {
    match kind {
        PlaylistKind::Music => "icons/music.svg",
        PlaylistKind::Videos => "icons/film.svg",
    }
}

/// A picture `size` square (a wide still is cropped to fit), else
/// `stand_in`.
fn picture(path: Option<PathBuf>, size: f32, stand_in: &'static str) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_md()
        .overflow_hidden()
        .bg(colors().surface)
        .border_1()
        .border_color(colors().border)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match path {
            Some(path) => d.child(cached_img(path).size_full().object_fit(ObjectFit::Cover)),
            None => d.child(
                svg()
                    .path(stand_in)
                    .size(px(size * 0.4))
                    .text_color(colors().muted),
            ),
        })
}

/// A video's picture in a row: wide for a still, tall for a poster.
fn video_picture(path: Option<PathBuf>, wide: bool) -> Div {
    let (w, h) = if wide {
        (LIST_ART * 16. / 9., LIST_ART)
    } else {
        (LIST_ART / 1.5, LIST_ART)
    };
    div()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .rounded_sm()
        .overflow_hidden()
        .bg(colors().surface)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match path {
            Some(path) => d.child(cached_img(path).size_full().object_fit(ObjectFit::Cover)),
            None => d.child(
                svg()
                    .path("icons/film.svg")
                    .size(px(16.))
                    .text_color(colors().muted),
            ),
        })
}

pub(super) fn page(model: PageModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let mut lists = Summary::all(model.lists, model.tab, model.frames, model.open);
    let open = model
        .open
        .and_then(|id| lists.iter().position(|p| p.id == id));
    let body = match open {
        Some(i) => playlist_page(lists.swap_remove(i), &model, cx),
        None => list_page(lists, model.tab, cx),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(colors().background)
        .child(body)
        .into_any_element()
}

/// Every playlist of `kind`, one a row.
fn list_page(lists: Vec<Summary>, kind: PlaylistKind, cx: &mut Context<PlayerView>) -> AnyElement {
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px(px(PAD))
        .pt_4()
        .pb_3()
        .child(tabs(kind, cx))
        .child(div().flex_1())
        .child(
            text_button("playlists-new", t!("playlists.new"))
                .py_1()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_new_playlist(kind, None, window, cx)
                })),
        );
    let body = if lists.is_empty() {
        empty(
            match kind {
                PlaylistKind::Music => t!("playlists.none_music"),
                PlaylistKind::Videos => t!("playlists.none_videos"),
            },
            Some(kind),
            cx,
        )
    } else {
        let rows = lists
            .into_iter()
            .map(|list| {
                let (art, _) = list.picture();
                let id = list.id;
                row_shell(ElementId::NamedInteger("playlist".into(), id))
                    .child(picture(art, LIST_ART, stand_in(kind)))
                    .child(two_lines(list.name.clone(), list.detail(kind)))
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(px(16.))
                            .text_color(colors().muted),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| view.open_playlist(id, cx)))
            })
            .collect::<Vec<_>>();
        div()
            .id("playlists-list")
            .size_full()
            .overflow_y_scroll()
            .px(px(PAD))
            .pb_6()
            .flex()
            .flex_col()
            .children(rows)
            .inertial(ScrollArea::Playlists, cx)
            .into_any_element()
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(div().flex_1().min_h(px(0.)).child(body))
        .into_any_element()
}

/// Music / Videos, as the Recent page's tabs.
fn tabs(current: PlaylistKind, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let option = |kind: PlaylistKind| {
        let on = kind == current;
        div()
            .id(match kind {
                PlaylistKind::Music => "playlists-tab-music",
                PlaylistKind::Videos => "playlists-tab-videos",
            })
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(colors().highlight_tint).text_color(colors().highlight)
                } else {
                    d.text_color(colors().muted)
                        .hover(|s| s.bg(colors().hover).text_color(colors().text))
                }
            })
            .child(match kind {
                PlaylistKind::Music => t!("playlists.music"),
                PlaylistKind::Videos => t!("playlists.videos"),
            })
            .on_click(cx.listener(move |view, _, _, cx| view.set_playlists_tab(kind, cx)))
    };
    div()
        .flex()
        .gap_1()
        .p_0p5()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .child(option(PlaylistKind::Music))
        .child(option(PlaylistKind::Videos))
}

/// A message in the middle, and a "New playlist" button for `new`.
fn empty(
    message: std::borrow::Cow<'static, str>,
    new: Option<PlaylistKind>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_4()
        .p_6()
        .child(
            svg()
                .path("icons/playlist.svg")
                .size(px(48.))
                .text_color(colors().muted),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_color(colors().muted)
                .child(message),
        )
        .children(new.map(|kind| {
            text_button("playlists-empty-new", t!("playlists.new")).on_click(cx.listener(
                move |view, _, window, cx| view.open_new_playlist(kind, None, window, cx),
            ))
        }))
        .into_any_element()
}

/// A clickable row.
fn row_shell(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
}

fn two_lines(title: String, detail: String) -> Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(div().text_sm().truncate().child(title))
        .child(
            div()
                .text_xs()
                .truncate()
                .text_color(colors().muted)
                .child(detail),
        )
}

/// A playlist: its picture, name and buttons, then its items.
fn playlist_page(list: Summary, model: &PageModel, cx: &mut Context<PlayerView>) -> AnyElement {
    let kind = model.tab;
    let id = list.id;
    let (art, _) = list.picture();
    let has_items = !list.rows.is_empty();
    let play = div()
        .id("playlist-play")
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .h(px(32.))
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .child(
            svg()
                .path("icons/play.svg")
                .size(px(14.))
                .text_color(colors().on_accent),
        )
        .child(t!("playlists.play"))
        .map(|d| {
            if has_items {
                d.cursor_pointer()
                    .hover(|s| s.bg(colors().accent_hover))
                    .on_click(cx.listener(move |view, _, _, cx| view.play_playlist(id, 0, cx)))
            } else {
                d.opacity(0.5)
            }
        });
    let actions = if model.confirm_delete {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("playlists.delete_sure")),
            )
            .child(
                text_button("playlist-delete-cancel", t!("playlists.cancel"))
                    .py_1()
                    .on_click(cx.listener(|view, _, _, cx| view.ask_delete_playlist(false, cx))),
            )
            .child(
                div()
                    .id("playlist-delete-confirm")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(colors().danger)
                    .text_color(colors().on_danger)
                    .hover(|s| s.bg(colors().danger_hover))
                    .child(t!("playlists.delete"))
                    .on_click(cx.listener(move |view, _, _, cx| view.delete_playlist(id, cx))),
            )
    } else {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(play)
            .child(
                text_button("playlist-rename", t!("playlists.rename"))
                    .py_1()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_rename_playlist(kind, id, window, cx)
                    })),
            )
            .child(
                text_button("playlist-delete", t!("playlists.delete"))
                    .py_1()
                    .on_click(cx.listener(|view, _, _, cx| view.ask_delete_playlist(true, cx))),
            )
    };
    let header = div()
        .flex_none()
        .flex()
        .items_end()
        .gap_6()
        .child(picture(art, HERO, stand_in(kind)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("playlists.playlist").to_uppercase()),
                )
                .child(div().text_3xl().line_clamp(2).child(list.name.clone()))
                .child(div().text_color(colors().muted).child(list.detail(kind)))
                .child(div().pt_3().child(actions)),
        );

    let items: Vec<AnyElement> = if has_items {
        list.rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| item_row(i, row, kind, model, id, cx))
            .collect()
    } else {
        vec![
            div()
                .py_6()
                .text_color(colors().muted)
                .child(match kind {
                    PlaylistKind::Music => t!("playlists.empty_music"),
                    PlaylistKind::Videos => t!("playlists.empty_videos"),
                })
                .into_any_element(),
        ]
    };

    div()
        .id("playlist-page")
        .size_full()
        .overflow_y_scroll()
        .px(px(PAD))
        .pt_6()
        .pb_12()
        .flex()
        .flex_col()
        .gap_6()
        .child(header)
        .child(div().flex().flex_col().children(items))
        .inertial(ScrollArea::Playlist, cx)
        .into_any_element()
}

fn item_row(
    i: usize,
    row: Row,
    kind: PlaylistKind,
    model: &PageModel,
    id: u64,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let on = model.playing == Some(row.path.as_path());
    let menu_open = model.menu_for == Some(i);
    let art = match kind {
        PlaylistKind::Music => picture(row.picture, LIST_ART, "icons/music.svg"),
        PlaylistKind::Videos => video_picture(row.picture, row.wide),
    };
    row_shell(ElementId::NamedInteger("playlist-item".into(), i as u64))
        .list_item(row.title.clone())
        .when(menu_open, |d| d.bg(colors().hover))
        .when(on, |d| d.text_color(colors().highlight))
        .child(
            div()
                .flex_none()
                .w(px(24.))
                .text_right()
                .text_sm()
                .text_color(if on {
                    colors().highlight
                } else {
                    colors().muted
                })
                .child((i + 1).to_string()),
        )
        .child(art)
        .child(two_lines(row.title, row.detail))
        .when(row.duration_ms > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(duration(row.duration_ms)),
            )
        })
        .on_click(cx.listener(move |view, _, _, cx| view.play_playlist(id, i, cx)))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.open_playlist_item_menu(i, ev.position, cx);
            }),
        )
        .map(|d| {
            let player = cx.entity().downgrade();
            with_menu_key(d, move |at, _, cx| {
                let _ = player.update(cx, |view, cx| view.open_playlist_item_menu(i, at, cx));
            })
        })
        .into_any_element()
}

/// A menu item with a dynamic id.
fn menu_item(
    id: ElementId,
    label: SharedString,
    detail: SharedString,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .menu_item(label.clone())
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .map(|d| {
            if enabled {
                d.cursor_pointer()
                    .text_color(colors().text)
                    .hover(|s| s.bg(colors().hover))
            } else {
                d.text_color(colors().disabled)
            }
        })
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(colors().muted)
                .child(detail),
        )
}

fn separator() -> Div {
    div().my_1().h(px(1.)).bg(colors().border)
}

/// "Add to playlist": the playlists of the items' kind (those already
/// holding them all greyed out, ticked), then "New playlist…".
pub(super) fn picker(
    picker: &Picker,
    lists: &Playlists,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let kind = picker.items.kind();
    let paths = picker.items.paths();
    let entries: Vec<(u64, String, usize, bool)> = match kind {
        PlaylistKind::Music => lists
            .music
            .iter()
            .map(|p| {
                let all_in = paths.iter().all(|&x| p.items.iter().any(|i| i.path == x));
                (p.id, p.name.clone(), p.items.len(), all_in)
            })
            .collect(),
        PlaylistKind::Videos => lists
            .videos
            .iter()
            .map(|p| {
                let all_in = paths.iter().all(|&x| p.items.iter().any(|i| i.path == x));
                (p.id, p.name.clone(), p.items.len(), all_in)
            })
            .collect(),
    };
    let has_lists = !entries.is_empty();
    let rows = entries
        .into_iter()
        .map(|(id, name, count, all_in)| {
            let detail: SharedString = if all_in {
                "✓".into()
            } else {
                count.to_string().into()
            };
            menu_item(
                ElementId::NamedInteger("picker-playlist".into(), id),
                name.into(),
                detail,
                !all_in,
            )
            .when(!all_in, |d| {
                d.on_click(cx.listener(move |view, _, _, cx| view.add_to_playlist(id, cx)))
            })
        })
        .collect::<Vec<_>>();
    let items = picker.items.clone();
    deferred(
        anchored().position(picker.at).snap_to_window().child(
            card("playlist-picker")
                .menu(t!("a11y.menu"))
                .w(px(260.))
                .flex_col()
                .p_1()
                .child(
                    div()
                        .px_2()
                        .pt_1()
                        .pb_1p5()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("playlists.add_to").to_uppercase()),
                )
                .child(
                    div()
                        .id("playlist-picker-lists")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(rows)
                        .inertial(ScrollArea::PlaylistPicker, cx),
                )
                .when(has_lists, |d| d.child(separator()))
                .child(
                    menu_item(
                        "picker-new".into(),
                        t!("playlists.new_ellipsis").into(),
                        SharedString::default(),
                        true,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let items = items.clone();
                        view.close_playlist_picker(cx);
                        view.open_new_playlist(items.kind(), Some(items), window, cx);
                    })),
                ),
        ),
    )
    .with_priority(1)
}

/// The menu of item `menu.index` (of `count`) in the playlist open.
pub(super) fn item_menu(
    menu: &ItemMenu,
    count: usize,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let i = menu.index;
    let at = menu.at;
    type Action = fn(&mut PlayerView, usize, Point<Pixels>, &mut Context<PlayerView>);
    let entries: [Option<(&'static str, SharedString, bool, Action)>; 6] = [
        Some((
            "pim-play",
            t!("playlists.play_from_here").into(),
            true,
            |v, i, _, cx| v.play_open_playlist(i, cx),
        )),
        None,
        Some((
            "pim-up",
            t!("playlists.move_up").into(),
            i > 0,
            |v, i, _, cx| v.shift_playlist_item(i, -1, cx),
        )),
        Some((
            "pim-down",
            t!("playlists.move_down").into(),
            i + 1 < count,
            |v, i, _, cx| v.shift_playlist_item(i, 1, cx),
        )),
        Some((
            "pim-add",
            t!("playlists.add_to_ellipsis").into(),
            true,
            |v, i, at, cx| v.open_picker_for_playlist_item(i, at, cx),
        )),
        Some((
            "pim-remove",
            t!("playlists.remove").into(),
            true,
            |v, i, _, cx| v.remove_playlist_item(i, cx),
        )),
    ];
    let items = entries.into_iter().map(|entry| match entry {
        None => separator().into_any_element(),
        Some((id, label, enabled, action)) => {
            menu_item(id.into(), label, SharedString::default(), enabled)
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |view, _, _, cx| {
                        // Close first: actions are ignored while a popover
                        // is open.
                        view.close_playlist_item_menu(cx);
                        action(view, i, at, cx);
                    }))
                })
                .into_any_element()
        }
    });
    deferred(
        anchored().position(at).snap_to_window().child(
            card("playlist-item-menu")
                .menu(t!("a11y.menu"))
                .w(px(240.))
                .flex_col()
                .p_1()
                .children(items),
        ),
    )
    .with_priority(1)
}

/// The dialog naming a new playlist, or renaming one.
pub(super) fn name_dialog(state: &NameDialog, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let (title, save) = match state.naming {
        Naming::New { .. } => (t!("playlists.new_title"), t!("playlists.create")),
        Naming::Rename { .. } => (t!("playlists.rename_title"), t!("playlists.save")),
    };
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let to_focus = state.focus.clone();
    let field = div()
        .id("playlist-name-field")
        .key_context("TextInput")
        .field_stop(&state.focus, title.clone())
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(colors().highlight)
        .cursor_text()
        .on_click(move |_, window, cx| window.focus(&to_focus, cx))
        .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _, cx| view.playlist_name_key(ev, cx)))
        .map(|d| {
            if state.input.is_empty() {
                d.child(caret()).child(
                    div()
                        .truncate()
                        .text_color(colors().muted)
                        .child(t!("playlists.name_hint")),
                )
            } else {
                d.child(div().min_w(px(0.)).truncate().child(state.input.clone()))
                    .child(caret().ml(px(1.)))
            }
        });
    let can_save = state.name().is_some();
    let save = div()
        .id("playlist-name-save")
        .px_4()
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .child(save)
        .map(|d| {
            if can_save {
                d.cursor_pointer()
                    .hover(|s| s.bg(colors().accent_hover))
                    .on_click(cx.listener(|view, _, _, cx| view.submit_playlist_name(cx)))
            } else {
                d.opacity(0.5)
            }
        });
    let cancel = div()
        .id("playlist-name-cancel")
        .px_4()
        .h(px(32.))
        .flex()
        .items_center()
        .rounded_md()
        .cursor_pointer()
        .bg(colors().control)
        .hover(|s| s.bg(colors().hover))
        .child(t!("playlists.cancel"))
        .on_click(cx.listener(|view, _, _, cx| view.close_playlist_name(cx)));

    backdrop(
        "playlist-name-backdrop",
        true,
        |view, cx| view.close_playlist_name(cx),
        cx,
    )
    .flex()
    .items_center()
    .justify_center()
    .child(
        card("playlist-name-card")
            .dialog(title.clone())
            .w(px(420.))
            .max_w(gpui::relative(0.95))
            .flex_col()
            .gap_4()
            .p_6()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_lg().child(title))
                    .child(
                        close_button("playlist-name-close")
                            .on_click(cx.listener(|view, _, _, cx| view.close_playlist_name(cx))),
                    ),
            )
            .child(field)
            .child(div().flex().justify_end().gap_2().child(cancel).child(save)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_capped() {
        let mut input = String::from("  ");
        assert_eq!(trimmed(&input), None);
        push_capped(&mut input, &"é".repeat(MAX_NAME * 2));
        assert_eq!(input.chars().count(), MAX_NAME);
        assert_eq!(trimmed(&input).unwrap().chars().count(), MAX_NAME - 2);
    }
}
