//! Terminal event loop & input handling.

use anyhow::Result;
use crossterm::{
  event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEventKind,
  },
  execute,
  terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use std::time::Duration;

use crate::{commands::CommandKind, editor::Editor, ui::draw_editor};

pub fn run(mut ed: Editor) -> Result<()> {
  enable_raw_mode()?;
  let mut stdout = io::stdout();
  execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
  let backend = CrosstermBackend::new(stdout);
  let mut terminal = Terminal::new(backend)?;
  let res = (|| -> Result<()> {
    loop {
      terminal.draw(|f| {
        let size = f.size();
        draw_editor(f, size, &mut ed);
      })?;
      if event::poll(Duration::from_millis(250))? {
        match event::read()? {
          Event::Key(key) if key.kind == KeyEventKind::Press => {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            let alt = key.modifiers.contains(KeyModifiers::ALT);
            let shift = key.modifiers.contains(KeyModifiers::SHIFT);
            if ed.command.is_some() {
              match key.code {
                KeyCode::Esc => ed.cancel_command(),
                KeyCode::Enter => ed.submit_command(),
                KeyCode::Backspace => {
                  if let Some(cmd) = &mut ed.command {
                    cmd.input.pop();
                    if matches!(cmd.kind, CommandKind::Find) {
                      ed.last_query = cmd.input.clone();
                      ed.find_incremental();
                    }
                  }
                }
                KeyCode::Char(ch) => {
                  if let Some(cmd) = &mut ed.command {
                    cmd.input.push(ch);
                    if matches!(cmd.kind, CommandKind::Find) {
                      ed.last_query = cmd.input.clone();
                      ed.find_incremental();
                    }
                  }
                }
                _ => {}
              }
              continue;
            }
            match key.code {
              KeyCode::Char('c') if ctrl => break,
              KeyCode::Char('q') if ctrl => {
                if ed.dirty && !ed.confirm_quit {
                  ed.status = "Unsaved changes. Press Ctrl-Q again to quit.".into();
                  ed.confirm_quit = true;
                } else {
                  break;
                }
              }
              KeyCode::Char('s') | KeyCode::Char('S') if ctrl && shift => {
                ed.start_save_as();
                ed.confirm_quit = false;
              }
              KeyCode::Char('s') if ctrl => {
                if let Err(e) = ed.save() {
                  ed.status = format!("{}", e);
                }
                ed.confirm_quit = false;
              }
              KeyCode::Char('g') | KeyCode::Char('G') if ctrl => {
                ed.start_goto_line();
              }
              KeyCode::Char('l') | KeyCode::Char('L') if ctrl => {
                ed.show_line_numbers = !ed.show_line_numbers;
                ed.status = format!(
                  "Line numbers {}",
                  if ed.show_line_numbers { "ON" } else { "OFF" }
                );
              }
              KeyCode::Char('f') | KeyCode::Char('F') if ctrl && alt => {
                ed.format_buffer();
              }
              KeyCode::F(2) => {
                ed.start_rename();
              }
              KeyCode::Char('f') | KeyCode::Char('F') if ctrl && !alt => {
                ed.start_find();
              }
              KeyCode::Char('n') | KeyCode::Char('N') if ctrl && !shift => {
                ed.find_next_command(false);
              }
              KeyCode::Char('n') | KeyCode::Char('N') if ctrl && shift => {
                ed.find_next_command(true);
              }
              KeyCode::Char('r') | KeyCode::Char('R') if ctrl && !shift => {
                ed.start_replace();
              }
              KeyCode::Char('r') | KeyCode::Char('R') if ctrl && shift => {
                ed.replace_all("");
              }
              KeyCode::Char('t') | KeyCode::Char('T') if ctrl => {
                ed.start_tabwidth();
              }
              KeyCode::Char('e') | KeyCode::Char('E') if ctrl && !shift => {
                ed.toggle_line_endings();
              }
              KeyCode::Char('e') | KeyCode::Char('E') if ctrl && shift => {
                ed.start_encoding();
              }
              KeyCode::Char('w') | KeyCode::Char('W') if alt => {
                ed.soft_wrap = !ed.soft_wrap;
                ed.status = format!("Soft wrap {}", if ed.soft_wrap { "ON" } else { "OFF" });
              }
              KeyCode::Char('z') | KeyCode::Char('Z') if ctrl => {
                ed.undo();
              }
              KeyCode::Char('y') | KeyCode::Char('Y') if ctrl => {
                ed.redo();
              }
              KeyCode::Insert if ctrl => {
                ed.copy_selection();
              }
              KeyCode::Insert if shift => {
                ed.paste_clipboard();
              }
              KeyCode::Delete if shift => {
                ed.cut_selection();
              }
              KeyCode::Left => ed.move_left(),
              KeyCode::Right => ed.move_right(),
              KeyCode::Up => ed.move_up(),
              KeyCode::Down => ed.move_down(),
              KeyCode::Backspace => ed.backspace(),
              KeyCode::Delete => ed.delete(),
              KeyCode::Enter => ed.insert_newline(),
              KeyCode::Tab => {
                for _ in 0..ed.tab_width {
                  ed.insert_char(' ');
                }
              }
              KeyCode::F(1) => {
                ed.help_visible = !ed.help_visible;
              }
              KeyCode::Char(ch) => {
                if !ctrl && !alt {
                  ed.insert_char(ch);
                  ed.confirm_quit = false;
                }
              }
              _ => {}
            }
          }
          Event::Resize(_, _) => {}
          Event::Mouse(me) => match me.kind {
            MouseEventKind::Down(MouseButton::Left) => {
              let (in_text, idx) = ui_coords_to_index(me.column, me.row, &terminal, &ed);
              if in_text {
                ed.selection_anchor = Some(idx);
                ed.selection_cursor = Some(idx);
                ed.set_cursor_from_char_idx(idx);
                ed.ensure_cursor_visible();
              }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
              let (in_text, idx) = ui_coords_to_index(me.column, me.row, &terminal, &ed);
              if in_text {
                ed.selection_cursor = Some(idx);
                ed.set_cursor_from_char_idx(idx);
                ed.ensure_cursor_visible();
              }
            }
            MouseEventKind::Up(MouseButton::Left) => {}
            _ => {}
          },
          _ => {}
        }
      }
    }
    Ok(())
  })();
  disable_raw_mode().ok();
  execute!(
    terminal.backend_mut(),
    LeaveAlternateScreen,
    DisableMouseCapture
  )
  .ok();
  let _ = terminal.show_cursor();
  res
}

// Reconstruct text area layout to map mouse positions. Best-effort copy of ui::draw_editor layout logic.
use ratatui::layout::Constraint;
use ratatui::layout::Rect;
use ratatui::layout::{Direction, Layout};
use ratatui::widgets::{Block, Borders};

fn text_area_coords(terminal: &Terminal<CrosstermBackend<std::io::Stdout>>, ed: &Editor) -> Rect {
  let size = terminal.size().unwrap_or(Rect {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
  });
  let chunks = Layout::default()
    .direction(Direction::Vertical)
    .constraints([Constraint::Min(1), Constraint::Length(1)])
    .split(size);
  let inner = Block::default().borders(Borders::ALL).inner(chunks[0]);
  if ed.show_line_numbers {
    let h = Layout::default()
      .direction(Direction::Horizontal)
      .constraints([
        Constraint::Length(ed.gutter_width as u16),
        Constraint::Min(1),
      ])
      .split(inner);
    h[1]
  } else {
    inner
  }
}

fn ui_coords_to_index(
  col: u16,
  row: u16,
  terminal: &Terminal<CrosstermBackend<std::io::Stdout>>,
  ed: &Editor,
) -> (bool, usize) {
  let area = text_area_coords(terminal, ed);
  if col < area.x || row < area.y || col >= area.x + area.width || row >= area.y + area.height {
    return (false, 0);
  }
  let rel_x = (col - area.x) as usize;
  let rel_y = (row - area.y) as usize;
  let line_idx = ed.scroll_line + rel_y;
  if line_idx >= ed.rope.len_lines() {
    return (false, 0);
  }
  let line = ed.rope.line(line_idx);
  let line_len = line.len_chars();
  if ed.soft_wrap {
    let width = ed.view_width.max(1);
    let mut chars: Vec<char> = line.chars().collect();
    if chars.last() == Some(&'\n') {
      chars.pop();
    }
    let line_start = ed.rope.line_to_char(line_idx);
    let target_col = rel_x.min(width.saturating_sub(1));
    let global = line_start + target_col.min(chars.len());
    (true, global)
  } else {
    let mut col_off = ed.scroll_col + rel_x;
    if col_off > line_len {
      col_off = line_len;
    }
    let line_start = ed.rope.line_to_char(line_idx);
    (true, line_start + col_off)
  }
}
