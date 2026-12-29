use crate::storage::GroupMediaAttachment;
use base64::Engine as _;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36";

static PROTOCOL_CLIENT_CACHE: OnceLock<Mutex<HashMap<(String, u64), reqwest::Client>>> = OnceLock::new();

/// Stack v0.5.11 (item 11): cap concurrent staged file uploads at 2
/// across all providers. A 15-member group must not fire 15 parallel
/// 50 MB uploads at the member's workspace / the phone's radio.
pub static STAGED_UPLOAD_SEM: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectUploadAttachment {
  pub name: String,
  pub mime_type: String,
  pub data_base64: String,
  #[serde(default)]
  pub size: usize,
}

/// Stack v0.5.44 (A1/B11): display metadata for a direct text-file
/// attachment whose body rides inline in the message content. Lets
/// the bubble render a compact file card instead of the file body.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectTextAttachmentMeta {
  pub name: String,
  pub mime_type: String,
  pub size: u64,
}

#[derive(Debug)]
pub enum ProtocolOutcome<T> {
  Ok(T),
  NeedsAuth(String),
  NeedsApproval {
    partial_text: String,
    thread_url: Option<String>,
    approval: crate::storage::DirectApprovalRequest,
  },
  FallbackWebView(String),
}

#[derive(Debug, Clone)]
pub struct ProtocolReply {
  pub text: String,
  pub media: Vec<GroupMediaAttachment>,
  pub thread_url: Option<String>,
  /// Stack v0.5.20 (F1/A3): the turn's history baseline max seq, when
  /// the reply came from a side-chat poll (None for live/main-chat
  /// paths). The session manager stores it per (group, member) for the
  /// late-media sweep and the retry re-poll.
  pub baseline_seq: Option<i64>,
  /// Stack v0.5.20 (A2/A3): the sent message id, when the poller
  /// captured it (None when it never appeared — tail-anchor fallback).
  pub sent_id: Option<String>,
  /// Stack v0.5.21 (F2): the seq of the turn's own user prompt, when
  /// the poller located it (None when it was never found). Stored on
  /// the thread binding so a later re-poll can anchor to it directly.
  pub prompt_seq: Option<i64>,
  /// Stack v0.5.22 (F2): the follow-up bubbles AFTER the first one,
  /// in chronological order — each with its own text and media. The
  /// first bubble is still `text` + `media`. Empty for single-bubble
  /// turns and for providers without multi-bubble support. Capped at
  /// 9 extras (10 bubbles total) by the poller.
  pub extra_bubbles: Vec<ProtocolReplyBubble>,
  /// Stack v0.5.92: terminal browser result proven in this turn,
  /// "completed:{site}" / "failed:{site}". The session manager
  /// stamps it on the final bubble (persistent activity_result).
  pub activity_result: Option<String>,
}

/// Stack v0.5.22 (F2): one follow-up bubble of a multi-bubble reply —
/// its own text and its own media (attached to the bubble from the
/// source message). Either side may be empty (a file-only bubble has
/// empty text; a text bubble usually has empty media), but not both.
#[derive(Debug, Clone)]
pub struct ProtocolReplyBubble {
  pub text: String,
  pub media: Vec<GroupMediaAttachment>,
}

pub fn build_fresh_protocol_http_client(
  proxy_url: Option<&url::Url>,
  timeout_secs: u64,
) -> Result<reqwest::Client, String> {
  let mut builder = crate::platform::new_reqwest_client_builder()
    .user_agent(CHROME_UA)
    .connect_timeout(Duration::from_secs(10))
    .timeout(Duration::from_secs(timeout_secs))
    .pool_idle_timeout(Duration::from_secs(30))
    .pool_max_idle_per_host(4)
    .tcp_keepalive(Duration::from_secs(30));

  if let Some(upstream) = proxy_url {
    let effective = crate::proxy_bridge::resolve_local_http_proxy(upstream)?;
    let proxy = reqwest::Proxy::all(effective.as_str())
      .map_err(|e| format!("Failed to build the protocol proxy: {e}"))?;
    builder = builder.proxy(proxy);
  }

  builder
    .build()
    .map_err(|e| format!("Failed to initialize the protocol HTTP client: {e}"))
}

pub fn evict_protocol_http_client(proxy_url: Option<&url::Url>) {
  let Some(upstream) = proxy_url else {
    return;
  };
  let effective = crate::proxy_bridge::resolve_local_http_proxy(upstream).ok();
  if let Some(cache) = PROTOCOL_CLIENT_CACHE.get() {
    if let Ok(mut guard) = cache.lock() {
      guard.retain(|(k, _), _| {
        k != upstream.as_str() && effective.as_ref().is_none_or(|e| k != e.as_str())
      });
    }
  }
}

pub fn classify_transport_hint(chain: &str, is_timeout: bool, is_connect: bool) -> Option<&'static str> {
  let lower = chain.to_ascii_lowercase();
  if lower.contains("503") || lower.contains("tunnel") {
    Some("Proxy tunnel unavailable. Check the account proxy or system proxy.")
  } else if lower.contains("407") {
    Some("Proxy authentication failed (HTTP 407)")
  } else if is_timeout || lower.contains("timed out") || lower.contains("timeout") {
    Some("Connection timed out")
  } else if is_connect {
    Some("Network connection failed. Check the proxy or network.")
  } else {
    None
  }
}

pub fn format_reqwest_error(err: &reqwest::Error) -> String {
  use std::error::Error as _;
  let mut parts = vec![err.to_string()];
  let mut cur = err.source();
  while let Some(src) = cur {
    let s = src.to_string();
    if !parts.last().is_some_and(|p| p == &s) {
      parts.push(s);
    }
    cur = src.source();
  }
  let chain = parts.join(": ");
  match classify_transport_hint(&chain, err.is_timeout(), err.is_connect()) {
    Some(hint) => format!("{hint} ({chain})"),
    None => chain,
  }
}

pub fn build_protocol_http_client(
  proxy_url: Option<&url::Url>,
  timeout_secs: u64,
) -> Result<reqwest::Client, String> {
  let Some(upstream) = proxy_url else {
    return build_fresh_protocol_http_client(None, timeout_secs);
  };
  let effective = crate::proxy_bridge::resolve_local_http_proxy(upstream)?;
  let cache_key = (effective.as_str().to_string(), timeout_secs);
  let cache = PROTOCOL_CLIENT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
  if let Ok(guard) = cache.lock() {
    if let Some(existing) = guard.get(&cache_key) {
      return Ok(existing.clone());
    }
  }

  let built = build_fresh_protocol_http_client(Some(upstream), timeout_secs)?;
  if let Ok(mut guard) = cache.lock() {
    if guard.len() > 32 {
      guard.clear();
    }
    guard.insert(cache_key, built.clone());
  }
  Ok(built)
}

/// Stack v0.5.17 (d): the member's login cookie may only ride along to
/// hosts Stack itself trusts for Muse media. A media URL pointing at an
/// unknown CDN must still be fetched (it may be public), but WITHOUT the
/// Muse session cookie — sending it to an arbitrary host would leak the
/// session. Known hosts are the Muse origin and the Meta gateway
/// domains the protocol already talks to (see `resolve_noise_ws_url`).
fn media_url_allows_cookie(url: &str) -> bool {
  let Ok(parsed) = url::Url::parse(url) else {
    return false;
  };
  let Some(host) = parsed.host_str() else {
    return false;
  };
  let low = host.to_ascii_lowercase();
  low == "muse.ai"
    || low.ends_with(".muse.ai")
    || low == "metaaivm.com"
    || low.ends_with(".metaaivm.com")
    || low == "meta.ai"
    || low.ends_with(".meta.ai")
}

/// Stack v0.5.17 (d): decode `%XX` sequences (best-effort, lossy) so a
/// `filename*=UTF-8''laporan%20final.pdf` or a percent-encoded URL tail
/// becomes a readable file name.
fn percent_decode_owned(s: &str) -> String {
  let bytes = s.as_bytes();
  let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
  let mut i = 0usize;
  while i < bytes.len() {
    if bytes[i] == b'%' && i + 2 < bytes.len() {
      let hi = (bytes[i + 1] as char).to_digit(16);
      let lo = (bytes[i + 2] as char).to_digit(16);
      if let (Some(hi), Some(lo)) = (hi, lo) {
        out.push(((hi << 4) | lo) as u8);
        i += 3;
        continue;
      }
    }
    out.push(bytes[i]);
    i += 1;
  }
  String::from_utf8_lossy(&out).into_owned()
}

/// Stack v0.5.17 (d): file name from a `Content-Disposition` header
/// (`filename="x.pdf"` or `filename*=UTF-8''x.pdf`). Returns None when
/// the header carries no usable name.
fn parse_content_disposition_filename(header: &str) -> Option<String> {
  for part in header.split(';') {
    let p = part.trim();
    if let Some(rest) = p
      .strip_prefix("filename*=")
      .or_else(|| p.strip_prefix("FILENAME*="))
    {
      let rest = rest.trim().trim_matches('"');
      let rest = rest
        .strip_prefix("UTF-8''")
        .or_else(|| rest.strip_prefix("utf-8''"))
        .unwrap_or(rest);
      let name = percent_decode_owned(rest).trim().to_string();
      if !name.is_empty() {
        return Some(name);
      }
    }
  }
  for part in header.split(';') {
    let p = part.trim();
    if let Some(rest) = p
      .strip_prefix("filename=")
      .or_else(|| p.strip_prefix("FILENAME="))
    {
      let name = rest.trim().trim_matches('"').trim().to_string();
      if !name.is_empty() {
        return Some(name);
      }
    }
  }
  None
}

/// Stack v0.5.17 (d): file name from the last segment of a media URL
/// (query/fragment stripped). Returns None for a bare host or a
/// trailing slash.
/// Stack v0.5.25 (contract a): pub(crate) so the session manager can
/// reuse it for the filename-key dedup (F3) — the same file arrives
/// as `https://muse.ai/sandbox://...` and as
/// `https://<id>.metaaivm.com/media/raw/...`, and both spellings give
/// the same tail here.
pub(crate) fn media_filename_from_url(url: &str) -> Option<String> {
  let path = url.split(['?', '#']).next().unwrap_or("");
  let seg = path.rsplit('/').next().unwrap_or("").trim();
  if seg.is_empty() {
    return None;
  }
  let name = percent_decode_owned(seg);
  if name.trim().is_empty() {
    None
  } else {
    Some(name)
  }
}

/// Stack v0.5.17 (d): a downloaded non-image file — bytes plus the name
/// and MIME the server reported (or the caller-supplied fallbacks).
/// Deliberately NOT a data URL: callers attach files as a raw link +
/// name, never as base64 inlined into the store.
#[derive(Debug)]
pub struct FetchedMediaBytes {
  // Stack v0.5.17 (d): the bytes are the download proof — the current
  // extractor only needs name/MIME (files attach as a raw link, never
  // inlined), but the bytes are returned so a future step can stage
  // them for forwarding to other members without re-downloading.
  #[allow(dead_code)]
  pub bytes: Vec<u8>,
  pub name: Option<String>,
  pub mime_type: String,
}

/// Stack v0.5.17 (d): download a media file as raw bytes (max
/// `max_bytes`; callers pass 16 MB). Unlike `fetch_media_as_data_url`
/// this returns bytes + name + MIME instead of a base64 string, so it
/// fits files (PDF, documents, archives) that must NOT be inlined.
/// Returns None on any failure (non-2xx, over the cap, empty, timeout)
/// — the caller keeps the raw link and logs the failure instead of
/// dropping the attachment silently. The login cookie is only sent to
/// known hosts (see `media_url_allows_cookie`).
pub async fn fetch_media_bytes(
  client: &reqwest::Client,
  cookie_header: &str,
  media_url: &str,
  fallback_mime: &str,
  max_bytes: usize,
) -> Option<FetchedMediaBytes> {
  // Stack v0.5.25 (F1): every failure below logs its reason to
  // Diagnosis (status / reqwest error / declared length vs cap /
  // whether the login cookie rode along) — the old code swallowed
  // all of it into a bare None, so a failed download could never be
  // diagnosed from the phone log. The URL is truncated like the
  // part-shape log; the cookie VALUE is never logged, only the
  // boolean. Behaviour is unchanged (same caps, same fallback).
  let shown: String = media_url.chars().take(200).collect();
  if !(media_url.starts_with("http://") || media_url.starts_with("https://")) {
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} reason=not-http(s)"
    ));
    return None;
  }
  let mut req = client.get(media_url);
  let cookie_sent =
    !cookie_header.trim().is_empty() && media_url_allows_cookie(media_url);
  if cookie_sent {
    req = req.header(reqwest::header::COOKIE, cookie_header);
  }
  let resp = match req.send().await {
    Ok(r) => r,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} err={} cookie_sent={cookie_sent}",
        format_reqwest_error(&e)
      ));
      return None;
    }
  };
  if !resp.status().is_success() {
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} status={} cookie_sent={cookie_sent}",
      resp.status()
    ));
    return None;
  }
  let headers = resp.headers().clone();
  let mime_type = headers
    .get(reqwest::header::CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .map(|s| s.split(';').next().unwrap_or(s).trim().to_string())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| fallback_mime.to_string());
  if let Some(len) = resp.content_length() {
    if len > max_bytes as u64 {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} status={} content_length={len} over cap={max_bytes} cookie_sent={cookie_sent}",
        resp.status()
      ));
      return None;
    }
  }
  let bytes = match resp.bytes().await {
    Ok(b) => b,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} err={} cookie_sent={cookie_sent}",
        format_reqwest_error(&e)
      ));
      return None;
    }
  };
  if bytes.is_empty() || bytes.len() > max_bytes {
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} bytes={} cap={max_bytes} empty_or_oversize cookie_sent={cookie_sent}",
      bytes.len()
    ));
    return None;
  }
  let name = headers
    .get(reqwest::header::CONTENT_DISPOSITION)
    .and_then(|v| v.to_str().ok())
    .and_then(parse_content_disposition_filename)
    .or_else(|| media_filename_from_url(media_url));
  Some(FetchedMediaBytes {
    bytes: bytes.to_vec(),
    name,
    mime_type,
  })
}

/// Stack v0.5.25 (F2): the daemon-ref spelling hidden inside a
/// hybrid URL — the server sends
/// `https://muse.ai/sandbox://workspace/...` (proven in the phone
/// log), i.e. an `https://muse.ai/` prefix in front of a bare daemon
/// ref. Returns the `sandbox://...` remainder when the string is
/// exactly that hybrid (Muse origin + `sandbox://`) or a bare
/// `sandbox://...` ref, else None. A `sandbox://` under ANY other
/// host is NOT a daemon ref — it stays an ordinary (broken) https
/// URL and the F1 failure log surfaces it instead of a fabricated
/// route. Pure, so the harness can test it.
pub fn muse_hybrid_sandbox_ref(raw: &str) -> Option<String> {
  let t = raw.trim();
  let idx = t.find("sandbox://")?;
  if idx == 0 {
    return Some(t.to_string());
  }
  let before = t[..idx].trim_end_matches('/');
  if before == "https://muse.ai" || before == "http://muse.ai" {
    return Some(t[idx..].to_string());
  }
  None
}

/// Stack v0.5.23 (F1): is this markdown target a Muse daemon ref (a
/// file on the agent VM, not a web URL)? Port of upstream v0.6.0
/// `is_muse_daemon_ref_str` (protocol_muse.rs:2095), with two deliberate
/// deviations: (1) `http(s)://` and `data:` URLs are NEVER daemon refs
/// — an `https://<vm>/media/raw/...` variants.original keeps the old
/// HTTP path; (2) a bare leading `/` alone does not count (a
/// `/files/x.pdf` part keeps the old resolve behaviour) — only the
/// known daemon spellings count.
/// Stack v0.5.25 (F2): deviation (1) gains one exception — the hybrid
/// `https://muse.ai/sandbox://...` IS a daemon ref (see
/// `muse_hybrid_sandbox_ref`). Any other `https://` URL still is not.
pub fn muse_is_daemon_ref_str(raw: &str) -> bool {
  let t = raw.trim();
  if muse_hybrid_sandbox_ref(t).is_some() {
    return true;
  }
  if t.starts_with("http://") || t.starts_with("https://") || t.starts_with("data:") {
    return false;
  }
  t.starts_with("sandbox://")
    || t.contains("/fs/raw/")
    || t.contains("/media/raw/")
    || t.starts_with("/home/hatch/")
    || t.trim_start_matches('/').starts_with("workspace/")
}

fn markdown_media_kind(target: &str, is_image_syntax: bool) -> &'static str {
  let lower = target.to_ascii_lowercase();
  let path = lower.split(['?', '#']).next().unwrap_or("");
  if path.ends_with(".mp4") || path.ends_with(".webm") || path.ends_with(".mov") {
    return "video";
  }
  if is_image_syntax {
    return "image";
  }
  if [
    ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".svg", ".avif", ".heic",
  ]
  .iter()
  .any(|e| path.ends_with(e))
  {
    return "image";
  }
  "file"
}

pub fn extract_markdown_media(text: &str) -> Vec<GroupMediaAttachment> {
  let mut out = Vec::new();
  let mut seen = std::collections::HashSet::new();
  let bytes = text.as_bytes();
  let mut i = 0usize;
  while i + 3 < bytes.len() {
    // Stack v0.5.23 (F1): upstream
    // `collect_markdown_relative_daemon_images` also collects plain
    // `[label](target)` links whose target is a daemon ref — a daemon
    // file link is media too, even without the `!`.
    let is_image = bytes[i] == b'!' && bytes[i + 1] == b'[';
    let is_link = bytes[i] == b'[' && (i == 0 || bytes[i - 1] != b'!');
    if is_image || is_link {
      let label_start = if is_image { i + 2 } else { i + 1 };
      if let Some(close_bracket) = text[label_start..].find("](") {
        let alt_start = label_start;
        let url_start = alt_start + close_bracket + 2;
        if let Some(close_paren) = text[url_start..].find(')') {
          let alt = text[alt_start..alt_start + close_bracket].trim();
          let raw_target = text[url_start..url_start + close_paren].trim();
          let url = raw_target
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(['<', '>']);
          // Daemon-ref targets (sandbox://, /fs/raw/, workspace/...)
          // are media — the poller resolves them over /fs/raw into
          // data URLs. A plain `[label](https://...)` link is NOT
          // this function's job (unchanged — the plain-URL scan owns
          // http(s) links, and it skips markdown targets by design).
          let is_daemon = muse_is_daemon_ref_str(url);
          let is_web = url.starts_with("https://")
            || url.starts_with("http://")
            || url.starts_with("data:image/");
          if ((is_image && (is_web || is_daemon)) || (is_link && is_daemon))
            && seen.insert(url.to_string())
          {
            let kind = markdown_media_kind(url, is_image);
            out.push(GroupMediaAttachment {
              kind: kind.to_string(),
              url: url.to_string(),
              mime_type: None,
              name: if alt.is_empty() { None } else { Some(alt.to_string()) },
              cache_file: None,
              origin_url: None,
            });
          }
          i = url_start + close_paren + 1;
          continue;
        }
      }
    }
    i += 1;
  }
  out
}

pub async fn fetch_media_as_data_url(
  client: &reqwest::Client,
  cookie_header: &str,
  media_url: &str,
  fallback_mime: &str,
  max_bytes: usize,
) -> Option<String> {
  // Stack v0.5.25 (F1): same failure logging as `fetch_media_bytes`
  // above — status / reqwest error / declared length vs the
  // effective cap / empty body / failed downscale, plus whether the
  // login cookie rode along. Behaviour is unchanged (same caps,
  // same downscale, same raw-URL fallback at the caller).
  let shown: String = media_url.chars().take(200).collect();
  let mut req = client.get(media_url);
  // Stack v0.5.17 (d): the login cookie only rides along to known
  // hosts — a media URL on an unknown CDN is fetched without it.
  let cookie_sent =
    !cookie_header.trim().is_empty() && media_url_allows_cookie(media_url);
  if cookie_sent {
    req = req.header(reqwest::header::COOKIE, cookie_header);
  }
  let resp = match req.send().await {
    Ok(r) => r,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} err={} cookie_sent={cookie_sent}",
        format_reqwest_error(&e)
      ));
      return None;
    }
  };
  if !resp.status().is_success() {
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} status={} cookie_sent={cookie_sent}",
      resp.status()
    ));
    return None;
  }
  let content_type = resp
    .headers()
    .get(reqwest::header::CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .map(|s| s.split(';').next().unwrap_or(s).trim().to_string())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| fallback_mime.to_string());
  if let Some(len) = resp.content_length() {
    // Stack v0.5.24 (F2): the declared-length gate follows the
    // caller's cap, floored at 16 MB — image callers (4 MB cap) keep
    // the old 16 MB gate so oversized images still download and get
    // downscaled below; the video caller (50 MB cap) may now download
    // videos that declare up to 50 MB. The actual-bytes check below
    // still enforces each caller's cap.
    let gate = max_bytes.max(16 * 1024 * 1024);
    if len as usize > gate {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} status={} content_length={len} over cap={gate} cookie_sent={cookie_sent}",
        resp.status()
      ));
      return None;
    }
  }
  let bytes = match resp.bytes().await {
    Ok(b) => b,
    Err(e) => {
      crate::diag_log::diag_log(&format!(
        "[muse-media] download failed: url={shown} err={} cookie_sent={cookie_sent}",
        format_reqwest_error(&e)
      ));
      return None;
    }
  };
  if bytes.is_empty() {
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} empty body cookie_sent={cookie_sent}"
    ));
    return None;
  }
  if bytes.len() <= max_bytes {
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    return Some(format!("data:{content_type};base64,{b64}"));
  }
  // Stack v0.5.6 (item 10): oversized image — downscale it so it can
  // still be inlined instead of falling back to a direct URL that may
  // require login. Non-image media keeps the old behaviour (None).
  if content_type.starts_with("image/") {
    if let Some(data_url) = downscale_image_to_data_url(&bytes, max_bytes) {
      return Some(data_url);
    }
    crate::diag_log::diag_log(&format!(
      "[muse-media] download failed: url={shown} bytes={} over cap={max_bytes} downscale failed cookie_sent={cookie_sent}",
      bytes.len()
    ));
    return None;
  }
  crate::diag_log::diag_log(&format!(
    "[muse-media] download failed: url={shown} bytes={} over cap={max_bytes} cookie_sent={cookie_sent}",
    bytes.len()
  ));
  None
}

/// Stack v0.5.6 (item 10): downscale an oversized image so it fits under
/// `max_bytes` and can be inlined as a data URL. PNGs with transparency
/// stay PNG; everything else becomes JPEG (much smaller for photos).
/// Returns None when the bytes are not a decodable PNG/JPEG or the
/// result still does not fit after shrinking.
pub fn downscale_image_to_data_url(bytes: &[u8], max_bytes: usize) -> Option<String> {
  let img = image::load_from_memory(bytes).ok()?;
  let has_alpha = img.color().has_alpha();
  // First pass caps the long edge at 1600px; further passes halve it.
  let long_edge = img.width().max(img.height()) as f32;
  let mut scale = if long_edge > 1600.0 {
    1600.0 / long_edge
  } else {
    1.0
  };
  for _ in 0..4 {
    let nw = ((img.width() as f32 * scale) as u32).max(1);
    let nh = ((img.height() as f32 * scale) as u32).max(1);
    let resized = img.resize(nw, nh, image::imageops::FilterType::Lanczos3);
    let mut buf: Vec<u8> = Vec::new();
    let encoded = if has_alpha {
      resized.write_with_encoder(image::codecs::png::PngEncoder::new(&mut buf))
    } else {
      resized.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut buf, 82,
      ))
    };
    if encoded.is_err() {
      return None;
    }
    if buf.len() <= max_bytes {
      let mime = if has_alpha { "image/png" } else { "image/jpeg" };
      let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
      return Some(format!("data:{mime};base64,{b64}"));
    }
    scale *= 0.5;
  }
  None
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn media_cookie_only_to_known_hosts() {
    // Stack v0.5.17 (d): the Muse session cookie must never ride along
    // to an arbitrary CDN host.
    assert!(media_url_allows_cookie("https://muse.ai/fs/raw/abc.png"));
    assert!(media_url_allows_cookie("https://cdn.muse.ai/x.png"));
    assert!(media_url_allows_cookie("https://gw2.metaaivm.com/v1/noise"));
    assert!(media_url_allows_cookie("https://hatch.metaaivm.com/x.jpg"));
    assert!(media_url_allows_cookie("https://www.meta.ai/media/a.mp4"));
    assert!(!media_url_allows_cookie("https://cdn.example.com/a.png"));
    assert!(!media_url_allows_cookie("https://muse.ai.evil.com/a.png"));
    assert!(!media_url_allows_cookie("https://evil-muse.ai/a.png"));
    assert!(!media_url_allows_cookie("/fs/raw/abc.png"));
    assert!(!media_url_allows_cookie("not a url"));
  }

  #[test]
  fn media_filenames_from_header_and_url() {
    // Stack v0.5.17 (d): Content-Disposition (quoted and RFC 5987)
    // plus the URL tail as fallback.
    assert_eq!(
      parse_content_disposition_filename("attachment; filename=\"laporan.pdf\"").as_deref(),
      Some("laporan.pdf")
    );
    assert_eq!(
      parse_content_disposition_filename("attachment; filename*=UTF-8''laporan%20final.pdf")
        .as_deref(),
      Some("laporan final.pdf")
    );
    assert_eq!(parse_content_disposition_filename("attachment"), None);
    assert_eq!(
      media_filename_from_url("https://muse.ai/fs/raw/doc.pdf?token=1").as_deref(),
      Some("doc.pdf")
    );
    assert_eq!(media_filename_from_url("https://muse.ai/fs/raw/"), None);
    assert_eq!(media_filename_from_url("https://muse.ai"), None);
  }

  #[test]
  fn extract_markdown_media_deduplicates_and_classifies() {
    let md = "看图 ![img](https://cdn.example.com/a.png) 和 ![vid](https://cdn.example.com/b.mp4) 以及重复 ![dup](https://cdn.example.com/a.png)";
    let list = extract_markdown_media(md);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].kind, "image");
    assert_eq!(list[0].url, "https://cdn.example.com/a.png");
    assert_eq!(list[1].kind, "video");
  }

  #[test]
  fn extract_markdown_media_accepts_daemon_refs() {
    // Stack v0.5.23 (F1): the proven phone shape — a generated image
    // arriving as markdown text with a sandbox:// target.
    let md = "![gambar kedai kopi](sandbox://workspace/imagine_media/media-generation-cba-buat-gambar-0-955ad8ee-45c3-4e1e-be36-070b1a051c74.webp)";
    let list = extract_markdown_media(md);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].kind, "image");
    assert_eq!(
      list[0].url,
      "sandbox://workspace/imagine_media/media-generation-cba-buat-gambar-0-955ad8ee-45c3-4e1e-be36-070b1a051c74.webp"
    );
    assert_eq!(list[0].name.as_deref(), Some("gambar kedai kopi"));
    assert!(muse_is_daemon_ref_str(
      "sandbox://workspace/imagine_media/x.webp"
    ));
    assert!(muse_is_daemon_ref_str("/fs/raw/workspace/x.png"));
    assert!(muse_is_daemon_ref_str("/media/raw/workspace/x.png"));
    assert!(muse_is_daemon_ref_str("workspace/user/files/x.pdf"));
    assert!(muse_is_daemon_ref_str("/home/hatch/workspace/x.png"));
    assert!(!muse_is_daemon_ref_str("https://gofile.io/d/q04taUdM"));
    assert!(!muse_is_daemon_ref_str("data:image/png;base64,AAA"));
  }

  #[test]
  fn daemon_ref_predicate_accepts_hybrid_sandbox_url() {
    // Stack v0.5.25 (F2): the server sends hybrid URLs — the
    // `https://muse.ai/` prefix hides a daemon ref, so the bare
    // `sandbox://` check alone never caught it.
    assert!(muse_is_daemon_ref_str(
      "https://muse.ai/sandbox://workspace/imagine_media/x.webp"
    ));
    assert!(muse_is_daemon_ref_str(
      "http://muse.ai/sandbox://workspace/user/files/x.pdf"
    ));
    assert_eq!(
      muse_hybrid_sandbox_ref("https://muse.ai/sandbox://workspace/x.webp").as_deref(),
      Some("sandbox://workspace/x.webp")
    );
    assert_eq!(
      muse_hybrid_sandbox_ref("sandbox://workspace/x.webp").as_deref(),
      Some("sandbox://workspace/x.webp")
    );
    // A `sandbox://` under any other host is NOT a daemon ref.
    assert!(!muse_is_daemon_ref_str(
      "https://evil.example.com/sandbox://workspace/x.webp"
    ));
    assert_eq!(
      muse_hybrid_sandbox_ref("https://evil.example.com/sandbox://workspace/x.webp"),
      None
    );
    // Ordinary https URLs are unchanged (the metaaivm twin keeps
    // the HTTP path; F4 routes videos from it over /fs/raw).
    assert!(!muse_is_daemon_ref_str(
      "https://25145067-191c-41d6-8da8-c12ca90fad72.metaaivm.com/media/raw/workspace/x.webp"
    ));
    // The file name from either twin spelling is the same (F3 key).
    assert_eq!(
      media_filename_from_url(
        "https://muse.ai/sandbox://workspace/imagine_media/x-ed781285.webp"
      )
      .as_deref(),
      Some("x-ed781285.webp")
    );
    assert_eq!(
      media_filename_from_url(
        "https://25145067-191c-41d6-8da8-c12ca90fad72.metaaivm.com/media/raw/workspace/imagine_media/x-ed781285.webp"
      )
      .as_deref(),
      Some("x-ed781285.webp")
    );
  }

  #[test]
  fn extract_markdown_media_accepts_hybrid_sandbox_link() {
    // Stack v0.5.25 (F2): a hybrid markdown link target is a daemon
    // ref now, so the /fs/raw resolver picks it up.
    let md =
      "buka [laporan](https://muse.ai/sandbox://workspace/user/files/laporan.pdf) dulu";
    let list = extract_markdown_media(md);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].kind, "file");
    assert_eq!(
      list[0].url,
      "https://muse.ai/sandbox://workspace/user/files/laporan.pdf"
    );
    assert!(muse_is_daemon_ref_str(&list[0].url));
  }

  #[test]
  fn extract_markdown_media_daemon_link_and_fs_raw() {
    let md = "lihat [laporan](sandbox://workspace/user/files/laporan.pdf) dan ![img](/fs/raw/workspace/x.png)";
    let list = extract_markdown_media(md);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].kind, "file");
    assert_eq!(list[0].url, "sandbox://workspace/user/files/laporan.pdf");
    assert_eq!(list[1].kind, "image");
    assert_eq!(list[1].url, "/fs/raw/workspace/x.png");
    // Plain http(s) markdown links are still NOT this function's job.
    assert!(extract_markdown_media("lihat [gofile](https://gofile.io/d/q04taUdM)").is_empty());
    // data:image unchanged.
    assert_eq!(
      extract_markdown_media("![a](data:image/png;base64,AAA)").len(),
      1
    );
    // A daemon target with a title after the URL is still found.
    let md2 = "![alt](sandbox://workspace/x.webp \"judul\")";
    assert_eq!(extract_markdown_media(md2).len(), 1);
  }

  #[test]
  fn classify_transport_hint_identifies_proxy_tunnel_and_timeout() {
    assert_eq!(
      classify_transport_hint("hyper::Error(Connect, TunnelUnsuccessful): 503", false, true),
      Some("Proxy tunnel unavailable. Check the account proxy or system proxy.")
    );
    assert_eq!(
      classify_transport_hint("proxy authentication required: 407", false, true),
      Some("Proxy authentication failed (HTTP 407)")
    );
    assert_eq!(
      classify_transport_hint("operation timed out", true, false),
      Some("Connection timed out")
    );
    assert_eq!(
      classify_transport_hint("connection refused", false, true),
      Some("Network connection failed. Check the proxy or network.")
    );
    assert_eq!(classify_transport_hint("unexpected eof", false, false), None);
  }

  #[test]
  fn downscale_shrinks_oversized_photo_under_cap() {
    // Stack v0.5.6 (item 10): a large noisy photo must come back as a
    // data URL under the cap; garbage bytes must return None.
    let (w, h) = (2400u32, 1800u32);
    let mut buf = image::RgbImage::new(w, h);
    for (x, y, px) in buf.enumerate_pixels_mut() {
      *px = image::Rgb([
        (x % 251) as u8,
        (y % 251) as u8,
        ((x * y) % 251) as u8,
      ]);
    }
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgb8(buf)
      .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png_bytes))
      .unwrap();
    assert!(png_bytes.len() > 4 * 1024 * 1024, "fixture must be oversized");
    let out = downscale_image_to_data_url(&png_bytes, 4 * 1024 * 1024)
      .expect("downscale must fit a 2400x1800 photo under 4 MB");
    assert!(out.starts_with("data:image/jpeg;base64,"));
    let decoded = base64::Engine::decode(
      &base64::engine::general_purpose::STANDARD,
      out.trim_start_matches("data:image/jpeg;base64,"),
    )
    .unwrap();
    assert!(decoded.len() <= 4 * 1024 * 1024);
    assert_eq!(downscale_image_to_data_url(b"not an image", 1024), None);
    assert_eq!(downscale_image_to_data_url(&png_bytes, 100), None);
  }
}
