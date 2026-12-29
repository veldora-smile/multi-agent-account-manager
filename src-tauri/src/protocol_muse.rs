use crate::protocol_client::{
  build_protocol_http_client, fetch_media_as_data_url, fetch_media_bytes, DirectUploadAttachment,
  ProtocolOutcome, ProtocolReply, ProtocolReplyBubble,
};
use crate::storage::{
  DirectApprovalOption, DirectApprovalRequest, GroupMediaAttachment, QuotaDetail,
};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

const MUSE_ORIGIN: &str = "https://muse.ai";
const DEFAULT_MUSE_NOISE_WS: &str = "wss://hatch.metaaivm.com/v1/noise";
const DEFAULT_MUSE_SUB_ACTION_ID: &str = "40e0249eeae158685b6a8d0c3b203f53dd4f2c7d63";
const NOISE_PATTERN: &str = "Noise_XX_25519_AESGCM_SHA256";
const MAX_NOISE_CHUNK: usize = 65489;
const MUSE_FS_CHUNK_BYTES: usize = 524_288;
/// Stack v0.5.21 (F5): max bytes for a daemon download (GET /fs/raw
/// or POST /fs/read) — the group file cap (50 MB), not upstream's
/// 12 MiB image / 25 MiB other limits.
pub(crate) const MUSE_DAEMON_DOWNLOAD_MAX_BYTES: usize = 50 * 1024 * 1024;
/// Stack v0.5.41 (D1): total budget for the ONE long retry of a
/// daemon download that timed out on the fast path (15 s / 60 s per
/// leg). A 51 MB file over Noise needs far more than 15 s; the retry
/// shares this single deadline across ALL its legs (GET /fs/raw +
/// POST /fs/read variants), so the worst case is bounded at ~120 s.
/// It must fit the Review hold (35 s is only the poll window — the
/// retry runs in the background and may land after it) and the
/// Review stage timeout (270/630 s).
pub(crate) const MUSE_DAEMON_LONG_RETRY_BUDGET_SECS: u64 = 120;
/// Stack v0.5.41 (D1): max bytes the long retry streams to disk.
/// Disk-bound, not Vec-bound — the fast path's 50 MB in-memory cap
/// does NOT apply here (a 51 MB file must be downloadable at all);
/// the bound is disk space + the media-dir prune cap (500 MB).
pub(crate) const MUSE_DAEMON_LONG_RETRY_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// Stack v0.5.24 (F7): adaptive poll deadline — a turn carrying
/// >= 10 MB of attachments gets 600 s (Muse is slow processing big
/// files; phone-proven: 10 MB+ replies arrive, just late), anything
/// else keeps the 240 s hard deadline. Text-only turns are unchanged;
/// retry/backoff is untouched.
const MUSE_POLL_DEADLINE_SECS: u64 = 240;
const MUSE_POLL_DEADLINE_LARGE_FILE_SECS: u64 = 600;
const MUSE_LARGE_ATTACHMENT_TOTAL_BYTES: u64 = 10 * 1024 * 1024;
/// Stack v0.5.26 (A1): every Noise `ws.send` gets this timeout. A
/// half-open socket can park `send` forever (no TCP FIN arrives), and
/// the turn — plus the member lock and the frontend `busy` flag — hung
/// with it. The read side already had deadlines; the send side did not.
const MUSE_NOISE_SEND_TIMEOUT_SECS: u64 = 10;

/// Stack v0.5.24 (F7): the poll deadline in seconds for a turn —
/// 600 when it carries a large attachment, else 240. Pure, so the
/// harness can test it (the `Instant` arithmetic stays at the call
/// sites, which tokio owns).
fn muse_poll_deadline_secs(has_large_attachment: bool) -> u64 {
  if has_large_attachment {
    MUSE_POLL_DEADLINE_LARGE_FILE_SECS
  } else {
    MUSE_POLL_DEADLINE_SECS
  }
}

/// Stack v0.5.24 (F7): is this turn's TOTAL attachment size large
/// (>= 10 MB)? Pure, so the harness can test the threshold.
/// pub(crate) so the retry re-poll caller in session_manager.rs can
/// apply the SAME threshold instead of duplicating the 10 MB number.
pub(crate) fn muse_is_large_attachment_total(total_bytes: u64) -> bool {
  total_bytes >= MUSE_LARGE_ATTACHMENT_TOTAL_BYTES
}

/// Stack v0.5.26 (E14): is this /fs/write HTTP status worth retrying?
/// 400/401/403/413 are deterministic — bad request, dead auth, file too
/// large — so retrying them 3x only burns time and the turn deadline.
/// 5xx and transport errors are transient and get the retries. Pure,
/// so the harness can test it.
fn muse_fs_write_status_retryable(status: u64) -> bool {
  !matches!(status, 400 | 401 | 403 | 413)
}

/// Stack v0.5.26 (E14): backoff between chunk retries — 300 ms, then
/// 600 ms, then 1.2 s — instead of a flat 300 ms every time. Pure, so
/// the harness can test it.
fn muse_chunk_retry_delay_ms(attempt: u32) -> u64 {
  300 * 2u64.pow(attempt.min(4))
}

/// Stack v0.5.24 (F7): is this turn's TOTAL attachment size large
/// (>= 10 MB)? `DirectUploadAttachment.size` is the file's byte size
/// (frontend `file.size`); `StagedAttachment.size` is bytes on disk.
fn muse_has_large_attachment(
  attachments: &[DirectUploadAttachment],
  staged: &[crate::storage::StagedAttachment],
) -> bool {
  let total: u64 = attachments
    .iter()
    .map(|a| a.size as u64)
    .sum::<u64>()
    + staged.iter().map(|s| s.size).sum::<u64>();
  muse_is_large_attachment_total(total)
}
const CREDS_CACHE_TTL: Duration = Duration::from_secs(240);
const SERVICE_DAEMON: u64 = 0;
const SERVICE_SENTINEL: u64 = 1;

static MUSE_CREDS_CACHE: OnceLock<Mutex<HashMap<String, (MuseGatewayCreds, Instant)>>> = OnceLock::new();
static MUSE_SUB_ACTION_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct MuseAccountStatus {
  pub quota_text: Option<String>,
  pub quota_percent: Option<u8>,
  pub quota_detail: Option<QuotaDetail>,
}

#[derive(Debug, Clone)]
pub struct MuseGatewayCreds {
  pub vm_id: String,
  pub gateway_url: String,
  pub auth_token: String,
  pub notary_token: Option<String>,
}

fn muse_creds_cache_key(cookie_header: &str, proxy_url: Option<&url::Url>) -> String {
  let mut hasher = Sha256::new();
  hasher.update(cookie_header.as_bytes());
  hasher.update(b"|");
  hasher.update(proxy_url.map(|u| u.as_str()).unwrap_or("").as_bytes());
  let digest = hasher.finalize();
  digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn resolve_noise_ws_url(gateway_url: &str) -> url::Url {
  let trimmed = gateway_url.trim();
  if !trimmed.is_empty() {
    let normalized = if trimmed.starts_with("wss://") || trimmed.starts_with("ws://") {
      trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
      format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
      format!("ws://{rest}")
    } else if trimmed.contains('.') {
      format!("wss://{trimmed}")
    } else {
      String::new()
    };
    if let Ok(mut parsed) = url::Url::parse(&normalized) {
      if let Some(host) = parsed.host_str() {
        let low = host.to_ascii_lowercase();
        let is_public_gateway = low == "hatch.metaaivm.com"
          || low.ends_with(".metaaivm.com")
          || low.ends_with(".muse.ai")
          || low.ends_with(".meta.ai");
        if is_public_gateway {
          let cur_path = parsed.path().trim_end_matches('/');
          if cur_path.is_empty() || !cur_path.ends_with("/v1/noise") {
            parsed.set_path("/v1/noise");
          }
          parsed.set_query(None);
          return parsed;
        }
      }
    }
  }
  url::Url::parse(DEFAULT_MUSE_NOISE_WS).unwrap()
}

fn muse_headers(cookie_header: &str) -> reqwest::header::HeaderMap {
  let mut h = reqwest::header::HeaderMap::new();
  if let Ok(v) = reqwest::header::HeaderValue::from_str(cookie_header) {
    h.insert(reqwest::header::COOKIE, v);
  }
  h.insert(
    reqwest::header::ORIGIN,
    reqwest::header::HeaderValue::from_static(MUSE_ORIGIN),
  );
  h.insert(
    reqwest::header::REFERER,
    reqwest::header::HeaderValue::from_static("https://muse.ai/"),
  );
  h.insert(
    reqwest::header::ACCEPT,
    reqwest::header::HeaderValue::from_static("application/json"),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-ch-ua"),
    reqwest::header::HeaderValue::from_static("\"Chromium\";v=\"136\", \"Google Chrome\";v=\"136\", \"Not.A/Brand\";v=\"99\""),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-ch-ua-mobile"),
    reqwest::header::HeaderValue::from_static("?0"),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-ch-ua-platform"),
    reqwest::header::HeaderValue::from_static("\"macOS\""),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-fetch-site"),
    reqwest::header::HeaderValue::from_static("same-origin"),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-fetch-mode"),
    reqwest::header::HeaderValue::from_static("cors"),
  );
  h.insert(
    reqwest::header::HeaderName::from_static("sec-fetch-dest"),
    reqwest::header::HeaderValue::from_static("empty"),
  );
  h
}

/// Stack v0.5.58: classify an /api/auth/check response. NeedsAuth is
/// reserved for proof the session is really dead — HTTP 401, or HTTP
/// 200 with an explicit ok=false. Everything else (403 WAF/rate-limit,
/// 429, 5xx gateway JSON, unparseable body) is a failed CHECK, not a
/// logout: the old mapping folded all of those into NeedsAuth, one
/// transient platform error stamped the account LoggedOut in the
/// store, and the dashboard then showed "Session expired" forever
/// because refresh never rechecked logged-out accounts. Pure so the
/// harness can test the mapping.
pub fn classify_auth_check_response(status: u16, body_text: &str) -> ProtocolOutcome<bool> {
  if status == 401 {
    return ProtocolOutcome::NeedsAuth(crate::ui_strings::tr("Muse login expired"));
  }
  if status == 200 {
    if let Ok(v) = serde_json::from_str::<Value>(body_text) {
      match v.get("ok").and_then(|b| b.as_bool()) {
        Some(true) => return ProtocolOutcome::Ok(true),
        Some(false) => {
          return ProtocolOutcome::NeedsAuth(crate::ui_strings::tr("Muse session is not signed in"));
        }
        None => {}
      }
    }
  }
  ProtocolOutcome::FallbackWebView(format!(
    "Muse auth check failed (HTTP {status}); session state kept"
  ))
}

pub async fn auth_check(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
) -> ProtocolOutcome<bool> {
  // Stack v0.5.58: an empty cookie header (export Ok but empty) is
  // transient, same as a failed export (A4) — never proof of logout.
  if cookie_header.trim().is_empty() {
    return ProtocolOutcome::FallbackWebView(
      crate::ui_strings::tr("Muse cookie header empty (transient); session state kept"),
    );
  }
  let Ok(client) = build_protocol_http_client(proxy_url, 15) else {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Failed to initialize the Muse protocol client"));
  };
  let resp = match client
    .post(format!("{MUSE_ORIGIN}/api/auth/check"))
    .headers(muse_headers(cookie_header))
    .json(&serde_json::json!({}))
    .send()
    .await
  {
    Ok(r) => r,
    Err(e) => return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Muse auth request failed: {}", &[&e.to_string()])),
  };
  let status = resp.status().as_u16();
  let body_text = resp.text().await.unwrap_or_default();
  classify_auth_check_response(status, &body_text)
}

fn format_muse_reset_epoch(raw_ts: f64) -> Option<String> {
  if raw_ts <= 1_000_000_000.0 {
    return None;
  }
  let secs = if raw_ts > 100_000_000_000.0 {
    (raw_ts / 1000.0).round() as i64
  } else {
    raw_ts.round() as i64
  };
  let now_secs = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_secs() as i64)
    .unwrap_or(0);
  let diff = secs - now_secs;
  if diff <= 60 {
    return Some(crate::ui_strings::tr("即将重置"));
  }
  let mins = (diff + 59) / 60;
  if mins < 60 {
    return Some(crate::ui_strings::tr_fmt("约 {mins} 分钟后重置", &[&(mins).to_string()]));
  }
  let hours = mins / 60;
  if hours < 24 {
    return Some(crate::ui_strings::tr_fmt("约 {hours} 小时后重置", &[&(hours).to_string()]));
  }
  let days = (hours + 11) / 24;
  Some(crate::ui_strings::tr_fmt("约 {days} 天后重置", &[&(days).to_string()]))
}

fn map_muse_subscription_value(node: &Value) -> Option<(Option<String>, Option<u8>, QuotaDetail)> {
  let s = if node.get("subscription").and_then(|sub| sub.get("usage")).is_some() {
    node.get("subscription")?
  } else {
    node
  };
  let u = s.get("usage")?.as_object()?;
  let has_usage_keys = ["state", "percentUsed", "percent_used", "quotaStatus", "quota_status"]
    .iter()
    .any(|k| u.contains_key(*k));
  if !has_usage_keys {
    return None;
  }
  let sub_type = s
    .get("subscriptionType")
    .or_else(|| s.get("subscription_type"))
    .and_then(|v| v.as_str())
    .unwrap_or("");
  let tier_name = s
    .get("tier")
    .and_then(|t| t.get("name"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty());
  let plan_label = s
    .get("usageRowLabel")
    .or_else(|| s.get("usage_row_label"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty())
    .or(tier_name)
    .unwrap_or(match sub_type {
      "PAID" => crate::ui_strings::tr_static("订阅版"),
      "COMPLIMENTARY" => crate::ui_strings::tr_static("赠送版"),
      "FREE" => crate::ui_strings::tr_static("免费版"),
      _ => crate::ui_strings::tr_static("基础额度"),
    })
    .to_string();

  let state_str = u.get("state").and_then(|v| v.as_str()).unwrap_or("");
  let q_status = u
    .get("quotaStatus")
    .or_else(|| u.get("quota_status"))
    .and_then(|v| v.as_str())
    .unwrap_or("");
  let raw_pct = u
    .get("percentUsed")
    .or_else(|| u.get("percent_used"))
    .and_then(|v| v.as_f64());
  let plan_used_percent = if state_str != "UNLIMITED" {
    if let Some(p) = raw_pct.filter(|p| p.is_finite()) {
      Some(p.round().clamp(0.0, 100.0) as u8)
    } else if q_status == "DEPLETED" {
      Some(100)
    } else {
      None
    }
  } else {
    None
  };

  let raw_val = s
    .get("usageRowValueLabel")
    .or_else(|| s.get("usage_row_value_label"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty())
    .map(ToString::to_string);
  let plan_value = raw_val.unwrap_or_else(|| {
    if state_str == "UNLIMITED" {
      crate::ui_strings::tr("无限额度")
    } else if let Some(up) = plan_used_percent {
      crate::ui_strings::tr_fmt("已使用 {up}%", &[&(up).to_string()])
    } else if q_status == "DEPLETED" {
      crate::ui_strings::tr("已用尽")
    } else if q_status == "LOW" {
      crate::ui_strings::tr("额度偏低")
    } else {
      crate::ui_strings::tr("额度充足")
    }
  });

  let mut plan_subtext = s
    .get("statusSubtitle")
    .or_else(|| s.get("status_subtitle"))
    .or_else(|| s.get("usageRowFooter"))
    .or_else(|| s.get("usage_row_footer"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty())
    .map(ToString::to_string);
  if plan_subtext.is_none() {
    if let Some(ts) = u
      .get("resetsAt")
      .or_else(|| u.get("resets_at"))
      .and_then(|v| v.as_f64())
    {
      plan_subtext = format_muse_reset_epoch(ts);
    }
  }

  let topup_val = s
    .get("topupRowValueLabel")
    .or_else(|| s.get("topup_row_value_label"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty())
    .map(ToString::to_string);
  let topup_bal = s
    .get("topupBalance")
    .or_else(|| s.get("topup_balance"))
    .and_then(|v| v.as_f64());
  let topup_tot = s
    .get("topupTotal")
    .or_else(|| s.get("topup_total"))
    .and_then(|v| v.as_f64());

  let (extra_label, extra_value, extra_subtext, extra_used_percent) =
    if topup_val.is_some() || topup_tot.is_some_and(|t| t > 0.0) {
      let label = s
        .get("topupRowLabel")
        .or_else(|| s.get("topup_row_label"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(crate::ui_strings::tr_static("额外的使用额度"))
        .to_string();
      let used_pct = topup_tot
        .filter(|t| *t > 0.0)
        .zip(topup_bal)
        .map(|(t, b)| (((t - b) / t) * 100.0).round().clamp(0.0, 100.0) as u8);
      let val = topup_val.or_else(|| used_pct.map(|p| crate::ui_strings::tr_fmt("已使用 {p}%", &[&(p).to_string()])));
      (Some(label), val, Some(crate::ui_strings::tr("从不过期")), used_pct)
    } else {
      (None, None, None, None)
    };

  let rem_pct = plan_used_percent.map(|p| 100u8.saturating_sub(p));
  let detail = QuotaDetail {
    plan_label,
    plan_value: plan_value.clone(),
    plan_subtext,
    plan_used_percent,
    extra_label,
    extra_value,
    extra_subtext,
    extra_used_percent,
    plan_window_kind: None,
    extra_window_kind: None,
  };
  Some((Some(plan_value), rem_pct, detail))
}

fn find_muse_sub_in_value(val: &Value, depth: u8) -> Option<(Option<String>, Option<u8>, QuotaDetail)> {
  if depth > 4 {
    return None;
  }
  if let Some(found) = map_muse_subscription_value(val) {
    return Some(found);
  }
  match val {
    Value::Object(map) => {
      for child in map.values() {
        if let Some(found) = find_muse_sub_in_value(child, depth + 1) {
          return Some(found);
        }
      }
    }
    Value::Array(arr) => {
      for child in arr {
        if let Some(found) = find_muse_sub_in_value(child, depth + 1) {
          return Some(found);
        }
      }
    }
    _ => {}
  }
  None
}

fn parse_muse_subscription_response(body: &str) -> Option<(Option<String>, Option<u8>, QuotaDetail)> {
  for line in body.lines() {
    let trimmed = line.trim();
    let Some(start) = trimmed.find(['{', '[']) else {
      continue;
    };
    if let Ok(val) = serde_json::from_str::<Value>(&trimmed[start..]) {
      if let Some(found) = find_muse_sub_in_value(&val, 0) {
        return Some(found);
      }
    }
  }
  None
}

fn extract_muse_sub_action_id_from_script(js: &str) -> Option<String> {
  let needle = "fetchSubscriptionAction";
  let pos = js.find(needle)?;
  let window_start = pos.saturating_sub(220);
  let slice = &js[window_start..pos];
  let ref_idx = slice.rfind("createServerReference").unwrap_or(0);
  for part in slice[ref_idx..].split('"').rev() {
    if (32..=64).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit()) {
      return Some(part.to_string());
    }
  }
  None
}

async fn discover_muse_sub_action_id(
  client: &reqwest::Client,
  cookie_header: &str,
) -> Option<String> {
  let html = client
    .get(format!("{MUSE_ORIGIN}/"))
    .headers(muse_headers(cookie_header))
    .send()
    .await
    .ok()?
    .text()
    .await
    .ok()?;
  let mut script_paths = Vec::new();
  let mut rest = html.as_str();
  while let Some(idx) = rest.find("/_next/static/") {
    let sub = &rest[idx..];
    if let Some(end) = sub.find(['"', '\'']) {
      let path = &sub[..end];
      if path.ends_with(".js") && !script_paths.contains(&path.to_string()) {
        script_paths.push(path.to_string());
        if script_paths.len() >= 12 {
          break;
        }
      }
      rest = &sub[end..];
    } else {
      break;
    }
  }
  for path in script_paths {
    if let Ok(resp) = client
      .get(format!("{MUSE_ORIGIN}{path}"))
      .headers(muse_headers(cookie_header))
      .send()
      .await
    {
      if let Ok(js) = resp.text().await {
        if let Some(id) = extract_muse_sub_action_id_from_script(&js) {
          return Some(id);
        }
      }
    }
  }
  None
}

async fn post_muse_sub_action(
  client: &reqwest::Client,
  cookie_header: &str,
  action_id: &str,
) -> Option<(Option<String>, Option<u8>, QuotaDetail)> {
  let mut h = muse_headers(cookie_header);
  h.insert(
    reqwest::header::ACCEPT,
    reqwest::header::HeaderValue::from_static("text/x-component"),
  );
  h.insert(
    reqwest::header::CONTENT_TYPE,
    reqwest::header::HeaderValue::from_static("text/plain;charset=UTF-8"),
  );
  if let Ok(v) = reqwest::header::HeaderValue::from_str(action_id) {
    h.insert(reqwest::header::HeaderName::from_static("next-action"), v);
  }
  let resp = client
    .post(format!("{MUSE_ORIGIN}/"))
    .headers(h)
    .body("[{\"includeAgreement\":true}]")
    .send()
    .await
    .ok()?;
  if !resp.status().is_success() {
    return None;
  }
  let body = resp.text().await.ok()?;
  parse_muse_subscription_response(&body)
}

pub async fn fetch_account_status(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
) -> ProtocolOutcome<MuseAccountStatus> {
  match auth_check(proxy_url, cookie_header).await {
    ProtocolOutcome::NeedsAuth(msg) => return ProtocolOutcome::NeedsAuth(msg),
    ProtocolOutcome::FallbackWebView(msg) => return ProtocolOutcome::FallbackWebView(msg),
    ProtocolOutcome::Ok(_) | ProtocolOutcome::NeedsApproval { .. } => {}
  }
  let Ok(client) = build_protocol_http_client(proxy_url, 15) else {
    return ProtocolOutcome::Ok(MuseAccountStatus {
      quota_text: None,
      quota_percent: None,
      quota_detail: None,
    });
  };
  let action_id = MUSE_SUB_ACTION_ID
    .get_or_init(|| Mutex::new(None))
    .lock()
    .ok()
    .and_then(|g| g.clone())
    .unwrap_or_else(|| DEFAULT_MUSE_SUB_ACTION_ID.to_string());

  let mut parsed = post_muse_sub_action(&client, cookie_header, &action_id).await;
  if parsed.is_none() {
    if let Some(fresh_id) = discover_muse_sub_action_id(&client, cookie_header).await {
      if fresh_id != action_id {
        if let Ok(mut g) = MUSE_SUB_ACTION_ID.get_or_init(|| Mutex::new(None)).lock() {
          *g = Some(fresh_id.clone());
        }
        parsed = post_muse_sub_action(&client, cookie_header, &fresh_id).await;
      }
    }
  }

  let (quota_text, quota_percent, quota_detail) = match parsed {
    Some((qt, qp, qd)) => (qt, qp, Some(qd)),
    None => (None, None, None),
  };
  ProtocolOutcome::Ok(MuseAccountStatus {
    quota_text,
    quota_percent,
    quota_detail,
  })
}

pub async fn fetch_gateway_creds(
  client: &reqwest::Client,
  cookie_header: &str,
) -> ProtocolOutcome<MuseGatewayCreds> {
  let _ = client
    .post(format!("{MUSE_ORIGIN}/api/hatch/vm/wake"))
    .headers(muse_headers(cookie_header))
    .json(&serde_json::json!({ "retry_count": 0 }))
    .send()
    .await;

  let mut leased: Option<(String, String, String)> = None;
  for vm_type in ["standard", "hatch_vm"] {
    let resp = match client
      .post(format!("{MUSE_ORIGIN}/api/hatch/lease-vm"))
      .headers(muse_headers(cookie_header))
      .json(&serde_json::json!({ "vmType": vm_type }))
      .send()
      .await
    {
      Ok(r) => r,
      Err(e) => return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Muse lease-vm failed: {}", &[&e.to_string()])),
    };
    if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
      return ProtocolOutcome::NeedsAuth(crate::ui_strings::tr("Muse login expired"));
    }
    if !resp.status().is_success() {
      continue;
    }
    if let Ok(v) = resp.json::<Value>().await {
      let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("");
      let gw = v.get("gatewayUrl").and_then(|s| s.as_str()).unwrap_or("");
      let vm_name = v.get("vmName").and_then(|s| s.as_str()).unwrap_or("");
      let vm_id = v
        .get("vmId")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(vm_name);
      if status == "assigned" && !gw.is_empty() && !vm_id.is_empty() {
        leased = Some((
          vm_id.to_string(),
          if vm_name.is_empty() { vm_id.to_string() } else { vm_name.to_string() },
          gw.to_string(),
        ));
        break;
      }
    }
  }

  let Some((vm_id, vm_name, gateway_url)) = leased else {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Muse VM not assigned yet. Falling back to WebView."));
  };

  let mut tok_resp = match client
    .post(format!("{MUSE_ORIGIN}/api/hatch/token"))
    .headers(muse_headers(cookie_header))
    .json(&serde_json::json!({ "vmAddress": gateway_url, "vmName": vm_name }))
    .send()
    .await
  {
    Ok(r) => r,
    Err(e) => return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Failed to get the Muse token: {}", &[&e.to_string()])),
  };
  // Stack v0.5.26 (A4): check the HTTP status BEFORE parsing the body
  // as JSON — a 401/403 (dead session), a 5xx (HTML error page) and a
  // genuine 200 with a broken body are three different failures, and
  // collapsing them all into "Invalid Muse token JSON" hid the real
  // cause (Miller, 2026-12-08) and left Retry/Sync with no recovery
  // path. 5xx gets one immediate retry, then a clear server-error
  // message; only a 200 with a non-JSON body keeps the old message.
  if tok_resp.status().is_server_error() {
    if let Ok(r) = client
      .post(format!("{MUSE_ORIGIN}/api/hatch/token"))
      .headers(muse_headers(cookie_header))
      .json(&serde_json::json!({ "vmAddress": gateway_url, "vmName": vm_name }))
      .send()
      .await
    {
      tok_resp = r;
    }
  }
  let tok_status = tok_resp.status().as_u16();
  if tok_status == 401 || tok_status == 403 {
    return ProtocolOutcome::NeedsAuth(crate::ui_strings::tr("Muse login expired"));
  }
  if !tok_resp.status().is_success() {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt(
      "Muse token request failed (HTTP {}), try again later",
      &[&tok_status.to_string()],
    ));
  }
  let Ok(tok_json) = tok_resp.json::<Value>().await else {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Invalid Muse token JSON"));
  };
  let Some(auth_token) = tok_json.get("token").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) else {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Muse is missing the gateway auth_token"));
  };

  let mut notary_token = tok_json
    .get("notary_token")
    .and_then(|s| s.as_str())
    .map(ToString::to_string);
  if notary_token.is_none() {
    if let Ok(nr) = client
      .post(format!("{MUSE_ORIGIN}/api/hatch/noise-notary-token"))
      .headers(muse_headers(cookie_header))
      .json(&serde_json::json!({ "vmName": vm_name }))
      .send()
      .await
    {
      if let Ok(nv) = nr.json::<Value>().await {
        notary_token = nv
          .get("notaryToken")
          .or_else(|| nv.get("notary_token"))
          .and_then(|s| s.as_str())
          .map(ToString::to_string);
      }
    }
  }
  if notary_token
    .as_deref()
    .is_some_and(|t| t.starts_with("delegation."))
  {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Confidential VM (CVM) needs web proof. Falling back to WebView automatically."));
  }

  ProtocolOutcome::Ok(MuseGatewayCreds {
    vm_id,
    gateway_url,
    auth_token: auth_token.to_string(),
    notary_token,
  })
}

pub struct PbWriter(Vec<u8>);

impl PbWriter {
  pub fn new() -> Self {
    Self(Vec::new())
  }
  fn varint(&mut self, mut v: u64) {
    while v > 0x7f {
      self.0.push(((v & 0x7f) as u8) | 0x80);
      v >>= 7;
    }
    self.0.push(v as u8);
  }
  fn tag(&mut self, field: u32, wire: u32) {
    self.varint(((field << 3) | wire) as u64);
  }
  pub fn uint(mut self, field: u32, v: u64) -> Self {
    self.tag(field, 0);
    self.varint(v);
    self
  }
  pub fn bool(self, field: u32, v: bool) -> Self {
    self.uint(field, if v { 1 } else { 0 })
  }
  pub fn bytes(mut self, field: u32, v: &[u8]) -> Self {
    self.tag(field, 2);
    self.varint(v.len() as u64);
    self.0.extend_from_slice(v);
    self
  }
  pub fn string(self, field: u32, v: &str) -> Self {
    self.bytes(field, v.as_bytes())
  }
  pub fn finish(self) -> Vec<u8> {
    self.0
  }
}

pub struct PbField<'a> {
  pub field: u32,
  pub int: Option<u64>,
  pub bytes: Option<&'a [u8]>,
}

pub fn pb_decode(buf: &[u8]) -> Result<Vec<PbField<'_>>, String> {
  let mut out = Vec::new();
  let mut pos = 0usize;
  let read_varint = |p: &mut usize| -> Result<u64, String> {
    let mut res = 0u64;
    let mut shift = 0u32;
    loop {
      if *p >= buf.len() {
        return Err(crate::ui_strings::tr("pb: truncated varint"));
      }
      let b = buf[*p];
      *p += 1;
      res |= ((b & 0x7f) as u64) << shift;
      if (b & 0x80) == 0 {
        return Ok(res);
      }
      shift += 7;
      if shift > 63 {
        return Err(crate::ui_strings::tr("pb: varint overflow"));
      }
    }
  };
  while pos < buf.len() {
    let key = read_varint(&mut pos)? as u32;
    let field = key >> 3;
    let wire = key & 7;
    if field == 0 {
      return Err(crate::ui_strings::tr("pb: field 0"));
    }
    match wire {
      0 => {
        let v = read_varint(&mut pos)?;
        out.push(PbField { field, int: Some(v), bytes: None });
      }
      2 => {
        let len = read_varint(&mut pos)? as usize;
        if pos + len > buf.len() {
          return Err(crate::ui_strings::tr("pb: truncated bytes"));
        }
        out.push(PbField {
          field,
          int: None,
          bytes: Some(&buf[pos..pos + len]),
        });
        pos += len;
      }
      1 => pos = (pos + 8).min(buf.len()),
      5 => pos = (pos + 4).min(buf.len()),
      _ => return Err(crate::ui_strings::tr_fmt("pb: unsupported wire {}", &[&wire.to_string()])),
    }
  }
  Ok(out)
}

fn pb_get<'a>(fields: &'a [PbField<'a>], n: u32) -> Option<&'a PbField<'a>> {
  fields.iter().find(|f| f.field == n)
}

fn encrypt_noise_request(
  transport: &mut snow::StatelessTransportState,
  send_nonce: &mut u64,
  stream_id: u64,
  service: u64,
  verb: &str,
  path: &str,
  body: &[u8],
) -> Result<Vec<Vec<u8>>, String> {
  let mut app = PbWriter::new()
    .string(1, verb)
    .string(2, path)
    .bytes(
      3,
      &PbWriter::new()
        .string(1, "Accept-Encoding")
        .string(2, "identity")
        .finish(),
    );
  if verb != "GET" || !body.is_empty() {
    app = app.bytes(
      3,
      &PbWriter::new()
        .string(1, "content-type")
        .string(2, "application/json")
        .finish(),
    );
  }
  if !body.is_empty() {
    app = app.bytes(4, body);
  }
  let app_bytes = app.bool(5, true).finish();
  let service_frame = PbWriter::new().uint(1, stream_id).bytes(2, &app_bytes).finish();
  let mut sr_writer = PbWriter::new();
  if service != 0 {
    sr_writer = sr_writer.uint(1, service);
  }
  let service_req = sr_writer.bytes(2, &service_frame).finish();

  let total = ((service_req.len() + MAX_NOISE_CHUNK - 1) / MAX_NOISE_CHUNK).max(1);
  let chunk_id: u64 = rand::random();
  let mut frames = Vec::with_capacity(total);
  for i in 0..total {
    let start = i * MAX_NOISE_CHUNK;
    let end = ((i + 1) * MAX_NOISE_CHUNK).min(service_req.len());
    let plain = PbWriter::new()
      .uint(1, chunk_id)
      .uint(2, i as u64)
      .uint(3, total as u64)
      .bytes(4, &service_req[start..end])
      .finish();
    let mut out = vec![0u8; plain.len() + 16];
    let n = transport
      .write_message(*send_nonce, &plain, &mut out)
      .map_err(|e| crate::ui_strings::tr_fmt("Noise encryption frame failed: {}", &[&e.to_string()]))?;
    *send_nonce += 1;
    out.truncate(n);
    frames.push(out);
  }
  Ok(frames)
}

async fn get_cached_or_fetch_creds(
  client: &reqwest::Client,
  cookie_header: &str,
  proxy_url: Option<&url::Url>,
  force_refresh: bool,
) -> ProtocolOutcome<MuseGatewayCreds> {
  let key = muse_creds_cache_key(cookie_header, proxy_url);
  let cache = MUSE_CREDS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
  if force_refresh {
    if let Ok(mut guard) = cache.lock() {
      guard.remove(&key);
    }
  } else if let Ok(mut guard) = cache.lock() {
    if let Some((creds, exp)) = guard.get(&key) {
      if Instant::now() < *exp {
        return ProtocolOutcome::Ok(creds.clone());
      }
      guard.remove(&key);
    }
  }

  match fetch_gateway_creds(client, cookie_header).await {
    ProtocolOutcome::Ok(creds) => {
      if let Ok(mut guard) = cache.lock() {
        if guard.len() > 64 {
          guard.clear();
        }
        guard.insert(key, (creds.clone(), Instant::now() + CREDS_CACHE_TTL));
      }
      ProtocolOutcome::Ok(creds)
    }
    // Stack v0.5.26 (A4): a proven-dead session must not keep its
    // cached creds for the rest of the 240 s TTL — evict now so the
    // next turn (or a Retry) re-fetches a fresh lease + token instead
    // of reusing the dead one and failing the same way again.
    ProtocolOutcome::NeedsAuth(m) => {
      muse_evict_creds_cache(cookie_header, proxy_url);
      ProtocolOutcome::NeedsAuth(m)
    }
    other => other,
  }
}

/// Stack v0.5.26 (A4): drop one account's cached gateway creds, keyed
/// by cookie hash + proxy (see `muse_creds_cache_key`). The caller is
/// the session manager when it maps a token failure to NeedsAuth, so a
/// re-login actually takes effect instead of the stale cache winning.
pub(crate) fn muse_evict_creds_cache(cookie_header: &str, proxy_url: Option<&url::Url>) {
  let key = muse_creds_cache_key(cookie_header, proxy_url);
  if let Some(cache) = MUSE_CREDS_CACHE.get() {
    if let Ok(mut guard) = cache.lock() {
      guard.remove(&key);
    }
  }
}

enum MuseReadErr {
  Timeout,
  Fatal(String),
}

enum MuseStreamEvent {
  Response {
    stream_id: u64,
    status: u64,
    body: Vec<u8>,
    end_body: bool,
  },
  BodyChunk {
    stream_id: u64,
    data: Vec<u8>,
    end_body: bool,
  },
  Reset {
    stream_id: u64,
    code: u64,
    reason: String,
  },
}

struct MuseNoiseConn {
  ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
  transport: snow::StatelessTransportState,
  send_nonce: u64,
  recv_nonce: u64,
  assemblies: HashMap<u64, HashMap<usize, Vec<u8>>>,
  next_stream_id: u64,
  sub_line_buf: String,
  // Stack v0.5.14 (P1-6): each queued sub-line carries the stream id
  // of the frame it came from, so the side-chat poller can tell its own
  // stream POST's live deltas (stream_id == stream_sid) apart from the
  // subscribe channel's main-chat events (stream_id 1 / other). The
  // main-chat path ignores the id (it mixes both channels by design).
  queued_sub_lines: VecDeque<(u64, String)>,
}

/// Stack v0.5.41 (D1): the payload half of fetch_daemon_file_bytes_
/// timeout, factored out verbatim so the harness can test it. A leg's
/// raw response bytes become (file bytes, detected mime), or None
/// when the payload is over max_bytes. A 0-byte file is a file
/// (v0.5.37 M13). A JSON envelope ({...} with data_base64 /
/// content_base64 / content / data) is decoded first; anything else
/// is the raw file bytes. Pure.
fn muse_extract_daemon_payload_bytes(
  bytes: Vec<u8>,
  max_bytes: usize,
) -> Option<(Vec<u8>, Option<String>)> {
  if bytes.is_empty() {
    return Some((Vec::new(), None));
  }
  if bytes.first().copied() == Some(0x7B) {
    if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
      let mime_opt = val
        .get("mime_type")
        .or_else(|| val.get("content_type"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
      if let Some(b64) = val
        .get("data_base64")
        .or_else(|| val.get("content_base64"))
        .or_else(|| val.get("content"))
        .or_else(|| val.get("data"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
      {
        let pure_b64 = b64
          .strip_prefix("data:")
          .and_then(|rest| rest.split_once(',').map(|(_, p)| p))
          .unwrap_or(b64);
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(pure_b64) {
          if !decoded.is_empty() && decoded.len() <= max_bytes {
            let detected = detect_mime_from_magic(&decoded)
              .map(ToString::to_string)
              .or(mime_opt);
            return Some((decoded, detected));
          }
        }
      }
    }
  }
  if bytes.len() <= max_bytes {
    let detected = detect_mime_from_magic(&bytes).map(ToString::to_string);
    return Some((bytes, detected));
  }
  None
}

impl MuseNoiseConn {
  fn alloc_stream_id(&mut self) -> u64 {
    let id = self.next_stream_id;
    self.next_stream_id = self.next_stream_id.saturating_add(1);
    id
  }

  async fn send_request_with_id(
    &mut self,
    stream_id: u64,
    service: u64,
    verb: &str,
    path: &str,
    body: &[u8],
  ) -> Result<(), String> {
    let frames = encrypt_noise_request(
      &mut self.transport,
      &mut self.send_nonce,
      stream_id,
      service,
      verb,
      path,
      body,
    )?;
    for f in frames {
      // Stack v0.5.26 (A1): time-box the send — a half-open socket
      // parks `ws.send` forever, and the turn (member lock + frontend
      // `busy`) hung with it. On timeout close the connection so the
      // next attempt starts from a fresh socket instead of reusing a
      // dead one.
      match tokio::time::timeout(
        Duration::from_secs(MUSE_NOISE_SEND_TIMEOUT_SECS),
        self.ws.send(Message::Binary(f.into())),
      )
      .await
      {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
          return Err(crate::ui_strings::tr_fmt(
            "Muse Noise 发送帧失败: {e}",
            &[&(e).to_string()],
          ));
        }
        Err(_) => {
          let _ = self.ws.close(None).await;
          return Err(crate::ui_strings::tr("Muse Noise send timed out (connection closed)"));
        }
      }
    }
    Ok(())
  }

  async fn read_next_event(&mut self, timeout: Duration) -> Result<MuseStreamEvent, MuseReadErr> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
      let now = tokio::time::Instant::now();
      if now >= deadline {
        return Err(MuseReadErr::Timeout);
      }
      let next_msg = tokio::time::timeout(deadline - now, self.ws.next()).await;
      let raw_ws = match next_msg {
        Ok(Some(Ok(Message::Binary(b)))) => b,
        Ok(Some(Ok(_))) => continue,
        Ok(_) => return Err(MuseReadErr::Fatal(crate::ui_strings::tr("Muse Noise connection closed"))),
        Err(_) => return Err(MuseReadErr::Timeout),
      };
      let mut plain = vec![0u8; raw_ws.len() + 32];
      let pn = self
        .transport
        .read_message(self.recv_nonce, &raw_ws, &mut plain)
        .map_err(|e| MuseReadErr::Fatal(crate::ui_strings::tr_fmt("Muse Noise decryption failed: {}", &[&e.to_string()])))?;
      self.recv_nonce += 1;
      let Ok(nf) = pb_decode(&plain[..pn]) else {
        continue;
      };
      let chunk_id = pb_get(&nf, 1).and_then(|f| f.int).unwrap_or(0);
      let idx = pb_get(&nf, 2).and_then(|f| f.int).unwrap_or(0) as usize;
      let total = pb_get(&nf, 3).and_then(|f| f.int).unwrap_or(1) as usize;
      let part = pb_get(&nf, 4).and_then(|f| f.bytes).unwrap_or(&[]);

      let whole = if total <= 1 {
        part.to_vec()
      } else {
        let entry = self.assemblies.entry(chunk_id).or_default();
        entry.insert(idx, part.to_vec());
        if entry.len() < total {
          continue;
        }
        let mut joined = Vec::new();
        for i in 0..total {
          if let Some(p) = entry.get(&i) {
            joined.extend_from_slice(p);
          }
        }
        self.assemblies.remove(&chunk_id);
        joined
      };

      let Ok(sr) = pb_decode(&whole) else {
        continue;
      };
      let Some(sf_bytes) = pb_get(&sr, 1).and_then(|f| f.bytes) else {
        continue;
      };
      let Ok(sf) = pb_decode(sf_bytes) else {
        continue;
      };
      let stream_id = pb_get(&sf, 1).and_then(|f| f.int).unwrap_or(0);

      if let Some(r_bytes) = pb_get(&sf, 3).and_then(|f| f.bytes) {
        if let Ok(rf) = pb_decode(r_bytes) {
          let status = pb_get(&rf, 1).and_then(|f| f.int).unwrap_or(200);
          let body = pb_get(&rf, 3)
            .and_then(|b| b.bytes)
            .map(|b| b.to_vec())
            .unwrap_or_default();
          let end_body = pb_get(&rf, 4).and_then(|b| b.int).unwrap_or(0) != 0;
          return Ok(MuseStreamEvent::Response {
            stream_id,
            status,
            body,
            end_body,
          });
        }
      } else if let Some(bc_bytes) = pb_get(&sf, 4).and_then(|f| f.bytes) {
        if let Ok(bf) = pb_decode(bc_bytes) {
          let data = pb_get(&bf, 1)
            .and_then(|b| b.bytes)
            .map(|b| b.to_vec())
            .unwrap_or_default();
          let end_body = pb_get(&bf, 2).and_then(|b| b.int).unwrap_or(0) != 0;
          return Ok(MuseStreamEvent::BodyChunk {
            stream_id,
            data,
            end_body,
          });
        }
      } else if let Some(rst_bytes) = pb_get(&sf, 5).and_then(|f| f.bytes) {
        if let Ok(rst) = pb_decode(rst_bytes) {
          let code = pb_get(&rst, 1).and_then(|f| f.int).unwrap_or(0);
          let reason = pb_get(&rst, 2)
            .and_then(|b| b.bytes)
            .map(|b| String::from_utf8_lossy(b).to_string())
            .unwrap_or_default();
          return Ok(MuseStreamEvent::Reset {
            stream_id,
            code,
            reason,
          });
        }
      }
    }
  }

  // Stack v0.5.14 (P1-6): tag each completed line with the stream id
  // of the frame that completed it, so the poller can attribute live
  // deltas to the side-chat stream POST. (A line split across frames
  // from different streams takes the last frame's id — in practice
  // each event arrives as one frame, as the main-chat path relies on.)
  fn push_sub_bytes(&mut self, stream_id: u64, bytes: &[u8]) {
    if bytes.is_empty() {
      return;
    }
    self.sub_line_buf.push_str(&String::from_utf8_lossy(bytes));
    while let Some(pos) = self.sub_line_buf.find('\n') {
      let line: String = self.sub_line_buf.drain(..=pos).collect();
      let trimmed = line.trim();
      if !trimmed.is_empty() {
        self.queued_sub_lines.push_back((stream_id, trimmed.to_string()));
      }
    }
    let trimmed = self.sub_line_buf.trim();
    if !trimmed.is_empty() && trimmed.ends_with('}') && serde_json::from_str::<Value>(trimmed).is_ok() {
      let whole = std::mem::take(&mut self.sub_line_buf);
      self.queued_sub_lines.push_back((stream_id, whole.trim().to_string()));
    }
  }

  async fn await_subscribe_ack(&mut self, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
      let now = tokio::time::Instant::now();
      if now >= deadline {
        break;
      }
      match self.read_next_event(deadline - now).await {
        Ok(MuseStreamEvent::Response { stream_id: 1, body, .. }) => {
          self.push_sub_bytes(1, &body);
          break;
        }
        Ok(MuseStreamEvent::Response { stream_id, body, .. }) => {
          self.push_sub_bytes(stream_id, &body);
        }
        Ok(MuseStreamEvent::BodyChunk { stream_id, data, .. }) => {
          self.push_sub_bytes(stream_id, &data);
        }
        Ok(MuseStreamEvent::Reset { stream_id: 1, .. }) | Err(_) => break,
        Ok(MuseStreamEvent::Reset { .. }) => {}
      }
    }
  }

  // Stack v0.5.21 (F5): raw-bytes unary Noise call, ported from
  // upstream v0.6.0 (`unary_raw`). This is unary_json's loop verbatim
  // (same stream allocation, event handling, timeout and reset
  // behaviour — the transport that already works for /fs/write and
  // /chat/history) minus the JSON parse, so binary daemon downloads
  // (GET /fs/raw) work over the same proven connection. unary_json
  // now delegates to it.
  async fn unary_raw(
    &mut self,
    service: u64,
    verb: &str,
    path: &str,
    body: &[u8],
    timeout: Duration,
  ) -> Result<(u64, Vec<u8>), String> {
    let target_sid = self.alloc_stream_id();
    self
      .send_request_with_id(target_sid, service, verb, path, body)
      .await?;

    let mut resp_status = 200u64;
    let mut resp_bytes = Vec::new();
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
      let now = tokio::time::Instant::now();
      if now >= deadline {
        return Err(crate::ui_strings::tr_fmt("Muse Noise request {} timed out", &[path]));
      }
      let ev = self.read_next_event(deadline - now).await.map_err(|e| match e {
        MuseReadErr::Timeout => crate::ui_strings::tr_fmt("Muse Noise request {} timed out", &[path]),
        MuseReadErr::Fatal(msg) => msg,
      })?;
      match ev {
        MuseStreamEvent::Response {
          stream_id,
          status,
          body,
          end_body,
        } => {
          if stream_id == target_sid {
            resp_status = status;
            resp_bytes.extend_from_slice(&body);
            if end_body {
              break;
            }
          } else {
            self.push_sub_bytes(stream_id, &body);
          }
        }
        MuseStreamEvent::BodyChunk {
          stream_id,
          data,
          end_body,
        } => {
          if stream_id == target_sid {
            resp_bytes.extend_from_slice(&data);
            if end_body {
              break;
            }
          } else {
            self.push_sub_bytes(stream_id, &data);
          }
        }
        MuseStreamEvent::Reset {
          stream_id,
          code,
          reason,
        } => {
          if stream_id == target_sid {
            return Err(crate::ui_strings::tr_fmt("Muse Noise {} reset ({}): {}", &[path, &code.to_string(), &reason]));
          }
        }
      }
    }

    Ok((resp_status, resp_bytes))
  }

  // Stack v0.5.41 (D1): unary_raw's loop verbatim, but the response
  // body streams into `dest` chunk by chunk instead of accumulating
  // in a Vec — a 51 MB (or bigger) file must never sit whole in
  // memory on this path. `deadline` is SHARED with the other legs of
  // the same long retry (not a fresh per-leg timeout), and `max_bytes`
  // aborts the leg when the file exceeds the long-retry cap. Returns
  // (status, bytes written). A partial file is left on disk for the
  // caller to remove; nothing is returned on error.
  async fn unary_raw_to_file(
    &mut self,
    service: u64,
    verb: &str,
    path: &str,
    body: &[u8],
    deadline: tokio::time::Instant,
    dest: &mut std::fs::File,
    max_bytes: u64,
  ) -> Result<(u64, u64), String> {
    use std::io::Write;
    let target_sid = self.alloc_stream_id();
    self.send_request_with_id(target_sid, service, verb, path, body).await?;

    let mut resp_status = 200u64;
    let mut written: u64 = 0;
    loop {
      let now = tokio::time::Instant::now();
      if now >= deadline {
        return Err(crate::ui_strings::tr_fmt("Muse Noise request {} timed out", &[path]));
      }
      let ev = self.read_next_event(deadline - now).await.map_err(|e| match e {
        MuseReadErr::Timeout => crate::ui_strings::tr_fmt("Muse Noise request {} timed out", &[path]),
        MuseReadErr::Fatal(msg) => msg,
      })?;
      match ev {
        MuseStreamEvent::Response { stream_id, status, body, end_body } => {
          if stream_id == target_sid {
            resp_status = status;
            written += body.len() as u64;
            if written > max_bytes {
              return Err(crate::ui_strings::tr_fmt("Muse Noise request {} over long-retry cap", &[path]));
            }
            dest.write_all(&body).map_err(|e| {
              crate::ui_strings::tr_fmt("Muse Noise request {} file write failed: {}", &[path, &e.to_string()])
            })?;
            if end_body {
              break;
            }
          } else {
            self.push_sub_bytes(stream_id, &body);
          }
        }
        MuseStreamEvent::BodyChunk { stream_id, data, end_body } => {
          if stream_id == target_sid {
            written += data.len() as u64;
            if written > max_bytes {
              return Err(crate::ui_strings::tr_fmt("Muse Noise request {} over long-retry cap", &[path]));
            }
            dest.write_all(&data).map_err(|e| {
              crate::ui_strings::tr_fmt("Muse Noise request {} file write failed: {}", &[path, &e.to_string()])
            })?;
            if end_body {
              break;
            }
          } else {
            self.push_sub_bytes(stream_id, &data);
          }
        }
        MuseStreamEvent::Reset { stream_id, code, reason } => {
          if stream_id == target_sid {
            return Err(crate::ui_strings::tr_fmt("Muse Noise {} reset ({}): {}", &[path, &code.to_string(), &reason]));
          }
        }
      }
    }

    Ok((resp_status, written))
  }

  async fn unary_json(
    &mut self,
    service: u64,
    verb: &str,
    path: &str,
    body: &[u8],
    timeout: Duration,
  ) -> Result<(u64, Value), String> {
    let (resp_status, resp_bytes) = self.unary_raw(service, verb, path, body, timeout).await?;
    let json_val = if resp_bytes.is_empty() {
      Value::Null
    } else {
      serde_json::from_slice::<Value>(&resp_bytes).unwrap_or_else(|_| {
        Value::String(String::from_utf8_lossy(&resp_bytes).to_string())
      })
    };
    Ok((resp_status, json_val))
  }

  // Stack v0.5.21 (F5): download a daemon file by its relative path,
  // ported from upstream v0.6.0 (`fetch_daemon_file_bytes`). Tries GET
  // /fs/raw/{rel} first, then POST /fs/read (absolute and relative
  // path spellings). The upstream /fs/thumbnail branch is NOT ported
  // — Stack wants the real file, not a thumbnail. Returns (bytes,
  // detected mime) or None when every attempt fails or the payload is
  // over max_bytes. Safe to call for parts that would otherwise be
  // skipped: a failed download changes nothing (the caller skips the
  // part exactly as before).
  // Stack v0.5.26 (B5): the same download with an explicit
  // per-attempt timeout — a multi-MB video cannot finish inside the
  // 15 s that is fine for images, so video callers pass 60 s (see
  // the video branch of extract_muse_media_from_parts). Logs total
  // elapsed time vs bytes on success, and total elapsed on give-up,
  // so the next phone log proves whether a video failed on time or
  // on something else.
  async fn fetch_daemon_file_bytes_timeout(
    &mut self,
    raw_path: &str,
    max_bytes: usize,
    timeout: Duration,
  ) -> Option<(Vec<u8>, Option<String>)> {
    let started = tokio::time::Instant::now();
    let Some(rel) = normalize_muse_daemon_rel_path(raw_path) else {
      return None;
    };
    let mut cand_paths = vec![rel.clone()];
    if !rel.starts_with("workspace/") {
      cand_paths.push(format!("workspace/{rel}"));
    } else if let Some(stripped) = rel.strip_prefix("workspace/") {
      if !stripped.is_empty() {
        cand_paths.push(stripped.to_string());
      }
    }
    let mut seen = std::collections::HashSet::new();
    cand_paths.retain(|p| seen.insert(p.clone()));

    // Stack v0.5.41 (D1): payload decoding lives in
    // muse_extract_daemon_payload_bytes (free fn, harness-tested);
    // this method only runs the legs. The fast path itself is
    // UNCHANGED: same legs, same per-leg timeout, same 50 MB cap.
    let extract_payload_bytes =
      |bytes: Vec<u8>| muse_extract_daemon_payload_bytes(bytes, max_bytes);

    for cand_rel in &cand_paths {
      let encoded_rel = cand_rel
        .split('/')
        .filter(|seg| !seg.is_empty())
        .map(muse_percent_encode_path_segment)
        .collect::<Vec<_>>()
        .join("/");
      if encoded_rel.is_empty() {
        continue;
      }
      let raw_endpoint = format!("/fs/raw/{encoded_rel}");
      let abs_fs_path = format!("/{cand_rel}");

      match self
        .unary_raw(SERVICE_DAEMON, "GET", &raw_endpoint, &[], timeout)
        .await
      {
        Ok((st, bytes)) if (200..300).contains(&st) => {
          if let Some(res) = extract_payload_bytes(bytes) {
            crate::diag_log::diag_log(&format!(
              "[muse-media] fetched GET {} ({} bytes, {} ms)",
              raw_endpoint,
              res.0.len(),
              started.elapsed().as_millis()
            ));
            return Some(res);
          }
          crate::diag_log::diag_log(&format!(
            "[muse-media] GET {} returned {} empty/oversize",
            raw_endpoint, st
          ));
        }
        Ok((st, _)) => {
          crate::diag_log::diag_log(&format!(
            "[muse-media] GET {} HTTP {}",
            raw_endpoint, st
          ));
        }
        Err(err) => {
          crate::diag_log::diag_log(&format!(
            "[muse-media] GET {} err: {}",
            raw_endpoint, err
          ));
        }
      }

      for candidate_path in [&abs_fs_path, cand_rel] {
        let read_body = serde_json::json!({ "path": candidate_path }).to_string();
        match self
          .unary_raw(
            SERVICE_DAEMON,
            "POST",
            "/fs/read",
            read_body.as_bytes(),
            timeout,
          )
          .await
        {
          Ok((st, bytes)) if (200..300).contains(&st) => {
            if let Some(res) = extract_payload_bytes(bytes) {
              crate::diag_log::diag_log(&format!(
                "[muse-media] fetched POST /fs/read {} ({} bytes, {} ms)",
                candidate_path,
                res.0.len(),
                started.elapsed().as_millis()
              ));
              return Some(res);
            }
          }
          Ok((st, _)) => {
            crate::diag_log::diag_log(&format!(
              "[muse-media] POST /fs/read {} HTTP {}",
              candidate_path, st
            ));
          }
          Err(err) => {
            crate::diag_log::diag_log(&format!(
              "[muse-media] POST /fs/read {} err: {}",
              candidate_path, err
            ));
          }
        }
      }
    }

    crate::diag_log::diag_log(&format!(
      "[muse-media] daemon download gave up after {} ms: {}",
      started.elapsed().as_millis(),
      raw_path.chars().take(200).collect::<String>()
    ));
    None
  }

  // Stack v0.5.26 (B5): the 15 s default — images and files keep it;
  // only video callers use the longer timeout above.
  async fn fetch_daemon_file_bytes(
    &mut self,
    raw_path: &str,
    max_bytes: usize,
  ) -> Option<(Vec<u8>, Option<String>)> {
    self
      .fetch_daemon_file_bytes_timeout(raw_path, max_bytes, Duration::from_secs(15))
      .await
  }

  // Stack v0.5.41 (D1): the ONE long retry for a daemon download
  // whose fast path timed out (the 2026-12-11 05:47 case: a 51 MB
  // .bin died at 15 s per leg on GET /fs/raw, then the /fs/read legs
  // 422'd). Same legs as the fast path (GET /fs/raw, then POST
  // /fs/read with both path spellings), but ONE shared budget
  // (MUSE_DAEMON_LONG_RETRY_BUDGET_SECS, ~120 s) across all legs —
  // not 120 s per leg — and the bytes STREAM to `dest_path` chunk by
  // chunk instead of accumulating in a Vec (the fast path's 50 MB
  // in-memory cap does not apply; the bound is the long-retry cap +
  // disk space). A .part temp file is used per leg and renamed to
  // dest only on success, so a failed leg never leaves a truncated
  // file behind as the download. Returns (bytes, detected mime).
  // Logs every leg + the final outcome to Diagnosis, so the next
  // phone log proves whether the retry finished, and how fast.
  // A /fs/read leg answers with a JSON envelope (base64 payload);
  // that leg transiently holds the base64 string while decoding it
  // to dest — the GET leg (the expected success path for real files)
  // is fully streaming. Callers: the background retry in
  // session_manager.rs (kick_off_unresolved_daemon_downloads), NOT
  // the turn extractor — the extractor has no cache dir to write to
  // (see cache_media_attachments in session_manager.rs).
  async fn fetch_daemon_file_to_disk(
    &mut self,
    raw_path: &str,
    dest_path: &std::path::Path,
    budget: Duration,
  ) -> Option<(u64, Option<String>)> {
    use std::io::Read;
    let started = tokio::time::Instant::now();
    let deadline = started + budget;
    let Some(rel) = normalize_muse_daemon_rel_path(raw_path) else {
      return None;
    };
    let mut cand_paths = vec![rel.clone()];
    if !rel.starts_with("workspace/") {
      cand_paths.push(format!("workspace/{rel}"));
    } else if let Some(stripped) = rel.strip_prefix("workspace/") {
      if !stripped.is_empty() {
        cand_paths.push(stripped.to_string());
      }
    }
    let mut seen = std::collections::HashSet::new();
    cand_paths.retain(|p| seen.insert(p.clone()));
    let part_path = dest_path.with_extension("part");
    let _ = std::fs::remove_file(&part_path);

    // Mime from the first bytes of a finished file (same detector
    // as the fast path) — reads at most 512 bytes, never the file.
    let mime_of_file = |p: &std::path::Path| -> Option<String> {
      let mut f = std::fs::File::open(p).ok()?;
      let mut head = [0u8; 512];
      let n = f.read(&mut head).ok()?;
      detect_mime_from_magic(&head[..n]).map(ToString::to_string)
    };
    // A /fs/read leg's temp file becomes the download when it holds
    // raw bytes; when it holds a JSON envelope, the base64 payload
    // inside is stream-decoded to dest instead.
    let finish_read_leg =
      |tmp: &std::path::Path, dest: &std::path::Path| -> Option<(u64, Option<String>)> {
        let mut first = [0u8; 1];
        {
          let mut f = std::fs::File::open(tmp).ok()?;
          // Empty temp file: an empty download is still a file (M13).
          if f.read(&mut first).ok()? == 0 {
            std::fs::rename(tmp, dest).ok()?;
            return Some((0, None));
          }
        }
        if first[0] != 0x7B {
          let size = std::fs::metadata(tmp).ok()?.len();
          let mime = mime_of_file(tmp);
          std::fs::rename(tmp, dest).ok()?;
          return Some((size, mime));
        }
        let file = std::fs::File::open(tmp).ok()?;
        let val: Value = serde_json::from_reader(file).ok()?;
        let mime_opt = val
          .get("mime_type")
          .or_else(|| val.get("content_type"))
          .and_then(|v| v.as_str())
          .map(ToString::to_string);
        let b64 = val
          .get("data_base64")
          .or_else(|| val.get("content_base64"))
          .or_else(|| val.get("content"))
          .or_else(|| val.get("data"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())?;
        let pure_b64 = b64
          .strip_prefix("data:")
          .and_then(|rest| rest.split_once(',').map(|(_, p)| p))
          .unwrap_or(b64);
        let mut dest_file = std::fs::File::create(dest).ok()?;
        let cursor = std::io::Cursor::new(pure_b64.as_bytes());
        let mut decoder = base64::read::DecoderReader::new(
          cursor,
          &base64::engine::general_purpose::STANDARD,
        );
        let decoded_len = match std::io::copy(&mut decoder, &mut dest_file) {
          Ok(n) => n,
          Err(_) => {
            drop(dest_file);
            let _ = std::fs::remove_file(dest);
            return None;
          }
        };
        dest_file.sync_all().ok();
        drop(dest_file);
        let _ = std::fs::remove_file(tmp);
        if decoded_len == 0 {
          let _ = std::fs::remove_file(dest);
          return None;
        }
        let mime = mime_of_file(dest).or(mime_opt);
        Some((decoded_len, mime))
      };

    for cand_rel in &cand_paths {
      if tokio::time::Instant::now() >= deadline {
        break;
      }
      let encoded_rel = cand_rel
        .split('/')
        .filter(|seg| !seg.is_empty())
        .map(muse_percent_encode_path_segment)
        .collect::<Vec<_>>()
        .join("/");
      if encoded_rel.is_empty() {
        continue;
      }
      let raw_endpoint = format!("/fs/raw/{encoded_rel}");
      let abs_fs_path = format!("/{cand_rel}");
      let mut part_file = match std::fs::File::create(&part_path) {
        Ok(f) => f,
        Err(e) => {
          crate::diag_log::diag_log(&format!(
            "[muse-media] long retry: cannot create temp file {}: {e}",
            part_path.display()
          ));
          return None;
        }
      };
      match self
        .unary_raw_to_file(
          SERVICE_DAEMON,
          "GET",
          &raw_endpoint,
          &[],
          deadline,
          &mut part_file,
          MUSE_DAEMON_LONG_RETRY_MAX_BYTES,
        )
        .await
      {
        Ok((st, written)) if (200..300).contains(&st) => {
          drop(part_file);
          let mime = mime_of_file(&part_path);
          if std::fs::rename(&part_path, dest_path).is_ok() {
            crate::diag_log::diag_log(&format!(
              "[muse-media] long retry fetched GET {} ({} bytes, {} ms)",
              raw_endpoint,
              written,
              started.elapsed().as_millis()
            ));
            return Some((written, mime));
          }
          crate::diag_log::diag_log(&format!(
            "[muse-media] long retry: rename failed for GET {raw_endpoint}"
          ));
          let _ = std::fs::remove_file(&part_path);
        }
        Ok((st, _)) => {
          drop(part_file);
          let _ = std::fs::remove_file(&part_path);
          crate::diag_log::diag_log(&format!(
            "[muse-media] long retry GET {} HTTP {}",
            raw_endpoint, st
          ));
        }
        Err(err) => {
          drop(part_file);
          let _ = std::fs::remove_file(&part_path);
          crate::diag_log::diag_log(&format!(
            "[muse-media] long retry GET {} err: {}",
            raw_endpoint, err
          ));
        }
      }

      for candidate_path in [&abs_fs_path, cand_rel] {
        if tokio::time::Instant::now() >= deadline {
          break;
        }
        let read_body = serde_json::json!({ "path": candidate_path }).to_string();
        let mut part_file = match std::fs::File::create(&part_path) {
          Ok(f) => f,
          Err(_) => {
            let _ = std::fs::remove_file(&part_path);
            return None;
          }
        };
        match self
          .unary_raw_to_file(
            SERVICE_DAEMON,
            "POST",
            "/fs/read",
            read_body.as_bytes(),
            deadline,
            &mut part_file,
            MUSE_DAEMON_LONG_RETRY_MAX_BYTES,
          )
          .await
        {
          Ok((st, _)) if (200..300).contains(&st) => {
            drop(part_file);
            if let Some(res) = finish_read_leg(&part_path, dest_path) {
              crate::diag_log::diag_log(&format!(
                "[muse-media] long retry fetched POST /fs/read {} ({} bytes, {} ms)",
                candidate_path,
                res.0,
                started.elapsed().as_millis()
              ));
              return Some(res);
            }
            let _ = std::fs::remove_file(&part_path);
            crate::diag_log::diag_log(&format!(
              "[muse-media] long retry POST /fs/read {} payload unusable",
              candidate_path
            ));
          }
          Ok((st, _)) => {
            drop(part_file);
            let _ = std::fs::remove_file(&part_path);
            crate::diag_log::diag_log(&format!(
              "[muse-media] long retry POST /fs/read {} HTTP {}",
              candidate_path, st
            ));
          }
          Err(err) => {
            drop(part_file);
            let _ = std::fs::remove_file(&part_path);
            crate::diag_log::diag_log(&format!(
              "[muse-media] long retry POST /fs/read {} err: {}",
              candidate_path, err
            ));
          }
        }
      }
    }

    let _ = std::fs::remove_file(&part_path);
    crate::diag_log::diag_log(&format!(
      "[muse-media] long retry gave up after {} ms: {}",
      started.elapsed().as_millis(),
      raw_path.chars().take(200).collect::<String>()
    ));
    None
  }

  // Stack v0.5.21 (F4): the raw GET /approvals, split out so the
  // monitor can log the full snapshot from the SAME response it
  // decides from (one GET, no double fetch). Behaviour identical to
  // the old fetch_pending_approval prelude (same eprintln lines).
  async fn fetch_approvals_value(&mut self) -> Result<Value, String> {
    match self
      .unary_json(SERVICE_SENTINEL, "GET", "/approvals", &[], Duration::from_secs(8))
      .await
    {
      Ok((status, val)) if (200..300).contains(&status) => Ok(val),
      Ok((status, val)) => {
        eprintln!("[muse-approval] GET /approvals HTTP {}: {}", status, val);
        Err(crate::ui_strings::tr_fmt("GET /approvals HTTP {}", &[&status.to_string()]))
      }
      Err(err) => {
        eprintln!("[muse-approval] GET /approvals err: {}", err);
        Err(err)
      }
    }
  }

  async fn fetch_pending_approval(
    &mut self,
    ignored_ids: &HashSet<String>,
  ) -> Option<DirectApprovalRequest> {
    let val = self.fetch_approvals_value().await.ok()?;
    muse_first_pending_approval(&val, ignored_ids)
  }
}

/// Stack v0.5.22 (F1): the /approvals response is wrapped in an
/// `{ok, result}` envelope — proven by the 0.5.21 phone log, where
/// the top-level keys were only ["ok", "result"] on every account.
/// The approval arrays live INSIDE `result`. Unwrap it first; a
/// non-envelope response (no `result` key, or a scalar `result`)
/// passes through unchanged. If `result` is directly an ARRAY, the
/// array itself is the approval list.
fn muse_approvals_unwrap_result(val: &Value) -> &Value {
  match val.get("result") {
    Some(r) if r.is_object() || r.is_array() => r,
    _ => val,
  }
}

/// Stack v0.5.21 (F4): the pending-approval array inside a
/// /approvals response, under any spelling seen in the wild
/// (top-level or under `data`, or the bare response being the array).
/// Stack v0.5.22 (F1): the `result` envelope is searched FIRST,
/// then the top level (non-envelope shape) as fallback.
fn muse_pending_approvals_array(val: &Value) -> Option<&Vec<Value>> {
  muse_pending_approvals_array_in(muse_approvals_unwrap_result(val))
    .or_else(|| muse_pending_approvals_array_in(val))
}

fn muse_pending_approvals_array_in(val: &Value) -> Option<&Vec<Value>> {
  val
    .get("pending_approvals")
    .or_else(|| val.get("pending"))
    .or_else(|| val.get("approvals"))
    .or_else(|| val.get("items"))
    .or_else(|| {
      val.get("data").and_then(|d| {
        d.get("pending_approvals")
          .or_else(|| d.get("pending"))
          .or_else(|| d.get("approvals"))
      })
    })
    .and_then(|v| v.as_array())
    .or_else(|| val.as_array())
}

/// Stack v0.5.21 (F4): the decided/history array in the same response
/// (`recent_approvals` / `recent`, top-level or under `data`).
/// Stack v0.5.22 (F1): the `result` envelope is searched FIRST,
/// then the top level (non-envelope shape) as fallback.
fn muse_recent_approvals_array(val: &Value) -> Option<&Vec<Value>> {
  muse_recent_approvals_array_in(muse_approvals_unwrap_result(val))
    .or_else(|| muse_recent_approvals_array_in(val))
}

fn muse_recent_approvals_array_in(val: &Value) -> Option<&Vec<Value>> {
  val
    .get("recent_approvals")
    .or_else(|| val.get("recent"))
    .or_else(|| {
      val.get("data").and_then(|d| {
        d.get("recent_approvals").or_else(|| d.get("recent"))
      })
    })
    .and_then(|v| v.as_array())
}

/// Stack v0.5.21 (F4): first pending approval in a /approvals
/// response (the parse half of the old fetch_pending_approval).
/// Pure — shared by the conn method and the monitor wrapper.
fn muse_first_pending_approval(
  val: &Value,
  ignored_ids: &HashSet<String>,
) -> Option<DirectApprovalRequest> {
  muse_all_pending_approvals(val, ignored_ids)
    .into_iter()
    .next()
}

/// Stack v0.5.37 (A5): ALL pending approvals, in server order — the
/// monitor sweep used to stop at the first pending, so a dangerous or
/// undecidable first item hid every safe approval behind it.
fn muse_all_pending_approvals(
  val: &Value,
  ignored_ids: &HashSet<String>,
) -> Vec<DirectApprovalRequest> {
  let mut out = Vec::new();
  let Some(arr) = muse_pending_approvals_array(val) else {
    return out;
  };
  for item in arr {
    let st = item
      .get("status")
      .and_then(|v| v.as_str())
      .unwrap_or("pending")
      .to_ascii_lowercase();
    if st != "pending" {
      continue;
    }
    let aid = item
      .get("approval_id")
      .and_then(|v| v.as_str())
      .map(str::trim)
      .unwrap_or("")
      .to_string();
    if aid.is_empty() || ignored_ids.contains(&aid) {
      continue;
    }
    out.push(build_muse_approval_request(item, aid));
  }
  out
}

/// Stack v0.5.21 (F4): one compact Diagnosis line for a /approvals
/// response — item counts + each item's id, status and scope label,
/// for BOTH the pending and the recent (history) arrays. Returns None
/// when both arrays are present-but-empty (an empty snapshot every
/// 5 s would flood the 400-line Diagnosis ring buffer and hide the
/// side-chat history lines); a response with NO recognized array
/// returns a line with its top-level keys instead, so the real
/// envelope shape is captured. Never logs URLs or tokens — only id,
/// status and scope label.
fn muse_approvals_snapshot_log_line(val: &Value, account_tag: &str) -> Option<String> {
  let pending = muse_pending_approvals_array(val);
  let recent = muse_recent_approvals_array(val);
  if pending.is_none() && recent.is_none() {
    let keys: Vec<&str> = val
      .as_object()
      .map(|o| o.keys().map(|k| k.as_str()).collect())
      .unwrap_or_default();
    // Stack v0.5.22 (F1): also show the keys INSIDE `result` when
    // the envelope is present, so a new unknown inner shape is
    // visible in the log instead of only ["ok", "result"].
    let inner_keys: Vec<&str> = val
      .get("result")
      .and_then(|r| r.as_object())
      .map(|o| o.keys().map(|k| k.as_str()).collect())
      .unwrap_or_default();
    return Some(format!(
      "[muse-approval] approvals snapshot: no recognized array account={account_tag} keys={keys:?} result_keys={inner_keys:?}"
    ));
  }
  let pending = pending.map(|v| v.as_slice()).unwrap_or(&[]);
  let recent = recent.map(|v| v.as_slice()).unwrap_or(&[]);
  if pending.is_empty() && recent.is_empty() {
    return None;
  }
  fn item_brief(item: &Value) -> String {
    let id = item
      .get("approval_id")
      .or_else(|| item.get("id"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .unwrap_or("?");
    let st = item
      .get("status")
      .and_then(|v| v.as_str())
      .map(str::trim)
      .unwrap_or("?");
    let scope = item
      .get("scope")
      .or_else(|| item.get("label").and_then(|l| l.get("scope")))
      .or_else(|| item.get("display").and_then(|d| d.get("scope")))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .unwrap_or("-");
    // Keep the line bounded: ids are long, scope labels can be too.
    let id_short: String = id.chars().take(24).collect();
    let scope_short: String = scope.chars().take(40).collect();
    format!("{id_short}:{st}:{scope_short}")
  }
  let mut briefs: Vec<String> = Vec::new();
  for item in pending.iter().take(20) {
    briefs.push(format!("P:{}", item_brief(item)));
  }
  for item in recent.iter().take(20) {
    briefs.push(format!("R:{}", item_brief(item)));
  }
  Some(format!(
    "[muse-approval] approvals snapshot account={account_tag} pending={} recent={} items=[{}]",
    pending.len(),
    recent.len(),
    briefs.join(", ")
  ))
}

fn map_muse_decision_option(raw: &str) -> DirectApprovalOption {
  let clean = raw.trim().to_ascii_lowercase();
  let (label, wire_decision, destructive) = match clean.as_str() {
    "allow" => ("Allow", "allow".to_string(), false),
    "allow_once" => ("Allow once", "allow_once".to_string(), false),
    "allow_session" => ("Allow for this task", "allow_session".to_string(), false),
    // Stack v0.5.19 (F4c): keep the server's spelling VERBATIM.
    // nikships PROTOCOL.md shows the decide body using
    // "allow_always_scoped"; collapsing it to "allow_always" (as the
    // old code did) sends a decision the card never offered.
    "allow_always" => ("Always allow", "allow_always".to_string(), false),
    "allow_always_scoped" => ("Always allow", "allow_always_scoped".to_string(), false),
    "deny" => ("Deny", "deny".to_string(), true),
    "deny_always" => ("Always deny", "deny_always".to_string(), true),
    _ => (raw.trim(), clean.clone(), clean.contains("deny")),
  };
  DirectApprovalOption {
    label: label.to_string(),
    decision: wire_decision,
    destructive,
  }
}

fn build_muse_approval_request(item: &Value, approval_id: String) -> DirectApprovalRequest {
  let display = item.get("display");
  let title = display
    .and_then(|d| d.get("title").or_else(|| d.get("heading")).or_else(|| d.get("label")))
    .or_else(|| item.get("title"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty());
  let desc = display
    .and_then(|d| d.get("summary").or_else(|| d.get("description")).or_else(|| d.get("subtitle")))
    .or_else(|| item.get("summary"))
    .or_else(|| item.get("description"))
    .or_else(|| item.get("command"))
    .or_else(|| item.get("destination"))
    .or_else(|| item.get("connector_slug"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty());

  let summary = match (title, desc) {
    (Some(t), Some(d)) if t != d => format!("{t}：{d}"),
    (Some(t), _) => t.to_string(),
    (_, Some(d)) => d.to_string(),
    _ => crate::ui_strings::tr("Muse is requesting authorization"),
  };

  let mut options = Vec::new();
  // Stack v0.5.19 (F4c): the scope belongs to the always-grant option
  // (label.scope on the allow_always / allow_always_scoped option).
  // Prefer that one; fall back to the first scope any option carries.
  let mut always_scope: Option<String> = None;
  let mut first_scope: Option<String> = None;
  let raw_opts = item
    .get("decision_options")
    .and_then(|v| v.as_array())
    .or_else(|| {
      item
        .get("server_presentation")
        .and_then(|sp| sp.get("decision_options"))
        .and_then(|v| v.as_array())
    });
  if let Some(arr) = raw_opts {
    for opt in arr {
      let kind = opt
        .as_str()
        .or_else(|| opt.get("kind").and_then(|k| k.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty());
      let scope = opt
        .get("label")
        .and_then(|l| l.get("scope"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
      if let Some(s) = scope {
        if first_scope.is_none() {
          first_scope = Some(s.clone());
        }
        if matches!(
          kind.map(|k| k.to_ascii_lowercase()).as_deref(),
          Some("allow_always") | Some("allow_always_scoped")
        ) && always_scope.is_none()
        {
          always_scope = Some(s);
        }
      }
      if let Some(kind) = kind {
        options.push(map_muse_decision_option(kind));
      }
    }
  }
  let resolved_scope: Option<String> = always_scope.or(first_scope);
  if options.is_empty() {
    options.push(map_muse_decision_option("allow_once"));
    options.push(map_muse_decision_option("deny"));
  }

  let allow_always_scope = resolved_scope
    .or_else(|| {
      item
        .get("always_scope")
        .or_else(|| item.get("allow_always_scope"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    })
    .or_else(|| {
      let space_grant = item
        .get("space_reader_grant_eligible")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      let has_connector = item
        .get("connector_slug")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
      if space_grant || has_connector {
        Some("entity".to_string())
      } else {
        Some("destination_domain".to_string())
      }
    });

  let message_revision = item
    .get("message_revision")
    .or_else(|| item.get("expected_message_revision"))
    .and_then(|v| v.as_i64());

  // Stack v0.5.26 (A8): keep the raw item fields on the request so
  // the danger check scans the whole item (connector/command/
  // destination/approval_type), not just summary + display_hint.
  // `display_hint` already carries approval_type; it is kept as-is.
  let raw_str_field = |key: &str| {
    item
      .get(key)
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToString::to_string)
  };
  DirectApprovalRequest {
    provider: "muse".to_string(),
    approval_id,
    conversation_id: None,
    dispatch_id: None,
    display_hint: item
      .get("approval_type")
      .and_then(|v| v.as_str())
      .map(ToString::to_string),
    message_revision,
    allow_always_scope,
    connector_slug: raw_str_field("connector_slug"),
    command: raw_str_field("command"),
    destination: raw_str_field("destination"),
    approval_type: raw_str_field("approval_type"),
    policy_subject: raw_str_field("policySubject")
      .or_else(|| raw_str_field("policy_subject"))
      .or_else(|| {
        item
          .get("server_presentation")
          .and_then(|sp| sp.get("policySubject").or_else(|| sp.get("policy_subject")))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(ToString::to_string)
      }),
    summary,
    options,
  }
}

fn build_muse_upload_rel_path(filename: &str, idx: usize) -> String {
  let clean = filename.trim();
  let (stem, ext) = match clean.rfind('.') {
    Some(pos) if pos > 0 => (&clean[..pos], &clean[pos..]),
    _ => (clean, ""),
  };
  let safe_stem: String = stem
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
        c
      } else {
        '_'
      }
    })
    .take(48)
    .collect();
  let safe_stem = if safe_stem.is_empty() { "file" } else { &safe_stem };
  let safe_ext: String = ext
    .chars()
    .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
    .take(16)
    .collect();
  let tag = &Uuid::new_v4().simple().to_string()[..6];
  format!("workspace/user/files/{safe_stem}_{idx}_{tag}{safe_ext}")
}

async fn upload_muse_attachments(
  conn: &mut MuseNoiseConn,
  attachments: &[DirectUploadAttachment],
) -> Result<Vec<Value>, String> {
  let mut items = Vec::with_capacity(attachments.len());
  for (idx, att) in attachments.iter().enumerate() {
    let raw_bytes = base64::engine::general_purpose::STANDARD
      .decode(att.data_base64.trim())
      .map_err(|e| crate::ui_strings::tr_fmt("Failed to decode attachment '{}': {}", &[&att.name, &e.to_string()]))?;
    let mime = if att.mime_type.trim().is_empty() {
      "application/octet-stream"
    } else {
      att.mime_type.trim()
    };
    if mime.starts_with("image/") && raw_bytes.len() <= 4 * 1024 * 1024 {
      items.push(serde_json::json!({
        "type": "image",
        "mime_type": mime,
        "data_base64": att.data_base64.trim(),
        "filename": att.name,
      }));
      continue;
    }

    let rel_path = build_muse_upload_rel_path(&att.name, idx);
    // Stack v0.5.21 (F1): the daemon rejects absolute paths — send the
    // relative path (no leading slash). The fork's fs.py docstring says
    // the server rejects absolute paths; Stack sent "/{rel}" and the
    // server answered HTTP 400 for every staged upload (PDF/.bin/video).
    let fs_path = rel_path.clone();
    if raw_bytes.is_empty() {
      let write_body = serde_json::json!({
        "path": fs_path,
        "data_base64": "",
        "overwrite": true,
        "append": false,
        "create_parent": true,
      })
      .to_string();
      // Stack v0.5.25 (F7): retry symmetric with the staged path (3x/300ms)
      // — a single 502 used to fail the whole upload with no retry.
      // Stack v0.5.26 (E14): backoff (300/600/1200 ms) instead of flat
      // 300 ms, and no retry for deterministic statuses (400/401/403/413).
      let mut ok = false;
      let mut last_err = String::new();
      for attempt in 0..3 {
        match conn
          .unary_json(
            SERVICE_DAEMON,
            "POST",
            "/fs/write",
            write_body.as_bytes(),
            Duration::from_secs(20),
          )
          .await
        {
          Ok((st, _)) if (200..300).contains(&st) => {
            ok = true;
            break;
          }
          Ok((st, _)) => {
            last_err = format!("HTTP {st}");
            if !muse_fs_write_status_retryable(st) {
              break;
            }
          }
          Err(e) => last_err = e.to_string(),
        }
        if attempt < 2 {
          tokio::time::sleep(Duration::from_millis(muse_chunk_retry_delay_ms(attempt))).await;
        }
      }
      if !ok {
        return Err(format!(
          "Muse empty-file write '{}' failed: {last_err}",
          att.name
        ));
      }
    } else {
      // Stack v0.5.25 (F7): per-chunk retry (3x/300ms), same as staged;
      // the final error names the failing chunk so the log shows where
      // a big upload died.
      let total_chunks =
        (raw_bytes.len() + MUSE_FS_CHUNK_BYTES - 1) / MUSE_FS_CHUNK_BYTES;
      for (c_idx, chunk) in raw_bytes.chunks(MUSE_FS_CHUNK_BYTES).enumerate() {
        let chunk_b64 = base64::engine::general_purpose::STANDARD.encode(chunk);
        let write_body = serde_json::json!({
          "path": fs_path,
          "data_base64": chunk_b64,
          "overwrite": c_idx == 0,
          "append": c_idx > 0,
          "create_parent": c_idx == 0,
        })
        .to_string();
        let mut ok = false;
        let mut last_err = String::new();
        for attempt in 0..3 {
          match conn
            .unary_json(
              SERVICE_DAEMON,
              "POST",
              "/fs/write",
              write_body.as_bytes(),
              Duration::from_secs(30),
            )
            .await
          {
            Ok((st, _)) if (200..300).contains(&st) => {
              ok = true;
              break;
            }
            Ok((st, _)) => {
              last_err = format!("HTTP {st}");
              if !muse_fs_write_status_retryable(st) {
                break;
              }
            }
            Err(e) => last_err = e.to_string(),
          }
          if attempt < 2 {
            tokio::time::sleep(Duration::from_millis(muse_chunk_retry_delay_ms(attempt))).await;
          }
        }
        if !ok {
          return Err(format!(
            "Muse chunked upload '{}' failed: {last_err} (chunk {}/{total_chunks})",
            att.name,
            c_idx + 1
          ));
        }
      }
    }

    items.push(serde_json::json!({
      "type": "file_ref",
      "mime_type": mime,
      "path": rel_path,
      "filename": att.name,
    }));
  }
  Ok(items)
}

/// Stack v0.5.11 (item 11): upload files that were staged on disk by the
/// frontend (`app_data_dir/staging/<upload_id>/data.bin`) instead of
/// files carried as base64 in memory. The whole file is NEVER loaded at
/// once: images ≤4 MB are read whole for inline base64 (bounded), every
/// other file is streamed to the member's workspace in 512 KB chunks
/// from disk, with a per-chunk retry. At most 2 staged uploads run at
/// once across the whole app (shared semaphore).
async fn upload_muse_staged_attachments(
  conn: &mut MuseNoiseConn,
  staged: &[crate::storage::StagedAttachment],
  staging_dir: &std::path::Path,
) -> Result<Vec<Value>, String> {
  let _permit = crate::protocol_client::STAGED_UPLOAD_SEM
    .acquire()
    .await
    .map_err(|e| crate::ui_strings::tr_fmt("staged upload semaphore closed: {}", &[&e.to_string()]))?;
  let mut items = Vec::with_capacity(staged.len());
  for (idx, att) in staged.iter().enumerate() {
    let path = staging_dir.join(&att.upload_id).join("data.bin");
    let on_disk = std::fs::metadata(&path)
      .map(|m| m.len())
      .unwrap_or(0);
    if on_disk != att.size {
      return Err(crate::ui_strings::tr_fmt(
        "staged file '{}' is incomplete on disk ({} of {} bytes)",
        &[&att.name, &on_disk.to_string(), &att.size.to_string()],
      ));
    }
    let mime = if att.mime_type.trim().is_empty() {
      "application/octet-stream"
    } else {
      att.mime_type.trim()
    };
    if mime.starts_with("image/") && att.size <= 4 * 1024 * 1024 {
      let bytes = std::fs::read(&path)
        .map_err(|e| crate::ui_strings::tr_fmt("Failed to read staged file '{}': {}", &[&att.name, &e.to_string()]))?;
      let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
      items.push(serde_json::json!({
        "type": "image",
        "mime_type": mime,
        "data_base64": b64,
        "filename": att.name,
      }));
      continue;
    }

    let rel_path = build_muse_upload_rel_path(&att.name, idx);
    // Stack v0.5.21 (F1): same as upload_muse_attachments above — the
    // daemon expects a relative path; the leading slash made every
    // staged upload fail with HTTP 400.
    let fs_path = rel_path.clone();
    if att.size == 0 {
      let write_body = serde_json::json!({
        "path": fs_path,
        "data_base64": "",
        "overwrite": true,
        "append": false,
        "create_parent": true,
      })
      .to_string();
      // Stack v0.5.26 (E14): the empty-file write used to be a single
      // attempt with no retry, unlike every chunk around it — and its
      // error ("returned HTTP {st}") slipped past the Sync fail-fast
      // predicate. Now it retries like a chunk and reports in the same
      // "Muse empty-file write '<name>' failed: ..." shape.
      let mut ok = false;
      let mut last_err = String::new();
      for attempt in 0..3 {
        match conn
          .unary_json(
            SERVICE_DAEMON,
            "POST",
            "/fs/write",
            write_body.as_bytes(),
            Duration::from_secs(20),
          )
          .await
        {
          Ok((st, _)) if (200..300).contains(&st) => {
            ok = true;
            break;
          }
          Ok((st, _)) => {
            last_err = format!("HTTP {st}");
            if !muse_fs_write_status_retryable(st) {
              break;
            }
          }
          Err(e) => last_err = e.to_string(),
        }
        if attempt < 2 {
          tokio::time::sleep(Duration::from_millis(muse_chunk_retry_delay_ms(attempt))).await;
        }
      }
      if !ok {
        return Err(format!(
          "Muse empty-file write '{}' failed: {last_err}",
          att.name
        ));
      }
    } else {
      use std::io::Read as _;
      let mut file = std::fs::File::open(&path)
        .map_err(|e| crate::ui_strings::tr_fmt("Failed to open staged file '{}': {}", &[&att.name, &e.to_string()]))?;
      let mut buf = vec![0u8; MUSE_FS_CHUNK_BYTES];
      let mut c_idx = 0usize;
      loop {
        let n = file
          .read(&mut buf)
          .map_err(|e| crate::ui_strings::tr_fmt("Failed to read staged file '{}': {}", &[&att.name, &e.to_string()]))?;
        if n == 0 {
          break;
        }
        let chunk_b64 = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
        let write_body = serde_json::json!({
          "path": fs_path,
          "data_base64": chunk_b64,
          "overwrite": c_idx == 0,
          "append": c_idx > 0,
          "create_parent": c_idx == 0,
        })
        .to_string();
        // Stack v0.5.26 (E14): backoff + no retry for deterministic
        // statuses; the error names the failing chunk (staged errors
        // used not to — the in-memory path already did).
        let total_chunks =
          (att.size as usize + MUSE_FS_CHUNK_BYTES - 1) / MUSE_FS_CHUNK_BYTES;
        let mut ok = false;
        let mut last_err = String::new();
        for attempt in 0..3 {
          match conn
            .unary_json(
              SERVICE_DAEMON,
              "POST",
              "/fs/write",
              write_body.as_bytes(),
              Duration::from_secs(30),
            )
            .await
          {
            Ok((st, _)) if (200..300).contains(&st) => {
              ok = true;
              break;
            }
            Ok((st, _)) => {
              last_err = format!("HTTP {st}");
              if !muse_fs_write_status_retryable(st) {
                break;
              }
            }
            Err(e) => last_err = e.to_string(),
          }
          if attempt < 2 {
            tokio::time::sleep(Duration::from_millis(muse_chunk_retry_delay_ms(attempt))).await;
          }
        }
        if !ok {
          return Err(format!(
            "Muse chunked upload '{}' failed: {last_err} (chunk {}/{total_chunks})",
            att.name,
            c_idx + 1
          ));
        }
        c_idx += 1;
        eprintln!(
          "[muse-upload] staged '{}' chunk {c_idx} ({} bytes)",
          att.name, n
        );
      }
    }

    items.push(serde_json::json!({
      "type": "file_ref",
      "mime_type": mime,
      "path": rel_path,
      "filename": att.name,
    }));
  }
  Ok(items)
}

/// Stack v0.5.35 (R6): one-shot /fs/raw fetch over a fresh Noise
/// connection, for callers outside this module (media repair). The
/// connection is opened, used, and dropped — no session is cached.
pub(crate) async fn fetch_muse_daemon_bytes_via_noise(
  client: &reqwest::Client,
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  raw_path: &str,
  max_bytes: usize,
  timeout: std::time::Duration,
) -> Option<(Vec<u8>, Option<String>)> {
  let mut conn = match connect_muse_noise(client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    _ => return None,
  };
  conn
    .fetch_daemon_file_bytes_timeout(raw_path, max_bytes, timeout)
    .await
}

/// Stack v0.5.41 (D1): the long-retry twin of
/// fetch_muse_daemon_bytes_via_noise — one-shot /fs/raw fetch over a
/// fresh Noise connection, streaming to `dest_path` instead of a
/// Vec. The repair path (fetch_muse_daemon_bytes_via_noise) CANNOT
/// be reused for this: it runs the fast path with the same 15/60 s
/// timeout and the repair caller's 16 MB file cap, so a 51 MB file
/// fails there exactly as it failed in the turn. This wrapper is
/// what the background retry in session_manager.rs calls.
pub(crate) async fn fetch_muse_daemon_file_to_disk_via_noise(
  client: &reqwest::Client,
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  raw_path: &str,
  dest_path: &std::path::Path,
  budget: std::time::Duration,
) -> Option<(u64, Option<String>)> {
  let mut conn = match connect_muse_noise(client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    _ => return None,
  };
  conn.fetch_daemon_file_to_disk(raw_path, dest_path, budget).await
}

async fn connect_muse_noise(
  client: &reqwest::Client,
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
) -> ProtocolOutcome<MuseNoiseConn> {
  // Stack v0.5.89: the Noise handshake (Msg1-Msg3) shares this
  // 2-attempt loop with the WS connect. Before, a handshake
  // failure after a good WS connect fell straight back to the
  // WebView with no retry; now attempt 1 retries once on a fresh
  // WS with force-refreshed creds. Still at most 2 WS connects.
  let mut last_ws_err = None;
  for attempt in 0..2 {
    let creds = match get_cached_or_fetch_creds(client, cookie_header, proxy_url, attempt > 0).await {
      ProtocolOutcome::Ok(c) => c,
      // Stack v0.5.26 (A4): force-refresh ONCE before declaring the
      // session dead — the cached creds may simply be stale while the
      // live session is fine. Attempt 1 re-fetches with
      // force_refresh=true (cache evicted first); only if that also
      // says NeedsAuth is the session really dead.
      ProtocolOutcome::NeedsAuth(m) => {
        if attempt == 0 {
          last_ws_err = Some(m);
          continue;
        }
        return ProtocolOutcome::NeedsAuth(m);
      }
      ProtocolOutcome::FallbackWebView(m) => return ProtocolOutcome::FallbackWebView(m),
      ProtocolOutcome::NeedsApproval { .. } => unreachable!(),
    };

    let request_id = Uuid::new_v4().hyphenated().to_string();
    let mut ws_url = if attempt == 0 {
      resolve_noise_ws_url(&creds.gateway_url)
    } else {
      url::Url::parse(DEFAULT_MUSE_NOISE_WS).unwrap()
    };
    let Some(ws_host) = ws_url.host_str().map(ToString::to_string) else {
      last_ws_err = Some(crate::ui_strings::tr("Muse gateway URL is missing a hostname"));
      continue;
    };
    let ws_port = ws_url.port_or_known_default().unwrap_or(443);
    {
      let mut q = ws_url.query_pairs_mut();
      q.append_pair("vm_id", &creds.vm_id);
      q.append_pair("auth_token", &creds.auth_token);
      if let Some(ref nt) = creds.notary_token {
        q.append_pair("notary_token", nt);
      }
      q.append_pair("app_id", "hatch-web");
      q.append_pair("request_id", &request_id);
    }

    let tcp_stream = match crate::proxy_bridge::connect_proxied_tcp(proxy_url, &ws_host, ws_port).await {
      Ok(s) => s,
      Err(e) => {
        last_ws_err = Some(crate::ui_strings::tr_fmt("Failed to establish the Muse Noise proxy tunnel: {}", &[&e.to_string()]));
        continue;
      }
    };

    let mut ws = match tokio::time::timeout(
      Duration::from_secs(12),
      tokio_tungstenite::client_async_tls(ws_url.as_str(), tcp_stream),
    )
    .await
    {
      Ok(Ok((ws, _))) => ws,
      Ok(Err(e)) => {
        last_ws_err = Some(crate::ui_strings::tr_fmt("Muse Noise WS connection failed: {}", &[&e.to_string()]));
        continue;
      }
      Err(_) => {
        last_ws_err = Some(crate::ui_strings::tr("Muse Noise WS connection timed out"));
        continue;
      }
    };

    // Handshake as a Result so a retryable failure (send/read/
    // decrypt) falls into the next attempt instead of returning.
    // The confidential-CVM case is terminal: retrying cannot help.
    let handshake: Result<MuseNoiseConn, (String, bool)> = async {
      let builder = snow::Builder::new(NOISE_PATTERN.parse().unwrap());
      let keypair = builder.generate_keypair().map_err(|e| {
        (
          crate::ui_strings::tr_fmt("Noise key generation failed: {}", &[&e.to_string()]),
          false,
        )
      })?;
      let mut hs = builder
        .local_private_key(&keypair.private)
        .build_initiator()
        .map_err(|e| {
          (
            crate::ui_strings::tr_fmt("Noise initialization failed: {}", &[&e.to_string()]),
            false,
          )
        })?;

      let mut buf = vec![0u8; 65535];
      let len1 = hs.write_message(&[], &mut buf).map_err(|e| {
        (
          crate::ui_strings::tr_fmt("Noise Msg1 failed: {}", &[&e.to_string()]),
          true,
        )
      })?;
      // Stack v0.5.26 (A1): same send timeout as send_request_with_id —
      // the Msg1 send hung the same way on a half-open socket.
      match tokio::time::timeout(
        Duration::from_secs(MUSE_NOISE_SEND_TIMEOUT_SECS),
        ws.send(Message::Binary(buf[..len1].to_vec().into())),
      )
      .await
      {
        Ok(Ok(())) => {}
        Ok(Err(_)) => {
          return Err((crate::ui_strings::tr("Failed to send Muse Noise Msg1"), true));
        }
        Err(_) => {
          let _ = ws.close(None).await;
          return Err((
            crate::ui_strings::tr("Muse Noise Msg1 send timed out (connection closed)"),
            true,
          ));
        }
      }

      let msg2 = match tokio::time::timeout(Duration::from_secs(10), ws.next()).await {
        Ok(Some(Ok(Message::Binary(b)))) => b,
        _ => return Err((crate::ui_strings::tr("Failed to read Muse Noise Msg2"), true)),
      };
      let len2 = hs.read_message(&msg2, &mut buf).map_err(|e| {
        (
          crate::ui_strings::tr_fmt("Noise Msg2 decryption failed: {}", &[&e.to_string()]),
          true,
        )
      })?;
      let payload2 = &buf[..len2];
      if payload2.windows(12).any(|w| w == b"confidential") {
        return Err((
          crate::ui_strings::tr("The Muse CVM confidential instance needs the web flow"),
          false,
        ));
      }

      let len3 = hs.write_message(&[], &mut buf).map_err(|e| {
        (
          crate::ui_strings::tr_fmt("Noise Msg3 failed: {}", &[&e.to_string()]),
          true,
        )
      })?;
      // Stack v0.5.26 (A1): same send timeout as Msg1.
      match tokio::time::timeout(
        Duration::from_secs(MUSE_NOISE_SEND_TIMEOUT_SECS),
        ws.send(Message::Binary(buf[..len3].to_vec().into())),
      )
      .await
      {
        Ok(Ok(())) => {}
        Ok(Err(_)) => {
          return Err((crate::ui_strings::tr("Failed to send Muse Noise Msg3"), true));
        }
        Err(_) => {
          let _ = ws.close(None).await;
          return Err((
            crate::ui_strings::tr("Muse Noise Msg3 send timed out (connection closed)"),
            true,
          ));
        }
      }

      let transport = hs.into_stateless_transport_mode().map_err(|e| {
        (
          crate::ui_strings::tr_fmt("Failed to switch the Noise transport state: {}", &[&e.to_string()]),
          true,
        )
      })?;

      Ok(MuseNoiseConn {
        ws,
        transport,
        send_nonce: 0,
        recv_nonce: 0,
        assemblies: HashMap::new(),
        next_stream_id: 2,
        sub_line_buf: String::new(),
        queued_sub_lines: VecDeque::new(),
      })
    }
    .await;

    match handshake {
      Ok(conn) => return ProtocolOutcome::Ok(conn),
      Err((msg, retryable)) => {
        if !retryable {
          return ProtocolOutcome::FallbackWebView(msg);
        }
        last_ws_err = Some(msg);
        continue;
      }
    }
  }

  ProtocolOutcome::FallbackWebView(
    last_ws_err.unwrap_or_else(|| crate::ui_strings::tr("Muse Noise WS connection failed")),
  )
}

fn is_muse_idle_activity(code: &str) -> bool {
  matches!(
    code,
    "" | "idle" | "ready" | "done" | "completed" | "finished" | "stopped" | "error" | "failed"
  )
}

fn is_muse_approval_activity(code: &str) -> bool {
  let low = code.to_ascii_lowercase();
  low.contains("approv")
    || low.contains("permission")
    || low.contains("consent")
    || low.contains("confirm")
}

fn muse_message_done_has_pending_work(payload: &Value) -> bool {
  let stop_reason = payload
    .get("stop_reason")
    .or_else(|| payload.get("finish_reason"))
    .and_then(|v| v.as_str())
    .map(|s| s.trim().to_ascii_lowercase())
    .unwrap_or_default();
  if matches!(
    stop_reason.as_str(),
    "tool_use" | "tool_calls" | "requires_action" | "approval"
  ) {
    return true;
  }
  let status = payload
    .get("status")
    .and_then(|v| v.as_str())
    .map(|s| s.trim().to_ascii_lowercase())
    .unwrap_or_default();
  if matches!(
    status.as_str(),
    "waiting_approval" | "pending_approval" | "in_progress" | "running"
  ) {
    return true;
  }
  if payload
    .get("actions")
    .and_then(|v| v.as_array())
    .is_some_and(|a| !a.is_empty())
  {
    return true;
  }
  if let Some(msgs) = payload
    .get("transcript")
    .and_then(|t| t.get("messages"))
    .and_then(|m| m.as_array())
  {
    for m in msgs.iter().rev() {
      if m.get("role").and_then(|r| r.as_str()) == Some("assistant") {
        if let Some(parts) = m.get("content").and_then(|c| c.as_array()) {
          if parts.iter().any(|p| {
            matches!(
              p.get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
              "tool_use" | "tool_call" | "approval" | "permission" | "egress_approval"
            )
          }) {
            return true;
          }
        }
        break;
      }
    }
  }
  false
}

struct MuseStreamState {
  reply_text: String,
  media: Vec<GroupMediaAttachment>,
  last_emit_at: Instant,
  last_emit_len: usize,
  last_text_at: Instant,
  cur_msg_has_text: bool,
  need_paragraph_sep: bool,
  saw_message_done: bool,
  last_activity_code: String,
  settle_deadline: Option<tokio::time::Instant>,
  /// Stack v0.5.10 (R-2): backstop for a message_done that reports REAL
  /// pending work (tool calls / approvals): if no new text arrives within
  /// 30s after message_done, settle with the text we already have instead
  /// of waiting for the 90s idle deadline. Cleared by new text/message.
  done_grace_deadline: Option<tokio::time::Instant>,
  /// Stack v0.5.11 (item 6): whether the "reply mentions an image but
  /// 0 media extracted" diagnostic has already been logged this turn.
  media_diag_logged: bool,
}

async fn process_muse_event_line(
  conn: &mut MuseNoiseConn,
  client: &reqwest::Client,
  cookie_header: &str,
  line: &str,
  state: &mut MuseStreamState,
  progress_tx: &Option<tokio::sync::mpsc::UnboundedSender<String>>,
  ignored_approval_ids: &HashSet<String>,
) -> Option<ProtocolOutcome<ProtocolReply>> {
  let Ok(ev) = serde_json::from_str::<Value>(line) else {
    return None;
  };
  let ev_name = ev.get("event").and_then(|v| v.as_str()).unwrap_or("");
  let payload = ev.get("payload").unwrap_or(&Value::Null);
  match ev_name {
    "delta.message_start" => {
      state.cur_msg_has_text = false;
      state.settle_deadline = None;
      state.done_grace_deadline = None;
      None
    }
    "delta.text_append" => {
      if let Some(t) = payload.get("text").and_then(|v| v.as_str()) {
        if state.need_paragraph_sep && !state.reply_text.trim().is_empty() && !t.is_empty() {
          state.reply_text.push_str("\n\n");
          state.need_paragraph_sep = false;
        }
        state.reply_text.push_str(t);
        if !t.is_empty() {
          state.cur_msg_has_text = true;
        }
        state.settle_deadline = None;
        state.done_grace_deadline = None;
        state.last_text_at = Instant::now();
        if let Some(ref tx) = progress_tx {
          if !state.reply_text.trim().is_empty()
            && (state.reply_text.len().saturating_sub(state.last_emit_len) >= 8
              || state.last_emit_at.elapsed() >= Duration::from_millis(40))
          {
            let _ = tx.send(state.reply_text.clone());
            state.last_emit_at = Instant::now();
            state.last_emit_len = state.reply_text.len();
          }
        }
      }
      None
    }
    "agent.status" => {
      let code = payload
        .get("activity_code")
        .or_else(|| payload.get("status"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
      state.last_activity_code = code.clone();
      if is_muse_approval_activity(&code) {
        if let Some(approval) = conn.fetch_pending_approval(ignored_approval_ids).await {
          return Some(ProtocolOutcome::NeedsApproval {
            partial_text: state.reply_text.clone(),
            thread_url: None,
            approval,
          });
        }
      }
      if is_muse_idle_activity(&code)
        && state.saw_message_done
        && (!state.reply_text.trim().is_empty() || !state.media.is_empty())
      {
        if let Some(approval) = conn.fetch_pending_approval(ignored_approval_ids).await {
          return Some(ProtocolOutcome::NeedsApproval {
            partial_text: state.reply_text.clone(),
            thread_url: None,
            approval,
          });
        }
        return Some(ProtocolOutcome::Ok(ProtocolReply {
          text: state.reply_text.clone(),
          media: std::mem::take(&mut state.media),
          thread_url: None,
          baseline_seq: None,
          sent_id: None,
          prompt_seq: None,
          extra_bubbles: Vec::new(),
          activity_result: None,
        }));
      }
      // Stack v0.5.10 (R-2): a non-idle status AFTER message_done must not
      // un-settle the stream — the text is done; follow-up work must not
      // hold Done hostage (that is what left the typing pill stuck ~60s).
      // Before message_done it still clears the deadline as before.
      if !code.is_empty() && code != "waiting_for_subagents" && !state.saw_message_done {
        state.settle_deadline = None;
      }
      None
    }
    "delta.message_done" => {
      let mut msg_text = String::new();
      let mut extra_links: Vec<String> = Vec::new();
      if let Some(msgs) = payload
        .get("transcript")
        .and_then(|t| t.get("messages"))
        .and_then(|m| m.as_array())
      {
        // Stack v0.5.11 (item 6): TIME-BOUNDED media scan — only
        // assistant messages from the current turn (after the last user
        // message in the transcript, which is the prompt we just sent).
        // Scanning the whole transcript would re-attach images from
        // earlier turns to this reply. If the transcript carries no user
        // message, fall back to the last message only (old behaviour).
        let window_start = msgs
          .iter()
          .rposition(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
          .map(|i| i + 1)
          .unwrap_or_else(|| msgs.len().saturating_sub(1));
        let mut media_parts: Vec<Value> = Vec::new();
        let mut first_assistant = true;
        for m in msgs.iter().skip(window_start).rev() {
          if m.get("role").and_then(|r| r.as_str()) != Some("assistant") {
            continue;
          }
          if let Some(parts) = m.get("content").and_then(|c| c.as_array()) {
            for p in parts {
              // Text still comes only from the LAST assistant message
              // (unchanged behaviour — streamed text already arrived).
              if first_assistant && !state.cur_msg_has_text {
                if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                  msg_text.push_str(t);
                }
              }
              if let Some(url) = muse_part_media_url(p) {
                if muse_part_is_media(p, &url) {
                  media_parts.push(p.clone());
                } else if (url.starts_with("http://") || url.starts_with("https://"))
                  && !state.reply_text.contains(&url)
                  && !msg_text.contains(&url)
                {
                  let label = p
                    .get("title")
                    .or_else(|| p.get("label"))
                    .or_else(|| p.get("name"))
                    .or_else(|| p.get("text"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.replace(['[', ']'], "").trim().to_string())
                    .filter(|s| !s.is_empty() && *s != url);
                  let md = match label {
                    Some(l) => format!("[{l}]({url})"),
                    None => url.to_string(),
                  };
                  if !extra_links.contains(&md) {
                    extra_links.push(md);
                  }
                }
              }
            }
          }
          first_assistant = false;
        }
        if !media_parts.is_empty() {
          let skip_media: std::collections::HashSet<String> = std::collections::HashSet::new();
          for item in extract_muse_media_from_parts(conn, client, cookie_header, &media_parts, &skip_media).await {
            if !state.media.iter().any(|existing| existing.url == item.url) {
              state.media.push(item);
            }
          }
        }
        // Stack v0.5.11 (item 6): diagnostic — the reply text says an
        // image exists but zero media was extracted. Log the transcript
        // part shapes once per turn so the real payload shape can be
        // found and the extractor fixed for real.
        if !state.media_diag_logged
          && state.media.is_empty()
          && muse_text_mentions_image(&format!("{} {msg_text}", state.reply_text))
        {
          state.media_diag_logged = true;
          let mut shapes: Vec<String> = Vec::new();
          for m in msgs.iter().skip(window_start).rev() {
            if m.get("role").and_then(|r| r.as_str()) != Some("assistant") {
              continue;
            }
            if let Some(parts) = m.get("content").and_then(|c| c.as_array()) {
              for p in parts.iter().take(8) {
                let ptype = p
                  .get("type")
                  .and_then(|v| v.as_str())
                  .unwrap_or("?");
                let keys: Vec<&str> = p
                  .as_object()
                  .map(|o| o.keys().map(|k| k.as_str()).collect())
                  .unwrap_or_default();
                shapes.push(format!("{ptype}{{{}}}", keys.join(",")));
              }
            }
            break;
          }
          eprintln!(
            "[muse-media] reply mentions an image but 0 media extracted; current-turn assistant part shapes: [{}]",
            shapes.join(" | ")
          );
        }
      }
      let mut appended = false;
      if !state.cur_msg_has_text && !msg_text.trim().is_empty() && msg_text.trim() != state.reply_text.trim() {
        if !state.reply_text.trim().is_empty() {
          state.reply_text.push_str("\n\n");
        }
        state.reply_text.push_str(&msg_text);
        appended = true;
      }
      if !extra_links.is_empty() {
        if !state.reply_text.trim().is_empty() {
          state.reply_text.push_str("\n\n");
        }
        state.reply_text.push_str(&extra_links.join("\n"));
        appended = true;
      }
      if appended {
        state.last_text_at = Instant::now();
        if let Some(ref tx) = progress_tx {
          let _ = tx.send(state.reply_text.clone());
          state.last_emit_at = Instant::now();
          state.last_emit_len = state.reply_text.len();
        }
      }
      state.saw_message_done = true;
      state.cur_msg_has_text = false;
      state.need_paragraph_sep = !state.reply_text.trim().is_empty();

      if let Some(approval) = conn.fetch_pending_approval(ignored_approval_ids).await {
        return Some(ProtocolOutcome::NeedsApproval {
          partial_text: state.reply_text.clone(),
          thread_url: None,
          approval,
        });
      }

      if !state.reply_text.trim().is_empty() || !state.media.is_empty() {
        // Stack v0.5.10 (R-2): split "still working" into real pending
        // work (tool calls / approvals / in-progress status in the payload)
        // vs a mere non-idle activity code. A non-idle code alone no longer
        // holds the stream open: settle 2s after message_done. Real pending
        // work still waits, but only up to a 30s grace backstop — after that
        // we settle with the text we have instead of waiting ~90s for idle.
        let pending_work = muse_message_done_has_pending_work(payload);
        if pending_work {
          state.settle_deadline = None;
          state.done_grace_deadline =
            Some(tokio::time::Instant::now() + Duration::from_secs(30));
        } else {
          state.settle_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(2));
          state.done_grace_deadline = None;
        }
      }
      None
    }
    _ => {
      let ev_low = ev_name.to_ascii_lowercase();
      // Stack v0.5.10 (R-2): same guard as agent.status — a tool event
      // after message_done must not un-settle the stream.
      if !state.saw_message_done
        && (ev_low.starts_with("tool.")
          || ev_low.contains("tool_call")
          || ev_low.contains("tool_use"))
      {
        state.settle_deadline = None;
      }
      let payload_hint = payload
        .get("approval_id")
        .or_else(|| payload.get("approvalId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
      let is_terminal_approval_ev = [
        "resolved",
        "approved",
        "denied",
        "auto_allow",
        "dismissed",
        "expired",
        "cancelled",
        "completed",
      ]
      .iter()
      .any(|kw| ev_low.contains(kw));
      let payload_status = payload
        .get("status")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
      let payload_is_terminal = matches!(
        payload_status.as_str(),
        "approved"
          | "auto_allowed"
          | "auto_allow"
          | "denied"
          | "resolved"
          | "timed_out"
          | "cancelled"
          | "completed"
          | "expired"
      );
      if !is_terminal_approval_ev
        && !payload_is_terminal
        && (ev_low.contains("permission")
          || ev_low.contains("approval")
          || ev_low.contains("confirm")
          || ev_low.contains("consent")
          || ev_low.contains("authorize")
          || ev_low.contains("egress")
          || payload_hint.is_some())
      {
        if let Some(approval) = conn.fetch_pending_approval(ignored_approval_ids).await {
          return Some(ProtocolOutcome::NeedsApproval {
            partial_text: state.reply_text.clone(),
            thread_url: None,
            approval,
          });
        }
        if let Some(aid) = payload_hint {
          if !ignored_approval_ids.contains(aid)
            && (payload_status.is_empty() || payload_status == "pending")
          {
            let approval = build_muse_approval_request(payload, aid.to_string());
            return Some(ProtocolOutcome::NeedsApproval {
              partial_text: state.reply_text.clone(),
              thread_url: None,
              approval,
            });
          }
        }
        eprintln!("[muse-event] ignored non-pending event: {}", ev_name);
      }
      None
    }
  }
}

async fn stream_muse_reply(
  conn: &mut MuseNoiseConn,
  client: &reqwest::Client,
  cookie_header: &str,
  progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
  ignored_approval_ids: HashSet<String>,
  // Stack v0.5.24 (F7): the turn's attachment size decides the hard
  // deadline (600 s when >= 10 MB total, else 240 s).
  has_large_attachment: bool,
) -> ProtocolOutcome<ProtocolReply> {
  let started_at = tokio::time::Instant::now();
  let hard_deadline =
    started_at + Duration::from_secs(muse_poll_deadline_secs(has_large_attachment));
  let mut idle_deadline = started_at + Duration::from_secs(90);
  let mut last_probe_at = Instant::now();
  let mut state = MuseStreamState {
    reply_text: String::new(),
    media: Vec::new(),
    last_emit_at: Instant::now(),
    last_emit_len: 0,
    last_text_at: Instant::now(),
    cur_msg_has_text: false,
    need_paragraph_sep: false,
    saw_message_done: false,
    last_activity_code: String::new(),
    settle_deadline: None,
    done_grace_deadline: None,
    media_diag_logged: false,
  };

  // Stack v0.5.14 (P1-6): the queue is (stream_id, line) now — the
  // main-chat path mixes both channels by design, so it ignores the id.
  while let Some((_sid, line)) = conn.queued_sub_lines.pop_front() {
    if let Some(res) = process_muse_event_line(
      conn,
      client,
      cookie_header,
      &line,
      &mut state,
      &progress_tx,
      &ignored_approval_ids,
    )
    .await
    {
      return res;
    }
  }

  while tokio::time::Instant::now() < idle_deadline && tokio::time::Instant::now() < hard_deadline {
    let now = tokio::time::Instant::now();
    // Stack v0.5.10 (R-2): settle when EITHER the 2s settle deadline fires
    // (text done, no real pending work) OR the 30s grace backstop fires
    // (message_done reported real pending work, but nothing new arrived).
    let settle_due = state
      .settle_deadline
      .is_some_and(|sd| now >= sd)
      || state
        .done_grace_deadline
        .is_some_and(|gd| now >= gd);
    if settle_due {
      if let Some(approval) = conn.fetch_pending_approval(&ignored_approval_ids).await {
        return ProtocolOutcome::NeedsApproval {
          partial_text: state.reply_text,
          thread_url: None,
          approval,
        };
      }
      if !state.reply_text.trim().is_empty() || !state.media.is_empty() {
        return ProtocolOutcome::Ok(ProtocolReply {
          text: state.reply_text,
          media: state.media,
          thread_url: None,
          baseline_seq: None,
          sent_id: None,
          prompt_seq: None,
          extra_bubbles: Vec::new(),
          activity_result: None,
        });
      }
      state.settle_deadline = None;
      state.done_grace_deadline = None;
    }

    if state.last_text_at.elapsed() >= Duration::from_secs(2)
      && last_probe_at.elapsed() >= Duration::from_millis(2500)
    {
      last_probe_at = Instant::now();
      if let Some(approval) = conn.fetch_pending_approval(&ignored_approval_ids).await {
        return ProtocolOutcome::NeedsApproval {
          partial_text: state.reply_text,
          thread_url: None,
          approval,
        };
      }
    }

    let read_timeout = {
      let mut timeout = Duration::from_millis(2500);
      if let Some(sd) = state.settle_deadline {
        timeout = timeout
          .min(sd.saturating_duration_since(tokio::time::Instant::now()))
          .max(Duration::from_millis(10));
      }
      if let Some(gd) = state.done_grace_deadline {
        timeout = timeout
          .min(gd.saturating_duration_since(tokio::time::Instant::now()))
          .max(Duration::from_millis(10));
      }
      timeout
    };

    let ev = match conn.read_next_event(read_timeout).await {
      Ok(ev) => ev,
      Err(MuseReadErr::Timeout) => {
        // Stack v0.5.10 (R-2): same settle/grace check as the top of loop.
        let now = tokio::time::Instant::now();
        let settle_due = state.settle_deadline.is_some_and(|sd| now >= sd)
          || state.done_grace_deadline.is_some_and(|gd| now >= gd);
        if settle_due {
          if let Some(approval) = conn.fetch_pending_approval(&ignored_approval_ids).await {
            return ProtocolOutcome::NeedsApproval {
              partial_text: state.reply_text,
              thread_url: None,
              approval,
            };
          }
          if !state.reply_text.trim().is_empty() || !state.media.is_empty() {
            return ProtocolOutcome::Ok(ProtocolReply {
              text: state.reply_text,
              media: state.media,
              thread_url: None,
              baseline_seq: None,
              sent_id: None,
              prompt_seq: None,
              extra_bubbles: Vec::new(),
              activity_result: None,
            });
          }
          state.settle_deadline = None;
          state.done_grace_deadline = None;
        }
        if state.last_text_at.elapsed() >= Duration::from_secs(2)
          && last_probe_at.elapsed() >= Duration::from_millis(2500)
        {
          last_probe_at = Instant::now();
          if let Some(approval) = conn.fetch_pending_approval(&ignored_approval_ids).await {
            return ProtocolOutcome::NeedsApproval {
              partial_text: state.reply_text,
              thread_url: None,
              approval,
            };
          }
        }
        continue;
      }
      Err(MuseReadErr::Fatal(_)) => break,
    };
    idle_deadline = (tokio::time::Instant::now() + Duration::from_secs(75)).min(hard_deadline);

    match ev {
      MuseStreamEvent::Response { stream_id, body, .. } => conn.push_sub_bytes(stream_id, &body),
      MuseStreamEvent::BodyChunk { stream_id, data, .. } => conn.push_sub_bytes(stream_id, &data),
      MuseStreamEvent::Reset { .. } => {}
    }

    while let Some((_sid, line)) = conn.queued_sub_lines.pop_front() {
      if let Some(res) = process_muse_event_line(
        conn,
        client,
        cookie_header,
        &line,
        &mut state,
        &progress_tx,
        &ignored_approval_ids,
      )
      .await
      {
        return res;
      }
    }
  }

  if let Some(approval) = conn.fetch_pending_approval(&ignored_approval_ids).await {
    return ProtocolOutcome::NeedsApproval {
      partial_text: state.reply_text,
      thread_url: None,
      approval,
    };
  }

  if !state.reply_text.trim().is_empty() || !state.media.is_empty() {
    ProtocolOutcome::Ok(ProtocolReply {
      text: state.reply_text,
      media: state.media,
      thread_url: None,
      baseline_seq: None,
      sent_id: None,
      prompt_seq: None,
      extra_bubbles: Vec::new(),
      activity_result: None,
    })
  } else {
    ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Muse Noise hasn't received a complete reply yet. Falling back to WebView."))
  }
}

// ---- Stack v0.5.11 (item 1): per-group side chats via session_id ----
//
// The Muse protocol (Meta's muse.ai "Hatch") selects the conversation
// with `session_id` in the /chat/stream body: omit it = main chat,
// include it = that side chat. `node_id` is a persistent client/device
// identity, NOT the chat selector — its semantics are unchanged here.
// Side-chat replies never arrive as live subscribe events (subscribe only
// covers main-chat traffic), so a side-chat turn collects its reply by
// polling chat.history with the same session_id (see
// ~/workspace/research_notes/muse-side-chat-protocol-20261206-0458/report.md).
// Creation is explicit via session.start + session.rename; a fresh
// client-chosen id is NOT assumed to auto-create a chat. Any failure
// falls back to the main chat — a side chat is never faked.

/// One message from `chat.history`, parsed flexibly: the response shape
/// is undocumented, so every field below is best-effort.
#[derive(Debug, Clone, Default)]
/// Stack v0.5.12 (P0-1): one history message. `seq_real` is true when the
/// payload carried a real numeric seq/sequence/index (false = the index
/// fallback, which says nothing about order); `id` is the message id when
/// present (the primary identity for baseline exclusion); `is_user` is the
/// normalized role (user/human).
/// Stack v0.5.15 (§12.4): the real history shape is a muse-cli event
/// (`result.chat_events`): `event_name` ("message.assistant" /
/// "message.user"), `reply_to` (reply_to_message_id, event or payload
/// level — a self-referential reply_to is a proactive push, not a
/// reply), `text_src` (which key/path the text was extracted from —
/// "payload.display_text", "payload.content", "display_text", ... or
/// "none"; logged so the phone log proves the fix).
pub struct MuseHistoryMessage {
  pub seq: i64,
  pub seq_real: bool,
  pub role: String,
  pub text: String,
  pub parts: Vec<Value>,
  pub done: bool,
  pub id: Option<String>,
  pub is_user: bool,
  pub event_name: String,
  pub reply_to: Option<String>,
  pub text_src: String,
  /// Stack v0.5.23 (F2): this message carries a link-preview card
  /// whose URL could be extracted (a `preview: true` part, or a raw
  /// part of preview kind). Preview cards name their event
  /// (`delta.presentation`) and carry no completion status, so the
  /// strict-reply event/done gates must be loosened for exactly these
  /// messages — and only these.
  pub has_preview_url: bool,
  /// Stack v0.5.25 (F5): the raw `payload` object of the event and
  /// the raw top-level `resources` value, kept verbatim (Null when
  /// absent) so a later pass can read file references the first
  /// parse did not know how to interpret. The proven phone case is
  /// a member-made file arriving as `delta.presentation, done=0,
  /// parts=0` — its reference lives somewhere in the payload, and
  /// the exact field is still UNPROVEN from the phone log (see the
  /// shape log in `muse_log_presentation_file_shape`); these fields
  /// are the raw material for that proof, not a claim about it.
  pub payload: Value,
  pub resources: Value,
}

/// Stack v0.5.12 (P0-1): normalize a role value. Accepts a plain string
/// ("assistant", "model", ...) and a nested object ({"name": "assistant"},
/// {"type": ...}, {"label": ...}).
fn muse_normalized_role(msg: &Value) -> String {
  // Stack v0.5.15 (§12.4): the real history shape is a muse-cli event
  // (`result.chat_events`) — the role lives in `payload.role`, or in
  // `event_name` ("message.assistant" -> assistant, "message.user" ->
  // user), exactly as muse-cli's fmt_event does (`p.get("role") or
  // e.get("event_name")`).
  if let Some(p) = msg.get("payload").and_then(|v| v.as_object()) {
    if let Some(r) = p.get("role").and_then(|v| v.as_str()) {
      let r = r.trim().to_ascii_lowercase();
      if !r.is_empty() {
        return r;
      }
    }
  }
  if let Some(en) = msg.get("event_name").and_then(|v| v.as_str()) {
    let en = en.trim().to_ascii_lowercase();
    if let Some(suffix) = en.strip_prefix("message.") {
      if !suffix.is_empty() {
        return suffix.to_string();
      }
    }
  }
  // Stack v0.5.13 (P0-3): the role may also live in `from`, `speaker`,
  // or `type`. `type` is whitelisted to known role words — a `type` of
  // "text" (a part kind) must not become the message role.
  for k in ["role", "sender", "author", "from", "speaker", "type"] {
    let Some(v) = msg.get(k) else {
      continue;
    };
    let r = match v {
      Value::String(s) => s.trim().to_ascii_lowercase(),
      Value::Object(_) => ["name", "type", "label"]
        .iter()
        .filter_map(|nk| v.get(nk).and_then(|x| x.as_str()))
        .map(|s| s.trim().to_ascii_lowercase())
        .find(|s| !s.is_empty())
        .unwrap_or_default(),
      _ => String::new(),
    };
    if r.is_empty() {
      continue;
    }
    if k == "type"
      && !matches!(
        r.as_str(),
        "user" | "human" | "assistant" | "model" | "ai" | "bot" | "system"
      )
    {
      continue;
    }
    return r;
  }
  String::new()
}

fn muse_is_assistant_role(role: &str) -> bool {
  matches!(role, "assistant" | "model" | "ai" | "bot")
}

/// Stack v0.5.14 (P0-1): extract text from ANY JSON shape a history
/// message, part, or fragment can take. The v0.5.13 extractor only read
/// `content` as a string or array and `fragments` as strings or
/// `{"text": ...}` — the real history API stores text as a content
/// OBJECT (`{"type":"text","text":...}`), as `response.content` (array),
/// and as SSE-patch fragments (`{"p":...,"o":"APPEND","v":"..."}`), all
/// of which read as "" and made both the prompt and the reply
/// undetectable (analysis Kasus B/D/E/G/N). Depth-capped recursion;
/// never reads `id`/`role`/`seq`/`type` as text.
fn muse_value_text(v: &Value, depth: usize) -> String {
  if depth > 6 {
    return String::new();
  }
  match v {
    Value::String(s) => s.clone(),
    Value::Array(items) => {
      let mut out = String::new();
      for it in items {
        out.push_str(&muse_value_text(it, depth + 1));
      }
      out
    }
    Value::Object(_) => {
      // Stack v0.5.15 (§12.4): muse-cli events carry the text in
      // `payload.display_text` (primary) — check it alongside `text`.
      if let Some(t) = v.get("display_text").and_then(|x| x.as_str()) {
        if !t.is_empty() {
          return t.to_string();
        }
      }
      if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
        if !t.is_empty() {
          return t.to_string();
        }
      }
      // SSE-patch fragment value ("v") — the delta text itself.
      if let Some(t) = v.get("v").and_then(|x| x.as_str()) {
        if !t.is_empty() {
          return t.to_string();
        }
      }
      // Stack v0.5.15 (§12.4/§4-fallback): also recurse into the
      // envelope/container keys a chat_events entry can hide text
      // under (payload, data, blocks, ...). `type`/`id`/`role`/`seq`
      // stay excluded — they are metadata, never reply text.
      for key in [
        "content", "response", "message", "fragments", "parts", "data", "payload", "body", "delta",
        "output", "result", "value", "detail", "summary", "blocks", "items", "nodes", "children",
      ] {
        if let Some(inner) = v.get(key) {
          let t = muse_value_text(inner, depth + 1);
          if !t.is_empty() {
            return t;
          }
        }
      }
      String::new()
    }
    _ => String::new(),
  }
}

/// Join the text of a parts array, tolerating any nesting the real
/// payload uses (`{ "content": { "text": ... } }`,
/// `{ "response": { "text": ... } }`, SSE-patch `{"v": ...}`).
/// Stack v0.5.14 (P0-1): via muse_value_text (was a fixed key list).
fn muse_parts_text(parts: &[Value]) -> String {
  let mut text = String::new();
  for p in parts {
    text.push_str(&muse_value_text(p, 0));
  }
  text
}

/// Stack v0.5.12 (P0-1): text from more fields than the v0.5.11 parser.
/// Order: `text` -> `content` (string, parts array, or OBJECT) ->
/// `message` -> `parts` array -> `fragments` -> `response`. An empty
/// field falls through to the next source instead of returning empty
/// text. `parts` (the content/parts array) is kept for media extraction.
/// Stack v0.5.13 (P0-3): also `fragments` (strings or `{ "text": ... }`
/// objects) and `response.text`.
/// Stack v0.5.14 (P0-1): every source now goes through
/// muse_value_text, so content-objects, `response.content` arrays and
/// SSE-patch fragments (`v`-key) yield their text instead of "".
/// Stack v0.5.15 (§12.4): text + source path. Order follows muse-cli's
/// `fmt_event` (payload first — it is the authoritative text):
/// `payload.display_text` -> `payload.content` -> top-level
/// `display_text` -> `message` as OBJECT (via muse_value_text) -> the
/// old arms (`text`, `content`, `message` string, `parts`, `fragments`,
/// `response`) -> last-resort leaf scan. The source is recorded so the
/// phone log proves which field carried the text.
/// Stack v0.5.17 (d): resolve a media URL to an absolute, fetchable
/// one. Relative `/fs/raw/...` paths are anchored on the Muse origin
/// (`MUSE_ORIGIN`, the same base the protocol uses for its own API
/// calls — verified in this file, not guessed); schemeless host paths
/// get `https://`. Callers must only pass values that already look like
/// a URL/path (see `muse_url_is_fetchable`) — a bare id must never
/// reach this function, or it would fabricate a URL for it.
fn muse_resolve_media_url(url: &str) -> String {
  let u = url.trim();
  // Stack v0.5.25 (F2): a bare `sandbox://...` ref stays a bare ref
  // — never fabricate `{MUSE_ORIGIN}/sandbox://...` for it (that
  // fabrication is what created the hybrid form in part keys); and a
  // hybrid `https://muse.ai/sandbox://...` is stripped back to the
  // bare ref, so every caller sees the same daemon spelling. Only
  // the Muse origin prefix is stripped; `sandbox://` under any other
  // host stays an ordinary URL (it will fail the fetch and the F1
  // log surfaces it).
  if u.starts_with("sandbox://") {
    return u.to_string();
  }
  if let Some(idx) = u.find("sandbox://") {
    let before = u[..idx].trim_end_matches('/');
    if before == "https://muse.ai" || before == "http://muse.ai" {
      return u[idx..].to_string();
    }
  }
  if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("data:") {
    return u.to_string();
  }
  if let Some(rest) = u.strip_prefix("//") {
    return format!("https://{rest}");
  }
  if let Some(rest) = u.strip_prefix('/') {
    return format!("{MUSE_ORIGIN}/{rest}");
  }
  // Bare relative path ("fs/raw/x.png") — first segment with a dot
  // looks like a host ("cdn.example.com/x.png"), otherwise it is a
  // path on the Muse origin.
  if u.contains('/') {
    let first = u.split('/').next().unwrap_or("");
    if first.contains('.') {
      return format!("https://{u}");
    }
    return format!("{MUSE_ORIGIN}/{u}");
  }
  u.to_string()
}

/// Stack v0.5.17 (d): does this string look like something that can be
/// fetched (absolute URL, `data:` URL, or a path)? A bare token such as
/// "abc123" is an id, not a URL.
fn muse_url_is_fetchable(s: &str) -> bool {
  let s = s.trim();
  s.starts_with("http://")
    || s.starts_with("https://")
    || s.starts_with("data:")
    || s.starts_with("//")
    || s.contains('/')
}

/// Stack v0.5.17 (d): infer the attachment kind from an explicit type,
/// a MIME, or the URL extension — in that order. `default_kind` is
/// what the container already says (`images` -> "image", `videos` ->
/// "video", `resources` -> "file") and is only used when nothing else
/// gives a signal.
fn muse_media_kind_for_parts(
  ptype: Option<&str>,
  mime: Option<&str>,
  url: &str,
  default_kind: &str,
) -> &'static str {
  if let Some(t) = ptype.map(|s| s.trim().to_ascii_lowercase()) {
    match t.as_str() {
      "image" | "photo" | "picture" => return "image",
      "video" => return "video",
      "file" | "attachment" | "document" | "resource" => return "file",
      _ => {}
    }
  }
  if let Some(m) = mime.map(|s| s.trim().to_ascii_lowercase()) {
    if m.starts_with("image/") {
      return "image";
    }
    if m.starts_with("video/") {
      return "video";
    }
    if !m.is_empty() {
      return "file";
    }
  }
  let path = url
    .to_ascii_lowercase()
    .split(['?', '#'])
    .next()
    .unwrap_or("")
    .to_string();
  if [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".svg", ".avif", ".heic"]
    .iter()
    .any(|e| path.ends_with(e))
  {
    return "image";
  }
  if [".mp4", ".mov", ".webm", ".avi", ".mkv", ".m4v"]
    .iter()
    .any(|e| path.ends_with(e))
  {
    return "video";
  }
  if [
    ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".zip", ".rar", ".7z", ".txt",
    ".md", ".csv", ".json",
  ]
  .iter()
  .any(|e| path.ends_with(e))
  {
    return "file";
  }
  match default_kind {
    "image" => "image",
    "video" => "video",
    _ => "file",
  }
}

/// Stack v0.5.17 (d): the id carried by a media entry that has no URL
/// (`id` / `file_id` / `asset_id` / ... at the top level or nested
/// under `file` / `asset` / `source` / `data`).
fn muse_part_id(p: &Value) -> Option<String> {
  for k in [
    "id",
    "file_id",
    "asset_id",
    "resource_id",
    "download_id",
    "media_id",
    "fileId",
    "assetId",
    "resourceId",
  ] {
    if let Some(s) = p
      .get(k)
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      return Some(s.to_string());
    }
  }
  for key in ["file", "asset", "source", "data"] {
    if let Some(o) = p.get(key).and_then(|v| v.as_object()) {
      for k in ["id", "file_id", "asset_id"] {
        if let Some(s) = o
          .get(k)
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          return Some(s.to_string());
        }
      }
    }
  }
  None
}

/// Stack v0.5.17 (d): normalize ONE `payload.data` / `resources` entry
/// into a transcript-like part (`{"type","url","name?","mime_type?"}`),
/// defensively accepting all three shapes (Opsi B — no phone log of a
/// filled `payload.data` exists yet):
/// (i) a plain string URL; (ii) an object `{url, name?, mime_type?}`;
/// (iii) an object (or bare token) with only an id — returned as a
/// `{"type":"media_unresolved","id":...}` marker, NEVER fabricated
/// into a URL (Muse has no Dot-style `/files/download/{id}` endpoint;
/// the marker is logged and skipped by the extractor).
/// Returns None only for entries with neither a URL nor an id.
/// Stack v0.5.18 (F4): name + inline content of a file entry that
/// carries no URL and no id. Content may sit under `content`, `text`
/// or `body` — directly or nested under `file`/`data`/`asset` — and
/// must be a non-empty string. Image/video entries are excluded: their
/// content is binary, not text. Returns None when there is no usable
/// name or no inline content (a bare `{path}` entry is not this shape).
fn muse_inline_file_content(entry: &Value) -> Option<(String, String)> {
  let mime = entry
    .get("mime_type")
    .or_else(|| entry.get("content_type"))
    .or_else(|| entry.get("mime"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .unwrap_or("");
  if mime.starts_with("image/") || mime.starts_with("video/") {
    return None;
  }
  let name = entry
    .get("name")
    .or_else(|| entry.get("filename"))
    .or_else(|| entry.get("title"))
    .or_else(|| entry.get("label"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())?;
  let content = entry
    .get("content")
    .or_else(|| entry.get("text"))
    .or_else(|| entry.get("body"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|s| s.to_string())
    .or_else(|| {
      for key in ["file", "data", "asset"] {
        if let Some(c) = entry
          .get(key)
          .and_then(|o| o.get("content").or_else(|| o.get("text")))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          return Some(c.to_string());
        }
      }
      None
    })?;
  Some((name.to_string(), content))
}

/// Stack v0.5.18: best-guess MIME from a filename extension, for
/// inline-content files whose entry carries no mime type.
/// Stack v0.5.38: pub(crate) so the Review media-forwarding stager in
/// session_manager.rs can reuse the same mapping (M47: code files get
/// a text MIME, never application/octet-stream).
pub(crate) fn muse_mime_for_filename(name: &str) -> String {
  let lower = name.to_ascii_lowercase();
  let ext = lower.rsplit('.').next().unwrap_or("");
  match ext {
    "md" | "markdown" => "text/markdown".to_string(),
    "txt" => "text/plain".to_string(),
    "json" => "application/json".to_string(),
    "csv" => "text/csv".to_string(),
    "html" | "htm" => "text/html".to_string(),
    "pdf" => "application/pdf".to_string(),
    "png" => "image/png".to_string(),
    "jpg" | "jpeg" => "image/jpeg".to_string(),
    "gif" => "image/gif".to_string(),
    "webp" => "image/webp".to_string(),
    "mp4" => "video/mp4".to_string(),
    "mov" => "video/quicktime".to_string(),
    "mp3" => "audio/mpeg".to_string(),
    "zip" => "application/zip".to_string(),
    // 0.5.37 M47: code source files used to fall through to
    // application/octet-stream, which the Kotlin shell could not map to a
    // text viewer ("No app can open this file"). Map them to text types.
    "py" => "text/x-python".to_string(),
    "js" => "text/javascript".to_string(),
    "java" => "text/x-java-source".to_string(),
    "ts" => "text/typescript".to_string(),
    "css" => "text/css".to_string(),
    "xml" => "text/xml".to_string(),
    "yaml" | "yml" => "text/yaml".to_string(),
    "go" | "rs" | "kt" | "log" => "text/plain".to_string(),
    _ => "application/octet-stream".to_string(),
  }
}

/// Stack v0.5.23 (F3): is this kind string a link-preview / presentation
/// card (not a file/image)? The documented shape (nikships PROTOCOL.md)
/// is a `delta.presentation` event with `payload.kind ==
/// "external_link"` and the URL in `data.url`; `internal_link_action_card`
/// carries it in `data.data.url`. No code in Stack or upstream v0.6.0
/// reads these — this is the first reader.
fn muse_is_preview_kind(s: &str) -> bool {
  matches!(
    s.trim().to_ascii_lowercase().as_str(),
    "external_link" | "external-link" | "preview" | "link_preview" | "presentation"
  )
}

/// Stack v0.5.23 (F3): pull a preview-card URL (+ title) out of one
/// entry/object. URL candidates in order: `data.url`,
/// `data.data.url` (internal_link_action_card), `preview.url`,
/// `external_link.url`, `presentation.url`, then the plain URL fields.
/// Only http(s) URLs count — a sandbox:// target is not a link card.
fn muse_preview_url_from_entry(entry: &Value) -> Option<(String, Option<String>)> {
  let url_from = |v: &Value| -> Option<String> {
    v.as_str()
      .map(str::trim)
      .filter(|s| {
        !s.is_empty() && (s.starts_with("http://") || s.starts_with("https://"))
      })
      .map(|s| s.to_string())
  };
  let mut url: Option<String> = None;
  if url.is_none() {
    url = entry
      .get("data")
      .and_then(|d| d.get("url"))
      .and_then(url_from);
  }
  if url.is_none() {
    url = entry
      .get("data")
      .and_then(|d| d.get("data"))
      .and_then(|d| d.get("url"))
      .and_then(url_from);
  }
  for key in ["preview", "external_link", "presentation"] {
    if url.is_none() {
      url = entry.get(key).and_then(|o| o.get("url")).and_then(url_from);
    }
  }
  for key in ["url", "href", "link", "download_url", "content_url", "src"] {
    if url.is_none() {
      url = entry.get(key).and_then(url_from);
    }
  }
  let url = url?;
  let title = entry
    .get("title")
    .or_else(|| entry.get("name"))
    .or_else(|| entry.get("filename"))
    .or_else(|| entry.get("label"))
    .or_else(|| entry.get("data").and_then(|d| d.get("title")))
    .or_else(|| entry.get("data").and_then(|d| d.get("name")))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|s| s.to_string());
  Some((url, title))
}

/// Stack v0.5.23 (F3): is this normalized/raw part a preview card?
/// Normalized preview parts carry `"preview": true`; raw content parts
/// carry the kind in `type`/`kind`.
fn muse_is_preview_part(p: &Value) -> bool {
  if p.get("preview").and_then(|v| v.as_bool()).unwrap_or(false) {
    return true;
  }
  let kind = p
    .get("type")
    .or_else(|| p.get("kind"))
    .and_then(|v| v.as_str())
    .unwrap_or("");
  muse_is_preview_kind(kind)
}

fn muse_normalize_payload_media_entry(entry: &Value, default_kind: &str) -> Option<Value> {
  match entry {
    Value::String(s) => {
      let s = s.trim();
      if s.is_empty() {
        return None;
      }
      if muse_url_is_fetchable(s) {
        let kind = muse_media_kind_for_parts(None, None, s, default_kind);
        return Some(serde_json::json!({"type": kind, "url": muse_resolve_media_url(s)}));
      }
      Some(serde_json::json!({"type": "media_unresolved", "id": s}))
    }
    Value::Object(_) => {
      // Stack v0.5.23 (F3): a link-preview / presentation card entry
      // (`kind: "external_link"` / `"preview"` / `"presentation"`).
      // Its URL lives in `data.url` (or `data.data.url`), NOT in the
      // plain URL fields the generic path reads — without this branch
      // the card silently produced no part at all. The part is typed
      // "link" (not "file") so the extractor routes it through
      // `muse_plain_link_file_attachment` into a file card, and it is
      // marked `"preview": true` so the strict-reply gates (F2) can
      // recognise the message that carries it.
      let entry_kind = entry
        .get("type")
        .or_else(|| entry.get("kind"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
      if muse_is_preview_kind(entry_kind) {
        match muse_preview_url_from_entry(entry) {
          Some((url, title)) => {
            let mut part = serde_json::json!({"type": "link", "url": url, "preview": true});
            if let Some(name) = title {
              part["name"] = Value::String(name);
            }
            return Some(part);
          }
          None => {
            let keys: Vec<&str> = entry
              .as_object()
              .map(|o| o.keys().map(|k| k.as_str()).collect())
              .unwrap_or_default();
            crate::diag_log::diag_log(&format!(
              "[muse-media] preview entry without extractable URL, skipped keys={keys:?} kind={entry_kind}",
            ));
            return None;
          }
        }
      }
      if let Some(raw_url) = muse_part_media_url(entry) {
        if !muse_url_is_fetchable(&raw_url) {
          // A "url" that is really a bare id.
          return Some(serde_json::json!({"type": "media_unresolved", "id": raw_url.trim()}));
        }
        let url = muse_resolve_media_url(&raw_url);
        let kind = muse_media_kind_for_parts(
          entry
            .get("type")
            .or_else(|| entry.get("kind"))
            .and_then(|v| v.as_str()),
          entry
            .get("mime_type")
            .or_else(|| entry.get("content_type"))
            .or_else(|| entry.get("mime"))
            .and_then(|v| v.as_str()),
          &url,
          default_kind,
        );
        let mut part = serde_json::json!({"type": kind, "url": url});
        if let Some(name) = entry
          .get("name")
          .or_else(|| entry.get("filename"))
          .or_else(|| entry.get("title"))
          .or_else(|| entry.get("label"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          part["name"] = Value::String(name.to_string());
        }
        if let Some(mime) = entry
          .get("mime_type")
          .or_else(|| entry.get("content_type"))
          .or_else(|| entry.get("mime"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          part["mime_type"] = Value::String(mime.to_string());
        }
        return Some(part);
      }
      // Stack v0.5.25 (F5): a file entry that carries only a daemon
      // path — no URL and no inline content. The proven phone shape
      // for a member-made file is a presentation event with no parts
      // at all, so its reference must be a path, not a URL. The path
      // IS the download reference — route it through /fs/raw like
      // any daemon ref, instead of dropping the entry at the keys
      // log below. Nothing is fabricated: the path must be present
      // in the entry itself, top-level or nested under
      // source/file/asset/data, and must look like a daemon path;
      // entries without one still fall through. A bare file name in
      // display_text can only ever supply the NAME, never a
      // location — so a filename with no path anywhere still yields
      // no part here; the shape log records that case for the next
      // phone test instead of guessing the field. This runs before
      // the id branch on purpose: an entry with BOTH an id and a
      // path is downloadable via the path, while an id alone is not
      // resolvable at all.
      if let Some(path) = muse_daemon_path_from_part(entry) {
        let kind = muse_media_kind_for_parts(
          entry
            .get("type")
            .or_else(|| entry.get("kind"))
            .and_then(|v| v.as_str()),
          entry
            .get("mime_type")
            .or_else(|| entry.get("content_type"))
            .or_else(|| entry.get("mime"))
            .and_then(|v| v.as_str()),
          &path,
          default_kind,
        );
        let name = entry
          .get("name")
          .or_else(|| entry.get("filename"))
          .or_else(|| entry.get("title"))
          .or_else(|| entry.get("label"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(|s| s.to_string())
          .or_else(|| {
            let tail = path
              .split(['?', '#'])
              .next()
              .unwrap_or("")
              .rsplit('/')
              .next()
              .unwrap_or("");
            let tail = muse_percent_decode(tail);
            let tail = tail.trim();
            if tail.is_empty() {
              None
            } else {
              Some(tail.to_string())
            }
          });
        let mut part = serde_json::json!({"type": kind, "url": path});
        if let Some(n) = name {
          part["name"] = Value::String(n);
        }
        if let Some(mime) = entry
          .get("mime_type")
          .or_else(|| entry.get("content_type"))
          .or_else(|| entry.get("mime"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          part["mime_type"] = Value::String(mime.to_string());
        }
        return Some(part);
      }
      if let Some(id) = muse_part_id(entry) {
        return Some(serde_json::json!({"type": "media_unresolved", "id": id}));
      }
      // Stack v0.5.18 (F4): a file the member MADE (not uploaded) often
      // carries no URL and no id — only a name + its content inline
      // (the proven Grup chat 4 shape: thesis-review-science.md with
      // its text rendered in the preview). Accept it as an inline
      // content part; the extractor stages the content into a data URL
      // instead of dropping it.
      if let Some((name, content)) = muse_inline_file_content(entry) {
        let mime = entry
          .get("mime_type")
          .or_else(|| entry.get("content_type"))
          .or_else(|| entry.get("mime"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(|s| s.to_string());
        let mut part =
          serde_json::json!({"type": "media_inline_content", "name": name, "content": content});
        if let Some(m) = mime {
          part["mime_type"] = Value::String(m);
        }
        return Some(part);
      }
      // Stack v0.5.18: log the entry's keys so the next diagnosis can
      // tell the shapes apart (was it {path,variants}? {name,content}?
      // a resources map?).
      let keys: Vec<&str> = entry
        .as_object()
        .map(|o| o.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
      crate::diag_log::diag_log(&format!(
        "[muse-media] media entry without URL or id, skipped (cannot be read into the group) keys={keys:?}",
      ));
      None
    }
    _ => None,
  }
}

/// Stack v0.5.25 (F3): the dedup identities of one attachment —
/// (daemon rel-path key, file-name key), either of which may be
/// absent. A Muse media URL (sandbox://, /fs/raw/, /media/raw/)
/// contributes BOTH: the rel path (folder + file — two different
/// files that merely share a name do NOT collide on it) and the
/// name. A data: URL (already downloaded from a Muse media URL)
/// contributes only the name — the rel path is gone, but the name
/// survives on both sides, so a twin whose download failed (raw URL
/// kept) and a twin whose download succeeded (data: URL) still meet
/// on the name. Anything else (a plain web link, a Gofile URL)
/// contributes nothing: only an exact URL matches it.
/// NOTE (v0.5.31 E1): the name key is now only a fallback — see
/// muse_attachment_is_duplicate. Two DIFFERENT files that share kind
/// + file name NO LONGER merge when their rel keys differ (Allen's
/// 4 different images all named "gambar", 0.5.30). The old accepted
/// risk (F3 0.5.25) is closed for that case; the name key still
/// merges twins where at least one side has no rel key. Pure, so the
/// harness can test it.
/// Stack v0.5.32 (F1): origin-aware media keys. A downloaded
/// attachment's `url` is a data: URL — its rel path is gone from
/// `url`, but the remote URL survives in `origin_url` (patch B /
/// M1). Derive the rel key from the origin through the SAME daemon
/// branch, so the E1 guard finally fires for downloaded media:
/// different origin rel paths are different files even when the
/// display name matches (Allen's 4 "gambar"). A plain http(s)
/// origin with no daemon marker yields no rel key, exactly as
/// before — only daemon refs carry file identity.
fn muse_attachment_media_keys_with_origin(
  kind: &str,
  url: &str,
  name: Option<&str>,
  origin_url: Option<&str>,
) -> (Option<String>, Option<String>) {
  let name_key = name
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|n| format!("{kind}:name:{n}"));
  if url.contains("sandbox://")
    || url.contains("/fs/raw/")
    || url.contains("/media/raw/")
    || url.starts_with("workspace/")
    || url.starts_with("/home/hatch/")
  {
    let rel_key = normalize_muse_daemon_rel_path(url).map(|rel| format!("{kind}:{rel}"));
    (rel_key, name_key)
  } else if url.starts_with("data:") {
    let rel_key = origin_url.and_then(|o| {
      if o.contains("sandbox://")
        || o.contains("/fs/raw/")
        || o.contains("/media/raw/")
        || o.starts_with("workspace/")
        || o.starts_with("/home/hatch/")
      {
        normalize_muse_daemon_rel_path(o).map(|rel| format!("{kind}:{rel}"))
      } else {
        None
      }
    });
    (rel_key, name_key)
  } else {
    (None, None)
  }
}

fn muse_attachment_media_keys(
  kind: &str,
  url: &str,
  name: Option<&str>,
) -> (Option<String>, Option<String>) {
  muse_attachment_media_keys_with_origin(kind, url, name, None)
}

/// Stack v0.5.25 (F3): is this attachment already in `out` — by
/// exact URL, or by file identity (daemon rel path / file name +
/// kind)? The same file arriving as two parts with two URL spellings
/// must attach once, even when one spelling downloaded (data: URL)
/// and the other did not (raw URL kept). Plain web links carry no
/// identity, so only an exact URL matches them. Pure, so the
/// harness can test it.
///
/// Stack v0.5.32 (F1): `origin_url` is the candidate's origin
/// (where the bytes came from when `url` is a data: URL). The rel
/// key is derived from (url OR origin_url) on BOTH sides — each
/// existing entry's own `origin_url` is read too — so downloaded
/// twins with different origin rel paths are no longer merged by
/// display name alone.
fn muse_attachment_is_duplicate(
  out: &[GroupMediaAttachment],
  kind: &str,
  url: &str,
  name: Option<&str>,
  origin_url: Option<&str>,
) -> bool {
  // Stack v0.5.30 (D1): inside the fn so the harness extraction
  // carries it (the file-top import does not travel with it).
  use sha2::{Digest, Sha256};
  if out.iter().any(|e| e.url == url) {
    return true;
  }
  // Stack v0.5.30 (D1): content-hash identity. The same bytes under
  // a different MIME spelling arrive as different data: URLs, and
  // the same bytes under a different name get a different cache_file
  // (media_cache_file_name appends the name), so neither the exact
  // URL check above nor the name key below catches them. The hash is
  // the SHA-256 first-16-hex of media_cache_file_name: the cache_file
  // first segment, or the hash of a data: URL decoded payload. Empty
  // payloads hash nothing: two different empty files must not merge.
  // Re-encoded bytes hash differently and are NOT caught; see the
  // v0.5.30 build report. Runs before the rel/name early return, so
  // a nameless data: URL still dedups by content.
  let content_hash = |u: &str, cache_file: Option<&str>| -> Option<String> {
    if let Some(cf) = cache_file {
      let prefix = cf.split('-').next().unwrap_or("");
      if prefix.len() == 16 && prefix.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(prefix.to_string());
      }
      return None;
    }
    let payload = u.strip_prefix("data:")?.split(',').nth(1)?;
    if payload.is_empty() {
      return None;
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
      .decode(payload)
      .ok()?;
    if bytes.is_empty() {
      return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Some(format!("{:x}", hasher.finalize())[..16].to_string())
  };
  let data_payload_len = |u: &str| -> Option<usize> {
    u.strip_prefix("data:")?.split(',').nth(1).map(|p| p.len())
  };
  if let Some(candidate_hash) = content_hash(url, None) {
    let candidate_len = data_payload_len(url);
    for e in out {
      if e.kind != kind {
        continue;
      }
      // Two data: URLs with different payload lengths cannot hold
      // the same bytes; skip the decode and hash for those pairs.
      if let (Some(cl), Some(el)) = (candidate_len, data_payload_len(&e.url)) {
        if cl != el {
          continue;
        }
      }
      if content_hash(&e.url, e.cache_file.as_deref()).as_deref() == Some(candidate_hash.as_str())
      {
        return true;
      }
    }
  }
  let (rel_key, name_key) =
    muse_attachment_media_keys_with_origin(kind, url, name, origin_url);
  if rel_key.is_none() && name_key.is_none() {
    return false;
  }
  out.iter().any(|e| {
    let (erel, ename) = muse_attachment_media_keys_with_origin(
      &e.kind,
      &e.url,
      e.name.as_deref(),
      e.origin_url.as_deref(),
    );
    if rel_key.is_some() && erel == rel_key {
      return true;
    }
    // Stack v0.5.31 (E1): two parts with DIFFERENT rel keys are
    // different files — never merge them on the display name alone
    // (Allen's 4 different images all named "gambar", 0.5.30:
    // same image:name:gambar key, different rel/UUID/size). The
    // name arm only disambiguates when at least one side has no
    // rel key — a data: URL whose rel path is gone (the F3 twin:
    // one spelling downloaded, the other kept as raw URL).
    if rel_key.is_some() && erel.is_some() {
      return false;
    }
    name_key.is_some() && ename == name_key
  })
}

/// Stack v0.5.25 (F3): the canonical dedup key of ONE media part —
/// the same file arriving as two parts with two URL spellings
/// (the hybrid sandbox:// form vs the metaaivm /media/raw form)
/// must key identically everywhere `muse_media_part_key` is used
/// (merge, bubbles, payload-data collection). Prefers the daemon
/// rel path (folder + file); falls back to the file name (part
/// name, else the URL tail — the proven twin parts carry no name,
/// only the URL). Returns None when no file identity can be derived
/// (a plain web link, an id-only marker) — then the caller falls
/// back to the URL / id key as before. Pure, so the harness can
/// test it.
fn muse_media_canonical_key(p: &Value) -> Option<String> {
  let ptype = p.get("type").and_then(|v| v.as_str()).unwrap_or("");
  if ptype == "media_inline_content" || ptype == "media_unresolved" {
    return None;
  }
  let url = muse_part_media_url(p).or_else(|| muse_daemon_path_from_part(p))?;
  // A data: part URL is content-addressed — the exact URL already
  // is its perfect key, and a name key here would wrongly merge two
  // different pasted base64 images that share a title. (The name
  // key for data: URLs lives only in the attachment guard, where a
  // data: URL is always a download result of a Muse media URL.)
  if url.starts_with("data:") {
    return None;
  }
  let kind = muse_part_kind(p, &url);
  let (rel_key, name_key) =
    muse_attachment_media_keys(kind, &url, muse_part_name(p).as_deref());
  if let Some(k) = rel_key {
    return Some(format!("file:{k}"));
  }
  if let Some(k) = name_key {
    return Some(format!("file:{k}"));
  }
  // No part name and no rel path (a daemonish URL that would not
  // normalize): the URL tail is the last name source. Plain web
  // links never reach this — their tails are not file identities.
  if url.contains("sandbox://")
    || url.contains("/fs/raw/")
    || url.contains("/media/raw/")
    || url.starts_with("workspace/")
    || url.starts_with("/home/hatch/")
  {
    let tail = url
      .split(['?', '#'])
      .next()
      .unwrap_or("")
      .rsplit('/')
      .next()
      .unwrap_or("");
    let tail = muse_percent_decode(tail);
    let tail = tail.trim();
    if !tail.is_empty() {
      return Some(format!("file:{kind}:name:{tail}"));
    }
  }
  None
}

/// Stack v0.5.17 (d): dedup key for a media part — the (resolved) URL
/// when it has one, the unresolved id for markers, else the raw JSON.
fn muse_media_part_key(p: &Value) -> String {
  // Stack v0.5.18: inline-content parts carry a full file body — never
  // stringify it as a dedup key; name + length is enough.
  if p.get("type").and_then(|v| v.as_str()) == Some("media_inline_content") {
    let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("?");
    let len = p
      .get("content")
      .and_then(|v| v.as_str())
      .map(|s| s.len())
      .unwrap_or(0);
    return format!("inline:{name}:{len}");
  }
  // Stack v0.5.25 (F3): same file, two URL spellings — key by
  // canonical file identity first, so the twins dedup everywhere
  // this key is used (merge, bubbles, payload-data collection).
  // Falls through to the URL / id key when no file identity can be
  // derived (a plain web link, an id-only marker).
  if let Some(ck) = muse_media_canonical_key(p) {
    return ck;
  }
  if let Some(u) = muse_part_media_url(p) {
    return format!("url:{}", muse_resolve_media_url(&u));
  }
  if let Some(id) = p.get("id").and_then(|v| v.as_str()) {
    return format!("id:{id}");
  }
  p.to_string()
}

/// Stack v0.5.17 (d): merge payload-data media parts into a base parts
/// array, deduplicated by URL/id.
fn muse_merge_media_parts(mut base: Vec<Value>, extra: Vec<Value>) -> Vec<Value> {
  for p in extra {
    let key = muse_media_part_key(&p);
    if !base.iter().any(|b| muse_media_part_key(b) == key) {
      base.push(p);
    }
  }
  base
}

/// Stack v0.5.17 (d): collect normalized media parts from ONE history
/// message — `payload.data.images/videos/files/attachments` and
/// `payload.resources`, plus the same keys at the top level (the phone
/// log proves top-level `resources` exists on chat_events entries).
/// Previously NOTHING here was read: the parser dropped
/// `payload.data.images/videos` entirely, so a side-chat reply carrying
/// an image/video/file reached the group as text only.
fn extract_muse_payload_data_media(msg: &Value) -> Vec<Value> {
  fn push_entries(out: &mut Vec<Value>, v: &Value, default_kind: &str) {
    match v {
      Value::Array(items) => {
        for it in items {
          if let Some(part) = muse_normalize_payload_media_entry(it, default_kind) {
            let key = muse_media_part_key(&part);
            if !out.iter().any(|b| muse_media_part_key(b) == key) {
              out.push(part);
            }
          }
        }
      }
      Value::Object(obj) => {
        // Stack v0.5.18 (H1d): an object with none of the media-entry
        // keys is a MAP of entries ({name/id -> entry}) — recurse into
        // its values instead of normalizing the map as one entry.
        const ENTRY_KEYS: [&str; 27] = [
          "url", "image_url", "href", "download_url", "content_url", "src", "link", "file_url",
          "fileUrl", "downloadUrl", "uri", "location", "id", "file_id", "resource_id", "name",
          "filename", "title", "label", "content", "text", "body", "mime_type", "content_type",
          "mime", "variants", "path",
        ];
        if !ENTRY_KEYS.iter().any(|k| obj.contains_key(*k)) {
          for sub in obj.values() {
            push_entries(out, sub, default_kind);
          }
          return;
        }
        if let Some(part) = muse_normalize_payload_media_entry(v, default_kind) {
          let key = muse_media_part_key(&part);
          if !out.iter().any(|b| muse_media_part_key(b) == key) {
            out.push(part);
          }
        }
      }
      Value::String(_) => {
        if let Some(part) = muse_normalize_payload_media_entry(v, default_kind) {
          let key = muse_media_part_key(&part);
          if !out.iter().any(|b| muse_media_part_key(b) == key) {
            out.push(part);
          }
        }
      }
      _ => {}
    }
  }

  let mut out: Vec<Value> = Vec::new();
  for container in [msg.get("payload"), Some(msg)] {
    let Some(container) = container else {
      continue;
    };
    if let Some(data) = container.get("data") {
      match data {
        Value::Object(_) => {
          for (key, default_kind) in [
            ("images", "image"),
            ("videos", "video"),
            ("files", "file"),
            ("attachments", "file"),
            // Stack v0.5.26 (A5): the singular key — the proven phone
            // shape is payload.data.file (data_keys included
            // "fallback_text" and "file", resources empty). The kind
            // still comes from the entry itself (MIME / extension
            // via the normalizer), so a video carried as data.file
            // becomes kind "video", not "file"; "file" here is only
            // the fallback when the entry carries no signal at all.
            ("file", "file"),
            // Stack v0.5.18: other `data` keys seen in the wild (H1c).
            ("documents", "file"),
            ("media", "file"),
            ("links", "file"),
            ("uploads", "file"),
          ] {
            if let Some(v) = data.get(key) {
              push_entries(&mut out, v, default_kind);
            }
          }
        }
        Value::Array(_) | Value::String(_) => push_entries(&mut out, data, "file"),
        _ => {}
      }
    }
    if let Some(resources) = container.get("resources") {
      push_entries(&mut out, resources, "file");
    }
    // Stack v0.5.23 (F3): the message/event ITSELF is a presentation
    // card — `payload.kind == "external_link"` with the URL in
    // `payload.data.url` (nikships PROTOCOL.md `delta.presentation`).
    // Such a card has no `resources[]` at all, so the loop above finds
    // nothing; read the container's own preview URL instead.
    let container_kind = container
      .get("kind")
      .or_else(|| container.get("type"))
      .and_then(|v| v.as_str())
      .unwrap_or("");
    if muse_is_preview_kind(container_kind) {
      if let Some((url, title)) = muse_preview_url_from_entry(container) {
        let mut part =
          serde_json::json!({"type": "link", "url": url, "preview": true});
        if let Some(name) = title {
          part["name"] = Value::String(name);
        }
        let key = muse_media_part_key(&part);
        if !out.iter().any(|b| muse_media_part_key(b) == key) {
          out.push(part);
        }
      } else {
        let keys: Vec<&str> = container
          .as_object()
          .map(|o| o.keys().map(|k| k.as_str()).collect())
          .unwrap_or_default();
        crate::diag_log::diag_log(&format!(
          "[muse-media] preview container without extractable URL, skipped keys={keys:?} kind={container_kind}",
        ));
      }
    }
    // A `presentation` object nested under the container (same card,
    // different nesting) — same treatment.
    if let Some(pres) = container.get("presentation") {
      if let Some((url, title)) = muse_preview_url_from_entry(pres) {
        let mut part =
          serde_json::json!({"type": "link", "url": url, "preview": true});
        if let Some(name) = title {
          part["name"] = Value::String(name);
        }
        let key = muse_media_part_key(&part);
        if !out.iter().any(|b| muse_media_part_key(b) == key) {
          out.push(part);
        }
      }
    }
  }
  out
}

/// Stack v0.5.22 (F4): the raw content/parts arrays of a history
/// message, wherever they live (payload.content, top-level content,
/// top-level parts, message.content). Used when the message has NO
/// text — a file-only / link-only / preview-card message — so its
/// file/link/media parts are not dropped. Deduped by part key.
fn muse_history_content_parts(msg: &Value) -> Vec<Value> {
  let mut out: Vec<Value> = Vec::new();
  let push_arr = |out: &mut Vec<Value>, v: &Value| {
    let arr = v
      .as_array()
      .cloned()
      .or_else(|| v.get("parts").and_then(|p| p.as_array()).cloned());
    if let Some(items) = arr {
      for it in items {
        let key = muse_media_part_key(&it);
        if !out.iter().any(|b| muse_media_part_key(b) == key) {
          out.push(it);
        }
      }
    }
  };
  if let Some(p) = msg.get("payload").and_then(|v| v.as_object()) {
    if let Some(c) = p.get("content") {
      push_arr(&mut out, c);
    }
  }
  if let Some(c) = msg.get("content") {
    push_arr(&mut out, c);
  }
  if let Some(parts) = msg.get("parts") {
    push_arr(&mut out, parts);
  }
  if let Some(m) = msg.get("message") {
    if let Some(c) = m.get("content") {
      push_arr(&mut out, c);
    }
    if let Some(parts) = m.get("parts") {
      push_arr(&mut out, parts);
    }
  }
  out
}

fn muse_history_message_text_full(msg: &Value) -> (String, Vec<Value>, String) {
  // Stack v0.5.17 (d): media riding in payload.data / resources is
  // captured here so EVERY text arm carries it. The old code returned
  // `parts = Vec::new()` on the payload.display_text arm — the normal
  // path — so images/videos/files never reached the poller. No new
  // struct field: `parts` is already the media carrier both poll sites
  // read, so carrying the normalized media here keeps one path.
  let payload_media = extract_muse_payload_data_media(msg);
  // Stack v0.5.22 (F4): the content/parts arrays, for the text-less
  // fallback below (a file-only / link-only / preview-card message
  // has no text, but its parts must still reach `m.parts`).
  let content_parts_all = muse_history_content_parts(msg);
  // (b) payload object — the real chat_events text location.
  if let Some(p) = msg.get("payload").and_then(|v| v.as_object()) {
    if let Some(t) = p.get("display_text").and_then(|v| v.as_str()) {
      if !t.is_empty() {
        // Stack v0.5.18 (H1b): display_text is non-empty AND content[]
        // carries media parts — the old code returned payload_media
        // only and dropped the content parts. Merge both.
        let content_parts = p
          .get("content")
          .and_then(|c| {
            c.as_array()
              .cloned()
              .or_else(|| c.get("parts").and_then(|pp| pp.as_array()).cloned())
          })
          .unwrap_or_default();
        return (
          t.to_string(),
          muse_merge_media_parts(content_parts, payload_media),
          "payload.display_text".to_string(),
        );
      }
    }
    if let Some(c) = p.get("content") {
      let t = muse_value_text(c, 0);
      let parts = c
        .as_array()
        .cloned()
        .or_else(|| c.get("parts").and_then(|pp| pp.as_array()).cloned())
        .unwrap_or_default();
      if !t.is_empty() {
        return (
          t,
          muse_merge_media_parts(parts, payload_media),
          "payload.content".to_string(),
        );
      }
      // Stack v0.5.22 (F4): text-less message — the content array
      // carries file/link/media parts but no text. Return the parts
      // with empty text so the message is still a reply candidate
      // (strict-reply accepts empty text + non-empty parts) and the
      // media/link extractor can turn the part into a file card.
      if !parts.is_empty() {
        return (
          String::new(),
          muse_merge_media_parts(parts, payload_media),
          "payload.content".to_string(),
        );
      }
    }
  }
  // (a) top-level display_text.
  if let Some(t) = msg.get("display_text").and_then(|v| v.as_str()) {
    if !t.is_empty() {
      // Stack v0.5.18 (H1b): same as the payload arm — merge any
      // top-level content[] parts instead of dropping them.
      let content_parts = msg
        .get("content")
        .and_then(|c| {
          c.as_array()
            .cloned()
            .or_else(|| c.get("parts").and_then(|pp| pp.as_array()).cloned())
        })
        .unwrap_or_default();
      return (
        t.to_string(),
        muse_merge_media_parts(content_parts, payload_media),
        "display_text".to_string(),
      );
    }
  }
  // (c) `message` as an OBJECT (the v0.5.14 code only read it as a
  // string, so {"message": {"content": [...]}} read as "").
  if let Some(m) = msg.get("message") {
    if m.is_object() {
      let t = muse_value_text(m, 0);
      if !t.is_empty() {
        // Stack v0.5.22 (F4): same as the display_text arms — a
        // message with text AND content parts keeps the parts.
        return (
          t,
          muse_merge_media_parts(content_parts_all.clone(), payload_media),
          "message".to_string(),
        );
      }
    }
  }
  // (d) the old arms, unchanged.
  let (t, parts) = muse_history_message_text_legacy(msg);
  if !t.is_empty() {
    let src = if msg.get("text").is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
      "text"
    } else if msg.get("content").is_some() {
      "content"
    } else if msg.get("message").is_some() {
      "message"
    } else if msg.get("parts").is_some() {
      "parts"
    } else if msg.get("fragments").is_some() {
      "fragments"
    } else {
      "response"
    };
    return (t, muse_merge_media_parts(parts, payload_media), src.to_string());
  }
  // (e) Last-resort leaf scan — first non-empty string leaf outside
  // metadata keys. The source key is recorded so the real field is
  // visible in the log instead of guessed.
  if let Some((t, key)) = muse_leaf_text(msg, 0) {
    // Stack v0.5.22 (F4): the leaf text (e.g. a filename) must not
    // drop the content parts — a file part rides along with it.
    return (
      t,
      muse_merge_media_parts(content_parts_all.clone(), payload_media),
      format!("LEAF:{key}"),
    );
  }
  // Stack v0.5.22 (F4): text-less message — no text arm fired, but
  // the content/parts array carries file/link/media. Return the parts
  // with empty text instead of dropping them.
  if !content_parts_all.is_empty() {
    return (
      String::new(),
      muse_merge_media_parts(content_parts_all, payload_media),
      "content-parts".to_string(),
    );
  }
  (String::new(), payload_media, "none".to_string())
}

/// Stack v0.5.15 (§12.4/§4-fallback): first non-empty string leaf in
/// `v` outside metadata keys. Returns (text, top-level key it came
/// from). URL-like values and id/role/seq/status keys never count as
/// text — a "message.assistant" event_name must not become the reply.
fn muse_leaf_text(v: &Value, depth: usize) -> Option<(String, String)> {
  const META: &[&str] = &[
    "id", "message_id", "messageId", "_id", "role", "sender", "author", "from", "speaker", "type",
    "seq", "sequence", "index", "timestamp", "created_at", "occurred_at_ms",
    "display_text_updated_at_ms", "session_id", "is_thread", "status", "is_complete",
    "finished", "event_name", "reply_to_message_id", "reply_to", "replyToMessageId",
  ];
  if depth > 4 {
    return None;
  }
  match v {
    Value::String(s) => {
      let t = s.trim();
      if t.is_empty()
        || t.starts_with("http")
        || t.contains("muse.ai/thread/")
        || t.starts_with("sandbox://")
      {
        None
      } else {
        Some((t.to_string(), String::new()))
      }
    }
    Value::Array(items) => {
      for it in items {
        if let Some(r) = muse_leaf_text(it, depth + 1) {
          return Some(r);
        }
      }
      None
    }
    Value::Object(map) => {
      for (k, val) in map {
        if META.contains(&k.as_str()) {
          continue;
        }
        if let Some((t, _)) = muse_leaf_text(val, depth + 1) {
          return Some((t, k.clone()));
        }
      }
      None
    }
    _ => None,
  }
}

/// The pre-v0.5.15 extractor, kept verbatim as the fallback arm of
/// muse_history_message_text_full.
fn muse_history_message_text_legacy(msg: &Value) -> (String, Vec<Value>) {
  if let Some(t) = msg.get("text").and_then(|v| v.as_str()) {
    if !t.is_empty() {
      return (t.to_string(), Vec::new());
    }
  }
  if let Some(c) = msg.get("content") {
    let t = muse_value_text(c, 0);
    if !t.is_empty() {
      // Keep the parts array for media extraction when the content IS
      // one (or carries one); content-objects carry no parts.
      let parts = c
        .as_array()
        .cloned()
        .or_else(|| c.get("parts").and_then(|p| p.as_array()).cloned())
        .unwrap_or_default();
      return (t, parts);
    }
  }
  if let Some(m) = msg.get("message").and_then(|v| v.as_str()) {
    if !m.is_empty() {
      return (m.to_string(), Vec::new());
    }
  }
  if let Some(parts) = msg.get("parts").and_then(|v| v.as_array()) {
    let t = muse_parts_text(parts);
    if !t.is_empty() {
      return (t, parts.clone());
    }
  }
  if let Some(fragments) = msg.get("fragments") {
    let t = muse_value_text(fragments, 0);
    if !t.is_empty() {
      return (t, Vec::new());
    }
  }
  if let Some(r) = msg.get("response") {
    let t = muse_value_text(r, 0);
    if !t.is_empty() {
      return (t, Vec::new());
    }
  }
  (String::new(), Vec::new())
}

fn muse_history_message_text(msg: &Value) -> (String, Vec<Value>) {
  let (t, parts, _) = muse_history_message_text_full(msg);
  (t, parts)
}

fn muse_history_message_id(msg: &Value) -> Option<String> {
  for k in ["id", "message_id", "messageId", "_id"] {
    if let Some(s) = msg
      .get(k)
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      return Some(s.to_string());
    }
  }
  // Stack v0.5.15 (§12.4): muse-cli events also carry the id in the
  // payload (p.get("message_id") or e.get("message_id")).
  if let Some(p) = msg.get("payload").and_then(|v| v.as_object()) {
    for k in ["message_id", "id", "messageId", "_id"] {
      if let Some(s) = p
        .get(k)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
      {
        return Some(s.to_string());
      }
    }
  }
  None
}

/// Stack v0.5.15 (§12.4): the event name ("message.assistant" /
/// "message.user") and the reply-to discriminator (event or payload
/// level). A reply_to that equals the message's own id is a proactive
/// push, not a reply (muse-cli reply_relation).
fn muse_history_message_event_name(msg: &Value) -> String {
  msg
    .get("event_name")
    .or_else(|| msg.get("event"))
    .and_then(|v| v.as_str())
    .map(|s| s.trim().to_string())
    .unwrap_or_default()
}

fn muse_history_message_reply_to(msg: &Value) -> Option<String> {
  for k in ["reply_to_message_id", "reply_to", "replyToMessageId"] {
    if let Some(s) = msg
      .get(k)
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      return Some(s.to_string());
    }
  }
  if let Some(p) = msg.get("payload").and_then(|v| v.as_object()) {
    for k in ["reply_to_message_id", "reply_to", "replyToMessageId"] {
      if let Some(s) = p
        .get(k)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
      {
        return Some(s.to_string());
      }
    }
  }
  None
}

fn muse_history_message_done(msg: &Value) -> bool {
  // Stack v0.5.15 (§12.4): the completion status lives in
  // `payload.status` on muse-cli events ("completed"); a reply still
  // being written has no status yet.
  for src in [
    msg.get("status"),
    msg.get("payload").and_then(|p| p.get("status")),
  ] {
    let status = src
      .and_then(|v| v.as_str())
      .unwrap_or("")
      .to_ascii_lowercase();
    if matches!(status.as_str(), "done" | "complete" | "completed" | "finished") {
      return true;
    }
  }
  msg.get("is_complete")
    .and_then(|v| v.as_bool())
    .unwrap_or(false)
    || msg
      .get("finished")
      .and_then(|v| v.as_bool())
      .unwrap_or(false)
}

/// Stack v0.5.25 (F5): does this text look like a bare file name
/// (the proven phone shape: a presentation event whose display_text
/// is just "test.md")? Single token, no whitespace, one dot with a
/// short alphanumeric extension, total length capped. Plain reply
/// text never matches — spaces fail it — so this can never open the
/// reply gate for ordinary text. Pure, so the harness can test it.
fn muse_text_looks_like_filename(text: &str) -> bool {
  let t = text.trim();
  if t.is_empty() || t.len() > 100 || t.contains(char::is_whitespace) {
    return false;
  }
  let Some((stem, ext)) = t.rsplit_once('.') else {
    return false;
  };
  if stem.is_empty() || stem.starts_with('.') || ext.is_empty() || ext.len() > 10 {
    return false;
  }
  if !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
    return false;
  }
  !t.contains('/') && !t.contains('\\')
}

/// Stack v0.5.25 (F5): shape log for a file-looking presentation
/// event that yielded NO parts — the proven phone case (a file the
/// member made arrives as delta.presentation, done=0, parts=0, with
/// display_text that looks like a bare file name, e.g. "test.md").
/// The reference is NOT in "parts", so this line records where it
/// COULD be instead: the payload keys, the payload.data shape and
/// keys, and the resources shape. It fabricates nothing — the next
/// phone test proves the real field from this line, and only then
/// does the normalizer learn to read it. Silent for every other
/// message (plain-text presentations, thinking/status events, and
/// messages that already yielded parts never log here). Note: the
/// parse re-runs on every poll fetch, so this line repeats while
/// the event stays in the window — same as the existing keys log in
/// the normalizer; the condition is narrow enough to stay useful.
fn muse_log_presentation_file_shape(m: &MuseHistoryMessage) {
  if m.event_name != "delta.presentation" || !m.parts.is_empty() {
    return;
  }
  // Stack v0.5.26 (B5): the logger also fires when the text mentions
  // media ("video test" never looked like a file name, so the old
  // predicate stayed silent for it) or when payload.data is
  // non-empty — either can carry a file reference the extractor
  // missed. The trigger is logged so the next phone test can tell
  // which arm fired.
  let data_nonempty = m.payload.get("data").is_some_and(|d| {
    d.as_object().is_some_and(|o| !o.is_empty()) || d.as_array().is_some_and(|a| !a.is_empty())
  });
  let trigger = if muse_text_looks_like_filename(&m.text) {
    "filename"
  } else if muse_text_mentions_media(&m.text) {
    "media-mention"
  } else if data_nonempty {
    "data"
  } else {
    return;
  };
  // Stack v0.5.25 (F5): read the preserved raw fields on the message
  // itself (cloned from the event at parse time) instead of re-reading
  // the raw JSON — that keeps `payload`/`resources` live, not dead.
  let payload = (!m.payload.is_null()).then_some(&m.payload);
  let payload_keys: Vec<&str> = payload
    .and_then(|v| v.as_object())
    .map(|o| o.keys().map(|k| k.as_str()).collect())
    .unwrap_or_default();
  let data = payload.and_then(|p| p.get("data"));
  let data_keys: Vec<&str> = data
    .and_then(|v| v.as_object())
    .map(|o| o.keys().map(|k| k.as_str()).collect())
    .unwrap_or_default();
  let data_shape = if data.is_none() {
    "absent"
  } else if data.is_some_and(|v| v.is_array()) {
    "array"
  } else if data.is_some_and(|v| v.is_object()) {
    "object"
  } else {
    "other"
  };
  let resources = (!m.resources.is_null())
    .then_some(&m.resources)
    .or_else(|| payload.and_then(|p| p.get("resources")));
  let resources_shape: String = match resources {
    None => "absent".to_string(),
    Some(v) if v.is_array() => {
      let arr = v.as_array().unwrap();
      let first_keys: Vec<&str> = arr
        .first()
        .and_then(|e| e.as_object())
        .map(|o| o.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
      format!("array len={} first_keys={:?}", arr.len(), first_keys)
    }
    Some(v) if v.is_object() => {
      let keys: Vec<&str> = v
        .as_object()
        .map(|o| o.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
      format!("object keys={:?}", keys)
    }
    Some(_) => "other".to_string(),
  };
  let text_shown: String = m.text.chars().take(100).collect();
  crate::diag_log::diag_log(&format!(
    "[muse-media] presentation file event without parts: text={:?} payload_keys={:?} data={} data_keys={:?} resources={} trigger={trigger}",
    text_shown, payload_keys, data_shape, data_keys, resources_shape
  ));
}

/// Parse a chat.history payload into messages, returning the messages
/// plus the key path of the array that was actually used
/// ("messages" / "data.messages" / "root-array" / "generic-scan:<path>"
/// / "none"). Stack v0.5.14 (P0-2/P0-5): a known envelope whose array
/// scores 0 (no role/text keys at all — not a message list) is skipped
/// so the generic scan can find the real list instead of returning an
/// empty parse.
fn muse_parse_history(val: &Value) -> (Vec<MuseHistoryMessage>, String) {
  let parse_msgs = |arr: &Vec<Value>| {
    arr.iter()
      .enumerate()
      .map(|(idx, m)| {
        let (text, parts, text_src) = muse_history_message_text_full(m);
        let (seq, seq_real) = match m
          .get("seq")
          .or_else(|| m.get("sequence"))
          .or_else(|| m.get("index"))
          .and_then(|v| v.as_i64())
        {
          Some(s) => (s, true),
          None => (idx as i64, false),
        };
        let role = muse_normalized_role(m);
        let msg = MuseHistoryMessage {
          seq,
          seq_real,
          role: role.clone(),
          text,
          parts: parts.clone(),
          done: muse_history_message_done(m),
          id: muse_history_message_id(m),
          is_user: matches!(role.as_str(), "user" | "human"),
          event_name: muse_history_message_event_name(m),
          reply_to: muse_history_message_reply_to(m),
          text_src,
          has_preview_url: parts.iter().any(muse_is_preview_part),
          payload: m.get("payload").cloned().unwrap_or(Value::Null),
          resources: m.get("resources").cloned().unwrap_or(Value::Null),
        };
        // Stack v0.5.25 (F5): log the shape of a file-looking
        // presentation event that yielded no parts — the phone log
        // must prove where the file reference lives.
        muse_log_presentation_file_shape(&msg);
        msg
      })
      .collect::<Vec<_>>()
  };
  let mut cands: Vec<(String, &Vec<Value>)> = Vec::new();
  if let Some(a) = val.as_array() {
    cands.push(("root-array".to_string(), a));
  }
  if let Some(a) = val.get("messages").and_then(|v| v.as_array()) {
    cands.push(("messages".to_string(), a));
  }
  if let Some(a) = val
    .get("data")
    .and_then(|d| d.get("messages"))
    .and_then(|v| v.as_array())
  {
    cands.push(("data.messages".to_string(), a));
  }
  if let Some(a) = val.get("items").and_then(|v| v.as_array()) {
    cands.push(("items".to_string(), a));
  }
  if let Some(a) = val.get("history").and_then(|v| v.as_array()) {
    cands.push(("history".to_string(), a));
  }
  if let Some(a) = val
    .get("data")
    .and_then(|d| d.get("history"))
    .and_then(|v| v.as_array())
  {
    cands.push(("data.history".to_string(), a));
  }
  if let Some(a) = val.get("turns").and_then(|v| v.as_array()) {
    cands.push(("turns".to_string(), a));
  }
  // Stack v0.5.15 (§12.4): the real history shape is an explicit
  // candidate BEFORE the generic scan — `result.chat_events`
  // (muse-cli: d.get("chat_events") on the chat.history result).
  if let Some(a) = val
    .get("result")
    .and_then(|r| r.get("chat_events"))
    .and_then(|v| v.as_array())
  {
    cands.push(("result.chat_events".to_string(), a));
  }
  if let Some(a) = val.get("chat_events").and_then(|v| v.as_array()) {
    cands.push(("chat_events".to_string(), a));
  }
  for (path, arr) in cands {
    if muse_message_array_score(arr) > 0 {
      return (parse_msgs(arr), path);
    }
  }
  // Stack v0.5.13 (P0-3): last resort — scan for a message-like array
  // up to two levels deep (`{ "data": { "chat": { "messages":
  // [...] } } }`). A new envelope must not make the parser return 0
  // messages silently.
  if let Some((arr, path)) = muse_scan_message_array(val) {
    return (parse_msgs(arr), format!("generic-scan:{path}"));
  }
  (Vec::new(), "none".to_string())
}

/// Baseline snapshot of a side chat's history, taken just before a turn
/// is sent, so the poller can tell the new reply apart from old messages.
/// Stack v0.5.12 (P0-1): the old `is_new` (position/`seq`-based) is gone —
/// it mis-attributed old assistant messages as the reply when history came
/// back newest-first or windowed without a numeric seq. The new detection
/// (muse_detect_reply) excludes baseline messages by id, and uses baseline
/// texts only as a secondary filter in the history-lag fallback.
pub struct MuseHistoryBaseline {
  ids: HashSet<String>,
  texts: HashSet<String>,
  /// Stack v0.5.15 (§12.4): highest real seq in the baseline snapshot
  /// (0 = no real seqs). muse-cli's is_reply rule is `seq > baseline`;
  /// without it an old assistant event could be mistaken for the reply.
  max_seq: i64,
  /// Stack v0.5.92 (audit a): tool/browser activity carried across
  /// an approval-resume baseline. The normal resume baseline is the
  /// full pre-decide history, so an active browser presentation sat
  /// at/below max_seq and the resumed poller never saw it — the
  /// turn hold died and the next interim ack closed the turn. Only
  /// the resume path sets this (fresh-turn baselines must not hold
  /// on a previous turn's browser); the Blocked baseline itself is
  /// untouched.
  tool_activity: Option<MuseToolActivity>,
}

impl MuseHistoryBaseline {
  pub fn from_messages(msgs: &[MuseHistoryMessage]) -> Self {
    MuseHistoryBaseline {
      ids: msgs.iter().filter_map(|m| m.id.clone()).collect(),
      texts: msgs
        .iter()
        .filter(|m| muse_is_assistant_role(&m.role))
        .map(|m| m.text.clone())
        .collect(),
      max_seq: msgs
        .iter()
        .filter(|m| m.seq_real)
        .map(|m| m.seq)
        .max()
        .unwrap_or(0),
      tool_activity: None,
    }
  }

  /// Baseline from already-known reply texts (no Muse message ids) —
  /// used by the mobile re-poll, where the turn's own baseline was not
  /// stored. The prompt-anchored search is what keeps old replies out;
  /// these texts only guard the history-lag fallback.
  /// Stack v0.5.26 (B4): Sync moved to `from_seq_and_texts`, so this
  /// has no live caller left — kept as a constructor for tests and
  /// future callers.
  #[allow(dead_code)]
  pub fn from_texts(texts: impl IntoIterator<Item = String>) -> Self {
    MuseHistoryBaseline {
      ids: HashSet::new(),
      texts: texts.into_iter().collect(),
      max_seq: 0,
      tool_activity: None,
    }
  }

  /// Stack v0.5.20 (F1): a baseline that only knows the last turn's
  /// max seq (no ids/texts) — the late-media sweep's window. The sweep
  /// dedups against the group's already-attached media, so a text-less
  /// window cannot re-attach old files.
  pub fn from_max_seq(max_seq: i64) -> Self {
    MuseHistoryBaseline {
      ids: HashSet::new(),
      texts: HashSet::new(),
      max_seq,
      tool_activity: None,
    }
  }

  /// Stack v0.5.26 (B4): a baseline that knows BOTH the last turn's
  /// max seq AND the group's other replies as texts — the mobile Sync
  /// path. The old Sync built its baseline from texts alone
  /// (`from_texts`, max_seq = 0), so the seq guard and the id-anchor
  /// pass were dead and a same-text reply from another round could be
  /// picked up. The caller fills `sent_id` separately (see
  /// `fetch_muse_side_chat_reply_once`).
  pub fn from_seq_and_texts(max_seq: i64, texts: impl IntoIterator<Item = String>) -> Self {
    MuseHistoryBaseline {
      ids: HashSet::new(),
      texts: texts.into_iter().collect(),
      max_seq,
      tool_activity: None,
    }
  }

  /// Stack v0.5.92: attach carried resume activity (see field doc).
  pub fn with_tool_activity(mut self, act: Option<MuseToolActivity>) -> Self {
    self.tool_activity = act;
    self
  }
}

/// Stack v0.5.90: index of the turn's prompt anchor in history — the
/// origin prompt when it can be located, else the newest user
/// message. None when neither exists (no safe anchor).
fn muse_prompt_anchor_idx(
  msgs: &[MuseHistoryMessage],
  prompt_text: &str,
  allow_substring: bool,
) -> Option<usize> {
  if !prompt_text.trim().is_empty() {
    if let (Some(idx), _) = muse_find_prompt_idx(msgs, prompt_text, allow_substring) {
      return Some(idx);
    }
    return None;
  }
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  if msgs.iter().filter(|m| m.seq_real).count() >= 2 {
    chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  }
  chrono.iter().rev().copied().find(|&i| msgs[i].is_user)
}

/// Stack v0.5.90: a done assistant reply that ALREADY sits after the
/// prompt anchor in a history snapshot (the 2026-12-29 Blocked case:
/// the approval monitor decided first, the agent finished, and the
/// resume baseline swallowed seq 3081-3083). Chronological scan,
/// stops at the next user message. Pure, fixture-tested.
fn muse_existing_done_reply_idx(
  msgs: &[MuseHistoryMessage],
  prompt_text: &str,
  allow_substring: bool,
) -> Option<usize> {
  let anchor = muse_prompt_anchor_idx(msgs, prompt_text, allow_substring)?;
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  if msgs.iter().filter(|m| m.seq_real).count() >= 2 {
    chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  }
  let anchor_pos = chrono.iter().position(|&i| i == anchor)?;
  for &i in &chrono[anchor_pos + 1..] {
    let m = &msgs[i];
    if m.is_user {
      break;
    }
    if muse_is_assistant_role(&m.role)
      && m.done
      && (!m.text.trim().is_empty() || !m.parts.is_empty())
      && !muse_is_self_referential_echo(m)
    {
      return Some(i);
    }
  }
  None
}

/// Stack v0.5.90: the resume baseline snapshot. Normally the full
/// pre-decide history. When the approval was ALREADY decided
/// elsewhere (monitor) before this resume started, the final reply
/// may already be inside that snapshot — truncate the baseline at
/// the prompt anchor so the poller fetches/detects everything after
/// the prompt instead of waiting forever past the reply. Pure.
fn muse_resume_baseline_msgs(
  msgs: &[MuseHistoryMessage],
  prompt_text: &str,
  already_decided: bool,
) -> Vec<MuseHistoryMessage> {
  if !already_decided {
    return msgs.to_vec();
  }
  let Some(anchor) = muse_prompt_anchor_idx(msgs, prompt_text, true) else {
    return msgs.to_vec();
  };
  let anchor_seq = msgs[anchor].seq;
  if msgs[anchor].seq_real {
    return msgs
      .iter()
      .filter(|m| !m.seq_real || m.seq <= anchor_seq)
      .cloned()
      .collect();
  }
  // No real seqs: keep everything up to and including the anchor in
  // array order (newest-first histories put the anchor near the
  // front; the id/text exclusion in the poller covers the rest).
  let newest_first = anchor <= 1 && msgs.len() > 2;
  if newest_first {
    msgs[anchor..].to_vec()
  } else {
    msgs[..=anchor].to_vec()
  }
}

/// Stack v0.5.92 (audit a): the latest tool/browser activity of
/// THIS turn inside a resume baseline snapshot — after the origin
/// prompt anchor when it can be located, else the latest overall
/// (manual approval resume carries no origin prompt; the approval
/// being resumed belongs to the current task). Carried into the
/// resumed poller so the hold + activity label + terminal result
/// survive the baseline. Pure.
fn muse_carried_resume_activity(
  msgs: &[MuseHistoryMessage],
  prompt_text: &str,
) -> Option<MuseToolActivity> {
  let floor = muse_prompt_anchor_idx(msgs, prompt_text, true)
    .filter(|&i| msgs[i].seq_real)
    .map(|i| msgs[i].seq)
    .unwrap_or(0);
  muse_latest_tool_activity(msgs, &MuseHistoryBaseline::from_max_seq(floor))
}

/// Stack v0.5.12 (P0-1): collapse all whitespace runs (the prompt is a
/// long multi-section text; the history may store it with different
/// line breaks) so matching is insensitive to wrapping.
fn muse_normalize_text(s: &str) -> String {
  s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Stack v0.5.12 (P0-1): STRONG prompt match — exact equality after
/// whitespace normalization, or one side being a prefix of the other
/// (the history may truncate the stored user message). The prefix arm
/// requires both sides to be long, so a short "tes" can never match a
/// longer unrelated message.
fn muse_prompt_matches_strong(hist_text: &str, prompt_text: &str) -> bool {
  let h = muse_normalize_text(hist_text);
  let p = muse_normalize_text(prompt_text);
  if h.is_empty() || p.is_empty() {
    return false;
  }
  if h == p {
    return true;
  }
  h.len() >= 100
    && p.len() >= 100
    && (h.starts_with(&p) || p.starts_with(&h))
}

/// Stack v0.5.13 (P0-4): WEAK prompt match — the LAST 80 normalized
/// chars agree. The v0.5.12 weak match used the first 80 chars, but every
/// turn in one side chat shares the identical [Konteks grup] head, so a
/// head match could attach to ANY earlier turn. The tail is the part that
/// differs between turns (the question), so the tail is the anchor.
fn muse_prompt_matches_weak(hist_text: &str, prompt_text: &str) -> bool {
  let h = muse_normalize_text(hist_text);
  let p = muse_normalize_text(prompt_text);
  if h.len() < 80 || p.len() < 80 {
    return false;
  }
  let h_tail: String = h.chars().rev().take(80).collect::<String>().chars().rev().collect();
  let p_tail: String = p.chars().rev().take(80).collect::<String>().chars().rev().collect();
  h_tail == p_tail
}

/// Stack v0.5.13 (P0-4): extract the tail anchor of a group prompt — the
/// actual question, i.e. the text after the last "[Pertanyaan saat ini]"
/// / "[Current question]" / "[当前问题]" marker (capped at 500 chars).
/// The question is the one part of the prompt that is unique per turn:
/// the head ([Konteks grup], mode, memory) is identical across turns.
/// Falls back to the last 200 chars of the prompt when there is no
/// question marker (e.g. subtask prompts). Returns None for anchors
/// shorter than 10 chars (too short to match safely).
fn muse_prompt_tail_anchor(prompt_text: &str) -> Option<String> {
  let p = muse_normalize_text(prompt_text);
  let mut anchor: Option<String> = None;
  for marker in ["[Pertanyaan saat ini]", "[Current question]", "[当前问题]"] {
    if let Some(idx) = p.rfind(marker) {
      let after = p[idx + marker.len()..].trim();
      if !after.is_empty() {
        anchor = Some(after.chars().take(500).collect());
        break;
      }
    }
  }
  let anchor = anchor.or_else(|| {
    if p.len() >= 40 {
      Some(p.chars().rev().take(200).collect::<String>().chars().rev().collect())
    } else {
      None
    }
  })?;
  if anchor.chars().count() >= 10 {
    Some(anchor)
  } else {
    None
  }
}

/// Stack v0.5.12 (P0-1): locate the turn's own user prompt in the
/// returned history, scanning from the most recent message backwards.
/// Returns (index, arm) where arm names the matching arm — "strong",
/// "tail" (tail anchor), "weak" (weak tail), "substring" (re-poll only),
/// or "" when not found. Strong matches first; the tail anchor
/// (the question, P0-4) runs next — a stored user message containing the
/// question is this turn's prompt even when the head is shared with every
/// earlier turn; the weak tail-anchor only runs when neither matched;
/// the substring arm (allow_substring) is for the re-poll, where the
/// anchor is the raw user question inside the stored full prompt.
/// Stack v0.5.14 (P0-5): the arm is logged so the phone log says HOW
/// the prompt was found, not just that it was.
fn muse_find_prompt_idx(
  msgs: &[MuseHistoryMessage],
  prompt_text: &str,
  allow_substring: bool,
) -> (Option<usize>, &'static str) {
  if prompt_text.trim().is_empty() {
    return (None, "");
  }
  for i in (0..msgs.len()).rev() {
    if msgs[i].is_user && muse_prompt_matches_strong(&msgs[i].text, prompt_text) {
      return (Some(i), "strong");
    }
  }
  if let Some(anchor) = muse_prompt_tail_anchor(prompt_text) {
    for i in (0..msgs.len()).rev() {
      if msgs[i].is_user && muse_normalize_text(&msgs[i].text).contains(&anchor) {
        return (Some(i), "tail");
      }
    }
  }
  for i in (0..msgs.len()).rev() {
    if msgs[i].is_user && muse_prompt_matches_weak(&msgs[i].text, prompt_text) {
      return (Some(i), "weak");
    }
  }
  if allow_substring {
    let anchor = muse_normalize_text(prompt_text);
    if anchor.len() >= 10 {
      for i in (0..msgs.len()).rev() {
        if msgs[i].is_user && muse_normalize_text(&msgs[i].text).contains(&anchor) {
          return (Some(i), "substring");
        }
      }
    }
  }
  (None, "")
}

/// Stack v0.5.21 (F2): seq fallback for the prompt anchor — the first
/// user message with a real seq AFTER the baseline. The retry re-poll
/// passes the raw user question (short), so the text arms
/// (strong/tail/weak) can all miss even when the prompt IS in history:
/// strong needs both sides >= 100 chars, weak needs both >= 80, and
/// the tail anchor is None for a short question. The turn's own prompt
/// was sent right after the baseline was taken, so the first user
/// message after the baseline is it; when a tail anchor is available,
/// prefer a candidate whose text contains it (or the raw question as
/// a substring). Returns None when the baseline carries no seq (the
/// text arms are the only option there).
fn muse_find_prompt_idx_seq_fallback(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  prompt_text: &str,
) -> Option<usize> {
  if baseline.max_seq <= 0 {
    return None;
  }
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  if msgs.iter().filter(|m| m.seq_real).count() >= 2 {
    chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  }
  let anchor = muse_prompt_tail_anchor(prompt_text);
  let norm_prompt = muse_normalize_text(prompt_text);
  let mut first: Option<usize> = None;
  for &i in &chrono {
    let m = &msgs[i];
    if !m.is_user || !m.seq_real || m.seq <= baseline.max_seq {
      continue;
    }
    if first.is_none() {
      first = Some(i);
    }
    let norm_text = muse_normalize_text(&m.text);
    let tail_match = anchor
      .as_ref()
      .is_some_and(|a| norm_text.contains(a.as_str()));
    let sub_match = norm_prompt.len() >= 10 && norm_text.contains(&norm_prompt);
    if tail_match || sub_match {
      return Some(i);
    }
  }
  first
}

/// Stack v0.5.21 (F2): anchor the prompt to a KNOWN seq (stored on the
/// thread binding when an earlier turn located it). Exact — unlike the
/// seq fallback above, which takes the first user message after the
/// baseline. Returns None when no message carries that seq.
fn muse_find_prompt_idx_by_seq(msgs: &[MuseHistoryMessage], seq: i64) -> Option<usize> {
  msgs
    .iter()
    .position(|m| m.is_user && m.seq_real && m.seq == seq)
}

/// Stack v0.5.24 (F1): does this message carry media the extractor
/// can actually turn into an attachment — a part of image/video/file
/// kind (or a preview part, a daemon-path part, or a part with a
/// fetchable media URL)? Presentation events (`delta.presentation`,
/// `done=0`, `pv=0`) are the normal carrier for images/files, so the
/// strict-reply / new-assistant gates loosen ONLY for these messages.
/// The check mirrors what `extract_muse_media_from_parts` would
/// attach: a plain `{type:"text"}` part, a thinking/status event, and
/// an id-only (`media_unresolved`) part all fail it, so plain text
/// still follows the old gates.
/// Stack v0.5.26 (A5): does this message carry a singular
/// `payload.data.file` reference — the proven phone shape (log
/// 21:45 WIB: data_keys included "fallback_text" and "file",
/// resources empty)? Only a presentation event whose display text
/// looks like a bare file name counts: the file reference is what
/// makes the event a reply, and the filename-looking text is what
/// keeps ordinary text events out. A display-text-only message
/// (no data.file anywhere) still returns false here and stays
/// rejected — a bare name is never a download location.
/// Pure, so the harness can test it.
fn muse_message_has_payload_data_file(m: &MuseHistoryMessage) -> bool {
  if m.event_name != "delta.presentation" {
    return false;
  }
  if !muse_text_looks_like_filename(&m.text) {
    return false;
  }
  match m.payload.get("data").and_then(|d| d.get("file")) {
    None | Some(Value::Null) => false,
    Some(v) if v.is_object() => !v.as_object().map(|o| o.is_empty()).unwrap_or(true),
    Some(v) if v.is_array() => !v.as_array().map(|a| a.is_empty()).unwrap_or(true),
    Some(v) if v.is_string() => !v.as_str().map(|s| s.trim().is_empty()).unwrap_or(true),
    Some(_) => true,
  }
}

fn muse_message_has_extractable_media(m: &MuseHistoryMessage) -> bool {
  if m.has_preview_url {
    return true;
  }
  // Stack v0.5.26 (A5): a presentation event whose display text is
  // a file name AND whose payload carries data.file is a file reply
  // even when its parts yielded no downloadable media (e.g. the
  // entry is id-only and cannot be resolved) — the turn completes
  // with the file name instead of timing out into Blocked. The
  // filename + data.file conditions above are what keep this from
  // opening the gate for plain text.
  if muse_message_has_payload_data_file(m) {
    return true;
  }
  m.parts.iter().any(|p| {
    if muse_is_preview_part(p) {
      return true;
    }
    let kind = p
      .get("type")
      .or_else(|| p.get("kind"))
      .and_then(|v| v.as_str())
      .unwrap_or("")
      .to_ascii_lowercase();
    if matches!(
      kind.as_str(),
      "image"
        | "video"
        | "file"
        | "attachment"
        | "document"
        | "resource"
        | "media"
        | "audio"
        | "upload"
        | "image_url"
        | "video_url"
        | "file_url"
        | "media_inline_content"
    ) {
      return true;
    }
    // A daemon-path part (sandbox://-only media) has no URL, yet the
    // extractor downloads it over /fs/raw.
    if muse_daemon_path_from_part(p).is_some() {
      return true;
    }
    // Any part with a fetchable URL the extractor treats as media
    // (known extension / /fs/raw / declared MIME).
    if let Some(url) = muse_part_media_url(p) {
      return muse_part_is_media(p, &url);
    }
    false
  })
}

/// Stack v0.5.15 (§12.4): muse-cli's `is_reply`, applied literally.
/// A genuine assistant reply is an event with `event_name ==
/// "message.assistant"`, `seq > baseline`, a reply_to that is empty or
/// points at ANOTHER message (a self-referential reply_to is a
/// proactive push, not a reply), non-empty text, and a completion
/// status (a reply still being written has no status yet — wait for
/// "completed"). Entries without an `event_name` (legacy shapes) use
/// the role instead, and the status gate only applies to event-shaped
/// entries — legacy shapes carry no status and must not be rejected
/// for lacking one.
fn muse_is_strict_reply(m: &MuseHistoryMessage, baseline: &MuseHistoryBaseline) -> bool {
  // Event gate: when the entry names its event, it must be an
  // assistant message event; otherwise the normalized role decides.
  // Stack v0.5.23 (F2): a preview-card message names its event
  // (`delta.presentation`, not `message.assistant`) — loosen the gate
  // for exactly the messages that carry an extractable preview URL.
  // Stack v0.5.24 (F1): same loosening for a message that carries
  // extractable media — a presentation event IS the image/file
  // carrier. Thinking/status events have no media and stay rejected.
  if !m.event_name.is_empty()
    && m.event_name != "message.assistant"
    && !muse_message_has_extractable_media(m)
  {
    return false;
  }
  // Stack v0.5.23 (F2): same loosening for the role check — a
  // presentation event may carry no role at all. A message that
  // explicitly says it is from the user/system is still not a reply.
  // Stack v0.5.24 (F1): the empty-role loosening now covers any
  // media-carrying message, not only preview cards.
  if !muse_is_assistant_role(&m.role)
    && !(muse_message_has_extractable_media(m) && m.role.is_empty())
  {
    return false;
  }
  // Stack v0.5.20 (F4): a file-only message (empty display_text,
  // non-empty parts) is a valid reply candidate — the file IS the reply.
  if m.text.trim().is_empty() && m.parts.is_empty() {
    return false;
  }
  if let Some(id) = &m.id {
    if baseline.ids.contains(id) {
      return false;
    }
  }
  // Self-referential reply_to = proactive push, not a reply.
  if muse_is_self_referential_echo(m) {
    return false;
  }
  // seq > baseline (only when both sides carry a real seq).
  if m.seq_real && baseline.max_seq > 0 && m.seq <= baseline.max_seq {
    return false;
  }
  // No seq info at all (re-poll baseline): fall back to excluding
  // baseline texts, so an old reply cannot be mistaken for the new one.
  // (Empty text skips this check — a file-only candidate has no text to
  // compare, and an empty string in the baseline texts would reject it.)
  if baseline.max_seq == 0
    && !m.text.trim().is_empty()
    && !baseline.texts.is_empty()
    && baseline.texts.contains(&m.text)
  {
    return false;
  }
  // Status gate — event-shaped entries only.
  // Stack v0.5.23 (F2): a preview card carries no completion status
  // (a `delta.presentation` event has no `status`), so the done gate
  // would reject it forever. Loosen it for exactly the messages that
  // carry an extractable preview URL.
  // Stack v0.5.24 (F1): same loosening for any media-carrying
  // message — a presentation event never becomes `done`, yet its
  // image/file parts are complete on arrival.
  if !m.event_name.is_empty() && !m.done && !muse_message_has_extractable_media(m) {
    return false;
  }
  true
}

/// Stack v0.5.20 (A2): a self-referential event — reply_to equals its
/// own id — is a proactive push (muse-cli reply_relation), not a reply
/// and not a media candidate. The send echo (id == reply_to == sent_id)
/// is self-referential by this definition.
fn muse_is_self_referential_echo(m: &MuseHistoryMessage) -> bool {
  matches!((&m.reply_to, &m.id), (Some(rt), Some(id)) if !rt.is_empty() && rt == id)
}

/// Stack v0.5.20 (A2): first index whose id == sent_id or whose
/// reply_to == sent_id (and not self-referential). The echo — the sent
/// message itself, id == reply_to == sent_id — sits at the anchor, so
/// the reply search starts at anchor + 1 (unless the anchor event
/// itself is the reply, when the echo is outside the window).
fn muse_find_id_anchor(msgs: &[MuseHistoryMessage], sent_id: &str) -> Option<usize> {
  msgs.iter().position(|m| {
    m.id.as_deref() == Some(sent_id)
      || (m.reply_to.as_deref() == Some(sent_id) && !muse_is_self_referential_echo(m))
  })
}

/// Stack v0.5.12 (P0-1): find this turn's reply in a history payload.
/// Stack v0.5.15 (§12.4): the PRIMARY pass is muse-cli's is_reply
/// (muse_is_strict_reply) in chronological order (seq ascending when
/// real seqs exist, else array order). The legacy prompt-anchored
/// search + history-lag fallback below is kept for shapes without
/// event/seq info — with the same event-shape guards (status gate and
/// self-reference rejection) so a status-less or self-referential
/// event can never slip through the fallback either. Returns the
/// message index, or None when no reply is visible yet.
fn muse_detect_reply(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  prompt_text: &str,
  allow_substring: bool,
  sent_id: Option<&str>,
) -> Option<usize> {
  if msgs.is_empty() {
    return None;
  }
  // Stack v0.5.20 (A2): id-anchor pass — when the sent message id is
  // known, anchor on it instead of the prompt text. When an anchor is
  // found the search NEVER falls through to the tail passes: a late
  // orphan from a previous turn (before the anchor) must not be
  // mistaken for this turn's reply. "After the anchor" is by real seq
  // when both sides carry one, else by array position with the
  // newest-first heuristic (same as the prompt-anchored pass below).
  // When no anchor is found, the passes below run as before.
  if let Some(sid) = sent_id {
    if let Some(anchor) = muse_find_id_anchor(msgs, sid) {
      if muse_is_strict_reply(&msgs[anchor], baseline) {
        return Some(anchor);
      }
      let seqs: Vec<i64> = msgs.iter().filter(|m| m.seq_real).map(|m| m.seq).collect();
      let newest_first = seqs.len() >= 2 && seqs[0] > seqs[seqs.len() - 1];
      let anchor_seq = if msgs[anchor].seq_real { Some(msgs[anchor].seq) } else { None };
      let has_real_seqs = msgs.iter().filter(|m| m.seq_real).count() >= 2;
      let mut chrono: Vec<usize> = (0..msgs.len()).collect();
      if has_real_seqs {
        chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
      }
      // Stack v0.5.24 (F8-poller): scan in CHRONOLOGICAL order
      // (`chrono` above is seq-sorted when real seqs exist, else
      // array order) and stop at the next user message after the
      // anchor. A reply past another prompt belongs to that prompt's
      // turn, not this one — without the stop, the old poller walked
      // past the new prompt, skipped the old reply (rejected by the
      // F1 gate), and attached the NEW reply to the OLD bubble
      // (doubling it: the new turn's poller attached the same reply
      // to the new bubble too).
      for &i in &chrono {
        if i == anchor {
          continue;
        }
        let after_anchor = match anchor_seq {
          Some(aseq) => msgs[i].seq_real && msgs[i].seq > aseq,
          None => {
            if newest_first {
              i < anchor
            } else {
              i > anchor
            }
          }
        };
        if !after_anchor {
          continue;
        }
        // The next user message is the next prompt: stop here.
        if msgs[i].is_user {
          break;
        }
        if muse_is_strict_reply(&msgs[i], baseline) {
          return Some(i);
        }
      }
      return None;
    }
  }
  // 0. Literal muse-cli is_reply, chronological (seq ascending).
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  if msgs.iter().filter(|m| m.seq_real).count() >= 2 {
    chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  }
  for &i in &chrono {
    if muse_is_strict_reply(&msgs[i], baseline) {
      return Some(i);
    }
  }
  let is_reply = |m: &MuseHistoryMessage| -> bool {
    muse_is_assistant_role(&m.role)
      // Stack v0.5.20 (F4): a file-only message (empty text, parts)
      // is a reply candidate here too.
      && (!m.text.trim().is_empty() || !m.parts.is_empty())
      && !m
        .id
        .as_ref()
        .is_some_and(|id| baseline.ids.contains(id))
      // Event-shaped entries must also pass the muse-cli guards here:
      // a status-less (still writing) or self-referential (proactive
      // push) event is never the reply, even via the fallback.
      // Stack v0.5.24 (F1): same media loosening as the strict gate —
      // a presentation event never becomes `done`, yet its parts are
      // complete on arrival. (Pass 4 below shares this closure, so
      // the same loosening applies there.)
      && (m.event_name.is_empty() || m.done || muse_message_has_extractable_media(m))
      && !muse_is_self_referential_echo(m)
      && !(m.seq_real && baseline.max_seq > 0 && m.seq <= baseline.max_seq)
  };
  // 1. Locate the turn's own user prompt (most recent match wins).
  let (prompt_idx, arm) = muse_find_prompt_idx(msgs, prompt_text, allow_substring);
  if let Some(pidx) = prompt_idx {
    if arm == "weak" {
      crate::diag_log::diag_log("[muse-sidechat] prompt located by weak tail-anchor match; order may be ambiguous");
    }
    // 2. Determine chronological order from real seq when present, else
    // from the prompt's position (prompt near the front = newest-first).
    let seqs: Vec<i64> = msgs.iter().filter(|m| m.seq_real).map(|m| m.seq).collect();
    let newest_first = if seqs.len() >= 2 {
      seqs[0] > seqs[seqs.len() - 1]
    } else if pidx <= 1 {
      true
    } else {
      false
    };
    // 3. First assistant message chronologically AFTER the prompt.
    // Stack v0.5.24 (F8-poller): stop at the next user message — a
    // reply past another prompt belongs to that prompt's turn, not
    // this one. (Pass 3 is the sweep path: fetch_muse_side_chat_reply
    // calls muse_detect_reply with sent_id=None.)
    if newest_first {
      for i in (0..pidx).rev() {
        if msgs[i].is_user {
          break;
        }
        if is_reply(&msgs[i]) {
          return Some(i);
        }
      }
    } else {
      for i in (pidx + 1)..msgs.len() {
        if msgs[i].is_user {
          break;
        }
        if is_reply(&msgs[i]) {
          return Some(i);
        }
      }
    }
    return None;
  }
  // 4. Prompt not in history (lag): the chronologically newest assistant
  // message whose text is not in the baseline.
  let seqs: Vec<i64> = msgs.iter().filter(|m| m.seq_real).map(|m| m.seq).collect();
  let newest_first = seqs.len() >= 2 && seqs[0] > seqs[seqs.len() - 1];
  let order: Vec<usize> = if newest_first {
    (0..msgs.len()).collect()
  } else {
    (0..msgs.len()).rev().collect()
  };
  for i in order {
    let m = &msgs[i];
    // Stack v0.5.20 (F4): a file-only candidate has no text to compare
    // against the baseline texts — the id/seq guards in is_reply are
    // what keep an old file message out here.
    if is_reply(m) && (m.text.trim().is_empty() || !baseline.texts.contains(&m.text)) {
      return Some(i);
    }
  }
  None
}

fn muse_session_id_from_value(val: &Value) -> Option<String> {
  let direct = val
    .get("session_id")
    .or_else(|| val.get("sessionId"))
    .or_else(|| val.get("id"))
    .or_else(|| val.get("thread_id"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty());
  if let Some(s) = direct {
    return Some(s.to_string());
  }
  for key in ["session", "data", "result"] {
    if let Some(inner) = val.get(key) {
      if let Some(s) = muse_session_id_from_value(inner) {
        return Some(s);
      }
    }
  }
  None
}

/// Stack v0.5.14 (P0-2): score how message-like an array is, so the
/// generic-envelope scan picks the REAL message list instead of the
/// first array in BTreeMap (alphabetical) order — the v0.5.13 scan took
/// "chats" over "messages" ("chats" < "messages") and counted 5
/// previews as messages (analysis Kasus J). Per element: +3 when it
/// looks like a message (role-ish key) AND yields extractable text,
/// +1 for a role-ish key alone, +1 for a text-ish key alone.
fn muse_message_array_score(arr: &[Value]) -> u32 {
  let mut score = 0u32;
  for item in arr {
    if !item.is_object() {
      continue;
    }
    // Stack v0.5.15 (§12.4): muse-cli event entries carry their role in
    // `event_name` ("message.assistant") or `payload.role`, and their
    // text in `payload.display_text`/`payload.content` — all count as
    // message-like, or the real `result.chat_events` array scores 0
    // and loses to any other array.
    let has_role = item.get("role").is_some()
      || item.get("sender").is_some()
      || item.get("author").is_some()
      || item.get("from").is_some()
      || item.get("speaker").is_some()
      || item
        .get("event_name")
        .and_then(|v| v.as_str())
        .is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("message."))
      || item
        .get("payload")
        .and_then(|v| v.get("role"))
        .is_some()
      || item
        .get("type")
        .and_then(|v| v.as_str())
        .is_some_and(|t| {
          matches!(
            t.trim().to_ascii_lowercase().as_str(),
            "user" | "human" | "assistant" | "model" | "ai" | "bot" | "system"
          )
        });
    let has_text_key = item.get("text").is_some()
      || item.get("content").is_some()
      || item.get("message").is_some()
      || item.get("fragments").is_some()
      || item.get("response").is_some()
      || item.get("display_text").is_some()
      || item
        .get("payload")
        .and_then(|v| v.get("display_text"))
        .is_some()
      || item
        .get("payload")
        .and_then(|v| v.get("content"))
        .is_some();
    if has_role {
      score += 1;
      if has_text_key {
        let (text, _) = muse_history_message_text(item);
        if !text.trim().is_empty() {
          score += 2;
        }
      }
    } else if has_text_key {
      score += 1;
    }
  }
  score
}

/// One-line summary of the parsed messages (count, real seqs, ids,
/// order, roles) — used by the poll timeout diagnosis (P0-1) as well as
/// the shape log. Stack v0.5.13.
fn muse_history_shape_summary(msgs: &[MuseHistoryMessage]) -> String {
  let seqs: Vec<i64> = msgs.iter().filter(|m| m.seq_real).map(|m| m.seq).collect();
  let order = if seqs.len() >= 2 && seqs[0] < seqs[seqs.len() - 1] {
    "oldest-first"
  } else if seqs.len() >= 2 && seqs[0] > seqs[seqs.len() - 1] {
    "newest-first"
  } else {
    "unknown"
  };
  let mut roles: Vec<String> = msgs.iter().map(|m| m.role.clone()).collect();
  roles.sort();
  roles.dedup();
  format!(
    "count={} seq_real={} ids={} order={order} roles={roles:?}",
    msgs.len(),
    seqs.len(),
    msgs.iter().filter(|m| m.id.is_some()).count(),
  )
}

/// Stack v0.5.15 (§5): every array that could be the message list,
/// with its key path — shared by the generic scan and the shape log's
/// score/runner-up line, so the log can prove WHICH array won and by
/// how much. Depth 0 = root object's values, depth 1 = one level in,
/// depth 2 = two levels in.
fn muse_enumerate_arrays(val: &Value) -> Vec<(usize, String, &Vec<Value>)> {
  let mut candidates: Vec<(usize, String, &Vec<Value>)> = Vec::new();
  if let Some(arr) = val.as_array() {
    candidates.push((0, "root-array".to_string(), arr));
    return candidates;
  }
  let Some(obj) = val.as_object() else {
    return candidates;
  };
  for (k, v) in obj.iter() {
    if let Some(arr) = v.as_array() {
      candidates.push((0, k.clone(), arr));
    }
  }
  for (k, v) in obj.iter() {
    let Some(inner) = v.as_object() else {
      continue;
    };
    for (k2, v2) in inner.iter() {
      if let Some(arr) = v2.as_array() {
        candidates.push((1, format!("{k}.{k2}"), arr));
      }
    }
    for (k2, v2) in inner.iter() {
      let Some(deep) = v2.as_object() else {
        continue;
      };
      for (k3, v3) in deep.iter() {
        if let Some(arr) = v3.as_array() {
          candidates.push((2, format!("{k}.{k2}.{k3}"), arr));
        }
      }
    }
  }
  candidates
}

/// Resolve an array inside `val` by key path ("messages",
/// "result.chat_events", "root-array"). Returns None when the path
/// does not point at an array.
fn muse_array_by_path<'a>(val: &'a Value, path: &str) -> Option<&'a Vec<Value>> {
  if path == "root-array" {
    return val.as_array();
  }
  let mut cur = val;
  for seg in path.split('.') {
    cur = cur.get(seg)?;
  }
  cur.as_array()
}

/// Scan for a message-like array up to two levels deep (root, then
/// each object value, then each object value's object values) and
/// return the best-scoring one with its key path (e.g.
/// "result.messages") so the shape log can say WHICH array was picked.
/// Covers `{ "data": { "chat": { "messages": [...] } } }` as well as
/// flatter unknown envelopes. Stack v0.5.13 (P0-3).
/// Stack v0.5.14 (P0-2/P0-5): all candidates across the three levels
/// are scored (muse_message_array_score); the highest score wins,
/// ties go to the shallowest level. Returns None when no array scores
/// above 0.
fn muse_scan_message_array(val: &Value) -> Option<(&Vec<Value>, String)> {
  let mut best: Option<(u32, usize, &Vec<Value>, String)> = None;
  for (depth, path, arr) in muse_enumerate_arrays(val) {
    let score = muse_message_array_score(arr);
    if score == 0 {
      continue;
    }
    let better = match &best {
      None => true,
      Some((s, d, _, _)) => score > *s || (score == *s && depth < *d),
    };
    if better {
      best = Some((score, depth, arr, path));
    }
  }
  best.map(|(_, _, arr, path)| (arr, path))
}

/// Stack v0.5.14 (P0-5): logging context for a side-chat poll — enough
/// to tell A (wrong session) from B (bad detection) from the phone log
/// alone (analysis §11). `group_id`/`member_key` are "-" when the caller
/// does not know them (1-on-1 turns, approval-resume).
#[derive(Clone, Default)]
pub struct MusePollLogCtx {
  pub sid8: String,
  pub group_id: String,
  pub member_key: String,
}

impl MusePollLogCtx {
  pub fn new(session_id: &str, group_id: &str, member_key: &str) -> Self {
    MusePollLogCtx {
      sid8: session_id.chars().take(8).collect(),
      group_id: if group_id.trim().is_empty() {
        "-".to_string()
      } else {
        group_id.to_string()
      },
      member_key: if member_key.trim().is_empty() {
        "-".to_string()
      } else {
        member_key.to_string()
      },
    }
  }

  pub fn sid_only(session_id: &str) -> Self {
    MusePollLogCtx::new(session_id, "-", "-")
  }
}

/// Stack v0.5.14 (P0-5): the shape log now answers A-vs-B from the
/// phone alone — sid prefix (compare with muse.ai/thread/<session_id>),
/// group + member (which turn this line belongs to), HTTP status,
/// the key path of the array that was picked, per-message
/// role:text_len:id8:seq, and a 60-char snippet + length of each user
/// message's EXTRACTED text. A snippet that IS the prompt but
/// "prompt ditemukan: tidak" means B (matcher); a snippet that is some
/// other message means A (wrong session); text_len=0 everywhere means
/// extraction failed. NEVER logs full message content or tokens.
fn muse_log_history_shape(
  val: &Value,
  msgs: &[MuseHistoryMessage],
  tag: &str,
  array_path: &str,
  http_status: u64,
  ctx: &MusePollLogCtx,
) {
  let top_keys: Vec<&str> = val
    .as_object()
    .map(|o| o.keys().map(|k| k.as_str()).collect())
    .unwrap_or_default();
  let envelope = if array_path == "none" {
    "unknown"
  } else if let Some(rest) = array_path.strip_prefix("generic-scan:") {
    let _ = rest;
    "generic-scan"
  } else {
    array_path
  };
  let per_msg: Vec<String> = msgs
    .iter()
    .map(|m| {
      let id8: String = m
        .id
        .as_deref()
        .unwrap_or("-")
        .chars()
        .take(8)
        .collect();
      // Stack v0.5.15 (§5.2): text_src names the key/path the text
      // was extracted from (payload.display_text, payload.content,
      // display_text, message, LEAF:<key>, none) — this alone tells
      // "field not read" apart from "text really absent".
      // Stack v0.5.18: 6th field `:parts=N` — a file-only message has
      // text len 0 but parts > 0; without this it looks empty.
      // Stack v0.5.23 (F2): 7th/8th fields `:ev=<event_name>` and
      // `:done=0/1` + `:pv=0/1` (preview URL) — without these the log
      // cannot tell WHICH strict-reply gate rejected a message.
      format!(
        "{}:{}:{}:{}:{}:parts={}:ev={}:done={}:pv={}",
        m.role,
        m.text.chars().count(),
        id8,
        m.seq,
        m.text_src,
        m.parts.len(),
        if m.event_name.is_empty() { "-" } else { &m.event_name },
        if m.done { 1 } else { 0 },
        if m.has_preview_url { 1 } else { 0 }
      )
    })
    .collect();
  // Stack v0.5.15 (§5.1): the raw shape of the first entry of the
  // chosen array — result keys, entry keys + level-2 keys, a ~300 char
  // raw JSON snippet, the chosen array's score and the runner-up.
  // From this one line the real text field is visible without guessing.
  let (raw_shape, score_line) = {
    let bare_path = array_path
      .strip_prefix("generic-scan:")
      .unwrap_or(array_path);
    let result_keys: Vec<&str> = val
      .get("result")
      .and_then(|r| r.as_object())
      .map(|o| o.keys().map(|k| k.as_str()).collect())
      .unwrap_or_default();
    let mut entry0_keys: Vec<String> = Vec::new();
    let mut entry0_l2: Vec<String> = Vec::new();
    let mut entry0_raw = String::new();
    let mut chosen_score = 0u32;
    let mut runner_up = "-".to_string();
    if let Some(arr) = muse_array_by_path(val, bare_path) {
      chosen_score = muse_message_array_score(arr);
      if let Some(first) = arr.first().and_then(|v| v.as_object()) {
        entry0_keys = first.keys().cloned().collect();
        for (k, v) in first.iter() {
          if let Some(inner) = v.as_object() {
            entry0_l2.push(format!("{k}=[{}]", inner.keys().cloned().collect::<Vec<_>>().join(",")));
          }
        }
        if let Ok(raw) = serde_json::to_string(&Value::Object(first.clone())) {
          entry0_raw = raw.chars().take(300).collect();
        }
      }
      let mut best_other: Option<(u32, String)> = None;
      for (_depth, path, other) in muse_enumerate_arrays(val) {
        if path == bare_path {
          continue;
        }
        let s = muse_message_array_score(other);
        if s > 0 && best_other.as_ref().is_none_or(|(bs, _)| s > *bs) {
          best_other = Some((s, path));
        }
      }
      if let Some((s, p)) = best_other {
        runner_up = format!("{p}:{s}");
      }
    }
    (
      format!(
        "result_keys={result_keys:?} entry0_keys={entry0_keys:?} entry0_l2=[{}] entry0_raw={entry0_raw:?}",
        entry0_l2.join(" "),
      ),
      format!("score={chosen_score} runner_up={runner_up}"),
    )
  };
  let user_snips: Vec<String> = msgs
    .iter()
    .filter(|m| m.is_user)
    .take(3)
    .map(|m| {
      let snip: String = m.text.chars().take(60).collect();
      format!("\"{snip}\" len={}", m.text.chars().count())
    })
    .collect();
  // Stack v0.5.13 (P0-2): route through diag_log — it also mirrors to
  // stderr on desktop, but on release Android the line is now kept in
  // the in-memory ring buffer the user can read + copy from the Me tab.
  crate::diag_log::diag_log(&format!(
    "[muse-sidechat] history shape [{tag}] sid={} group={} member={} http={http_status} envelope={envelope} path={array_path} top_keys={top_keys:?} {} per_msg=[{}] user=[{}] {raw_shape} {score_line}",
    ctx.sid8,
    ctx.group_id,
    ctx.member_key,
    muse_history_shape_summary(msgs),
    per_msg.join(","),
    user_snips.join(" | "),
  ));
}

/// Stack v0.5.13 (P0-1/P0-5): a history-fetch failure that keeps the
/// HTTP status instead of flattening it into a bare string. The old code
/// returned `Result<_, String>` and the poll timeout error was built from
/// a sentinel alone — so a 429, a 401, a timeout and a detection failure
/// all looked identical on the phone. The status is what lets the UI say
/// "rate limit" instead of "gagal".
pub struct MuseHistoryFetchError {
  pub status: Option<u64>,
  pub message: String,
}

impl MuseHistoryFetchError {
  pub fn is_rate_limit(&self) -> bool {
    self.status == Some(429)
  }
}

impl std::fmt::Display for MuseHistoryFetchError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::fmt::Debug for MuseHistoryFetchError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("MuseHistoryFetchError")
      .field("status", &self.status)
      .field("message", &self.message)
      .finish()
  }
}

impl std::error::Error for MuseHistoryFetchError {}

impl From<String> for MuseHistoryFetchError {
  fn from(message: String) -> Self {
    MuseHistoryFetchError { status: None, message }
  }
}

impl From<MuseHistoryFetchError> for String {
  fn from(e: MuseHistoryFetchError) -> Self {
    e.message
  }
}

/// `shape_tag`: when Some, log the history shape once (v0.5.12 P0-1).
/// Stack v0.5.14 (P0-4): returns the HTTP status WITH the messages, so
/// the poll loop can record the status on the success path too (the
/// v0.5.13 helper threw it away, which is why the timeout diagnosis
/// printed "HTTP terakhir: —" after 100 successful fetches).
async fn fetch_muse_chat_history(
  conn: &mut MuseNoiseConn,
  session_id: &str,
  shape_tag: Option<&str>,
  log_ctx: &MusePollLogCtx,
) -> Result<(u64, Vec<MuseHistoryMessage>), MuseHistoryFetchError> {
  let path = format!("/chat/history?session_id={session_id}");
  let (status, val) = conn
    .unary_json(SERVICE_DAEMON, "GET", &path, &[], Duration::from_secs(15))
    .await?;
  if !(200..300).contains(&status) {
    return Err(MuseHistoryFetchError {
      status: Some(status),
      message: crate::ui_strings::tr_fmt("chat.history returned HTTP {}", &[&status.to_string()]),
    });
  }
  let (msgs, array_path) = muse_parse_history(&val);
  if let Some(tag) = shape_tag {
    muse_log_history_shape(&val, &msgs, tag, &array_path, status, log_ctx);
  }
  Ok((status, msgs))
}

/// Stack v0.5.20 (A1): history URL builder — the poller must page by
/// `after_seq` (audit v2 correction: `limit` alone just moves the
/// 42-event cliff to 200; the window must be "all events after the
/// baseline"). Pure, so the harness asserts the URL shape.
fn muse_history_url(session_id: &str, limit: usize, after_seq: Option<i64>) -> String {
  match after_seq {
    Some(s) => format!("/chat/history?session_id={session_id}&limit={limit}&after_seq={s}"),
    None => format!("/chat/history?session_id={session_id}&limit={limit}"),
  }
}

/// Stack v0.5.20 (A1): fetch the history window AFTER a baseline seq,
/// paging with limit=200 while a page comes back full (max 3 pages =
/// 600 events). Pages are de-duplicated by seq, so the loop is safe
/// even if the gateway ignores `after_seq` (a repeated page adds 0 new
/// messages and the loop stops). The gateway is the authority on
/// whether `after_seq` is honoured — the phone Diagnosis log proves it
/// (`[muse-sidechat] history fetch limit=200 after_seq=S count=N
/// max_seq=M`).
async fn fetch_muse_chat_history_after(
  conn: &mut MuseNoiseConn,
  session_id: &str,
  after_seq: i64,
  shape_tag: Option<&str>,
  log_ctx: &MusePollLogCtx,
) -> Result<(u64, Vec<MuseHistoryMessage>), MuseHistoryFetchError> {
  let mut out: Vec<MuseHistoryMessage> = Vec::new();
  let mut seen_seqs: HashSet<i64> = HashSet::new();
  let mut cursor = after_seq;
  let mut max_seq = after_seq;
  let mut status = 200u64;
  let mut pages = 0usize;
  for _ in 0..3 {
    let path = muse_history_url(session_id, 200, Some(cursor));
    let (st, val) = conn
      .unary_json(SERVICE_DAEMON, "GET", &path, &[], Duration::from_secs(15))
      .await?;
    status = st;
    if !(200..300).contains(&status) {
      return Err(MuseHistoryFetchError {
        status: Some(status),
        message: crate::ui_strings::tr_fmt("chat.history returned HTTP {}", &[&status.to_string()]),
      });
    }
    let (msgs, array_path) = muse_parse_history(&val);
    if pages == 0 {
      if let Some(tag) = shape_tag {
        muse_log_history_shape(&val, &msgs, tag, &array_path, status, log_ctx);
      }
    }
    pages += 1;
    let page_len = msgs.len();
    let mut new_in_page = 0usize;
    for m in msgs {
      if m.seq_real {
        if m.seq > max_seq {
          max_seq = m.seq;
        }
        if !seen_seqs.insert(m.seq) {
          continue;
        }
      }
      new_in_page += 1;
      out.push(m);
    }
    cursor = max_seq;
    if page_len < 200 || new_in_page == 0 {
      break;
    }
  }
  crate::diag_log::diag_log(&format!(
    "[muse-sidechat] history fetch limit=200 after_seq={after_seq} count={} max_seq={max_seq} pages={pages}",
    out.len()
  ));
  Ok((status, out))
}

/// Baseline fetch with a small 429 retry (P0-5): a rate-limited baseline
/// must not silently drop the turn to the main chat — retry a few times
/// with backoff first, and only fall back to main chat when it still
/// fails. Stack v0.5.13.
async fn fetch_muse_baseline_with_retry(
  conn: &mut MuseNoiseConn,
  sid: &str,
  log_ctx: &MusePollLogCtx,
) -> Result<Vec<MuseHistoryMessage>, MuseHistoryFetchError> {
  let mut attempt = 0u32;
  loop {
    // Stack v0.5.20 (A1): page the full history from after_seq=0 — a
    // single-page baseline is truncated at the server's default window
    // (the audit's frozen-42 window), so its max_seq would be wrong
    // and the poller would treat old messages as new.
    match fetch_muse_chat_history_after(conn, sid, 0, None, log_ctx).await {
      Ok((_status, msgs)) => return Ok(msgs),
      Err(e) if e.is_rate_limit() && attempt < 3 => {
        attempt += 1;
        let delay = Duration::from_secs(2u64 << (attempt - 1)); // 2, 4, 8 s
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] baseline history hit HTTP 429; retry {attempt}/3 after {}s",
          delay.as_secs()
        ));
        tokio::time::sleep(delay).await;
      }
      Err(e) => return Err(e),
    }
  }
}

/// Extract a Muse side-chat session id from a stored thread URL
/// (`https://muse.ai/thread/<session_id>`). Returns None for any other
/// URL shape (including the legacy `/c/thread-…` form, which is not a
/// session id).
pub fn muse_session_id_from_thread_url(url: &str) -> Option<String> {
  let low = url.to_ascii_lowercase();
  let marker = "muse.ai/thread/";
  let idx = low.find(marker)?;
  let rest = &url[idx + marker.len()..];
  let id = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
  if id.is_empty() {
    None
  } else {
    Some(id.to_string())
  }
}

/// Create a side chat explicitly via session.start, then rename it to
/// the group name. Returns the new session id. Rename failure is
/// non-fatal (the chat still exists, just untitled).
pub async fn create_muse_side_chat(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  title: &str,
) -> Result<String, String> {
  if cookie_header.trim().is_empty() {
    return Err("Missing Muse login cookies".to_string());
  }
  let client = build_protocol_http_client(proxy_url, 30)
    .map_err(|e| crate::ui_strings::tr_fmt("Failed to build Muse HTTP client: {}", &[&e.to_string()]))?;
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return Err(m),
    ProtocolOutcome::FallbackWebView(m) => return Err(m),
    ProtocolOutcome::NeedsApproval { .. } => unreachable!(),
  };
  let start_body = serde_json::json!({
    "origin": "fresh",
    "lifecycle": "persistent",
  })
  .to_string();
  // Two candidate body shapes for the same method: the plain params
  // first, then the {method, params} envelope (muse-cli PROTOCOL.md
  // shows the method envelope; the Noise transport here normally takes
  // plain params, as /chat/stream does).
  let mut session_id: Option<String> = None;
  let mut last_err = String::new();
  for body in [
    start_body,
    serde_json::json!({
      "method": "/api/session/start",
      "params": { "origin": "fresh", "lifecycle": "persistent" },
    })
    .to_string(),
  ] {
    match conn
      .unary_json(
        SERVICE_DAEMON,
        "POST",
        "/api/session/start",
        body.as_bytes(),
        Duration::from_secs(15),
      )
      .await
    {
      Ok((status, val)) if (200..300).contains(&status) => {
        if let Some(id) = muse_session_id_from_value(&val) {
          session_id = Some(id);
          break;
        }
        last_err = crate::ui_strings::tr_fmt("session.start returned HTTP {} with no session id in the response", &[&status.to_string()]);
      }
      Ok((status, val)) => {
        last_err = crate::ui_strings::tr_fmt("session.start returned HTTP {}: {}", &[&status.to_string(), &val.to_string()]);
      }
      Err(e) => {
        last_err = e;
      }
    }
  }
  let Some(session_id) = session_id else {
    return Err(crate::ui_strings::tr_fmt("Could not create a Muse side chat: {}", &[&last_err]));
  };
  let clean_title = title.trim();
  if !clean_title.is_empty() {
    let rename_body = serde_json::json!({
      "session_id": session_id,
      "title": clean_title,
    })
    .to_string();
    if let Err(e) = conn
      .unary_json(
        SERVICE_DAEMON,
        "POST",
        "/api/session/rename",
        rename_body.as_bytes(),
        Duration::from_secs(10),
      )
      .await
    {
      crate::diag_log::diag_log(&format!("[muse-sidechat] session.rename failed (non-fatal): {e}"));
    }
  }
  Ok(session_id)
}

/// Stack v0.5.14 (P0-5): compact snippets of the user messages in a
/// history payload — first 60 chars of the EXTRACTED text + length, up
/// to 3 messages. The A-vs-B decider: a snippet that IS (part of) the
/// prompt while "prompt ditemukan: tidak" means B (matcher); a snippet
/// that is some other message means A (wrong session); len=0
/// everywhere means extraction failed.
fn muse_user_snippets(msgs: &[MuseHistoryMessage]) -> String {
  msgs
    .iter()
    .filter(|m| m.is_user)
    .take(3)
    .map(|m| {
      let snip: String = m.text.chars().take(60).collect();
      format!("\"{snip}\" len={}", m.text.chars().count())
    })
    .collect::<Vec<_>>()
    .join(" | ")
}

/// Stack v0.5.14 (P1-6): the stream path returns ProtocolReply with
/// thread_url None (it does not know about side chats) — patch the
/// side chat's thread URL in before returning it to the caller.
fn muse_patch_thread_url(
  outcome: ProtocolOutcome<ProtocolReply>,
  thread_url: &str,
  baseline_seq: i64,
  sent_id: Option<&str>,
) -> ProtocolOutcome<ProtocolReply> {
  match outcome {
    ProtocolOutcome::Ok(mut r) => {
      r.thread_url = Some(thread_url.to_string());
      // Stack v0.5.20 (F1/A3): the turn's baseline + sent id ride on
      // the reply so the session manager can store them (late-media
      // sweep) and the retry path can re-poll the same turn.
      r.baseline_seq = Some(baseline_seq);
      r.sent_id = sent_id.map(|s| s.to_string());
      ProtocolOutcome::Ok(r)
    }
    ProtocolOutcome::NeedsApproval {
      partial_text,
      approval,
      ..
    } => ProtocolOutcome::NeedsApproval {
      partial_text,
      thread_url: Some(thread_url.to_string()),
      approval,
    },
    other => other,
  }
}

/// Collect a side-chat turn's reply by polling chat.history: live
/// subscribe events do not cover side chats, so the stream itself only
/// carries the send echo. Polls every 2s until the reply is found and its
/// text has been stable for two consecutive polls (or is marked done),
/// up to `deadline`. Stack v0.5.12 (P0-1): the reply is found with
/// muse_detect_reply (first assistant message chronologically after the
/// turn's own user prompt) — the old "newest new assistant message"
/// scan mis-attributed old messages when history came back newest-first
/// or windowed without a numeric seq. The history shape is logged once
/// per turn on the first successful poll.
/// Stack v0.5.14 (P1-6): `stream_sid` is the stream POST's stream id —
/// the poll loop ALSO drains that stream's live deltas (stream primary,
/// poll fallback). `log_ctx` carries the sid prefix + group/member for
/// the A-vs-B logging.
/// Stack v0.5.30 (D7): progress-channel signals for a dead/recovered
/// Noise connection. These are NOT reply text — a poller sends
/// MUSE_PROGRESS_CONN_DOWN when a transport failure puts the turn into
/// reconnect backoff, and MUSE_PROGRESS_CONN_OK when the reconnect
/// succeeds. The session-manager forward tasks translate them into the
/// ConnDown status (and back) and must never let them become bubble
/// content; the auto-approve wrapper forwards them unmerged for the
/// same reason. Exact-equality match only: no real reply text can be
/// exactly one of these strings.
pub const MUSE_PROGRESS_CONN_DOWN: &str = "__STACK_CONN_DOWN__";
pub const MUSE_PROGRESS_CONN_OK: &str = "__STACK_CONN_OK__";
/// Stack v0.5.91: activity-label signal on the progress channel —
/// "__STACK_ACTIVITY__:<label>" where label is a server-provided
/// activity title/site (never reply text). Forwarders store it as the
/// bubble's activity_label; an empty label clears it.
pub const MUSE_PROGRESS_ACTIVITY_PREFIX: &str = "__STACK_ACTIVITY__:";

/// Stack v0.5.91: a tool/browser presentation event in this turn's
/// history window (proven shape, phone log 2026-12-29 19:23 WIB:
/// delta.presentation text="Browser", payload.data keys include
/// browser_task_id/status/display_status/title/current_site). The
/// interim ack before it is a done=1 assistant message, so without
/// this signal the poller closed the turn while the browser task was
/// still running and the final reply was never pulled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuseToolActivity {
  pub seq: i64,
  pub terminal: bool,
  pub failed: bool,
  /// Stack v0.5.92: proven browser presentation (browser_task_id
  /// or kind contains "browser") — only these earn the persistent
  /// "Browser selesai/gagal" result label.
  pub is_browser: bool,
  /// Stack v0.5.92: cleaned current_site, for the result label.
  pub site: String,
  /// Human label from the server (activity_title / title /
  /// current_site / display text), truncated; empty when none.
  pub label: String,
  pub status: String,
}

fn muse_tool_status_terminal(status: &str) -> Option<bool> {
  // Some(true)=failed terminal, Some(false)=ok terminal, None=active.
  match status.trim().to_ascii_lowercase().as_str() {
    "completed" | "complete" | "done" | "success" | "succeeded" | "finished" => Some(false),
    "failed" | "failure" | "error" | "errored" | "cancelled" | "canceled" | "stopped"
    | "aborted" | "timeout" | "timed_out" => Some(true),
    _ => None,
  }
}

/// Latest tool/browser presentation after the baseline, if any. Pure.
pub fn muse_latest_tool_activity(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
) -> Option<MuseToolActivity> {
  let mut best: Option<MuseToolActivity> = None;
  for m in msgs {
    if m.event_name != "delta.presentation" || m.is_user {
      continue;
    }
    if m.seq_real && baseline.max_seq > 0 && m.seq <= baseline.max_seq {
      continue;
    }
    if let Some(id) = &m.id {
      if baseline.ids.contains(id) {
        continue;
      }
    }
    let data = m.payload.get("data");
    let has_browser_task = data
      .and_then(|d| d.get("browser_task_id"))
      .is_some_and(|v| !v.is_null() && v.as_str().map(|t| !t.trim().is_empty()).unwrap_or(true));
    let kind = m
      .payload
      .get("kind")
      .and_then(|v| v.as_str())
      .unwrap_or("")
      .to_ascii_lowercase();
    if !has_browser_task && !kind.contains("browser") && !kind.contains("tool") {
      continue;
    }
    let get_str = |key: &str| -> String {
      data
        .and_then(|d| d.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
    };
    let status = {
      let st = get_str("status");
      if st.is_empty() { get_str("display_status") } else { st }
    };
    let term = muse_tool_status_terminal(&status);
    let mut label = get_str("activity_title");
    if label.is_empty() {
      label = get_str("current_site");
    }
    if label.is_empty() {
      label = get_str("title");
    }
    if label.is_empty() {
      label = m.text.trim().to_string();
    }
    // Strip bidi isolates the server wraps hosts in (log: \u{2068}).
    label = label
      .chars()
      .filter(|c| !matches!(c, '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
      .collect::<String>()
      .trim()
      .chars()
      .take(80)
      .collect();
    let site: String = get_str("current_site")
      .chars()
      .filter(|c| !matches!(c, '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
      .collect::<String>()
      .trim()
      .chars()
      .take(80)
      .collect();
    let cand = MuseToolActivity {
      seq: if m.seq_real { m.seq } else { 0 },
      terminal: term.is_some(),
      failed: term == Some(true),
      is_browser: has_browser_task || kind.contains("browser"),
      site,
      label,
      status,
    };
    if best.as_ref().map(|b| cand.seq >= b.seq).unwrap_or(true) {
      best = Some(cand);
    }
  }
  best
}

/// Stack v0.5.91/92: hold the turn open while a tool/browser task
/// is still active. v0.5.92 audit (b): ANY assistant text after the
/// tool event used to release the hold, so an interim ack written
/// mid-browser ("masih jalan ya") closed the turn exactly like the
/// 19:20 case. Text alone never releases now; the poller layers a
/// quiet-window release on top (text after the tool + no new
/// presentation/text for MUSE_TOOL_QUIET_RELEASE_SECS) so a stale
/// non-terminal status cannot hang a finished turn to the cap.
/// Pure, harness-tested.
pub fn muse_should_hold_for_tool(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
) -> Option<MuseToolActivity> {
  let act = muse_latest_tool_activity(msgs, baseline)?;
  if act.terminal {
    None
  } else {
    Some(act)
  }
}

/// Stack v0.5.92: quiet window after the last tool/text change
/// before a text-after-tool may close the turn despite a stale
/// active presentation. Approvals/presentations in the 19:20 log
/// landed every ~30-60 s, so 75 s of total silence after a text is
/// the honest "probably final" line; the extended late sweep +
/// monitor sweep remain the net if it was interim after all.
pub const MUSE_TOOL_QUIET_RELEASE_SECS: u64 = 75;

/// Stack v0.5.92: is there assistant text after this tool event in
/// the window? (Carried resume activity sits at/below the baseline
/// max seq, so any new text in the fetch window counts.) Pure.
pub fn muse_text_after_tool(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  act_seq: i64,
) -> bool {
  msgs.iter().any(|m| {
    !m.is_user
      && m.event_name != "delta.presentation"
      && muse_is_assistant_role(&m.role)
      && !m.text.trim().is_empty()
      && m.seq_real
      && m.seq > act_seq
      && !(baseline.max_seq > 0 && m.seq <= baseline.max_seq)
  })
}

/// Stack v0.5.92: the hold decision with the quiet release. Pure.
pub fn muse_tool_hold_active(
  act: Option<&MuseToolActivity>,
  text_after: bool,
  quiet_secs: u64,
) -> bool {
  match act {
    Some(a) if !a.terminal => !(text_after && quiet_secs >= MUSE_TOOL_QUIET_RELEASE_SECS),
    _ => false,
  }
}

/// Stack v0.5.92: persistent result encoding for a terminal
/// BROWSER presentation only; None for tool/other or non-terminal.
pub fn muse_activity_result(act: &MuseToolActivity) -> Option<String> {
  if !act.terminal || !act.is_browser {
    return None;
  }
  Some(format!(
    "{}:{}",
    if act.failed { "failed" } else { "completed" },
    act.site
  ))
}

/// Stack v0.5.30 (D7): is this history-fetch failure a TRANSPORT
/// failure (dead Noise connection / sick gateway) rather than a rate
/// limit or an auth problem? Proven shape of the two fetch fns: a
/// Noise send/read/timeout error carries no HTTP status, and a gateway
/// failure carries a 5xx status — both mean the connection cannot be
/// reused and must be re-established. A 429 is a rate limit (own
/// backoff, connection still alive) and any other 4xx is an
/// auth/client problem a reconnect cannot fix.
pub fn muse_history_fetch_is_transport_error(status: Option<u64>) -> bool {
  status.map_or(true, |s| (500..=599).contains(&s))
}

/// Stack v0.5.30 (D7): reconnect backoff in seconds for the Nth
/// consecutive transport failure — the same 4/8/16/30 growth the 429
/// path has used since v0.5.13, capped at 30 s.
pub fn muse_transport_backoff_secs(consecutive_failures: u32) -> u64 {
  (2u64 << consecutive_failures.min(4)).min(30)
}

async fn poll_muse_side_chat_reply(
  conn: &mut MuseNoiseConn,
  client: &reqwest::Client,
  cookie_header: &str,
  // Stack v0.5.21 (F3): the account's proxy, so the timeout-path
  // sweep retry can open a FRESH Noise connection (the poller's own
  // connection may be broken by then).
  proxy_url: Option<&url::Url>,
  session_id: &str,
  baseline: &MuseHistoryBaseline,
  prompt_text: &str,
  // Stack v0.5.21 (F2): the prompt seq stored on the thread binding
  // when an earlier turn located it (None on a fresh turn — the
  // poller then derives the anchor from the text arms + seq fallback).
  known_prompt_seq: Option<i64>,
  progress_tx: &Option<tokio::sync::mpsc::UnboundedSender<String>>,
  mut deadline: tokio::time::Instant,
  stream_sid: u64,
  log_ctx: MusePollLogCtx,
) -> ProtocolOutcome<ProtocolReply> {
  let thread_url = format!("https://muse.ai/thread/{session_id}");
  let mut last_text = String::new();
  // Stack v0.5.17 (d): the parts of the last detected reply candidate,
  // so the text-stable fallback below can still extract its media
  // instead of discarding it with `media: Vec::new()`.
  let mut last_media_parts: Vec<Value> = Vec::new();
  // Stack v0.5.18 (H2): the parts of ALL new assistant messages in the
  // turn (not just the candidate) — the fallback's media source.
  let mut last_all_media_parts: Vec<Value> = Vec::new();
  let mut stable_polls = 0usize;
  let mut polls = 0usize;
  let mut last_emit_len = 0usize;
  let mut shape_logged = false;
  let mut prompt_seen_at: Option<tokio::time::Instant> = None;
  let mut prompt_seen_arm = "";
  let mut prompt_stall_logged = false;
  let mut prompt_missing_warned = false;
  let mut fallback_found_logged = false;
  let poll_started_at = tokio::time::Instant::now();
  // Stack v0.5.14 (P1-6): live-stream state for this turn's stream
  // POST — fed only with lines tagged with stream_sid (see the drain
  // below). The poll stays as the fallback.
  let mut stream_state = MuseStreamState {
    reply_text: String::new(),
    media: Vec::new(),
    last_emit_at: Instant::now(),
    last_emit_len: 0,
    last_text_at: Instant::now(),
    cur_msg_has_text: false,
    need_paragraph_sep: false,
    saw_message_done: false,
    last_activity_code: String::new(),
    settle_deadline: None,
    done_grace_deadline: None,
    media_diag_logged: false,
  };
  let mut stream_lines_seen = 0usize;
  let mut stream_events_logged: HashSet<String> = HashSet::new();
  let mut stream_other_dropped = 0usize;
  // Stack v0.5.14 (P0-5): baseline size at poll start — a non-empty
  // baseline means the side chat already had messages before this turn.
  crate::diag_log::diag_log(&format!(
    "[muse-sidechat] poll start sid={} group={} member={} baseline_ids={} baseline_texts={}",
    log_ctx.sid8,
    log_ctx.group_id,
    log_ctx.member_key,
    baseline.ids.len(),
    baseline.texts.len(),
  ));
  // Stack v0.5.13 (P0-1/P0-5): real poll diagnosis — fetch outcomes, the
  // last HTTP status, and the last seen history shape, so the timeout
  // error can say WHAT failed instead of one generic sentence. The old
  // loop discarded every fetch error and only knew "nothing appeared".
  let mut fetch_ok = 0usize;
  let mut fetch_fail = 0usize;
  let mut last_http_status: Option<u64> = None;
  let mut consecutive_429 = 0u32;
  // Stack v0.5.30 (D7): transport-failure reconnect state — how many
  // consecutive transport failures, whether the next iteration must
  // re-establish the Noise connection first, and whether the UI has
  // already been told the connection is down (one DOWN signal per
  // outage, one OK per recovery).
  let mut consecutive_transport_fail = 0u32;
  let mut reconnect_needed = false;
  let mut conn_down_notified = false;
  let mut poll_interval = Duration::from_millis(2000);
  let mut last_shape_summary = String::new();
  let mut parse_empty_logged = false;
  // Stack v0.5.20 (A2): the sent message id for id-anchored detection
  // — captured from the stream send echo ("?" line) or from the prompt
  // message once it appears in history. None = tail-anchor fallback.
  let mut sent_id: Option<String> = None;
  let mut sent_id_logged = false;
  // Stack v0.5.21 (F2): the seq of this turn's own user prompt, once
  // located (any arm). Returned in the reply so the session manager
  // can store it on the thread binding for the next re-poll.
  let mut prompt_seq: Option<i64> = None;
  // Stack v0.5.20 (F6): idxs of new assistant messages with parts in
  // the last fetched window (orphaned when the poll times out).
  let mut last_orphan_idxs: Vec<usize> = Vec::new();
  // Stack v0.5.20 (F2): texts of all new assistant messages in the
  // last fetched window, for the fallback arm (msgs is out of scope
  // there).
  let mut last_extra_texts: Vec<String> = Vec::new();
  // Stack v0.5.91: tool/browser activity state — probe-log dedup,
  // last label sent to the UI, and the hold cap (a browser task may
  // run ~6 min past the interim ack; the 240 s deadline alone would
  // close the turn before the final reply).
  let mut tool_probe_logged: HashSet<String> = HashSet::new();
  let mut last_activity_sent = String::new();
  let hold_cap = poll_started_at + Duration::from_secs(900);
  // Stack v0.5.92: tool/browser state tracked separately from the
  // hold decision — the active label shows while the presentation
  // is active even when interim text lands or the quiet release
  // lets the turn close; a terminal browser presentation becomes
  // the persistent activity_result on the final bubble. Seeded
  // from the approval-resume carry (audit a).
  let mut tool_act: Option<MuseToolActivity> = baseline.tool_activity.clone();
  let mut tool_result: Option<String> =
    tool_act.as_ref().and_then(muse_activity_result);
  let mut tool_last_change = tokio::time::Instant::now();
  let mut tool_last_text_sig: (i64, usize) = (0, 0);
  // Hold state for THIS poll iteration (stream path reads it too).
  let mut tool_hold_now = false;
  let mut stream_hold_logged = false;
  loop {
    if tokio::time::Instant::now() >= deadline {
      break;
    }
    tokio::time::sleep(poll_interval).await;
    // Stack v0.5.30 (D7): the previous fetch died on a transport
    // error — re-establish the Noise connection before polling again.
    // `conn` is owned by this turn alone: send_and_stream_reply,
    // repoll_muse_side_chat_reply and resolve_approval_and_resume each
    // connect fresh per turn and never share the connection, and the
    // poll is the last use of it on the side-chat path — so replacing
    // it here cannot disturb any other turn or member. The old socket
    // is dropped with the old struct (no explicit close handshake: on
    // a dead or half-open socket that handshake can park, and the drop
    // closes the fd). The stream POST lived on the old connection, so
    // after a reconnect the poll — not the stream drain — carries the
    // turn; sent_id stays None until the poller re-captures it from
    // history, which the text/seq arms already handle.
    if reconnect_needed {
      match connect_muse_noise(client, proxy_url, cookie_header).await {
        ProtocolOutcome::Ok(new_conn) => {
          *conn = new_conn;
          reconnect_needed = false;
          consecutive_transport_fail = 0;
          consecutive_429 = 0;
          poll_interval = Duration::from_millis(2000);
          if conn_down_notified {
            conn_down_notified = false;
            if let Some(ref tx) = progress_tx {
              let _ = tx.send(MUSE_PROGRESS_CONN_OK.to_string());
            }
          }
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] Noise reconnected after transport failure (sid={} group={} member={})",
            log_ctx.sid8, log_ctx.group_id, log_ctx.member_key
          ));
        }
        ProtocolOutcome::NeedsAuth(m) => {
          // The session itself is dead — connect already force-refreshed
          // the credentials once before giving up — so no reconnect can
          // help. End the turn now instead of burning the whole
          // deadline on a dead login.
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] Noise reconnect found the session dead, ending turn (sid={} group={} member={}): {m}",
            log_ctx.sid8, log_ctx.group_id, log_ctx.member_key
          ));
          return ProtocolOutcome::NeedsAuth(m);
        }
        other => {
          let m = match &other {
            ProtocolOutcome::FallbackWebView(m) => m.clone(),
            _ => crate::ui_strings::tr("Muse side chat needs approval"),
          };
          consecutive_transport_fail += 1;
          let backoff_secs = muse_transport_backoff_secs(consecutive_transport_fail);
          poll_interval = Duration::from_secs(backoff_secs);
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] Noise reconnect failed (sid={} group={} member={}): {m}; retrying in {backoff_secs}s",
            log_ctx.sid8, log_ctx.group_id, log_ctx.member_key
          ));
          continue;
        }
      }
    }
    polls += 1;
    // Stack v0.5.20 (A1): fetch the window AFTER the baseline when one
    // exists (limit=200 + after_seq); a fresh side chat (max_seq 0)
    // keeps the plain single-page fetch.
    let fetch_res = if baseline.max_seq > 0 {
      fetch_muse_chat_history_after(
        conn,
        session_id,
        baseline.max_seq,
        if shape_logged { None } else { Some("poll") },
        &log_ctx,
      )
      .await
    } else {
      fetch_muse_chat_history(
        conn,
        session_id,
        if shape_logged { None } else { Some("poll") },
        &log_ctx,
      )
      .await
    };
    let msgs = match fetch_res {
      Ok((status, m)) => {
        shape_logged = true;
        fetch_ok += 1;
        // Stack v0.5.14 (P0-4): record the HTTP status on the success
        // path too — v0.5.13 only wrote it in the Err arm, so 100
        // successful fetches still printed "HTTP terakhir: —".
        last_http_status = Some(status);
        consecutive_429 = 0;
        poll_interval = Duration::from_millis(2000);
        last_shape_summary = muse_history_shape_summary(&m);
        // Stack v0.5.20 (F6): track new assistant messages with parts
        // in this window — orphaned if the poll times out.
        last_orphan_idxs = m
          .iter()
          .enumerate()
          .filter(|(_, msg)| muse_is_new_assistant_message_for_media(msg, baseline))
          .map(|(i, _)| i)
          .collect();
        if m.is_empty() && !parse_empty_logged {
          // Stack v0.5.13 (P0-3): a successful fetch that parses to 0
          // messages is no longer silent — the shape log above already
          // shows the envelope, this line flags the empty parse itself.
          crate::diag_log::diag_log("[muse-sidechat] history fetch succeeded but parsed 0 messages (see shape log for the envelope)");
          parse_empty_logged = true;
        }
        m
      }
      Err(e) => {
        fetch_fail += 1;
        last_http_status = e.status;
        if e.is_rate_limit() {
          // Stack v0.5.13 (P0-5): the old loop fired ~120 identical
          // fetches in 240 s with no backoff — exactly the pattern that
          // keeps a rate limit in place. Back off exponentially
          // (4 s, 8 s, 16 s, 30 s cap) instead of hammering.
          consecutive_429 += 1;
          let backoff_secs = (2u64 << consecutive_429.min(4)).min(30);
          poll_interval = Duration::from_secs(backoff_secs);
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] history poll hit HTTP 429 (rate limit); backing off {backoff_secs}s"
          ));
        } else if muse_history_fetch_is_transport_error(e.status) {
          // Stack v0.5.30 (D7): Broken pipe / connection reset / 502 /
          // timeout — the Noise connection is dead and polling it again
          // every 2 s can never succeed (proven on the phone: dozens of
          // "history poll failed: Broken pipe" lines in ~100 s while
          // the member showed Thinking... forever). Back off like the
          // 429 path and re-establish the connection at the top of the
          // next iteration instead.
          consecutive_transport_fail += 1;
          let backoff_secs = muse_transport_backoff_secs(consecutive_transport_fail);
          poll_interval = Duration::from_secs(backoff_secs);
          reconnect_needed = true;
          if !conn_down_notified {
            conn_down_notified = true;
            if let Some(ref tx) = progress_tx {
              let _ = tx.send(MUSE_PROGRESS_CONN_DOWN.to_string());
            }
          }
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] history poll failed (transport, sid={} group={} member={}): {e}; reconnecting in {backoff_secs}s (attempt {})",
            log_ctx.sid8, log_ctx.group_id, log_ctx.member_key, consecutive_transport_fail
          ));
        } else {
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] history poll failed (sid={} group={} member={}): {e}",
            log_ctx.sid8, log_ctx.group_id, log_ctx.member_key
          ));
        }
        continue;
      }
    };
    // Stack v0.5.91 (probe Tahap 2 + status): log every new
    // presentation event's name/kind/status/title/site once (values
    // are server activity labels, no secrets), forward the activity
    // label to the bubble, and extend the deadline while a tool task
    // is active (capped at hold_cap).
    {
      for m in &msgs {
        if m.event_name != "delta.presentation" || m.is_user {
          continue;
        }
        if m.seq_real && baseline.max_seq > 0 && m.seq <= baseline.max_seq {
          continue;
        }
        let data = m.payload.get("data");
        let g = |k: &str| {
          data
            .and_then(|d| d.get(k))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(60)
            .collect::<String>()
        };
        let kind = m
          .payload
          .get("kind")
          .and_then(|v| v.as_str())
          .unwrap_or("")
          .to_string();
        let key = format!("{}:{}:{}:{}", m.seq, kind, g("status"), g("display_status"));
        if tool_probe_logged.insert(key) {
          crate::diag_log::diag_log(&format!(
            "[muse-activity] presentation seq={} kind={} status={:?} display_status={:?} title={:?} site={:?} text={:?} (sid={})",
            m.seq,
            kind,
            g("status"),
            g("display_status"),
            g("activity_title"),
            g("current_site"),
            m.text.chars().take(60).collect::<String>(),
            log_ctx.sid8
          ));
        }
      }
      // Stack v0.5.92: fold the newest presentation into tool_act
      // (a carried resume activity stays until a newer presentation
      // replaces it); any presentation/text change resets the
      // quiet clock. Label + hold are separate decisions below.
      if let Some(act) = muse_latest_tool_activity(&msgs, baseline) {
        let changed = tool_act.as_ref().map_or(true, |prev| {
          prev.seq != act.seq
            || prev.status != act.status
            || prev.label != act.label
            || prev.terminal != act.terminal
        });
        if changed {
          tool_last_change = tokio::time::Instant::now();
        }
        if let Some(res) = muse_activity_result(&act) {
          tool_result = Some(res);
        }
        tool_act = Some(act);
      }
      let newest_text_sig = msgs
        .iter()
        .filter(|m| {
          !m.is_user
            && m.event_name != "delta.presentation"
            && muse_is_assistant_role(&m.role)
            && !m.text.trim().is_empty()
            && m.seq_real
            && !(baseline.max_seq > 0 && m.seq <= baseline.max_seq)
        })
        .map(|m| (m.seq, m.text.len()))
        .max()
        .unwrap_or((0, 0));
      if newest_text_sig != tool_last_text_sig && newest_text_sig.0 > 0 {
        tool_last_text_sig = newest_text_sig;
        tool_last_change = tokio::time::Instant::now();
      }
      let text_after = tool_act
        .as_ref()
        .map(|a| muse_text_after_tool(&msgs, baseline, a.seq))
        .unwrap_or(false);
      tool_hold_now = muse_tool_hold_active(
        tool_act.as_ref(),
        text_after,
        tool_last_change.elapsed().as_secs(),
      );
      if tool_hold_now {
        let extended = (tokio::time::Instant::now() + Duration::from_secs(240)).min(hold_cap);
        if extended > deadline {
          deadline = extended;
        }
      }
      // Active label: shown while the presentation is active,
      // independent of the hold (interim text / quiet release do
      // not clear it; only a terminal presentation does).
      let active_label = tool_act
        .as_ref()
        .filter(|a| !a.terminal)
        .map(|a| a.label.clone())
        .unwrap_or_default();
      if active_label != last_activity_sent {
        last_activity_sent = active_label.clone();
        if let Some(ref tx) = progress_tx {
          let _ = tx.send(format!("{MUSE_PROGRESS_ACTIVITY_PREFIX}{active_label}"));
        }
      }
    }
    // Stack v0.5.14 (P1-6): STREAM PRIMARY — drain this turn's stream
    // POST live deltas. The history fetch's unary_json reads every
    // pending frame and pushes non-target frames into queued_sub_lines;
    // only lines tagged with stream_sid belong to this turn's stream
    // POST (the subscribe channel's main-chat events are dropped —
    // they belong to a different conversation). When the stream settles
    // with text, that IS the reply; the poll below stays as the
    // fallback. When no stream line ever arrives, the log lines below
    // prove it (stream_lines_seen stays 0) and the poll does the work.
    if stream_sid != 0 {
      let ignored = HashSet::new();
      while let Some((sid, line)) = conn.queued_sub_lines.pop_front() {
        if sid != stream_sid {
          stream_other_dropped += 1;
          continue;
        }
        stream_lines_seen += 1;
        if let Ok(ev) = serde_json::from_str::<Value>(&line) {
          let name = ev
            .get("event")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
          // Stack v0.5.20 (A2): the "?" line is the send echo — its
          // message id is this turn's sent id. Capture it once, only
          // from the echo (never from delta events, whose ids belong
          // to the reply).
          if name == "?" && sent_id.is_none() {
            if let Some(id) = muse_history_message_id(&ev) {
              sent_id = Some(id);
              if !sent_id_logged {
                sent_id_logged = true;
                crate::diag_log::diag_log(&format!(
                  "[muse-sidechat] sent_id captured via stream echo (sid={})",
                  log_ctx.sid8
                ));
              }
            }
          }
          if stream_events_logged.insert(name.clone()) {
            // Stack v0.5.15 (§12.4.8/§5.3): the old label claimed
            // "(live deltas arriving)" for ANY event — but a side-chat
            // stream only carries the send echo (a line with no `event`
            // field at all, logged as "?"). Only delta.* events earn
            // the live-delta label; a "?" line is logged raw (truncated)
            // so the phone log answers whether it is a send echo or a
            // sessions.updated snippet.
            if name == "?" {
              let raw: String = line.chars().take(200).collect();
              crate::diag_log::diag_log(&format!(
                "[muse-sidechat] stream event ? seen on side-chat stream sid={} (send echo, not a delta) raw={raw:?}",
                log_ctx.sid8
              ));
            } else if name.starts_with("delta.") {
              crate::diag_log::diag_log(&format!(
                "[muse-sidechat] stream event {name} seen on side-chat stream sid={} (live deltas arriving)",
                log_ctx.sid8
              ));
            } else {
              crate::diag_log::diag_log(&format!(
                "[muse-sidechat] stream event {name} seen on side-chat stream sid={}",
                log_ctx.sid8
              ));
            }
          }
        }
        if let Some(res) = process_muse_event_line(
          conn,
          client,
          cookie_header,
          &line,
          &mut stream_state,
          progress_tx,
          &ignored,
        )
        .await
        {
          // Stack v0.5.92 (audit c): the stream path closed the turn
          // without checking the tool hold — an interim stream
          // settle while the browser task ran lost the final reply
          // exactly like the poll path did. Hold Ok results while
          // the tool is active (NeedsApproval still pauses the turn
          // legitimately); the history poll carries the final.
          let hold_stream_ok = matches!(res, ProtocolOutcome::Ok(_))
            && tool_hold_now
            && tokio::time::Instant::now() < deadline;
          if hold_stream_ok {
            if !stream_hold_logged {
              stream_hold_logged = true;
              crate::diag_log::diag_log(
                "[muse-sidechat] stream settle held: browser/tool still active",
              );
            }
            if let ProtocolOutcome::Ok(reply) = &res {
              if last_text.trim().is_empty() && !reply.text.trim().is_empty() {
                last_text = reply.text.clone();
              }
            }
          } else {
            let mut res = res;
            if let ProtocolOutcome::Ok(reply) = &mut res {
              if reply.activity_result.is_none() {
                reply.activity_result = tool_result.clone();
              }
            }
            return muse_patch_thread_url(res, &thread_url, baseline.max_seq, sent_id.as_deref());
          }
        }
      }
      if stream_other_dropped > 0 && stream_lines_seen == 0 {
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] stream drain: {stream_other_dropped} subscribe lines dropped, 0 side-chat stream lines yet (sid={})",
          log_ctx.sid8
        ));
        stream_other_dropped = 0;
      }
      // Same settle rule as the live path: message_done + 2 s quiet
      // (or the 30 s grace backstop for real pending work).
      let now = tokio::time::Instant::now();
      let settle_due = stream_state.settle_deadline.is_some_and(|sd| now >= sd)
        || stream_state
          .done_grace_deadline
          .is_some_and(|gd| now >= gd);
      // Stack v0.5.92 (audit c): same hold on the settle return.
      if settle_due
        && tool_hold_now
        && tokio::time::Instant::now() < deadline
        && last_text.trim().is_empty()
        && !stream_state.reply_text.trim().is_empty()
      {
        last_text = stream_state.reply_text.clone();
      }
      if settle_due
        && !(tool_hold_now && tokio::time::Instant::now() < deadline)
        && (!stream_state.reply_text.trim().is_empty() || !stream_state.media.is_empty())
      {
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] reply collected from live stream ({} stream lines, poll fallback not needed)",
          stream_lines_seen
        ));
        let mut media = std::mem::take(&mut stream_state.media);
        // Stack v0.5.18 (F5): plain URLs in the streamed text become
        // file links too.
        // Stack v0.5.26 (B2): identity dedup, not exact URL — a twin
        // that already arrived as a downloaded part must not attach
        // again as a raw link.
        for item in extract_plain_url_media(&stream_state.reply_text) {
          if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
            media.push(item);
          }
        }
        return ProtocolOutcome::Ok(ProtocolReply {
          text: stream_state.reply_text.clone(),
          media,
          thread_url: Some(thread_url),
          baseline_seq: Some(baseline.max_seq),
          sent_id: sent_id.clone(),
          prompt_seq,
          // Stack v0.5.22 (F2): the live stream is one message — a
          // second bubble arrives via history, caught by the sweep.
          extra_bubbles: Vec::new(),
          activity_result: tool_result.clone(),
        });
      }
    }
    // Stack v0.5.12 (P0-1): the turn's own prompt is in history but no
    // reply has appeared for over 60 s — log once (the model may still
    // be working, or detection may be missing the reply; the shape log
    // above is what makes this diagnosable).
    if prompt_seen_at.is_none() {
      // Stack v0.5.21 (F2): text arms first; when they all miss (the
      // re-poll passes the short raw question), anchor by seq — first
      // the stored prompt seq from an earlier turn, then the first
      // user message after the baseline.
      let (idx, arm) = match muse_find_prompt_idx(&msgs, prompt_text, false) {
        (Some(i), arm) => (Some(i), arm),
        (None, _) => match known_prompt_seq
          .and_then(|seq| muse_find_prompt_idx_by_seq(&msgs, seq).map(|i| (i, "stored-seq")))
        {
          Some(found) => (Some(found.0), found.1),
          None => match muse_find_prompt_idx_seq_fallback(&msgs, baseline, prompt_text) {
            Some(i) => (Some(i), "seq-fallback"),
            None => (None, ""),
          },
        },
      };
      if let Some(i) = idx {
        prompt_seen_at = Some(tokio::time::Instant::now());
        prompt_seen_arm = arm;
        if msgs[i].seq_real {
          prompt_seq = Some(msgs[i].seq);
        }
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] prompt found in history at idx {i} via {arm} (sid={})",
          log_ctx.sid8
        ));
        if arm == "seq-fallback" {
          crate::diag_log::diag_log(&format!(
            "[muse-sidechat] prompt found via seq-fallback at idx {i} seq={} (sid={})",
            msgs[i].seq,
            log_ctx.sid8
          ));
        }
        // Stack v0.5.20 (A2): the prompt message in history IS the
        // sent message — its id is the sent id (more reliable than
        // the stream echo, whose shape is unverified).
        if sent_id.is_none() {
          if let Some(id) = msgs[i].id.clone() {
            sent_id = Some(id);
            if !sent_id_logged {
              sent_id_logged = true;
              crate::diag_log::diag_log(&format!(
                "[muse-sidechat] sent_id captured via prompt history (sid={})",
                log_ctx.sid8
              ));
            }
          } else if !sent_id_logged {
            sent_id_logged = true;
            crate::diag_log::diag_log("[muse-sidechat] anchor fallback tail (no sentId)");
          }
        }
      }
    }
    // Stack v0.5.14 (P0-3): early warning — the prompt has not been
    // seen after 30 s. Do NOT wait for the 240 s timeout to learn
    // this: log the anchor being searched and the user messages that
    // ARE in history, so A (wrong session) vs B (bad match) is visible
    // immediately.
    if !prompt_missing_warned
      && prompt_seen_at.is_none()
      && poll_started_at.elapsed() > Duration::from_secs(30)
    {
      prompt_missing_warned = true;
      let anchor = muse_prompt_tail_anchor(prompt_text)
        .map(|a| {
          let tail: String = a.chars().rev().take(80).collect::<String>().chars().rev().collect();
          tail
        })
        .unwrap_or_else(|| "-".to_string());
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] prompt NOT seen after 30 s (sid={}); anchor tail: \"{anchor}\"; user msgs in history: {}",
        log_ctx.sid8,
        muse_user_snippets(&msgs),
      ));
    }
    if !prompt_stall_logged {
      if let Some(seen) = prompt_seen_at {
        if seen.elapsed() > Duration::from_secs(60) {
          crate::diag_log::diag_log("[muse-sidechat] prompt is in history but no assistant reply detected after 60 s (model may still be working, or detection missed it)");
          prompt_stall_logged = true;
        }
      }
    }
    // Stack v0.5.19 (F4d2): check approvals BEFORE the detection
    // continue — when the agent pauses waiting for approval there is
    // no reply yet, so the old position (after detection) was never
    // reached and the turn stalled until the 240 s timeout.
    if polls % 5 == 0 {
      let ignored = HashSet::new();
      if let Some(approval) = conn.fetch_pending_approval(&ignored).await {
        return ProtocolOutcome::NeedsApproval {
          partial_text: last_text,
          thread_url: Some(thread_url),
          approval,
        };
      }
    }
    let Some(cand_idx) =
      muse_detect_reply(&msgs, baseline, prompt_text, false, sent_id.as_deref())
    else {
      continue;
    };
    // Stack v0.5.14 (P0-3): the reply was found WITHOUT the prompt
    // (fallback arm) — say so once, instead of silently succeeding.
    if prompt_seen_at.is_none() && !fallback_found_logged {
      fallback_found_logged = true;
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] reply detected via fallback (prompt not found in history; arm={})",
        muse_find_prompt_idx(&msgs, prompt_text, false).1
      ));
    }
    let cand = &msgs[cand_idx];
    // Stack v0.5.17 (d): remember this candidate's parts for the
    // text-stable fallback at the end of the loop.
    last_media_parts = cand.parts.clone();
    // Stack v0.5.18 (H2): all new assistant messages' parts for the
    // fallback — computed fresh each poll so the fallback has the same
    // media the success path would.
    last_all_media_parts = muse_collect_new_assistant_parts(&msgs, baseline);
    // Stack v0.5.20 (F2): same for their texts (plain-URL scan).
    last_extra_texts = muse_collect_new_assistant_texts(&msgs, baseline);
    // Surface live progress so the bubble streams like a normal turn.
    if cand.text != last_text {
      last_text = cand.text.clone();
      stable_polls = 0;
      if last_text.chars().count() > last_emit_len {
        if let Some(ref tx) = progress_tx {
          let _ = tx.send(last_text.clone());
          last_emit_len = last_text.chars().count();
        }
      }
    } else {
      stable_polls += 1;
    }
    // Stack v0.5.91: an interim ack (done=1) followed by an active
    // browser/tool presentation is NOT the final reply — keep
    // polling (interim already streamed to the bubble) until a text
    // lands after the tool event, the tool goes terminal, or the
    // (extended) deadline passes; the timeout fallback then returns
    // the interim and the extended late sweep pulls the final.
    if (cand.done || stable_polls >= 2)
      && tool_hold_now
      && tokio::time::Instant::now() < deadline
    {
      stable_polls = 0;
      continue;
    }
    if cand.done || stable_polls >= 2 {
      // Stack v0.5.22 (F2): MULTI-BUBBLE — the reply is not one text.
      // Each new assistant message after the candidate is its own
      // bubble, with its own parts + its own markdown/plain-URL links
      // (a file/link can ride as a separate message from the text).
      // Replaces the old "all parts + all plain URLs onto the first
      // bubble" (v0.5.18 H2 / v0.5.20 F2) — the media/link of bubble
      // N now rides on bubble N, not on bubble 1.
      let bubbles = muse_turn_bubbles(&msgs, baseline, cand_idx);
      let total_parts: usize = bubbles.iter().map(|(_, p)| p.len()).sum();
      if total_parts == 0 {
        // Stack v0.5.20 (F6): the reply carried no parts at all.
        crate::diag_log::diag_log("[muse-sidechat] no parts to extract for this reply");
      }
      let mut media: Vec<GroupMediaAttachment> = Vec::new();
      let mut extra_bubbles: Vec<ProtocolReplyBubble> = Vec::new();
      // Stack v0.5.23 (F1): the main bubble's text after stripping
      // resolved markdown placeholders (see below).
      let mut main_text: Option<String> = None;
      // Stack v0.5.26 (B2): every media item attached so far in this
      // reply, across bubbles — the cross-bubble dedup below compares
      // by file identity (muse_attachment_is_duplicate), not by exact
      // URL, so a twin that downloaded on one bubble (data: URL) and
      // stayed raw on another (metaaivm URL) still attaches once.
      let mut seen_media: Vec<GroupMediaAttachment> = Vec::new();
      let mut extracted_total = 0usize;
      let mut plain_added = 0usize;
      // Stack v0.5.35 (R4): the turn path stays unguarded (first capture);
      // the guard is for sweep/sync callers that pass a real set.
      let skip_media: std::collections::HashSet<String> = std::collections::HashSet::new();
      for (bi, (btext, bparts)) in bubbles.iter().enumerate() {
        let mut bmedia: Vec<GroupMediaAttachment> = Vec::new();
        if !bparts.is_empty() {
          bmedia = extract_muse_media_from_parts(conn, client, cookie_header, bparts, &skip_media).await;
          extracted_total += bmedia.len();
        }
        // Stack v0.5.35 (R5): per-bubble shape line — proves on the phone
        // which bubble carries the source video vs the "Part N" clips.
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] bubble idx={bi} parts={} media={} text_len={} text={:?} media_names=[{}]",
          bparts.len(),
          bmedia.len(),
          btext.chars().count(),
          btext.chars().take(80).collect::<String>(),
          bmedia
            .iter()
            .map(|m| format!(
              "{}:{}",
              m.kind,
              m.name.clone().or_else(|| crate::protocol_client::media_filename_from_url(&m.url)).unwrap_or_default()
            ))
            .collect::<Vec<_>>()
            .join(", ")
        ));
        // Markdown-embedded images in this bubble's text — daemon
        // refs (sandbox://...) are resolved over /fs/raw (F1).
        let md_raw = crate::protocol_client::extract_markdown_media(btext);
        let daemon_targets: Vec<String> = md_raw
          .iter()
          .filter(|i| crate::protocol_client::muse_is_daemon_ref_str(&i.url))
          .map(|i| i.url.clone())
          .collect();
        let (md_items, md_resolved) =
          muse_resolve_daemon_markdown_media(conn, md_raw).await;
        for item in md_items {
          if !muse_attachment_is_duplicate(&bmedia, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref())
            && !muse_attachment_is_duplicate(
              &seen_media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref(),
            )
          {
            bmedia.push(item);
          }
        }
        // Strip the placeholders only when EVERY daemon target in
        // this bubble resolved (F1) — a failed download keeps its
        // markdown text in the bubble instead of losing the reference.
        let all_resolved = !daemon_targets.is_empty()
          && daemon_targets.iter().all(|t| md_resolved.contains(t));
        let clean_btext = if all_resolved {
          strip_muse_sandbox_markdown_placeholders(btext)
        } else {
          btext.clone()
        };
        // Plain URLs in THIS bubble's text become file links on it.
        for item in extract_plain_url_media(btext) {
          if !muse_attachment_is_duplicate(&bmedia, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref())
            && !muse_attachment_is_duplicate(
              &seen_media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref(),
            )
          {
            bmedia.push(item);
            plain_added += 1;
          }
        }
        // Stack v0.5.26 (B2): media already attached to an earlier
        // bubble is not repeated — by file identity, not only by
        // exact URL (the old retain let a downloaded twin and its
        // raw twin through as "render + link rusak" in one reply).
        bmedia.retain(|m| {
          if muse_attachment_is_duplicate(&seen_media, &m.kind, &m.url, m.name.as_deref(), m.origin_url.as_deref()) {
            return false;
          }
          seen_media.push(m.clone());
          true
        });
        if bi == 0 {
          media = bmedia;
          main_text = Some(clean_btext);
        } else {
          extra_bubbles.push(ProtocolReplyBubble {
            text: clean_btext,
            media: bmedia,
          });
        }
      }
      // Stack v0.5.20 (F6): how much the extractor actually found.
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] extracted {extracted_total} media from {total_parts} parts; {} bubbles",
        bubbles.len()
      ));
      // Stack v0.5.20 (F6): plain-URL file links attached from text.
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] plain URLs in reply text: {plain_added}"
      ));
      return ProtocolOutcome::Ok(ProtocolReply {
        text: main_text.unwrap_or_else(|| cand.text.clone()),
        media,
        thread_url: Some(thread_url),
        baseline_seq: Some(baseline.max_seq),
        sent_id: sent_id.clone(),
        prompt_seq,
        extra_bubbles,
        activity_result: tool_result.clone(),
      });
    }
    if tokio::time::Instant::now() >= deadline {
      break;
    }
  }
  // Stack v0.5.20 (F4): the fallback also fires for a file-only reply
  // (empty text, but the candidate's parts are there).
  if !last_text.trim().is_empty() || !last_media_parts.is_empty() || !last_all_media_parts.is_empty() {
    // Stack v0.5.17 (d): the reply was detected via the text-stable
    // fallback — its media must come along, not be discarded with
    // `media: Vec::new()` as before.
    // Stack v0.5.18 (H2): the fallback's media comes from the
    // candidate's parts AND all other new assistant messages' parts.
    let mut all_parts = last_media_parts.clone();
    for p in last_all_media_parts {
      if !all_parts
        .iter()
        .any(|b| muse_media_part_key(b) == muse_media_part_key(&p))
      {
        all_parts.push(p);
      }
    }
    let mut media = Vec::new();
    if all_parts.is_empty() {
      // Stack v0.5.20 (F6): the reply carried no parts at all.
      crate::diag_log::diag_log("[muse-sidechat] no parts to extract for this reply");
    } else {
      let skip_media: std::collections::HashSet<String> = std::collections::HashSet::new();
      media = extract_muse_media_from_parts(conn, client, cookie_header, &all_parts, &skip_media).await;
      // Stack v0.5.20 (F6): how much the extractor actually found.
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] extracted {} media from {} parts",
        media.len(),
        all_parts.len()
      ));
    }
    // Stack v0.5.23 (F1): daemon-ref markdown images are resolved
    // over /fs/raw; the returned main text has its placeholders
    // stripped only when EVERY daemon target resolved (a failed
    // download keeps its text).
    let md_raw = crate::protocol_client::extract_markdown_media(&last_text);
    let daemon_targets: Vec<String> = md_raw
      .iter()
      .filter(|i| crate::protocol_client::muse_is_daemon_ref_str(&i.url))
      .map(|i| i.url.clone())
      .collect();
    let (md_items, md_resolved) =
      muse_resolve_daemon_markdown_media(conn, md_raw).await;
    for item in md_items {
      if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
        media.push(item);
      }
    }
    let all_resolved = !daemon_targets.is_empty()
      && daemon_targets.iter().all(|t| md_resolved.contains(t));
    let clean_last_text = if all_resolved {
      strip_muse_sandbox_markdown_placeholders(&last_text)
    } else {
      last_text.clone()
    };
    // Stack v0.5.20 (F2): plain URLs in ALL new assistant texts
    // become file links — not only the detected candidate's text.
    let mut plain_added = 0usize;
    for text in std::iter::once(last_text.as_str())
      .chain(last_extra_texts.iter().map(|s| s.as_str()))
    {
      for item in extract_plain_url_media(text) {
        if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
          media.push(item);
          plain_added += 1;
        }
      }
    }
    // Stack v0.5.20 (F6): plain-URL file links attached from text.
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] plain URLs in reply text: {plain_added}"
    ));
    // Stack v0.5.22 (F2): the fallback has only the flat text list
    // (no per-message association survives the loop), so the extra
    // bubbles carry text only — ALL media is already on the main
    // bubble above. Deduped against the main text, capped at 9.
    let mut extra_bubbles: Vec<ProtocolReplyBubble> = Vec::new();
    for t in last_extra_texts.iter() {
      if extra_bubbles.len() >= 9 {
        break;
      }
      let tt = t.trim().to_string();
      if tt.is_empty() || tt == last_text.trim() {
        continue;
      }
      if extra_bubbles.iter().any(|b: &ProtocolReplyBubble| b.text == tt) {
        continue;
      }
      extra_bubbles.push(ProtocolReplyBubble {
        text: tt,
        media: Vec::new(),
      });
    }
    return ProtocolOutcome::Ok(ProtocolReply {
      text: clean_last_text,
      media,
      thread_url: Some(thread_url),
      baseline_seq: Some(baseline.max_seq),
      sent_id: sent_id.clone(),
      prompt_seq,
      extra_bubbles,
      activity_result: tool_result.clone(),
    });
  }
  // Stack v0.5.12 (P0-2): the protocol RAN (the message was sent to the
  // side chat) but the reply could not be pulled from chat.history — this
  // is a polling failure, NOT "no protocol path". The sentinel prefix
  // lets the dispatcher (session_manager.rs) surface a polling-specific
  // message instead of the wrong "anggota web" error.
  // Stack v0.5.13 (P0-1/P0-7): keep the REAL diagnosis after the `||`
  // instead of one generic sentence — fetch outcome (was anything ever
  // fetched?), last HTTP status, whether the prompt was ever seen, and
  // the last history shape. The dispatcher stores the whole `||...`
  // part (session_manager.rs) and the UI shows it under "Lihat", tagged
  // [fetch-gagal] (history could not be fetched at all) vs
  // [tidak-terdeteksi] (history was fetched, the reply was not found in
  // it) so the user can tell the two failures apart.
  let prompt_found = prompt_seen_at.is_some();
  // Stack v0.5.14 (P0-5): the timeout line now also carries the anchor
  // that was searched and how many live stream lines arrived — the two
  // facts that decide A vs B and whether the stream channel works.
  let anchor_tail = muse_prompt_tail_anchor(prompt_text)
    .map(|a| {
      a.chars().rev().take(80).collect::<String>().chars().rev().collect()
    })
    .unwrap_or_else(|| "-".to_string());
  let diag = if fetch_ok == 0 {
    let http = match last_http_status {
      Some(429) => crate::ui_strings::tr("HTTP 429 (rate limit)"),
      Some(401) | Some(403) => crate::ui_strings::tr_fmt("HTTP {} (session ended)", &[&last_http_status.unwrap().to_string()]),
      Some(s) => format!("HTTP {s}"),
      None => crate::ui_strings::tr("connection failed"),
    };
    format!(
      "[fetch-gagal] {http} | fetch berhasil {fetch_ok}, gagal {fetch_fail} | prompt ditemukan: {} | stream lines: {stream_lines_seen}",
      if prompt_found { "ya" } else { "tidak" },
    )
  } else {
    format!(
      "[tidak-terdeteksi] HTTP terakhir: {} | fetch berhasil {fetch_ok}, gagal {fetch_fail} | prompt ditemukan: {} (via {}) | balasan terdeteksi: tidak | stream lines: {stream_lines_seen} | anchor: \"{anchor_tail}\" | bentuk: {last_shape_summary}",
      last_http_status.map(|s| s.to_string()).unwrap_or_else(|| "—".to_string()),
      if prompt_found { "ya" } else { "tidak" },
      if prompt_found { prompt_seen_arm } else { "-" },
    )
  };
  // Stack v0.5.20 (F6): orphaned media — new assistant messages with
  // parts the poller never extracted (no reply was ever detected, so
  // the extractor never ran for them).
  if !last_orphan_idxs.is_empty() {
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] orphaned media: {} new assistant messages with parts were never extracted (idxs={:?})",
      last_orphan_idxs.len(),
      last_orphan_idxs
    ));
  }
  // Stack v0.5.20 (F1): the poll timed out, but media may have arrived
  // late (a file rides ~20 s after the text, or as a file-only message
  // the detector missed) — one sweep over this turn's window before
  // stamping Error. When media is found the turn is Done with it
  // (empty text + media is valid), not Error.
  // Stack v0.5.21 (F3): VERIFIED — this sweep uses the poller's live
  // connection, which is exactly the one that breaks (Broken pipe)
  // when the gateway drops. When its fetch fails, retry ONCE on a
  // fresh connection instead of silently returning empty.
  // Stack v0.5.25 (F6): the timeout sweep is bounded to this turn's
  // prompt — `prompt_seq` is this turn's own prompt when the poller
  // located it (None = the prompt was never found, old behaviour).
  // Stack v0.5.35 (R14): P2 added a skip_media parameter to the sweep
  // fns but missed these two timeout-sweep call sites (compile error
  // E0061). The timeout sweep has no anchor message — it hunts media
  // the poller never captured — so the skip set is empty, preserving
  // the pre-P2 behaviour exactly for this path.
  let empty_skip_media: std::collections::HashSet<String> = std::collections::HashSet::new();
  let mut late_sweep = sweep_late_side_chat_media_with_conn(
    conn,
    client,
    cookie_header,
    session_id,
    baseline.max_seq,
    prompt_seq,
    &empty_skip_media,
    &log_ctx,
  )
  .await;
  if late_sweep.fetch_failed {
    let retry_sweep = sweep_late_side_chat_media(
      proxy_url,
      cookie_header,
      session_id,
      baseline.max_seq,
      prompt_seq,
      &empty_skip_media,
      log_ctx.clone(),
    )
    .await;
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] late sweep retry: {} (sid={})",
      if retry_sweep.fetch_failed {
        "failed"
      } else {
        "ok"
      },
      log_ctx.sid8
    ));
    if !retry_sweep.media.is_empty() || !retry_sweep.texts.is_empty() {
      late_sweep = retry_sweep;
    }
  }
  // Stack v0.5.22 (F2): the timeout sweep also returns late TEXTS —
  // a text that arrived too late for the poll becomes a follow-up
  // bubble instead of being dropped with the Error. Deduped against
  // the main (last) text, capped at 9.
  if !late_sweep.media.is_empty() || !late_sweep.texts.is_empty() {
    let mut extra_bubbles: Vec<ProtocolReplyBubble> = Vec::new();
    for t in late_sweep.texts.iter() {
      if extra_bubbles.len() >= 9 {
        break;
      }
      let tt = t.trim().to_string();
      // Stack v0.5.23 (F5): dedup against the fallback's extra texts
      // too — `last_extra_texts` already holds this turn's bubbles
      // (:5388); without this a late text that IS a turn bubble is
      // re-sent as a timeout-sweep bubble.
      if tt.is_empty()
        || tt == last_text.trim()
        || last_extra_texts.iter().any(|e| e.trim() == tt)
      {
        continue;
      }
      if extra_bubbles.iter().any(|b: &ProtocolReplyBubble| b.text == tt) {
        continue;
      }
      // Stack v0.5.23 (F5): bubble source marker — which path sent
      // this bubble, so the next Diagnosis log shows the path of a
      // duplicate directly instead of by guessing.
      let snip: String = tt.chars().take(40).collect();
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] bubble source=timeout-sweep text=\"{snip}\""
      ));
      extra_bubbles.push(ProtocolReplyBubble {
        text: tt,
        media: Vec::new(),
      });
    }
    return ProtocolOutcome::Ok(ProtocolReply {
      text: last_text,
      media: late_sweep.media,
      thread_url: Some(thread_url),
      baseline_seq: Some(baseline.max_seq),
      sent_id: sent_id.clone(),
      prompt_seq,
      extra_bubbles,
      activity_result: tool_result.clone(),
    });
  }
  crate::diag_log::diag_log(&format!("[muse-sidechat] poll timeout: {diag}"));
  // Stack v0.5.20 (A3): embed this turn's baseline seq + sent id in
  // the poll sentinel so the retry path can re-poll the SAME turn
  // (same baseline + sentId, no new send) instead of re-sending a new
  // prompt that would swallow the file into a new baseline.
  let mut reason = format!(
    "__STACK_ERR_MUSE_SIDECHAT_POLL__||baseline_seq={}",
    baseline.max_seq
  );
  if let Some(s) = &sent_id {
    reason.push_str(&format!("||sent_id={s}"));
  }
  // Stack v0.5.21 (F2): embed the prompt seq too, so the retry re-poll
  // can anchor to it even when the prompt was only found via the
  // seq fallback (no sent_id was ever captured).
  if let Some(ps) = prompt_seq {
    reason.push_str(&format!("||prompt_seq={ps}"));
  }
  reason.push_str(&format!(
    "||{diag} — Muse side-chat reply did not appear in chat history in time."
  ));
  ProtocolOutcome::FallbackWebView(reason)
}

/// Stack v0.5.12 (P1-4): one-shot re-poll of a side chat's history for
/// the reply to a known user message — the mobile "Sinkronkan balasan"
/// path. Connects fresh, fetches chat.history once, and runs the same
/// muse_detect_reply the live poller uses (prompt = the raw user
/// question, matched as a substring of the stored full prompt). The
/// caller supplies the baseline (history snapshot taken when the turn
/// was sent); a caller that has no baseline passes an empty one, which
/// still excludes nothing — the prompt-anchored search is what keeps
/// old replies out. Returns (text, media) of the found reply, or an
/// error describing why nothing was found. Never logs message content.
pub async fn fetch_muse_side_chat_reply_once(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  session_id: &str,
  user_question: &str,
  baseline: &MuseHistoryBaseline,
  // Stack v0.5.26 (B4): the turn's sent message id from the thread
  // binding, when the caller stored it. The id-anchor pass of
  // muse_detect_reply was dead in Sync (sent_id=None) — with it, the
  // reply is anchored to this turn's prompt instead of the lag
  // fallback's newest-unseen guess.
  sent_id: Option<&str>,
  // Stack v0.5.35 (R4): identities already attached to this message — the
  // re-poll skips re-downloading them (Sync used to re-fetch every file).
  skip_media: &std::collections::HashSet<String>,
  // Stack v0.5.14 (P0-5): logging context (sid prefix + group/member);
  // when the caller does not know the group, pass sid_only().
  log_ctx: MusePollLogCtx,
) -> Result<(String, Vec<GroupMediaAttachment>), String> {
  if cookie_header.trim().is_empty() {
    return Err("Missing Muse login cookies".to_string());
  }
  let sid = session_id.trim();
  if sid.is_empty() {
    return Err(crate::ui_strings::tr("Missing Muse side-chat session id"));
  }
  let client = build_protocol_http_client(proxy_url, 30)
    .map_err(|e| crate::ui_strings::tr_fmt("Failed to build Muse HTTP client: {}", &[&e.to_string()]))?;
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return Err(m),
    ProtocolOutcome::FallbackWebView(m) => return Err(m),
    ProtocolOutcome::NeedsApproval { .. } => {
      return Err(crate::ui_strings::tr("Muse side chat needs approval"));
    }
  };
  // Stack v0.5.26 (E5): one history fetch is too brittle for Sync — a
  // single 502/timeout made the user tap again. Retry up to 3 attempts
  // with a short backoff; the pre-checks above (empty cookie/session)
  // already failed fast, so what is left here is genuinely transient.
  let mut history_attempts = 0usize;
  let (_status, msgs) = loop {
    match fetch_muse_chat_history(&mut conn, sid, Some("re-poll"), &log_ctx).await {
      Ok(found) => break found,
      Err(e) => {
        history_attempts += 1;
        if history_attempts >= 3 {
          return Err(e.to_string());
        }
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] sync history fetch failed (attempt {history_attempts}/3), retrying: {e}"
        ));
        tokio::time::sleep(Duration::from_millis(500 * history_attempts as u64)).await;
      }
    }
  };
  let (prompt_idx, arm) = muse_find_prompt_idx(&msgs, user_question, true);
  // Stack v0.5.90: Sync must not stay blind to a reply that already
  // exists after the prompt but sits at/below the stored baseline
  // (the approval-resume baseline used to swallow the final reply,
  // and the stored seq then hid it from every later Sync). When the
  // strict detect finds nothing, retry once with the baseline
  // truncated at the prompt anchor.
  let mut effective_baseline;
  let baseline = match muse_detect_reply(&msgs, baseline, user_question, true, sent_id) {
    Some(_) => baseline,
    None
      if muse_existing_done_reply_idx(&msgs, user_question, true).is_some()
        && prompt_idx.is_some() =>
    {
      let anchor_seq = msgs[prompt_idx.unwrap()].seq;
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] sync guard: done reply already after prompt, baseline truncated to prompt seq={anchor_seq}"
      ));
      effective_baseline = MuseHistoryBaseline::from_max_seq(anchor_seq);
      &effective_baseline
    }
    None => baseline,
  };
  let Some(idx) = muse_detect_reply(&msgs, baseline, user_question, true, sent_id) else {
    // Stack v0.5.13 (P0-7): an empty history is a different failure from
    // a history that has the prompt but no reply — say which one it is.
    // Stack v0.5.14 (P0-5): log the anchor + user snippets so a failed
    // re-poll is diagnosable from the phone log alone.
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] re-poll no reply sid={} prompt_found={} arm={} user=[{}]",
      log_ctx.sid8,
      if prompt_idx.is_some() { "ya" } else { "tidak" },
      arm,
      muse_user_snippets(&msgs),
    ));
    if msgs.is_empty() {
      return Err(crate::ui_strings::tr("No messages found in the side chat history yet"));
    }
    return Err(crate::ui_strings::tr("No reply to this message found in the side chat yet"));
  };
  let m = &msgs[idx];
  // Stack v0.5.37 (M63): Sync collects ONLY this reply. The H2
  // "all new assistant messages" window used the thread binding's
  // baseline, which is stale when the turn being synced failed (the
  // binding still holds the previous turn's baseline), so an older
  // turn's reply passed the seq guard and its media landed on this
  // message (the 6-video bubble: 3 old + 3 new). Scope the window to
  // messages at/after this turn's prompt; when the prompt cannot be
  // found, fall back to the detected reply's index, so the expansion
  // never reaches back before the reply itself. The turn/poller path
  // is untouched — this function serves Sync only.
  let sync_floor_idx = prompt_idx.unwrap_or(idx);
  // Stack v0.5.18 (H2): media from ALL new assistant messages, not
  // just the detected reply — scoped by the M63 floor above.
  let mut all_parts = m.parts.clone();
  for p in muse_collect_new_assistant_parts_from(&msgs, baseline, sync_floor_idx) {
    if !all_parts
      .iter()
      .any(|b| muse_media_part_key(b) == muse_media_part_key(&p))
    {
      all_parts.push(p);
    }
  }
  let mut media = Vec::new();
  if all_parts.is_empty() {
    // Stack v0.5.20 (F6): the reply carried no parts at all.
    crate::diag_log::diag_log("[muse-sidechat] no parts to extract for this reply");
  } else {
    media = extract_muse_media_from_parts(&mut conn, &client, cookie_header, &all_parts, skip_media).await;
    // Stack v0.5.20 (F6): how much the extractor actually found.
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] extracted {} media from {} parts",
      media.len(),
      all_parts.len()
    ));
  }
  // Stack v0.5.23 (F1): daemon-ref markdown images are resolved over
  // /fs/raw; the returned text has its placeholders stripped only
  // when EVERY daemon target resolved (a failed download keeps its
  // text).
  let md_raw = crate::protocol_client::extract_markdown_media(&m.text);
  let daemon_targets: Vec<String> = md_raw
    .iter()
    .filter(|i| crate::protocol_client::muse_is_daemon_ref_str(&i.url))
    .map(|i| i.url.clone())
    .collect();
  let (md_items, md_resolved) =
    muse_resolve_daemon_markdown_media(&mut conn, md_raw).await;
  for item in md_items {
    if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
      media.push(item);
    }
  }
  let all_resolved = !daemon_targets.is_empty()
    && daemon_targets.iter().all(|t| md_resolved.contains(t));
  let clean_text = if all_resolved {
    strip_muse_sandbox_markdown_placeholders(&m.text)
  } else {
    m.text.clone()
  };
  // Stack v0.5.20 (F2): plain URLs in ALL new assistant texts become
  // file links — not only the detected reply's text. Scoped by the
  // M63 floor (same stale-baseline over-collection as the parts).
  let extra_texts = muse_collect_new_assistant_texts_from(&msgs, baseline, sync_floor_idx);
  let mut plain_added = 0usize;
  for text in std::iter::once(m.text.as_str()).chain(extra_texts.iter().map(|s| s.as_str())) {
    for item in extract_plain_url_media(text) {
      if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
        media.push(item);
        plain_added += 1;
      }
    }
  }
  // Stack v0.5.20 (F6): plain-URL file links attached from text.
  crate::diag_log::diag_log(&format!(
    "[muse-sidechat] plain URLs in reply text: {plain_added}"
  ));
  Ok((clean_text, media))
}

/// Stack v0.5.20 (A3): re-poll a side chat for the reply to an ALREADY
/// SENT prompt — same baseline + sent id, no new send. The retry path
/// calls this first; only when the RPC send itself failed (or the
/// re-poll finds nothing after a fresh 240 s deadline) does the retry
/// fall back to re-sending a new prompt. Reuses
/// poll_muse_side_chat_reply with stream_sid 0 (no stream drain —
/// there is no stream POST of its own, same as the approval-resume
/// path). The poll loop re-captures sent_id from the prompt message in
/// history, so no sent id needs threading here.
pub async fn repoll_muse_side_chat_reply(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  session_id: &str,
  baseline: &MuseHistoryBaseline,
  prompt_text: &str,
  // Stack v0.5.21 (F2): prompt seq stored on the thread binding, when
  // an earlier turn located it — the poller anchors to it directly.
  known_prompt_seq: Option<i64>,
  // Stack v0.5.24 (F7): the retried turn's TOTAL attachment size,
  // threaded from the retry caller in session_manager.rs — the deadline
  // is 600 s when the original turn carried >= 10 MB, else 240 s.
  has_large_attachment: bool,
  log_ctx: MusePollLogCtx,
) -> ProtocolOutcome<ProtocolReply> {
  if cookie_header.trim().is_empty() {
    return ProtocolOutcome::NeedsAuth("Missing Muse login cookies".to_string());
  }
  let sid = session_id.trim();
  if sid.is_empty() {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Missing Muse side-chat session id"));
  }
  let client = match build_protocol_http_client(proxy_url, 30) {
    Ok(c) => c,
    Err(e) => {
      return ProtocolOutcome::FallbackWebView(format!(
        "Failed to build Muse HTTP client: {e}"
      ))
    }
  };
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return ProtocolOutcome::NeedsAuth(m),
    ProtocolOutcome::FallbackWebView(m) => return ProtocolOutcome::FallbackWebView(m),
    ProtocolOutcome::NeedsApproval { .. } => {
      return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Muse side chat needs approval"));
    }
  };
  let started_at = tokio::time::Instant::now();
  let progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>> = None;
  // Stack v0.5.24 (F7): the deadline follows the retried turn's
  // attachment size (threaded from the retry caller in
  // session_manager.rs) — 600 s when the original turn carried
  // >= 10 MB, else the unchanged 240 s.
  poll_muse_side_chat_reply(
    &mut conn,
    &client,
    cookie_header,
    proxy_url,
    sid,
    baseline,
    prompt_text,
    known_prompt_seq,
    &progress_tx,
    started_at + Duration::from_secs(muse_poll_deadline_secs(has_large_attachment)),
    0,
    log_ctx,
  )
  .await
}

/// Stack v0.5.22 (F2): the result of a late sweep — media AND late
/// texts. The texts are the new assistant messages' texts after the
/// baseline, deduped, in chronological order; the caller sends each
/// one it has not already delivered as a follow-up bubble.
/// `fetch_failed` tells the caller whether the history fetch itself
/// failed (Stack v0.5.21 F3: the timeout path retries once on a fresh
/// connection in that case, instead of silently returning empty).
pub struct LateSweepResult {
  pub media: Vec<GroupMediaAttachment>,
  pub texts: Vec<String>,
  pub fetch_failed: bool,
  /// Stack v0.5.91: a tool/browser task in this round is still
  /// active — the caller keeps sweeping (the final reply has not
  /// landed yet).
  pub tool_active: bool,
  /// Stack v0.5.92: terminal browser result proven in this round's
  /// window, for the persistent final-bubble label.
  pub activity_result: Option<String>,
}

/// Stack v0.5.25 (F6): the sweep window for ONE round — the messages
/// of this turn's prompt only. `stop_seq` is this turn's prompt seq:
/// keep messages with a real seq AFTER it, and stop at the first user
/// message after it (the next prompt — the F8 stop-at-next-prompt
/// rule, applied to the sweep instead of the poller). Messages at or
/// before the prompt belong to older rounds and are dropped, so a
/// late sweep can no longer drag an old reply — or an old image —
/// into a new round. The scan is chronological (seq-sorted when real
/// seqs exist, else array order), mirroring `muse_detect_reply`.
/// NOTE on the boundary: the stop is at a user message with seq
/// STRICTLY greater than `stop_seq` — the turn's own prompt sits at
/// seq == stop_seq inside the window, and stopping there would
/// collect nothing.
/// Stack v0.5.26 (C3): when the stop is unknown (None, non-positive,
/// or fewer than two real seqs so the boundary cannot be located) the
/// sweep NO LONGER returns everything unbounded — that is exactly how
/// a stale round's image landed in the poetry round (HP 20:07 WIB).
/// Instead it falls back to the baseline: keep real-seq messages after
/// `baseline_seq`, skipping the first user message (this round's own
/// prompt) and stopping at the next user message after that. When even
/// the baseline is unknown (<= 0) there is nothing safe to anchor on,
/// so the sweep collects nothing at all. Pure, so the harness can test
/// it; the wrapper logs whenever this fallback runs.
fn muse_sweep_round_msgs(
  msgs: &[MuseHistoryMessage],
  stop_seq: Option<i64>,
  baseline_seq: i64,
) -> Vec<MuseHistoryMessage> {
  let Some(stop) = stop_seq.filter(|s| *s > 0) else {
    return muse_sweep_round_msgs_fallback(msgs, baseline_seq);
  };
  if msgs.iter().filter(|m| m.seq_real).count() < 2 {
    return muse_sweep_round_msgs_fallback(msgs, baseline_seq);
  }
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  let mut out: Vec<MuseHistoryMessage> = Vec::new();
  for &i in &chrono {
    let m = &msgs[i];
    // A message without a real seq cannot be placed against the
    // boundary — leave it out of the bounded window (the sweep is
    // best-effort; the poller already delivered this round's reply).
    if !m.seq_real {
      continue;
    }
    if m.seq <= stop {
      continue;
    }
    // The next user message is the next prompt: stop here.
    if m.is_user {
      break;
    }
    out.push(m.clone());
  }
  out
}

/// Stack v0.5.26 (C3): the bounded fallback for `muse_sweep_round_msgs`
/// when the prompt seq is unknown. Anchored on the baseline only: the
/// first user message after the baseline is this round's own prompt
/// (skipped, not collected), the second user message is the next
/// round's prompt (stop here). Real seqs only; no baseline means no
/// sweep at all.
fn muse_sweep_round_msgs_fallback(
  msgs: &[MuseHistoryMessage],
  baseline_seq: i64,
) -> Vec<MuseHistoryMessage> {
  if baseline_seq <= 0 {
    return Vec::new();
  }
  let mut chrono: Vec<usize> = (0..msgs.len()).collect();
  chrono.sort_by_key(|&i| (msgs[i].seq, i as i64));
  let mut out: Vec<MuseHistoryMessage> = Vec::new();
  let mut seen_prompt = false;
  for &i in &chrono {
    let m = &msgs[i];
    if !m.seq_real || m.seq <= baseline_seq {
      continue;
    }
    if m.is_user {
      if !seen_prompt {
        // This round's own prompt — skip it, keep collecting its reply.
        seen_prompt = true;
        continue;
      }
      // The next round's prompt — stop here.
      break;
    }
    out.push(m.clone());
  }
  out
}

async fn sweep_late_side_chat_media_with_conn(
  conn: &mut MuseNoiseConn,
  client: &reqwest::Client,
  cookie_header: &str,
  session_id: &str,
  baseline_seq: i64,
  stop_seq: Option<i64>,
  skip_media: &std::collections::HashSet<String>,
  log_ctx: &MusePollLogCtx,
) -> LateSweepResult {
  let empty = |fetch_failed: bool| LateSweepResult {
    media: Vec::new(),
    texts: Vec::new(),
    fetch_failed,
    tool_active: false,
    activity_result: None,
  };
  let sid = session_id.trim();
  if sid.is_empty() || cookie_header.trim().is_empty() {
    return empty(false);
  }
  let msgs = match fetch_muse_chat_history_after(conn, sid, baseline_seq, None, log_ctx).await {
    Ok((_status, m)) => m,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] late sweep fetch failed sid={} err={e}",
        log_ctx.sid8
      ));
      return empty(true);
    }
  };
  let baseline = MuseHistoryBaseline::from_max_seq(baseline_seq);
  // Stack v0.5.25 (F6): bound the collection to this round — the
  // collectors below must not see the next prompt's replies, or an
  // older round's messages when the baseline is stale.
  // Stack v0.5.26 (C3): say it out loud when the prompt seq is
  // unknown and the baseline fallback runs — that is the case most
  // likely to sweep the wrong round, and it used to be silent.
  if stop_seq.map(|s| s <= 0).unwrap_or(true) {
    crate::diag_log::diag_log(&format!(
      "[muse-sidechat] late sweep: stop_seq unknown, baseline fallback active baseline_seq={baseline_seq} (sid={})",
      log_ctx.sid8
    ));
  }
  let msgs = muse_sweep_round_msgs(&msgs, stop_seq, baseline_seq);
  let parts = muse_collect_new_assistant_parts(&msgs, &baseline);
  // Stack v0.5.26 (B2): dedup WITHIN this sweep batch, by canonical
  // part key — the same file can arrive as two parts with two URL
  // spellings (sandbox:// + metaaivm, same name) and the extractor's
  // attachment guard alone cannot always tell them apart (it needs
  // matching names; the part key needs only the rel path). Without
  // this the sweep attached both twins ("late sweep: 2 media
  // attached from 2 parts").
  let parts = muse_merge_media_parts(Vec::new(), parts);
  let mut texts = muse_collect_new_assistant_texts(&msgs, &baseline);
  let parts_seen = parts.len();
  let mut media = Vec::new();
  if !parts.is_empty() {
    media = extract_muse_media_from_parts(conn, client, cookie_header, &parts, skip_media).await;
  }
  // Stack v0.5.23 (F1): daemon-ref markdown images are resolved over
  // /fs/raw; each late text has its placeholders stripped only when
  // EVERY daemon target in it resolved, so a follow-up bubble shows
  // the image instead of the raw `![...](sandbox://...)` text.
  let mut clean_texts: Vec<String> = Vec::new();
  for text in &texts {
    let md_raw = crate::protocol_client::extract_markdown_media(text);
    let daemon_targets: Vec<String> = md_raw
      .iter()
      .filter(|i| crate::protocol_client::muse_is_daemon_ref_str(&i.url))
      .map(|i| i.url.clone())
      .collect();
    let (md_items, md_resolved) =
      muse_resolve_daemon_markdown_media(conn, md_raw).await;
    for item in md_items {
      if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
        media.push(item);
      }
    }
    for item in extract_plain_url_media(text) {
      if !muse_attachment_is_duplicate(&media, &item.kind, &item.url, item.name.as_deref(), item.origin_url.as_deref()) {
        media.push(item);
      }
    }
    let all_resolved = !daemon_targets.is_empty()
      && daemon_targets.iter().all(|t| md_resolved.contains(t));
    if all_resolved {
      clean_texts.push(strip_muse_sandbox_markdown_placeholders(text));
    } else {
      clean_texts.push(text.clone());
    }
  }
  texts = clean_texts;
  crate::diag_log::diag_log(&format!(
    "[muse-sidechat] late sweep: {} media attached from {} parts, {} texts stop_seq={} (sid={})",
    media.len(),
    parts_seen,
    texts.len(),
    stop_seq.map(|s| s.to_string()).unwrap_or_else(|| "-".to_string()),
    log_ctx.sid8
  ));
  LateSweepResult {
    media,
    texts,
    fetch_failed: false,
    tool_active: muse_should_hold_for_tool(&msgs, &baseline).is_some(),
    activity_result: muse_latest_tool_activity(&msgs, &baseline)
      .as_ref()
      .and_then(muse_activity_result),
  }
}

/// Stack v0.5.20 (F1): the same sweep over a fresh Noise connection —
/// the delayed post-turn sweep runs as a spawned task with no live
/// connection. Read-only (no send); the caller attaches what it finds.
/// Returns a LateSweepResult like the with-conn variant (Stack 0.5.21 F3).
/// Stack v0.5.25 (F6): `stop_seq` is this turn's prompt seq — the
/// sweep only collects that round's replies (see
/// `muse_sweep_round_msgs`). The session manager passes
/// `Some(prompt_seq)`; None no longer sweeps unbounded (0.5.26 C3) —
/// it falls back to the baseline bound, or collects nothing when even
/// the baseline is unknown.
pub async fn sweep_late_side_chat_media(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  session_id: &str,
  baseline_seq: i64,
  stop_seq: Option<i64>,
  skip_media: &std::collections::HashSet<String>,
  log_ctx: MusePollLogCtx,
) -> LateSweepResult {
  let empty = |fetch_failed: bool| LateSweepResult {
    media: Vec::new(),
    texts: Vec::new(),
    fetch_failed,
    tool_active: false,
    activity_result: None,
  };
  if cookie_header.trim().is_empty() || session_id.trim().is_empty() {
    return empty(false);
  }
  let client = match build_protocol_http_client(proxy_url, 30) {
    Ok(c) => c,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] late sweep client failed sid={} err={e}",
        log_ctx.sid8
      ));
      return empty(true);
    }
  };
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    _ => {
      crate::diag_log::diag_log(&format!(
        "[muse-sidechat] late sweep connect failed sid={}",
        log_ctx.sid8
      ));
      return empty(true);
    }
  };
  sweep_late_side_chat_media_with_conn(
    &mut conn,
    &client,
    cookie_header,
    session_id,
    baseline_seq,
    stop_seq,
    skip_media,
    &log_ctx,
  )
  .await
}

/// Stack v0.5.21 (F5): normalize any daemon-path spelling to a
/// relative path (no leading slash), ported verbatim from upstream
/// v0.6.0 (`normalize_muse_daemon_rel_path`). Handles `sandbox://`,
/// http(s) URLs, `/fs/raw/` and `/media/raw/` markers, and the
/// `/home/hatch/` prefix; rejects `..`, empty segments, backslashes
/// and over-long paths.
fn normalize_muse_daemon_rel_path(raw: &str) -> Option<String> {
  let trimmed = raw.trim();
  if trimmed.is_empty()
    || trimmed.len() > 4096
    || trimmed.contains('\\')
    || trimmed.contains('\0')
  {
    return None;
  }
  // Stack v0.5.25 (F2): hybrid `https://muse.ai/sandbox://...` —
  // strip the Muse origin prefix first so the remainder is a bare
  // daemon ref (without this the path below starts with an empty
  // segment and the function returns None). Only the Muse origin is
  // stripped; any other host keeps the old behaviour.
  let trimmed = if let Some(idx) = trimmed.find("sandbox://") {
    let before = trimmed[..idx].trim_end_matches('/');
    if before == "https://muse.ai" || before == "http://muse.ai" {
      &trimmed[idx..]
    } else {
      trimmed
    }
  } else {
    trimmed
  };
  let mut path_str = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
    // Path part of the URL. No `url` crate here (the poller harness
    // has no such dependency) — a manual split is enough for a path.
    let after_scheme = trimmed
      .split_once("://")
      .map(|(_, rest)| rest)
      .unwrap_or(trimmed);
    match after_scheme.find('/') {
      Some(pos) => after_scheme[pos..].to_string(),
      None => return None,
    }
  } else if let Some(rest) = trimmed.strip_prefix("sandbox://") {
    rest.split(['?', '#']).next().unwrap_or(rest).to_string()
  } else {
    trimmed.split(['?', '#']).next().unwrap_or(trimmed).to_string()
  };
  for marker in ["/fs/raw/", "fs/raw/", "/media/raw/", "media/raw/"] {
    if let Some(pos) = path_str.find(marker) {
      path_str = path_str[pos + marker.len()..].to_string();
      break;
    }
  }
  if let Some(rest) = path_str.strip_prefix("/home/hatch/workspace/") {
    path_str = format!("workspace/{rest}");
  } else if let Some(rest) = path_str.strip_prefix("/home/hatch/") {
    path_str = format!("workspace/{}", rest.trim_start_matches('/'));
  }
  let rel = path_str.trim_start_matches('/').to_string();
  if rel.is_empty() || rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
    return None;
  }
  Some(rel)
}

/// Stack v0.5.26 (A6): is this URL on a Muse VM media host
/// (`metaaivm.com` or one of its per-account subdomains)? Pure, so
/// the harness can test it.
pub(crate) fn muse_url_is_metaaivm_host(url: &str) -> bool {
  let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
  let host = after_scheme
    .split('/')
    .next()
    .unwrap_or("")
    .rsplit('@')
    .next()
    .unwrap_or("");
  let host = host.split(':').next().unwrap_or("");
  host == "metaaivm.com" || host.ends_with(".metaaivm.com")
}

/// Stack v0.5.26 (A6): the daemon rel-path behind a Muse media URL
/// — the route its /fs/raw leg needs. Counts a URL with a
/// `/media/raw/` or `/fs/raw/` marker on any host, a bare
/// `sandbox://` ref (or the hybrid muse.ai form), or a
/// `*.metaaivm.com` URL whose path embeds a `workspace/` rel-path
/// (the marker-less metaaivm shape). Returns None for ordinary web
/// URLs and for metaaivm URLs whose shape is not recognized — the
/// caller logs those explicitly instead of guessing a route.
/// Pure, so the harness can test it.
pub(crate) fn muse_media_url_daemon_rel(url: &str) -> Option<String> {
  let rel = normalize_muse_daemon_rel_path(url)?;
  if url.contains("/media/raw/")
    || url.contains("/fs/raw/")
    || url.contains("sandbox://")
  {
    return Some(rel);
  }
  if muse_url_is_metaaivm_host(url) && rel.starts_with("workspace/") {
    return Some(rel);
  }
  None
}

/// Stack v0.5.21 (F5): percent-encode one path segment (RFC 3986
/// unreserved set), ported from upstream v0.6.0.
fn muse_percent_encode_path_segment(input: &str) -> String {
  let mut out = String::with_capacity(input.len());
  for b in input.as_bytes() {
    match b {
      b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
        out.push(*b as char)
      }
      _ => {
        out.push('%');
        out.push_str(&format!("{b:02X}"));
      }
    }
  }
  out
}

/// Stack v0.5.21 (F5): sniff the MIME type from magic bytes, ported
/// from upstream v0.6.0 (`detect_mime_from_magic`).
fn detect_mime_from_magic(bytes: &[u8]) -> Option<&'static str> {
  if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
    Some("image/png")
  } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
    Some("image/jpeg")
  } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    Some("image/webp")
  } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
    Some("image/gif")
  } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
    Some("video/mp4")
  } else if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
    Some("video/webm")
  } else if bytes.starts_with(b"ID3")
    || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
  {
    Some("audio/mpeg")
  } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
    Some("audio/wav")
  } else if bytes.starts_with(b"OggS") {
    Some("audio/ogg")
  } else if bytes.starts_with(b"%PDF-") {
    Some("application/pdf")
  } else {
    None
  }
}

/// Stack v0.5.21 (F5): pull a daemon path out of a media part — the
/// `path` field (top-level or nested under source/file/asset/data/
/// image/video/document/attachment). Only returns paths that look
/// daemon-related (`sandbox://`, a leading `/`, a `workspace/` prefix,
/// or an `/fs/raw/` / `/media/raw/` marker); a bare filename is not a
/// daemon path and stays skipped, as before.
fn muse_daemon_path_from_part(p: &Value) -> Option<String> {
  let looks_daemon = |s: &str| {
    s.starts_with("sandbox://")
      || s.starts_with('/')
      || s.starts_with("workspace/")
      || s.contains("/fs/raw/")
      || s.contains("/media/raw/")
  };
  if let Some(s) = p
    .get("path")
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty() && looks_daemon(s))
  {
    return Some(s.to_string());
  }
  for key in [
    "source",
    "file",
    "asset",
    "data",
    "image",
    "video",
    "document",
    "attachment",
  ] {
    if let Some(s) = p
      .get(key)
      .and_then(|o| o.get("path"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty() && looks_daemon(s))
    {
      return Some(s.to_string());
    }
  }
  None
}

/// Stack v0.5.11 (item 6): find a media URL in a transcript part,
/// including nested shapes the old extractor missed (`source.url`,
/// `file.url`, `asset.url`, `data.url`).
/// Stack v0.5.17 (d): also `download_url` / `content_url` / `src`,
/// a `data` that IS the URL string, and a `path` that is a `/fs/raw/`
/// path. A bare id in a `url` field is returned as-is — the caller
/// (`extract_muse_media_from_parts`) checks `muse_url_is_fetchable`
/// before treating it as a URL.
fn muse_part_media_url(p: &Value) -> Option<String> {
  let direct = p
    .get("url")
    .or_else(|| p.get("image_url"))
    .or_else(|| p.get("href"))
    .or_else(|| p.get("download_url"))
    .or_else(|| p.get("content_url"))
    .or_else(|| p.get("src"))
    // Stack v0.5.18: more URL spellings seen in the wild (H1e).
    .or_else(|| p.get("link"))
    .or_else(|| p.get("file_url"))
    .or_else(|| p.get("fileUrl"))
    .or_else(|| p.get("downloadUrl"))
    .or_else(|| p.get("uri"))
    .or_else(|| p.get("location"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty());
  if let Some(u) = direct {
    return Some(u.to_string());
  }
  // Stack v0.5.18: muse-cli's media shape carries the canonical
  // download URL under `variants.original` (no top-level `url`/`id`) —
  // the proven "without URL or id" entries (Diagnosis log Grup chat 4,
  // ~35x). Read it before falling through to the id check.
  if let Some(u) = p
    .get("variants")
    .and_then(|v| v.as_object())
    .and_then(|o| o.get("original"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
  {
    return Some(u.to_string());
  }
  for key in [
    "source",
    "file",
    "asset",
    "data",
    "image",
    "video",
    "document",
    "attachment",
  ] {
    if let Some(u) = p
      .get(key)
      .and_then(|o| o.get("url"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      return Some(u.to_string());
    }
  }
  // `data` itself may be the URL string.
  if let Some(u) = p
    .get("data")
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
  {
    return Some(u.to_string());
  }
  // `path` may be a /fs/raw/... path (only absolute paths count —
  // a workspace path such as "workspace/user/files/x.png" is not a
  // downloadable URL and must not be resolved into one).
  if let Some(u) = p
    .get("path")
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| s.starts_with('/'))
  {
    return Some(u.to_string());
  }
  None
}

/// Stack v0.5.11 (item 6): is this part a media attachment? A part
/// typed `image`/`video` always counts; otherwise the URL must look like
/// media (known extension, `/fs/raw/` path, image/video MIME, or an
/// `image_url` field) — a bare `file`/`attachment` part with a document
/// URL does not.
/// Stack v0.5.17 (d): extended for FILES — a part typed
/// `file`/`attachment`/`document`/`resource`, a `resources` entry, or
/// any part carrying a MIME (not just image/video) counts as an
/// attachment of kind "file" instead of being thrown away. A plain
/// hyperlink part (no type, no MIME, no known extension) still does
/// not — it stays an `extra_links` text link on the live path.
fn muse_part_is_media(p: &Value, url: &str) -> bool {
  let ptype = p
    .get("type")
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .to_ascii_lowercase();
  if matches!(
    ptype.as_str(),
    "image" | "video" | "file" | "attachment" | "document" | "resource"
  ) {
    return true;
  }
  if p.get("image_url").is_some() {
    return true;
  }
  // Any declared MIME means an attachment, not a plain hyperlink.
  if p
    .get("mime_type")
    .or_else(|| p.get("content_type"))
    .or_else(|| p.get("mime"))
    .and_then(|v| v.as_str())
    .is_some_and(|m| !m.trim().is_empty())
  {
    return true;
  }
  let url_low = url.to_ascii_lowercase();
  let path = url_low.split(['?', '#']).next().unwrap_or("");
  let has_known_ext = [
    ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".svg", ".avif", ".heic", ".mp4", ".mov",
    ".webm", ".avi", ".mkv", ".m4v", ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx",
    ".zip", ".rar", ".7z", ".txt", ".md", ".csv", ".json",
  ]
  .iter()
  .any(|ext| path.ends_with(ext));
  url.contains("/fs/raw/") || has_known_ext
}

/// Stack v0.5.17 (d): the `GroupMediaAttachment` kind for a part —
/// "image" / "video" / "file". Legacy transcript parts without any
/// kind signal keep the old fallback ("image").
/// Stack v0.5.35 (R4): identity keys for a raw part — kind + normalized
/// file name, plus the exact URL. Used to skip a part already attached.
pub(crate) fn muse_media_identity_keys_from_part(p: &Value) -> Vec<String> {
  let url = muse_part_media_url(p).unwrap_or_default();
  let kind = muse_part_kind(p, &url).to_string();
  muse_media_identity_keys(kind, p.get("name").and_then(|v| v.as_str()), &url)
}

/// Stack v0.5.35 (R4): identity keys for a stored attachment (cached media
/// has url == "", so the file-name key is what matches).
pub(crate) fn muse_media_identity_keys_from_attachment(
  a: &GroupMediaAttachment,
) -> Vec<String> {
  muse_media_identity_keys(a.kind.clone(), a.name.as_deref(), &a.url)
}

fn muse_media_identity_keys(kind: String, name: Option<&str>, url: &str) -> Vec<String> {
  let mut keys: Vec<String> = Vec::new();
  let fname = name
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
    .or_else(|| {
      if url.is_empty() {
        None
      } else {
        crate::protocol_client::media_filename_from_url(url)
      }
    });
  if let Some(fname) = fname {
    let tail = fname
      .rsplit('/')
      .next()
      .unwrap_or(&fname)
      .trim()
      .to_ascii_lowercase();
    if !tail.is_empty() {
      keys.push(format!("{kind}|{tail}"));
    }
  }
  if !url.is_empty() {
    keys.push(format!("url|{url}"));
  }
  keys
}

fn muse_part_kind(p: &Value, url: &str) -> &'static str {
  muse_media_kind_for_parts(
    p.get("type")
      .or_else(|| p.get("kind"))
      .and_then(|v| v.as_str()),
    p.get("mime_type")
      .or_else(|| p.get("content_type"))
      .or_else(|| p.get("mime"))
      .and_then(|v| v.as_str()),
    url,
    "image",
  )
}

/// Stack v0.5.18: does this raw part smell like a media/file entry
/// (so a skip deserves a log line)? A plain {type:"text"} part is not
/// media — skipping it silently is correct.
fn muse_part_looks_like_media(p: &Value) -> bool {
  const MEDIA_TYPES: [&str; 11] = [
    "image", "video", "file", "document", "attachment", "media", "audio", "upload", "image_url",
    "video_url", "file_url",
  ];
  if let Some(t) = p
    .get("type")
    .or_else(|| p.get("kind"))
    .and_then(|v| v.as_str())
  {
    if MEDIA_TYPES.iter().any(|m| t.eq_ignore_ascii_case(m)) {
      return true;
    }
  }
  const MEDIA_KEYS: [&str; 10] = [
    "name", "filename", "mime_type", "content_type", "mime", "variants", "path", "size",
    "byte_len", "file_id",
  ];
  p.as_object()
    .is_some_and(|o| MEDIA_KEYS.iter().any(|k| o.contains_key(*k)))
}

/// Stack v0.5.20 (F3): a plain-link part (an http(s) URL that is NOT a
/// media part) becomes a file attachment instead of being silently
/// skipped. Pure — the extractor calls it in its `!muse_part_is_media`
/// branch. The live path pre-filters parts to media-only, so this only
/// fires on the poll / re-poll path, where a bare Gofile link part
/// otherwise vanished from the group.
fn muse_plain_link_file_attachment(p: &Value) -> Option<GroupMediaAttachment> {
  let raw_url = muse_part_media_url(p)?;
  if !raw_url.starts_with("http://") && !raw_url.starts_with("https://") {
    return None;
  }
  let url = muse_resolve_media_url(&raw_url);
  if muse_part_is_media(p, &url) {
    return None;
  }
  let name = p
    .get("name")
    .or_else(|| p.get("filename"))
    .or_else(|| p.get("title"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|s| s.to_string())
    .unwrap_or_else(|| muse_file_name_from_url(&url));
  Some(GroupMediaAttachment {
    kind: "file".to_string(),
    url,
    mime_type: None,
    name: Some(name),
    cache_file: None,
    origin_url: None,
  })
}

/// Stack v0.5.23 (F1): resolve daemon-ref markdown media
/// (`sandbox://`, `/fs/raw/`, `workspace/...`) over /fs/raw into data
/// URLs the group view can render. Items that are already web URLs
/// pass through unchanged; a daemon target whose download fails is
/// dropped (and logged) — the raw `sandbox://` URL is never attached,
/// the frontend cannot render it. Returns (resolved attachments,
/// resolved targets) — the caller strips only the placeholders that
/// actually resolved.
async fn muse_resolve_daemon_markdown_media(
  conn: &mut MuseNoiseConn,
  items: Vec<GroupMediaAttachment>,
) -> (Vec<GroupMediaAttachment>, Vec<String>) {
  let mut out: Vec<GroupMediaAttachment> = Vec::new();
  let mut resolved: Vec<String> = Vec::new();
  for item in items {
    if !crate::protocol_client::muse_is_daemon_ref_str(&item.url) {
      out.push(item);
      continue;
    }
    // Stack v0.5.26 (B5): per-media timeout — a video needs 60 s
    // per attempt, images/files keep 15 s.
    let dl_timeout = if item.kind == "video" {
      Duration::from_secs(60)
    } else {
      Duration::from_secs(15)
    };
    match conn
      .fetch_daemon_file_bytes_timeout(&item.url, MUSE_DAEMON_DOWNLOAD_MAX_BYTES, dl_timeout)
      .await
    {
      Some((bytes, detected_mime)) => {
        let name = item.name.clone().unwrap_or_else(|| {
          normalize_muse_daemon_rel_path(&item.url)
            .and_then(|rel| rel.rsplit('/').next().map(|f| f.to_string()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "file".to_string())
        });
        let mime = detected_mime
          .or_else(|| item.mime_type.clone())
          .unwrap_or_else(|| muse_mime_for_filename(&name));
        let kind = if mime.starts_with("image/") {
          "image"
        } else if mime.starts_with("video/") {
          "video"
        } else {
          "file"
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let data_url = format!("data:{mime};base64,{encoded}");
        if !out.iter().any(|m| m.url == data_url) {
          out.push(GroupMediaAttachment {
            kind: kind.to_string(),
            url: data_url,
            mime_type: Some(mime),
            name: Some(name),
            cache_file: None,
            origin_url: Some(item.url.clone()),
          });
        }
        resolved.push(item.url.clone());
      }
      None => {
        crate::diag_log::diag_log(&format!(
          "[muse-media] markdown daemon image download failed, skipped url={}",
          item.url
        ));
      }
    }
  }
  (out, resolved)
}

/// Stack v0.5.23 (F4): the display name of a media part
/// (name/filename/title/label, first non-empty).
fn muse_part_name(p: &Value) -> Option<String> {
  p.get("name")
    .or_else(|| p.get("filename"))
    .or_else(|| p.get("title"))
    .or_else(|| p.get("label"))
    .and_then(|v| v.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(|s| s.to_string())
}

/// Stack v0.5.23 (F4): build a data-URL attachment from daemon bytes
/// (shared by the F5 path-only branch and the F4 daemon-URL branch).
fn muse_daemon_bytes_to_attachment(
  bytes: &[u8],
  detected_mime: Option<String>,
  name: String,
  mime_hint: Option<String>,
  // Stack v0.5.31: the daemon ref / URL the bytes were fetched from,
  // kept so a wiped cache file can be rebuilt (origin_url).
  origin_url: Option<String>,
) -> GroupMediaAttachment {
  let mime = detected_mime
    .or(mime_hint)
    .unwrap_or_else(|| muse_mime_for_filename(&name));
  let kind = if mime.starts_with("image/") {
    "image"
  } else if mime.starts_with("video/") {
    "video"
  } else {
    "file"
  };
  let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
  let data_url = format!("data:{mime};base64,{encoded}");
  GroupMediaAttachment {
    kind: kind.to_string(),
    url: data_url,
    mime_type: Some(mime),
    name: Some(name),
    cache_file: None,
    origin_url,
  }
}

/// Extract media attachments from transcript parts (shared by the live
/// message_done handler and the side-chat history poller).
/// Stack v0.5.17 (d): per-kind handling — images are inlined as data
/// URLs when small (same 4 MB cap as before, downscale included);
/// videos are downloaded like images (Stack v0.5.24 F2, 50 MB cap)
/// — and, since Stack v0.5.25 (F4), a Muse media URL (/media/raw/
/// or /fs/raw/) is downloaded over /fs/raw first, because fetching
/// the /media/raw URL directly PROVEN-fails non-2xx on the phone;
/// other FILES are verified with `fetch_media_bytes` (16 MB cap) so
/// the real name/MIME is learned, but the bytes are NEVER inlined as
/// base64 into the store — the group view shows the raw link + name.
/// A download failure never drops the attachment silently: the raw
/// link is kept and the failure is logged (since 0.5.25 F1, with
/// the reason — status / error / length vs cap).
/// Id-only entries are logged ("butuh resolve") and skipped — Muse has
/// no Dot-style `/files/download/{id}` endpoint, so no URL is ever
/// fabricated for them.
async fn extract_muse_media_from_parts(
  // Stack v0.5.21 (F5): the live Noise connection — sandbox://-only
  // parts are downloaded over /fs/raw through it.
  conn: &mut MuseNoiseConn,
  client: &reqwest::Client,
  cookie_header: &str,
  parts: &[Value],
  // Stack v0.5.35 (R4): identities already attached to this message/round
  // — a matching part is skipped BEFORE the network fetch.
  skip_media: &std::collections::HashSet<String>,
) -> Vec<GroupMediaAttachment> {
  let mut out: Vec<GroupMediaAttachment> = Vec::new();
  for (pi, p) in parts.iter().enumerate() {
    // Stack v0.5.20 (F6): log each part's shape (first 32 per call) so
    // the phone log proves what the extractor actually saw.
    if pi < 32 {
      let keys: Vec<&str> = p
        .as_object()
        .map(|o| o.keys().map(|k| k.as_str()).collect())
        .unwrap_or_default();
      // Stack v0.5.24 (F2): print the URL VALUE, not just its
      // presence — the phone log must prove the video host (and
      // whether it needs auth). Truncated to 200 chars.
      let part_url = muse_part_media_url(p).unwrap_or_default();
      let part_url_shown: String = part_url.chars().take(200).collect();
      crate::diag_log::diag_log(&format!(
        "[muse-media] part shape: type={:?} keys={keys:?} url_present={} id_present={} url={part_url_shown}",
        p.get("type").and_then(|v| v.as_str()),
        muse_part_media_url(p).is_some(),
        muse_part_id(p).is_some(),
      ));
    }
    // Stack v0.5.35 (R4): skip a part whose file is already attached.
    // The old guard only rejected it at cache-write time, after the bytes
    // were already on the wire (5x re-download, HP 2026-12-09).
    let part_keys = muse_media_identity_keys_from_part(p);
    if part_keys.iter().any(|k| skip_media.contains(k)) {
      if pi < 32 {
        crate::diag_log::diag_log(&format!(
          "[muse-media] skip known part (already attached): keys={part_keys:?}"
        ));
      }
      continue;
    }
    // Id-only marker from payload.data (see
    // muse_normalize_payload_media_entry).
    if p.get("type").and_then(|v| v.as_str()) == Some("media_unresolved") {
      let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("?");
      crate::diag_log::diag_log(&format!(
        "[muse-media] id-only entry, butuh resolve (id={id}); Muse tidak punya endpoint resolve, media tidak bisa dibaca ke grup"
      ));
      continue;
    }
    // Stack v0.5.18 (F4): inline content part (name + content, no URL
    // and no id) — stage the content as a data URL so the file shows
    // as a card in the group. Capped at 1 MB of content; larger files
    // are logged and skipped (they need a real download URL).
    if p.get("type").and_then(|v| v.as_str()) == Some("media_inline_content") {
      let name = p
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("file")
        .to_string();
      let content = p.get("content").and_then(|v| v.as_str()).unwrap_or("");
      if content.len() > 1024 * 1024 {
        crate::diag_log::diag_log(&format!(
          "[muse-media] inline file too large to stage (name={name}, bytes={}), skipped",
          content.len()
        ));
        continue;
      }
      let mime = p
        .get("mime_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| muse_mime_for_filename(&name));
      let encoded = base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
      let data_url = format!("data:{mime};base64,{encoded}");
      if !out.iter().any(|existing| existing.url == data_url) {
        out.push(GroupMediaAttachment {
          kind: "file".to_string(),
          url: data_url,
          mime_type: Some(mime),
          name: Some(name),
          cache_file: None,
          origin_url: None,
        });
      }
      continue;
    }
    let Some(raw_url) = muse_part_media_url(p) else {
      // Stack v0.5.21 (F5): a part with no URL and no id may still
      // carry a daemon path (sandbox://-only media, e.g. a generated
      // image) — download it over /fs/raw instead of skipping it.
      // A failed download changes nothing: the part is skipped
      // exactly as before.
      if let Some(daemon_path) = muse_daemon_path_from_part(p) {
        // Stack v0.5.26 (B5): per-media timeout — the part's declared
        // kind decides before the download (a video path gets 60 s,
        // anything else 15 s); the kind is re-derived from the
        // downloaded bytes below.
        let dl_timeout = if muse_part_kind(p, &daemon_path) == "video" {
          Duration::from_secs(60)
        } else {
          Duration::from_secs(15)
        };
        if let Some((bytes, detected_mime)) = conn
          .fetch_daemon_file_bytes_timeout(
            &daemon_path,
            MUSE_DAEMON_DOWNLOAD_MAX_BYTES,
            dl_timeout,
          )
          .await
        {
          let name = p
            .get("name")
            .or_else(|| p.get("filename"))
            .or_else(|| p.get("title"))
            .or_else(|| p.get("label"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
              normalize_muse_daemon_rel_path(&daemon_path)
                .and_then(|rel| {
                  rel
                    .rsplit('/')
                    .next()
                    .map(|f| f.to_string())
                })
                .unwrap_or_else(|| "file".to_string())
            });
          let mime = detected_mime
            .or_else(|| {
              p.get("mime_type")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
            })
            .unwrap_or_else(|| muse_mime_for_filename(&name));
          let kind = if mime.starts_with("image/") {
            "image"
          } else if mime.starts_with("video/") {
            "video"
          } else {
            "file"
          };
          let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
          let data_url = format!("data:{mime};base64,{encoded}");
          // Stack v0.5.25 (F3): dedup by file identity, not only by
          // exact URL — the same file can also arrive as a twin part
          // with a different URL spelling in this same call.
          if !muse_attachment_is_duplicate(&out, kind, &data_url, Some(&name), Some(&daemon_path)) {
            out.push(GroupMediaAttachment {
              kind: kind.to_string(),
              url: data_url,
              mime_type: Some(mime),
              name: Some(name),
              cache_file: None,
              origin_url: Some(daemon_path.clone()),
            });
          }
          continue;
        }
        crate::diag_log::diag_log(&format!(
          "[muse-media] daemon path download failed, skipped path={daemon_path}"
        ));
      }
      if let Some(id) = muse_part_id(p) {
        crate::diag_log::diag_log(&format!(
          "[muse-media] id-only entry, butuh resolve (id={id}); Muse tidak punya endpoint resolve, media tidak bisa dibaca ke grup"
        ));
      } else if muse_part_looks_like_media(p) {
        // Stack v0.5.18: a file-looking part with no URL and no id —
        // log its keys (a plain {type:"text"} part skips silently).
        let keys: Vec<&str> = p
          .as_object()
          .map(|o| o.keys().map(|k| k.as_str()).collect())
          .unwrap_or_default();
        crate::diag_log::diag_log(&format!(
          "[muse-media] part has no URL and no id, skipped keys={keys:?}",
        ));
      }
      continue;
    };
    // Stack v0.5.23 (F4): the "URL" is really a daemon ref — e.g.
    // `variants.original = sandbox://workspace/...` (the proven phone
    // bug). The old code treated any string containing '/' as
    // fetchable and let `muse_resolve_media_url` fabricate
    // `{MUSE_ORIGIN}/sandbox://...`, so the download failed and
    // /fs/raw was never tried. Route daemon refs to /fs/raw FIRST; a
    // failed download skips the part (logged) instead of fabricating
    // a garbage URL. http(s)/data: URLs never reach this branch (the
    // daemon-ref predicate excludes them).
    // Stack v0.5.26 (B5): per-media timeout — a video ref gets 60 s
    // per attempt, anything else 15 s (kind from the part's declared
    // type / MIME / extension).
    if crate::protocol_client::muse_is_daemon_ref_str(&raw_url) {
      let dl_timeout = if muse_part_kind(p, &raw_url) == "video" {
        Duration::from_secs(60)
      } else {
        Duration::from_secs(15)
      };
      match conn
        .fetch_daemon_file_bytes_timeout(
          &raw_url,
          MUSE_DAEMON_DOWNLOAD_MAX_BYTES,
          dl_timeout,
        )
        .await
      {
        Some((bytes, detected_mime)) => {
          let name = muse_part_name(p).unwrap_or_else(|| {
            normalize_muse_daemon_rel_path(&raw_url)
              .and_then(|rel| rel.rsplit('/').next().map(|f| f.to_string()))
              .filter(|s| !s.is_empty())
              .unwrap_or_else(|| "file".to_string())
          });
          let mime_hint = p
            .get("mime_type")
            .or_else(|| p.get("content_type"))
            .or_else(|| p.get("mime"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
          let att =
            muse_daemon_bytes_to_attachment(
              &bytes,
              detected_mime,
              name,
              mime_hint,
              Some(raw_url.clone()),
            );
          // Stack v0.5.25 (F3): dedup by file identity, not only by
          // exact URL — the same file can also arrive as a twin part
          // with a different URL spelling in this same call.
          if !muse_attachment_is_duplicate(&out, &att.kind, &att.url, att.name.as_deref(), att.origin_url.as_deref()) {
            out.push(att);
          }
        }
        None => {
          crate::diag_log::diag_log(&format!(
            "[muse-media] daemon url download failed, skipped url={raw_url}"
          ));
        }
      }
      continue;
    }
    if !muse_url_is_fetchable(&raw_url) {
      // A "url" that is really a bare id — same treatment, no
      // fabricated URL.
      let id = muse_part_id(p).unwrap_or_else(|| raw_url.trim().to_string());
      crate::diag_log::diag_log(&format!(
        "[muse-media] id-only entry, butuh resolve (id={id}); Muse tidak punya endpoint resolve, media tidak bisa dibaca ke grup"
      ));
      continue;
    }
    let url = muse_resolve_media_url(&raw_url);
    if !muse_part_is_media(p, &url) {
      // Stack v0.5.20 (F3): a plain-link part becomes a file
      // attachment (name from the part or the URL) instead of being
      // silently skipped — the Gofile link the model sent as a bare
      // link part otherwise vanished from the group.
      if let Some(att) = muse_plain_link_file_attachment(p) {
        // Stack v0.5.25 (F3): same identity guard as the media
        // branches (a plain link carries no file identity, so this
        // still reduces to the exact-URL check for it).
        if !muse_attachment_is_duplicate(&out, &att.kind, &att.url, att.name.as_deref(), att.origin_url.as_deref()) {
          out.push(att);
        }
        continue;
      }
      // Stack v0.5.18: log the skip when the part smells like media
      // (a plain link part is a candidate for the F5 plain-URL path).
      if muse_part_looks_like_media(p) {
        let keys: Vec<&str> = p
          .as_object()
          .map(|o| o.keys().map(|k| k.as_str()).collect())
          .unwrap_or_default();
        crate::diag_log::diag_log(&format!(
          "[muse-media] part is not media, skipped type={:?} keys={keys:?} url={url}",
          p.get("type").and_then(|v| v.as_str()),
        ));
      }
      continue;
    }
    // Stack v0.5.26 (A6): a metaaivm URL whose shape the /fs/raw
    // router does not recognize gets one explicit log line instead
    // of failing silently downstream — direct HTTP is still tried
    // below, and its F1 line records the outcome.
    if muse_url_is_metaaivm_host(&url) && muse_media_url_daemon_rel(&url).is_none() {
      crate::diag_log::diag_log(&format!(
        "[muse-media] bentuk URL metaaivm tak dikenali (tanpa pola workspace), coba direct HTTP: {url}"
      ));
    }
    let kind = muse_part_kind(p, &url);
    let mut name = p
      .get("name")
      .or_else(|| p.get("filename"))
      .or_else(|| p.get("title"))
      .or_else(|| p.get("label"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(|s| s.to_string());
    let mut mime = p
      .get("mime_type")
      .or_else(|| p.get("content_type"))
      .or_else(|| p.get("mime"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(|s| s.to_string());
    let final_url = if kind == "image" {
      let fallback = mime.clone().unwrap_or_else(|| "image/png".to_string());
      // Stack v0.5.26 (A6): the same /fs/raw-first leg as video —
      // a Muse media URL (metaaivm /media/raw/, or a marker-less
      // metaaivm URL with a workspace path) is downloaded over
      // /fs/raw before direct HTTP, because fetching it directly
      // PROVEN-fails DNS on the phone (same cause as video in
      // 0.5.25 F4). 15 s per attempt, 4 MB cap, like the direct leg
      // below (an oversize image falls through to the direct leg,
      // which downscales).
      let daemon_image = if muse_media_url_daemon_rel(&url).is_some() {
        match conn
          .fetch_daemon_file_bytes(&url, 4 * 1024 * 1024)
          .await
        {
          Some((bytes, detected_mime)) => {
            let iname = name.clone().unwrap_or_else(|| {
              normalize_muse_daemon_rel_path(&url)
                .and_then(|rel| rel.rsplit('/').next().map(|f| f.to_string()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "image.png".to_string())
            });
            let att =
              muse_daemon_bytes_to_attachment(&bytes, detected_mime, iname, mime.clone(), None);
            mime = att.mime_type.clone();
            Some(att.url)
          }
          None => {
            crate::diag_log::diag_log(&format!(
              "[muse-media] gambar /fs/raw download failed, trying direct HTTP: {url}"
            ));
            None
          }
        }
      } else {
        None
      };
      match daemon_image {
        Some(data_url) => data_url,
        None => match fetch_media_as_data_url(client, cookie_header, &url, &fallback, 4 * 1024 * 1024).await
        {
          Some(data_url) => data_url,
          None => {
            // Stack v0.5.25 (F1): the reason (status / error / length
            // vs cap) is in the download-failed line the fetcher just
            // logged above — this line only records the fallback.
            crate::diag_log::diag_log(&format!(
              "[muse-media] gambar tidak bisa diunduh, tautan mentah dipertahankan (alasan di log di atas): {url}"
            ));
            url.clone()
          }
        },
      }
    } else if kind == "video" {
      // Stack v0.5.24 (F2): download the video like an image — the
      // webview fetches a raw URL WITHOUT the login cookie, so an
      // auth-gated Muse media URL plays as 0:00 + broken icon.
      // Cap 50 MB (MUSE_DAEMON_DOWNLOAD_MAX_BYTES), not the 4 MB
      // image cap. On failure, log the reason + URL and fall back to
      // the raw URL (old behaviour). The attachment keeps the part's
      // name, and the data URL is deterministic for the same bytes,
      // so turn-vs-sweep dedup by URL/name (F3) still matches.
      // Caveat (resolved in v0.5.24): the declared-length gate in
      // `fetch_media_as_data_url` (protocol_client.rs) used to refuse
      // anything over 16 MB; it now follows the caller's cap (floored
      // at 16 MB), so this 50 MB call really can download up to 50 MB.
      // Stack v0.5.25 (F4): a Muse media URL (/media/raw/ or
      // /fs/raw/ on any host) is downloaded over /fs/raw FIRST —
      // fetching the /media/raw URL directly PROVEN-fails non-2xx
      // (phone log 19:31:17 WIB), and the raw-URL fallback cannot
      // play in the webview. /fs/raw is the route proven for markdown
      // images in 0.5.23; for video it is still UNPROVEN on the phone
      // until the next test — the per-attempt /fs/raw log lines
      // prove which leg failed. Only when /fs/raw fails do we try
      // the direct HTTP download, and only when that fails too do we
      // keep the raw URL.
      // Stack v0.5.26 (A6/B5): the /fs/raw leg now also covers a
      // marker-less metaaivm URL whose path embeds a workspace
      // rel-path (muse_media_url_daemon_rel), and runs with a 60 s
      // per-attempt timeout — a multi-MB video cannot finish inside
      // the 15 s that is fine for images.
      let fallback = mime.clone().unwrap_or_else(|| "video/mp4".to_string());
      let daemon_video =
        if muse_media_url_daemon_rel(&url).is_some() {
          match conn
            .fetch_daemon_file_bytes_timeout(
              &url,
              MUSE_DAEMON_DOWNLOAD_MAX_BYTES,
              Duration::from_secs(60),
            )
            .await
          {
            Some((bytes, detected_mime)) => {
              let vname = name.clone().unwrap_or_else(|| {
                normalize_muse_daemon_rel_path(&url)
                  .and_then(|rel| rel.rsplit('/').next().map(|f| f.to_string()))
                  .filter(|s| !s.is_empty())
                  .unwrap_or_else(|| "video.mp4".to_string())
              });
              let att =
                muse_daemon_bytes_to_attachment(&bytes, detected_mime, vname, mime.clone(), None);
              // Stack v0.5.31 (builder fix): ahli menambah argumen ke-5
              // origin_url tapi lupa 2 call site ini — diisi None seperti
              // cabang gambar di :8338 (attachment di sini sementara;
              // hanya att.url + att.mime_type yang dipakai).
              mime = att.mime_type.clone();
              Some(att.url)
            }
            None => {
              crate::diag_log::diag_log(&format!(
                "[muse-media] video /fs/raw download failed, trying direct HTTP: {url}"
              ));
              None
            }
          }
        } else {
          None
        };
      match daemon_video {
        Some(data_url) => data_url,
        None => match fetch_media_as_data_url(
          client,
          cookie_header,
          &url,
          &fallback,
          MUSE_DAEMON_DOWNLOAD_MAX_BYTES,
        )
        .await
        {
          Some(data_url) => data_url,
          None => {
            // Stack v0.5.25 (F1): the three lumped causes are gone —
            // the fetcher just logged the actual reason above.
            crate::diag_log::diag_log(&format!(
              "[muse-media] video tidak bisa diunduh, fallback URL mentah (alasan di log di atas): {url}"
            ));
            url.clone()
          }
        },
      }
    } else {
      // Stack v0.5.26 (A6): a Muse media URL is downloaded over
      // /fs/raw FIRST and staged as a data URL — the same leg as
      // video — so the file card opens in the group instead of
      // pointing at a metaaivm URL the phone cannot resolve (DNS
      // fails there, proven). Other files keep the old behaviour:
      // verify it downloads and learn its real name/MIME — bytes
      // are discarded, only the raw link + name is attached.
      let fallback_mime = mime
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_string());
      // Stack v0.5.41 (D1): the /fs/raw leg uses the full
      // 50 MB download cap, not 16 MB — the old 16 MB cap rejected
      // a 17–50 MB file here even when the download would have
      // succeeded (a third blocker the plan missed: the 05:47
      // 51 MB .bin took this branch, since its URL is https, not a
      // daemon ref). The fast path itself is unchanged (15 s per
      // leg, 50 MB in-memory); anything bigger or slower is the
      // background long retry's job, not this leg's.
      let daemon_file = if muse_media_url_daemon_rel(&url).is_some() {
        match conn
          .fetch_daemon_file_bytes(&url, MUSE_DAEMON_DOWNLOAD_MAX_BYTES)
          .await
        {
          Some((bytes, detected_mime)) => {
            let fname = name.clone().unwrap_or_else(|| {
              normalize_muse_daemon_rel_path(&url)
                .and_then(|rel| rel.rsplit('/').next().map(|f| f.to_string()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "file".to_string())
            });
            let att =
              muse_daemon_bytes_to_attachment(&bytes, detected_mime, fname, mime.clone(), None);
            // Stack v0.5.31 (builder fix): sama seperti di atas — argumen
            // origin_url ke-5 dari ahli, diisi None (attachment sementara).
            mime = att.mime_type.clone();
            Some(att.url)
          }
          None => {
            crate::diag_log::diag_log(&format!(
              "[muse-media] file /fs/raw download failed, trying direct HTTP: {url}"
            ));
            None
          }
        }
      } else {
        None
      };
      match daemon_file {
        Some(data_url) => data_url,
        None => match fetch_media_bytes(client, cookie_header, &url, &fallback_mime, 16 * 1024 * 1024)
          .await
        {
          Some(fetched) => {
            if fetched.name.is_some() {
              name = fetched.name;
            }
            mime = Some(fetched.mime_type);
            url.clone()
          }
          None => {
            // Stack v0.5.25 (F1): the reason is in the
            // download-failed line the fetcher just logged above.
            crate::diag_log::diag_log(&format!(
              "[muse-media] file tidak bisa diunduh, tautan mentah dipertahankan (alasan di log di atas): {url}"
            ));
            url.clone()
          }
        },
      }
    };
    // Stack v0.5.25 (F3): dedup by file identity, not only by exact
    // URL — the same file can arrive as two parts with two URL
    // spellings in this same call. The name falls back to the URL
    // tail so an unnamed part still carries its file name into the
    // key (the daemon branches already do this; the HTTP branch did
    // not, so its attachments had no name to match on).
    let name =
      name.or_else(|| crate::protocol_client::media_filename_from_url(&url));
    // Stack v0.5.31: when the bytes were inlined (data: URL, later
    // cached and the url cleared), remember where they came from.
    let origin_url = if final_url.starts_with("data:") {
      Some(url.clone())
    } else {
      None
    };
    if !muse_attachment_is_duplicate(&out, kind, &final_url, name.as_deref(), origin_url.as_deref()) {
      out.push(GroupMediaAttachment {
        kind: kind.to_string(),
        url: final_url,
        mime_type: mime,
        name,
        cache_file: None,
        origin_url,
      });
    }
  }
  out
}

/// Stack v0.5.23 (F1): strip markdown-image placeholders whose target
/// is a daemon ref — port of upstream v0.6.0
/// `strip_muse_sandbox_markdown_placeholders` (:2837). Strips ALL
/// daemon placeholders in the text (plus bracket media tags
/// `[image:...]` / `[file:...]`, which carry no URL and are
/// placeholders, not content). Callers strip only when every daemon
/// target in the text actually resolved — a placeholder whose download
/// FAILED stays in the text, so the group still sees the reference
/// instead of losing it silently. Also used for the F5 dedup
/// comparison, so a turn bubble and a sweep bubble for the same message
/// compare equal even when one side resolved the image and the other
/// did not.
pub(crate) fn strip_muse_sandbox_markdown_placeholders(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let bytes = text.as_bytes();
  let mut i = 0usize;
  while i < bytes.len() {
    // next_i = position right after a placeholder that must be
    // removed (daemon target only). Three shapes: an image
    // `![alt](target)`, a plain link `[label](target)`, and a
    // bracket tag `[image:...]` / `[file:...]`.
    let mut next_i: Option<usize> = None;
    if i + 2 < bytes.len() && bytes[i] == b'!' && bytes[i + 1] == b'[' {
      if let Some(close_bracket) = text[i + 2..].find("](") {
        let label = &text[i + 2..i + 2 + close_bracket];
        if !label.contains('\n') {
          let url_start = i + 2 + close_bracket + 2;
          if let Some(close_paren) = text[url_start..].find(')') {
            let target = text[url_start..url_start + close_paren]
              .trim()
              .split_whitespace()
              .next()
              .unwrap_or("")
              .trim_matches(['<', '>']);
            if crate::protocol_client::muse_is_daemon_ref_str(target) {
              next_i = Some(url_start + close_paren + 1);
            }
          }
        }
      }
    }
    if next_i.is_none() && bytes[i] == b'[' && (i == 0 || bytes[i - 1] != b'!') {
      if let Some(rel_end) = text[i + 1..].find(']') {
        let end = i + 1 + rel_end;
        let inner = &text[i + 1..end];
        if !inner.contains('\n') {
          if bytes.get(end + 1).copied() == Some(b'(') {
            // A `[label](target)` link: strip the whole placeholder
            // when the target is a daemon ref (it becomes an
            // attachment); an http(s) link is real content and stays.
            if let Some(close_paren) = text[end + 2..].find(')') {
              let target = text[end + 2..end + 2 + close_paren]
                .trim()
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['<', '>']);
              if crate::protocol_client::muse_is_daemon_ref_str(target) {
                next_i = Some(end + 2 + close_paren + 1);
              }
            }
          } else if muse_should_strip_bracket_media_tag(inner) {
            next_i = Some(end + 1);
          }
        }
      }
    }
    if let Some(n) = next_i {
      i = n;
      // Eat one space around the removed placeholder so the text
      // does not keep a double space ("Lihat ini  ya").
      if bytes.get(i).copied() == Some(b' ') {
        i += 1;
      } else if out.ends_with(' ') {
        out.pop();
      }
      continue;
    }
    if let Some(ch) = text[i..].chars().next() {
      out.push(ch);
      i += ch.len_utf8();
    } else {
      break;
    }
  }
  let mut collapsed = out;
  while collapsed.contains("\n\n\n") {
    collapsed = collapsed.replace("\n\n\n", "\n\n");
  }
  collapsed.trim().to_string()
}

fn muse_should_strip_bracket_media_tag(inner: &str) -> bool {
  if inner.contains('\n') || inner.contains('[') {
    return false;
  }
  let low = inner.trim().to_ascii_lowercase();
  low.starts_with("image:") || low.starts_with("file:")
}

/// Stack v0.5.22 (F3): is this lowercase TLD actually a common file
/// extension (md/txt/pdf/png/...) — i.e. a filename, not a domain?
/// Used by the bare-domain scan so `test.md` / `laporan.pdf` /
/// `foto.png` never become links. TLDs that are also extensions are
/// NOT listed: in a message, `facebook.com` is a link, not a DOS
/// executable, and `x.ai` is a site, not an Illustrator file.
fn muse_is_file_extension_tld(tld: &str) -> bool {
  matches!(
    tld,
    "md" | "markdown" | "txt" | "text" | "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp"
      | "bmp" | "svg" | "ico" | "tif" | "tiff" | "mp4" | "mov" | "avi" | "mkv" | "webm"
      | "m4v" | "mp3" | "wav" | "flac" | "ogg" | "oga" | "m4a" | "aac" | "zip" | "rar" | "7z"
      | "gz" | "bz2" | "xz" | "tar" | "tgz" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods"
      | "ppt" | "pptx" | "odp" | "csv" | "tsv" | "json" | "jsonl" | "xml" | "xsl" | "html"
      | "htm" | "xhtml" | "css" | "scss" | "less" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx"
      | "vue" | "rs" | "py" | "pyw" | "go" | "java" | "class" | "jar" | "h" | "cpp" | "cxx"
      | "hpp" | "cs" | "vb" | "rb" | "php" | "pl" | "pm" | "lua" | "swift" | "kt" | "kts"
      | "scala" | "sc" | "sql" | "db" | "sqlite" | "sqlite3" | "bin" | "exe" | "dll" | "so"
      | "dylib" | "apk" | "dmg" | "iso" | "img" | "epub" | "mobi" | "azw3" | "torrent" | "log"
      | "ini" | "cfg" | "conf" | "yaml" | "yml" | "toml" | "lock" | "gradle" | "mk" | "cmake"
      | "diff" | "patch" | "psd" | "eps" | "sketch" | "fig" | "xd" | "ttf" | "otf" | "woff"
      | "woff2" | "eot" | "cab" | "msi" | "deb" | "rpm" | "pkg" | "bak" | "tmp" | "cache"
      | "dat" | "dump"
  )
}

/// Stack v0.5.22 (F3): try to match a bare domain (no scheme) at byte
/// position `start` — e.g. `facebook.com`, `www.x.com/path`,
/// `sub.domain.co.id`. Returns (end_byte, normalized `https://` URL).
/// Strict: at least two labels, TLD alphabetic (2+ chars) and NOT a
/// known file extension (so `test.md`, `laporan.pdf` are never links),
/// and the char before must be a boundary (not a domain char, `@`,
/// `/` or `:` — so e-mails and schemed URLs are not re-matched).
/// A `test.com`-shaped string IS matched: by shape it is a valid
/// domain, indistinguishable from `facebook.com`.
fn muse_scan_bare_domain(text: &str, start: usize) -> Option<(usize, String)> {
  let bytes = text.as_bytes();
  if start > 0 {
    let prev = bytes[start - 1];
    if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'@' | b'/' | b':') {
      return None;
    }
  }
  let mut labels: Vec<&str> = Vec::new();
  let mut i = start;
  loop {
    let label_start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
      i += 1;
    }
    if i == label_start {
      break;
    }
    let label = &text[label_start..i];
    if label.starts_with('-') || label.ends_with('-') || label.len() > 63 {
      return None;
    }
    labels.push(label);
    if i < bytes.len() && bytes[i] == b'.' {
      i += 1;
      // A trailing dot ends the domain ("King." has no TLD after
      // the dot) — stop, do not include it.
      if i >= bytes.len() || !bytes[i].is_ascii_alphanumeric() {
        break;
      }
      continue;
    }
    break;
  }
  if labels.len() < 2 {
    return None;
  }
  let tld = labels[labels.len() - 1];
  if tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
    return None;
  }
  if muse_is_file_extension_tld(&tld.to_ascii_lowercase()) {
    return None;
  }
  // Optional port, then optional path/query/fragment.
  let mut end = i;
  if end < bytes.len() && bytes[end] == b':' {
    let mut j = end + 1;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
      j += 1;
    }
    if j > end + 1 {
      end = j;
    }
  }
  if end < bytes.len() && matches!(bytes[end], b'/' | b'?' | b'#') {
    while end < bytes.len() {
      let c = bytes[end] as char;
      if c.is_whitespace() || c == '<' || c == '>' || c == '"' || c == '\'' || c == '`' {
        break;
      }
      end += 1;
    }
  }
  // Trim trailing punctuation the sentence added, not the URL.
  let mut url = &text[start..end];
  while let Some(&last) = url.as_bytes().last() {
    if !matches!(last, b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']' | 0x7D) {
      break;
    }
    url = &url[..url.len() - 1];
  }
  if url.is_empty() {
    return None;
  }
  let end = start + url.len();
  Some((end, format!("https://{url}")))
}

/// Stack v0.5.18 (F5): scan raw text for plain http(s) URLs (not in
/// markdown `![alt](url)` / `[text](url)` form — those are handled by
/// `extract_markdown_media`). Mirrors that function's manual scan.
/// Stack v0.5.22 (F3): also scans bare domains (`facebook.com`,
/// `www.x.com/path`) and normalizes them to `https://...`, so they
/// become clickable file/link cards like schemed URLs.
fn muse_scan_plain_urls(text: &str) -> Vec<String> {
  let bytes = text.as_bytes();
  let mut urls: Vec<String> = Vec::new();
  let mut i = 0;
  while i < bytes.len() {
    // Skip markdown link/image targets: `](url)` — the URL inside
    // parens right after `]` is a markdown target, not a plain URL.
    if bytes[i] == b']' && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
      if let Some(end) = text[i + 2..].find(')') {
        i = i + 2 + end + 1;
        continue;
      }
      i += 1;
      continue;
    }
    // Stack v0.5.56: scheme check on the BYTE slice, never
    // `text[i..]` — `i` walks byte by byte and can sit inside a
    // multibyte char (em dash, emoji), where slicing the &str
    // panics on a non-char-boundary and kills the whole turn task
    // (Ngobrol round stuck at 1/10, 2026-12-12). Every other slice
    // in this scan is anchored on an ASCII byte (']', '(', the 'h'
    // of the scheme, ASCII label chars in the bare-domain scan),
    // and UTF-8 continuation bytes are never ASCII, so those stay
    // on char boundaries.
    if bytes[i..].starts_with(b"https://") || bytes[i..].starts_with(b"http://") {
      let start = i;
      let mut end = i;
      while end < bytes.len() {
        let c = bytes[end] as char;
        if c.is_whitespace() || c == '<' || c == '>' || c == '"' || c == '\'' || c == '`' {
          break;
        }
        end += 1;
      }
      // Trim trailing punctuation the sentence added, not the URL.
      // (The closing-brace byte is written as 0x7D so the harness
      // extractor's brace counter stays balanced.)
      let mut url = &text[start..end];
      while let Some(&last) = url.as_bytes().last() {
        if !matches!(last, b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']' | 0x7D) {
          break;
        }
        url = &url[..url.len() - 1];
      }
      if !url.is_empty() {
        urls.push(url.to_string());
      }
      i = end;
    } else if let Some((end, url)) = muse_scan_bare_domain(text, i) {
      urls.push(url);
      i = end;
    } else {
      i += 1;
    }
  }
  urls
}

/// Stack v0.5.18: percent-decode a URL tail for display (`%20` -> space).
fn muse_percent_decode(s: &str) -> String {
  let bytes = s.as_bytes();
  let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    if bytes[i] == b'%' && i + 2 < bytes.len() {
      if let (Some(h), Some(l)) = (
        (bytes[i + 1] as char).to_digit(16),
        (bytes[i + 2] as char).to_digit(16),
      ) {
        out.push((h * 16 + l) as u8);
        i += 3;
        continue;
      }
    }
    out.push(bytes[i]);
    i += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

/// Stack v0.5.18 (F5): a display name for a plain-URL file link — the
/// URL's last path segment when it looks like a filename, otherwise
/// the host (e.g. `gofile.io`).
fn muse_file_name_from_url(url: &str) -> String {
  let bare = url.split(['?', '#']).next().unwrap_or(url);
  let tail = bare.trim_end_matches('/').rsplit('/').next().unwrap_or("");
  let tail = muse_percent_decode(tail);
  if !tail.is_empty() && tail.len() <= 80 && tail.contains('.') {
    return tail;
  }
  let host = bare
    .split("://")
    .nth(1)
    .unwrap_or(bare)
    .split('/')
    .next()
    .unwrap_or("")
    .trim_start_matches("www.");
  if host.is_empty() {
    url.to_string()
  } else {
    host.to_string()
  }
}

/// Stack v0.5.18 (F5): extract plain URLs from a member's reply text
/// and attach them as file links — NO resolve/download (the official
/// Gofile resolve `GET /contents/{id}` is Premium-gated; a `wt`
/// scraper is out of scope). A bare URL in text is otherwise just
/// text: the member's "Ini, King." + Gofile link never reached the
/// group as a file. Markdown links `![alt](url)` are handled by
/// `extract_markdown_media` in protocol_client; this covers the URLs
/// that are NOT in markdown form. `muse.ai/thread/` URLs are skipped
/// (internal links, not files).
pub fn extract_plain_url_media(text: &str) -> Vec<GroupMediaAttachment> {
  let mut out: Vec<GroupMediaAttachment> = Vec::new();
  let mut seen: HashSet<String> = HashSet::new();
  for url in muse_scan_plain_urls(text) {
    if !seen.insert(url.clone()) {
      continue;
    }
    // Internal Muse thread links are not files.
    if url.contains("muse.ai/thread/") {
      continue;
    }
    let kind = muse_media_kind_for_parts(None, None, &url, "file");
    let name = muse_file_name_from_url(&url);
    out.push(GroupMediaAttachment {
      kind: kind.to_string(),
      url,
      mime_type: None,
      name: Some(name),
      cache_file: None,
      origin_url: None,
    });
  }
  out
}

/// Stack v0.5.20 (F2): is this a NEW assistant message for this turn —
/// assistant role, not in the poll baseline (by id, seq or text), not
/// a still-writing event and not a self-referential proactive push
/// (same guards as the poller's reply detection). The media variant
/// below adds the parts requirement.
fn muse_is_new_assistant_message(
  m: &MuseHistoryMessage,
  baseline: &MuseHistoryBaseline,
) -> bool {
  // Stack v0.5.24 (F1): same media loosening as `muse_is_strict_reply`
  // — a presentation event may carry no role at all. A message that
  // explicitly says it is from the user/system is still not new.
  if !muse_is_assistant_role(&m.role)
    && !(muse_message_has_extractable_media(m) && m.role.is_empty())
  {
    return false;
  }
  if let Some(id) = &m.id {
    if baseline.ids.contains(id) {
      return false;
    }
  }
  if m.seq_real && baseline.max_seq > 0 && m.seq <= baseline.max_seq {
    return false;
  }
  if !m.text.trim().is_empty() && baseline.texts.contains(&m.text) {
    return false;
  }
  // Event-shaped entries: a status-less (still writing) or
  // self-referential (proactive push) event is never new.
  // Stack v0.5.23 (F2): same preview-card loosening as
  // `muse_is_strict_reply` — the sweep must not stay blind to a card
  // that never becomes `done`.
  // Stack v0.5.24 (F1): same loosening for any media-carrying
  // message, so the late sweep also scans presentation events
  // (not only strict replies) — this is what makes media capture
  // reliable instead of lossy (1/3, 2/5 on the phone).
  if !m.event_name.is_empty() && !m.done && !muse_message_has_extractable_media(m) {
    return false;
  }
  if muse_is_self_referential_echo(m) {
    return false;
  }
  true
}

/// Stack v0.5.18: is this a NEW assistant message for media capture —
/// the shared new-assistant guards above, plus carrying parts.
fn muse_is_new_assistant_message_for_media(
  m: &MuseHistoryMessage,
  baseline: &MuseHistoryBaseline,
) -> bool {
  muse_is_new_assistant_message(m, baseline) && !m.parts.is_empty()
}

/// Stack v0.5.20 (F2): de-duplicated non-empty texts of ALL new
/// assistant messages in this turn's window — the F5 plain-URL scan
/// runs over these, not only over the detected candidate's text.
fn muse_collect_new_assistant_texts(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
) -> Vec<String> {
  muse_collect_new_assistant_texts_from(msgs, baseline, 0)
}

/// Stack v0.5.37 (M63): Sync-scoped variant — same stale-baseline
/// over-collection as the parts collector (an older turn's text could
/// contribute plain-URL file links to the synced message). Only
/// messages at/after `from_idx` (this turn's prompt) are scanned.
fn muse_collect_new_assistant_texts_from(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  from_idx: usize,
) -> Vec<String> {
  let mut out: Vec<String> = Vec::new();
  for m in msgs.iter().skip(from_idx) {
    if !muse_is_new_assistant_message(m, baseline) {
      continue;
    }
    let t = m.text.trim().to_string();
    if t.is_empty() || out.contains(&t) {
      continue;
    }
    out.push(t);
  }
  out
}

/// Stack v0.5.18: collect media parts from ALL new assistant messages
/// in this turn's history window (not just the one text candidate the
/// poller detected) — a file can ride as a separate message/event from
/// the text reply (H2). Caps at 32 parts.
fn muse_collect_new_assistant_parts(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
) -> Vec<Value> {
  muse_collect_new_assistant_parts_from(msgs, baseline, 0)
}

/// Stack v0.5.37 (M63): Sync-scoped variant — only messages at/after
/// `from_idx` (this turn's prompt) are considered. The Sync path used
/// to call the unscoped collector with the thread binding's baseline,
/// which is stale when the turn being synced failed (the binding
/// still holds the previous turn's baseline), so an older turn's
/// reply passed the seq guard and its media landed on this message
/// (the 6-video bubble: 3 old + 3 new). The turn/poller path keeps
/// the unscoped variant — only Sync is narrowed.
fn muse_collect_new_assistant_parts_from(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  from_idx: usize,
) -> Vec<Value> {
  let mut out: Vec<Value> = Vec::new();
  for m in msgs.iter().skip(from_idx) {
    if !muse_is_new_assistant_message_for_media(m, baseline) {
      continue;
    }
    for p in &m.parts {
      if out.len() >= 32 {
        // Stack v0.5.37 (M14): log when the cap cuts — a silent cut
        // used to lose media with no trace in the Diagnosis log.
        crate::diag_log::diag_log("[muse-sidechat] media parts cap hit (32) — further parts dropped");
        return out;
      }
      out.push(p.clone());
    }
  }
  out
}

/// Stack v0.5.22 (F2): the bubbles of this turn — the candidate
/// (first strict reply) plus every NEW assistant message after it
/// that is itself a complete reply (`muse_is_strict_reply`), in
/// chronological order. Each bubble is (text, parts). Deduped: a
/// message whose text repeats an earlier bubble AND carries no new
/// part is skipped; a part already seen on an earlier bubble is not
/// repeated (each part is extracted once, on its first bubble).
/// Empty bubbles (no text, no parts) are skipped. Capped at 10
/// bubbles total (candidate + 9 extras) so a runaway turn cannot
/// spam the group. Messages before the candidate are excluded —
/// they are not strict replies (still streaming, echoes, or
/// status/thinking events); the late sweep picks them up if they
/// complete later.
fn muse_turn_bubbles(
  msgs: &[MuseHistoryMessage],
  baseline: &MuseHistoryBaseline,
  cand_idx: usize,
) -> Vec<(String, Vec<Value>)> {
  const MAX_BUBBLES: usize = 10;
  let mut out: Vec<(String, Vec<Value>)> = Vec::new();
  let mut seen_texts: std::collections::HashSet<String> = std::collections::HashSet::new();
  let mut seen_part_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
  // Stack v0.5.26 (B3): normalized text -> bubble index, so one reply
  // that arrives as two events (a text message plus a presentation
  // event carrying the media, or vice versa) merges into ONE bubble
  // instead of two bubbles with doubled text ("extracted 1 media
  // from 1 parts; 2 bubbles"). The key strips daemon placeholders
  // and collapses whitespace, so the two spellings of the same text
  // still meet. Trade-off, accepted: two genuinely separate replies
  // with identical normalized text merge too — but the old code
  // already dropped the second one when it carried no new parts,
  // and merging keeps all media on the single bubble.
  let mut text_bubble: std::collections::HashMap<String, usize> =
    std::collections::HashMap::new();
  for (i, m) in msgs.iter().enumerate() {
    if i < cand_idx {
      continue;
    }
    if out.len() >= MAX_BUBBLES {
      // Stack v0.5.37 (M14): log when the cap cuts — a silent cut
      // used to lose bubbles with no trace in the Diagnosis log.
      crate::diag_log::diag_log("[muse-sidechat] turn bubbles cap hit (10) — further bubbles dropped");
      break;
    }
    // The candidate is already known to be a strict reply; later
    // messages must be complete replies too (not still streaming).
    if i != cand_idx {
      if !muse_is_new_assistant_message(m, baseline) || !muse_is_strict_reply(m, baseline) {
        continue;
      }
    }
    let text = m.text.trim().to_string();
    // Only the parts not already seen on an earlier bubble.
    let mut new_parts: Vec<Value> = Vec::new();
    for p in &m.parts {
      let key = muse_media_part_key(p);
      if seen_part_keys.contains(&key) {
        continue;
      }
      seen_part_keys.insert(key);
      new_parts.push(p.clone());
    }
    if text.is_empty() && new_parts.is_empty() {
      continue;
    }
    // Stack v0.5.27 (V5): a follow-up event whose text is ONLY a
    // short media label ("gambar", "video", "Ini gambarnya.") and
    // which brings a new media part is the same reply arriving as a
    // second event — fold its parts into the previous bubble and drop
    // the label instead of opening a second bubble ("extracted 1
    // media from 1 parts; 2 bubbles" in the 0.5.26 phone logs). A
    // label with no new parts carries nothing at all and is dropped.
    // Only follow-up events fold — the candidate itself keeps its
    // text (downstream dedup and the sweep's expected-text check key
    // off it). Anything that is not a bare label keeps the old
    // behaviour (its own bubble).
    // Stack v0.5.35 (R9): a text that is ONLY the file name of the
    // file the event carries ("test2.txt" carrying test2.txt) is a
    // label too — the name is already on the file card, so folding
    // loses nothing (proven HP 2026-12-10: 4 files split into 2
    // bubbles because "test2.txt" is not in the label list).
    if i != cand_idx
      && (muse_is_media_label_text(&text)
        || muse_is_filename_label_parts(&text, &new_parts)
        || muse_is_media_label_list(&text, &new_parts))
    {
      if new_parts.is_empty() {
        continue;
      }
      if let Some(last) = out.last_mut() {
        last.1.extend(new_parts);
      } else {
        out.push((String::new(), new_parts));
      }
      continue;
    }
    // Stack v0.5.36 (R16): a NUMBERED media label ("video 1",
    // "Video 2:") is the same caption as a bare label, but only when
    // the previous bubble already holds media of that kind — a lone
    // "video 1" with no video anywhere is kept (it might label media
    // in a later bubble). With new parts it folds like a bare label;
    // text-only it drops only when the previous bubble has that kind.
    if i != cand_idx {
      if let Some(kind) = muse_numbered_media_label_kind(&text) {
        if !new_parts.is_empty() {
          if let Some(last) = out.last_mut() {
            last.1.extend(new_parts);
          } else {
            out.push((String::new(), new_parts));
          }
          continue;
        }
        let has_kind = out.last().is_some_and(|(_, parts)| {
          parts.iter().any(|p| {
            let url = muse_part_media_url(p).unwrap_or_default();
            muse_part_kind(p, &url) == kind
          })
        });
        if has_kind {
          continue;
        }
      }
    }
    // Stack v0.5.26 (B3): same normalized text as an earlier bubble
    // means the same reply in a second event — fold its parts into
    // that bubble instead of opening a second bubble with the text
    // doubled. (The old skip below only fired when the later event
    // carried NO new parts, so a text-only candidate followed by a
    // part-carrying twin always became 2 bubbles.)
    if !text.is_empty() {
      let text_key =
        muse_normalize_text(&strip_muse_sandbox_markdown_placeholders(&text));
      if let Some(&bi) = text_bubble.get(&text_key) {
        out[bi].1.extend(new_parts);
        continue;
      }
    }
    if !text.is_empty() && seen_texts.contains(&text) && new_parts.is_empty() {
      continue;
    }
    if !text.is_empty() {
      seen_texts.insert(text.clone());
      text_bubble.insert(
        muse_normalize_text(&strip_muse_sandbox_markdown_placeholders(&text)),
        out.len(),
      );
    }
    out.push((text, new_parts));
  }
  out
}

fn muse_text_mentions_image(text: &str) -> bool {
  let low = text.to_ascii_lowercase();
  low.contains("gambar")
    || low.contains("image")
    || low.contains("foto")
    || low.contains("picture")
    || low.contains("ini gambarnya")
}

/// Stack v0.5.27 (V5): is this text ONLY a short media label — the
/// kind of follow-up event Muse emits next to the real reply
/// ("gambar", "video", "Ini gambarnya.")? Such an event carries no
/// information of its own, so muse_turn_bubbles folds its parts into
/// the previous bubble and drops the label. The list is explicit and
/// case-insensitive, matched on the whole normalized text — a label
/// with more words (like "gambar yang beda") is real text and does
/// not match. Pure, so the harness can test it.
pub(crate) fn muse_is_media_label_text(text: &str) -> bool {
  let norm: String = text
    .trim()
    .to_ascii_lowercase()
    .trim_end_matches(['.', '!', '?'])
    .trim()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
  matches!(
    norm.as_str(),
    "gambar"
      | "video"
      | "image"
      | "foto"
      | "picture"
      | "ini gambarnya"
      | "ini videonya"
      | "ini fotonya"
      | "ini gambar"
      | "ini video"
      | "gambarnya"
      | "videonya"
      | "fotonya"
      | "audio"
      | "suara"
      | "file"
      | "dokumen"
      | "audionya"
      | "filenya"
      | "ini audionya"
      | "ini filenya"
  )
}

/// Stack v0.5.36 (R16): is this text ONLY a NUMBERED media label —
/// a media word + a number + an optional trailing colon ("video 1",
/// "Video 2:", "gambar 2", "foto 3")? Muse emits these as follow-up
/// captions next to the real reply (proven HP 2026-12-10: one turn
/// made 6 bubbles — 3 videos + 5 text-only "video N" labels). Returns
/// the media kind ("video" for a video word, "image" for an image
/// word) so the caller drops the label only when the anchor already
/// holds media of that kind. A bare word with no number is NOT a
/// numbered label (muse_is_media_label_text already covers it); a
/// label with more words ("video yang beda") is real text. Pure, so
/// the harness can test it.
pub(crate) fn muse_numbered_media_label_kind(text: &str) -> Option<&'static str> {
  let norm: String = text
    .trim()
    .to_ascii_lowercase()
    .trim_end_matches(['.', '!', '?', ':'])
    .trim()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
  let mut words = norm.split_whitespace();
  let word = words.next()?;
  let kind = match word {
    "video" => "video",
    "gambar" | "foto" | "image" | "picture" => "image",
    // Stack v0.5.66: audio/file travel as kind "file" in the
    // extractor, so their numbered labels fold/drop the same way.
    "audio" | "suara" | "file" | "dokumen" => "file",
    _ => return None,
  };
  // Optional single number, and nothing else.
  // Stack v0.5.37 (M33): "Video #1" counts too — strip a leading '#'.
  let Some(n) = words.next().map(|n| n.strip_prefix('#').unwrap_or(n)) else {
    return None; // bare word — not a numbered label
  };
  if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
    if words.next().is_some() {
      None
    } else {
      Some(kind)
    }
  } else {
    None
  }
}

/// Stack v0.5.66: is this text ONLY a LIST of media captions —
/// comma/newline separated items that are each a bare/numbered media
/// label ("foto 1, foto 2, foto 3, foto 4") or the name of a part the
/// event carries ("Ilmuwan sistematis di lab, Hero riset FYP, ...")?
/// Proven HP 2026-12-13 20:24: bubble 0 "Ini 4 fotonya, King."
/// (0 media) + bubble 1 label-list carrying the 4 images, then the
/// late sweep attached the same 4 to bubble 0 — one reply showed as
/// two bubbles with the media twice. A list where EVERY item is a
/// caption carries no information of its own: fold like a bare label.
/// Any item that is real prose keeps the bubble. Pure, harness-tested.
pub(crate) fn muse_is_media_label_list(text: &str, parts: &[Value]) -> bool {
  let items: Vec<&str> = text
    .split([',', '\n'])
    .map(|i| i.trim().trim_end_matches(['.', '!', '?', ':']).trim())
    .filter(|i| !i.is_empty())
    .collect();
  if items.len() < 2 {
    return false;
  }
  let part_names: Vec<String> = parts
    .iter()
    .filter_map(|p| {
      p.get("name")
        .and_then(|v| v.as_str())
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .or_else(|| {
          muse_part_media_url(p)
            .and_then(|u| crate::protocol_client::media_filename_from_url(&u))
            .map(|n| n.trim().to_ascii_lowercase())
        })
    })
    .collect();
  items.iter().all(|item| {
    muse_is_media_label_text(item)
      || muse_numbered_media_label_kind(item).is_some()
      || part_names.contains(&item.to_ascii_lowercase())
  })
}

/// Stack v0.5.35 (R9): is this text ONLY the file name of a file the
/// bubble carries — e.g. text "test2.txt" carrying file test2.txt?
/// Such a follow-up bubble carries no information of its own (the file
/// name is already on the file card), so it folds into the previous
/// bubble exactly like a bare media label ("gambar"/"video"). The
/// comparison is case-insensitive on the file-name tail, the same
/// normalization as the P2 media-identity keys. A text that is NOT a
/// carried file's name (real sentence, or another file's name) does
/// not match. Pure, so the harness can test it.
pub(crate) fn muse_is_filename_label_parts(text: &str, parts: &[Value]) -> bool {
  let norm = text.trim().to_ascii_lowercase();
  if norm.is_empty() {
    return false;
  }
  parts.iter().any(|p| {
    let name = p
      .get("name")
      .and_then(|v| v.as_str())
      .map(|s| s.to_string())
      .filter(|s| !s.trim().is_empty())
      .or_else(|| {
        muse_part_media_url(p)
          .and_then(|u| crate::protocol_client::media_filename_from_url(&u))
      });
    match name {
      Some(n) => {
        let tail = n.rsplit('/').next().unwrap_or(&n).trim().to_ascii_lowercase();
        !tail.is_empty() && tail == norm
      }
      None => false,
    }
  })
}

/// Stack v0.5.26 (B5): does this text mention media at all — image
/// words (see muse_text_mentions_image) plus video / file words?
/// Only a trigger for the F5 shape log, never a reply gate on its
/// own: naming media carries no download reference. Pure, so the
/// harness can test it.
fn muse_text_mentions_media(text: &str) -> bool {
  if muse_text_mentions_image(text) {
    return true;
  }
  let low = text.to_ascii_lowercase();
  low.contains("video")
    || low.contains("file")
    || low.contains("dokumen")
    || low.contains("document")
    || low.contains("lampiran")
    || low.contains("attachment")
}

pub async fn send_and_stream_reply(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  prompt: &str,
  attachments: &[DirectUploadAttachment],
  progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
  // Stack v0.5.11 (item 1): target side chat when Some. None = main chat.
  session_id: Option<&str>,
  // Stack v0.5.11 (item 11): files staged on disk for a group send.
  // Empty for 1-on-1 turns. `staging_dir` is only read when non-empty.
  staged: &[crate::storage::StagedAttachment],
  staging_dir: &std::path::Path,
  // Stack v0.5.14 (P0-5): logging context for the side-chat poll
  // (sid prefix + group/member). None = 1-on-1 turns (sid only).
  log_ctx: Option<MusePollLogCtx>,
) -> ProtocolOutcome<ProtocolReply> {
  let started_at = tokio::time::Instant::now();
  if cookie_header.trim().is_empty() {
    return ProtocolOutcome::NeedsAuth("Missing Muse login cookies".to_string());
  }
  let client = match build_protocol_http_client(proxy_url, 30) {
    Ok(c) => c,
    Err(e) => return ProtocolOutcome::FallbackWebView(e),
  };

  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return ProtocolOutcome::NeedsAuth(m),
    ProtocolOutcome::FallbackWebView(m) => return ProtocolOutcome::FallbackWebView(m),
    ProtocolOutcome::NeedsApproval { .. } => unreachable!(),
  };

  let sub_body = serde_json::json!({ "delta_stream": true }).to_string();
  if let Err(e) = conn
    .send_request_with_id(1, SERVICE_DAEMON, "POST", "/chat/subscribe", sub_body.as_bytes())
    .await
  {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Failed to send Muse chat.subscribe: {}", &[&e.to_string()]));
  }

  let mut items = if attachments.is_empty() {
    Vec::new()
  } else {
    match upload_muse_attachments(&mut conn, attachments).await {
      Ok(v) => v,
      Err(e) => return ProtocolOutcome::FallbackWebView(e),
    }
  };
  // Stack v0.5.11 (item 11): staged group files, streamed from disk.
  // A failed staged upload fails the turn (with a clear error) rather
  // than silently answering without the files the user attached.
  // Stack v0.5.19 (F3): mirror the outcome to Diagnosis — the
  // eprintln below it is discarded on Android release.
  if !staged.is_empty() {
    match upload_muse_staged_attachments(&mut conn, staged, staging_dir).await {
      Ok(mut v) => {
        crate::diag_log::diag_log(&format!(
          "[muse-upload] staged upload ok files={} items={}",
          staged.len(),
          v.len()
        ));
        items.append(&mut v)
      }
      Err(e) => {
        crate::diag_log::diag_log(&format!("[muse-upload] staged upload FAILED: {e}"));
        return ProtocolOutcome::FallbackWebView(e);
      }
    }
  }
  if !prompt.trim().is_empty() || items.is_empty() {
    items.push(serde_json::json!({ "type": "text", "text": prompt }));
  }

  let node_id = Uuid::new_v4().hyphenated().to_string();
  // Stack v0.5.11 (item 1): baseline history for the side-chat poller,
  // taken as late as possible (right before the stream POST). If the
  // baseline cannot be read, the poller cannot tell the new reply apart
  // from old messages — fall back to the main chat for this turn instead
  // of sending a reply we cannot collect.
  let active_session_id: Option<String> = session_id
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(ToString::to_string);
  // Stack v0.5.14 (P0-5): the poll log context — the caller's group +
  // member when known, else sid only (1-on-1 turns).
  let log_ctx = log_ctx.unwrap_or_else(|| {
    MusePollLogCtx::sid_only(active_session_id.as_deref().unwrap_or(""))
  });
  let mut baseline: Option<MuseHistoryBaseline> = None;
  if let Some(sid) = &active_session_id {
    // Stack v0.5.13 (P0-5): retry a 429 baseline a few times before
    // giving up on the side chat — a rate limit must not silently drop
    // the turn to the main chat.
    match fetch_muse_baseline_with_retry(&mut conn, sid, &log_ctx).await {
      Ok(msgs) => baseline = Some(MuseHistoryBaseline::from_messages(&msgs)),
      Err(e) => {
        // Stack v0.5.20 (A4): a baseline that cannot be read must
        // ABORT the turn — falling back to the main chat poisons it
        // (the reply lands in the wrong conversation and the group
        // never sees it). The dispatcher marks the message Error with
        // this reason on ALL platforms (no WebView fallback).
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] baseline fetch failed, aborting turn (no main-chat fallback): {e}"
        ));
        return ProtocolOutcome::FallbackWebView(format!(
          "__STACK_ERR_MUSE_BASELINE_FAILED__||baseline history fetch failed ({e}); aborting turn (no main-chat fallback)"
        ));
      }
    }
  }
  let mut chat_body = serde_json::json!({
    "items": items,
    "node_id": node_id,
    "capabilities": ["delta_stream"]
  });
  if let Some(sid) = &active_session_id {
    chat_body["session_id"] = Value::from(sid.as_str());
  }
  let chat_body = chat_body.to_string();
  let stream_sid = conn.alloc_stream_id();
  if let Err(e) = conn
    .send_request_with_id(stream_sid, SERVICE_DAEMON, "POST", "/chat/stream", chat_body.as_bytes())
    .await
  {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Failed to send Muse chat.stream: {}", &[&e.to_string()]));
  }

  // Stack v0.5.11 (item 1): side-chat replies never arrive as live
  // subscribe events — poll chat.history instead of watching the stream.
  // Stack v0.5.14 (P1-6): the poller ALSO drains this turn's stream
  // POST live deltas (stream_sid) — stream primary, poll fallback.
  // Stack v0.5.24 (F7): the deadline follows the turn's TOTAL
  // attachment size (direct + staged) — 600 s when >= 10 MB, else
  // the unchanged 240 s.
  let has_large_attachment = muse_has_large_attachment(attachments, staged);
  if let (Some(sid), Some(baseline)) = (active_session_id, baseline) {
    return poll_muse_side_chat_reply(
      &mut conn,
      &client,
      cookie_header,
      proxy_url,
      &sid,
      &baseline,
      prompt,
      None,
      &progress_tx,
      started_at + Duration::from_secs(muse_poll_deadline_secs(has_large_attachment)),
      stream_sid,
      log_ctx,
    )
    .await;
  }

  stream_muse_reply(
    &mut conn,
    &client,
    cookie_header,
    progress_tx,
    HashSet::new(),
    has_large_attachment,
  )
  .await
}

/// Stack v0.5.19 (F4d): error of submitting one approval decision.
#[derive(Debug)]
enum MuseApprovalDecideError {
  /// 401/403 — the login expired; the caller should surface NeedsAuth.
  AuthExpired,
  /// Transport failure or a non-2xx decide response.
  Failed(String),
}

/// Stack v0.5.19 (F4c/F4d): POST one approval decision. The decision
/// string is sent VERBATIM (only the legacy generic "allow" is
/// canonicalised to "allow_once"); both always-grant spellings
/// (allow_always, allow_always_scoped) carry the scope in
/// always_scope + allow_always_scope. Shared by the turn-resume path
/// and the background approval monitor.
async fn submit_muse_approval_decision(
  conn: &mut MuseNoiseConn,
  approval_id: &str,
  decision: &str,
  expected_message_revision: Option<i64>,
  allow_always_scope: Option<&str>,
) -> Result<(), MuseApprovalDecideError> {
  let clean_aid = approval_id.trim();
  // Stack v0.5.26 (A8): send the server's decision VERBATIM. The old
  // code rewrote "allow" -> "allow_once" here, but it was never proven
  // the server accepts the rewritten spelling — a card that only
  // offers "allow" could reject "allow_once". Log when the old
  // rewrite would have fired, so Diagnosis shows the verbatim
  // decision that actually went out.
  let clean_decision = decision.trim().to_ascii_lowercase();
  if clean_decision == "allow" {
    eprintln!("[muse-approval] submitting decision verbatim: \"allow\" (0.5.26 no longer rewrites it to allow_once)");
  }
  let mut decide_body = serde_json::json!({
    "approval_id": clean_aid,
    "decision": clean_decision,
    "notification_channel": "ui",
  });
  if clean_decision == "allow_always"
    || clean_decision == "allow_always_scoped"
    || clean_decision == "deny_always"
  {
    let scope = allow_always_scope
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .unwrap_or("destination_domain");
    decide_body["always_scope"] = Value::from(scope);
    if clean_decision == "allow_always" || clean_decision == "allow_always_scoped" {
      decide_body["allow_always_scope"] = Value::from(scope);
    }
  }
  if let Some(rev) = expected_message_revision {
    decide_body["expected_message_revision"] = Value::from(rev);
  }
  let decide_path = format!("/approvals/{clean_aid}/decide");
  let (status, resp_val) = conn
    .unary_json(
      SERVICE_SENTINEL,
      "POST",
      &decide_path,
      decide_body.to_string().as_bytes(),
      Duration::from_secs(15),
    )
    .await
    .map_err(|e| {
      MuseApprovalDecideError::Failed(crate::ui_strings::tr_fmt("Failed to submit the Muse approval: {}", &[&e.to_string()]))
    })?;
  if status == 401 || status == 403 {
    return Err(MuseApprovalDecideError::AuthExpired);
  }
  if !(200..300).contains(&status) {
    return Err(MuseApprovalDecideError::Failed(format!(
      "Muse approval submission returned HTTP {status}: {resp_val}"
    )));
  }
  Ok(())
}

/// Stack v0.5.19 (F4d): fetch the first pending Muse approval for one
/// account (GET /approvals, service sentinel). None = no pending
/// approval, no session, or the fetch failed. Used by the background
/// approval monitor ("bot mantau").
/// Stack v0.5.21 (F4): the monitor's fetch — same single GET
/// /approvals as fetch_muse_pending_approval, but the FULL snapshot
/// (pending + recent counts, each item's id/status/scope) is logged
/// to Diagnosis first, and silent-skip paths (empty cookie, client
/// build failure, Noise connect failure, GET failure) are logged
/// instead of returning None silently. Diagnostic ONLY: the approval
/// decision itself is unchanged (same parse, same return).
/// Stack v0.5.37 (A5): same fetch as the singular variant, but returns
/// ALL pending approvals in server order — the sweep iterates them and
/// resolves the first safe one instead of stopping at a dangerous or
/// undecidable first item.
pub async fn fetch_muse_pending_approvals_with_snapshot_log(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  account_tag: &str,
) -> Vec<DirectApprovalRequest> {
  let Some(val) =
    fetch_muse_approvals_value_with_snapshot_log(proxy_url, cookie_header, account_tag).await
  else {
    return Vec::new();
  };
  let ignored = HashSet::new();
  muse_all_pending_approvals(&val, &ignored)
}

/// Shared fetch + snapshot-log for the two variants above: connects,
/// GETs /approvals, logs the snapshot line (throttled). Returns the
/// raw value, or None on any skip/failure (already logged).
async fn fetch_muse_approvals_value_with_snapshot_log(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  account_tag: &str,
) -> Option<Value> {
  // Stack v0.5.31 (R1): every line below is throttled (change or
  // 5-min heartbeat per account+reason) — this fn runs every monitor
  // sweep (2 s) per account, and the unthrottled snapshot line used
  // to fill the shared 400-line Diagnosis ring in ~22 min, evicting
  // every round/queue line.
  const APPROVAL_LOG_HEARTBEAT_MS: u64 = 5 * 60 * 1000;
  if cookie_header.trim().is_empty() {
    crate::diag_log::diag_log_throttled(
      &format!("approval-skip:{account_tag}:empty-cookie"),
      &format!("[muse-approval] snapshot skipped: empty cookie account={account_tag}"),
      APPROVAL_LOG_HEARTBEAT_MS,
    );
    return None;
  }
  let client = match build_protocol_http_client(proxy_url, 25) {
    Ok(c) => c,
    Err(e) => {
      crate::diag_log::diag_log_throttled(
        &format!("approval-skip:{account_tag}:client-build"),
        &format!("[muse-approval] snapshot skipped: client build failed account={account_tag} err={e}"),
        APPROVAL_LOG_HEARTBEAT_MS,
      );
      return None;
    }
  };
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => {
      crate::diag_log::diag_log_throttled(
        &format!("approval-skip:{account_tag}:needs-auth"),
        &format!("[muse-approval] snapshot skipped: needs auth account={account_tag} ({m})"),
        APPROVAL_LOG_HEARTBEAT_MS,
      );
      return None;
    }
    ProtocolOutcome::FallbackWebView(m) => {
      crate::diag_log::diag_log_throttled(
        &format!("approval-skip:{account_tag}:connect-failed"),
        &format!("[muse-approval] snapshot skipped: connect failed account={account_tag} ({m})"),
        APPROVAL_LOG_HEARTBEAT_MS,
      );
      return None;
    }
    ProtocolOutcome::NeedsApproval { .. } => {
      crate::diag_log::diag_log_throttled(
        &format!("approval-skip:{account_tag}:needs-approval"),
        &format!("[muse-approval] snapshot skipped: needs approval account={account_tag}"),
        APPROVAL_LOG_HEARTBEAT_MS,
      );
      return None;
    }
  };
  let val = match conn.fetch_approvals_value().await {
    Ok(v) => v,
    Err(e) => {
      crate::diag_log::diag_log_throttled(
        &format!("approval-skip:{account_tag}:get-failed"),
        &format!("[muse-approval] GET /approvals failed account={account_tag} err={e}"),
        APPROVAL_LOG_HEARTBEAT_MS,
      );
      return None;
    }
  };
  if let Some(line) = muse_approvals_snapshot_log_line(&val, account_tag) {
    crate::diag_log::diag_log_throttled(
      &format!("approval-snapshot:{account_tag}"),
      &line,
      APPROVAL_LOG_HEARTBEAT_MS,
    );
  }
  Some(val)
}

/// Stack v0.5.20 (B0): read-only probe — does the subscribe channel
/// actually push `approvals.snapshot` / `approvals.pending` /
/// `approvals.recent` events? Connects, subscribes, and drains up to
/// 5 s looking for one. Returns false on any transport failure. A 5 s
/// window with no event does NOT prove the channel lacks support
/// (pushes only arrive when an approval exists) — the monitor stays
/// poll-only either way; this only informs whether a push-based bot is
/// possible in 0.5.21. Never decides anything.
pub async fn probe_approvals_snapshot_push(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
) -> bool {
  if cookie_header.trim().is_empty() {
    return false;
  }
  let client = match build_protocol_http_client(proxy_url, 30) {
    Ok(c) => c,
    Err(_) => return false,
  };
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    _ => return false,
  };
  let sub_body = serde_json::json!({ "delta_stream": true }).to_string();
  if conn
    .send_request_with_id(1, SERVICE_DAEMON, "POST", "/chat/subscribe", sub_body.as_bytes())
    .await
    .is_err()
  {
    return false;
  }
  let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
  loop {
    while let Some((_sid, line)) = conn.queued_sub_lines.pop_front() {
      if let Ok(ev) = serde_json::from_str::<Value>(&line) {
        let name = ev.get("event").and_then(|v| v.as_str()).unwrap_or("");
        if matches!(
          name,
          "approvals.snapshot" | "approvals.pending" | "approvals.recent"
        ) {
          return true;
        }
      }
    }
    let now = tokio::time::Instant::now();
    if now >= deadline {
      return false;
    }
    match conn.read_next_event(deadline - now).await {
      Ok(MuseStreamEvent::Response { stream_id, body, .. }) => {
        conn.push_sub_bytes(stream_id, &body)
      }
      Ok(MuseStreamEvent::BodyChunk { stream_id, data, .. }) => {
        conn.push_sub_bytes(stream_id, &data)
      }
      Ok(MuseStreamEvent::Reset { .. }) => {}
      Err(_) => return false,
    }
  }
}

/// Stack v0.5.19 (F4d): decide one pending Muse approval (no resume,
/// no reply collection — deciding unpauses the agent). Returns Ok on a
/// 2xx decide response.
pub async fn decide_muse_approval(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  approval_id: &str,
  decision: &str,
  expected_message_revision: Option<i64>,
  allow_always_scope: Option<&str>,
) -> Result<(), String> {
  let clean_aid = approval_id.trim();
  if clean_aid.is_empty()
    || clean_aid.contains('/')
    || clean_aid.contains('?')
    || clean_aid.contains('#')
    || clean_aid.contains('\\')
    || clean_aid.contains("..")
  {
    return Err(crate::ui_strings::tr("Invalid Muse approval ID format"));
  }
  if cookie_header.trim().is_empty() {
    return Err("Missing Muse login cookies".to_string());
  }
  let client = match build_protocol_http_client(proxy_url, 25) {
    Ok(c) => c,
    Err(e) => return Err(e),
  };
  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return Err(m),
    ProtocolOutcome::FallbackWebView(m) => return Err(m),
    ProtocolOutcome::NeedsApproval { .. } => unreachable!(),
  };
  submit_muse_approval_decision(
    &mut conn,
    clean_aid,
    decision,
    expected_message_revision,
    allow_always_scope,
  )
  .await
  .map_err(|e| match e {
    MuseApprovalDecideError::AuthExpired => crate::ui_strings::tr("Muse login expired"),
    MuseApprovalDecideError::Failed(msg) => msg,
  })
}

pub async fn resolve_approval_and_resume(
  proxy_url: Option<&url::Url>,
  cookie_header: &str,
  approval_id: &str,
  decision: &str,
  expected_message_revision: Option<i64>,
  allow_always_scope: Option<&str>,
  progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
  // Stack v0.5.11 (item 1): side chat the approval belongs to, if any.
  // The resumed reply is collected by history polling, not the live
  // stream (side-chat replies never arrive as live events).
  session_id: Option<&str>,
  // Stack v0.5.90: the origin turn's prompt, threaded so the resume
  // poller anchors on it instead of an empty prompt. Empty when the
  // caller does not know it (manual approval resolve).
  origin_prompt: &str,
) -> ProtocolOutcome<ProtocolReply> {
  if cookie_header.trim().is_empty() {
    return ProtocolOutcome::NeedsAuth("Missing Muse login cookies".to_string());
  }
  let clean_aid = approval_id.trim();
  if clean_aid.is_empty() {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Muse approval is missing approval_id"));
  }
  if clean_aid.contains('/')
    || clean_aid.contains('?')
    || clean_aid.contains('#')
    || clean_aid.contains('\\')
    || clean_aid.contains("..")
  {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr("Invalid Muse approval ID format"));
  }
  let client = match build_protocol_http_client(proxy_url, 25) {
    Ok(c) => c,
    Err(e) => return ProtocolOutcome::FallbackWebView(e),
  };

  let mut conn = match connect_muse_noise(&client, proxy_url, cookie_header).await {
    ProtocolOutcome::Ok(c) => c,
    ProtocolOutcome::NeedsAuth(m) => return ProtocolOutcome::NeedsAuth(m),
    ProtocolOutcome::FallbackWebView(m) => return ProtocolOutcome::FallbackWebView(m),
    ProtocolOutcome::NeedsApproval { .. } => unreachable!(),
  };

  let sub_body = serde_json::json!({ "delta_stream": true }).to_string();
  if let Err(e) = conn
    .send_request_with_id(1, SERVICE_DAEMON, "POST", "/chat/subscribe", sub_body.as_bytes())
    .await
  {
    return ProtocolOutcome::FallbackWebView(crate::ui_strings::tr_fmt("Failed to send Muse chat.subscribe: {}", &[&e.to_string()]));
  }
  conn.await_subscribe_ack(Duration::from_secs(2)).await;

  // Stack v0.5.90 (Blocked 2026-12-29): the side-chat baseline is
  // taken BEFORE the decide call. It used to be taken after, and
  // when the approval monitor decided first the agent finished the
  // final reply before the snapshot — the baseline swallowed it
  // (seq 3081-3083) and 98 polls past it found nothing. Also check
  // whether the approval is still pending: if the monitor already
  // decided it, do not decide again, and truncate the baseline at
  // the prompt anchor so an already-finished reply is detected.
  let sid_opt = session_id.map(str::trim).filter(|s| !s.is_empty());
  let mut resume_baseline: Option<MuseHistoryBaseline> = None;
  let mut already_decided = false;
  if let Some(sid) = sid_opt {
    let log_ctx = MusePollLogCtx::sid_only(sid);
    match fetch_muse_baseline_with_retry(&mut conn, sid, &log_ctx).await {
      Ok(msgs) => {
        already_decided = match conn.fetch_approvals_value().await {
          Ok(val) => !muse_all_pending_approvals(&val, &HashSet::new())
            .iter()
            .any(|a| a.approval_id == clean_aid),
          // Cannot tell: assume still pending (old behaviour).
          Err(_) => false,
        };
        let baseline_msgs =
          muse_resume_baseline_msgs(&msgs, origin_prompt, already_decided);
        // Stack v0.5.92 (audit a): carry this turn's browser/tool
        // activity across the baseline (see baseline field doc).
        let carried = muse_carried_resume_activity(&msgs, origin_prompt);
        if let Some(act) = &carried {
          crate::diag_log::diag_log(&format!(
            "[muse-activity] resume carries tool activity seq={} terminal={} failed={} site={:?}",
            act.seq, act.terminal, act.failed, act.site
          ));
        }
        resume_baseline =
          Some(MuseHistoryBaseline::from_messages(&baseline_msgs).with_tool_activity(carried));
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] approval-resume baseline before decide sid={} baseline_max_seq={} already_decided={}",
          log_ctx.sid8,
          resume_baseline.as_ref().map(|b| b.max_seq).unwrap_or(0),
          already_decided
        ));
      }
      Err(e) => {
        // Stack v0.5.20 (A4): same abort as the send baseline — the
        // resumed reply must not land in the main-chat live stream.
        // The approval is still pending (decide not sent yet), so
        // the user can retry the card.
        crate::diag_log::diag_log(&format!(
          "[muse-sidechat] approval-resume baseline fetch failed, aborting turn (no live-stream fallback): {e}"
        ));
        return ProtocolOutcome::FallbackWebView(format!(
          "__STACK_ERR_MUSE_BASELINE_FAILED__||approval-resume baseline history fetch failed ({e}); aborting turn (no live-stream fallback)"
        ));
      }
    }
  }

  if !already_decided {
    if let Err(e) = submit_muse_approval_decision(
      &mut conn,
      clean_aid,
      decision,
      expected_message_revision,
      allow_always_scope,
    )
    .await
    {
      return match e {
        MuseApprovalDecideError::AuthExpired => {
          ProtocolOutcome::NeedsAuth(crate::ui_strings::tr("Muse login expired"))
        }
        MuseApprovalDecideError::Failed(msg) => ProtocolOutcome::FallbackWebView(msg),
      };
    }
  }

  let mut ignored_ids = HashSet::new();
  ignored_ids.insert(clean_aid.to_string());
  // Stack v0.5.11 (item 1): a side-chat approval resumes into the side
  // chat — collect the resumed reply by polling history from the
  // pre-decide baseline above.
  if let (Some(sid), Some(baseline)) = (sid_opt, resume_baseline.as_ref()) {
    let started_at = tokio::time::Instant::now();
    let log_ctx = MusePollLogCtx::sid_only(sid);
    // Stack v0.5.24 (F7): this path carries no attachment info, so
    // it keeps the 240 s deadline; only the fresh send path gets
    // 600 s.
    return poll_muse_side_chat_reply(
      &mut conn,
      &client,
      cookie_header,
      proxy_url,
      sid,
      baseline,
      origin_prompt,
      None,
      &progress_tx,
      started_at + Duration::from_secs(muse_poll_deadline_secs(false)),
      0,
      log_ctx,
    )
    .await;
  }
  stream_muse_reply(
    &mut conn,
    &client,
    cookie_header,
    progress_tx,
    ignored_ids,
    // Stack v0.5.24 (F7): no attachment info on the resume path —
    // 240 s, unchanged.
    false,
  )
  .await
}

#[cfg(test)]
mod tests {
  // Stack v0.5.91/92: interim ack + active browser presentation
  // holds the turn; text after the tool event does NOT release it
  // (audit b) — only a terminal status or the quiet window does.
  fn tool_msg(seq: i64, status: &str) -> MuseHistoryMessage {
    MuseHistoryMessage {
      seq,
      seq_real: true,
      role: "assistant".to_string(),
      text: "Browser".to_string(),
      parts: Vec::new(),
      done: false,
      id: Some(format!("browser-{seq}")),
      is_user: false,
      event_name: "delta.presentation".to_string(),
      reply_to: None,
      text_src: String::new(),
      has_preview_url: false,
      payload: serde_json::json!({"kind":"browser","data":{"browser_task_id":"t1","status":status,"current_site":"www.swisstransfer.com"}}),
      resources: Value::Null,
    }
  }
  fn text_msg(seq: i64, text: &str) -> MuseHistoryMessage {
    MuseHistoryMessage {
      seq,
      seq_real: true,
      role: "assistant".to_string(),
      text: text.to_string(),
      parts: Vec::new(),
      done: true,
      id: Some(format!("m{seq}")),
      is_user: false,
      event_name: "message.assistant".to_string(),
      reply_to: None,
      text_src: String::new(),
      has_preview_url: false,
      payload: Value::Null,
      resources: Value::Null,
    }
  }
  #[test]
  fn muse_tool_hold_interim_then_final() {
    let base = MuseHistoryBaseline::from_max_seq(3100);
    let interim = vec![text_msg(3104, "lagi kuupload"), tool_msg(3105, "working")];
    let act = muse_should_hold_for_tool(&interim, &base).expect("hold");
    assert_eq!(act.label, "www.swisstransfer.com");
    // Audit (b): interim/final-looking text after the tool event
    // must not release the hold by itself.
    let final_msgs = vec![
      text_msg(3104, "lagi kuupload"),
      tool_msg(3105, "working"),
      text_msg(3110, "masih jalan ya"),
    ];
    let act2 = muse_should_hold_for_tool(&final_msgs, &base).expect("still hold");
    assert!(muse_text_after_tool(&final_msgs, &base, act2.seq));
    // Quiet release: text after tool + 75 s silence releases; a
    // fresh change (quiet < 75) keeps holding; no text never does.
    assert!(muse_tool_hold_active(Some(&act2), true, 74));
    assert!(!muse_tool_hold_active(Some(&act2), true, 75));
    assert!(muse_tool_hold_active(Some(&act2), false, 10_000));
    assert!(!muse_tool_hold_active(None, true, 0));
    let failed = vec![text_msg(3104, "lagi kuupload"), tool_msg(3105, "failed")];
    assert!(muse_should_hold_for_tool(&failed, &base).is_none());
    let fact = muse_latest_tool_activity(&failed, &base).unwrap();
    assert!(fact.failed && fact.is_browser);
    assert_eq!(
      muse_activity_result(&fact).as_deref(),
      Some("failed:www.swisstransfer.com")
    );
    let done = vec![tool_msg(3105, "completed")];
    assert_eq!(
      muse_activity_result(&muse_latest_tool_activity(&done, &base).unwrap()).as_deref(),
      Some("completed:www.swisstransfer.com")
    );
    // Non-browser tool terminal earns no Browser label.
    let mut tool_only = tool_msg(3105, "completed");
    tool_only.payload =
      serde_json::json!({"kind":"tool","data":{"status":"completed","title":"x"}});
    assert!(muse_activity_result(
      &muse_latest_tool_activity(&[tool_only], &base).unwrap()
    )
    .is_none());
    // Old tool event at/below baseline never holds a new turn.
    let old = vec![tool_msg(3090, "working"), text_msg(3104, "halo")];
    assert!(muse_should_hold_for_tool(&old, &base).is_none());
    // Fast final with media presentation (no browser task) no hold.
    let mut media_pres = tool_msg(3105, "working");
    media_pres.payload = serde_json::json!({"kind":"presentation","data":{}});
    let fast = vec![text_msg(3104, "Sudah"), media_pres];
    assert!(muse_should_hold_for_tool(&fast, &base).is_none());
    // Audit (a): resume baseline snapshot contains the active
    // browser presentation; the carried activity survives it, and
    // an old turn's browser before the prompt anchor does not.
    let mut prompt = text_msg(3101, "upload ke host baru");
    prompt.is_user = true;
    prompt.role = "user".to_string();
    prompt.event_name = "message.user".to_string();
    let snapshot = vec![
      tool_msg(3050, "working"),
      prompt,
      text_msg(3104, "lagi kuupload"),
      tool_msg(3105, "working"),
    ];
    let carried = muse_carried_resume_activity(&snapshot, "upload ke host baru")
      .expect("carried");
    assert_eq!(carried.seq, 3105);
    assert!(!carried.terminal);
    let only_old = vec![tool_msg(3050, "working"), snapshot[1].clone()];
    assert!(muse_carried_resume_activity(&only_old, "upload ke host baru").is_none());
  }
  use super::*;

  #[test]
  fn muse_v0558_auth_check_classification() {
    // Proof of a dead session -> NeedsAuth.
    assert!(matches!(
      classify_auth_check_response(401, ""),
      ProtocolOutcome::NeedsAuth(_)
    ));
    assert!(matches!(
      classify_auth_check_response(200, "{\"ok\":false}"),
      ProtocolOutcome::NeedsAuth(_)
    ));
    assert!(matches!(
      classify_auth_check_response(200, "{\"ok\":true}"),
      ProtocolOutcome::Ok(true)
    ));
    // Failed checks keep the stored state — never NeedsAuth.
    for (status, body) in [
      (403, "{\"ok\":false}"),
      (429, "{\"ok\":false,\"error\":\"rate limited\"}"),
      (500, "{\"ok\":false}"),
      (502, "{\"ok\":false,\"error\":\"bad gateway\"}"),
      (200, "not json"),
      (200, "{\"unexpected\":1}"),
      (404, ""),
    ] {
      assert!(
        matches!(
          classify_auth_check_response(status, body),
          ProtocolOutcome::FallbackWebView(_)
        ),
        "HTTP {status} must be a failed check, not a logout"
      );
    }
  }

  #[test]
  fn pb_codec_roundtrip_and_noise_pattern_valid() {
    let encoded = PbWriter::new()
      .uint(1, 42)
      .string(2, "/chat/stream")
      .bool(5, true)
      .finish();
    let decoded = pb_decode(&encoded).unwrap();
    assert_eq!(pb_get(&decoded, 1).unwrap().int, Some(42));
    assert_eq!(pb_get(&decoded, 2).unwrap().bytes, Some(b"/chat/stream".as_slice()));
    assert_eq!(pb_get(&decoded, 5).unwrap().int, Some(1));
    assert!(snow::Builder::new(NOISE_PATTERN.parse().unwrap()).generate_keypair().is_ok());

    assert_eq!(
      resolve_noise_ws_url("https://us-east.metaaivm.com").as_str(),
      "wss://us-east.metaaivm.com/v1/noise"
    );
    assert_eq!(
      resolve_noise_ws_url("gw2.metaaivm.com:8443").as_str(),
      "wss://gw2.metaaivm.com:8443/v1/noise"
    );
    assert_eq!(resolve_noise_ws_url("vm-123.internal").as_str(), DEFAULT_MUSE_NOISE_WS);
    assert_eq!(resolve_noise_ws_url("10.0.0.5:8080").as_str(), DEFAULT_MUSE_NOISE_WS);
    assert_eq!(resolve_noise_ws_url("").as_str(), DEFAULT_MUSE_NOISE_WS);
  }

  #[test]
  fn parse_muse_subscription_rsc_extracts_usage_and_topup() {
    let rsc = "0:[\"$\",\"$L1\",null,{}]\n1:{\"subscription\":{\"subscriptionType\":\"PAID\",\"tier\":{\"name\":\"Plus\"},\"usage\":{\"state\":\"ACTIVE\",\"percentUsed\":42.4,\"quotaStatus\":\"NORMAL\"},\"topupBalance\":30,\"topupTotal\":100}}\n";
    let (qt, rem, detail) = parse_muse_subscription_response(rsc).expect("should parse rsc");
    assert_eq!(qt.as_deref(), Some("Used 42%"));
    assert_eq!(rem, Some(58));
    assert_eq!(detail.plan_label, "Plus");
    assert_eq!(detail.plan_used_percent, Some(42));
    assert_eq!(detail.extra_label.as_deref(), Some("Extra usage quota"));
    assert_eq!(detail.extra_value.as_deref(), Some("Used 70%"));
    assert_eq!(detail.extra_used_percent, Some(70));
    assert_eq!(
      extract_muse_sub_action_id_from_script("createServerReference)(\"40e0249eeae158685b6a8d0c3b203f53dd4f2c7d63\",\"x\",\"fetchSubscriptionAction\")").as_deref(),
      Some("40e0249eeae158685b6a8d0c3b203f53dd4f2c7d63")
    );
  }

  // Stack v0.5.12 (P0-1): muse_detect_reply ports the dry-test
  // simulation (stack-drytest/poller_sim.py). The key cases: oldest-
  // and newest-first orderings, missing seq, role spellings, text in
  // alternate fields, history lag, and the old logic's mis-attribution
  // (newest-first full history without seq used to return the OLD
  // assistant message as the reply).
  fn detect_case(val: serde_json::Value, baseline_val: serde_json::Value, prompt: &str) -> Option<String> {
    detect_case_sent(val, baseline_val, prompt, None)
  }

  // Stack v0.5.20 (A2): detect_case with an explicit sent id (the
  // harness extracts this helper too — see EXTRA_HELPERS).
  fn detect_case_sent(
    val: serde_json::Value,
    baseline_val: serde_json::Value,
    prompt: &str,
    sent_id: Option<&str>,
  ) -> Option<String> {
    let base = muse_parse_history(&baseline_val).0;
    let baseline = MuseHistoryBaseline::from_messages(&base);
    let msgs = muse_parse_history(&val).0;
    muse_detect_reply(&msgs, &baseline, prompt, false, sent_id).map(|i| msgs[i].text.clone())
  }


  // Stack v0.5.90: fixture of the 2026-12-29 Blocked log. History
  // 3075-3083, prompt "mana" seq 3080, final reply seq 3081 done.
  fn v0590_blocked_history() -> Vec<MuseHistoryMessage> {
    let val = serde_json::json!({"messages": [
      {"role": "user", "text": "tolong buatin gambar upload ke gofile", "seq": 3075},
      {"role": "assistant", "text": "Siap, kubaca konteks grupnya dulu", "seq": 3076, "status": "completed"},
      {"role": "user", "text": "mana", "seq": 3080},
      {"role": "assistant", "text": "Ini King, sudah kuupload ke Gofile:", "seq": 3081, "status": "completed"},
    ]});
    muse_parse_history(&val).0
  }

  #[test]
  fn v0590_resume_baseline_before_decide_keeps_reply_detectable() {
    // Baseline snapshot taken before decide (history up to the
    // prompt, seq 3080): the final reply 3081 is outside it.
    let msgs = v0590_blocked_history();
    let pre: Vec<MuseHistoryMessage> =
      msgs.iter().filter(|m| m.seq <= 3080).cloned().collect();
    let baseline = MuseHistoryBaseline::from_messages(&pre);
    assert_eq!(baseline.max_seq, 3080);
    let idx = muse_detect_reply(&msgs, &baseline, "mana", true, None)
      .expect("final reply must be detected");
    assert_eq!(msgs[idx].seq, 3081);
  }

  #[test]
  fn v0590_resume_already_decided_truncates_baseline_at_prompt() {
    // Monitor decided first: snapshot already contains 3081. The
    // truncated baseline stops at the prompt so the poller sees it.
    let msgs = v0590_blocked_history();
    let truncated = muse_resume_baseline_msgs(&msgs, "mana", true);
    let baseline = MuseHistoryBaseline::from_messages(&truncated);
    assert_eq!(baseline.max_seq, 3080);
    let idx = muse_detect_reply(&msgs, &baseline, "mana", true, None)
      .expect("already-finished reply must be detected");
    assert_eq!(msgs[idx].seq, 3081);
    // Still pending: full snapshot, nothing truncated.
    let full = muse_resume_baseline_msgs(&msgs, "mana", false);
    assert_eq!(MuseHistoryBaseline::from_messages(&full).max_seq, 3081);
  }

  #[test]
  fn v0590_existing_done_reply_guard_for_sync() {
    let msgs = v0590_blocked_history();
    let idx = muse_existing_done_reply_idx(&msgs, "mana", true)
      .expect("done reply after prompt");
    assert_eq!(msgs[idx].seq, 3081);
    // No reply after the newest prompt yet: guard stays quiet, and
    // the previous turn's ack is never taken for the new prompt.
    let pending = serde_json::json!({"messages": [
      {"role": "user", "text": "tolong buatin gambar", "seq": 3075},
      {"role": "assistant", "text": "Siap", "seq": 3076, "status": "completed"},
      {"role": "user", "text": "mana", "seq": 3080},
    ]});
    let pending = muse_parse_history(&pending).0;
    assert_eq!(muse_existing_done_reply_idx(&pending, "mana", true), None);
  }

  #[test]
  fn muse_detect_reply_oldest_first_with_seq() {
    let base = serde_json::json!({"messages": [
      {"role": "user", "text": "old q", "seq": 1},
      {"role": "assistant", "text": "old reply", "seq": 2},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "user", "text": "old q", "seq": 1},
      {"role": "assistant", "text": "old reply", "seq": 2},
      {"role": "user", "text": "new q", "seq": 3},
      {"role": "assistant", "text": "new reply", "seq": 4},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("new reply"));
  }

  #[test]
  fn muse_detect_reply_newest_first_with_seq() {
    let base = serde_json::json!({"messages": [
      {"role": "assistant", "text": "old reply", "seq": 2},
      {"role": "user", "text": "old q", "seq": 1},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "assistant", "text": "new reply", "seq": 4},
      {"role": "user", "text": "new q", "seq": 3},
      {"role": "assistant", "text": "old reply", "seq": 2},
      {"role": "user", "text": "old q", "seq": 1},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("new reply"));
  }

  #[test]
  fn muse_detect_reply_newest_first_without_seq_no_misattribution() {
    // The old logic returned "old reply" here (newest-first, no seq).
    let base = serde_json::json!({"messages": [
      {"role": "assistant", "text": "old reply"},
      {"role": "user", "text": "old q"},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "assistant", "text": "new reply"},
      {"role": "user", "text": "new q"},
      {"role": "assistant", "text": "old reply"},
      {"role": "user", "text": "old q"},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("new reply"));
  }

  #[test]
  fn muse_detect_reply_alt_role_and_fields() {
    // Role "model", prompt in a `message` field, reply text in a
    // `content` parts array.
    let base = serde_json::json!({"messages": [
      {"role": "user", "message": "old q"},
      {"role": "model", "content": [{"text": "old reply"}]},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "user", "message": "old q"},
      {"role": "model", "content": [{"text": "old reply"}]},
      {"role": "user", "message": "new q"},
      {"role": "model", "content": [{"text": "new reply"}]},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("new reply"));
  }

  #[test]
  fn muse_detect_reply_prompt_missing_uses_newest_unseen() {
    // History lag: the prompt is not in history yet; the newest
    // assistant message not in the baseline is the reply.
    let base = serde_json::json!({"messages": [
      {"role": "user", "text": "old q"},
      {"role": "assistant", "text": "old reply"},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "user", "text": "old q"},
      {"role": "assistant", "text": "old reply"},
      {"role": "assistant", "text": "new reply"},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("new reply"));
  }

  #[test]
  fn muse_detect_reply_duplicate_text_distinguished_by_id() {
    // Same text as the old reply, but a different message id — the new
    // one is the reply (baseline excludes by id, not text).
    let base = serde_json::json!({"messages": [
      {"role": "user", "text": "old q"},
      {"role": "assistant", "text": "hai", "id": "m1"},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "user", "text": "old q"},
      {"role": "assistant", "text": "hai", "id": "m1"},
      {"role": "user", "text": "new q"},
      {"role": "assistant", "text": "hai", "id": "m2"},
    ]});
    assert_eq!(detect_case(now, base, "new q").as_deref(), Some("hai"));
  }

  #[test]
  fn muse_prompt_matching_strong_prefix_and_weak_tail() {
    // Strong: history stored a truncated prompt (prefix, both long).
    let prompt = "x".repeat(200);
    let hist = "x".repeat(150);
    assert!(muse_prompt_matches_strong(&hist, &prompt));
    // Weak tail: same tail, different head (strong must fail).
    // Stack v0.5.13 (P0-4): the weak match is now the TAIL — every
    // turn in one side chat shares the [Konteks grup] head, so a head
    // match could attach to any earlier turn.
    let prompt2 = format!("head one {}", "b".repeat(100));
    let hist2 = format!("head two {}", "b".repeat(100));
    assert!(!muse_prompt_matches_strong(&hist2, &prompt2));
    assert!(muse_prompt_matches_weak(&hist2, &prompt2));
    // Same head but different tail must NOT match weakly any more.
    let prompt3 = format!("{} tail one", "a".repeat(100));
    let hist3 = format!("{} tail two", "a".repeat(100));
    assert!(!muse_prompt_matches_weak(&hist3, &prompt3));
    // Short prompts never match by prefix/tail.
    assert!(!muse_prompt_matches_strong("tes", "tes panjang sekali"));
    assert!(!muse_prompt_matches_weak("tes", "tes panjang sekali"));
  }

  #[test]
  fn muse_prompt_tail_anchor_extracts_question() {
    // The question after the marker is the anchor; the shared head is
    // not. Stack v0.5.13 (P0-4).
    let prompt = "[Konteks grup] Grup chat 2. [Mode grup — simpan ke memory] Paralel. [Pertanyaan saat ini] apasih yang bikin stuck gini";
    assert_eq!(
      muse_prompt_tail_anchor(prompt).as_deref(),
      Some("apasih yang bikin stuck gini")
    );
    // No marker: fall back to the last 200 chars.
    let plain = "a".repeat(50) + " unique question tail here";
    let anchor = muse_prompt_tail_anchor(&plain).unwrap();
    assert!(anchor.contains("unique question tail here"));
    // Too short to anchor safely.
    assert!(muse_prompt_tail_anchor("tes").is_none());
    assert!(muse_prompt_tail_anchor("[Pertanyaan saat ini] ok").is_none());
  }

  #[test]
  fn muse_detect_reply_tail_anchor_beats_shared_head() {
    // Two turns share the identical [Konteks grup] head and differ only
    // in the question — the poller must attach to THIS turn's prompt,
    // not the earlier one. Stack v0.5.13 (P0-4).
    let head = "[Konteks grup] Grup chat 2. [Mode grup — simpan ke memory] Paralel. ";
    let base = serde_json::json!({"messages": [
      {"role": "user", "text": format!("{head}[Pertanyaan saat ini] pertanyaan pertama")},
      {"role": "assistant", "text": "jawaban pertama"},
    ]});
    let now = serde_json::json!({"messages": [
      {"role": "user", "text": format!("{head}[Pertanyaan saat ini] pertanyaan pertama")},
      {"role": "assistant", "text": "jawaban pertama"},
      {"role": "user", "text": format!("{head}[Pertanyaan saat ini] pertanyaan kedua")},
      {"role": "assistant", "text": "jawaban kedua"},
    ]});
    let prompt = format!("{head}[Pertanyaan saat ini] pertanyaan kedua");
    assert_eq!(detect_case(now, base, &prompt).as_deref(), Some("jawaban kedua"));
  }

  #[test]
  fn muse_parse_history_new_fields_and_envelope() {
    // Stack v0.5.13 (P0-3): fragments, response.text, role from `from`,
    // and a nested envelope (data.chat.messages) the known keys miss.
    let val = serde_json::json!({"data": {"chat": {"messages": [
      {"from": "user", "fragments": ["halo ", "dunia"]},
      {"from": "assistant", "response": {"text": "jawaban fragmen"}},
      {"speaker": "assistant", "content": [{"content": {"text": "jawaban bersarang"}}]},
      {"type": "text", "text": "tipe text bukan peran"},
      {"type": "assistant", "text": "peran dari type"},
    ]}}});
    let (msgs, path) = muse_parse_history(&val);
    assert_eq!(path, "generic-scan:data.chat.messages");
    assert_eq!(msgs.len(), 5);
    assert!(msgs[0].is_user);
    assert_eq!(msgs[0].text, "halo dunia");
    assert_eq!(msgs[1].text, "jawaban fragmen");
    assert_eq!(msgs[2].text, "jawaban bersarang");
    // `type: "text"` is ignored as a role (it is a part kind, not a
    // speaker); `type: "assistant"` is accepted as a role.
    assert_eq!(msgs[3].role, "");
    assert_eq!(msgs[3].text, "tipe text bukan peran");
    assert_eq!(msgs[4].role, "assistant");
    assert_eq!(msgs[4].text, "peran dari type");
  }

  #[test]
  fn muse_history_shape_summary_counts() {
    let val = serde_json::json!({"messages": [
      {"role": "user", "text": "q1", "seq": 1, "id": "a"},
      {"role": "assistant", "text": "r1", "seq": 2, "id": "b"},
      {"role": "user", "text": "q2", "seq": 3},
    ]});
    let (msgs, path) = muse_parse_history(&val);
    assert_eq!(path, "messages");
    let summary = muse_history_shape_summary(&msgs);
    assert!(summary.contains("count=3"));
    assert!(summary.contains("seq_real=3"));
    assert!(summary.contains("ids=2"));
    assert!(summary.contains("oldest-first"));
  }

  // Stack v0.5.14 (P0-1): the shapes the analysis proved unreadable
  // (Kasus B/D/E/G/N) must now extract "Siap" and be detected.
  #[test]
  fn muse_history_message_text_content_object() {
    // Kasus B/G: `content` as an object {"type":"text","text":"Siap"}.
    let prompt = "[Konteks grup] Grup chat 3. Pertanyaan: tes";
    let now = serde_json::json!({"messages": [
      {"role": "user", "text": prompt, "seq": 1},
      {"role": "assistant", "content": {"type": "text", "text": "Siap"}, "seq": 2},
    ]});
    assert_eq!(detect_case(now, serde_json::json!({"messages": []}), prompt).as_deref(), Some("Siap"));
    // Bare {"text": ...} object and nested {"content": {"text": ...}}.
    let (t, _) = muse_history_message_text(&serde_json::json!({"content": {"text": "dalam"}}));
    assert_eq!(t, "dalam");
    let (t, _) = muse_history_message_text(&serde_json::json!({"content": {"content": {"text": "sarang"}}}));
    assert_eq!(t, "sarang");
  }

  #[test]
  fn muse_history_message_text_response_content_and_fragments() {
    // Kasus E: response.content (array) without response.text.
    let prompt = "tes";
    let now_e = serde_json::json!({"messages": [
      {"role": "user", "text": "tes", "seq": 1},
      {"role": "assistant", "response": {"content": [{"text": "Siap"}]}, "seq": 2},
    ]});
    assert_eq!(detect_case(now_e, serde_json::json!({"messages": []}), prompt).as_deref(), Some("Siap"));
    // Kasus N: fragments in SSE-patch form {"p":...,"o":"APPEND","v":...}.
    let now_n = serde_json::json!({"messages": [
      {"role": "user", "text": "tes", "seq": 1},
      {"role": "assistant", "fragments": [
        {"p": "response/fragments/-1/content", "o": "APPEND", "v": "Si"},
        {"p": "response/fragments/0/content", "o": "APPEND", "v": "ap"},
      ], "seq": 2},
    ]});
    assert_eq!(detect_case(now_n, serde_json::json!({"messages": []}), prompt).as_deref(), Some("Siap"));
    // Kasus D: fragments without a `text` key but with `v`.
    let (t, _) = muse_history_message_text(
      &serde_json::json!({"fragments": [{"v": "fragmen"}]}),
    );
    assert_eq!(t, "fragmen");
  }

  #[test]
  fn muse_find_message_array_scores_messages_over_chats() {
    // Kasus J: `result` holds both "chats" (5 previews, text only)
    // and "messages" (2 real messages, role + text). The v0.5.13
    // scan took "chats" (alphabetically first) and counted 5. The
    // scored scan must take "messages" (6 > 5) and detect the reply.
    let prompt = "[Konteks grup] Grup chat 3. Pertanyaan: tes";
    let val = serde_json::json!({"ok": true, "result": {
      "chats": [
        {"text": "c1"}, {"text": "c2"}, {"text": "c3"}, {"text": "c4"}, {"text": "c5"},
      ],
      "messages": [
        {"role": "user", "text": prompt, "seq": 1},
        {"role": "assistant", "text": "Siap", "seq": 2},
      ],
    }});
    let (msgs, path) = muse_parse_history(&val);
    assert_eq!(path, "generic-scan:result.messages");
    assert_eq!(msgs.len(), 2);
    assert_eq!(detect_case(val, serde_json::json!({"messages": []}), prompt).as_deref(), Some("Siap"));
  }

  #[test]
  fn muse_parse_history_skips_zero_score_envelope() {
    // A known envelope whose array scores 0 (no role/text keys) must
    // not shadow the real list found by the scan.
    let val = serde_json::json!({"messages": [{"id": 1}, {"id": 2}], "data": {"messages": [
      {"role": "user", "text": "tes", "seq": 1},
      {"role": "assistant", "text": "Siap", "seq": 2},
    ]}});
    let (msgs, path) = muse_parse_history(&val);
    assert_eq!(path, "data.messages");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[1].text, "Siap");
  }

  // Stack v0.5.15 (§12.4): the REAL history shape, taken verbatim
  // from muse-cli (an independent client calling the same
  // chat.history with session_id). Entries carry their text in
  // `payload.display_text` (primary) or `payload.content`; the role
  // in `payload.role` / `event_name`; completion in `payload.status`;
  // the reply discriminator in `reply_to_message_id`.
  fn muse_cli_event(
    seq: i64,
    event_name: &str,
    role: &str,
    message_id: &str,
    reply_to: &str,
    display_text: Option<&str>,
    content: Option<&str>,
    status: Option<&str>,
  ) -> serde_json::Value {
    let mut payload = serde_json::json!({
      "role": role,
      "message_id": message_id,
      "reply_to_message_id": reply_to,
      "data": {"videos": [], "images": []},
      "fallback_text": "",
      "resources": [],
    });
    if let Some(t) = display_text {
      payload["display_text"] = serde_json::Value::String(t.to_string());
    }
    if let Some(c) = content {
      payload["content"] = serde_json::Value::String(c.to_string());
    }
    if let Some(s) = status {
      payload["status"] = serde_json::Value::String(s.to_string());
    }
    serde_json::json!({
      "seq": seq,
      "event_name": event_name,
      "role": role,
      "message_id": message_id,
      "reply_to_message_id": reply_to,
      "session_id": "sid-8ef585e0",
      "is_thread": true,
      "occurred_at_ms": 0,
      "display_text_updated_at_ms": 0,
      "display_text": display_text.unwrap_or(""),
      "payload": payload,
    })
  }

  #[test]
  fn muse_cli_chat_events_payload_text_extracted() {
    // The exact phone-log shape (Grup chat 4, "tes" 19:34): user event
    // seq 220 + assistant event seq 221, both text_len=0 in v0.5.14
    // because the extractor never read `payload`.
    let prompt = "[Memori grup] alex.allen1991: Hehe, mau? / alex.miller96: lol / amelia.wright640: Wkwk [Pertanyaan saat ini] tes";
    let val = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "a8bf09e9-1111-2222-3333-444455556666", "", Some(prompt), Some(prompt), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-abc123", "", Some("Siap, King."), Some("Siap, King."), Some("completed")),
    ]}});
    let (msgs, path) = muse_parse_history(&val);
    assert_eq!(path, "result.chat_events");
    assert_eq!(msgs.len(), 2);
    assert!(msgs[0].is_user);
    assert_eq!(msgs[0].text, prompt);
    assert_eq!(msgs[0].text_src, "payload.display_text");
    assert_eq!(msgs[1].text, "Siap, King.");
    assert_eq!(msgs[1].text_src, "payload.display_text");
    assert_eq!(msgs[1].role, "assistant");
    assert_eq!(msgs[1].event_name, "message.assistant");
    assert!(msgs[1].done);
    assert_eq!(msgs[1].id.as_deref(), Some("assistant-abc123"));
    assert_eq!(
      detect_case(val, serde_json::json!({"ok": true, "result": {"chat_events": []}}), prompt)
        .as_deref(),
      Some("Siap, King.")
    );
  }

  #[test]
  fn muse_cli_chat_events_payload_content_fallback() {
    // payload has `content` but no `display_text` — text still
    // extracts, from payload.content.
    let prompt = "tes";
    let val = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", None, Some(prompt), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", None, Some("Siap"), Some("completed")),
    ]}});
    let (msgs, _) = muse_parse_history(&val);
    assert_eq!(msgs[1].text, "Siap");
    assert_eq!(msgs[1].text_src, "payload.content");
    assert_eq!(
      detect_case(val, serde_json::json!({"ok": true, "result": {"chat_events": []}}), prompt)
        .as_deref(),
      Some("Siap")
    );
  }

  #[test]
  fn muse_cli_chat_events_rejects_self_referential_push() {
    // A proactive push points at itself (reply_to == its own id);
    // it is NOT a reply even though it is a completed assistant
    // event with text. The genuine reply after it must win, and a
    // push alone must yield no reply at all.
    let prompt = "tes";
    let push = muse_cli_event(
      221, "message.assistant", "assistant", "assistant-push", "assistant-push",
      Some("proactive"), Some("proactive"), Some("completed"),
    );
    let genuine = muse_cli_event(
      222, "message.assistant", "assistant", "assistant-real", "",
      Some("Siap, King."), Some("Siap, King."), Some("completed"),
    );
    let user = muse_cli_event(
      220, "message.user", "user", "u-1", "", Some(prompt), Some(prompt), Some("completed"),
    );
    let empty = serde_json::json!({"ok": true, "result": {"chat_events": []}});
    let with_both = serde_json::json!({"ok": true, "result": {"chat_events": [user.clone(), push.clone(), genuine.clone()]}});
    assert_eq!(
      detect_case(with_both, empty.clone(), prompt).as_deref(),
      Some("Siap, King.")
    );
    let push_only = serde_json::json!({"ok": true, "result": {"chat_events": [user, push]}});
    assert_eq!(detect_case(push_only, empty, prompt), None);
  }

  #[test]
  fn muse_cli_chat_events_rejects_reply_without_status() {
    // A reply still being written has no status yet (muse-cli waits
    // for "completed") — it must NOT be collected as the reply.
    let prompt = "tes";
    let val = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", Some(prompt), Some(prompt), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", Some("Siap, King."), Some("Siap, King."), None),
    ]}});
    assert_eq!(
      detect_case(val, serde_json::json!({"ok": true, "result": {"chat_events": []}}), prompt),
      None
    );
  }

  // Stack v0.5.17 (d): payload.data media capture — the three
  // defensive shapes (Opsi B). No phone log of a filled payload.data
  // exists yet, so all three are simulated here at the parse level
  // (download behaviour needs the network and is NOT covered by
  // these tests).
  fn muse_cli_event_with_data(
    seq: i64,
    event_name: &str,
    role: &str,
    message_id: &str,
    reply_to: &str,
    display_text: &str,
    data: serde_json::Value,
    resources: serde_json::Value,
  ) -> serde_json::Value {
    let mut ev = muse_cli_event(
      seq,
      event_name,
      role,
      message_id,
      reply_to,
      Some(display_text),
      Some(display_text),
      Some("completed"),
    );
    ev["payload"]["data"] = data;
    ev["payload"]["resources"] = resources;
    ev
  }

  fn muse_payload_data_history(assistant: serde_json::Value) -> (Vec<MuseHistoryMessage>, String) {
    let user = muse_cli_event(
      220,
      "message.user",
      "user",
      "u-1",
      "",
      Some("bikinin gambar kucing"),
      Some("bikinin gambar kucing"),
      Some("completed"),
    );
    let val = serde_json::json!({"ok": true, "result": {"chat_events": [user, assistant]}});
    muse_parse_history(&val)
  }

  #[test]
  fn muse_payload_data_images_string_url() {
    // Shape (i): images as plain URL strings — the URL must be
    // captured even though the text came from payload.display_text
    // (the old code returned parts = [] on that arm).
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini gambarnya",
      serde_json::json!({"videos": [], "images": ["https://muse.ai/fs/raw/a.png"]}),
      serde_json::json!([]),
    );
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].text, "Ini gambarnya");
    assert_eq!(msgs[1].text_src, "payload.display_text");
    assert_eq!(msgs[1].parts.len(), 1);
    let part = &msgs[1].parts[0];
    assert_eq!(
      part.get("url").and_then(|v| v.as_str()),
      Some("https://muse.ai/fs/raw/a.png")
    );
    assert!(muse_part_is_media(part, "https://muse.ai/fs/raw/a.png"));
    assert_eq!(muse_part_kind(part, "https://muse.ai/fs/raw/a.png"), "image");
  }

  #[test]
  fn muse_payload_data_images_object_form() {
    // Shape (ii): images as {url, name, mime_type} objects — the
    // object must be normalized with name/MIME preserved.
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini gambarnya",
      serde_json::json!({"videos": [], "images": [{"url": "https://muse.ai/fs/raw/x.png", "name": "kucing.png", "mime_type": "image/png"}]}),
      serde_json::json!([]),
    );
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].parts.len(), 1);
    let part = &msgs[1].parts[0];
    assert_eq!(
      part.get("url").and_then(|v| v.as_str()),
      Some("https://muse.ai/fs/raw/x.png")
    );
    assert_eq!(
      part.get("name").and_then(|v| v.as_str()),
      Some("kucing.png")
    );
    assert_eq!(
      part.get("mime_type").and_then(|v| v.as_str()),
      Some("image/png")
    );
    assert_eq!(muse_part_kind(part, "https://muse.ai/fs/raw/x.png"), "image");
  }

  #[test]
  fn muse_payload_data_images_id_only_not_fabricated() {
    // Shape (iii): images as {id} only — NO URL must be fabricated.
    // The entry survives as a media_unresolved marker (logged and
    // skipped by the extractor) so the gap stays visible.
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini gambarnya",
      serde_json::json!({"videos": [], "images": [{"id": "abc123"}]}),
      serde_json::json!([]),
    );
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].text, "Ini gambarnya");
    assert_eq!(msgs[1].parts.len(), 1);
    let part = &msgs[1].parts[0];
    assert_eq!(
      part.get("type").and_then(|v| v.as_str()),
      Some("media_unresolved")
    );
    assert_eq!(part.get("id").and_then(|v| v.as_str()), Some("abc123"));
    assert!(part.get("url").is_none());
    assert_eq!(muse_part_media_url(part), None);
  }

  #[test]
  fn muse_payload_data_video_and_file_resources() {
    // Videos as strings + a file carried in top-level `resources`
    // (the phone log proves top-level resources exists on entries).
    let mut assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini videonya dan dokumennya",
      serde_json::json!({"videos": ["https://cdn.example.com/v.mp4"], "images": []}),
      serde_json::json!([]),
    );
    assistant["resources"] = serde_json::json!([
      {"url": "https://muse.ai/fs/raw/doc.pdf", "name": "laporan.pdf", "mime_type": "application/pdf"},
    ]);
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].parts.len(), 2);
    let video = &msgs[1].parts[0];
    assert_eq!(muse_part_kind(video, "https://cdn.example.com/v.mp4"), "video");
    assert!(muse_part_is_media(video, "https://cdn.example.com/v.mp4"));
    let file = &msgs[1].parts[1];
    assert_eq!(muse_part_kind(file, "https://muse.ai/fs/raw/doc.pdf"), "file");
    assert!(muse_part_is_media(file, "https://muse.ai/fs/raw/doc.pdf"));
    assert_eq!(
      file.get("name").and_then(|v| v.as_str()),
      Some("laporan.pdf")
    );
  }

  #[test]
  fn muse_payload_data_relative_url_resolved_to_muse_origin() {
    // A relative /fs/raw/... URL is anchored on the Muse origin
    // (MUSE_ORIGIN, verified in protocol_muse.rs) — not left raw,
    // or the group view would fetch it from the Tauri origin.
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini gambarnya",
      serde_json::json!({"videos": [], "images": ["/fs/raw/abc.png"]}),
      serde_json::json!([]),
    );
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].parts.len(), 1);
    assert_eq!(
      msgs[1].parts[0].get("url").and_then(|v| v.as_str()),
      Some("https://muse.ai/fs/raw/abc.png")
    );
  }

  #[test]
  fn muse_cli_chat_events_two_turns_with_baseline() {
    // The phone re-poll shape (19:53): 4 events, seq 220-223. With
    // the first turn as baseline, the second turn's reply is found.
    let prompt1 = "tes";
    let prompt2 = "ini kenapa ya";
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", Some(prompt1), Some(prompt1), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", Some("Siap, King."), Some("Siap, King."), Some("completed")),
    ]}});
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", Some(prompt1), Some(prompt1), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", Some("Siap, King."), Some("Siap, King."), Some("completed")),
      muse_cli_event(222, "message.user", "user", "u-2", "", Some(prompt2), Some(prompt2), Some("completed")),
      muse_cli_event(223, "message.assistant", "assistant", "assistant-2", "", Some("Itu karena parser belum baca payload."), Some("Itu karena parser belum baca payload."), Some("completed")),
    ]}});
    assert_eq!(
      detect_case(now, base, prompt2).as_deref(),
      Some("Itu karena parser belum baca payload.")
    );
  }

  // --- Stack v0.5.18 (F5): plain URLs in a reply become file links. ---

  #[test]
  fn muse_plain_url_gofile_becomes_file_link() {
    // The proven Grup chat 4 shape: "Ini, King." + a bare Gofile link.
    // No resolve/download — the URL is attached as-is as a file link.
    let out = extract_plain_url_media("Ini, King. https://gofile.io/d/eXU5hhMG");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, "file");
    assert_eq!(out[0].url, "https://gofile.io/d/eXU5hhMG");
    assert_eq!(out[0].name.as_deref(), Some("gofile.io"));
  }

  #[test]
  fn muse_plain_url_direct_file_keeps_filename() {
    let out =
      extract_plain_url_media("Ini filenya: https://example.com/files/thesis-review-science.md");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, "file");
    assert_eq!(out[0].name.as_deref(), Some("thesis-review-science.md"));
  }

  #[test]
  fn muse_plain_url_markdown_link_not_double_counted() {
    // A markdown target is extract_markdown_media's job, not F5's.
    let out = extract_plain_url_media("![alt](https://cdn.example.com/a.png)");
    assert_eq!(out.len(), 0);
    let out = extract_plain_url_media("[lihat](https://example.com/doc.pdf)");
    assert_eq!(out.len(), 0);
  }

  #[test]
  fn muse_plain_url_thread_link_skipped() {
    let out = extract_plain_url_media("cek di https://muse.ai/thread/abc123 ya");
    assert_eq!(out.len(), 0);
  }

  #[test]
  fn muse_plain_url_dedup_and_trailing_punct() {
    // Same URL twice + a sentence-final period: one clean attachment.
    let out = extract_plain_url_media(
      "Linknya https://gofile.io/d/eXU5hhMG. Sekali lagi https://gofile.io/d/eXU5hhMG",
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].url, "https://gofile.io/d/eXU5hhMG");
  }

  #[test]
  fn muse_plain_url_multibyte_text_does_not_panic() {
    // Stack v0.5.56 regression: the byte-walking scanner sliced
    // `text[i..]` at every byte; inside a multibyte char (em dash,
    // emoji) that panics on a non-char-boundary and killed the turn
    // task (Ngobrol round stuck at 1/10, 2026-12-12). The exact
    // Amelia shape first: em dash, no URL at all.
    let out = extract_plain_url_media(
      "Aku tetap tim malam, tapi ngerti Allen — pagi buat rapi, malam buat ide liar.",
    );
    assert_eq!(out.len(), 0);
    // Emoji + mention + a real URL after multibyte text: the URL is
    // still found, the e-mail mention is not a card.
    let out = extract_plain_url_media(
      "Siap 🎉 — cek @alex.allen1991@haimail.top, filenya di https://gofile.io/d/eXU5hhMG ya ✨",
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].url, "https://gofile.io/d/eXU5hhMG");
    // Bare domain after multibyte text still resolves.
    let out = extract_plain_url_media("Menurutku — facebook.com saja cukup.");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].url, "https://facebook.com");
    // Markdown link with multibyte alt text: still skipped here
    // (extract_markdown_media owns it), no panic.
    let out = extract_plain_url_media("![gambar — keren 🎉](https://cdn.example.com/a.png)");
    assert_eq!(out.len(), 0);
  }

  // --- Stack v0.5.18 (F4/H1a): a file entry with no URL and no id,
  // only a name + inline content, is accepted (not discarded). ---

  #[test]
  fn muse_inline_file_no_url_no_id_accepted() {
    // The proven Grup chat 4 shape: thesis-review-science.md with its
    // text rendered in the preview, no URL, no id.
    let entry = serde_json::json!({
      "name": "thesis-review-science.md",
      "content": "# Thesis Review: Sains\nTesis Utama: Sains berkembang bukan karena jawaban pasti.",
    });
    let part = muse_normalize_payload_media_entry(&entry, "file").unwrap();
    assert_eq!(
      part.get("type").and_then(|v| v.as_str()),
      Some("media_inline_content")
    );
    assert_eq!(
      part.get("name").and_then(|v| v.as_str()),
      Some("thesis-review-science.md")
    );
    assert!(part
      .get("content")
      .and_then(|v| v.as_str())
      .is_some_and(|c| c.contains("Tesis Utama")));
    // The same entry riding in payload.data.files reaches the poller.
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Oke, ini file-nya, King.",
      serde_json::json!({"files": [entry]}),
      serde_json::json!([]),
    );
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].parts.len(), 1);
    assert_eq!(
      msgs[1].parts[0].get("type").and_then(|v| v.as_str()),
      Some("media_inline_content")
    );
  }

  // --- Stack v0.5.18 (H1b/H1d/H1e): content[] kept, resources map
  // recursed, variants.original read. ---

  #[test]
  fn muse_display_text_keeps_content_parts() {
    // display_text non-empty AND payload.content[] carries a file part
    // — the old code returned payload_media only and dropped it.
    let mut assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Oke, ini file-nya, King.",
      serde_json::json!({"images": [], "videos": [], "files": []}),
      serde_json::json!([]),
    );
    assistant["payload"]["content"] = serde_json::json!([
      {"type": "text", "text": "Oke, ini file-nya, King."},
      {"type": "file", "url": "https://muse.ai/fs/raw/thesis-review-science.md", "name": "thesis-review-science.md", "mime_type": "text/markdown"},
    ]);
    let (msgs, _) = muse_payload_data_history(assistant);
    assert_eq!(msgs[1].text, "Oke, ini file-nya, King.");
    assert_eq!(msgs[1].text_src, "payload.display_text");
    assert!(
      msgs[1].parts.iter().any(|p| p
        .get("url")
        .and_then(|v| v.as_str())
        == Some("https://muse.ai/fs/raw/thesis-review-science.md")),
      "content[] file part must survive the display_text arm"
    );
  }

  #[test]
  fn muse_resources_object_map_recursed() {
    // resources as an object-map {name -> entry} (H1d), not an array.
    let assistant = muse_cli_event_with_data(
      221,
      "message.assistant",
      "assistant",
      "assistant-1",
      "",
      "Ini dokumennya",
      serde_json::json!({"images": [], "videos": [], "files": []}),
      serde_json::json!({"laporan.pdf": {"url": "https://muse.ai/fs/raw/laporan.pdf", "name": "laporan.pdf", "mime_type": "application/pdf"}}),
    );
    // muse_cli_event_with_data puts resources under payload.resources;
    // the object-map form must be recursed into its values.
    let (msgs, _) = muse_payload_data_history(assistant);
    assert!(
      msgs[1].parts.iter().any(|p| p
        .get("name")
        .and_then(|v| v.as_str())
        == Some("laporan.pdf")),
      "resources object-map entry must be captured"
    );
  }

  #[test]
  fn muse_variants_original_url_read() {
    // muse-cli's media shape: no top-level url/id, but
    // variants.original carries the fetchable URL (H1e).
    let part = serde_json::json!({
      "path": "sandbox://workspace/imagine_media/x.png",
      "mime_type": "image/png",
      "variants": {"original": "https://vm123.metaaivm.com/media/raw/workspace/imagine_media/x.png"},
    });
    assert_eq!(
      muse_part_media_url(&part).as_deref(),
      Some("https://vm123.metaaivm.com/media/raw/workspace/imagine_media/x.png")
    );
  }

  // --- Stack v0.5.18 (H2): media from ALL new assistant messages. ---

  #[test]
  fn muse_collect_new_assistant_parts_all_messages() {
    // Turn 1 is the baseline; turn 2 has a text reply (no parts) AND a
    // separate file-only message (parts, empty text) — the collector
    // must return the file message's parts, not just the candidate's.
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", Some("tes"), Some("tes"), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", Some("Siap, King."), Some("Siap, King."), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let mut file_msg = muse_cli_event(
      224,
      "message.assistant",
      "assistant",
      "assistant-3",
      "",
      Some(""),
      Some(""),
      Some("completed"),
    );
    file_msg["payload"]["data"] = serde_json::json!({"files": [
      {"url": "https://muse.ai/fs/raw/thesis-review-science.md", "name": "thesis-review-science.md", "mime_type": "text/markdown"},
    ]});
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(220, "message.user", "user", "u-1", "", Some("tes"), Some("tes"), Some("completed")),
      muse_cli_event(221, "message.assistant", "assistant", "assistant-1", "", Some("Siap, King."), Some("Siap, King."), Some("completed")),
      muse_cli_event(222, "message.user", "user", "u-2", "", Some("kirim file MD nya"), Some("kirim file MD nya"), Some("completed")),
      muse_cli_event(223, "message.assistant", "assistant", "assistant-2", "", Some("Oke, ini file-nya, King."), Some("Oke, ini file-nya, King."), Some("completed")),
      file_msg,
    ]}});
    let (msgs, _) = muse_parse_history(&now);
    let parts = muse_collect_new_assistant_parts(&msgs, &baseline);
    assert_eq!(parts.len(), 1);
    assert_eq!(
      parts[0].get("name").and_then(|v| v.as_str()),
      Some("thesis-review-science.md")
    );
  }

  // Stack v0.5.20 (A1): the history URL carries limit=200 +
  // after_seq when a baseline exists, limit only otherwise.
  #[test]
  fn muse_history_url_after_seq() {
    assert_eq!(
      muse_history_url("sid-8ef585e0", 200, Some(250)),
      "/chat/history?session_id=sid-8ef585e0&limit=200&after_seq=250"
    );
    assert_eq!(
      muse_history_url("sid-8ef585e0", 200, None),
      "/chat/history?session_id=sid-8ef585e0&limit=200"
    );
  }

  // Stack v0.5.20 (A1): mock history with 300 events, baseline 250 —
  // the after_seq window is the last 50 events (not the first 200),
  // and detection over that window finds the reply. (Whether the
  // gateway honours after_seq is phone-proven, not VM-proven.)
  #[test]
  fn muse_detect_reply_after_seq_window_small() {
    let mut events: Vec<serde_json::Value> = Vec::new();
    for seq in 1..=250i64 {
      let role = if seq % 2 == 0 { "assistant" } else { "user" };
      let ev_name = if seq % 2 == 0 { "message.assistant" } else { "message.user" };
      events.push(muse_cli_event(
        seq,
        ev_name,
        role,
        &format!("m-{seq}"),
        "",
        Some(&format!("old message {seq}")),
        Some(&format!("old message {seq}")),
        Some("completed"),
      ));
    }
    let base = serde_json::json!({"ok": true, "result": {"chat_events": events.clone()}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    assert_eq!(baseline.max_seq, 250);
    // 50 new events (seq 251..=300): the prompt at 251, the reply at
    // 252, then filler.
    let mut window: Vec<serde_json::Value> = Vec::new();
    window.push(muse_cli_event(
      251,
      "message.user",
      "user",
      "p-new",
      "",
      Some("kirim file MD nya"),
      Some("kirim file MD nya"),
      Some("completed"),
    ));
    window.push(muse_cli_event(
      252,
      "message.assistant",
      "assistant",
      "r-new",
      "p-new",
      Some("Ini file-nya, King."),
      Some("Ini file-nya, King."),
      Some("completed"),
    ));
    for seq in 253..=300i64 {
      window.push(muse_cli_event(
        seq,
        "message.user",
        "user",
        &format!("m-{seq}"),
        "",
        Some(&format!("filler {seq}")),
        Some(&format!("filler {seq}")),
        Some("completed"),
      ));
    }
    assert_eq!(window.len(), 50);
    let val = serde_json::json!({"ok": true, "result": {"chat_events": window}});
    let (msgs, _) = muse_parse_history(&val);
    let idx = muse_detect_reply(&msgs, &baseline, "kirim file MD nya", false, Some("p-new"));
    assert_eq!(idx.map(|i| msgs[i].text.as_str()), Some("Ini file-nya, King."));
  }

  // Stack v0.5.20 (A2): a late orphan from the previous turn (after
  // this turn's baseline, BEFORE this turn's prompt) must not be
  // mistaken for this turn's reply. With sent_id the anchor excludes
  // it; without sent_id the old strict pass returns it (documents the
  // bug the anchor fixes).
  #[test]
  fn muse_detect_reply_id_anchor_excludes_orphan() {
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(251, "message.assistant", "assistant", "r-orphan", "", Some("jawaban lama"), Some("jawaban lama"), Some("completed")),
      muse_cli_event(252, "message.user", "user", "p-new", "", Some("pertanyaan baru"), Some("pertanyaan baru"), Some("completed")),
      muse_cli_event(253, "message.assistant", "assistant", "r-new", "p-new", Some("jawaban baru"), Some("jawaban baru"), Some("completed")),
    ]}});
    let (msgs, _) = muse_parse_history(&now);
    let with_id = muse_detect_reply(&msgs, &baseline, "pertanyaan baru", false, Some("p-new"));
    assert_eq!(with_id.map(|i| msgs[i].text.as_str()), Some("jawaban baru"));
    let without_id = muse_detect_reply(&msgs, &baseline, "pertanyaan baru", false, None);
    assert_eq!(without_id.map(|i| msgs[i].text.as_str()), Some("jawaban lama"));
  }

  // Stack v0.5.20 (A2): the send echo (id == reply_to == sent_id) is
  // never a reply candidate — the anchor sits on it and the reply
  // search starts at anchor + 1. With only the echo present, nothing
  // is detected yet.
  #[test]
  fn muse_detect_reply_echo_not_a_candidate() {
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let echo_only = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(251, "message.user", "user", "s1", "s1", Some("pertanyaan baru"), Some("pertanyaan baru"), Some("completed")),
    ]}});
    let (msgs, _) = muse_parse_history(&echo_only);
    assert_eq!(
      muse_detect_reply(&msgs, &baseline, "pertanyaan baru", false, Some("s1")),
      None
    );
    let with_reply = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(251, "message.user", "user", "s1", "s1", Some("pertanyaan baru"), Some("pertanyaan baru"), Some("completed")),
      muse_cli_event(252, "message.assistant", "assistant", "r1", "s1", Some("jawabannya"), Some("jawabannya"), Some("completed")),
    ]}});
    let (msgs2, _) = muse_parse_history(&with_reply);
    let idx = muse_detect_reply(&msgs2, &baseline, "pertanyaan baru", false, Some("s1"));
    assert_eq!(idx.map(|i| msgs2[i].text.as_str()), Some("jawabannya"));
  }

  // Stack v0.5.20 (A2): self-referential detection, direct.
  #[test]
  fn muse_is_self_referential_echo_direct() {
    let ev = muse_cli_event(
      251,
      "message.assistant",
      "assistant",
      "a",
      "a",
      Some("x"),
      Some("x"),
      Some("completed"),
    );
    let (msgs, _) = muse_parse_history(&serde_json::json!({"messages": [ev]}));
    assert!(muse_is_self_referential_echo(&msgs[0]));
    let ev2 = muse_cli_event(
      252,
      "message.assistant",
      "assistant",
      "b",
      "a",
      Some("y"),
      Some("y"),
      Some("completed"),
    );
    let (msgs2, _) = muse_parse_history(&serde_json::json!({"messages": [ev2]}));
    assert!(!muse_is_self_referential_echo(&msgs2[0]));
  }

  // Stack v0.5.20 (A2): a self-referential assistant event (and a
  // user echo) with parts is excluded from media candidates too.
  #[test]
  fn muse_collect_new_assistant_parts_excludes_echo() {
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let mut self_ref = muse_cli_event(
      251,
      "message.assistant",
      "assistant",
      "x",
      "x",
      Some("push"),
      Some("push"),
      Some("completed"),
    );
    self_ref["payload"]["data"] = serde_json::json!({"files": [
      {"url": "https://muse.ai/fs/raw/old.md", "name": "old.md", "mime_type": "text/markdown"},
    ]});
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      self_ref,
    ]}});
    let (msgs, _) = muse_parse_history(&now);
    assert!(muse_collect_new_assistant_parts(&msgs, &baseline).is_empty());
  }

  // Stack v0.5.20 (F4): a file-only message (empty display_text,
  // non-empty parts) IS a reply candidate.
  #[test]
  fn muse_detect_reply_file_only_candidate() {
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let mut file_msg = muse_cli_event(
      252,
      "message.assistant",
      "assistant",
      "r1",
      "",
      Some(""),
      Some(""),
      Some("completed"),
    );
    file_msg["payload"]["data"] = serde_json::json!({"files": [
      {"url": "https://muse.ai/fs/raw/fotosintesis.md", "name": "fotosintesis.md", "mime_type": "text/markdown"},
    ]});
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(251, "message.user", "user", "p-new", "", Some("kirim file MD nya"), Some("kirim file MD nya"), Some("completed")),
      file_msg,
    ]}});
    let (msgs, _) = muse_parse_history(&now);
    let idx = muse_detect_reply(&msgs, &baseline, "kirim file MD nya", false, None);
    assert!(idx.is_some());
    let m = &msgs[idx.unwrap()];
    assert!(m.text.trim().is_empty());
    assert_eq!(m.parts.len(), 1);
  }

  // Stack v0.5.20 (F2): texts of ALL new assistant messages (deduped,
  // old ones excluded, file-only messages contribute no text).
  #[test]
  fn muse_collect_new_assistant_texts_all_new() {
    let base = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(249, "message.assistant", "assistant", "a-old", "", Some("jawaban lama"), Some("jawaban lama"), Some("completed")),
    ]}});
    let (base_msgs, _) = muse_parse_history(&base);
    let baseline = MuseHistoryBaseline::from_messages(&base_msgs);
    let mut file_msg = muse_cli_event(
      254,
      "message.assistant",
      "assistant",
      "a-file",
      "",
      Some(""),
      Some(""),
      Some("completed"),
    );
    file_msg["payload"]["data"] = serde_json::json!({"files": [
      {"url": "https://muse.ai/fs/raw/f.md", "name": "f.md", "mime_type": "text/markdown"},
    ]});
    let now = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(250, "message.user", "user", "u-0", "", Some("tes lama"), Some("tes lama"), Some("completed")),
      muse_cli_event(249, "message.assistant", "assistant", "a-old", "", Some("jawaban lama"), Some("jawaban lama"), Some("completed")),
      muse_cli_event(251, "message.user", "user", "p-new", "", Some("kirim linknya"), Some("kirim linknya"), Some("completed")),
      muse_cli_event(252, "message.assistant", "assistant", "a-1", "p-new", Some("Ini, King."), Some("Ini, King."), Some("completed")),
      muse_cli_event(253, "message.assistant", "assistant", "a-2", "p-new", Some("Linknya https://gofile.io/d/abc123"), Some("Linknya https://gofile.io/d/abc123"), Some("completed")),
      file_msg,
    ]}});
    let (msgs, _) = muse_parse_history(&now);
    let texts = muse_collect_new_assistant_texts(&msgs, &baseline);
    assert_eq!(texts.len(), 2);
    assert!(texts.contains(&"Ini, King.".to_string()));
    assert!(texts.contains(&"Linknya https://gofile.io/d/abc123".to_string()));
  }

  // Stack v0.5.20 (F3): a plain-link part becomes a file attachment;
  // a real media part does not (it takes the media path); a non-http
  // URL and a URL-less part give nothing.
  #[test]
  fn muse_plain_link_part_becomes_file() {
    let link = serde_json::json!({"type": "link", "url": "https://gofile.io/d/abc123"});
    let att = muse_plain_link_file_attachment(&link).expect("plain link part");
    assert_eq!(att.kind, "file");
    assert_eq!(att.url, "https://gofile.io/d/abc123");
    // muse_file_name_from_url falls back to the host for an
    // extension-less tail ("abc123" has no dot) — same as the F5 path.
    assert_eq!(att.name.as_deref(), Some("gofile.io"));
    let media_part = serde_json::json!({"type": "file", "url": "https://muse.ai/fs/raw/x.md", "mime_type": "text/markdown"});
    assert!(muse_plain_link_file_attachment(&media_part).is_none());
    let raw_path = serde_json::json!({"type": "link", "url": "/fs/raw/x.md"});
    assert!(muse_plain_link_file_attachment(&raw_path).is_none());
    let no_url = serde_json::json!({"type": "link"});
    assert!(muse_plain_link_file_attachment(&no_url).is_none());
  }

  // Stack v0.5.20 (F1): a max-seq-only baseline — messages after the
  // seq are new, at-or-before it are not.
  #[test]
  fn muse_history_baseline_from_max_seq() {
    let baseline = MuseHistoryBaseline::from_max_seq(435);
    assert_eq!(baseline.max_seq, 435);
    let newer = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(436, "message.assistant", "assistant", "a-1", "", Some("baru"), Some("baru"), Some("completed")),
    ]}});
    let (msgs, _) = muse_parse_history(&newer);
    assert!(muse_is_new_assistant_message(&msgs[0], &baseline));
    let older = serde_json::json!({"ok": true, "result": {"chat_events": [
      muse_cli_event(435, "message.assistant", "assistant", "a-0", "", Some("lama"), Some("lama"), Some("completed")),
    ]}});
    let (msgs2, _) = muse_parse_history(&older);
    assert!(!muse_is_new_assistant_message(&msgs2[0], &baseline));
  }
}
