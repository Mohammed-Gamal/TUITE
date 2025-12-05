//! TUITE TUI entry point. Delegates to library modules for core logic.

use anyhow::Result; // error handling
use clap::Parser; // CLI argument parsing
use std::path::PathBuf; // file paths handling
use tuite::editor::Editor; // text editor core from library
use tuite::input; // TUI input loop

#[derive(Parser, Debug)]
#[command(name = "TUITE", version, about = "A tiny Rust TUI text editor")]
struct Cli {
  /// Optional file to open at startup
  file: Option<PathBuf>,
}

fn main() -> Result<()> {
  let cli = Cli::parse(); // Parse CLI args
  let ed = Editor::open(cli.file)?; // Initialize editor with file
  input::run(ed) // Start input event loop
}
