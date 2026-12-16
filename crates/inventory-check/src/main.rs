//! `inventory-check`: repeatable counts behind docs/INVENTUR.md.
//!
//! `assets`: every file of the packs and the loose `GameData` folder, grouped by type and environment,
//! with the share the client actually opened (access logs written with `TMF_PAK_TRACE`, see tmf-pak).
//! `audio-probe`: opens what the audio engine loads per environment (automated client runs never open
//! the sound device, so the loaders are called directly); run it with `TMF_PAK_TRACE` set.
//! `blocks`: block types per environment against the render scene dumps of the official campaigns.

mod assets;
mod blocks;
mod frames;
mod options;

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Counts of the game data and of its use by the client (docs/INVENTUR.md)")]
struct Cli {
    /// Folder with the .pak files (default: tmf-paths discovery, TMF_PACKS)
    #[arg(long, global = true)]
    packs: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Files by type and environment; `--trace` files mark what was read
    Assets {
        #[arg(long)]
        trace: Vec<PathBuf>,
        /// scene-dump CSVs: block definitions of drawn blocks count as roots for the reference closure
        #[arg(long)]
        csv: Vec<PathBuf>,
        /// Write the raw list (tab separated, one file per line) here; never into the repo
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Load sounds and music of every environment through the audio crate (for the trace)
    AudioProbe,
    /// Menu frame ids (files from `menu-dump ... --layout`) against frame names in our sources
    Frames {
        /// One id per line, `frame Some("Id")` already stripped (see scripts/inventur.ps1)
        #[arg(long)]
        list: Vec<PathBuf>,
        /// Source folders to search for the quoted ids
        #[arg(long)]
        src: Vec<PathBuf>,
    },
    /// Original options (reflection classes) against our settings fields
    Options {
        /// `trackmania-internals/data/reflection/tmnf_classes.json` (checks the names)
        #[arg(long)]
        reflection: Option<PathBuf>,
        /// `crates/tmf-ui/src/settings.rs` (checks our field table)
        #[arg(long)]
        settings_src: Option<PathBuf>,
    },
    /// Block types per environment, joined with `scene-dump --diag` output of the official tracks
    Blocks {
        /// CSV written by `scene-dump` (column `block`), repeatable
        #[arg(long)]
        csv: Vec<PathBuf>,
        /// Text output of `scene-dump --diag` (lines `diag <code>: <message>`), repeatable
        #[arg(long)]
        diag: Vec<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Cmd::Frames { list, src } = &cli.cmd {
        return frames::run(list, src);
    }
    if let Cmd::Options { reflection, settings_src } = &cli.cmd {
        return options::run(reflection.as_deref(), settings_src.as_deref());
    }
    let packs = tmf_paths::find_packs(cli.packs.as_deref()).context("Packs folder not found (--packs or TMF_PACKS)")?;
    let set = tmf_pak::PackSet::open(&packs).with_context(|| format!("open paks in {}", packs.display()))?;
    match cli.cmd {
        Cmd::Assets { trace, csv, out } => assets::run(&set, &trace, &csv, out.as_deref()),
        Cmd::Options { .. } | Cmd::Frames { .. } => Ok(()),
        Cmd::AudioProbe => assets::audio_probe(&set),
        Cmd::Blocks { csv, diag, out } => blocks::run(&set, &csv, &diag, out.as_deref()),
    }
}
