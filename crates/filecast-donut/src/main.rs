mod app;
mod renderer;
mod wayland;
mod x11;

use anyhow::{Context, Result};
use app::{DonutSelection, DonutState};
use clap::{Parser, ValueEnum};
use filecast_core::config::Config;
use renderer::DonutRenderer;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Backend {
    Auto,
    Wayland,
    X11,
}

#[derive(Parser)]
#[command(
    name = "filecast-donut",
    version,
    about = "Ultra-lightweight CPU-rendered radial donut menu for FileCast"
)]
struct Cli {
    /// Path to a custom config.toml
    #[arg(long)]
    config: Option<PathBuf>,

    /// Files to show conversion targets for (click/selection mode)
    #[arg(long, num_args = 1..)]
    files: Vec<PathBuf>,

    /// Start in drag-and-drop mode (waits for dropped files)
    #[arg(long)]
    drag: bool,

    /// Display backend
    #[arg(long, value_enum, default_value = "auto")]
    backend: Backend,

    /// Render the donut directly to a PNG file and exit (no window opened)
    #[arg(long)]
    snapshot: Option<PathBuf>,

    /// Simulate hovering slice index N (useful with --snapshot)
    #[arg(long)]
    hover_slice: Option<usize>,

    /// Flip to back face before rendering (useful with --snapshot)
    #[arg(long)]
    back: bool,

    /// Print selection result as JSON
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = Config::load_or_default(cli.config.as_deref())
        .context("failed to load FileCast configuration")?;

    let mut state = DonutState::new(cfg, cli.files, cli.drag);
    if cli.back {
        state.config.general.reduce_motion = true;
        state.flip_face();
    }
    if let Some(idx) = cli.hover_slice {
        state.hovered = filecast_core::donut_math::HitZone::Slice(idx);
    }

    let renderer = DonutRenderer::new();

    if let Some(path) = cli.snapshot {
        let pixmap = renderer.render(&state, 1.0);
        pixmap
            .save_png(&path)
            .with_context(|| format!("failed to write snapshot {}", path.display()))?;
        println!("Saved snapshot: {} ({}x{})", path.display(), pixmap.width(), pixmap.height());
        return Ok(());
    }

    let selection: DonutSelection = match cli.backend {
        Backend::Wayland => wayland::run(state, renderer)?,
        Backend::X11 => x11::run(state, renderer)?,
        Backend::Auto => {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                wayland::run(state, renderer)?
            } else {
                x11::run(state, renderer)?
            }
        }
    };

    if cli.json {
        println!("{}", serde_json::to_string(&selection)?);
    } else if selection.cancelled {
        println!("cancelled");
    } else {
        println!(
            "{} -> {}",
            selection.preset_id.unwrap_or_default(),
            selection.target_format.unwrap_or_default()
        );
    }

    Ok(())
}
