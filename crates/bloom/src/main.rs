mod album_art;
mod audio_cd;
mod audio_files;
mod bdplus;
mod cd_waveforms;
mod config;
mod desktop;
mod desktop_prefs;
mod disc_probe;
mod drive_probe;
mod drives;
mod file_trash;
mod flatpak;
mod gnudb;
mod history;
mod intros;
mod key_input;
mod keys;
mod library;
mod makemkv;
mod mmbd;
mod notifications;
mod opensubtitles;
mod other_players;
mod play_stats;
mod playlists;
mod queues;
mod regions;
mod screenshot;
mod scrobble;
mod session;
mod subtitles;
mod tags;
mod theaudiodb;
mod thumbnails;
mod tray;
mod ui;
mod updates;
mod user_chapters;
mod video_files;
mod video_frames;
mod videos;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

/// Bloom's application ID: its desktop entry, icons and windows are named
/// after it.
pub const APP_ID: &str = "uk.co.evomark.bloom";

// Interface text, from `locales/app.yml`. Text missing in the chosen
// language falls back to British English.
rust_i18n::i18n!("locales", fallback = "en-GB");

/// Bloom — Blu-ray / UHD Blu-ray player.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// Disc device (e.g. /dev/sr0), ISO image, folder containing BDMV/, or a
    /// video file (MKV, MP4…).
    pub source: Option<PathBuf>,

    /// libaacs KEYDB.cfg to use (overrides the config file).
    #[arg(long, value_name = "PATH")]
    pub keydb: Option<PathBuf>,

    /// Start at this title instead of First Play (0 = Top Menu).
    #[arg(long)]
    pub title: Option<u32>,

    /// Alternative config file.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Start with "Open Disc": the discs in this computer's drives.
    #[arg(long, conflicts_with = "source")]
    pub open_disc: bool,

    /// Quit Bloom if it's running (in the tray too), then exit.
    #[arg(long, conflicts_with_all = ["source", "open_disc"])]
    pub quit: bool,
}

fn main() -> Result<()> {
    // In a Flatpak sandbox, the first time: settings from a Bloom installed
    // outside it.
    flatpak::import_native_settings();
    // Before anything else: changes the environment (needs a single thread).
    bdplus::register_search_path();
    // SAFETY: still single-threaded.
    let java = unsafe { bloom_disc::java::prefer_compatible_java() };
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    if let Some(java) = java {
        tracing::info!(home = %java.home.display(), version = java.version, "Java for disc menus");
    }

    let cli = Cli::parse();
    if cli.quit {
        match desktop::quit_running() {
            Ok(0) => tracing::info!("Bloom isn't running"),
            Ok(n) => tracing::info!(n, "asked Bloom to quit"),
            Err(e) => anyhow::bail!("can't reach Bloom: {e}"),
        }
        return Ok(());
    }
    // Launched again (e.g. while in the tray): the running Bloom shows its
    // window and takes this command line instead.
    let launch = desktop::Launch {
        source: cli.source.clone(),
        title: cli.title,
        open_disc: cli.open_disc,
    };
    if desktop::hand_over(&launch) {
        tracing::info!("Bloom is already running: handed over to it");
        return Ok(());
    }
    let mut config = Config::load(cli.config.as_deref())?;
    if cli.keydb.is_some() {
        config.keydb = cli.keydb.clone();
    }
    // SAFETY: still single-threaded (nothing above starts a thread).
    unsafe { mmbd::init(config.decryption) };
    rust_i18n::set_locale(config.general.language.code());

    ui::run(config, cli);
    Ok(())
}

#[cfg(test)]
mod tests {
    use rust_i18n::t;

    #[test]
    fn translations() {
        // British English is the source text.
        assert_eq!(
            t!("about.crate.serde", locale = "en-GB"),
            "Settings serialisation"
        );
        // US English overrides only where it differs...
        assert_eq!(
            t!("about.crate.serde", locale = "en-US"),
            "Settings serialization"
        );
        // ...and falls back to British English everywhere else.
        assert_eq!(t!("quick.open_folder", locale = "en-US"), "Open Folder");
        // A key can also prefix others ("settings.theme" / "settings.theme.dark").
        assert_eq!(t!("settings.theme", locale = "en-GB"), "Theme");
        assert_eq!(t!("settings.theme.dark", locale = "en-GB"), "Dark");
        // Fill the placeholders from i18n
        assert_eq!(
            t!(
                "start.many_discs",
                locale = "en-GB",
                folder = "Box Set",
                count = 5
            ),
            "Box Set contains 5 discs"
        );
    }
}
