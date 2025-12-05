//! Core editor model: buffer, cursor, editing operations, formatting, undo/redo.

use std::{
  cmp::min, // minimum function
  env,
  fs,                    // environment/filesystem access
  path::{Path, PathBuf}, // file paths types
};

use anyhow::{Context, Result}; // error handling with content
use arboard::Clipboard; // system clipboard access
use ropey::Rope; // rope data structure for efficient text buffer

use crate::commands::{CommandKind, CommandState}; // command types module
use crate::search::{find_next_cached, find_prev_cached}; // search functions module

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
// line ending styles
pub enum LineEndings {
  #[default]
  LF, // Unix (LF = \n)
  CRLF, // Windows (CRLF = \r\n)
}

#[derive(Clone, Debug)]
// editing operations for undo/redo
pub enum EditOp {
  InsertStr { idx: usize, text: String }, // insert text at character index
  RemoveStr { idx: usize, text: String }, // remove text at character index (stores removed text for undo)
}

#[derive(Clone, Debug)]
// Groups multiple EditOps into a single undoable action
pub struct Action {
  pub ops: Vec<EditOp>,
  pub before_cursor: (usize, usize), // Stores cursor position before/after the action (line, column)
  pub after_cursor: (usize, usize),
}

/// Central editor state. Rendering / input code reads & mutates this.
#[derive(Default)]
pub struct Editor {
  pub rope: Rope,                      // text buffer as a rope data structure
  pub file_path: Option<PathBuf>,      // path of the opened file
  pub cursor_line: usize,              // cursor line index
  pub cursor_col: usize,               // cursor column index
  pub scroll_line: usize,              // topmost visible line index
  pub scroll_col: usize,               // leftmost visible column index
  pub dirty: bool,                     // whether buffer has unsaved changes
  pub status: String,                  // status message
  pub help_visible: bool,              // whether help screen is shown
  pub confirm_quit: bool,              // whether quit confirmation is active
  pub view_height: usize,              // height of the text view area
  pub view_width: usize,               // width of the text view area
  pub show_line_numbers: bool,         // whether line numbers are shown
  pub gutter_width: usize,             // width of the line number gutter
  pub soft_wrap: bool,                 // whether soft wrapping is enabled
  pub tab_width: usize,                // number of spaces per tab
  pub encoding_label: String,          // label of current file encoding
  pub had_bom: bool,                   // whether file had BOM on load
  pub line_endings: LineEndings,       // line ending style
  pub command: Option<CommandState>,   // active command prompt state
  pub selection_anchor: Option<usize>, // selection anchor character index
  pub selection_cursor: Option<usize>, // selection cursor character index
  pub clipboard: String,               // internal clipboard text
  pub undo_stack: Vec<Action>,         // undo history stack
  pub redo_stack: Vec<Action>,         // redo history stack
  pub last_query: String,              // last search query
  pub search_cache: Option<String>,    // cached full document string for searching
  pub search_cache_dirty: bool,        // whether search cache needs refreshing
}

impl Editor {
  pub fn open(file: Option<PathBuf>) -> Result<Self> {
    // Create new editor with default settings (inline overrides)
    let mut ed = Editor {
      show_line_numbers: true,
      encoding_label: "UTF-8".into(),
      tab_width: 4,
      soft_wrap: false,
      line_endings: LineEndings::LF,
      ..Default::default()
    };

    if let Some(path) = file {
      // If a file path was provided and the file exists...
      if path.exists() {
        // Read entire file as bytes, add error context
        let bytes =
          fs::read(&path).with_context(|| format!("Failed to read {}", path.display()))?;

        // Check for UTF-8 BOM (bytes EF BB BF at start)
        // These bytes indicate the file is encoded in UTF-8 with a BOM
        // BOM (Byte Order Mark) is a Unicode character used to signal the endianness (byte order) of a text file or stream
        let (slice, had_bom) = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
          (&bytes[3..], true) // skip first 3 bytes
        } else {
          (&bytes[..], false)
        };
        ed.had_bom = had_bom;

        // Try to parse bytes as valid UTF-8 string
        let content = match String::from_utf8(slice.to_vec()) {
          Ok(s) => {
            // If successful, use the valid UTF-8 string
            ed.encoding_label = if had_bom {
              "UTF-8 (BOM)".into()
            } else {
              "UTF-8".into()
            };
            s
          }
          Err(_) => {
            // If failed, use lossy conversion (replaces invalid bytes with �) and mark as lossy
            ed.encoding_label = if had_bom {
              "UTF-8 (BOM, lossy)".into()
            } else {
              "UTF-8 (lossy)".into()
            };
            String::from_utf8_lossy(slice).to_string()
          }
        };

        // Detect Windows line endings in content
        if content.contains("\r\n") {
          ed.line_endings = LineEndings::CRLF;
        }

        // Convert all CRLF to LF and load into rope (rope uses LF internally)
        ed.rope = Rope::from_str(&content.replace("\r\n", "\n"));
      } else {
        // If file doesn't exist, create empty buffer
        ed.rope = Rope::from_str("");
      }
      // Save file path in editor state
      ed.file_path = Some(path);
    } else {
      // No file provided: start with empty buffer
      ed.rope = Rope::from_str("");
    }

    ed.status = "Ctrl-S to save, Ctrl-Q to quit, F1 for help".into(); // Set initial status message
    ed.search_cache_dirty = true; // Mark search cache as needing refresh
    Ok(ed) // Return editor
  }

  // settings persistence removed
  pub fn save(&mut self) -> Result<()> {
    // If editor has an associated file path...
    if let Some(path) = self.file_path.clone() {
      // Convert rope to string (internal format uses LF)
      let mut content = self.rope.to_string();

      // If Windows mode, convert LF to CRLF
      if let LineEndings::CRLF = self.line_endings {
        content = content.replace('\n', "\r\n");
      }

      // Convert string to bytes
      let mut bytes = content.into_bytes();

      // If BOM should be included, prepend the 3-byte UTF-8 BOM
      if self.had_bom {
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.append(&mut bytes);
        fs::write(&path, with_bom)
          .with_context(|| format!("Failed to write {}", path.display()))?;
      } else {
        // Otherwise write bytes directly
        fs::write(&path, bytes).with_context(|| format!("Failed to write {}", path.display()))?;
      }

      // Mark as not dirty (saved)
      self.dirty = false;

      // Extract just the filename from the path
      let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");

      // Update status message
      self.status = format!("Saved {}", name);
    } else {
      // No file path set: save to untitled.txt in current directory
      let mut default = env::current_dir().unwrap_or_default();
      default.push("untitled.txt");

      // Same conversion and write process as above
      let mut content = self.rope.to_string();
      if let LineEndings::CRLF = self.line_endings {
        content = content.replace('\n', "\r\n");
      }
      let bytes = content.into_bytes();
      fs::write(&default, bytes)
        .with_context(|| format!("Failed to write {}", default.display()))?;

      // Remember the path for future saves
      self.file_path = Some(default.clone());
      self.dirty = false; // Mark as not dirty (saved)
      let name = default.file_name().and_then(|s| s.to_str()).unwrap_or(""); // Extract just the filename from the path
      self.status = format!("Saved {}", name); // Update status message
    }
    Ok(()) // Return success
  }

  pub fn cursor_char_idx(&self) -> usize {
    // Clamp cursor line to valid range (prevent overflow)
    let line = self
      .cursor_line
      .min(self.rope.len_lines().saturating_sub(1));

    // Get character index of line start (rope tracks this efficiently)
    let line_start = self.rope.line_to_char(line);

    // Clamp column to line length
    let col = self.cursor_col.min(self.rope.line(line).len_chars());

    // Return absolute character index in document
    line_start + col
  }

  pub fn set_cursor_from_char_idx(&mut self, idx: usize) {
    // Clamp idx to valid document range/bounds
    let total_chars = self.rope.len_chars();
    let idx = idx.min(total_chars);

    // Convert character index to line number
    let line = self.rope.char_to_line(idx);
    let line_start = self.rope.line_to_char(line);

    // Calculate column as offset from line start
    let col = idx - line_start;

    // Update cursor position
    self.cursor_line = line;
    self.cursor_col = col;
  }

  // If both anchor and cursor are set and different, return normalized range (start, end)
  // Otherwise no selection exists
  pub fn selection_range(&self) -> Option<(usize, usize)> {
    match (self.selection_anchor, self.selection_cursor) {
      (Some(a), Some(b)) if a != b => Some((min(a, b), a.max(b))),
      _ => None,
    }
  }

  // Remove selection by clearing both endpoints
  pub fn clear_selection(&mut self) {
    self.selection_anchor = None;
    self.selection_cursor = None;
  }

  pub fn push_action(&mut self, action: Action) {
    // Add action to undo stack
    self.undo_stack.push(action);

    // Clear redo stack (any new edit invalidates redo history)
    self.redo_stack.clear();

    // Limit undo stack to 1024 actions (remove oldest)
    if self.undo_stack.len() > 1024 {
      self.undo_stack.remove(0);
    }
  }

  pub fn apply_editop(&mut self, op: &EditOp) {
    // Execute an edit operation on the rope buffer
    match op {
      EditOp::InsertStr { idx, text } => self.rope.insert(*idx, text), // Insert: add text at index
      EditOp::RemoveStr { idx, text } => self.rope.remove(*idx..(*idx + text.chars().count())), // Remove: delete range (use text length to calculate end)
    }
  }

  pub fn inverse_editop(op: &EditOp) -> EditOp {
    // Create opposite operation for undo
    // Insert becomes Remove, Remove becomes Insert
    match op {
      EditOp::InsertStr { idx, text } => EditOp::RemoveStr {
        idx: *idx,
        text: text.clone(),
      },
      EditOp::RemoveStr { idx, text } => EditOp::InsertStr {
        idx: *idx,
        text: text.clone(),
      },
    }
  }

  pub fn undo(&mut self) {
    // Pop most recent action from undo stack
    if let Some(action) = self.undo_stack.pop() {
      // Apply inverse of each operation in reverse order
      for op in action.ops.iter().rev() {
        let inv = Editor::inverse_editop(op);
        self.apply_editop(&inv);
      }

      // Restore cursor to position before the action
      self.cursor_line = action.before_cursor.0;
      self.cursor_col = action.before_cursor.1;

      // Ensure cursor is visible after undo
      self.ensure_cursor_visible();

      self.redo_stack.push(action); // // Push action to redo stack (can be redone)
      self.dirty = true; // mark as dirty
      self.status = "Undo".into(); // update status
    } else {
      self.status = "Nothing to undo".into();
    }
  }

  pub fn redo(&mut self) {
    if let Some(action) = self.redo_stack.pop() {
      for op in action.ops.iter() {
        self.apply_editop(op);
      }
      self.cursor_line = action.after_cursor.0;
      self.cursor_col = action.after_cursor.1;
      self.ensure_cursor_visible();
      self.undo_stack.push(action);
      self.dirty = true;
      self.status = "Redo".into();
    } else {
      self.status = "Nothing to redo".into();
    }
  }

  pub fn insert_text(&mut self, text: &str) {
    self.search_cache_dirty = true; // content changed, invalidate search cache
    self.clear_selection_if_any_delete();
    let before = (self.cursor_line, self.cursor_col);
    let idx = self.cursor_char_idx();
    self.rope.insert(idx, text);
    self.search_cache_dirty = true;
    let after_idx = idx + text.chars().count();
    self.set_cursor_from_char_idx(after_idx);
    self.push_action(Action {
      ops: vec![EditOp::InsertStr {
        idx,
        text: text.to_string(),
      }],
      before_cursor: before,
      after_cursor: (self.cursor_line, self.cursor_col),
    });
    self.dirty = true;
    self.search_cache_dirty = true; // content changed, invalidate search cache
  }

  pub fn clear_selection_if_any_delete(&mut self) {
    if let Some((start, end)) = self.selection_range() {
      let before = (self.cursor_line, self.cursor_col);
      let removed = self.rope.slice(start..end).to_string();
      self.rope.remove(start..end);
      self.set_cursor_from_char_idx(start);
      self.push_action(Action {
        ops: vec![EditOp::RemoveStr {
          idx: start,
          text: removed,
        }],
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.clear_selection();
    }
  }

  pub fn insert_char(&mut self, ch: char) {
    let s = ch.to_string();
    self.insert_text(&s);
  }

  pub fn insert_newline(&mut self) {
    self.insert_char('\n');
  }

  pub fn backspace(&mut self) {
    if self.selection_range().is_some() {
      self.clear_selection_if_any_delete();
      self.dirty = true;
      return;
    }
    if self.cursor_col > 0 || self.cursor_line > 0 {
      let before = (self.cursor_line, self.cursor_col);
      let idx = self.cursor_char_idx();
      let del_start = idx.saturating_sub(1);
      let ch = self.rope.slice(del_start..idx).to_string();
      self.rope.remove(del_start..idx);
      self.search_cache_dirty = true;
      self.set_cursor_from_char_idx(del_start);
      self.push_action(Action {
        ops: vec![EditOp::RemoveStr {
          idx: del_start,
          text: ch.clone(),
        }],
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.dirty = true;
    }
  }

  pub fn delete(&mut self) {
    if self.selection_range().is_some() {
      self.clear_selection_if_any_delete();
      self.dirty = true;
      return;
    }
    let idx = self.cursor_char_idx();
    if idx < self.rope.len_chars() {
      let before = (self.cursor_line, self.cursor_col);
      let next_idx = idx + 1;
      let ch = self.rope.slice(idx..next_idx).to_string();
      self.rope.remove(idx..next_idx);
      self.search_cache_dirty = true;
      self.push_action(Action {
        ops: vec![EditOp::RemoveStr { idx, text: ch }],
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.dirty = true;
    }
  }

  pub fn copy_selection(&mut self) {
    if let Some((start, end)) = self.selection_range() {
      self.clipboard = self.rope.slice(start..end).to_string();
      if let Err(e) = set_system_clipboard(&self.clipboard) {
        self.status = format!("Copied (system failed: {e})");
      }
      self.status = format!("Copied {} chars", self.clipboard.chars().count());
    } else {
      self.status = "Nothing selected".into();
    }
  }

  pub fn cut_selection(&mut self) {
    if let Some((start, end)) = self.selection_range() {
      self.clipboard = self.rope.slice(start..end).to_string();
      let before = (self.cursor_line, self.cursor_col);
      self.rope.remove(start..end);
      self.search_cache_dirty = true;
      self.set_cursor_from_char_idx(start);
      self.push_action(Action {
        ops: vec![EditOp::RemoveStr {
          idx: start,
          text: self.clipboard.clone(),
        }],
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.clear_selection();
      self.dirty = true;
      self.status = "Cut selection".into();
    } else {
      self.status = "Nothing selected".into();
    }
  }

  pub fn paste_clipboard(&mut self) {
    if let Ok(sys) = get_system_clipboard() {
      if !sys.is_empty() {
        self.clipboard = sys;
      }
    }
    if self.clipboard.is_empty() {
      self.status = "Clipboard empty".into();
      return;
    }
    let before = (self.cursor_line, self.cursor_col);
    let idx = self.cursor_char_idx();
    self.rope.insert(idx, &self.clipboard);
    self.search_cache_dirty = true;
    let after_idx = idx + self.clipboard.chars().count();
    self.set_cursor_from_char_idx(after_idx);
    self.push_action(Action {
      ops: vec![EditOp::InsertStr {
        idx,
        text: self.clipboard.clone(),
      }],
      before_cursor: before,
      after_cursor: (self.cursor_line, self.cursor_col),
    });
    self.dirty = true;
    self.status = "Pasted".into();
    self.ensure_cursor_visible();
  }

  pub fn move_left(&mut self) {
    if self.cursor_col > 0 {
      self.cursor_col -= 1;
    } else if self.cursor_line > 0 {
      self.cursor_line -= 1;
      self.cursor_col = self.rope.line(self.cursor_line).len_chars();
    }
    self.ensure_cursor_visible();
  }

  pub fn move_right(&mut self) {
    let line_len = self.rope.line(self.cursor_line).len_chars();
    if self.cursor_col < line_len {
      self.cursor_col += 1;
    } else if self.cursor_line + 1 < self.rope.len_lines() {
      self.cursor_line += 1;
      self.cursor_col = 0;
    }
    self.ensure_cursor_visible();
  }

  pub fn move_up(&mut self) {
    if self.cursor_line > 0 {
      self.cursor_line -= 1;
      self.cursor_col = min(
        self.cursor_col,
        self.rope.line(self.cursor_line).len_chars(),
      );
    }
    self.ensure_cursor_visible();
  }

  pub fn move_down(&mut self) {
    if self.cursor_line + 1 < self.rope.len_lines() {
      self.cursor_line += 1;
      self.cursor_col = min(
        self.cursor_col,
        self.rope.line(self.cursor_line).len_chars(),
      );
    }
    self.ensure_cursor_visible();
  }

  pub fn ensure_cursor_visible(&mut self) {
    let margin = 2usize;
    let vh = self.view_height.max(1);
    let vw = self.view_width.max(1);
    if self.cursor_line < self.scroll_line + margin {
      self.scroll_line = self.cursor_line.saturating_sub(margin);
    }
    let effective_bottom = self.scroll_line + vh.saturating_sub(1) - margin;
    if self.cursor_line > effective_bottom {
      let desired = self.cursor_line + margin + 1;
      self.scroll_line = desired.saturating_sub(vh);
    }
    if self.scroll_line > self.cursor_line {
      self.scroll_line = self.cursor_line;
    }
    if !self.soft_wrap {
      if self.cursor_col < self.scroll_col + margin {
        self.scroll_col = self
          .scroll_col
          .saturating_sub(self.scroll_col + margin - self.cursor_col);
      }
      let right = self.scroll_col + vw.saturating_sub(1);
      if self.cursor_col + margin > right {
        self.scroll_col = self.cursor_col + margin - vw.saturating_sub(1);
      }
    } else {
      self.scroll_col = 0;
    }
    self.clamp_horizontal_scroll();
    self.clamp_vertical_scroll();
  }

  pub fn clamp_horizontal_scroll(&mut self) {
    if self.soft_wrap {
      return;
    }
    let line_len = self.rope.line(self.cursor_line).len_chars();
    if line_len == 0 {
      self.scroll_col = 0;
      return;
    }
    if self.scroll_col >= line_len {
      self.scroll_col = line_len.saturating_sub(1);
    }
  }

  pub fn clamp_vertical_scroll(&mut self) {
    let total_lines = self.rope.len_lines().max(1);
    if self.scroll_line >= total_lines {
      self.scroll_line = total_lines.saturating_sub(1);
    }
    if total_lines <= self.view_height {
      self.scroll_line = 0;
    } else {
      let max_first = total_lines.saturating_sub(self.view_height);
      if self.scroll_line > max_first {
        self.scroll_line = max_first;
      }
    }
    if self.cursor_line >= total_lines {
      self.cursor_line = total_lines.saturating_sub(1);
    }
  }

  pub fn start_rename(&mut self) {
    if let Some(path) = &self.file_path {
      let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
      self.command = Some(CommandState {
        prompt: "Rename to: ".into(),
        input: name,
        kind: CommandKind::Rename,
      });
    } else {
      self.command = Some(CommandState {
        prompt: "Rename to: ".into(),
        input: "untitled.txt".into(),
        kind: CommandKind::Rename,
      });
    }
  }

  pub fn start_save_as(&mut self) {
    let suggested = self
      .file_path
      .as_ref()
      .and_then(|p| p.file_name())
      .and_then(|s| s.to_str())
      .unwrap_or("untitled.txt")
      .to_string();
    self.command = Some(CommandState {
      prompt: "Save as: ".into(),
      input: suggested,
      kind: CommandKind::SaveAs,
    });
  }

  pub fn start_goto_line(&mut self) {
    let current = (self.cursor_line + 1).to_string();
    self.command = Some(CommandState {
      prompt: "Goto line: ".into(),
      input: current,
      kind: CommandKind::GotoLine,
    });
  }

  pub fn start_find(&mut self) {
    self.command = Some(CommandState {
      prompt: "Find: ".into(),
      input: self.last_query.clone(),
      kind: CommandKind::Find,
    });
  }

  pub fn start_replace(&mut self) {
    self.command = Some(CommandState {
      prompt: "Replace with: ".into(),
      input: String::new(),
      kind: CommandKind::Replace,
    });
  }

  pub fn start_tabwidth(&mut self) {
    self.command = Some(CommandState {
      prompt: "Tab width: ".into(),
      input: self.tab_width.to_string(),
      kind: CommandKind::TabWidth,
    });
  }

  pub fn start_encoding(&mut self) {
    let label = if self.had_bom { "utf8-bom" } else { "utf8" };
    self.command = Some(CommandState {
      prompt: "Encoding (utf8|utf8-bom): ".into(),
      input: label.into(),
      kind: CommandKind::Encoding,
    });
  }

  pub fn submit_command(&mut self) {
    if let Some(cmd) = self.command.take() {
      match cmd.kind {
        CommandKind::Rename => self.apply_rename(cmd.input),
        CommandKind::SaveAs => self.apply_save_as(cmd.input),
        CommandKind::GotoLine => self.apply_goto_line(cmd.input),
        CommandKind::Find => {
          self.last_query = cmd.input;
          self.find_incremental();
        }
        CommandKind::Replace => {
          let repl = cmd.input;
          self.replace_current(&repl);
        }
        CommandKind::TabWidth => {
          if let Ok(n) = cmd.input.trim().parse::<usize>() {
            self.tab_width = n.clamp(1, 16);
            self.status = format!("Tab width set to {}", self.tab_width);
          } else {
            self.status = "Invalid tab width".into();
          }
        }
        CommandKind::Encoding => {
          let v = cmd.input.trim().to_lowercase();
          match v.as_str() {
            "utf8" => {
              self.had_bom = false;
              self.encoding_label = "UTF-8".into();
              self.status = "Encoding set to UTF-8".into();
            }
            "utf8-bom" => {
              self.had_bom = true;
              self.encoding_label = "UTF-8 (BOM)".into();
              self.status = "Encoding set to UTF-8 (BOM)".into();
            }
            _ => self.status = "Unknown encoding. Use utf8 or utf8-bom".into(),
          }
        }
      }
    }
  }

  pub fn cancel_command(&mut self) {
    self.command = None;
  }

  fn apply_rename(&mut self, input: String) {
    let Some(old_path) = self.file_path.clone() else {
      self.file_path = Some(PathBuf::from(input));
      self.status = "File path set. Use Ctrl-S to save.".into();
      return;
    };
    if input.trim().is_empty() {
      self.status = "Rename cancelled (empty)".into();
      return;
    }
    let new_path = to_new_path(&old_path, &input);
    match fs::rename(&old_path, &new_path) {
      Ok(_) => {
        self.file_path = Some(new_path.clone());
        let name = new_path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        self.status = format!("Renamed to {}", name);
      }
      Err(e) => self.status = format!("Rename failed: {}", e),
    }
  }

  fn apply_save_as(&mut self, input: String) {
    if input.trim().is_empty() {
      self.status = "Save As cancelled (empty)".into();
      return;
    }
    let base = self
      .file_path
      .clone()
      .and_then(|p| p.parent().map(|pp| pp.to_path_buf()));
    let new_path: PathBuf = if Path::new(&input).is_absolute() {
      PathBuf::from(&input)
    } else if let Some(parent) = base {
      parent.join(&input)
    } else {
      PathBuf::from(&input)
    };
    let mut content = self.rope.to_string();
    if let LineEndings::CRLF = self.line_endings {
      content = content.replace('\n', "\r\n");
    }
    let mut bytes = content.into_bytes();
    let out = if self.had_bom {
      let mut with_bom = vec![0xEF, 0xBB, 0xBF];
      with_bom.append(&mut bytes);
      with_bom
    } else {
      bytes
    };
    match fs::write(&new_path, out) {
      Ok(_) => {
        self.file_path = Some(new_path.clone());
        self.dirty = false;
        let name = new_path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        self.status = format!("Saved as {}", name);
      }
      Err(e) => self.status = format!("Save As failed: {}", e),
    }
  }

  fn apply_goto_line(&mut self, input: String) {
    if let Ok(n) = input.trim().parse::<usize>() {
      if n == 0 {
        return;
      }
      let target = n
        .saturating_sub(1)
        .min(self.rope.len_lines().saturating_sub(1));
      self.cursor_line = target;
      self.cursor_col = 0;
      self.ensure_cursor_visible();
      self.status = format!("Jumped to line {}", n);
    } else {
      self.status = "Invalid line number".into();
    }
  }

  pub fn format_buffer(&mut self) {
    // Rope already stores text normalized to LF internally; start from that snapshot
    let s = self.rope.to_string();
    let formatted = s
      .lines()
      .map(|l| l.trim_end())
      .collect::<Vec<_>>()
      .join("\n");
    let mut formatted = formatted;
    if !formatted.ends_with('\n') {
      formatted.push('\n');
    }
    if formatted != s {
      self.rope = Rope::from_str(&formatted);
      self.search_cache_dirty = true;
      self.dirty = true;
      self.status = "Formatted (UTF-8, trim ws, LF, newline at EOF)".into();
      self.ensure_cursor_visible();
    } else {
      self.status = "Already formatted".into();
    }
  }

  pub fn toggle_line_endings(&mut self) {
    self.line_endings = match self.line_endings {
      LineEndings::LF => LineEndings::CRLF,
      LineEndings::CRLF => LineEndings::LF,
    };
    self.status = match self.line_endings {
      LineEndings::LF => "Line endings: LF".into(),
      LineEndings::CRLF => "Line endings: CRLF".into(),
    };
  }

  pub fn find_incremental(&mut self) {
    if self.last_query.is_empty() {
      return;
    }
    let start_idx = self.cursor_char_idx();
    let q = self.last_query.clone();
    if let Some(idx) = find_next_cached(self, &q, start_idx) {
      self.set_cursor_from_char_idx(idx);
      self.ensure_cursor_visible();
      self.status = format!("Found '{}'", self.last_query);
    } else if let Some(idx) = find_next_cached(self, &q, 0) {
      self.set_cursor_from_char_idx(idx);
      self.ensure_cursor_visible();
      self.status = format!("Wrapped: '{}'", self.last_query);
    } else {
      self.status = format!("Not found: '{}'", self.last_query);
    }
  }

  pub fn find_next_command(&mut self, backwards: bool) {
    if self.last_query.is_empty() {
      self.status = "No active search".into();
      return;
    }
    let idx = self.cursor_char_idx();
    let qlen = self.last_query.chars().count();
    let q = self.last_query.clone();
    if backwards {
      if let Some(pos) = find_prev_cached(self, &q, idx.saturating_sub(qlen + 1)) {
        self.set_cursor_from_char_idx(pos);
        self.ensure_cursor_visible();
        self.status = "Prev match".into();
        return;
      }
      if let Some(pos) = find_prev_cached(self, &q, self.rope.len_chars()) {
        self.set_cursor_from_char_idx(pos);
        self.ensure_cursor_visible();
        self.status = "Wrapped prev".into();
      } else {
        self.status = "No match".into();
      }
    } else {
      if let Some(pos) = find_next_cached(self, &q, idx + qlen.max(1)) {
        self.set_cursor_from_char_idx(pos);
        self.ensure_cursor_visible();
        self.status = "Next match".into();
        return;
      }
      if let Some(pos) = find_next_cached(self, &q, 0) {
        self.set_cursor_from_char_idx(pos);
        self.ensure_cursor_visible();
        self.status = "Wrapped next".into();
      } else {
        self.status = "No match".into();
      }
    }
  }

  pub fn replace_current(&mut self, repl: &str) {
    if self.last_query.is_empty() {
      self.status = "No active search".into();
      return;
    }
    let idx = self.cursor_char_idx();
    let q = self.last_query.clone();
    if let Some(pos) = find_next_cached(self, &q, idx) {
      let qlen = self.last_query.chars().count();
      let before = (self.cursor_line, self.cursor_col);
      let mut ops = vec![EditOp::RemoveStr {
        idx: pos,
        text: self.rope.slice(pos..pos + qlen).to_string(),
      }];
      self.rope.remove(pos..pos + qlen);
      self.rope.insert(pos, repl);
      self.search_cache_dirty = true;
      ops.push(EditOp::InsertStr {
        idx: pos,
        text: repl.to_string(),
      });
      self.push_action(Action {
        ops,
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.set_cursor_from_char_idx(pos + repl.chars().count());
      self.ensure_cursor_visible();
      self.dirty = true;
      self.status = "Replaced".into();
      self.find_incremental();
    } else {
      self.status = "No match to replace".into();
    }
  }

  pub fn replace_all(&mut self, repl: &str) {
    if self.last_query.is_empty() {
      self.status = "No active search".into();
      return;
    }
    let mut idx = 0usize;
    let qlen = self.last_query.chars().count();
    let mut count = 0usize;
    let mut ops: Vec<EditOp> = vec![];
    let q = self.last_query.clone();
    while let Some(pos) = find_next_cached(self, &q, idx) {
      let removed = self.rope.slice(pos..pos + qlen).to_string();
      self.rope.remove(pos..pos + qlen);
      self.rope.insert(pos, repl);
      ops.push(EditOp::RemoveStr {
        idx: pos,
        text: removed,
      });
      ops.push(EditOp::InsertStr {
        idx: pos,
        text: repl.to_string(),
      });
      idx = pos + repl.chars().count();
      count += 1;
    }
    if count > 0 {
      let before = (self.cursor_line, self.cursor_col);
      self.push_action(Action {
        ops,
        before_cursor: before,
        after_cursor: (self.cursor_line, self.cursor_col),
      });
      self.search_cache_dirty = true;
      self.dirty = true;
      self.status = format!("Replaced {} occurrences", count);
    } else {
      self.status = "No occurrences".into();
    }
  }
}

impl Editor {
  // Convert current rope content into on-disk bytes respecting line endings and BOM setting
  pub fn serialized_bytes(&self) -> Vec<u8> {
    // Rope is LF internally; convert to CRLF if requested on save
    let mut content = self.rope.to_string();
    if let LineEndings::CRLF = self.line_endings {
      content = content.replace('\n', "\r\n");
    }
    let mut bytes = content.into_bytes();
    if self.had_bom {
      let mut with_bom = vec![0xEF, 0xBB, 0xBF];
      with_bom.append(&mut bytes);
      with_bom
    } else {
      bytes
    }
  }
}

fn to_new_path(old_path: &Path, input: &str) -> PathBuf {
  if Path::new(input).is_absolute() {
    PathBuf::from(input)
  } else if let Some(parent) = old_path.parent() {
    parent.join(input)
  } else {
    PathBuf::from(input)
  }
}

// --------------- System Clipboard Helpers ---------------

fn set_system_clipboard(text: &str) -> Result<()> {
  let mut cb = Clipboard::new()?;
  cb.set_text(text.to_string())?;
  Ok(())
}
fn get_system_clipboard() -> Result<String> {
  let mut cb = Clipboard::new()?;
  Ok(cb.get_text()?)
}
