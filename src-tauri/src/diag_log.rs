//! Stack v0.5.13 (P0-2): in-memory diagnostic log ring buffer.
//!
//! The `[muse-sidechat]` history-shape log used to go to `eprintln!` only.
//! On release Android stderr is discarded, so the log never reached logcat
//! and the user had no way to show us what the real Muse history shape
//! looks like — which is exactly the information the poller fixes depend
//! on. This module keeps the last N lines in memory (with a millisecond
//! timestamp prefix), exposes them through the `get_diag_log` /
//! `clear_diag_log` commands, and keeps mirroring every line to stderr so
//! desktop behaviour is unchanged.

use std::collections::VecDeque;
use std::sync::Mutex;

/// Keep the newest 400 lines; one history-shape line is ~200 bytes, so the
/// buffer stays well under 100 KB.
const MAX_LINES: usize = 400;

static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Append one diagnostic line. The line is stored as
/// `<unix_ms>|<text>`; the frontend renders the timestamp as a time.
pub fn diag_log(line: &str) {
  eprintln!("{line}");
  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_millis())
    .unwrap_or(0);
  let stored = format!("{now}|{line}");
  if let Ok(mut log) = LOG.lock() {
    if log.len() >= MAX_LINES {
      log.pop_front();
    }
    log.push_back(stored);
  }
}

/// Snapshot the buffered lines, oldest first.
pub fn diag_log_lines() -> Vec<String> {
  LOG.lock().map(|log| log.iter().cloned().collect()).unwrap_or_default()
}

/// Drop all buffered lines.
pub fn diag_log_clear() {
  if let Ok(mut log) = LOG.lock() {
    log.clear();
  }
}
