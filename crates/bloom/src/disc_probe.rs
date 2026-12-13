//! What's on a disc, for the "Open Disc" list: its title and artwork (from
//! the disc library metadata), the main feature's length, video, audio and
//! subtitles, how its menus work and whether it can be decrypted.
//!
//! Probing opens the disc with libbluray (reading its index, playlists and
//! AACS keys): a few seconds on a physical drive, so it runs off the UI
//! thread and the result is cached per disc.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bloom_disc::{AudioTrack, Disc, PlayerSettings, VideoTrack};

/// A disc in a drive, described for display.
#[derive(Debug, Clone)]
pub struct DiscSummary {
    /// The disc's own title (metadata, then libbluray's disc name), if any.
    pub title: Option<String>,
    /// `(set number, discs in set)`, e.g. disc 1 of 2.
    pub set: Option<(u8, u8)>,
    /// Cover artwork from the disc, decoded (BGRA, as gpui draws it).
    pub artwork: Option<Arc<gpui::RenderImage>>,
    /// libbluray's disc name and UDF volume id, as the history records them.
    pub history_names: Vec<String>,
    pub uhd: bool,
    /// A DVD (not a Blu-ray): `decryption` is its CSS encryption, with
    /// `NoLibrary` meaning libdvdcss isn't installed.
    pub dvd: bool,
    pub content_3d: bool,
    pub main: Option<MainTitle>,
    /// Titles worth listing (libbluray's "relevant" playlists).
    pub title_count: usize,
    pub menus: Menus,
    pub decryption: Decryption,
    /// The AACS Disc ID as `KEYDB.cfg` writes it (`0x` and 40 hex digits),
    /// for encrypted discs: what a key database entry is looked up by.
    pub disc_id: Option<String>,
    /// The disc uses BD+, which libbdplus can't handle here.
    pub bdplus_unsupported: bool,
}

/// The main feature.
#[derive(Debug, Clone)]
pub struct MainTitle {
    /// Its `xxxxx.mpls` number.
    pub playlist: u32,
    pub duration: Duration,
    pub chapters: usize,
    pub video: Option<VideoTrack>,
    pub audio: Vec<AudioTrack>,
    /// Subtitle languages (ISO 639-2), in disc order, without repeats.
    pub subtitles: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menus {
    /// No menus at all: titles only.
    None,
    /// Standard (HDMV) menus.
    Standard,
    /// Java (BD-J) menus; `java` is whether a Java runtime was found.
    Java { java: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decryption {
    /// Not encrypted.
    None,
    /// Encrypted, and the keys work.
    Ready,
    /// Encrypted, but libaacs isn't installed.
    NoLibrary,
    /// Encrypted, and no working key was found (libbluray's AACS error code).
    NoKeys(i32),
}

/// Decode JPEG / PNG artwork here (off the UI thread) into a texture gpui
/// can draw straight away.
fn decode_artwork(bytes: &[u8]) -> Option<Arc<gpui::RenderImage>> {
    let decoded = image::load_from_memory(bytes)
        .inspect_err(|e| tracing::debug!(error = %e, "disc artwork not decoded"))
        .ok()?;
    let mut pixels = decoded.into_rgba8();
    // gpui expects BGRA.
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        pixels,
    )])))
}

/// Read what's on the disc at `source`. Blocks for a few seconds.
pub fn probe(
    source: &Path,
    keydb: Option<&Path>,
    settings: &PlayerSettings,
) -> Result<DiscSummary, String> {
    if bloom_dvd::is_dvd(source) {
        return probe_dvd(source);
    }
    let mut disc = Disc::open(source, keydb).map_err(|e| e.to_string())?;
    // The metadata comes in the menu language.
    if let Err(e) = disc.apply_settings(settings, None) {
        tracing::debug!(error = %e, "probe: player settings not applied");
    }
    let info = disc.info();

    let meta = disc.meta();
    // Discs often leave the sizes out (or give nonsense), so take the
    // biggest file: the large artwork, not its thumbnail.
    let artwork = meta
        .iter()
        .flat_map(|m| &m.thumbnails)
        .filter_map(|t| disc.meta_file(&t.path))
        .max_by_key(Vec::len)
        .and_then(|bytes| decode_artwork(&bytes));
    let set = meta
        .as_ref()
        .filter(|m| m.num_sets > 1 && m.set_number > 0)
        .map(|m| (m.set_number, m.num_sets));
    let title = meta
        .as_ref()
        .and_then(|m| m.name.clone())
        .or_else(|| info.disc_name.clone());

    let title_count = disc
        .titles(bloom_disc::TitleFilter::Relevant, Duration::from_secs(60))
        .len();
    let main = disc.main_title().map(|t| {
        let videos = disc.video_tracks(t.playlist, 0);
        let mut subtitles: Vec<String> = Vec::new();
        for s in disc.subtitle_tracks(t.playlist, 0) {
            if !subtitles.contains(&s.language) {
                subtitles.push(s.language);
            }
        }
        (
            MainTitle {
                playlist: t.playlist,
                duration: t.duration,
                chapters: t.chapters.len(),
                video: videos.first().cloned(),
                audio: disc.audio_tracks(t.playlist, 0),
                subtitles,
            },
            videos,
        )
    });
    let uhd = info.uhd
        || main
            .as_ref()
            .is_some_and(|(_, v)| v.first().is_some_and(VideoTrack::is_uhd));

    let menus = if info.no_menu_support || (!info.first_play_supported && !info.top_menu_supported)
    {
        Menus::None
    } else if info.bdj_detected {
        Menus::Java {
            java: info.bdj_handled,
        }
    } else {
        Menus::Standard
    };
    let decryption = if !info.aacs.detected {
        Decryption::None
    } else if info.aacs.handled {
        Decryption::Ready
    } else if !info.aacs.library_found {
        Decryption::NoLibrary
    } else {
        Decryption::NoKeys(info.aacs_error_code)
    };

    let disc_id = if info.aacs.detected {
        disc.aacs_disc_id().map(|id| {
            let hex: String = id.iter().map(|b| format!("{b:02X}")).collect();
            format!("0x{hex}")
        })
    } else {
        None
    };

    Ok(DiscSummary {
        title,
        set,
        artwork,
        history_names: [info.disc_name.clone(), info.udf_volume_id.clone()]
            .into_iter()
            .flatten()
            .collect(),
        uhd,
        dvd: false,
        content_3d: info.content_3d,
        main: main.map(|(m, _)| m),
        title_count,
        menus,
        decryption,
        disc_id,
        bdplus_unsupported: !info.bdplus.playable(),
    })
}

/// What's on a DVD: its titles (the longest taken for the film) and that
/// title's streams. libdvdnav reads only the discs' information files, so
/// this works on an encrypted disc without libdvdcss too.
fn probe_dvd(source: &Path) -> Result<DiscSummary, String> {
    let mut dvd = bloom_dvd::Dvd::open(source).map_err(|e| e.to_string())?;
    let titles = dvd.titles();
    let label = dvd.title_string();
    let main = titles.iter().max_by_key(|t| t.duration).map(|t| {
        // The streams are the title set's: enter it (nothing's played yet).
        if let Err(e) = dvd.play_title(t.number) {
            tracing::debug!(error = %e, "probe: couldn't enter the main title");
        }
        let streams = bloom_engine::dvd_streams(&dvd);
        let mut subtitles: Vec<String> = Vec::new();
        for s in streams.subtitles {
            if !subtitles.contains(&s.language) {
                subtitles.push(s.language);
            }
        }
        MainTitle {
            playlist: t.number,
            duration: t.duration,
            chapters: t.chapters.len(),
            video: streams.video.first().cloned(),
            audio: streams.audio,
            subtitles,
        }
    });
    let decryption = match bloom_dvd::css_protected(source) {
        Some(true) if bloom_dvd::css_available() => Decryption::Ready,
        Some(true) => Decryption::NoLibrary,
        _ => Decryption::None,
    };
    Ok(DiscSummary {
        title: label.as_deref().map(crate::drives::title_case),
        set: None,
        artwork: None,
        // The history has the name the player gives it (title case).
        history_names: label
            .iter()
            .flat_map(|l| [l.clone(), crate::drives::title_case(l)])
            .collect(),
        uhd: false,
        dvd: true,
        content_3d: false,
        main,
        title_count: titles
            .iter()
            .filter(|t| t.duration >= Duration::from_secs(60))
            .count()
            .max(1),
        menus: Menus::Standard,
        decryption,
        disc_id: None,
        bdplus_unsupported: false,
    })
}
