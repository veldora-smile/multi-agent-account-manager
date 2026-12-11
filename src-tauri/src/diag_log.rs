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

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Mutex;

/// Keep the newest 400 lines; one history-shape line is ~200 bytes, so the
/// buffer stays well under 100 KB.
const MAX_LINES: usize = 400;

static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Stack v0.5.31 (R1): last line + timestamp per throttle key, for
/// diag_log_throttled below.
static THROTTLED: std::sync::LazyLock<Mutex<HashMap<String, (String, u64)>>> =
  std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Stack v0.5.45 (fix NUL): strip NUL and other control characters
/// (except newline and tab) from a diagnostic line before it is
/// stored or mirrored. A SELinux context string logged from the
/// media cache path carried a trailing NUL byte, which made the
/// exported Diagnosis log itself a binary file: attaching it back
/// to a member was refused as binary, and text tools choked on it.
/// Sanitizing here covers every present and future log source in
/// one place. Pure so the harness can test it.
pub fn sanitize_diag_line(line: &str) -> String {
  line
    .chars()
    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
    .collect()
}

/// Append one diagnostic line. The line is stored as
/// `<unix_ms>|<text>`; the frontend renders the timestamp as a time.
pub fn diag_log(line: &str) {
  let clean = sanitize_diag_line(line);
  let line = clean.as_str();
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

/// Stack v0.5.31 (R1): pure decision for the throttle above — emit
/// when the line changed since the last stored line for the key, or
/// the heartbeat interval passed. Extracted verbatim by the harness.
pub fn throttled_log_should_emit(
  last_line: &str,
  last_ms: u64,
  line: &str,
  now_ms: u64,
  heartbeat_ms: u64,
) -> bool {
  line != last_line || now_ms.saturating_sub(last_ms) >= heartbeat_ms
}

/// Stack v0.5.31 (R1): throttled diag logging for routine per-tick
/// lines. The approval monitor polls every 2 s per account and used
/// to log the full snapshot on EVERY fetch — ~18 lines/min filled
/// the shared 400-line ring in ~22 min, evicting every round/queue
/// line (the stuck 2026-12-09 Review left ZERO round lines in the
/// exported log). A line is stored only when its text changed since
/// the last stored line for `key`, or `heartbeat_ms` passed (so a
/// live-but-idle monitor still shows up). Decisions, real errors and
/// round lines are NOT throttled — only the routine per-fetch noise.
/// `key` should identify the (source, account, reason) triple, e.g.
/// "approval-snapshot:<uuid8>".
pub fn diag_log_throttled(key: &str, line: &str, heartbeat_ms: u64) {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0);
  let should_emit = {
    let Ok(mut state) = THROTTLED.lock() else {
      return;
    };
    let entry = state
      .entry(key.to_string())
      .or_insert_with(|| (String::new(), 0));
    if throttled_log_should_emit(&entry.0, entry.1, line, now_ms, heartbeat_ms) {
      entry.0 = line.to_string();
      entry.1 = now_ms;
      true
    } else {
      false
    }
  };
  if should_emit {
    diag_log(line);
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
