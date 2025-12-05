# TUITE Architecture

This document explains the internal structure, responsibilities, data flow, and extension points of the TUITE text editor after the modular refactor.

## High-Level Overview

```
+-------------------+            +-------------------+
|  input (event loop)|  mutates  |     editor        |
|  - terminal setup  +---------->+  (state machine)  |
|  - key/mouse map   |           |  buffer, cursor   |
+---------+---------+           /+---------+---------+
          |                      |         ^
          | calls draw_editor()  |         |
          v                      |  search helpers use & update cache
+-------------------+            |         |
|        ui         |<-----------+---------+
|  rendering only   |        uses read-only fields
+-------------------+
```

The crate is intentionally small and dependency-light. Each module has a single, testable responsibility:

| Module    | Responsibility | Depends On |
|-----------|----------------|------------|
| `main`    | CLI wiring / startup | all public modules |
| `editor`  | Core state: rope buffer, cursor, scrolling, edits, undo/redo, formatting, selection, search orchestration | `commands`, `search`, `ropey`, `anyhow` |
| `commands`| Types for bottom command prompt | (none) |
| `search`  | Cached full-text search utilities (forward/backward) | `editor` (mutable for cache) |
| `ui`      | Pure rendering of current state (no side effects besides setting terminal cursor position) | `editor`, `ratatui` |
| `input`   | Terminal lifecycle + event loop (key & mouse dispatch to `Editor` methods) | `editor`, `ui`, `crossterm` |

## Data Model (`editor`)

`Editor` is the central struct. Key fields:

- `rope: Rope` — primary text storage (efficient insert/remove + char/line indexing).
- `cursor_line`, `cursor_col` — logical cursor position (0-based).
- `scroll_line`, `scroll_col` — top-left viewport origin (updated by `ensure_cursor_visible`).
- `selection_anchor`, `selection_cursor` — absolute char indices forming a selection range.
- `undo_stack`, `redo_stack` — history of `Action` objects (each bundles one or more `EditOp`s and before/after cursors).
- `last_query`, `search_cache`, `search_cache_dirty` — incremental search state & cached full buffer string to avoid repeated `rope.to_string()` allocations.
- `soft_wrap`, `gutter_width`, `view_height`, `view_width` — rendering layout parameters.
- `encoding_label`, `had_bom`, `line_endings` — file metadata / save semantics.
- `command: Option<CommandState>` — active minibuffer/prompt state.
- `status` — ephemeral status line message.

### Edit Representation

`EditOp` is either `InsertStr { idx, text }` or `RemoveStr { idx, text }`, always storing the *forward* form (what happened). When undoing we compute the inverse op. Grouping multiple related operations into a single `Action` allows composite edits (e.g., Replace or Replace All) to undo atomically.

### Selection & Clipboard

Selections track absolute char indices into the rope (not line/column pairs) to simplify multi-line selection and remain valid across unrelated edits (within reason). Copy/Cut read rope slices; Paste inserts at the cursor.

### Scrolling & Visibility

`ensure_cursor_visible` maintains invariants:
- Cursor kept within a symmetric margin (`margin=2`) inside viewport when possible.
- Horizontal scroll only moves in non-wrap mode and never overshoots the final character (prevents blank line rendering).
- Vertical scroll clamped to valid top positions so the last line is reachable.

### Formatting
A lightweight formatter normalizes CRLF → LF internally, trims trailing whitespace per line, and ensures a trailing newline. This keeps internal representation clean; actual save respects desired line ending mode.

## Search (`search`)

Why a cache? Rope to owned `String` each search step was a performance drag for repeated incremental queries. `get_cached_doc` lazily materializes the buffer and reuses it until an edit invalidates it (`search_cache_dirty = true`). Forward and backward find operations return the *starting char index* of a match, not bytes — enabling direct cursor placement with Rope APIs.

Edge cases handled:
- Out-of-range `from` index short-circuits.
- Empty query returns `None` (no-op).

Potential future enhancements: regex search, match iteration streaming, or highlighting all matches via a precomputed index.

## Commands (`commands`)

A `CommandState` holds:
- `prompt`: Static label shown before user input.
- `input`: Mutable user string.
- `kind`: Enum discriminant telling `Editor::submit_command` how to interpret the input.

The command line is modal: keystrokes bypass normal editing until submit or cancel.

## Rendering (`ui`)

`draw_editor` converts immutable snapshots of `Editor` into `ratatui` widgets:
1. Layout splits vertical space into editor area + status bar.
2. Gutter width computed from total line count digits; optional (toggle with Ctrl-L).
3. Lines streamed from `scroll_line` until viewport full.
4. For soft-wrap: fixed-width segmentation without allocating new Strings for each char — builds styled spans incrementally.
5. Selection highlighting supersedes search highlighting.
6. Status bar shows dynamic metadata: line/col, encoding, line endings, tab width, wrap, status message.
7. Help overlay overlays centered panel (F1 toggle).
8. Cursor positioning accounts for wrapping (using computed `cursor_visual_row`) or raw scroll offsets.

Color policy (simple for now):
- Selection: white on blue.
- Search hit: black on yellow.
- Gutter: dark gray.
- Status bar: black on white.
- Help: yellow text.

Potential UI enhancements: Migrate to diff-based redraw, add diagnostics overlay, theming abstraction, configurable colors.

## Input / Event Loop (`input`)

Responsibilities:
- Initialize terminal (raw mode, alt screen, mouse capture).
- Poll crossterm events (250ms tick) and dispatch.
- Maintain modal distinction (command vs normal editing).
- Map key combos to `Editor` API calls (kept lean; complex logic stays in `editor`).
- Mouse selection mapping (best-effort coordinate → char index). Soft-wrap mapping is intentionally simplified; improving it can leverage a shared line-segmentation map from rendering.
- Restore terminal state on exit.

### Key Handling Strategy
All shortcuts are centralized, avoiding scattering key logic across modules. This keeps rebinding straightforward. When a shortcut triggers a state mutation, `Editor` ensures consistency (e.g., visibility, cache invalidation).

## Cross-Cutting Concerns

### Error Handling
Minimal user-facing error messages bubble to `status`. Most core methods return nothing; only file IO returns `Result`. This avoids pervasive `?` chains inside state mutators.

### Performance Notes
- Ropey provides O(log n) edits; small scale target keeps it plenty fast.
- Search caching avoids O(n) conversions each keystroke during incremental search.
- Manual soft-wrap prevents hidden framework wrapping side-effects and enables deterministic cursor math.

### Invariants & Assumptions
- `cursor_line` always < `rope.len_lines()` (enforced after mutations / clamps).
- `cursor_col` ≤ current line length.
- `scroll_line` always valid top-of-viewport index (clamped after updates).
- In non-wrap mode, `scroll_col` < line length (or 0 if empty) to avoid blank rows.
- All selection indices reference the state *before* the next edit mutates the rope (rope’s internal structure handles shifts elsewhere).

## Extensibility Guidelines

When adding a feature:
1. Put new persistent state in `Editor` (not globals).
2. Add rendering logic in `ui` only — do not mutate state there (except cursor positioning side-effect on terminal).
3. Let `input` translate raw events into explicit `Editor` method calls or new method additions.
4. If feature needs significant logic (e.g., multi-cursor, syntax highlighting), consider a new module (e.g. `syntax`, `multicursor`).
5. Keep methods small and side-effect obvious; update `status` for user-visible operations.

## Quick Reference: Primary Editor Methods
- Movement: `move_left/right/up/down`, `ensure_cursor_visible`.
- Editing: `insert_text`, `insert_char`, `insert_newline`, `backspace`, `delete`.
- Selection/Clipboard: `copy_selection`, `cut_selection`, `paste_clipboard`.
- Commands: `start_*` variants + `submit_command`, `cancel_command`.
- Search: `find_incremental`, `find_next_command`, `replace_current`, `replace_all`.
- Maintenance: `format_buffer`, `toggle_line_endings`, `save`.

## Future Ideas
- Split view / diff mode.
- Async file IO for huge files.
