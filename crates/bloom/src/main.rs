mod bdplus;
mod config;
mod history;
mod keys;
mod opensubtitles;
mod screenshot;
mod session;
mod subtitles;
mod thumbnails;
mod ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

/// Bloom — Blu-ray / UHD Blu-ray player.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// Disc device (e.g. /dev/sr0), ISO image, or folder containing BDMV/.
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
}

fn main() -> Result<()> {
    // Before anything else: changes the environment (needs a single thread).
    bdplus::register_search_path();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cli = Cli::parse();
    let mut config = Config::load(cli.config.as_deref())?;
    if cli.keydb.is_some() {
        config.keydb = cli.keydb.clone();
    }

    ui::run(config, cli);
    Ok(())
}
