//! The Music tab: the albums, artists and songs in the audio folders, as a grid
//! of covers or a list, sorted as chosen, with the background indexing's
//! progress at the top; and an artist's page, with a section for each of
//! their albums. Opening an artist flies their picture from the grid or
//! list to its place on the page (and back again on the way out).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, ClickEvent, Context, Div, ElementId, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, ScrollEvent, ScrollHandle,
    ScrollStrategy, SharedString, Transformation, UniformListScrollHandle, WeakEntity, canvas, div,
    percentage, point, prelude::*, px, size, svg, uniform_list,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, row_click, with_menu_key};
use super::image_cache::cached_img;
use super::inertia::{Inertia, clamp_offset};
use super::player::SongChoice;
use super::scrollbar::{Bar, Scrollbar};
use super::settings::select_sized;
use super::theme::colors;
use crate::config::{AlbumSort, ArtistSort, MusicConfig, MusicLayout, MusicView, SongSort};
use crate::library::ArtOwner;
use crate::library::{AlbumEntry, ArtistEntry, Snapshot, Status, TrackEntry};
use crate::play_stats::{ArtistPlays, PlayStats};

/// Identifies the sort select's option list.
pub(super) const MUSIC_SORT: &str = "music-sort";
const SORT_W: f32 = 190.;
/// A grid tile's cover, and the space between tiles.
const TILE: f32 = 168.;
const TILE_GAP: f32 = 24.;
/// A grid row: cover, two lines of text, gap.
const GRID_ROW_H: f32 = TILE + 72.;
const LIST_ROW_H: f32 = 60.;
const LIST_ART: f32 = 44.;
/// Space either side of the content.
const PAD: f32 = 24.;
/// The picture on an artist's page, and an album's cover there.
const HERO: f32 = 192.;
/// The play statistics beside an artist's picture.
const STATS_W: f32 = 300.;
const SECTION_COVER: f32 = 160.;
/// How long the picture takes to fly between the list and the page.
const FLIGHT: Duration = Duration::from_millis(420);

/// Where each artist's picture was last drawn, by artist key (window
/// coordinates): where a flight starts or lands.
type ArtBounds = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// Moving between the albums and artists and an artist's page.
#[derive(Default)]
pub(super) struct MusicNav {
    /// The artist whose page is showing (their key) and their picture.
    pub artist: Option<(String, Option<PathBuf>)>,
    flight: Option<Flight>,
    art_bounds: ArtBounds,
    /// Where the page's picture is drawn.
    hero_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Kept so the grid is where it was on the way back.
    list_scroll: UniformListScrollHandle,
    page_scroll: ScrollHandle,
    /// The grid's or list's scrollbar, and the artist page's.
    list_bar: Bar,
    page_bar: Bar,
    /// The album to scroll the page to once it's laid out.
    scroll_to_album: RefCell<Option<String>>,
    /// A touchpad scroll carrying on after the fingers lift (Settings →
    /// Controls → Mouse → "Inertial scrolling").
    inertia: Inertia,
}

/// The artist's picture, flying between the grid or list and their page.
struct Flight {
    key: String,
    picture: Option<PathBuf>,
    /// To the page (else back to the grid or list).
    opening: bool,
    from: Bounds<Pixels>,
    /// `None` until where it lands is known (it's laid out a frame later).
    started: Option<Instant>,
}

impl MusicNav {
    /// Show `key`'s page (at `album`'s section, if given), their picture
    /// flying there from the grid or list if `from_grid` (it's showing).
    pub(super) fn open(
        &mut self,
        key: String,
        picture: Option<PathBuf>,
        album: Option<String>,
        from_grid: bool,
    ) {
        let from = self
            .art_bounds
            .borrow()
            .get(&key)
            .copied()
            .filter(|_| from_grid && !super::motion::reduced());
        self.flight = from.map(|from| Flight {
            key: key.clone(),
            picture: picture.clone(),
            opening: true,
            from,
            started: None,
        });
        self.hero_bounds.set(None);
        self.inertia.stop();
        self.page_scroll = ScrollHandle::new();
        self.page_bar = Bar::default();
        *self.scroll_to_album.borrow_mut() = album;
        self.artist = Some((key, picture));
    }

    /// Back to the grid or list: the picture flies back if `animate` (and
    /// it's on screen).
    pub(super) fn close(&mut self, animate: bool) {
        let Some((key, picture)) = self.artist.take() else {
            return;
        };
        self.inertia.stop();
        self.flight = None;
        if let Some(from) = self
            .hero_bounds
            .get()
            .filter(|_| animate && !super::motion::reduced())
        {
            self.flight = Some(Flight {
                key,
                picture,
                opening: false,
                from,
                started: None,
            });
        }
    }

    /// The flying picture now: where it is and what it shows. `None` once
    /// it has landed.
    pub(super) fn flight_frame(&mut self, now: Instant) -> Option<FlightFrame> {
        let flight = self.flight.as_mut()?;
        let to = if flight.opening {
            self.hero_bounds.get()
        } else {
            self.art_bounds.borrow().get(&flight.key).copied()
        };
        let bounds = match (to, flight.started) {
            // Where it lands isn't laid out yet: wait where it took off.
            (None, _) => {
                flight.started = None;
                flight.from
            }
            // Laid out now: take off.
            (Some(_), None) => {
                flight.started = Some(now);
                flight.from
            }
            (Some(to), Some(at)) => {
                let t = now.saturating_duration_since(at).as_secs_f32() / FLIGHT.as_secs_f32();
                if t >= 1.0 {
                    self.flight = None;
                    return None;
                }
                lerp_bounds(flight.from, to, ease_out(t))
            }
        };
        Some(FlightFrame {
            bounds,
            picture: flight.picture.clone(),
        })
    }

    /// A scroll over the artist's page or the grid or list, for inertial
    /// scrolling. True if it set off a fling.
    pub(super) fn scrolled(&mut self, ev: &ScrollEvent) -> bool {
        self.inertia.scroll(ev, Instant::now())
    }

    /// Stop a fling (a click, or the setting turned off).
    pub(super) fn stop_fling(&mut self) {
        self.inertia.stop();
    }

    /// Move a fling on to `now`, scrolling whichever of the page and the
    /// grid or list is showing. True while it's still going.
    pub(super) fn fling(&mut self, now: Instant) -> bool {
        let Some(by) = self.inertia.step(now) else {
            return false;
        };
        let handle = if self.artist.is_some() {
            self.page_scroll.clone()
        } else {
            self.list_scroll.0.borrow().base_handle.clone()
        };
        let (offset, max) = (handle.offset(), handle.max_offset());
        let to = clamp_offset(offset, by, max);
        handle.set_offset(to);
        // Up against the end: nowhere further to go.
        if to == offset {
            self.inertia.stop();
        }
        self.inertia.flinging()
    }

    /// The artist whose picture is in flight, and whether to the page.
    fn flying(&self) -> Option<(&str, bool)> {
        self.flight.as_ref().map(|f| (f.key.as_str(), f.opening))
    }
}

pub(super) struct FlightFrame {
    pub bounds: Bounds<Pixels>,
    pub picture: Option<PathBuf>,
}

/// Off at once, settling gently (so it answers the click straight away).
fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

fn lerp_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| px(f32::from(a) + (f32::from(b) - f32::from(a)) * t);
    Bounds {
        origin: point(mix(a.origin.x, b.origin.x), mix(a.origin.y, b.origin.y)),
        size: size(
            mix(a.size.width, b.size.width),
            mix(a.size.height, b.size.height),
        ),
    }
}

/// The flying picture, drawn over everything at `frame.bounds`.
pub(super) fn flying_picture(frame: FlightFrame) -> impl IntoElement {
    let side = f32::from(frame.bounds.size.width);
    div()
        .absolute()
        .left(frame.bounds.origin.x)
        .top(frame.bounds.origin.y)
        .child(art(frame.picture.as_deref(), side, true, "icons/user.svg"))
}

/// Records where an element is drawn (fills it, drawing nothing).
fn probe(record: impl Fn(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| record(bounds), |_, _, _, _| {})
        .absolute()
        .size_full()
}

/// What the Music tab shows.
pub(super) struct MusicModel {
    pub config: MusicConfig,
    pub snapshot: Arc<Snapshot>,
    /// The shown items (indexes into the snapshot's albums or artists, or
    /// into `songs`), in order.
    pub order: Arc<[usize]>,
    /// Every song ([`all_songs`]), for the Songs view.
    pub songs: Arc<[SongRef]>,
    /// The song playing, and the one whose menu is open.
    pub playing: Option<PathBuf>,
    pub menu_for: Option<PathBuf>,
    /// The songs selected (Ctrl- and Shift-click).
    pub selected: Selected,
    pub status: Status,
    /// No audio folders chosen yet.
    pub no_folders: bool,
    pub sort_open: bool,
    /// The search field's text, its focus, and whether it has it.
    pub search: SharedString,
    pub search_focus: FocusHandle,
    pub search_focused: bool,
    /// Width available, for the number of grid columns.
    pub width: f32,
}

/// What the Music tab's grid or list needs from [`MusicNav`].
pub(super) struct ItemsNav {
    art_bounds: ArtBounds,
    list_scroll: UniformListScrollHandle,
    list_bar: Bar,
    /// The artist whose picture is flying back here (hidden till it lands).
    landing: Option<String>,
}

impl MusicNav {
    /// Back to the top of the grid or list (its items have changed).
    pub(super) fn scroll_to_top(&self) {
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn items_nav(&self) -> ItemsNav {
        ItemsNav {
            art_bounds: self.art_bounds.clone(),
            list_scroll: self.list_scroll.clone(),
            list_bar: self.list_bar.clone(),
            landing: self
                .flying()
                .filter(|(_, opening)| !opening)
                .map(|(key, _)| key.to_string()),
        }
    }
}

/// How often something's been played, for sorting by: the most plays
/// first, then the latest played; never played last.
fn by_plays(a: Option<ArtistPlays>, b: Option<ArtistPlays>) -> std::cmp::Ordering {
    let plays = |p: Option<ArtistPlays>| p.map_or((0, 0), |p| (p.count, p.last_played));
    plays(b).cmp(&plays(a))
}

/// Albums in `sort` order (indexes into `albums`).
pub(super) fn album_order(albums: &[AlbumEntry], sort: AlbumSort, stats: &PlayStats) -> Vec<usize> {
    let mut order: Vec<usize> = (0..albums.len()).collect();
    let by_title = |a: &AlbumEntry, b: &AlbumEntry| {
        a.title_sort
            .cmp(&b.title_sort)
            .then_with(|| a.artist_sort.cmp(&b.artist_sort))
    };
    order.sort_by(|&i, &j| {
        let (a, b) = (&albums[i], &albums[j]);
        match sort {
            AlbumSort::AToZ => by_title(a, b),
            AlbumSort::ZToA => by_title(b, a),
            AlbumSort::Artist => a
                .artist_sort
                .cmp(&b.artist_sort)
                .then_with(|| a.year.cmp(&b.year))
                .then_with(|| a.title_sort.cmp(&b.title_sort)),
            AlbumSort::RecentlyAdded => b.added.cmp(&a.added).then_with(|| by_title(a, b)),
            AlbumSort::Year => b.year.cmp(&a.year).then_with(|| by_title(a, b)),
            AlbumSort::MostPlayed => by_plays(
                stats.album(&a.artist, &a.title),
                stats.album(&b.artist, &b.title),
            )
            .then_with(|| by_title(a, b)),
        }
    });
    order
}

/// Artists in `sort` order (indexes into `artists`).
pub(super) fn artist_order(
    artists: &[ArtistEntry],
    sort: ArtistSort,
    stats: &PlayStats,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..artists.len()).collect();
    order.sort_by(|&i, &j| {
        let (a, b) = (&artists[i], &artists[j]);
        let by_name = || a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name));
        match sort {
            ArtistSort::AToZ => by_name(),
            ArtistSort::ZToA => by_name().reverse(),
            ArtistSort::RecentlyAdded => b.added.cmp(&a.added).then_with(by_name),
            ArtistSort::MostAlbums => b
                .albums
                .cmp(&a.albums)
                .then_with(|| b.tracks.cmp(&a.tracks))
                .then_with(by_name),
            ArtistSort::MostPlayed => {
                by_plays(stats.artist(&a.name), stats.artist(&b.name)).then_with(by_name)
            }
        }
    });
    order
}

/// A song in the library: its album's index in the snapshot, and its
/// index in that album's tracks.
pub(super) type SongRef = (usize, usize);

/// Every song in the library, album by album.
pub(super) fn all_songs(snapshot: &Snapshot) -> Vec<SongRef> {
    snapshot
        .albums
        .iter()
        .enumerate()
        .flat_map(|(a, album)| (0..album.track_list.len()).map(move |t| (a, t)))
        .collect()
}

/// Who a song's by, as shown: its own artist tag, else its album's.
fn song_artist<'a>(album: &'a AlbumEntry, track: &'a TrackEntry) -> &'a str {
    track.artist.as_deref().unwrap_or(&album.artist)
}

/// Whether `search` finds the song: by its title, artist or album.
pub(super) fn song_matches(search: &Search, album: &AlbumEntry, track: &TrackEntry) -> bool {
    search.matches(&track.title)
        || search.matches(song_artist(album, track))
        || search.matches(&album.title)
}

/// `songs` (indexes into it) in `sort` order.
pub(super) fn song_order(
    snapshot: &Snapshot,
    songs: &[SongRef],
    sort: SongSort,
    stats: &PlayStats,
) -> Vec<usize> {
    use std::cmp::Ordering;
    let song = |i: usize| {
        let (a, t) = songs[i];
        let album = &snapshot.albums[a];
        (album, &album.track_list[t])
    };
    // Sort keys worked out once per song, not per comparison.
    let titles: Vec<String> = (0..songs.len()).map(|i| fold(&song(i).1.title)).collect();
    let artists: Vec<String> = match sort {
        SongSort::Artist => (0..songs.len())
            .map(|i| {
                let (album, track) = song(i);
                fold(song_artist(album, track))
            })
            .collect(),
        _ => Vec::new(),
    };
    let plays: Vec<Option<crate::play_stats::PlayRecord>> = match sort {
        SongSort::MostPlayed | SongSort::RecentlyPlayed => (0..songs.len())
            .map(|i| {
                let (album, track) = song(i);
                stats.get(&album.artist, &album.title, &track.title)
            })
            .collect(),
        _ => Vec::new(),
    };
    let by_title = |i: usize, j: usize| titles[i].cmp(&titles[j]);
    // An album's songs in its order: by disc, then track number.
    let in_album = |i: usize, j: usize| {
        let ((a, ta), (b, tb)) = (song(i), song(j));
        a.title_sort
            .cmp(&b.title_sort)
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| (ta.disc, ta.number).cmp(&(tb.disc, tb.number)))
            .then_with(|| songs[i].1.cmp(&songs[j].1))
    };
    let mut order: Vec<usize> = (0..songs.len()).collect();
    order.sort_by(|&i, &j| -> Ordering {
        match sort {
            SongSort::AToZ => by_title(i, j).then_with(|| in_album(i, j)),
            SongSort::ZToA => by_title(j, i).then_with(|| in_album(i, j)),
            SongSort::Artist => artists[i]
                .cmp(&artists[j])
                .then_with(|| song(i).0.year.cmp(&song(j).0.year))
                .then_with(|| in_album(i, j)),
            SongSort::Album => in_album(i, j),
            SongSort::RecentlyAdded => song(j)
                .0
                .added
                .cmp(&song(i).0.added)
                .then_with(|| in_album(i, j)),
            SongSort::MostPlayed => {
                let count = |p: &Option<crate::play_stats::PlayRecord>| {
                    p.map_or((0, 0), |p| (p.count, p.last_played))
                };
                count(&plays[j])
                    .cmp(&count(&plays[i]))
                    .then_with(|| by_title(i, j))
            }
            SongSort::RecentlyPlayed => {
                let last = |p: &Option<crate::play_stats::PlayRecord>| p.map(|p| p.last_played);
                last(&plays[j])
                    .cmp(&last(&plays[i]))
                    .then_with(|| by_title(i, j))
            }
        }
    });
    order
}

pub(super) fn view(model: MusicModel, nav: ItemsNav, cx: &mut Context<PlayerView>) -> AnyElement {
    let MusicModel {
        config,
        snapshot,
        order,
        songs,
        playing,
        menu_for,
        selected,
        status,
        no_folders,
        sort_open,
        search,
        search_focus,
        search_focused,
        width,
    } = model;

    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px(px(PAD))
        .pt_4()
        .pb_3()
        .child(view_switch(config.view, cx))
        .when(!no_folders, |d| {
            let placeholder = match config.view {
                MusicView::Albums => t!("music.search_albums"),
                MusicView::Artists => t!("music.search_artists"),
                MusicView::Songs => t!("music.search_songs"),
            };
            d.child(search_field(
                SearchBox::Music,
                placeholder.into(),
                &search,
                &search_focus,
                search_focused,
                cx,
            ))
        })
        .child(activity(status))
        .child(div().flex_1())
        .child(sort_select(&config, sort_open, cx))
        .map(|d| {
            // Songs are a list; what's there can be played, or shuffled.
            if config.view == MusicView::Songs {
                d.when(!order.is_empty(), |d| d.child(play_buttons(cx)))
            } else {
                d.child(layout_toggle(
                    "music",
                    config.layout,
                    |view, layout, cx| view.set_music_layout(layout, cx),
                    cx,
                ))
            }
        });

    let body = if no_folders {
        empty(
            t!("music.no_folders"),
            Some((t!("music.open_settings"), true)),
            cx,
        )
    } else if order.is_empty() && !search.is_empty() {
        let message = match config.view {
            MusicView::Albums => t!("music.no_matching_albums", search = search),
            MusicView::Artists => t!("music.no_matching_artists", search = search),
            MusicView::Songs => t!("music.no_matching_songs", search = search),
        };
        empty(message, None, cx)
    } else if order.is_empty() {
        let message = if status.busy() {
            t!("music.looking")
        } else {
            match config.view {
                MusicView::Albums => t!("music.no_albums"),
                MusicView::Artists => t!("music.no_artists"),
                MusicView::Songs => t!("music.no_songs"),
            }
        };
        empty(message, None, cx)
    } else if config.view == MusicView::Songs {
        song_list(
            SongList {
                snapshot,
                songs,
                order,
                playing,
                menu_for,
                selected,
            },
            nav,
            cx,
        )
    } else {
        items(&config, snapshot, order, width, nav, cx)
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(colors().background)
        .child(header)
        .child(progress_bar(status))
        .child(div().flex_1().min_h(px(0.)).child(body))
        .into_any_element()
}

/// What's typed in the search field, ready to match names against: case,
/// accents, spaces and punctuation are ignored ("acdc" finds
/// "AC/DC", "beatles" "The Beatles").
pub(super) struct Search(String);

impl Search {
    pub(super) fn new(text: &str) -> Self {
        Self(fold(text))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn matches(&self, name: &str) -> bool {
        self.0.is_empty() || fold(name).contains(&self.0)
    }
}

fn fold(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|&c| !is_combining_mark(c))
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

const SEARCH_W: f32 = 240.;

/// Which page a search field is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchBox {
    Music,
    Videos,
}

/// A page's search field (`placeholder` while it's empty).
pub(super) fn search_field(
    which: SearchBox,
    placeholder: SharedString,
    text: &SharedString,
    focus: &FocusHandle,
    focused: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let (id, clear_id) = match which {
        SearchBox::Music => ("music-search", "music-search-clear"),
        SearchBox::Videos => ("videos-search", "videos-search-clear"),
    };
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let content = if text.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .when(focused, |d| d.child(caret()))
            .child(
                div()
                    .truncate()
                    .text_color(colors().muted)
                    .child(placeholder.clone()),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .overflow_hidden()
            .child(div().truncate().child(text.clone()))
            .when(focused, |d| d.child(caret().ml(px(1.))))
    };
    div()
        .id(id)
        .key_context("TextInput")
        .field_stop(focus, placeholder.clone())
        .role(gpui::Role::SearchInput)
        .w(px(SEARCH_W))
        .h(px(30.))
        .pl_2()
        .pr_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .text_sm()
        .on_click(cx.listener(move |view, _, window, cx| view.focus_search(which, window, cx)))
        .on_key_down(
            cx.listener(move |view, ev: &KeyDownEvent, _, cx| view.search_key(which, ev, cx)),
        )
        .child(
            svg()
                .flex_none()
                .path("icons/search.svg")
                .size(px(14.))
                .text_color(colors().muted),
        )
        .child(content)
        .when(!text.is_empty(), |d| {
            d.child(
                div()
                    .id(clear_id)
                    .flex_none()
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(colors().hover))
                    .tooltip(super::overlay::tooltip(SharedString::from(t!(
                        "music.clear_search"
                    ))))
                    .child(
                        svg()
                            .path("icons/x.svg")
                            .size(px(12.))
                            .text_color(colors().muted),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.clear_search(which, cx)
                    })),
            )
        })
}

/// "Artists | Albums".
fn view_switch(current: MusicView, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let option = |view: MusicView, id: &'static str, label: SharedString| {
        let on = view == current;
        div()
            .id(id)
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
            .child(label)
            .on_click(cx.listener(move |view_, _, _, cx| view_.set_music_view(view, cx)))
    };
    div()
        .flex()
        .gap_1()
        .p_0p5()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .child(option(
            MusicView::Artists,
            "music-artists",
            t!("music.artists").into(),
        ))
        .child(option(
            MusicView::Albums,
            "music-albums",
            t!("music.albums").into(),
        ))
        .child(option(
            MusicView::Songs,
            "music-songs",
            t!("music.songs").into(),
        ))
}

/// "Play" and "Shuffle", for the songs shown.
fn play_buttons(cx: &mut Context<PlayerView>) -> impl IntoElement {
    let button = |id: &'static str, icon: &'static str, label: SharedString, tip: SharedString| {
        div()
            .id(id)
            .h(px(30.))
            .px_3()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .border_1()
            .border_color(colors().border)
            .text_sm()
            .cursor_pointer()
            .hover(|s| s.bg(colors().hover))
            .tooltip(super::overlay::tooltip(tip))
            .child(svg().path(icon).size(px(14.)).text_color(colors().text))
            .child(label)
    };
    div()
        .flex()
        .gap_1()
        .child(
            button(
                "music-play-all",
                "icons/play.svg",
                t!("music.play_all").into(),
                t!("music.play_all_tip").into(),
            )
            .on_click(cx.listener(|view, _, _, cx| view.play_shown_songs(false, cx))),
        )
        .child(
            button(
                "music-shuffle",
                "icons/shuffle.svg",
                t!("music.shuffle").into(),
                t!("music.shuffle_tip").into(),
            )
            .on_click(cx.listener(|view, _, _, cx| view.play_shown_songs(true, cx))),
        )
}

/// What's happening in the background: a spinning icon and a word.
fn activity(status: Status) -> impl IntoElement {
    let label = if let Some((done, total)) = status.reading {
        Some(t!("music.reading", done = done, total = total))
    } else if status.listing {
        Some(t!("music.listing"))
    } else {
        status
            .art
            .map(|(done, total)| t!("music.finding_art", done = done, total = total))
            .or_else(|| {
                status
                    .downloading
                    .map(|(done, total)| t!("music.downloading_art", done = done, total = total))
            })
    };
    div().when_some(label, |d, label| {
        d.flex()
            .items_center()
            .gap_1p5()
            .text_sm()
            .text_color(colors().muted)
            .child(
                svg()
                    .path("icons/loader.svg")
                    .size(px(14.))
                    .text_color(colors().highlight)
                    .with_animation(
                        "music-activity",
                        Animation::new(std::time::Duration::from_millis(900)).repeat(),
                        |icon, t| icon.with_transformation(Transformation::rotate(percentage(t))),
                    ),
            )
            .child(label)
    })
}

/// A thin bar under the header while indexing: how far along, or a short
/// sweeping band while that can't be told.
fn progress_bar(status: Status) -> impl IntoElement {
    let track = div()
        .flex_none()
        .h(px(2.))
        .mx(px(PAD))
        .rounded_full()
        .overflow_hidden();
    if !status.busy() {
        return track.into_any_element();
    }
    let track = track.relative().bg(colors().border);
    match status.progress() {
        Some(done) => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(gpui::relative(done.clamp(0.0, 1.0)))
                    .bg(colors().highlight),
            )
            .into_any_element(),
        None => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(gpui::relative(0.25))
                    .bg(colors().highlight)
                    .with_animation(
                        "music-progress-sweep",
                        Animation::new(std::time::Duration::from_millis(1200)).repeat(),
                        |bar, t| bar.left(gpui::relative(-0.25 + 1.25 * t)),
                    ),
            )
            .into_any_element(),
    }
}

fn sort_select(config: &MusicConfig, open: bool, cx: &mut Context<PlayerView>) -> AnyElement {
    match config.view {
        MusicView::Albums => select_sized(
            MUSIC_SORT,
            SORT_W,
            &AlbumSort::ALL.map(|s| (album_sort_label(s), s)),
            config.album_sort,
            open,
            |view, sort, cx| view.set_album_sort(sort, cx),
            cx,
        ),
        MusicView::Artists => select_sized(
            MUSIC_SORT,
            SORT_W,
            &ArtistSort::ALL.map(|s| (artist_sort_label(s), s)),
            config.artist_sort,
            open,
            |view, sort, cx| view.set_artist_sort(sort, cx),
            cx,
        ),
        MusicView::Songs => select_sized(
            MUSIC_SORT,
            SORT_W,
            &SongSort::ALL.map(|s| (song_sort_label(s), s)),
            config.song_sort,
            open,
            |view, sort, cx| view.set_song_sort(sort, cx),
            cx,
        ),
    }
}

fn song_sort_label(sort: SongSort) -> SharedString {
    match sort {
        SongSort::AToZ => t!("music.sort.a_z"),
        SongSort::ZToA => t!("music.sort.z_a"),
        SongSort::Artist => t!("music.sort.artist"),
        SongSort::Album => t!("music.sort.album"),
        SongSort::RecentlyAdded => t!("music.sort.recently_added"),
        SongSort::MostPlayed => t!("music.sort.most_played"),
        SongSort::RecentlyPlayed => t!("music.sort.recently_played"),
    }
    .into()
}

fn album_sort_label(sort: AlbumSort) -> SharedString {
    match sort {
        AlbumSort::AToZ => t!("music.sort.a_z"),
        AlbumSort::ZToA => t!("music.sort.z_a"),
        AlbumSort::Artist => t!("music.sort.artist"),
        AlbumSort::RecentlyAdded => t!("music.sort.recently_added"),
        AlbumSort::Year => t!("music.sort.year"),
        AlbumSort::MostPlayed => t!("music.sort.most_played"),
    }
    .into()
}

fn artist_sort_label(sort: ArtistSort) -> SharedString {
    match sort {
        ArtistSort::AToZ => t!("music.sort.a_z"),
        ArtistSort::ZToA => t!("music.sort.z_a"),
        ArtistSort::RecentlyAdded => t!("music.sort.recently_added"),
        ArtistSort::MostAlbums => t!("music.sort.most_albums"),
        ArtistSort::MostPlayed => t!("music.sort.most_played"),
    }
    .into()
}

/// Grid and list buttons (`id` tells this pair from others).
pub(super) fn layout_toggle(
    id: &'static str,
    current: MusicLayout,
    on_change: fn(&mut PlayerView, MusicLayout, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let button = |layout: MusicLayout, n: usize, icon: &'static str, tip: SharedString| {
        let on = layout == current;
        div()
            .id((id, n))
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .map(|d| {
                if on {
                    d.bg(colors().highlight_tint)
                } else {
                    d.hover(|s| s.bg(colors().hover))
                }
            })
            .child(svg().path(icon).size(px(16.)).text_color(if on {
                colors().highlight
            } else {
                colors().muted
            }))
            .tooltip(super::overlay::tooltip(tip))
            .on_click(cx.listener(move |view, _, _, cx| on_change(view, layout, cx)))
    };
    div()
        .flex()
        .gap_0p5()
        .child(button(
            MusicLayout::Grid,
            0,
            "icons/layout-grid.svg",
            t!("music.grid").into(),
        ))
        .child(button(
            MusicLayout::List,
            1,
            "icons/list.svg",
            t!("music.list").into(),
        ))
}

/// A message in the middle, and maybe a button (to Settings → Audio).
fn empty(
    message: std::borrow::Cow<'static, str>,
    button: Option<(std::borrow::Cow<'static, str>, bool)>,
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
                .path("icons/music.svg")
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
        .when_some(button, |d, (label, _)| {
            d.child(
                div()
                    .id("music-open-settings")
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(colors().accent)
                    .text_color(colors().on_accent)
                    .hover(|s| s.bg(colors().accent_hover))
                    .child(label)
                    .on_click(cx.listener(|view, _, _, cx| view.open_library_settings(cx))),
            )
        })
        .into_any_element()
}

/// Number of grid columns that fit in `width`.
fn columns(width: f32) -> usize {
    (((width - 2. * PAD + TILE_GAP) / (TILE + TILE_GAP)).floor() as usize).max(1)
}

/// The albums or artists, as a grid or a list: only the rows on screen are
/// made, so a big library scrolls smoothly.
fn items(
    config: &MusicConfig,
    snapshot: Arc<Snapshot>,
    order: Arc<[usize]>,
    width: f32,
    nav: ItemsNav,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let (view, layout) = (config.view, config.layout);
    let player = cx.entity().downgrade();
    let ItemsNav {
        art_bounds,
        list_scroll,
        list_bar,
        landing,
    } = nav;
    let bar = music_scrollbar(&list_scroll, list_bar, cx);
    // Only what's drawn this time is kept.
    art_bounds.borrow_mut().clear();
    let per_row = match layout {
        MusicLayout::Grid => columns(width),
        MusicLayout::List => 1,
    };
    let rows = order.len().div_ceil(per_row);
    let list = uniform_list("music-items", rows, move |range: Range<usize>, _, _| {
        range
            .map(|line| {
                let start = line * per_row;
                let end = (start + per_row).min(order.len());
                let row_items = order[start..end].iter().map(|&i| match (view, layout) {
                    (MusicView::Albums, layout) => {
                        let album = &snapshot.albums[i];
                        let item = match layout {
                            MusicLayout::Grid => album_tile(album),
                            MusicLayout::List => album_row(album),
                        };
                        clickable_album(item, i, album, player.clone())
                    }
                    (MusicView::Artists, layout) => {
                        let artist = &snapshot.artists[i];
                        let hidden = landing.as_deref() == Some(artist.key.as_str());
                        let picture = artist_picture(
                            artist,
                            match layout {
                                MusicLayout::Grid => TILE,
                                MusicLayout::List => LIST_ART,
                            },
                            hidden,
                            &art_bounds,
                        );
                        let item = match layout {
                            MusicLayout::Grid => {
                                tile(picture, artist.name.clone(), artist_detail(artist))
                            }
                            MusicLayout::List => row(
                                picture,
                                artist.name.clone(),
                                albums(artist.albums),
                                tracks(artist.tracks),
                            ),
                        };
                        clickable_artist(item, i, artist, player.clone())
                    }
                    // Shown by `song_list`.
                    (MusicView::Songs, _) => div().into_any_element(),
                });
                div()
                    .w_full()
                    .px(px(PAD))
                    .flex()
                    .gap(px(TILE_GAP))
                    .h(px(match layout {
                        MusicLayout::Grid => GRID_ROW_H,
                        MusicLayout::List => LIST_ROW_H,
                    }))
                    .children(row_items)
            })
            .collect()
    })
    .track_scroll(&list_scroll)
    .size_full()
    .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx)))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.stop_music_fling()),
    );
    div().size_full().child(list).child(bar).into_any_element()
}

/// The scrollbar for a uniform list of the Music tab's.
fn music_scrollbar(
    list: &UniformListScrollHandle,
    bar: Bar,
    cx: &mut Context<PlayerView>,
) -> Scrollbar {
    let player = cx.entity().downgrade();
    Scrollbar::new(list.0.borrow().base_handle.clone(), bar).on_grab(move |cx| {
        let _ = player.update(cx, |view, _| view.stop_music_fling());
    })
}

/// What the Songs view lists.
struct SongList {
    snapshot: Arc<Snapshot>,
    songs: Arc<[SongRef]>,
    /// Indexes into `songs`, in order.
    order: Arc<[usize]>,
    playing: Option<PathBuf>,
    menu_for: Option<PathBuf>,
    selected: Selected,
}

/// Every song, one a row: only the rows on screen are made. Ctrl+A selects
/// them all.
fn song_list(list: SongList, nav: ItemsNav, cx: &mut Context<PlayerView>) -> AnyElement {
    let SongList {
        snapshot,
        songs,
        order,
        playing,
        menu_for,
        selected,
    } = list;
    let player = cx.entity().downgrade();
    let bar = music_scrollbar(&nav.list_scroll, nav.list_bar.clone(), cx);
    let list = uniform_list(
        "music-songs",
        order.len(),
        move |range: Range<usize>, _, _| {
            range
                .map(|n| {
                    let (a, t) = songs[order[n]];
                    let album = &snapshot.albums[a];
                    let track = &album.track_list[t];
                    let on = playing.as_deref() == Some(track.path.as_path());
                    let menu_open = menu_for.as_deref() == Some(track.path.as_path());
                    let state = RowState {
                        on,
                        menu_open,
                        selected: selected.contains(&track.path),
                    };
                    div()
                        .w_full()
                        .h(px(LIST_ROW_H))
                        .px(px(PAD))
                        .flex()
                        .child(song_row(n, album, track, state, player.clone()))
                })
                .collect()
        },
    )
    .track_scroll(&nav.list_scroll)
    .size_full()
    .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx)))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|view, _, _, _| view.stop_music_fling()),
    );
    div()
        .size_full()
        .on_key_down(select_all_keys(cx))
        .child(list)
        .child(bar)
        .into_any_element()
}

/// The songs selected (by path).
pub(super) type Selected = Arc<std::collections::HashSet<PathBuf>>;

/// How a song's row is drawn.
#[derive(Clone, Copy)]
struct RowState {
    /// It's playing.
    on: bool,
    /// Its menu's open.
    menu_open: bool,
    selected: bool,
}

/// Ctrl+A in a list of songs: select them all.
fn select_all_keys(
    cx: &mut Context<PlayerView>,
) -> impl Fn(&KeyDownEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    cx.listener(|view, ev: &KeyDownEvent, _, cx| {
        let k = &ev.keystroke;
        if k.key == "a" && k.modifiers.control && !k.modifiers.shift && !k.modifiers.alt {
            view.select_all_songs(cx);
            cx.stop_propagation();
        }
    })
}

/// A song in the Songs view: its cover, title, who it's by and its album,
/// and its length. Click to select it (Ctrl- or Shift-click to add it, or a
/// run of songs), double-click or Enter to play it, right-click for its
/// menu; the one playing is highlighted.
fn song_row(
    n: usize,
    album: &AlbumEntry,
    track: &TrackEntry,
    state: RowState,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let RowState {
        on,
        menu_open,
        selected,
    } = state;
    let choice = song_choice(album, track);
    let for_menu = choice.clone();
    let play = player.clone();
    let detail = format!("{} · {}", song_artist(album, track), album.title);
    let length = if track.duration_ms > 0 {
        duration(track.duration_ms)
    } else {
        String::new()
    };
    let cover = art(album.cover.as_deref(), LIST_ART, false, "icons/music.svg").when(on, |d| {
        d.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(colors().video_scrim)
                .child(
                    svg()
                        .path("icons/volume.svg")
                        .size(px(16.))
                        .text_color(colors().highlight),
                ),
        )
    });
    let spoken = format!("{}, {detail}", track.title);
    row(cover, track.title.clone(), detail, length)
        .id(ElementId::NamedInteger("music-song".into(), n as u64))
        .list_item(spoken)
        .aria_selected(selected)
        .px_2()
        .rounded_sm()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(menu_open, |d| d.bg(colors().hover))
        .when(selected, |d| d.bg(colors().highlight_tint))
        .when(on, |d| d.text_color(colors().highlight))
        .on_click(move |ev: &ClickEvent, _, cx| {
            let (choice, click) = (choice.clone(), row_click(ev));
            let _ = play.update(cx, |view, cx| view.click_song(choice, click, cx));
        })
        .on_mouse_down(MouseButton::Right, {
            let (player, for_menu) = (player.clone(), for_menu.clone());
            move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let (song, at) = (for_menu.clone(), ev.position);
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            }
        })
        .map(|d| {
            with_menu_key(d, move |at, _, cx| {
                let song = for_menu.clone();
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            })
        })
        .into_any_element()
}

/// An artist's picture in the grid or list, recording where it's drawn.
fn artist_picture(artist: &ArtistEntry, side: f32, hidden: bool, art_bounds: &ArtBounds) -> Div {
    let key = artist.key.clone();
    let art_bounds = art_bounds.clone();
    art(artist.picture.as_deref(), side, true, "icons/user.svg")
        .when(hidden, |d| d.opacity(0.))
        .child(probe(move |bounds| {
            art_bounds.borrow_mut().insert(key.clone(), bounds);
        }))
}

/// `el` with the art menu (choose a picture, or go back to the one found)
/// on right-click; `custom` if the art shown is one the user chose.
fn with_art_menu<E: InteractiveElement + ParentElement + Styled>(
    el: E,
    owner: ArtOwner,
    custom: bool,
    player: WeakEntity<PlayerView>,
) -> E {
    let (key_owner, key_player) = (owner.clone(), player.clone());
    let el = el.on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
        let (owner, at) = (owner.clone(), ev.position);
        let _ = player.update(cx, |view, cx| view.open_art_menu(owner, custom, at, cx));
        cx.stop_propagation();
    });
    with_menu_key(el, move |at, _, cx| {
        let owner = key_owner.clone();
        let _ = key_player.update(cx, |view, cx| view.open_art_menu(owner, custom, at, cx));
    })
}

/// `item`, opening the artist's page when clicked.
fn clickable_artist(
    item: Div,
    index: usize,
    artist: &ArtistEntry,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let key = artist.key.clone();
    let picture = artist.picture.clone();
    let owner = ArtOwner::Artist(artist.key.clone());
    item.id(ElementId::NamedInteger("music-artist".into(), index as u64))
        .list_item(artist.name.clone())
        .map(|d| with_art_menu(d, owner, artist.custom_art, player.clone()))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let (key, picture) = (key.clone(), picture.clone());
            let _ = player.update(cx, |view, cx| view.open_artist(key, picture, cx));
        })
        .into_any_element()
}

/// Art (or a stand-in icon) `size` square; round for artists.
pub(super) fn art(image: Option<&Path>, size: f32, round: bool, stand_in: &'static str) -> Div {
    let frame = div()
        .relative()
        .flex_none()
        .size(px(size))
        .overflow_hidden()
        .bg(colors().surface)
        .border_1()
        .border_color(colors().border)
        .map(|d| {
            if round {
                d.rounded_full()
            } else {
                d.rounded_md()
            }
        })
        .flex()
        .items_center()
        .justify_center();
    match image {
        Some(path) => frame.child(
            // Clipping is rectangular: the image rounds its own corners.
            cached_img(path.to_path_buf())
                .size_full()
                .object_fit(ObjectFit::Cover)
                .map(|i| {
                    if round {
                        i.rounded_full()
                    } else {
                        i.rounded_md()
                    }
                }),
        ),
        None => frame.child(
            svg()
                .path(stand_in)
                .size(px(size * 0.35))
                .text_color(colors().muted),
        ),
    }
}

fn tile(image: impl IntoElement, title: String, detail: String) -> Div {
    div()
        .w(px(TILE))
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .child(image)
        .child(div().pt_1().truncate().child(title))
        .child(
            div()
                .truncate()
                .text_sm()
                .text_color(colors().muted)
                .child(detail),
        )
}

fn row(image: impl IntoElement, title: String, detail: String, count: String) -> Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(colors().border)
        .child(image)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().truncate().child(title))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(detail),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_sm()
                .text_color(colors().muted)
                .child(count),
        )
}

pub(super) fn tracks(n: usize) -> String {
    if n == 1 {
        t!("music.one_track").into_owned()
    } else {
        t!("music.tracks", count = n).into_owned()
    }
}

fn albums(n: usize) -> String {
    if n == 1 {
        t!("music.one_album").into_owned()
    } else {
        t!("music.albums_count", count = n).into_owned()
    }
}

fn album_detail(album: &AlbumEntry) -> String {
    match album.year {
        Some(year) => format!("{} · {year}", album.artist),
        None => album.artist.clone(),
    }
}

fn album_tile(album: &AlbumEntry) -> Div {
    tile(
        art(album.cover.as_deref(), TILE, false, "icons/music.svg"),
        album.title.clone(),
        album_detail(album),
    )
}

fn album_row(album: &AlbumEntry) -> Div {
    row(
        art(album.cover.as_deref(), LIST_ART, false, "icons/music.svg"),
        album.title.clone(),
        album_detail(album),
        tracks(album.tracks),
    )
}

/// An album in the grid or list: a click shows its artist's page, at the
/// album.
fn clickable_album(
    item: Div,
    index: usize,
    album: &AlbumEntry,
    player: WeakEntity<PlayerView>,
) -> AnyElement {
    let (key, artist_key) = (album.key.clone(), album.artist_key.clone());
    let owner = ArtOwner::Album(album.key.clone());
    item.id(ElementId::NamedInteger("music-album".into(), index as u64))
        .list_item(format!("{}, {}", album.title, album.artist))
        .map(|d| with_art_menu(d, owner, album.custom_art, player.clone()))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let (key, artist_key) = (key.clone(), artist_key.clone());
            let _ = player.update(cx, |view, cx| view.open_album(key, artist_key, cx));
        })
        .into_any_element()
}

fn artist_detail(artist: &ArtistEntry) -> String {
    if artist.albums > 0 {
        albums(artist.albums)
    } else {
        tracks(artist.tracks)
    }
}

/// An artist's page: their picture and name, then a section for each of
/// their albums (oldest first) with its tracks.
#[allow(clippy::too_many_arguments)]
pub(super) fn artist_page(
    artist: &ArtistEntry,
    snapshot: &Snapshot,
    nav: &MusicNav,
    playing: Option<&Path>,
    menu_for: Option<&Path>,
    selected: &Selected,
    stats: &PlayStats,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let their_albums = artist_albums(snapshot, &artist.key);
    let arriving = matches!(nav.flying(), Some((_, true)));
    let hero_bounds = nav.hero_bounds.clone();
    let hero = art(artist.picture.as_deref(), HERO, true, "icons/user.svg")
        .map(|d| {
            let owner = ArtOwner::Artist(artist.key.clone());
            with_art_menu(d, owner, artist.custom_art, cx.entity().downgrade())
        })
        .when(arriving, |d| d.opacity(0.))
        .child(probe(move |bounds| hero_bounds.set(Some(bounds))));
    let summary = [albums(artist.albums), tracks(artist.tracks)].join(" · ");
    let plays = artist_stats(artist, &their_albums, stats, cx).with_animation(
        ElementId::Name(format!("artist-stats-{}", artist.key).into()),
        Animation::new(FLIGHT),
        |d, t| d.opacity(t),
    );
    // The picture and the box centred on each other; the name at the
    // bottom.
    let header = div()
        .flex()
        .items_center()
        .gap_6()
        .child(hero)
        .child(
            div()
                .self_end()
                .flex()
                .flex_col()
                .flex_1()
                .gap_1()
                .pb_2()
                .min_w(px(0.))
                .child(
                    div()
                        .text_xs()
                        .text_color(colors().muted)
                        .child(t!("music.artist").to_uppercase()),
                )
                .child(div().text_3xl().line_clamp(2).child(artist.name.clone()))
                .child(div().text_color(colors().muted).child(summary)),
        )
        .child(plays);
    // Asked to show one of the albums (the header's the page's first item).
    if let Some(album) = nav.scroll_to_album.borrow_mut().take()
        && let Some(i) = their_albums.iter().position(|a| a.key == album)
    {
        nav.page_scroll.scroll_to_top_of_item(1 + i);
    }
    let on_scroll = cx.listener(|view, ev: &ScrollEvent, _, cx| view.music_scrolled(ev, cx));
    let on_press = cx.listener(|view, _, _, _| view.stop_music_fling());
    let select_all = select_all_keys(cx);
    // Everything but the picture fades in as it flies.
    let sections = their_albums.into_iter().map(|album| {
        div()
            .flex_none()
            .child(album_section(album, playing, menu_for, selected, cx))
            .with_animation(
                ElementId::Name(format!("artist-album-{}", album.key).into()),
                Animation::new(FLIGHT),
                |d, t| d.opacity(t),
            )
    });
    // The header and each album are the scrolled items (so the page can
    // be scrolled to an album).
    div()
        .id("artist-page")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&nav.page_scroll)
        .on_scroll(on_scroll)
        .on_mouse_down(MouseButton::Left, on_press)
        .on_key_down(select_all)
        .bg(colors().background)
        .flex()
        .flex_col()
        .gap_10()
        .px(px(PAD))
        .pt_6()
        .pb_12()
        .child(header.flex_none())
        .children(sections)
        .child({
            let player = cx.entity().downgrade();
            Scrollbar::new(nav.page_scroll.clone(), nav.page_bar.clone()).on_grab(move |cx| {
                let _ = player.update(cx, |view, _| view.stop_music_fling());
            })
        })
        .into_any_element()
}

/// The box opposite an artist's picture: how often they've been played,
/// where that puts them among the artists, their most played song (click
/// to play it) and when they were first and last played.
fn artist_stats(
    artist: &ArtistEntry,
    their_albums: &[&AlbumEntry],
    stats: &PlayStats,
    cx: &mut Context<PlayerView>,
) -> Div {
    let card = div()
        .flex_none()
        .w(px(STATS_W))
        .flex()
        .flex_col()
        .gap_2p5()
        .px_4()
        .py_3()
        .rounded_lg()
        .border_1()
        .border_color(colors().border)
        .bg(colors().surface);
    let label = |text: SharedString| {
        div()
            .text_xs()
            .text_color(colors().muted)
            .child(text.to_uppercase())
    };
    let figure = |value: String, name: SharedString| {
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(value),
            )
            .child(label(name))
    };
    let Some(total) = stats.artist(&artist.name) else {
        return card
            .child(figure("0".into(), t!("music.stats.plays").into()))
            .child(
                div()
                    .text_sm()
                    .text_color(colors().muted)
                    .child(t!("music.stats.none")),
            );
    };
    let mut figures = div().flex().gap_8().child(figure(
        total.count.to_string(),
        t!("music.stats.plays").into(),
    ));
    if let Some(rank) = stats.artist_rank(&artist.name) {
        figures = figures.child(figure(
            t!("music.stats.rank_value", rank = rank).into_owned(),
            t!("music.stats.rank").into(),
        ));
    }
    // Their songs' plays, for those still in the library.
    let songs: Vec<_> = their_albums
        .iter()
        .flat_map(|album| album.track_list.iter().map(move |track| (*album, track)))
        .filter_map(|(album, track)| {
            let plays = stats.get(&album.artist, &album.title, &track.title)?;
            Some((plays, album, track))
        })
        .collect();
    // Their most played album, if they have more than one: the most plays
    // of its songs together (the latest played, of equals).
    let top_album = (their_albums.len() > 1)
        .then(|| {
            let mut by_album: HashMap<&str, (u32, i64, &AlbumEntry)> = HashMap::new();
            for (plays, album, _) in &songs {
                let entry = by_album.entry(&album.key).or_insert((0, 0, album));
                entry.0 += plays.count;
                entry.1 = entry.1.max(plays.last_played);
            }
            by_album
                .into_values()
                .max_by_key(|(count, last, _)| (*count, *last))
        })
        .flatten()
        .map(|(count, _, album)| {
            favourite(
                t!("music.stats.top_album").into(),
                stat_row("artist-top-album", album.title.clone(), count),
            )
        });
    // Their most played song (click to play it).
    let top_song = songs
        .iter()
        .max_by_key(|(plays, ..)| (plays.count, plays.last_played))
        .map(|(plays, album, track)| {
            let choice = song_choice(album, track);
            let row = stat_row("artist-top-song", track.title.clone(), plays.count)
                .cursor_pointer()
                .hover(|s| s.text_color(colors().highlight))
                .on_click(cx.listener(move |view, _, _, cx| view.choose_song(choice.clone(), cx)));
            favourite(t!("music.stats.top_song").into(), row)
        });
    let when = |name: SharedString, at: i64| {
        div()
            .flex()
            .justify_between()
            .gap_3()
            .text_sm()
            .child(div().text_color(colors().muted).child(name))
            .child(div().truncate().child(played_at(at)))
    };
    card.child(figures)
        .child(div().h(px(1.)).bg(colors().border))
        .children(top_album)
        .children(top_song)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(when(t!("music.stats.first").into(), total.first_played))
                .child(when(t!("music.stats.last").into(), total.last_played)),
        )
}

/// A heading over its row in an artist's play statistics.
fn favourite(heading: SharedString, row: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(colors().muted)
                .child(heading.to_uppercase()),
        )
        .child(row)
}

/// A name and its play count, in an artist's play statistics.
fn stat_row(id: &'static str, name: String, plays: u32) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .child(div().flex_1().min_w(px(0.)).truncate().child(name))
        .child(
            div()
                .flex_none()
                .text_color(colors().muted)
                .child(play_count(plays)),
        )
}

/// `track` of `album`, to play.
fn song_choice(album: &AlbumEntry, track: &TrackEntry) -> SongChoice {
    SongChoice {
        track: track.clone(),
        artist: album.artist.clone(),
        album: album.title.clone(),
        cover: album.cover.clone(),
        album_key: Some(album.key.clone()),
        from_album: false,
    }
}

fn play_count(n: u32) -> String {
    if n == 1 {
        t!("music.stats.one_play").into_owned()
    } else {
        t!("music.stats.song_plays", count = n).into_owned()
    }
}

/// When something was played (seconds since 1970), in local time: "Today,
/// 14:32", "Yesterday, 09:05", "3 Mar, 21:10" this year, else "3 Mar
/// 2025, 21:10".
pub(super) fn played_at(secs: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let Ok(at) = jiff::Timestamp::from_second(secs).map(|t| t.to_zoned_datetime(zone.clone()))
    else {
        return String::new();
    };
    let today = jiff::ZonedDateTime::now().with_time_zone(zone).date();
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    let date = at.date();
    if date == today {
        t!("music.stats.today", time = time).into_owned()
    } else if today.yesterday().is_ok_and(|y| y == date) {
        t!("music.stats.yesterday", time = time).into_owned()
    } else {
        let key = format!("music.month.{}", date.month());
        let month = t!(&key).into_owned();
        if date.year() == today.year() {
            t!(
                "music.stats.date",
                day = date.day(),
                month = month,
                time = time
            )
            .into_owned()
        } else {
            t!(
                "music.stats.date_year",
                day = date.day(),
                month = month,
                year = date.year(),
                time = time
            )
            .into_owned()
        }
    }
}

/// An artist's albums, as their page shows them: oldest first, undated
/// last.
pub(super) fn artist_albums<'a>(snapshot: &'a Snapshot, artist: &str) -> Vec<&'a AlbumEntry> {
    let mut albums: Vec<&AlbumEntry> = snapshot
        .albums
        .iter()
        .filter(|a| a.artist_key == artist)
        .collect();
    albums.sort_by(|a, b| {
        (a.year.is_none(), a.year, &a.title_sort).cmp(&(b.year.is_none(), b.year, &b.title_sort))
    });
    albums
}

/// An album on its artist's page: the cover beside its tracks.
fn album_section(
    album: &AlbumEntry,
    playing: Option<&Path>,
    menu_for: Option<&Path>,
    selected: &Selected,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let total: u64 = album.track_list.iter().map(|t| t.duration_ms).sum();
    let mut detail = Vec::new();
    if let Some(year) = album.year {
        detail.push(year.to_string());
    }
    detail.push(tracks(album.tracks));
    if total > 0 {
        detail.push(duration(total));
    }
    let discs = album
        .track_list
        .iter()
        .filter_map(|t| t.disc)
        .collect::<std::collections::BTreeSet<_>>();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut disc = None;
    for track in &album.track_list {
        if discs.len() > 1 && track.disc != disc {
            disc = track.disc;
            rows.push(
                div()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .text_color(colors().muted)
                    .child(t!("music.disc", number = track.disc.unwrap_or(0)).to_uppercase())
                    .into_any_element(),
            );
        }
        let state = RowState {
            on: playing == Some(track.path.as_path()),
            menu_open: menu_for == Some(track.path.as_path()),
            selected: selected.contains(&track.path),
        };
        rows.push(track_row(album, track, state, cx));
    }
    div()
        .flex()
        .gap_6()
        .child(
            art(
                album.cover.as_deref(),
                SECTION_COVER,
                false,
                "icons/music.svg",
            )
            .map(|d| {
                let owner = ArtOwner::Album(album.key.clone());
                with_art_menu(d, owner, album.custom_art, cx.entity().downgrade())
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(div().text_xl().truncate().child(album.title.clone()))
                .child(
                    div()
                        .pb_3()
                        .text_sm()
                        .text_color(colors().muted)
                        .child(detail.join(" · ")),
                )
                .children(rows),
        )
        .into_any_element()
}

/// A track: click to select it (Ctrl- or Shift-click to add it, or a run
/// of tracks), double-click or Enter to play it, right-click for its menu
/// (it stays highlighted while that's open). The one playing is highlighted, with a speaker in place of its
/// number.
fn track_row(
    album: &AlbumEntry,
    track: &TrackEntry,
    state: RowState,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let RowState {
        on,
        menu_open,
        selected,
    } = state;
    let number = div()
        .w(px(28.))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(colors().muted);
    let number = if on {
        number.child(
            svg()
                .path("icons/volume.svg")
                .size(px(14.))
                .text_color(colors().highlight),
        )
    } else {
        number.child(track.number.map(|n| n.to_string()).unwrap_or_default())
    };
    let choice = song_choice(album, track);
    let for_menu = choice.clone();
    div()
        .id(ElementId::Name(
            format!("track-{}", track.path.display()).into(),
        ))
        .list_item(track.title.clone())
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1p5()
        .rounded_sm()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(colors().hover))
        .when(menu_open, |d| d.bg(colors().hover))
        .when(selected, |d| d.bg(colors().highlight_tint))
        .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
            view.click_song(choice.clone(), row_click(ev), cx)
        }))
        .on_mouse_down(MouseButton::Right, {
            let for_menu = for_menu.clone();
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                // Not the video's menu too.
                cx.stop_propagation();
                view.open_song_menu(for_menu.clone(), ev.position, cx);
            })
        })
        .map(|d| {
            let player = cx.entity().downgrade();
            with_menu_key(d, move |at, _, cx| {
                let song = for_menu.clone();
                let _ = player.update(cx, |view, cx| view.open_song_menu(song, at, cx));
            })
        })
        .child(number)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .when(on, |d| d.text_color(colors().highlight))
                .child(track.title.clone()),
        )
        .when(track.duration_ms > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_color(colors().muted)
                    .child(duration(track.duration_ms)),
            )
        })
        .into_any_element()
}

/// `m:ss`, or `h:mm:ss` from an hour.
pub(super) fn duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::sort_key;

    fn album(title: &str, artist: &str, year: u32, added: i64) -> AlbumEntry {
        AlbumEntry {
            key: format!("{artist}\n{title}"),
            title: title.into(),
            artist: artist.into(),
            artist_key: artist.into(),
            title_sort: sort_key(title),
            artist_sort: sort_key(artist),
            year: Some(year),
            tracks: 10,
            added,
            cover: None,
            custom_art: false,
            sample: "/x".into(),
            track_list: Vec::new(),
        }
    }

    fn artist(name: &str, albums: usize, added: i64) -> ArtistEntry {
        ArtistEntry {
            key: name.into(),
            name: name.into(),
            sort: sort_key(name),
            albums,
            tracks: albums * 10,
            added,
            picture: None,
            custom_art: false,
        }
    }

    fn with_songs(mut album: AlbumEntry, songs: &[(&str, Option<&str>)]) -> AlbumEntry {
        album.track_list = songs
            .iter()
            .enumerate()
            .map(|(n, (title, artist))| TrackEntry {
                path: format!("/m/{}/{title}", album.title).into(),
                title: (*title).into(),
                number: Some(n as u32 + 1),
                disc: None,
                duration_ms: 1000,
                artist: artist.map(Into::into),
            })
            .collect();
        album
    }

    #[test]
    fn lists_and_sorts_every_song() {
        let snapshot = Snapshot {
            albums: vec![
                with_songs(
                    album("Britpop", "Various Artists", 1996, 50),
                    &[
                        ("Common People", Some("Pulp")),
                        ("Alright", Some("Supergrass")),
                    ],
                ),
                with_songs(
                    album("Parklife", "Blur", 1994, 10),
                    &[("Girls & Boys", None), ("Tracy Jacks", None)],
                ),
            ],
            ..Snapshot::default()
        };
        let songs = all_songs(&snapshot);
        assert_eq!(songs.len(), 4);
        let mut stats = PlayStats::default();
        stats.record("Blur", "Parklife", "Tracy Jacks", Vec::new());
        let titles = |sort| -> Vec<&str> {
            song_order(&snapshot, &songs, sort, &stats)
                .into_iter()
                .map(|i| {
                    let (a, t) = songs[i];
                    snapshot.albums[a].track_list[t].title.as_str()
                })
                .collect()
        };
        assert_eq!(
            titles(SongSort::AToZ),
            ["Alright", "Common People", "Girls & Boys", "Tracy Jacks"]
        );
        assert_eq!(titles(SongSort::ZToA)[0], "Tracy Jacks");
        // By who they're by: Blur, Pulp, Supergrass (not "Various Artists").
        assert_eq!(
            titles(SongSort::Artist),
            ["Girls & Boys", "Tracy Jacks", "Common People", "Alright"]
        );
        // Albums in their own order.
        assert_eq!(
            titles(SongSort::Album),
            ["Common People", "Alright", "Girls & Boys", "Tracy Jacks"]
        );
        assert_eq!(titles(SongSort::RecentlyAdded)[0], "Common People");
        assert_eq!(titles(SongSort::MostPlayed)[0], "Tracy Jacks");
        assert_eq!(titles(SongSort::RecentlyPlayed)[0], "Tracy Jacks");

        // Found by title, artist or album.
        let found = |text: &str| {
            let search = Search::new(text);
            songs
                .iter()
                .filter(|&&(a, t)| {
                    let album = &snapshot.albums[a];
                    song_matches(&search, album, &album.track_list[t])
                })
                .count()
        };
        assert_eq!(found("pulp"), 1);
        assert_eq!(found("parklife"), 2);
        assert_eq!(found("girls"), 1);
    }

    #[test]
    fn sorts_artists_ignoring_articles() {
        let artists = vec![
            artist("The Strokes", 1, 30),
            artist("The The", 4, 10),
            artist("The Hives", 2, 20),
            artist("Talking Heads", 3, 40),
        ];
        let names = |sort| -> Vec<&str> {
            artist_order(&artists, sort, &PlayStats::default())
                .into_iter()
                .map(|i| artists[i].name.as_str())
                .collect()
        };
        assert_eq!(
            names(ArtistSort::AToZ),
            ["The Hives", "The Strokes", "Talking Heads", "The The"]
        );
        assert_eq!(
            names(ArtistSort::ZToA),
            ["The The", "Talking Heads", "The Strokes", "The Hives"]
        );
        assert_eq!(
            names(ArtistSort::RecentlyAdded),
            ["Talking Heads", "The Strokes", "The Hives", "The The"]
        );
        assert_eq!(names(ArtistSort::MostAlbums)[0], "The The");
    }

    #[test]
    fn sorts_albums() {
        let albums = vec![
            album("The Shape of Punk to Come", "Refused", 1998, 1),
            album("Is This It", "The Strokes", 2001, 3),
            album("Veni Vidi Vicious", "The Hives", 2000, 2),
        ];
        let titles = |sort| -> Vec<&str> {
            album_order(&albums, sort, &PlayStats::default())
                .into_iter()
                .map(|i| albums[i].title.as_str())
                .collect()
        };
        assert_eq!(
            titles(AlbumSort::AToZ),
            [
                "Is This It",
                "The Shape of Punk to Come",
                "Veni Vidi Vicious"
            ]
        );
        assert_eq!(
            titles(AlbumSort::Artist),
            [
                "Veni Vidi Vicious",
                "The Shape of Punk to Come",
                "Is This It"
            ]
        );
        assert_eq!(titles(AlbumSort::RecentlyAdded)[0], "Is This It");
        assert_eq!(titles(AlbumSort::Year)[0], "Is This It");
    }

    #[test]
    fn sorts_by_plays() {
        let mut stats = PlayStats::default();
        for song in ["Main Offender", "Hate to Say I Told You So"] {
            stats.record("The Hives", "Veni Vidi Vicious", song, Vec::new());
        }
        stats.record(
            "Refused",
            "The Shape of Punk to Come",
            "New Noise",
            Vec::new(),
        );
        let albums = vec![
            album("Is This It", "The Strokes", 2001, 3),
            album("The Shape of Punk to Come", "Refused", 1998, 1),
            album("Veni Vidi Vicious", "Hives, The", 2000, 2),
        ];
        let titles: Vec<&str> = album_order(&albums, AlbumSort::MostPlayed, &stats)
            .into_iter()
            .map(|i| albums[i].title.as_str())
            .collect();
        assert_eq!(
            titles,
            [
                "Veni Vidi Vicious",
                "The Shape of Punk to Come",
                "Is This It"
            ],
            "never played comes last"
        );

        let artists = vec![
            artist("The Strokes", 1, 30),
            artist("Refused", 4, 10),
            artist("The Hives", 2, 20),
        ];
        let names: Vec<&str> = artist_order(&artists, ArtistSort::MostPlayed, &stats)
            .into_iter()
            .map(|i| artists[i].name.as_str())
            .collect();
        assert_eq!(names, ["The Hives", "Refused", "The Strokes"]);
    }

    #[test]
    fn play_times_read_naturally() {
        let now = jiff::Timestamp::now().as_second();
        assert!(played_at(now).starts_with("Today, "), "{}", played_at(now));
        assert!(played_at(now - 86_400).starts_with("Yesterday, "));
        // 3 March 2020, midday UTC: the same date in any time zone.
        let old = played_at(1_583_236_800);
        assert!(old.starts_with("3 Mar 2020, "), "{old}");
        assert_eq!(play_count(1), "1 play");
        assert_eq!(play_count(23), "23 plays");
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration(59_999), "0:59");
        assert_eq!(duration(245_000), "4:05");
        assert_eq!(duration(3_725_000), "1:02:05");
    }

    #[test]
    fn the_picture_flies_once_it_knows_where_to() {
        let at = |x: f32| Bounds {
            origin: point(px(x), px(0.)),
            size: size(px(100.), px(100.)),
        };
        let mut nav = MusicNav::default();
        nav.art_bounds.borrow_mut().insert("hives".into(), at(0.));
        nav.open("hives".into(), None, None, true);
        let now = Instant::now();
        // The page isn't laid out yet: it waits where it took off.
        assert_eq!(nav.flight_frame(now).unwrap().bounds, at(0.));
        nav.hero_bounds.set(Some(at(200.)));
        assert_eq!(nav.flight_frame(now).unwrap().bounds, at(0.), "starts now");
        let half = nav.flight_frame(now + FLIGHT / 2).unwrap().bounds;
        assert_eq!(half, at(175.), "most of the way by halfway");
        assert!(nav.flight_frame(now + FLIGHT).is_none(), "landed");

        // And back, to where it came from.
        nav.close(true);
        assert_eq!(nav.flight_frame(now).unwrap().bounds, at(200.));
        assert!(nav.flight_frame(now + FLIGHT).is_none());
        assert!(nav.artist.is_none());
    }

    #[test]
    fn no_flight_from_a_grid_thats_not_showing() {
        let mut nav = MusicNav::default();
        nav.art_bounds.borrow_mut().insert(
            "hives".into(),
            Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(100.), px(100.)),
            },
        );
        nav.open("hives".into(), None, Some("veni".into()), false);
        assert!(nav.flight_frame(Instant::now()).is_none());
        assert_eq!(nav.scroll_to_album.borrow().as_deref(), Some("veni"));
    }

    #[test]
    fn search_ignores_case_spaces_and_punctuation() {
        assert!(Search::new("").matches("Blur"));
        assert!(Search::new("acdc").matches("AC/DC"));
        assert!(Search::new("ac dc").matches("AC/DC"));
        assert!(Search::new("BEATLES").matches("The Beatles"));
        assert!(Search::new("sigur ros").matches("Sigur Rós"));
        assert!(Search::new("BJÖRK").matches("Björk"));
        assert!(!Search::new("oasis").matches("Blur"));
    }

    #[test]
    fn grid_columns_fit_the_width() {
        assert_eq!(columns(100.), 1);
        assert_eq!(columns(2. * PAD + 3. * TILE + 2. * TILE_GAP), 3);
    }
}
