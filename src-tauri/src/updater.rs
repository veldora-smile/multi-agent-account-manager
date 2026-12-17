use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use url::Url;

const RELEASES_PAGE_URL: &str =
  "https://github.com/veldora-smile/multi-agent-account-manager/releases";

/// Personal Stack update feed: the GitHub Releases API "latest
/// release" of the user's own fork (veldora-smile), never the
/// upstream author's releases. The response is the standard GitHub
/// release JSON (tag_name, body, published_at, html_url, assets[]);
/// the APK asset is picked by name (stack-v<version>.apk first).
/// If the fetch or parse fails, the check reports "no update info"
/// (feed_unreachable) instead of erroring, so the silent startup
/// check fails quietly with no popup and no crash.
///
/// Stack v0.5.73 tahap 8: the checker is alive — the frontend checks
/// silently at startup at most once per ~6 h (its own localStorage
/// cache) and this backend cache + ETag conditional request keep
/// GitHub API traffic minimal even across manual checks. No
/// auto-install: the UI only badges and links the release page.
/// The dead upstream paths (check_for_updates manifest flow and
/// download_and_install_update) were removed in the same tahap.
pub const STACK_UPDATE_FEED_URL: &str =
  "https://api.github.com/repos/veldora-smile/multi-agent-account-manager/releases/latest";

/// Backend result cache TTL; a manual check (force) bypasses it but
/// still sends If-None-Match when an ETag is known (desktop; the
/// mobile plugin fetch cannot set/read that header, so mobile relies
/// on this cache + the frontend 6 h cache).
const UPDATE_CACHE_TTL_SECS: u64 = 6 * 60 * 60;

struct CachedUpdateCheck {
  fetched_at: std::time::Instant,
  etag: Option<String>,
  result: UpdateCheckResult,
}

static UPDATE_CHECK_CACHE: tokio::sync::OnceCell<
  tokio::sync::Mutex<Option<CachedUpdateCheck>>,
> = tokio::sync::OnceCell::const_new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
  pub current_version: String,
  pub latest_version: String,
  pub has_update: bool,
  pub release_notes: String,
  pub pub_date: Option<String>,
  pub download_url: Option<String>,
  pub sha256: Option<String>,
  pub filename: Option<String>,
  pub size: Option<u64>,
  pub release_page_url: String,
  /// True when the Stack feed could not be fetched/parsed at all, so "no
  /// update" here means "no update info", not "already latest".
  #[serde(default)]
  pub feed_unreachable: bool,
}


#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
  pub stage: String,
  pub downloaded: u64,
  pub total: Option<u64>,
  pub percent: Option<u8>,
  pub message: String,
}



#[derive(Debug, Deserialize)]
struct GithubRelease {
  tag_name: String,
  #[serde(default)]
  body: Option<String>,
  #[serde(default)]
  published_at: Option<String>,
  #[serde(default)]
  html_url: Option<String>,
  #[serde(default)]
  assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
  name: String,
  browser_download_url: String,
  size: u64,
  #[serde(default)]
  digest: Option<String>,
}

fn clean_version(raw: &str) -> &str {
  raw.trim().trim_start_matches(['v', 'V'])
}

#[derive(Debug, Eq, PartialEq)]
struct ParsedVersion {
  nums: Vec<u64>,
  is_prerelease: bool,
}

fn parse_version(raw: &str) -> ParsedVersion {
  let no_prefix = clean_version(raw);
  let no_build = no_prefix.split('+').next().unwrap_or(no_prefix);
  let (core, is_prerelease) = match no_build.split_once('-') {
    Some((c, pre)) => (c, !pre.trim().is_empty()),
    None => (no_build, false),
  };
  let nums = core
    .split('.')
    .map(|seg| seg.trim().parse::<u64>().unwrap_or(0))
    .collect();
  ParsedVersion { nums, is_prerelease }
}

fn is_newer_version(current: &str, latest: &str) -> bool {
  let c = parse_version(current);
  let l = parse_version(latest);
  let max_len = c.nums.len().max(l.nums.len());
  for i in 0..max_len {
    let cv = *c.nums.get(i).unwrap_or(&0);
    let lv = *l.nums.get(i).unwrap_or(&0);
    if lv != cv {
      return lv > cv;
    }
  }
  c.is_prerelease && !l.is_prerelease
}


fn extract_sha256_digest(raw: Option<&str>) -> Option<String> {
  let clean = raw?.trim();
  if clean.is_empty() {
    return None;
  }
  let hex = clean
    .strip_prefix("sha256:")
    .or_else(|| clean.strip_prefix("SHA256:"))
    .unwrap_or(clean)
    .trim();
  if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
    Some(hex.to_ascii_lowercase())
  } else {
    None
  }
}

fn build_http_client(user_agent: &str, timeout_secs: u64) -> Result<reqwest::Client, String> {
  crate::platform::new_reqwest_client_builder()
    .user_agent(user_agent)
    .connect_timeout(std::time::Duration::from_secs(15))
    .timeout(std::time::Duration::from_secs(timeout_secs))
    .redirect(reqwest::redirect::Policy::limited(10))
    .build()
    .map_err(|e| format!("Failed to create the network client: {e}"))
}


/// Android versionCode mapping used by the Tauri mobile build:
/// version "0.5.73" -> 5073 (major * 1_000_000 + minor * 1_000 +
/// patch). None when the version is not plain numeric x.y.z.
fn version_code_of(raw: &str) -> Option<u64> {
  let clean = clean_version(raw);
  let mut parts = clean.split('.');
  let major: u64 = parts.next()?.trim().parse().ok()?;
  let minor: u64 = parts.next()?.trim().parse().ok()?;
  let patch_raw = parts.next()?;
  if parts.next().is_some() {
    return None;
  }
  let patch: u64 = patch_raw
    .trim()
    .split(['-', '+'])
    .next()?
    .parse()
    .ok()?;
  Some(major * 1_000_000 + minor * 1_000 + patch)
}

/// Newer = higher versionCode when both versions map to one (the
/// Android install-over rule); semver compare otherwise.
fn update_is_newer(current: &str, latest: &str) -> bool {
  match (version_code_of(current), version_code_of(latest)) {
    (Some(c), Some(l)) => l > c,
    _ => is_newer_version(current, latest),
  }
}

/// Pick the release APK by name: the exact stack-v<latest>.apk the
/// release process uploads, then any stack-*.apk, then any .apk.
fn select_stack_apk_asset<'a>(
  assets: &'a [GithubAsset],
  latest_version: &str,
) -> Option<&'a GithubAsset> {
  let exact = format!("stack-v{}.apk", clean_version(latest_version)).to_ascii_lowercase();
  assets
    .iter()
    .find(|a| a.name.to_ascii_lowercase() == exact)
    .or_else(|| {
      assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        n.starts_with("stack-") && n.ends_with(".apk")
      })
    })
    .or_else(|| {
      assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".apk"))
    })
}

struct FeedResponse {
  status: u16,
  body: String,
  etag: Option<String>,
}

async fn fetch_feed(
  app: &AppHandle,
  url: &str,
  user_agent: &str,
  accept: Option<&str>,
  if_none_match: Option<&str>,
) -> Result<FeedResponse, String> {
  #[cfg(desktop)]
  {
    let _ = app;
    let client = build_http_client(user_agent, 25)?;
    let mut req = client.get(url);
    if let Some(acc) = accept {
      req = req.header("Accept", acc);
    }
    if let Some(etag) = if_none_match {
      req = req.header("If-None-Match", etag);
    }
    let resp = req
      .send()
      .await
      .map_err(|e| format!("Update check request failed: {e}"))?;
    if resp.url().scheme() != "https" {
      return Err("Update response redirected to a non-HTTPS URL".to_string());
    }
    let status = resp.status().as_u16();
    let etag = resp
      .headers()
      .get(reqwest::header::ETAG)
      .and_then(|v| v.to_str().ok())
      .map(|s| s.to_string());
    let body = resp
      .text()
      .await
      .map_err(|e| format!("Failed to read the update response: {e}"))?;
    Ok(FeedResponse { status, body, etag })
  }

  #[cfg(mobile)]
  {
    let _ = if_none_match;
    let res = crate::platform::mobile::fetch_text(app, url, user_agent, accept).await?;
    Ok(FeedResponse {
      status: res.status,
      body: res.body,
      etag: None,
    })
  }
}

/// Check the personal Stack update feed. `force` (manual About check)
/// bypasses the 6 h backend cache; the silent startup check does
/// not. On any fetch/parse failure, return "no update info"
/// (feed_unreachable) instead of an error.
pub async fn check_stack_update(
  app: &AppHandle,
  force: bool,
) -> Result<UpdateCheckResult, String> {
  let current_version = app.package_info().version.to_string();
  let user_agent = format!("stack/{current_version}");
  let no_info = || UpdateCheckResult {
    current_version: current_version.clone(),
    latest_version: current_version.clone(),
    has_update: false,
    release_notes: String::new(),
    pub_date: None,
    download_url: None,
    sha256: None,
    filename: None,
    size: None,
    release_page_url: String::new(),
    feed_unreachable: true,
  };

  let cache_lock = UPDATE_CHECK_CACHE
    .get_or_init(|| async { tokio::sync::Mutex::new(None) })
    .await;
  let known_etag = {
    let guard = cache_lock.lock().await;
    match &*guard {
      Some(cached)
        if !force
          && cached.fetched_at.elapsed()
            < std::time::Duration::from_secs(UPDATE_CACHE_TTL_SECS) =>
      {
        return Ok(cached.result.clone());
      }
      Some(cached) => cached.etag.clone(),
      None => None,
    }
  };

  let Ok(resp) = fetch_feed(
    app,
    STACK_UPDATE_FEED_URL,
    &user_agent,
    Some("application/vnd.github+json"),
    known_etag.as_deref(),
  )
  .await
  else {
    return Ok(no_info());
  };
  if resp.status == 304 {
    // Not modified: the cached result is still the latest word.
    let mut guard = cache_lock.lock().await;
    if let Some(cached) = guard.as_mut() {
      cached.fetched_at = std::time::Instant::now();
      return Ok(cached.result.clone());
    }
    return Ok(no_info());
  }
  if !(200..=299).contains(&resp.status) {
    return Ok(no_info());
  }
  let Ok(release) = serde_json::from_str::<GithubRelease>(&resp.body) else {
    return Ok(no_info());
  };
  let latest_version = clean_version(&release.tag_name).to_string();
  let has_update = !latest_version.is_empty() && update_is_newer(&current_version, &latest_version);
  let apk = select_stack_apk_asset(&release.assets, &latest_version);
  let result = UpdateCheckResult {
    current_version: current_version.clone(),
    latest_version: if latest_version.is_empty() {
      current_version
    } else {
      latest_version
    },
    has_update,
    release_notes: release.body.unwrap_or_default(),
    pub_date: release.published_at,
    download_url: if has_update {
      apk.map(|a| a.browser_download_url.clone())
    } else {
      None
    },
    sha256: if has_update {
      apk.and_then(|a| extract_sha256_digest(a.digest.as_deref()))
    } else {
      None
    },
    filename: if has_update {
      apk.map(|a| a.name.clone())
    } else {
      None
    },
    size: if has_update { apk.map(|a| a.size) } else { None },
    release_page_url: if has_update {
      release
        .html_url
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string())
    } else {
      String::new()
    },
    feed_unreachable: false,
  };
  {
    let mut guard = cache_lock.lock().await;
    *guard = Some(CachedUpdateCheck {
      fetched_at: std::time::Instant::now(),
      etag: resp.etag,
      result: result.clone(),
    });
  }
  Ok(result)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn version_code_mapping_and_compare() {
    assert_eq!(version_code_of("0.5.73"), Some(5073));
    assert_eq!(version_code_of("v0.5.73"), Some(5073));
    assert_eq!(version_code_of("1.2.3"), Some(1_002_003));
    assert_eq!(version_code_of("0.5"), None);
    assert_eq!(version_code_of("0.5.73.1"), None);
    assert_eq!(version_code_of("beta"), None);
    assert!(update_is_newer("0.5.72", "0.5.73"));
    assert!(!update_is_newer("0.5.73", "0.5.73"));
    assert!(!update_is_newer("0.5.73", "0.5.72"));
    assert!(update_is_newer("0.5.99", "0.6.0"));
  }

  #[test]
  fn apk_asset_picked_by_name() {
    let mk = |name: &str| GithubAsset {
      name: name.to_string(),
      browser_download_url: format!("https://example.invalid/{name}"),
      size: 1,
      digest: None,
    };
    let assets = vec![
      mk("multi-agent-account-manager-v0.5.0-arm64-release.apk"),
      mk("stack-v0.5.72.apk"),
      mk("stack-v0.5.73.apk"),
      mk("notes.txt"),
    ];
    assert_eq!(
      select_stack_apk_asset(&assets, "0.5.73").map(|a| a.name.as_str()),
      Some("stack-v0.5.73.apk")
    );
    // No exact name: any stack-*.apk beats a generic .apk.
    assert_eq!(
      select_stack_apk_asset(&assets, "0.5.74").map(|a| a.name.as_str()),
      Some("stack-v0.5.72.apk")
    );
    let generic = vec![mk("whatever.apk")];
    assert_eq!(
      select_stack_apk_asset(&generic, "0.5.74").map(|a| a.name.as_str()),
      Some("whatever.apk")
    );
    assert!(select_stack_apk_asset(&[mk("a.zip")], "0.5.74").is_none());
  }
}

pub async fn open_external_url(app: &AppHandle, raw_url: &str) -> Result<(), String> {
  let parsed = Url::parse(raw_url.trim()).map_err(|_| "Invalid link".to_string())?;
  if parsed.scheme() != "https" {
    return Err("Only HTTPS links can be opened".to_string());
  }

  #[cfg(desktop)]
  {
    let _ = app;
    crate::platform::open_external_browser(parsed.as_str())
  }

  #[cfg(mobile)]
  {
    crate::platform::mobile::open_external_url(app, parsed.as_str()).await
  }
}

const COMMUNITY_QR_JSON_URL: &str =
  "https://raw.githubusercontent.com/veldora-smile/multi-agent-account-manager/main/community.json";
const COMMUNITY_DISCUSSIONS_URL: &str =
  "https://github.com/veldora-smile/multi-agent-account-manager/discussions";
const COMMUNITY_TELEGRAM_URL: &str = "https://t.me/+MvesIGdQFGxiODk9";
const MAX_QR_IMAGE_BYTES: usize = 2 * 1024 * 1024;
static COMMUNITY_QR_CACHE: tokio::sync::OnceCell<
  tokio::sync::Mutex<Option<(std::time::Instant, CommunityQrInfo)>>,
> = tokio::sync::OnceCell::const_new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityQrInfo {
  pub title: String,
  pub subtitle: String,
  pub qr_data_url: Option<String>,
  pub wechat_qr_data_url: Option<String>,
  pub wechat_id: String,
  pub telegram_url: String,
  pub group_tip: String,
  pub github_url: String,
  pub updated_at: Option<String>,
  pub source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCommunityConfig {
  title: Option<String>,
  subtitle: Option<String>,
  qr_url: Option<String>,
  wechat_qr_url: Option<String>,
  wechat_id: Option<String>,
  telegram_url: Option<String>,
  group_tip: Option<String>,
  github_url: Option<String>,
  updated_at: Option<String>,
}

fn fallback_community_qr() -> CommunityQrInfo {
  CommunityQrInfo {
    title: "Join the Stack AI community".to_string(),
    subtitle: "Report issues, request AI integrations, or share tips on managing multiple accounts.".to_string(),
    qr_data_url: None,
    wechat_qr_data_url: None,
    wechat_id: "1134249277".to_string(),
    telegram_url: COMMUNITY_TELEGRAM_URL.to_string(),
    group_tip: "Scan a code to join QQ (group 1134249277) or WeChat, or join the Telegram group directly.".to_string(),
    github_url: COMMUNITY_DISCUSSIONS_URL.to_string(),
    updated_at: None,
    source: "fallback".to_string(),
  }
}

fn detect_qr_mime(content_type: Option<&str>, bytes: &[u8]) -> Option<&'static str> {
  if let Some(ct) = content_type {
    let lower = ct.to_ascii_lowercase();
    if lower.contains("image/png") {
      return Some("image/png");
    }
    if lower.contains("image/jpeg") || lower.contains("image/jpg") {
      return Some("image/jpeg");
    }
    if lower.contains("image/webp") {
      return Some("image/webp");
    }
    if lower.contains("image/svg+xml") {
      return Some("image/svg+xml");
    }
  }
  if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
    return Some("image/png");
  }
  if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
    return Some("image/jpeg");
  }
  if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    return Some("image/webp");
  }
  None
}

async fn fetch_qr_image_data_url(
  client: &reqwest::Client,
  raw_url: Option<String>,
) -> Option<String> {
  let qr_url_raw = raw_url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
  let qr_url = Url::parse(&qr_url_raw).ok()?;
  if qr_url.scheme() != "https" {
    return None;
  }
  let img_resp = client.get(qr_url).send().await.ok()?;
  if !img_resp.status().is_success() {
    return None;
  }
  let ct = img_resp
    .headers()
    .get(reqwest::header::CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .map(|s| s.to_string());
  let bytes = img_resp.bytes().await.ok()?;
  if bytes.is_empty() || bytes.len() > MAX_QR_IMAGE_BYTES {
    return None;
  }
  let mime = detect_qr_mime(ct.as_deref(), &bytes)?;
  use base64::Engine as _;
  let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
  Some(format!("data:{mime};base64,{encoded}"))
}

async fn load_remote_community_qr() -> Result<CommunityQrInfo, String> {
  let config_url = std::env::var("MAAM_COMMUNITY_QR_URL")
    .ok()
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| COMMUNITY_QR_JSON_URL.to_string());
  let parsed = Url::parse(&config_url).map_err(|_| "Invalid community config URL".to_string())?;
  if parsed.scheme() != "https" {
    return Err("Only HTTPS remote config is supported".to_string());
  }

  let client = build_http_client(&format!("multi-agent-account-manager/{}", env!("CARGO_PKG_VERSION")), 5)?;
  let resp = client
    .get(parsed)
    .send()
    .await
    .map_err(|e| format!("Failed to fetch the community config: {e}"))?;
  if !resp.status().is_success() {
    return Err(format!("Community config fetch returned {}", resp.status()));
  }
  let cfg = resp
    .json::<RemoteCommunityConfig>()
    .await
    .map_err(|e| format!("Failed to parse the community config: {e}"))?;

  let mut info = fallback_community_qr();
  if let Some(v) = cfg.title.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.title = v;
  }
  if let Some(v) = cfg.subtitle.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.subtitle = v;
  }
  if let Some(v) = cfg.wechat_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.wechat_id = v;
  }
  if let Some(v) = cfg
    .telegram_url
    .map(|s| s.trim().to_string())
    .filter(|s| Url::parse(s).is_ok_and(|u| u.scheme() == "https"))
  {
    info.telegram_url = v;
  }
  if let Some(v) = cfg.group_tip.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
    info.group_tip = v;
  }
  if let Some(v) = cfg
    .github_url
    .map(|s| s.trim().to_string())
    .filter(|s| Url::parse(s).is_ok_and(|u| u.scheme() == "https"))
  {
    info.github_url = v;
  }
  info.updated_at = cfg.updated_at.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

  info.qr_data_url = fetch_qr_image_data_url(&client, cfg.qr_url).await;
  info.wechat_qr_data_url = fetch_qr_image_data_url(&client, cfg.wechat_qr_url).await;
  info.source = "remote".to_string();
  Ok(info)
}

pub async fn fetch_community_qr(force: bool) -> Result<CommunityQrInfo, String> {
  let cache_lock = COMMUNITY_QR_CACHE
    .get_or_init(|| async { tokio::sync::Mutex::new(None) })
    .await;
  if !force {
    let guard = cache_lock.lock().await;
    if let Some((fetched_at, ref cached)) = *guard {
      if fetched_at.elapsed() < std::time::Duration::from_secs(600) {
        return Ok(cached.clone());
      }
    }
  }

  let info = match load_remote_community_qr().await {
    Ok(remote) => remote,
    Err(_) => fallback_community_qr(),
  };
  let mut guard = cache_lock.lock().await;
  *guard = Some((std::time::Instant::now(), info.clone()));
  Ok(info)
}
