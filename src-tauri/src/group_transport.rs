use crate::storage::{
  now_ms, normalize_uuid, validate_context_budget_chars, AccountKey, ExternalAgentKind,
  ExternalAgentRecord,
};
use url::Url;
use uuid::Uuid;

use serde_json::Value;
#[cfg(desktop)]
use std::io::{Read, Write};
#[cfg(desktop)]
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum ResolvedMemberTransport {
  WebView { key: AccountKey },
  OpenAiApi { agent: ExternalAgentRecord },
  LocalCli { agent: ExternalAgentRecord },
}

#[allow(clippy::too_many_arguments)]
pub fn normalize_external_agent_input(
  id: Option<&str>,
  kind: ExternalAgentKind,
  name: &str,
  base_url: &str,
  api_key: &str,
  model: &str,
  command: &str,
  args: Vec<String>,
  workdir: Option<&str>,
  created_at_ms: Option<u64>,
  supports_images: bool,
  // Stack v0.5.45 (B3): per-member context budget; validated and
  // clamped here so upsert and sync import share one rule.
  context_budget_chars: Option<usize>,
) -> Result<ExternalAgentRecord, String> {
  let clean_id = match id.map(str::trim).filter(|s| !s.is_empty()) {
    Some(raw) => normalize_uuid(raw).ok_or_else(|| crate::ui_strings::tr("Invalid external member ID format"))?,
    None => Uuid::new_v4().hyphenated().to_string(),
  };
  let clean_name: String = name.trim().chars().take(40).collect();
  if clean_name.is_empty() {
    return Err(crate::ui_strings::tr("Member name cannot be empty"));
  }
  // Stack v0.5.43 (B5): the name IS the @tag token in Relay — an @
  // or newline inside it breaks routing silently, so the backend
  // refuses it (frontend validation is only a courtesy).
  if clean_name.contains('@') || clean_name.contains('\n') || clean_name.contains('\r') {
    return Err(crate::ui_strings::tr("成员名称不能包含 @ 或换行"));
  }

  match kind {
    ExternalAgentKind::OpenaiApi => {
      let raw_url = base_url.trim();
      if raw_url.is_empty() {
        return Err(crate::ui_strings::tr("API base URL cannot be empty"));
      }
      let candidate = if raw_url.contains("://") {
        raw_url.to_string()
      } else {
        format!("https://{raw_url}")
      };
      let parsed = Url::parse(&candidate).map_err(|_| crate::ui_strings::tr("Invalid API base URL format"))?;
      let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
      let is_local_http = parsed.scheme() == "http"
        && matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1");
      if parsed.scheme() != "https" && !is_local_http {
        return Err(crate::ui_strings::tr("API base URL must use https:// or local http://localhost"));
      }
      if host.is_empty() {
        return Err(crate::ui_strings::tr("API base URL is missing a valid hostname"));
      }
      let clean_model: String = model.trim().chars().take(120).collect();
      if clean_model.is_empty() {
        return Err(crate::ui_strings::tr("Please enter a model name"));
      }
      Ok(ExternalAgentRecord {
        id: clean_id,
        kind,
        name: clean_name,
        base_url: parsed.to_string().trim_end_matches('/').to_string(),
        api_key: api_key.trim().chars().take(512).collect(),
        model: clean_model,
        command: String::new(),
        args: Vec::new(),
        workdir: None,
        created_at_ms: created_at_ms.unwrap_or_else(now_ms),
        supports_images,
        health_status: None,
        health_checked_at_ms: 0,
        health_detail: String::new(),
        avatar: None,
        context_budget_chars: validate_context_budget_chars(
          context_budget_chars.map(|v| v as u64),
        ),
        has_api_key: false,
        api_key_hint: String::new(),
      })
    }
    ExternalAgentKind::LocalCli => {
      let clean_cmd = command.trim();
      if clean_cmd.is_empty() {
        return Err(crate::ui_strings::tr("CLI command cannot be empty (e.g. claude or codex)"));
      }
      if clean_cmd.contains('\n') || clean_cmd.contains('\r') || clean_cmd.contains('\0') {
        return Err(crate::ui_strings::tr("CLI command contains invalid control characters"));
      }
      if clean_cmd.chars().count() > 260 {
        return Err(crate::ui_strings::tr("CLI command cannot exceed 260 characters"));
      }
      let clean_args: Vec<String> = args
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(24)
        .collect();
      let clean_workdir = workdir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(260).collect());
      Ok(ExternalAgentRecord {
        id: clean_id,
        kind,
        name: clean_name,
        base_url: String::new(),
        api_key: String::new(),
        model: String::new(),
        command: clean_cmd.to_string(),
        args: clean_args,
        workdir: clean_workdir,
        created_at_ms: created_at_ms.unwrap_or_else(now_ms),
        // CLI members have no image_url channel; the toggle is API-only.
        supports_images: false,
        health_status: None,
        health_checked_at_ms: 0,
        health_detail: String::new(),
        avatar: None,
        context_budget_chars: validate_context_budget_chars(
          context_budget_chars.map(|v| v as u64),
        ),
        has_api_key: false,
        api_key_hint: String::new(),
      })
    }
  }
}

#[cfg_attr(not(desktop), allow(dead_code))]
pub fn build_openai_endpoint(base_url: &str) -> String {
  let clean = base_url.trim().trim_end_matches('/');
  if clean.ends_with("/chat/completions") {
    clean.to_string()
  } else {
    format!("{clean}/chat/completions")
  }
}

#[allow(dead_code)] // kept for unit tests; apply_openai_sse_line is the live path
pub fn extract_openai_sse_delta(line: &str) -> Option<String> {
  let trimmed = line.trim();
  let payload = trimmed.strip_prefix("data:")?.trim();
  if payload.is_empty() || payload == "[DONE]" {
    return None;
  }
  let parsed: Value = serde_json::from_str(payload).ok()?;
  let choice = parsed.get("choices")?.get(0)?;
  if let Some(text) = choice
    .get("delta")
    .and_then(|d| d.get("content"))
    .and_then(|v| v.as_str())
  {
    if !text.is_empty() {
      return Some(text.to_string());
    }
  }
  if let Some(text) = choice
    .get("message")
    .and_then(|m| m.get("content"))
    .and_then(|v| v.as_str())
  {
    if !text.is_empty() {
      return Some(text.to_string());
    }
  }
  if let Some(text) = choice.get("text").and_then(|v| v.as_str()) {
    if !text.is_empty() {
      return Some(text.to_string());
    }
  }
  None
}

/// Stack v0.5.43 (B4): structured API error kind. Classification is
/// by HTTP status / transport shape, NEVER by substring-matching the
/// provider text (the old classifier matched "429" anywhere, so a
/// reply mentioning 429 could be retried as rate-limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiErrorKind {
  Auth,
  Forbidden,
  ModelNotFound,
  BadRequest,
  // Stack v0.5.45 (B3): provider rejected the prompt as longer
  // than the model context window (usually HTTP 400 with a
  // context-length code/detail). Distinct from a generic 400 so
  // the message can name the fix (lower the member budget).
  ContextTooLong,
  RateLimited,
  Server,
  OtherHttp,
  Network,
  Timeout,
  HtmlResponse,
  ProviderErrorInBody,
  StreamInterrupted,
  ReasoningOnly,
  Filtered,
  EmptyReply,
}

/// Stack v0.5.43 (B4): one structured turn error. `message` is the
/// localized main text (ui_strings); `detail` is the provider raw
/// text, shown only as a small suffix + diag log, never as the main
/// text. `partial` keeps streamed text that arrived before the
/// failure so the bubble never silently loses it. `transport_retried`
/// marks a 429 that already exhausted the A1 in-turn retries — the
/// forwarder auto-retry (8a) must NOT re-dispatch it (total POST per
/// stage stays at most 3 for a pure 429).
#[derive(Debug, Clone)]
pub struct ApiTurnError {
  pub kind: ApiErrorKind,
  #[allow(dead_code)] // structured status for diag/health callers
  pub status: Option<u16>,
  pub message: String,
  pub detail: String,
  pub partial: String,
  pub transport_retried: bool,
}

impl ApiTurnError {
  pub fn new(kind: ApiErrorKind, status: Option<u16>, message: String) -> Self {
    Self {
      kind,
      status,
      message,
      detail: String::new(),
      partial: String::new(),
      transport_retried: false,
    }
  }
  /// Main localized text + provider detail as a small suffix.
  pub fn display_message(&self) -> String {
    let detail: String = self.detail.trim().chars().take(160).collect();
    if detail.is_empty() || self.message.contains(detail.trim()) {
      self.message.clone()
    } else {
      format!("{} — {}", self.message, detail)
    }
  }
  /// Health mapping (B5): only a real 401 is auth_failed; 429/5xx/
  /// network/timeout are transient and never exclude the member.
  pub fn health_status(&self) -> &'static str {
    match self.kind {
      ApiErrorKind::Auth => "auth_failed",
      _ => "failed",
    }
  }
  /// Partial text safe to leave in the bubble: streamed content
  /// stays, 429 wait progress never does.
  pub fn clean_partial(&self) -> String {
    if is_api_wait_progress_text(&self.partial) {
      String::new()
    } else {
      self.partial.clone()
    }
  }
  pub fn is_transient(&self) -> bool {
    matches!(
      self.kind,
      ApiErrorKind::RateLimited
        | ApiErrorKind::Server
        | ApiErrorKind::Network
        | ApiErrorKind::Timeout
    )
  }
}

#[derive(Debug, Clone)]
pub struct ApiTurnOk {
  pub text: String,
  /// True when the provider rejected the image parts (HTTP 400) and
  /// the turn was resent once without images (B2).
  pub image_dropped: bool,
}

/// Stack v0.5.43 (B4): localized main message for an HTTP status.
/// 401 is auth (NeedsAuth at the caller); 403 stays neutral (WAF /
/// region / quota are not always auth); 404 names the model; the
/// 429 wait number is the ACTUAL capped wait, never the raw header.
pub fn api_error_message(status: u16, wait_secs: u64) -> String {
  match status {
    401 => crate::ui_strings::tr("API 密钥被拒绝 — 请检查 Configure (HTTP 401)"),
    403 => crate::ui_strings::tr(
      "服务商拒绝了请求 (HTTP 403) — 可能是 WAF/地区/额度，请检查 Configure",
    ),
    404 => crate::ui_strings::tr("模型不存在 (HTTP 404) — 请检查 Configure 中的模型名"),
    400 => crate::ui_strings::tr(
      "服务商拒绝了请求 (HTTP 400) — 请检查 Configure 中的模型/参数",
    ),
    429 => crate::ui_strings::tr_fmt(
      "被服务商限流 (HTTP 429) — 已重试3次，请在 {} 秒后再试",
      &[&wait_secs.to_string()],
    ),
    500..=599 => crate::ui_strings::tr_fmt(
      "服务商暂时故障 (HTTP {}) — 请稍后再试",
      &[&status.to_string()],
    ),
    _ => crate::ui_strings::tr_fmt(
      "服务商返回错误 (HTTP {}) — 请检查 Configure 后重试",
      &[&status.to_string()],
    ),
  }
}

pub fn api_error_kind_for_status(status: u16) -> ApiErrorKind {
  match status {
    401 => ApiErrorKind::Auth,
    403 => ApiErrorKind::Forbidden,
    404 => ApiErrorKind::ModelNotFound,
    400 => ApiErrorKind::BadRequest,
    429 => ApiErrorKind::RateLimited,
    500..=599 => ApiErrorKind::Server,
    _ => ApiErrorKind::OtherHttp,
  }
}

/// Stack v0.5.45 (B3): true when a provider error body says the
/// prompt exceeded the model context window. The structured
/// error code/type is checked first (OpenAI shape:
/// context_length_exceeded); the message text is the fallback for
/// providers that only phrase it. Deliberately narrow phrases so
/// an unrelated 400 never relabels. Pure.
pub fn is_context_length_error(raw: &str) -> bool {
  let lower = raw.to_ascii_lowercase();
  lower.contains("context_length_exceeded")
    || lower.contains("context length exceeded")
    || lower.contains("maximum context length")
    || lower.contains("max context length")
    || lower.contains("context window")
    || lower.contains("too many tokens")
    || lower.contains("prompt is too long")
    || lower.contains("input is too long")
}

/// Stack v0.5.45 (B3): localized context-length message naming
/// the fix. Pure over the status.
pub fn context_length_error_message(status: u16) -> String {
  crate::ui_strings::tr_fmt(
    "上下文超过模型上限 (HTTP {}) — 请在 Configure 中调低该成员的上下文预算后重试",
    &[&status.to_string()],
  )
}

/// Stack v0.5.43 (B4): provider raw detail from an error body — the
/// OpenAI shape (error.message), the flat shape (message), or the
/// raw body truncated. Detail only; never the main text.
pub fn provider_error_detail(raw: &str) -> String {
  let trimmed = raw.trim();
  if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
    if let Some(m) = v
      .get("error")
      .and_then(|e| e.get("message"))
      .and_then(|m| m.as_str())
    {
      return m.trim().chars().take(240).collect();
    }
    if let Some(m) = v.get("error").and_then(|e| e.as_str()) {
      return m.trim().chars().take(240).collect();
    }
    if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
      return m.trim().chars().take(240).collect();
    }
  }
  trimmed.chars().take(240).collect()
}

/// Stack v0.5.43 (B4): true for the 429 wait progress text in any UI
/// language — on a terminal error this text must be cleared from
/// the bubble instead of staying as if it were the reply.
pub fn is_api_wait_progress_text(text: &str) -> bool {
  let t = text.trim();
  t.contains("(429)")
    && (t.contains("menunggu") || t.contains("waiting") || t.contains("等待"))
}

/// Stack v0.5.43 (B4): accumulated state of one streamed reply.
/// reasoning_content is tracked SEPARATELY and never merged into
/// content (it would pollute history + Review/Relay synthesis).
#[derive(Debug, Clone, Default)]
pub struct SseReplyState {
  pub content: String,
  pub reasoning: String,
  pub finish_reason: Option<String>,
  pub error_detail: Option<String>,
  pub saw_tool_calls: bool,
}

/// Text of a message content value: plain string, or the text parts
/// of a content-parts array (some providers answer that way).
pub fn openai_content_text(value: Option<&Value>) -> String {
  match value {
    Some(Value::String(s)) => s.clone(),
    Some(Value::Array(parts)) => parts
      .iter()
      .filter_map(|p| {
        p.get("text")
          .and_then(|t| t.as_str())
          .map(|s| s.to_string())
      })
      .collect::<Vec<_>>()
      .join(""),
    _ => String::new(),
  }
}

/// Stack v0.5.43 (B4): fold one SSE line into the reply state.
/// Handles delta.content, delta.reasoning_content, message shapes,
/// finish_reason, and an error event mid-stream. Pure for harness.
pub fn apply_openai_sse_line(state: &mut SseReplyState, line: &str) {
  let trimmed = line.trim();
  let Some(payload) = trimmed.strip_prefix("data:") else {
    return;
  };
  let payload = payload.trim();
  if payload.is_empty() || payload == "[DONE]" {
    return;
  }
  let Ok(parsed) = serde_json::from_str::<Value>(payload) else {
    return;
  };
  if let Some(err) = parsed.get("error") {
    let detail = err
      .get("message")
      .and_then(|m| m.as_str())
      .map(|s| s.to_string())
      .or_else(|| err.as_str().map(|s| s.to_string()))
      .unwrap_or_else(|| "provider error event".to_string());
    if state.error_detail.is_none() {
      state.error_detail = Some(detail);
    }
    return;
  }
  let Some(choice) = parsed.get("choices").and_then(|c| c.get(0)) else {
    return;
  };
  if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
    if !fr.is_empty() {
      state.finish_reason = Some(fr.to_string());
    }
  }
  for holder_key in ["delta", "message"] {
    let Some(holder) = choice.get(holder_key) else {
      continue;
    };
    let text = openai_content_text(holder.get("content"));
    if !text.is_empty() {
      state.content.push_str(&text);
    }
    if let Some(r) = holder.get("reasoning_content").and_then(|v| v.as_str()) {
      state.reasoning.push_str(r);
    }
    if holder.get("tool_calls").is_some() {
      state.saw_tool_calls = true;
    }
  }
  if let Some(text) = choice.get("text").and_then(|v| v.as_str()) {
    state.content.push_str(text);
  }
}

/// Stack v0.5.43 (B4): fold a whole non-streamed JSON body into the
/// reply state (200 + JSON error and 200 + HTML are handled by the
/// caller before this). Returns false when the body is an error
/// object with no choices.
pub fn apply_openai_json_body(state: &mut SseReplyState, parsed: &Value) -> bool {
  if parsed.get("choices").is_none() {
    if let Some(err) = parsed.get("error") {
      let detail = err
        .get("message")
        .and_then(|m| m.as_str())
        .map(|s| s.to_string())
        .or_else(|| err.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "provider error".to_string());
      state.error_detail = Some(detail);
      return false;
    }
    return false;
  }
  let Some(choice) = parsed.get("choices").and_then(|c| c.get(0)) else {
    return false;
  };
  if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
    if !fr.is_empty() {
      state.finish_reason = Some(fr.to_string());
    }
  }
  if let Some(msg) = choice.get("message") {
    state.content = openai_content_text(msg.get("content"));
    if let Some(r) = msg.get("reasoning_content").and_then(|v| v.as_str()) {
      state.reasoning = r.to_string();
    }
    if msg.get("tool_calls").is_some() {
      state.saw_tool_calls = true;
    }
  } else if let Some(text) = choice.get("text").and_then(|v| v.as_str()) {
    state.content = text.to_string();
  }
  true
}

/// Stack v0.5.43 (B4): terminal decision for a finished reply state.
/// Partial text is never declared Done without a label: length /
/// filter finishes append the label; an error event or empty
/// content is an Error that still carries the partial text.
pub fn finish_openai_reply(state: &SseReplyState) -> Result<String, ApiTurnError> {
  let content = state.content.trim().to_string();
  if let Some(detail) = &state.error_detail {
    // Stack v0.5.45 (B3): a context-length error inside a 200 body
    // gets the same clear mapping as the HTTP-error path.
    let (kind, message) = if is_context_length_error(detail) {
      (ApiErrorKind::ContextTooLong, context_length_error_message(400))
    } else {
      (
        ApiErrorKind::ProviderErrorInBody,
        crate::ui_strings::tr("服务商在响应中返回了错误"),
      )
    };
    let mut err = ApiTurnError::new(kind, None, message);
    err.detail = detail.clone();
    err.partial = content;
    return Err(err);
  }
  match state.finish_reason.as_deref() {
    Some("content_filter") => {
      if content.is_empty() {
        return Err(ApiTurnError::new(
          ApiErrorKind::Filtered,
          None,
          crate::ui_strings::tr("回复被服务商过滤器拦截"),
        ));
      }
      return Ok(format!(
        "{}\n{}",
        content,
        crate::ui_strings::tr("[被服务商过滤器停止]")
      ));
    }
    Some("length") if !content.is_empty() => {
      return Ok(format!(
        "{}\n{}",
        content,
        crate::ui_strings::tr("…[已截断：达到服务商 token 上限]")
      ));
    }
    _ => {}
  }
  if content.is_empty() {
    if !state.reasoning.trim().is_empty() || state.saw_tool_calls {
      return Err(ApiTurnError::new(
        ApiErrorKind::ReasoningOnly,
        None,
        crate::ui_strings::tr("模型只返回了思考过程，没有正式回答 — 请重试或换模型"),
      ));
    }
    return Err(ApiTurnError::new(
      ApiErrorKind::EmptyReply,
      None,
      crate::ui_strings::tr("服务商未返回有效回复文本"),
    ));
  }
  Ok(content)
}

/// Stack v0.5.43 (B2): copy of the messages with every image_url
/// part removed (text parts kept) — the resend-without-image body.
pub fn strip_image_parts(messages: &[Value]) -> Vec<Value> {
  messages
    .iter()
    .map(|m| {
      let mut m = m.clone();
      if let Some(parts) = m.get("content").and_then(|c| c.as_array()).cloned() {
        let kept: Vec<Value> = parts
          .into_iter()
          .filter(|p| p.get("type").and_then(|t| t.as_str()) != Some("image_url"))
          .collect();
        if kept.len() == 1 {
          if let Some(text) = kept[0].get("text").and_then(|t| t.as_str()) {
            m["content"] = Value::String(text.to_string());
            return m;
          }
        }
        m["content"] = Value::Array(kept);
      }
      m
    })
    .collect()
}

pub fn messages_have_images(messages: &[Value]) -> bool {
  messages.iter().any(|m| {
    m.get("content")
      .and_then(|c| c.as_array())
      .is_some_and(|parts| {
        parts
          .iter()
          .any(|p| p.get("type").and_then(|t| t.as_str()) == Some("image_url"))
      })
  })
}

#[cfg_attr(not(desktop), allow(dead_code))]
pub fn build_cli_args_and_stdin(args: &[String], prompt: &str) -> (Vec<String>, Option<String>) {
  let uses_placeholder = args.iter().any(|a| a.contains("{prompt}"));
  if uses_placeholder {
    let resolved = args
      .iter()
      .map(|a| a.replace("{prompt}", prompt))
      .collect::<Vec<_>>();
    (resolved, None)
  } else {
    (args.to_vec(), Some(prompt.to_string()))
  }
}

/// Stack v0.5.41 (A1): delay before retrying an HTTP 429 from an
/// OpenAI-compatible API member. Pure — shared by the retry loop in
/// execute_openai_api_turn and the harness. `attempt` is 1-based: the
/// attempt that JUST got the 429. Only 429 ever retries (any other
/// status returns None); attempt 3 is the last allowed, so it also
/// returns None. A present Retry-After wins (seconds, or an HTTP
/// date); otherwise exponential backoff 5 s -> 15 s. A Retry-After
/// delay is capped at 120 s so one header cannot eat the whole
/// Review stage budget (270/630 s).
pub fn api_429_retry_delay(
  status: u16,
  attempt: u32,
  retry_after: Option<&str>,
) -> Option<Duration> {
  if status != 429 || attempt >= 3 {
    return None;
  }
  if let Some(raw) = retry_after {
    if let Some(secs) = parse_retry_after_secs(raw) {
      // Stack v0.5.43 (B4): floor of 2 s — Retry-After: 0 (or a past
      // HTTP-date) must not become an instant hammer retry; cap
      // stays 120 s. HTTP-date parsing above is unchanged.
      return Some(Duration::from_secs(secs.clamp(2, 120)));
    }
  }
  Some(Duration::from_secs(if attempt == 1 { 5 } else { 15 }))
}

/// Stack v0.5.41 (A1): parse a Retry-After value into seconds to
/// wait from now. Plain seconds ("5") pass through; an IMF-fixdate
/// ("Wed, 21 Oct 2015 07:28:00 GMT") is converted to epoch seconds
/// and measured against now (0 when the date is already past). Pure;
/// no date crate lives in this tree, so the civil-date math is
/// hand-rolled (days-from-civil). Anything unparsable returns None
/// and the caller falls back to the backoff.
pub fn parse_retry_after_secs(raw: &str) -> Option<u64> {
  let t = raw.trim();
  if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
    return t.parse::<u64>().ok();
  }
  // IMF-fixdate: "Wed, 21 Oct 2015 07:28:00 GMT".
  let after_weekday = t.split_once(',').map(|(_, rest)| rest.trim()).unwrap_or(t);
  let mut parts = after_weekday.split_whitespace();
  let day: u32 = parts.next()?.parse().ok()?;
  let month = match parts.next()? {
    "Jan" => 1,
    "Feb" => 2,
    "Mar" => 3,
    "Apr" => 4,
    "May" => 5,
    "Jun" => 6,
    "Jul" => 7,
    "Aug" => 8,
    "Sep" => 9,
    "Oct" => 10,
    "Nov" => 11,
    "Dec" => 12,
    _ => return None,
  };
  let year: i64 = parts.next()?.parse().ok()?;
  let time = parts.next()?;
  if parts.next() != Some("GMT") {
    return None;
  }
  // The date must be a real calendar day — "32 Oct" is not a date
  // the provider can mean, and silently mapping it to 1 Nov would
  // wait a day longer than intended.
  let max_day = match month {
    1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
    4 | 6 | 9 | 11 => 30,
    2 => {
      if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
        29
      } else {
        28
      }
    }
    _ => return None,
  };
  if day == 0 || day > max_day {
    return None;
  }
  let mut time_parts = time.split(':');
  let hour: u64 = time_parts.next()?.parse().ok()?;
  let min: u64 = time_parts.next()?.parse().ok()?;
  let sec: u64 = time_parts.next()?.parse().ok()?;
  if time_parts.next().is_some() || hour > 23 || min > 59 || sec > 60 {
    return None;
  }
  let days = days_from_civil(year, month, day);
  let target = (days * 86_400 + (hour * 3600 + min * 60 + sec) as i64).max(0) as u64;
  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_secs())
    .unwrap_or(0);
  Some(target.saturating_sub(now))
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
  let y_adj = if month <= 2 { year - 1 } else { year };
  let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
  let yoe = y_adj - era * 400;
  let mp = ((month + 9) % 12) as i64;
  let doy = (153 * mp + 2) / 5 + day as i64 - 1;
  let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
  era * 146_097 + doe - 719_468
}

/// Stack v0.5.43 (B4) streaming-aware timeouts: connect 15 s, first
/// response 180 s (reasoning models think before headers), idle
/// between chunks 120 s (a flowing stream is NEVER killed by a
/// total-request clock — the old flat 120 s did exactly that),
/// absolute turn cap 600 s (aligns with the 600 s poll / 630 s
/// Review stage window so one API turn cannot outlive its stage).
pub const API_CONNECT_TIMEOUT_SECS: u64 = 15;
pub const API_FIRST_RESPONSE_TIMEOUT_SECS: u64 = 180;
pub const API_STREAM_IDLE_TIMEOUT_SECS: u64 = 120;
pub const API_TURN_TOTAL_TIMEOUT_SECS: u64 = 600;

pub async fn execute_openai_api_turn<F>(
  agent: &ExternalAgentRecord,
  messages: Vec<Value>,
  mut on_progress: F,
) -> Result<ApiTurnOk, ApiTurnError>
where
  F: FnMut(String),
{
  let endpoint = build_openai_endpoint(&agent.base_url);
  let client = crate::platform::new_reqwest_client_builder()
    .connect_timeout(Duration::from_secs(API_CONNECT_TIMEOUT_SECS))
    .build()
    .map_err(|e| {
      let mut err = ApiTurnError::new(
        ApiErrorKind::Network,
        None,
        crate::ui_strings::tr("无法连接服务商 (网络) — 请检查连接后重试"),
      );
      err.detail = e.to_string();
      err
    })?;

  let turn_deadline = Instant::now() + Duration::from_secs(API_TURN_TOTAL_TIMEOUT_SECS);
  let mut current_messages = messages;
  let mut image_dropped = false;
  // A1: attempt counts 429 retries only (max 3 POSTs for a pure
  // 429). The image resend is a separate one-shot flag.
  let mut attempt: u32 = 0;
  let mut last_wait_secs: u64 = 0;
  loop {
    attempt += 1;
    let body = serde_json::json!({
      "model": agent.model,
      "stream": true,
      "messages": current_messages,
    });
    let body_bytes = serde_json::to_vec(&body).map_err(|e| {
      let mut err = ApiTurnError::new(
        ApiErrorKind::OtherHttp,
        None,
        crate::ui_strings::tr("服务商未返回有效回复文本"),
      );
      err.detail = e.to_string();
      err
    })?;
    let mut req = client
      .post(&endpoint)
      .header(reqwest::header::CONTENT_TYPE, "application/json")
      .body(body_bytes);
    if !agent.api_key.trim().is_empty() {
      req = req.bearer_auth(agent.api_key.trim());
    }
    let send_fut = req.send();
    let resp = match tokio::time::timeout(
      Duration::from_secs(API_FIRST_RESPONSE_TIMEOUT_SECS),
      send_fut,
    )
    .await
    {
      Ok(Ok(r)) => r,
      Ok(Err(e)) => {
        let kind = if e.is_timeout() {
          ApiErrorKind::Timeout
        } else {
          ApiErrorKind::Network
        };
        let mut err = ApiTurnError::new(
          kind,
          None,
          if kind == ApiErrorKind::Timeout {
            crate::ui_strings::tr("服务商无响应 (超时) — 请重试")
          } else {
            crate::ui_strings::tr("无法连接服务商 (网络) — 请检查连接后重试")
          },
        );
        err.detail = e.to_string();
        crate::diag_log::diag_log(&format!(
          "[api-error] {} kind={kind:?} detail={}",
          agent.name, err.detail
        ));
        return Err(err);
      }
      Err(_) => {
        return Err(ApiTurnError::new(
          ApiErrorKind::Timeout,
          None,
          crate::ui_strings::tr("服务商无响应 (超时) — 请重试"),
        ));
      }
    };

    let status = resp.status().as_u16();
    if status == 429 {
      let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
      let raw_err = resp.text().await.unwrap_or_default();
      match api_429_retry_delay(429, attempt, retry_after.as_deref()) {
        Some(delay) => {
          last_wait_secs = delay.as_secs();
          crate::diag_log::diag_log(&format!(
            "[api-429] {} attempt {attempt} got HTTP 429 — waiting {}s before retry",
            agent.name,
            delay.as_secs()
          ));
          on_progress(crate::ui_strings::tr_fmt(
            "被服务商限流 (429) — 等待 {} 秒后重试…",
            &[&delay.as_secs().to_string()],
          ));
          tokio::time::sleep(delay).await;
          continue;
        }
        None => {
          crate::diag_log::diag_log(&format!(
            "[api-429] {} attempt {attempt} got HTTP 429 — no retry left (max 3 attempts)",
            agent.name
          ));
          // Wait hint = actual capped wait (floor 2, cap 120),
          // never the raw header value.
          let wait_hint = retry_after
            .as_deref()
            .and_then(parse_retry_after_secs)
            .map(|secs| secs.clamp(2, 120))
            .unwrap_or_else(|| last_wait_secs.max(15));
          let mut err = ApiTurnError::new(
            ApiErrorKind::RateLimited,
            Some(429),
            api_error_message(429, wait_hint),
          );
          err.detail = provider_error_detail(&raw_err);
          err.transport_retried = true;
          return Err(err);
        }
      }
    }

    if !(200..300).contains(&status) {
      let raw_err = resp.text().await.unwrap_or_default();
      // Stack v0.5.45 (B3): context-length rejection maps to its
      // own kind/message (and never triggers the image-drop resend
      // below: dropping images does not fix an over-long prompt).
      if is_context_length_error(&raw_err) {
        let mut err = ApiTurnError::new(
          ApiErrorKind::ContextTooLong,
          Some(status),
          context_length_error_message(status),
        );
        err.detail = provider_error_detail(&raw_err);
        crate::diag_log::diag_log(&format!(
          "[api-error] {} status={status} kind=ContextTooLong detail={}",
          agent.name, err.detail
        ));
        return Err(err);
      }
      // B2: provider rejected the request while images were attached
      // (400) — resend ONCE without images instead of failing every
      // manual Retry the same way. Caller marks the member so later
      // turns skip images until the record is edited.
      if status == 400 && !image_dropped && messages_have_images(&current_messages) {
        crate::diag_log::diag_log(&format!(
          "[api-image] {} HTTP 400 with images — resending once without images detail={}",
          agent.name,
          provider_error_detail(&raw_err)
        ));
        current_messages = strip_image_parts(&current_messages);
        image_dropped = true;
        attempt = attempt.saturating_sub(1);
        continue;
      }
      let mut err = ApiTurnError::new(
        api_error_kind_for_status(status),
        Some(status),
        api_error_message(status, 0),
      );
      err.detail = provider_error_detail(&raw_err);
      crate::diag_log::diag_log(&format!(
        "[api-error] {} status={status} detail={}",
        agent.name, err.detail
      ));
      return Err(err);
    }

    // 2xx: SSE stream, plain JSON, or a non-OpenAI shape (HTML page,
    // JSON error object). All fold into SseReplyState.
    let content_type = resp
      .headers()
      .get(reqwest::header::CONTENT_TYPE)
      .and_then(|v| v.to_str().ok())
      .unwrap_or("")
      .to_ascii_lowercase();
    let mut resp = resp;
    let mut state = SseReplyState::default();
    if !content_type.contains("text/event-stream") {
      // Read the whole body with the idle bound per chunk.
      let mut raw: Vec<u8> = Vec::new();
      loop {
        match tokio::time::timeout(
          Duration::from_secs(API_STREAM_IDLE_TIMEOUT_SECS),
          resp.chunk(),
        )
        .await
        {
          Ok(Ok(Some(chunk))) => {
            raw.extend_from_slice(&chunk);
            if Instant::now() > turn_deadline {
              break;
            }
          }
          Ok(Ok(None)) => break,
          Ok(Err(e)) => {
            let mut err = ApiTurnError::new(
              ApiErrorKind::StreamInterrupted,
              None,
              crate::ui_strings::tr("回复在流式传输中中断 — 上面是不完整内容，请重试"),
            );
            err.detail = e.to_string();
            return Err(err);
          }
          Err(_) => {
            return Err(ApiTurnError::new(
              ApiErrorKind::Timeout,
              None,
              crate::ui_strings::tr("服务商无响应 (超时) — 请重试"),
            ));
          }
        }
      }
      let text = String::from_utf8_lossy(&raw);
      let trimmed = text.trim();
      if trimmed.starts_with('<') || content_type.contains("text/html") {
        let mut err = ApiTurnError::new(
          ApiErrorKind::HtmlResponse,
          Some(status),
          crate::ui_strings::tr(
            "服务商返回了 HTML 页面而非 API 响应 — 请检查 Configure 中的 base URL",
          ),
        );
        err.detail = trimmed.chars().take(160).collect();
        return Err(err);
      }
      // Some providers ignore stream:true and answer SSE anyway
      // without the event-stream content type.
      if trimmed.starts_with("data:") {
        for line in trimmed.lines() {
          apply_openai_sse_line(&mut state, line);
        }
      } else {
        match serde_json::from_str::<Value>(trimmed) {
          Ok(parsed) => {
            apply_openai_json_body(&mut state, &parsed);
          }
          Err(e) => {
            let mut err = ApiTurnError::new(
              ApiErrorKind::ProviderErrorInBody,
              Some(status),
              crate::ui_strings::tr("服务商在响应中返回了错误"),
            );
            err.detail = format!("{e}: {}", trimmed.chars().take(160).collect::<String>());
            return Err(err);
          }
        }
      }
      let text = finish_openai_reply(&state)?;
      return Ok(ApiTurnOk {
        text,
        image_dropped,
      });
    }

    // SSE streaming with idle + total bounds. Partial text streams
    // to the bubble; reasoning never does.
    let mut line_buf: Vec<u8> = Vec::new();
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    loop {
      if Instant::now() > turn_deadline {
        let mut err = ApiTurnError::new(
          ApiErrorKind::Timeout,
          None,
          crate::ui_strings::tr("服务商无响应 (超时) — 请重试"),
        );
        err.partial = state.content.trim().to_string();
        return Err(err);
      }
      let chunk = match tokio::time::timeout(
        Duration::from_secs(API_STREAM_IDLE_TIMEOUT_SECS),
        resp.chunk(),
      )
      .await
      {
        Ok(Ok(Some(c))) => c,
        Ok(Ok(None)) => break,
        Ok(Err(e)) => {
          let mut err = ApiTurnError::new(
            ApiErrorKind::StreamInterrupted,
            None,
            crate::ui_strings::tr("回复在流式传输中中断 — 上面是不完整内容，请重试"),
          );
          err.detail = e.to_string();
          err.partial = state.content.trim().to_string();
          return Err(err);
        }
        Err(_) => {
          let mut err = ApiTurnError::new(
            ApiErrorKind::Timeout,
            None,
            crate::ui_strings::tr("服务商无响应 (超时) — 请重试"),
          );
          err.partial = state.content.trim().to_string();
          return Err(err);
        }
      };
      line_buf.extend_from_slice(&chunk);
      while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
        let line_bytes: Vec<u8> = line_buf.drain(..=pos).collect();
        let line = String::from_utf8_lossy(&line_bytes);
        apply_openai_sse_line(&mut state, &line);
      }
      if !state.content.trim().is_empty()
        && last_emit.elapsed() >= Duration::from_millis(180)
      {
        last_emit = Instant::now();
        on_progress(state.content.trim().to_string());
      }
    }
    if !line_buf.is_empty() {
      let line = String::from_utf8_lossy(&line_buf);
      apply_openai_sse_line(&mut state, &line);
    }
    let text = finish_openai_reply(&state)?;
    return Ok(ApiTurnOk {
      text,
      image_dropped,
    });
  }
}

/// Stack v0.5.43 (B5): test-connection result. `status` is one of
/// ok / auth_failed / failed / inconclusive. Inconclusive means the
/// cheap probe cannot judge (provider has no /models endpoint, CLI
/// on mobile) — it must never mark the member unhealthy.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalTestResult {
  pub ok: bool,
  pub status: String,
  pub detail: String,
  pub checked_at_ms: u64,
}

/// Pure status decision for a GET /models probe (B5). Exactly one
/// request is made by the caller; there is no A1 retry here, so a
/// test never burns 3 requests of a rate-limited provider.
pub fn classify_models_probe(
  status: u16,
  model_listed: Option<bool>,
) -> (bool, &'static str) {
  match status {
    200..=299 => match model_listed {
      Some(true) => (true, "ok"),
      Some(false) => (false, "failed"),
      None => (true, "ok"),
    },
    401 => (false, "auth_failed"),
    404 | 405 | 501 => (false, "inconclusive"),
    _ => (false, "failed"),
  }
}

pub fn build_models_endpoint(base_url: &str) -> String {
  let clean = base_url.trim().trim_end_matches('/');
  let base = clean.strip_suffix("/chat/completions").unwrap_or(clean);
  format!("{base}/models")
}


/// Stack v0.5.63: parse an OpenAI-compatible GET /models body into a
/// sorted, de-duplicated model-id list. Accepts {data:[{id}]},
/// {models:[{id}|"name"]} and a bare array. Pure — unit-tested with
/// mock bodies (no network, no API key in any log).
pub fn parse_model_ids(raw: &str) -> Vec<String> {
  let Ok(v) = serde_json::from_str::<Value>(raw) else {
    return Vec::new();
  };
  let items: Vec<Value> = if let Some(arr) = v.as_array() {
    arr.clone()
  } else if let Some(arr) = v.get("data").and_then(|d| d.as_array()) {
    arr.clone()
  } else if let Some(arr) = v.get("models").and_then(|d| d.as_array()) {
    arr.clone()
  } else {
    Vec::new()
  };
  let mut ids: Vec<String> = items
    .iter()
    .filter_map(|m| {
      m.as_str()
        .map(|s| s.to_string())
        .or_else(|| m.get("id").and_then(|i| i.as_str()).map(|s| s.to_string()))
        .or_else(|| m.get("name").and_then(|i| i.as_str()).map(|s| s.to_string()))
    })
    .map(|s| s.trim().chars().take(120).collect::<String>())
    .filter(|s| !s.is_empty())
    .collect();
  ids.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
  ids.dedup();
  ids.truncate(500);
  ids
}

/// Stack v0.5.63: ONE GET /models for the model picker. Honest
/// errors only — the caller keeps manual typing either way. The API
/// key goes in the Authorization header and is never logged.
pub async fn fetch_model_list(base_url: &str, api_key: &str) -> Result<Vec<String>, String> {
  let endpoint = build_models_endpoint(base_url);
  let client = crate::platform::new_reqwest_client_builder()
    .connect_timeout(Duration::from_secs(10))
    .timeout(Duration::from_secs(15))
    .build()
    .map_err(|_| crate::ui_strings::tr("获取模型列表失败 — 请手动填写模型名"))?;
  let mut req = client.get(&endpoint);
  if !api_key.trim().is_empty() {
    req = req.bearer_auth(api_key.trim());
  }
  let resp = req.send().await.map_err(|_| {
    format!(
      "{} — {}",
      crate::ui_strings::tr("无法连接服务商 (网络) — 请检查连接后重试"),
      crate::ui_strings::tr("获取模型列表失败 — 请手动填写模型名")
    )
  })?;
  let status = resp.status().as_u16();
  let raw = resp.text().await.unwrap_or_default();
  if !(200..300).contains(&status) {
    let main = api_error_message(status, 0);
    let det = provider_error_detail(&raw);
    let detail = if det.is_empty() {
      main
    } else {
      format!("{main} — {}", det.chars().take(160).collect::<String>())
    };
    return Err(format!(
      "{detail} · {}",
      crate::ui_strings::tr("获取模型列表失败 — 请手动填写模型名")
    ));
  }
  let ids = parse_model_ids(&raw);
  if ids.is_empty() {
    return Err(crate::ui_strings::tr("服务商没有返回模型列表 — 请手动填写模型名"));
  }
  Ok(ids)
}

/// Stack v0.5.43 (B5): ONE GET /models request, short timeout, no
/// retry. Passing /models proves the key + endpoint, NOT that the
/// model can chat — the detail label says so honestly.
pub async fn test_openai_connection(agent: &ExternalAgentRecord) -> ExternalTestResult {
  let checked_at_ms = now_ms();
  let endpoint = build_models_endpoint(&agent.base_url);
  let client = match crate::platform::new_reqwest_client_builder()
    .connect_timeout(Duration::from_secs(10))
    .timeout(Duration::from_secs(15))
    .build()
  {
    Ok(c) => c,
    Err(e) => {
      return ExternalTestResult {
        ok: false,
        status: "failed".to_string(),
        detail: e.to_string(),
        checked_at_ms,
      }
    }
  };
  let mut req = client.get(&endpoint);
  if !agent.api_key.trim().is_empty() {
    req = req.bearer_auth(agent.api_key.trim());
  }
  match req.send().await {
    Ok(resp) => {
      let status = resp.status().as_u16();
      let raw = resp.text().await.unwrap_or_default();
      let model_listed = serde_json::from_str::<Value>(&raw).ok().and_then(|v| {
        let data = v.get("data")?.as_array()?;
        Some(
          data
            .iter()
            .any(|m| m.get("id").and_then(|i| i.as_str()) == Some(agent.model.trim())),
        )
      });
      let (ok, st) = classify_models_probe(status, model_listed);
      let detail = match (st, model_listed) {
        ("ok", Some(true)) => crate::ui_strings::tr(
          "连接正常：模型已在服务商列表中（未验证能否对话）",
        ),
        ("failed", Some(false)) => {
          crate::ui_strings::tr("已连接，但模型不在服务商列表中 — 请检查模型名")
        }
        ("inconclusive", _) => crate::ui_strings::tr(
          "服务商不支持模型列表接口，无法判定 — 保存后发一条消息验证",
        ),
        _ => {
          let main = api_error_message(status, 0);
          let det = provider_error_detail(&raw);
          if det.is_empty() {
            main
          } else {
            format!("{main} — {}", det.chars().take(160).collect::<String>())
          }
        }
      };
      ExternalTestResult {
        ok,
        status: st.to_string(),
        detail,
        checked_at_ms,
      }
    }
    Err(e) => ExternalTestResult {
      ok: false,
      status: "failed".to_string(),
      detail: format!(
        "{} — {e}",
        crate::ui_strings::tr("无法连接服务商 (网络) — 请检查连接后重试")
      ),
      checked_at_ms,
    },
  }
}

/// Stack v0.5.43 (B5): CLI probe — binary exists + --version, desktop
/// only, 5 s bound. Never runs the member's configured args.
#[cfg(desktop)]
pub fn test_cli_connection(agent: &ExternalAgentRecord) -> ExternalTestResult {
  let checked_at_ms = now_ms();
  let cmd_name = agent.command.trim().to_string();
  let mut cmd = Command::new(&cmd_name);
  cmd.arg("--version");
  if let Some(path_val) = build_augmented_path() {
    cmd.env("PATH", path_val);
  }
  cmd.stdin(Stdio::null());
  cmd.stdout(Stdio::piped());
  cmd.stderr(Stdio::piped());
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    cmd.creation_flags(CREATE_NO_WINDOW);
  }
  // Stack v0.5.44 (A3/B9): own process group so cancel/timeout can
  // kill the whole tree (see kill_cli_process_tree).
  #[cfg(unix)]
  {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
  }
  match cmd.spawn() {
    Err(_) => ExternalTestResult {
      ok: false,
      status: "failed".to_string(),
      detail: crate::ui_strings::tr_fmt("找不到 CLI 程序「{}」", &[&cmd_name]),
      checked_at_ms,
    },
    Ok(mut child) => {
      let deadline = Instant::now() + Duration::from_secs(5);
      loop {
        match child.try_wait() {
          Ok(Some(_status)) => {
            let mut out = String::new();
            if let Some(mut so) = child.stdout.take() {
              let _ = so.read_to_string(&mut out);
            }
            let version: String = out.trim().lines().next().unwrap_or("").chars().take(80).collect();
            return ExternalTestResult {
              ok: true,
              status: "ok".to_string(),
              detail: crate::ui_strings::tr_fmt(
                "CLI 程序可运行：{}",
                &[&if version.is_empty() {
                  cmd_name.clone()
                } else {
                  version
                }],
              ),
              checked_at_ms,
            };
          }
          Ok(None) => {
            if Instant::now() > deadline {
              let _ = child.kill();
              let _ = child.wait();
              return ExternalTestResult {
                ok: false,
                status: "inconclusive".to_string(),
                detail: crate::ui_strings::tr("服务商无响应 (超时) — 请重试"),
                checked_at_ms,
              };
            }
            std::thread::sleep(Duration::from_millis(60));
          }
          Err(e) => {
            return ExternalTestResult {
              ok: false,
              status: "failed".to_string(),
              detail: e.to_string(),
              checked_at_ms,
            }
          }
        }
      }
    }
  }
}

#[cfg(desktop)]
fn build_augmented_path() -> Option<String> {
  #[cfg(unix)]
  {
    let cur = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut parts: Vec<String> = if cur.is_empty() {
      Vec::new()
    } else {
      cur.split(':').map(|s| s.to_string()).collect()
    };
    let mut extras = vec![
      "/opt/homebrew/bin".to_string(),
      "/usr/local/bin".to_string(),
      "/usr/bin".to_string(),
      "/bin".to_string(),
    ];
    if !home.is_empty() {
      extras.push(format!("{home}/.local/bin"));
      extras.push(format!("{home}/.npm-global/bin"));
      extras.push(format!("{home}/.cargo/bin"));
    }
    for ex in extras {
      if !parts.iter().any(|p| p == &ex) {
        parts.push(ex);
      }
    }
    Some(parts.join(":"))
  }
  #[cfg(not(unix))]
  {
    None
  }
}

#[cfg(desktop)]
enum CliStreamEvent {
  Stdout(String),
  Stderr(String),
  Finished(Result<Option<i32>, String>),
}

/// Stack v0.5.44 (A3/B9): kill the whole CLI process tree, not
/// just the direct child — agents spawn shells/tools that would
/// otherwise keep running after cancel/timeout. Unix: the child
/// starts in its own process group (below), signal the group.
/// Windows: taskkill /T. Best-effort; caller still child.kill()s.
#[cfg(desktop)]
fn kill_cli_process_tree(pid: u32) {
  #[cfg(unix)]
  {
    let _ = Command::new("kill")
      .args(["-TERM", &format!("-{pid}")])
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
  }
  #[cfg(windows)]
  {
    let _ = Command::new("taskkill")
      .args(["/PID", &pid.to_string(), "/T", "/F"])
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
  }
  #[cfg(not(any(unix, windows)))]
  let _ = pid;
}

#[cfg(desktop)]
pub async fn execute_local_cli_turn<F>(
  agent: &ExternalAgentRecord,
  full_prompt: &str,
  mut on_progress: F,
) -> Result<String, String>
where
  F: FnMut(String),
{
  let (final_args, stdin_payload) = build_cli_args_and_stdin(&agent.args, full_prompt);
  let mut cmd = Command::new(&agent.command);
  cmd.args(&final_args);
  if let Some(dir) = agent.workdir.as_deref().filter(|d| !d.trim().is_empty()) {
    cmd.current_dir(dir);
  }
  if let Some(path_val) = build_augmented_path() {
    cmd.env("PATH", path_val);
  }
  if stdin_payload.is_some() {
    cmd.stdin(Stdio::piped());
  } else {
    cmd.stdin(Stdio::null());
  }
  cmd.stdout(Stdio::piped());
  cmd.stderr(Stdio::piped());

  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    cmd.creation_flags(CREATE_NO_WINDOW);
  }

  let mut child = cmd
    .spawn()
    .map_err(|e| crate::ui_strings::tr_fmt("Failed to start local CLI '{}': {}", &[&agent.command, &e.to_string()]))?;

  if let (Some(mut stdin_handle), Some(input_text)) = (child.stdin.take(), stdin_payload) {
    std::thread::spawn(move || {
      let _ = stdin_handle.write_all(input_text.as_bytes());
      let _ = stdin_handle.flush();
    });
  }

  let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CliStreamEvent>();

  if let Some(mut stdout) = child.stdout.take() {
    let tx_out = tx.clone();
    std::thread::spawn(move || {
      let mut buf = [0u8; 4096];
      while let Ok(n) = stdout.read(&mut buf) {
        if n == 0 {
          break;
        }
        let s = String::from_utf8_lossy(&buf[..n]).to_string();
        let _ = tx_out.send(CliStreamEvent::Stdout(s));
      }
    });
  }

  if let Some(mut stderr) = child.stderr.take() {
    let tx_err = tx.clone();
    std::thread::spawn(move || {
      let mut buf = [0u8; 2048];
      while let Ok(n) = stderr.read(&mut buf) {
        if n == 0 {
          break;
        }
        let s = String::from_utf8_lossy(&buf[..n]).to_string();
        let _ = tx_err.send(CliStreamEvent::Stderr(s));
      }
    });
  }

  let (kill_tx, kill_rx) = std::sync::mpsc::channel::<()>();
  let tx_done = tx.clone();
  drop(tx);
  std::thread::spawn(move || {
    loop {
      match child.try_wait() {
        Ok(Some(status)) => {
          let _ = tx_done.send(CliStreamEvent::Finished(Ok(status.code())));
          return;
        }
        Ok(None) => {
          // Stack v0.5.44 (A3/B9): an explicit kill signal OR the
          // turn future being dropped (user cancel drops kill_tx)
          // both kill the process TREE — before, cancel left the
          // CLI running until the 120s timeout.
          match kill_rx.try_recv() {
            Ok(()) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
              kill_cli_process_tree(child.id());
              let _ = child.kill();
              let _ = child.wait();
              let _ = tx_done.send(CliStreamEvent::Finished(Err(
                crate::ui_strings::tr("Local CLI timed out (120 seconds)"),
              )));
              return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
          }
          std::thread::sleep(Duration::from_millis(80));
        }
        Err(err) => {
          let _ = tx_done.send(CliStreamEvent::Finished(Err(crate::ui_strings::tr_fmt(
            "Failed waiting for the CLI process to exit: {}",
            &[&err.to_string()],
          ))));
          return;
        }
      }
    }
  });

  let mut stdout_acc = String::new();
  let mut stderr_acc = String::new();
  let mut exit_result: Option<Result<Option<i32>, String>> = None;
  let mut last_emit = Instant::now() - Duration::from_secs(1);
  let deadline = tokio::time::Instant::now() + Duration::from_secs(120);

  loop {
    let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remain.is_zero() {
      let _ = kill_tx.send(());
      return Err(crate::ui_strings::tr("Local CLI timed out (120 seconds)"));
    }
    match tokio::time::timeout(remain, rx.recv()).await {
      Ok(Some(CliStreamEvent::Stdout(chunk))) => {
        stdout_acc.push_str(&chunk);
        if last_emit.elapsed() >= Duration::from_millis(180) && !stdout_acc.trim().is_empty() {
          last_emit = Instant::now();
          on_progress(stdout_acc.trim().to_string());
        }
      }
      Ok(Some(CliStreamEvent::Stderr(chunk))) => {
        if stderr_acc.len() < 2048 {
          stderr_acc.push_str(&chunk);
        }
      }
      Ok(Some(CliStreamEvent::Finished(res))) => {
        exit_result = Some(res);
      }
      Ok(None) => break,
      Err(_) => {
        let _ = kill_tx.send(());
        return Err(crate::ui_strings::tr("Local CLI timed out (120 seconds)"));
      }
    }
  }

  let final_out = stdout_acc.trim().to_string();
  match exit_result {
    Some(Err(timeout_err)) => Err(timeout_err),
    Some(Ok(Some(code))) if code != 0 && final_out.is_empty() => {
      let err_detail: String = stderr_acc.trim().chars().take(240).collect();
      if err_detail.is_empty() {
        Err(crate::ui_strings::tr_fmt("Local CLI exited with code {} and returned no content", &[&code.to_string()]))
      } else {
        Err(crate::ui_strings::tr_fmt("CLI error ({}): {}", &[&code.to_string(), &err_detail]))
      }
    }
    _ => {
      if final_out.is_empty() {
        let err_detail: String = stderr_acc.trim().chars().take(240).collect();
        if err_detail.is_empty() {
          Err(crate::ui_strings::tr("The local CLI produced no valid output"))
        } else {
          Err(err_detail)
        }
      } else {
        Ok(final_out)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{
    api_429_retry_delay, build_cli_args_and_stdin, build_openai_endpoint,
    extract_openai_sse_delta, normalize_external_agent_input, parse_model_ids,
    parse_retry_after_secs,
    Duration,
  };
  use crate::storage::ExternalAgentKind;

  #[test]
  fn openai_endpoint_and_sse_delta_parse_cleanly() {
    assert_eq!(
      build_openai_endpoint("https://api.deepseek.com/v1/"),
      "https://api.deepseek.com/v1/chat/completions"
    );
    assert_eq!(
      build_openai_endpoint("https://api.openai.com/v1/chat/completions"),
      "https://api.openai.com/v1/chat/completions"
    );

    let chunks = [
      "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}",
      "data: {\"choices\":[{\"delta\":{\"content\":\"Valkey-\"}}]}",
      "data: {\"choices\":[{\"delta\":{\"content\":\"9921\"}}]}",
      "data: [DONE]",
    ];
    let combined: String = chunks
      .iter()
      .filter_map(|line| extract_openai_sse_delta(line))
      .collect();
    assert_eq!(combined, "Valkey-9921");
  }

  #[test]
  fn parse_model_ids_mock_bodies() {
    // Stack v0.5.63 model picker mock: OpenAI shape, dedup + sort.
    assert_eq!(
      parse_model_ids(
        r#"{"data":[{"id":"deepseek-v4.1-flash-1017"},{"id":"gpt-4o"},{"id":"gpt-4o"},{"id":""}]}"#
      ),
      vec!["deepseek-v4.1-flash-1017".to_string(), "gpt-4o".to_string()]
    );
    assert_eq!(
      parse_model_ids(r#"{"models":[{"name":"qwen2.5:14b"},"llama3"]}"#),
      vec!["llama3".to_string(), "qwen2.5:14b".to_string()]
    );
    // Honest failure shapes: empty list, caller shows manual-typing hint.
    assert!(parse_model_ids(r#"{"data":[]}"#).is_empty());
    assert!(parse_model_ids("not json").is_empty());
    assert!(parse_model_ids(r#"{"error":{"message":"nope"}}"#).is_empty());
  }

  #[test]
  fn cli_args_placeholder_or_stdin_fallback() {
    let (args1, stdin1) =
      build_cli_args_and_stdin(&["-p".into(), "{prompt}".into()], "hello world");
    assert_eq!(args1, vec!["-p", "hello world"]);
    assert_eq!(stdin1, None);

    let (args2, stdin2) = build_cli_args_and_stdin(&["exec".into()], "hello world");
    assert_eq!(args2, vec!["exec"]);
    assert_eq!(stdin2.as_deref(), Some("hello world"));
  }

  #[test]
  fn normalize_external_agent_validates_api_and_cli() {
    let bad_url = normalize_external_agent_input(
      None,
      ExternalAgentKind::OpenaiApi,
      "BadApi",
      "http://example.com/v1",
      "sk-1",
      "gpt-4o",
      "",
      vec![],
      None,
      None,
      false,
      None,
    );
    assert!(bad_url.is_err());

    let local_ok = normalize_external_agent_input(
      None,
      ExternalAgentKind::OpenaiApi,
      "LocalOllama",
      "http://127.0.0.1:11434/v1/",
      "",
      "qwen2.5",
      "",
      vec![],
      None,
      None,
      true,
      Some(100),
    )
    .expect("localhost http should succeed");
    assert_eq!(local_ok.base_url, "http://127.0.0.1:11434/v1");
    // B3: an undersized budget clamps to the floor, never stored raw.
    assert_eq!(
      local_ok.context_budget_chars,
      Some(crate::storage::MIN_CONTEXT_BUDGET_CHARS)
    );

    let cli_ok = normalize_external_agent_input(
      None,
      ExternalAgentKind::LocalCli,
      "Claude Code",
      "",
      "",
      "",
      "claude",
      vec!["-p".into()],
      Some("/tmp"),
      None,
      false,
      None,
    )
    .expect("cli agent should succeed");
    assert_eq!(cli_ok.command, "claude");
    assert_eq!(cli_ok.account_key().provider_id.as_str(), "cli");
  }

  #[test]
  fn api_429_retry_delay_backoff_and_stop() {
    // Stack v0.5.41 (A1): no header -> 5 s after attempt 1, 15 s
    // after attempt 2, stop after attempt 3 (max 3 attempts total).
    assert_eq!(api_429_retry_delay(429, 1, None), Some(Duration::from_secs(5)));
    assert_eq!(api_429_retry_delay(429, 2, None), Some(Duration::from_secs(15)));
    assert_eq!(api_429_retry_delay(429, 3, None), None);
    assert_eq!(api_429_retry_delay(429, 4, None), None);
  }

  #[test]
  fn api_429_retry_delay_non_429_never_retries() {
    // 401/404/500/200 must never retry, on any attempt.
    for status in [200u16, 400, 401, 403, 404, 500, 502, 503] {
      assert_eq!(api_429_retry_delay(status, 1, None), None);
      assert_eq!(api_429_retry_delay(status, 2, Some("5")), None);
    }
  }

  #[test]
  fn api_429_retry_delay_retry_after_wins() {
    // Retry-After seconds override the backoff on both attempts.
    assert_eq!(api_429_retry_delay(429, 1, Some("2")), Some(Duration::from_secs(2)));
    assert_eq!(api_429_retry_delay(429, 2, Some("30")), Some(Duration::from_secs(30)));
    // ...but a huge header cannot eat the whole stage budget.
    assert_eq!(api_429_retry_delay(429, 1, Some("3600")), Some(Duration::from_secs(120)));
    // An unparsable header falls back to the backoff, not to None.
    assert_eq!(api_429_retry_delay(429, 1, Some("soon")), Some(Duration::from_secs(5)));
  }

  #[test]
  fn parse_retry_after_secs_shapes() {
    assert_eq!(parse_retry_after_secs("0"), Some(0));
    assert_eq!(parse_retry_after_secs("  7  "), Some(7));
    assert_eq!(parse_retry_after_secs(""), None);
    assert_eq!(parse_retry_after_secs("soon"), None);
    assert_eq!(parse_retry_after_secs("Wed, 32 Oct 2015 07:28:00 GMT"), None);
    assert_eq!(parse_retry_after_secs("Wed, 21 Foo 2015 07:28:00 GMT"), None);
    assert_eq!(parse_retry_after_secs("Sat, 29 Feb 2025 07:28:00 GMT"), None);
    // A date far in the past waits 0 s; a date far in the future
    // waits a positive number of seconds.
    assert_eq!(parse_retry_after_secs("Wed, 21 Oct 2015 07:28:00 GMT"), Some(0));
    let far_future = parse_retry_after_secs("Wed, 21 Oct 2035 07:28:00 GMT")
      .expect("future HTTP date must parse");
    assert!(far_future > 86_400);
  }
}
