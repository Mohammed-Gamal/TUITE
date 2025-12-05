//! Rendering layer: draws editor viewport, status line, help overlay, and positions cursor.

use ratatui::{
  layout::{Constraint, Direction, Layout, Rect},
  style::{Color, Style},
  text::{Line, Span, Text},
  widgets::{Block, Borders, Paragraph, Scrollbar, ScrollbarState, Wrap},
  Frame,
};

use crate::editor::{Editor, LineEndings};

/// Draw the entire editor inside the given area.
pub fn draw_editor(f: &mut Frame, area: Rect, ed: &mut Editor) {
  let chunks = Layout::default()
    .direction(Direction::Vertical)
    .constraints([Constraint::Min(1), Constraint::Length(1)])
    .split(area);

  let block = Block::default()
    .borders(Borders::ALL)
    .title(match &ed.file_path {
      Some(p) => {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        format!("{}{} - TUITE", name, if ed.dirty { "*" } else { "" })
      }
      None => format!(
        "{} - TUITE",
        if ed.dirty { "untitled*" } else { "untitled" }
      ),
    });
  let inner_area = block.inner(chunks[0]);
  f.render_widget(block, chunks[0]);

  // viewport metrics
  let view_height = inner_area.height as usize;
  let total_lines = ed.rope.len_lines().max(1);
  let digits = if ed.show_line_numbers {
    total_lines.to_string().len()
  } else {
    0
  };
  ed.gutter_width = if ed.show_line_numbers { digits + 2 } else { 0 };

  let (maybe_gutter_area, text_area_full) = if ed.show_line_numbers {
    let h = Layout::default()
      .direction(Direction::Horizontal)
      .constraints([
        Constraint::Length(ed.gutter_width as u16),
        Constraint::Min(1),
      ])
      .split(inner_area);
    (Some(h[0]), h[1])
  } else {
    (None, inner_area)
  };
  // Reserve 1 column for a vertical scrollbar on the right of the text area
  let areas = Layout::default()
    .direction(Direction::Horizontal)
    .constraints([Constraint::Min(1), Constraint::Length(1)])
    .split(text_area_full);
  let text_area = areas[0];
  let scroll_area = areas[1];

  ed.view_height = view_height;
  ed.view_width = text_area.width as usize;

  let mut gutter = Text::default();
  let mut code = Text::default();
  let mut visual_rows_used = 0usize;
  let mut line_idx = ed.scroll_line;
  let mut cursor_visual_row: Option<u16> = None;
  let view_width = ed.view_width.max(1);
  while line_idx < total_lines && visual_rows_used < view_height {
    if ed.show_line_numbers {
      let n = line_idx + 1;
      let num = format!("{}", n);
      let pad = digits.saturating_sub(num.len());
      let mut gl = String::new();
      for _ in 0..pad {
        gl.push(' ');
      }
      gl.push_str(&num);
      gl.push_str(" │");
      gutter.lines.push(Line::from(gl));
    }
    let line = ed.rope.line(line_idx);
    let mut s = line.to_string();
    if s.ends_with('\n') {
      s.pop();
    }
    if ed.soft_wrap {
      let chars: Vec<char> = s.chars().collect();
      let logical_len = chars.len();
      let seg_start_visual = visual_rows_used;
      let total_segments = if logical_len == 0 {
        1
      } else {
        logical_len.div_ceil(view_width)
      };
      for seg_i in 0..total_segments {
        if visual_rows_used >= view_height {
          break;
        }
        let lo = seg_i * view_width;
        let hi = (lo + view_width).min(logical_len);
        let segment = &chars[lo..hi];
        let line_start_global = ed.rope.line_to_char(line_idx);
        let seg_global_start = line_start_global + lo;
        let sel = ed.selection_range();
        let q = &ed.last_query;
        let qlen = q.chars().count();
        let mut spans: Vec<Span> = Vec::new();
        let mut i = 0usize;
        while i < segment.len() {
          let gpos = seg_global_start + i;
          if let Some((ss, se)) = sel {
            if gpos >= ss && gpos < se {
              let mut j = i + 1;
              while j < segment.len() {
                let gp = seg_global_start + j;
                if gp >= se {
                  break;
                }
                j += 1;
              }
              let seg_sel: String = segment[i..j].iter().collect();
              spans.push(Span::styled(
                seg_sel,
                Style::default().bg(Color::Blue).fg(Color::White),
              ));
              i = j;
              continue;
            }
          }
          if qlen > 0 && i + qlen <= segment.len() {
            let cand: String = segment[i..i + qlen].iter().collect();
            if cand == *q {
              spans.push(Span::styled(
                cand,
                Style::default().bg(Color::Yellow).fg(Color::Black),
              ));
              i += qlen;
              continue;
            }
          }
          spans.push(Span::raw(segment[i].to_string()));
          i += 1;
        }
        code.lines.push(Line::from(spans));
        visual_rows_used += 1;
        if ed.show_line_numbers && seg_i + 1 < total_segments && visual_rows_used < view_height {
          gutter
            .lines
            .push(Line::from(format!("{} │", " ".repeat(digits))));
        }
      }
      if line_idx == ed.cursor_line {
        let seg_idx_for_cursor = if view_width > 0 {
          ed.cursor_col / view_width
        } else {
          0
        };
        let seg_clamped = seg_idx_for_cursor.min(total_segments.saturating_sub(1));
        cursor_visual_row =
          Some((seg_start_visual + seg_clamped).min(view_height.saturating_sub(1)) as u16);
      }
    } else {
      let line_char_count = s.chars().count();
      let mut col_start = ed.scroll_col.min(line_char_count);
      if line_char_count > 0 && col_start >= line_char_count {
        col_start = line_char_count - 1;
      }
      let visible: String = if col_start < line_char_count {
        s.chars().skip(col_start).collect()
      } else {
        String::new()
      };
      let line_start_global = ed.rope.line_to_char(line_idx);
      let vis_global_start = line_start_global + col_start;
      let chars: Vec<char> = visible.chars().collect();
      let sel = ed.selection_range();
      let q = &ed.last_query;
      let qlen = q.chars().count();
      let mut spans: Vec<Span> = Vec::new();
      let mut i = 0usize;
      while i < chars.len() {
        let gpos = vis_global_start + i;
        if let Some((ss, se)) = sel {
          if gpos >= ss && gpos < se {
            let mut j = i + 1;
            while j < chars.len() {
              let gp = vis_global_start + j;
              if gp >= se {
                break;
              }
              j += 1;
            }
            let seg: String = chars[i..j].iter().collect();
            spans.push(Span::styled(
              seg,
              Style::default().bg(Color::Blue).fg(Color::White),
            ));
            i = j;
            continue;
          }
        }
        if qlen > 0 && i + qlen <= chars.len() {
          let cand: String = chars[i..i + qlen].iter().collect();
          if cand == *q {
            spans.push(Span::styled(
              cand,
              Style::default().bg(Color::Yellow).fg(Color::Black),
            ));
            i += qlen;
            continue;
          }
        }
        spans.push(Span::raw(chars[i].to_string()));
        i += 1;
      }
      code.lines.push(Line::from(spans));
      visual_rows_used += 1;
    }
    line_idx += 1;
  }
  if let Some(gutter_area) = maybe_gutter_area {
    f.render_widget(
      Paragraph::new(gutter).style(Style::default().fg(Color::DarkGray)),
      gutter_area,
    );
  }
  f.render_widget(Paragraph::new(code).style(Style::default()), text_area);

  // --- Scrollbar ---
  let (total_visual_rows, top_visual_row) = visual_metrics(ed);
  if total_visual_rows > ed.view_height && scroll_area.width > 0 && scroll_area.height > 0 {
    // Clamp position to valid range [0, content_len - viewport_len]
    let max_pos = total_visual_rows.saturating_sub(ed.view_height);
    let pos = top_visual_row.min(max_pos);
    let mut sb_state = ScrollbarState::new(total_visual_rows)
      .position(pos)
      .viewport_content_length(ed.view_height);
    let sb = Scrollbar::default()
      .orientation(ratatui::widgets::ScrollbarOrientation::VerticalRight)
      .thumb_style(Style::default().bg(Color::White))
      .track_style(Style::default().bg(Color::DarkGray));
    f.render_stateful_widget(sb, scroll_area, &mut sb_state);
  }

  let le = match ed.line_endings {
    LineEndings::LF => "LF",
    LineEndings::CRLF => "CRLF",
  };
  let status_text = if let Some(cmd) = &ed.command {
    format!("{}{}", cmd.prompt, cmd.input)
  } else {
    format!(
      "Ln {}, Col {}  |  {}  {}  |  Tab {}  |  Wrap:{}  |  {}",
      ed.cursor_line + 1,
      ed.cursor_col + 1,
      ed.encoding_label,
      le,
      ed.tab_width,
      if ed.soft_wrap { "ON" } else { "OFF" },
      ed.status
    )
  };
  f.render_widget(
    Paragraph::new(status_text).style(Style::default().fg(Color::Black).bg(Color::White)),
    chunks[1],
  );

  // place cursor
  if let Some(cmd) = &ed.command {
    let x = (cmd.prompt.len() + cmd.input.len()) as u16;
    f.set_cursor(chunks[1].x + x, chunks[1].y);
  } else if ed.soft_wrap {
    let cy_rel =
      cursor_visual_row.unwrap_or_else(|| ed.cursor_line.saturating_sub(ed.scroll_line) as u16);
    let cy = cy_rel + text_area.y;
    let cx = (ed.cursor_col % ed.view_width) as u16 + text_area.x;
    f.set_cursor(cx, cy);
  } else {
    let cy = ed.cursor_line.saturating_sub(ed.scroll_line) as u16 + text_area.y;
    let cx = ed.cursor_col.saturating_sub(ed.scroll_col) as u16 + text_area.x;
    f.set_cursor(cx, cy);
  }

  if ed.help_visible {
    let overlay = Layout::default()
      .direction(Direction::Vertical)
      .constraints([
        Constraint::Percentage(20),
        Constraint::Percentage(60),
        Constraint::Percentage(20),
      ])
      .split(area)[1];
    let inner = Layout::default()
      .direction(Direction::Horizontal)
      .constraints([
        Constraint::Percentage(20),
        Constraint::Percentage(60),
        Constraint::Percentage(20),
      ])
      .split(overlay)[1];
    let help = vec![
      Line::from("Help - Keys (F1 to close)"),
      Line::from(""),
      Line::from("Files:"),
      Line::from("  Ctrl-S: Save    Ctrl-Shift-S: Save As    F2: Rename file"),
      Line::from("  Ctrl-Q: Quit (press twice if unsaved)    Ctrl-C: Emergency quit"),
      Line::from(""),
      Line::from("Navigation & Edit:"),
      Line::from("  Arrows: Move cursor    Enter: New line    Backspace/Delete: Delete"),
      Line::from("  Tab: Insert spaces (configurable)    Ctrl-G: Goto line"),
      Line::from("  Ctrl-Z / Ctrl-Y: Undo / Redo"),
      Line::from("  Ctrl-Ins: Copy    Shift-Del: Cut    Shift-Ins: Paste (internal clipboard)"),
      Line::from(""),
      Line::from("Search & Replace:"),
      Line::from("  Ctrl-F: Find (incremental; highlights matches)"),
      Line::from("  Ctrl-N / Ctrl-Shift-N: Next / Prev match"),
      Line::from("  Ctrl-R: Replace current (prompts 'Replace with')"),
      Line::from("  Ctrl-Shift-R: Replace All (uses last 'Replace with')"),
      Line::from(""),
      Line::from("View & Format:"),
      Line::from("  Ctrl-L: Toggle line numbers    Alt-W: Toggle soft-wrap"),
      Line::from("  Ctrl-T: Set tab width"),
      Line::from("  Ctrl-Alt-F: Format (trim trailing ws, LF, newline at EOF)"),
      Line::from("  Ctrl-E: Toggle LF/CRLF    Ctrl-Shift-E: Set encoding (utf8 | utf8-bom)"),
      Line::from(""),
      Line::from("Mouse:"),
      Line::from("  Click/drag to select (wrap + non-wrap)"),
      Line::from(""),
      Line::from("Prompt (bottom line): Type, Enter to confirm, Esc to cancel"),
    ];
    let w = Paragraph::new(Text::from(help))
      .block(Block::default().title("TUITE Help").borders(Borders::ALL))
      .wrap(Wrap { trim: false })
      .style(Style::default().fg(Color::Yellow));
    f.render_widget(w, inner);
  }
}

/// Compute total visual rows of the document and the current top visual row,
/// accounting for soft-wrap.
fn visual_metrics(ed: &Editor) -> (usize, usize) {
  let total_lines = ed.rope.len_lines().max(1);
  if !ed.soft_wrap {
    // Non-wrap: each line is one visual row.
    let total = total_lines;
    let top = ed.scroll_line.min(total.saturating_sub(1));
    return (total, top);
  }
  let vw = ed.view_width.max(1);
  let mut total_visual = 0usize;
  let mut top_visual = 0usize;
  for li in 0..total_lines {
    let mut s = ed.rope.line(li).to_string();
    if s.ends_with('\n') {
      s.pop();
    }
    let logical_len = s.chars().count();
    let segs = if logical_len == 0 {
      1
    } else {
      logical_len.div_ceil(vw)
    };
    if li < ed.scroll_line {
      top_visual += segs;
    }
    total_visual += segs;
  }
  (total_visual, top_visual.min(total_visual.saturating_sub(1)))
}
