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
    point, prelude::*, px, size, svg, uniform_list,
};
use rust_i18n::t;

use super::PlayerView;
use super::a11y::{Accessible, row_click, with_menu_key};
use super::image_cache::cached_img;
use super::inertia::{Inertia, clamp_offset};
use super::player::SongChoice;
use super::scrollbar::{Bar, Scrollbar};
use super::settings::select_sized;
use super::text_field::TextField;
use super::theme::colors;
use crate::config::{AlbumSort, ArtistSort, MusicConfig, MusicLayout, MusicView, SongSort};
use crate::library::ArtOwner;
use crate::library::{AlbumEntry, ArtistEntry, Snapshot, Status, TrackEntry};
use crate::play_stats::{ArtistPlays, PlayStats};

mod artist_view;
mod flight;
mod library_items;
mod order;
mod songs;
mod toolbar;

use artist_view::*;
use flight::*;
use library_items::*;
use order::*;
use songs::*;
use toolbar::*;

pub(super) use artist_view::{artist_albums, artist_page, duration, played_at};
pub(super) use flight::flying_picture;
pub(super) use library_items::{art, tracks};
pub(super) use order::{album_order, all_songs, artist_order, song_matches, song_order};
pub(super) use toolbar::{layout_toggle, search_field};

/// Id for the sort select's option list.
pub(super) const MUSIC_SORT: &str = "music-sort";
const SORT_W: f32 = 190.;
/// Cover size and the gap between tiles.
const TILE: f32 = 168.;
const TILE_GAP: f32 = 24.;
/// Cover plus two lines of text and the gap below.
const GRID_ROW_H: f32 = TILE + 72.;
const LIST_ROW_H: f32 = 60.;
const LIST_ART: f32 = 44.;
const PAD: f32 = 24.;
/// Used for both the artist picture and the album covers on the artist page.
const HERO: f32 = 192.;
/// Width of the play statistics column next to the artist picture.
const STATS_W: f32 = 300.;
const SECTION_COVER: f32 = 160.;
const FLIGHT: Duration = Duration::from_millis(420);

/// Last drawn position of each artist picture, in window coordinates, keyed by artist. Flights
/// start and land at these.
type ArtBounds = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// Navigation between the Albums/Artists views and an artist's page.
#[derive(Default)]
pub(super) struct MusicNav {
    /// Key and picture of the artist whose page is open.
    pub artist: Option<(String, Option<PathBuf>)>,
    flight: Option<Flight>,
    art_bounds: ArtBounds,
    hero_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Kept separately so the grid is still where the user left it on the way back.
    list_scroll: UniformListScrollHandle,
    page_scroll: ScrollHandle,
    list_bar: Bar,
    page_bar: Bar,
    /// Applied once the page has been laid out, since the section's position isn't known before
    /// then.
    scroll_to_album: RefCell<Option<String>>,
    inertia: Inertia,
}

/// The artist's picture in flight between the grid or list and their page.
struct Flight {
    key: String,
    picture: Option<PathBuf>,
    /// False when flying back to the grid or list.
    opening: bool,
    from: Bounds<Pixels>,
    /// Stays `None` until the landing spot is known, which is a frame after the page is laid out.
    started: Option<Instant>,
}

impl MusicNav {
    /// With `album`, scrolls to that album's section. With `from_grid`, the picture flies over from
    /// the grid or list, which must be on screen.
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

    /// The picture only flies back if `animate` is set and the picture is on screen.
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

    /// Returns `None` once it has landed.
    pub(super) fn flight_frame(&mut self, now: Instant) -> Option<FlightFrame> {
        let flight = self.flight.as_mut()?;
        let to = if flight.opening {
            self.hero_bounds.get()
        } else {
            self.art_bounds.borrow().get(&flight.key).copied()
        };
        let bounds = match (to, flight.started) {
            // The landing spot isn't laid out yet, so hold at the take-off point.
            (None, _) => {
                flight.started = None;
                flight.from
            }
            // The landing spot is known now, so start the clock.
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

    /// Returns true if the scroll started a fling.
    pub(super) fn scrolled(&mut self, ev: &ScrollEvent) -> bool {
        self.inertia.scroll(ev, Instant::now())
    }

    /// Called on a click, or when inertial scrolling is turned off.
    pub(super) fn stop_fling(&mut self) {
        self.inertia.stop();
    }

    /// Scrolls the artist page or the grid/list, whichever is showing. Returns true while the fling
    /// is still moving.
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
        // Hit the end of the content; nothing left to scroll.
        if to == offset {
            self.inertia.stop();
        }
        self.inertia.flinging()
    }

    /// The bool is true when the flight is heading to the page.
    fn flying(&self) -> Option<(&str, bool)> {
        self.flight.as_ref().map(|f| (f.key.as_str(), f.opening))
    }
}

pub(super) struct FlightFrame {
    pub bounds: Bounds<Pixels>,
    pub picture: Option<PathBuf>,
}

pub(super) struct MusicModel {
    pub config: MusicConfig,
    pub snapshot: Arc<Snapshot>,
    /// Indexes into the snapshot's albums or artists, or into `songs` for the Songs view.
    pub order: Arc<[usize]>,
    /// See [`all_songs`]. Only used by the Songs view.
    pub songs: Arc<[SongRef]>,
    /// `menu_for` is the song whose context menu is open.
    pub playing: Option<PathBuf>,
    pub menu_for: Option<PathBuf>,
    pub selected: Selected,
    pub status: Status,
    /// True when the user hasn't chosen any audio folders yet.
    pub no_folders: bool,
    pub sort_open: bool,
    pub search: SharedString,
    pub search_focus: FocusHandle,
    pub search_focused: bool,
    pub search_field: TextField,
    /// Decides how many grid columns fit.
    pub width: f32,
}

/// The parts of [`MusicNav`] the grid or list needs.
pub(super) struct ItemsNav {
    art_bounds: ArtBounds,
    list_scroll: UniformListScrollHandle,
    list_bar: Bar,
    /// Hidden until the picture flying back to it lands.
    landing: Option<String>,
}

impl MusicNav {
    /// Called when the items change.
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

/// The album's index in the snapshot, then the track's index within that album.
pub(super) type SongRef = (usize, usize);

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
        search_field: search_text_field,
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
                &search_text_field,
                &search_focus,
                search_focused,
                cx,
            ))
        })
        .child(activity(status))
        .child(div().flex_1())
        .child(sort_select(&config, sort_open, cx))
        .map(|d| {
            // The Songs view is always a list, with Play and Shuffle buttons when there's anything
            // to play.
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

/// Case, accents, spaces and punctuation are ignored when matching, so "acdc" finds "AC/DC" and
/// "beatles" finds "The Beatles".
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchBox {
    Music,
    Videos,
}

struct SongList {
    snapshot: Arc<Snapshot>,
    songs: Arc<[SongRef]>,
    /// Indexes into `songs`.
    order: Arc<[usize]>,
    playing: Option<PathBuf>,
    menu_for: Option<PathBuf>,
    selected: Selected,
}

/// Keyed by path.
pub(super) type Selected = Arc<std::collections::HashSet<PathBuf>>;

#[derive(Clone, Copy)]
struct RowState {
    /// True for the song that's playing.
    on: bool,
    menu_open: bool,
    selected: bool,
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
        // Sorted by artist (Blur, Pulp, Supergrass), not by "Various Artists".
        assert_eq!(
            titles(SongSort::Artist),
            ["Girls & Boys", "Tracy Jacks", "Common People", "Alright"]
        );
        // Each album keeps its own track order.
        assert_eq!(
            titles(SongSort::Album),
            ["Common People", "Alright", "Girls & Boys", "Tracy Jacks"]
        );
        assert_eq!(titles(SongSort::RecentlyAdded)[0], "Common People");
        assert_eq!(titles(SongSort::MostPlayed)[0], "Tracy Jacks");
        assert_eq!(titles(SongSort::RecentlyPlayed)[0], "Tracy Jacks");

        // Search matches title, artist or album.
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
        // Midday UTC on 3 March 2020 is that date in every time zone.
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
        // Before the page is laid out, the picture holds where it took off.
        assert_eq!(nav.flight_frame(now).unwrap().bounds, at(0.));
        nav.hero_bounds.set(Some(at(200.)));
        assert_eq!(nav.flight_frame(now).unwrap().bounds, at(0.), "starts now");
        let half = nav.flight_frame(now + FLIGHT / 2).unwrap().bounds;
        assert_eq!(half, at(175.), "most of the way by halfway");
        assert!(nav.flight_frame(now + FLIGHT).is_none(), "landed");

        // Closing flies it back to where it started.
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
