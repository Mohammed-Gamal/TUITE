# TUITE - Tiny Rust Text Editor (TUI + GUI)

A minimal text editor for the terminal (TUI) and desktop (GUI), written in Rust. TUI uses ratatui/crossterm; GUI uses egui/eframe.

## Features
- Open optional file from CLI
- Basic editing: insert, newline, backspace, delete, tab inserts 4 spaces
- Arrow key navigation with scrolling
- Line numbers gutter (toggle with Ctrl-L)
- UTF-8 aware loading with BOM detection; preserves BOM on save
- Save to disk (Ctrl-S) and Save As (Ctrl-Shift-S)
- Rename file in place (F2)
- Goto line (Ctrl-G)
- Simple formatting: trim trailing whitespace, normalize to LF, ensure trailing newline (Ctrl-Alt-F)
- Quit (Ctrl-Q) with unsaved-changes confirmation
- Help overlay (F1)

## Key bindings
- Arrows: Move cursor
- Backspace/Delete: Delete
- Enter: New line
- Tab: Insert 4 spaces
- Ctrl-S: Save (writes to provided file or `untitled.txt` in CWD)
- Ctrl-Shift-S: Save As (opens a mini command line at the bottom)
- F2: Rename file (edits filename; Enter to confirm)
- Ctrl-G: Goto line
- Ctrl-L: Toggle line numbers
- Ctrl-Alt-F: Format buffer (trim trailing spaces, LF line endings, newline at EOF)
- Ctrl-Q: Quit (press twice if there are unsaved changes)
- F1: Toggle help

## Build and run
```bash
# build both binaries
cargo build

# TUI: run empty buffer
cargo run --bin tuite-tui

# TUI: run with a file
cargo run --bin tuite-tui -- path/to/file.txt

# TUI help
cargo run --bin tuite-tui -- -h

# GUI: run (optional file path as first arg)
cargo run --bin tuite-gui -- path/to/file.txt
```

When Save As / Rename / Goto prompts are open, type the value and press Enter to apply or Esc to cancel.

## Architecture
The core editor logic now lives in the library crate (`src/lib.rs`) and is shared by both binaries. TUI uses `ratatui` for rendering and `crossterm` for input; GUI uses `egui` and a simplistic bridge that mirrors the buffer into a `TextEdit` widget. For details on the core modules (editor, ui, input, search, commands) see [ARCHITECTURE.md](ARCHITECTURE.md).

### Parallel search (optional)
Enable the `parallel-search` Cargo feature to scan the document in parallel (line-granular, safe for UTF-8):

```bash
cargo run --bin tuite-gui --features parallel-search
```

Note: parallel search splits on lines; queries spanning newlines are not matched in parallel mode.
