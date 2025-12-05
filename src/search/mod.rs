//! Search helpers and cached document management.

use crate::editor::Editor;
#[cfg(feature = "parallel-search")]
use rayon::prelude::*;

/// Get (and refresh if needed) a cached full document string.
pub fn get_cached_doc(ed: &mut Editor) -> &str {
  // Check if cache needs refreshing (buffer was edited or cache doesn't exist)
  if ed.search_cache_dirty || ed.search_cache.is_none() {
    ed.search_cache = Some(ed.rope.to_string()); // Convert rope buffer to String and store in cache
    ed.search_cache_dirty = false; // Mark cache as clean
  }
  ed.search_cache.as_ref().unwrap() // Return reference to cached string (safe unwrap because we just ensured it exists)
}

/// Cached forward search from character index 'from' for query string 'q'
pub fn find_next_cached(ed: &mut Editor, q: &str, from: usize) -> Option<usize> {
  // Empty query matches nothing
  if q.is_empty() {
    return None;
  }

  // Get cached document
  let doc = get_cached_doc(ed);

  // Count characters in document
  let total_chars = doc.chars().count();

  // Return None if starting position is beyond end
  if from >= total_chars {
    return None;
  }

  // Convert starting char index to byte offset (Rust strings are UTF-8 bytes)
  let from_byte = if from == 0 {
    0
  } else {
    // Otherwise, iterate character indices to find byte position of the 'from'-th character
    doc
      .char_indices()
      .nth(from)
      .map(|(b, _)| b)
      .unwrap_or(doc.len())
  };

  // Search substring starting at from_byte for query
  // ? returns None if not found
  let rel = doc[from_byte..].find(q)?;

  // Calculate absolute byte position of match
  let abs_byte = from_byte + rel;

  // Convert byte position back to character index and return
  Some(doc[..abs_byte].chars().count())
}

/// Cached backward search from 'from'-th position
pub fn find_prev_cached(ed: &mut Editor, q: &str, from: usize) -> Option<usize> {
  // Empty query matches nothing
  if q.is_empty() {
    return None;
  }

  // Get cached document
  let doc = get_cached_doc(ed);

  // Convert starting char index to byte offset (Rust strings are UTF-8 bytes)
  let from_byte = if from == 0 {
    0
  } else {
    // Otherwise, iterate character indices to find byte position of the 'from'-th character
    doc
      .char_indices()
      .nth(from)
      .map(|(b, _)| b)
      .unwrap_or(doc.len())
  };

  // Search backward (rfind) in substring before from_byte
  let pos = doc[..from_byte].rfind(q)?;

  // Convert byte position back to character index and return
  Some(doc[..pos].chars().count())
}

/// Find all match start indices (in chars) for query q across the whole document.
/// Sequential by default; when built with feature `parallel-search`, lines are scanned in parallel.
pub fn find_all_positions(ed: &mut Editor, q: &str) -> Vec<usize> {
  if q.is_empty() {
    return vec![];
  }
  let doc = get_cached_doc(ed).to_string();
  let qlen = q.len();
  if qlen == 0 {
    return vec![];
  }

  #[cfg(feature = "parallel-search")]
  {
    // Build (char_offset, line_string) pairs, then search each line in parallel.
    let mut acc = 0usize;
    let parts: Vec<(usize, String)> = doc
      .split_inclusive('\n')
      .map(|line| {
        let base = acc;
        acc += line.chars().count();
        (base, line.to_string())
      })
      .collect();
    let mut hits: Vec<usize> = parts
      .into_par_iter()
      .map(|(base, line)| {
        line
          .match_indices(q)
          .map(|(bidx, _)| base + line[..bidx].chars().count())
          .collect::<Vec<usize>>()
      })
      .reduce(Vec::new, |mut a, mut b| {
        a.append(&mut b);
        a
      });
    hits.sort_unstable();
    hits
  }

  #[cfg(not(feature = "parallel-search"))]
  {
    let mut res = Vec::new();
    let mut start = 0usize;
    while let Some(bpos) = doc[start..].find(q) {
      let abs_b = start + bpos;
      let char_idx = doc[..abs_b].chars().count();
      res.push(char_idx);
      start = abs_b + q.len();
    }
    res
  }
}
