// TUITE GUI binary using eframe/egui
use eframe::egui;
use egui::{Button, TextEdit, TopBottomPanel};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use tuite::editor::Editor;

struct SearchRequest {
  query: String,
  text: String,
}

struct GuiApp {
  editor: Editor,
  text: String,
  search_query: String,
  search_results: Vec<usize>, // Character indices of matches
  current_match: usize,       // Index into search_results
  search_tx: Sender<SearchRequest>,
  search_rx: Receiver<(String, Vec<usize>)>,
  pending_search_query: String,
  display_search_query: String, // Only render highlights when this matches search_query
  // reserved for future use (e.g., modal dialogs)
  #[allow(dead_code)]
  file_dialog_open: bool,
}

impl GuiApp {
  fn new(file: Option<PathBuf>) -> Self {
    let editor = Editor::open(file).unwrap_or_default();
    let text = editor.rope.to_string();

    // Create channels for async search
    let (search_tx, bg_search_rx) = channel::<SearchRequest>();
    let (bg_result_tx, search_rx) = channel::<(String, Vec<usize>)>();

    // Spawn background search thread
    thread::spawn(move || {
      while let Ok(req) = bg_search_rx.recv() {
        if req.query.is_empty() {
          let _ = bg_result_tx.send((req.query, Vec::new()));
          continue;
        }

        // Perform search in background
        let mut temp_editor = Editor {
          rope: ropey::Rope::from_str(&req.text),
          ..Default::default()
        };
        let results = tuite::search::find_all_positions(&mut temp_editor, &req.query);

        // Send results back to main thread
        let _ = bg_result_tx.send((req.query, results));
      }
    });

    Self {
      editor,
      text,
      search_query: String::new(),
      search_results: Vec::new(),
      current_match: 0,
      search_tx,
      search_rx,
      pending_search_query: String::new(),
      display_search_query: String::new(),
      file_dialog_open: false,
    }
  }

  fn request_search(&mut self) {
    self.pending_search_query = self.search_query.clone();
    let _ = self.search_tx.send(SearchRequest {
      query: self.search_query.clone(),
      text: self.text.clone(),
    });
  }

  fn check_search_results(&mut self) {
    // Non-blocking check for search results
    if let Ok((query, results)) = self.search_rx.try_recv() {
      // Only apply if this matches the most recent query
      if query == self.pending_search_query {
        self.search_results = results;
        self.current_match = 0;
        // Update display query to trigger rendering
        self.display_search_query = query.clone();
        self.editor.status = if self.search_results.is_empty() {
          format!("No matches for '{}'", query)
        } else {
          format!("Found {} matches", self.search_results.len())
        };
      }
    }
  }
}

impl eframe::App for GuiApp {
  fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
    TopBottomPanel::top("top").show(ctx, |ui| {
      ui.horizontal(|ui| {
        if ui.add(Button::new("Open")).clicked() {
          if let Some(path) = rfd::FileDialog::new().pick_file() {
            // load
            let _ = std::mem::take(&mut self.editor);
            self.editor = Editor::open(Some(path)).unwrap_or_default();
            self.text = self.editor.rope.to_string();
            self.search_results.clear();
            self.display_search_query.clear();
          }
        }
        if ui.add(Button::new("Save")).clicked() {
          let _ = self.editor.save();
        }
        if ui.add(Button::new("Save As")).clicked() {
          if let Some(path) = rfd::FileDialog::new().save_file() {
            // set file path and save
            self.editor.file_path = Some(path);
            let _ = self.editor.save();
          }
        }

        ui.separator();

        // Search bar
        ui.label("Find:");
        let search_box = ui.text_edit_singleline(&mut self.search_query);
        if search_box.changed() {
          // Trigger async search
          self.request_search();
        }

        // Navigation buttons
        if !self.search_results.is_empty() {
          if ui.button("◀ Prev").clicked() && self.current_match > 0 {
            self.current_match -= 1;
          }
          ui.label(format!(
            "{}/{}",
            self.current_match + 1,
            self.search_results.len()
          ));
          if ui.button("Next ▶").clicked() && self.current_match + 1 < self.search_results.len() {
            self.current_match += 1;
          }
        }

        ui.separator();
        ui.label(&self.editor.status);
      });
    });

    // Check for completed background search results
    self.check_search_results();

    // Request repaint if we might have pending results
    if !self.pending_search_query.is_empty() && self.pending_search_query != self.search_query {
      ctx.request_repaint();
    }

    egui::CentralPanel::default().show(ctx, |ui| {
      // Use ScrollArea with always-visible thick scrollbar
      egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .auto_shrink([false; 2])
        .show(ui, |ui| {
          // Calculate text metrics to determine proper height
          let line_count = self.text.lines().count().max(1);
          let line_height = ui.text_style_height(&egui::TextStyle::Monospace);
          let desired_height = line_count as f32 * line_height;

          // Only render highlights when search is complete and matches current query
          let should_highlight = !self.search_results.is_empty()
            && !self.display_search_query.is_empty()
            && self.display_search_query == self.search_query;

          if !should_highlight {
            // No highlighting - normal text edit (fast!)
            let resp = ui.add_sized(
              [ui.available_width(), desired_height],
              TextEdit::multiline(&mut self.text)
                .code_editor()
                .desired_width(f32::INFINITY),
            );

            if resp.changed() {
              self.editor.rope = ropey::Rope::from_str(&self.text);
              self.editor.dirty = true;
              self.editor.search_cache_dirty = true;
              // Trigger async search
              self.request_search();
            }
          } else {
            // With search results - show highlighted text
            use egui::Color32;

            let query_len = self.search_query.chars().count();
            let mut last_pos = 0;
            let mut highlighted_text = egui::text::LayoutJob::default();

            for (idx, &match_pos) in self.search_results.iter().enumerate() {
              // Add text before match
              if match_pos > last_pos {
                let before: String = self
                  .text
                  .chars()
                  .skip(last_pos)
                  .take(match_pos - last_pos)
                  .collect();
                highlighted_text.append(
                  &before,
                  0.0,
                  egui::TextFormat {
                    font_id: egui::FontId::monospace(14.0),
                    color: ui.style().visuals.text_color(),
                    ..Default::default()
                  },
                );
              }

              // Add highlighted match
              let match_text: String = self.text.chars().skip(match_pos).take(query_len).collect();
              let bg_color = if idx == self.current_match {
                Color32::from_rgb(255, 200, 0) // Bright yellow for current match
              } else {
                Color32::from_rgb(255, 255, 100) // Light yellow for other matches
              };

              highlighted_text.append(
                &match_text,
                0.0,
                egui::TextFormat {
                  font_id: egui::FontId::monospace(14.0),
                  color: Color32::BLACK,
                  background: bg_color,
                  ..Default::default()
                },
              );

              last_pos = match_pos + query_len;
            }

            // Add remaining text after last match
            if last_pos < self.text.chars().count() {
              let after: String = self.text.chars().skip(last_pos).collect();
              highlighted_text.append(
                &after,
                0.0,
                egui::TextFormat {
                  font_id: egui::FontId::monospace(14.0),
                  color: ui.style().visuals.text_color(),
                  ..Default::default()
                },
              );
            }

            // Show as read-only label when searching (to maintain highlights)
            // Use left-aligned layout with monospace font
            ui.with_layout(egui::Layout::left_to_right(egui::Align::TOP), |ui| {
              ui.add_sized(
                [ui.available_width(), desired_height],
                egui::Label::new(highlighted_text)
                  .selectable(true)
                  .wrap(false),
              );
            });

            // Allow editing by pressing a key to clear search
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
              self.search_query.clear();
              self.search_results.clear();
              self.display_search_query.clear();
            }
          }
        });
    });
  }
}

fn main() -> eframe::Result<()> {
  let args: Vec<String> = std::env::args().collect();
  let file = args.get(1).map(PathBuf::from);
  let options = eframe::NativeOptions::default();
  eframe::run_native(
    "TUITE (GUI)",
    options,
    Box::new(move |_cc| Box::new(GuiApp::new(file))),
  )
}
