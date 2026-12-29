use crate::providers::ProviderId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const STORE_VERSION: u32 = 3;

fn default_true() -> bool {
  true
}

/// Stack v0.5.37: auto-approve defaults ON. The v0.5.26 default was
/// OFF (a one-time migration that forced old stores OFF -> ON was
/// removed then), which respected users who had turned the monitoring
/// bot off. This is the user's personal build and he explicitly asked
/// for the default ON (2026-12-10 10:54 WIB, "ya lu ubah default
/// on"). A stored value is still honoured as-is; only stores without
/// the key get `true`. The forced migration stays removed — the
/// default applies only when the field is absent.
fn default_relay_hops() -> u8 {
  // Stack v0.5.50 (B5): 0 = AUTO — the effective cap is members + 1,
  // computed at read time (effective_max_relay_hops). An explicit value
  // (1..=100) always wins; old stores keep whatever they already hold.
  0
}

/// Stack v0.5.54 (Ngobrol Tahap 1): default total successful replies
/// per Ngobrol round. Separate field/sentinel from max_relay_hops.
fn default_chat_replies() -> u8 {
  crate::ngobrol::DEFAULT_MAX_CHAT_REPLIES
}

fn default_silent_sync_interval_mins() -> u16 {
  15
}

fn default_webdav_filename() -> String {
  "maam-sync.maam".to_string()
}

fn default_auto_push_interval_mins() -> u16 {
  10
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavConfig {
  #[serde(default)]
  pub url: String,
  #[serde(default)]
  pub username: String,
  #[serde(default)]
  pub password: String,
  #[serde(default = "default_webdav_filename")]
  pub filename: String,
  #[serde(default)]
  pub auto_sync_enabled: bool,
  #[serde(default = "default_true")]
  pub auto_pull_on_startup: bool,
  #[serde(default = "default_auto_push_interval_mins")]
  pub auto_push_interval_mins: u16,
  #[serde(default)]
  pub auto_include_proxy: bool,
  #[serde(default)]
  pub sync_passphrase: String,
  #[serde(default)]
  pub last_sync_at_ms: u64,
  #[serde(default)]
  pub last_remote_exported_at_ms: u64,
  #[serde(default)]
  pub last_sync_status: String,
}

impl Default for WebDavConfig {
  fn default() -> Self {
    Self {
      url: String::new(),
      username: String::new(),
      password: String::new(),
      filename: default_webdav_filename(),
      auto_sync_enabled: false,
      auto_pull_on_startup: true,
      auto_push_interval_mins: default_auto_push_interval_mins(),
      auto_include_proxy: false,
      sync_passphrase: String::new(),
      last_sync_at_ms: 0,
      last_remote_exported_at_ms: 0,
      last_sync_status: String::new(),
    }
  }
}

pub fn default_global_shortcut() -> String {
  #[cfg(target_os = "macos")]
  {
    "CommandOrControl+Shift+M".to_string()
  }
  #[cfg(not(target_os = "macos"))]
  {
    "CommandOrControl+Shift+M".to_string()
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayProxyConfig {
  #[serde(default)]
  pub enabled: bool,
  #[serde(default)]
  pub pool_id: Option<String>,
  #[serde(default)]
  pub node_id: Option<String>,
  #[serde(default)]
  pub manual_url: Option<String>,
  #[serde(default = "default_true")]
  pub bypass_tun: bool,
}

impl Default for RelayProxyConfig {
  fn default() -> Self {
    Self {
      enabled: false,
      pool_id: None,
      node_id: None,
      manual_url: None,
      bypass_tun: true,
    }
  }
}

pub const VALID_REPLY_SOUND_PRESETS: &[&str] = &["crystal", "pop", "marimba", "piano"];

pub fn normalize_reply_sound_preset(raw: &str) -> String {
  let normalized = raw.trim().to_ascii_lowercase();
  if VALID_REPLY_SOUND_PRESETS.contains(&normalized.as_str()) {
    normalized
  } else {
    "crystal".to_string()
  }
}

fn default_reply_sound_preset() -> String {
  "crystal".to_string()
}

/// Default group-prompt language: English (was Chinese until v0.5.8 — the old
/// default made fresh installs fall back to Chinese templates and replies
/// before the frontend synced the active app language via `set_app_language`).
fn default_app_language() -> String {
  "en".to_string()
}

pub const MIN_UI_ZOOM_PERCENT: u16 = 70;
pub const MAX_UI_ZOOM_PERCENT: u16 = 150;

pub fn normalize_ui_zoom_percent(raw: u16) -> u16 {
  raw.clamp(MIN_UI_ZOOM_PERCENT, MAX_UI_ZOOM_PERCENT)
}

fn default_ui_zoom_percent() -> u16 {
  100
}

fn default_reply_sound_volume() -> u8 {
  85
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
  #[serde(default = "default_true")]
  pub minimize_to_tray: bool,
  #[serde(default = "default_global_shortcut")]
  pub global_shortcut: String,
  #[serde(default = "default_ui_zoom_percent")]
  pub ui_zoom_percent: u16,
  #[serde(default = "default_true")]
  pub auto_approve: bool,
  /// Stack v0.5.91 Advanced auto-approve: per-exception opt-ins.
  /// Default OFF = social-post / email-send / checkout cards stay
  /// manual (user decision 2026-12-29); the user may turn each on
  /// in Settings to include that class in auto-approve.
  #[serde(default)]
  pub auto_approve_social_post: bool,
  #[serde(default)]
  pub auto_approve_email_send: bool,
  #[serde(default)]
  pub auto_approve_checkout: bool,
  /// Stack v0.5.70 (tahap 5): run-in-background toggle (mobile).
  /// Default ON = pre-0.5.70 behaviour. OFF only gates work that
  /// has not started yet (next group turn, approval monitor) while
  /// the app is not in the foreground; a running turn finishes,
  /// silent-sync/WebDAV keep running. Stored value always honoured,
  /// no forced migration (same rule as auto_approve).
  #[serde(default = "default_true")]
  pub run_in_background: bool,
  #[serde(default = "default_true")]
  pub isolate_same_proxy_keep_alive: bool,
  #[serde(default = "default_silent_sync_interval_mins")]
  pub silent_sync_interval_mins: u16,
  #[serde(default = "default_true")]
  pub enable_protocol_transport: bool,
  /// Active app language ("id" | "en" | "zh-CN"), synced from the frontend via
  /// `set_app_language`. Group-turn prompt templates follow this language.
  #[serde(default = "default_app_language")]
  pub app_language: String,
  #[serde(default = "default_true")]
  pub reply_notification_enabled: bool,
  #[serde(default = "default_true")]
  pub reply_sound_enabled: bool,
  #[serde(default = "default_reply_sound_preset")]
  pub reply_sound_preset: String,
  #[serde(default = "default_reply_sound_volume")]
  pub reply_sound_volume: u8,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_sound_custom_name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_sound_custom_data_url: Option<String>,
  #[serde(default)]
  pub notify_only_when_background: bool,
  #[serde(default)]
  pub relay_proxy: RelayProxyConfig,
  #[serde(default)]
  pub webdav: WebDavConfig,
  /// Stack v0.5.40: Gofile guest token for the Review large-media
  /// fallback (zero-config — the app creates the guest account
  /// itself on first upload and reuses this token; the user never
  /// sets it). None until the first fallback upload succeeds.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub gofile_guest_token: Option<String>,
  /// Stack v0.5.44 (A4/U-sort): user provider-section order
  /// (provider ids). Empty/absent = registry order, never dirty.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub provider_order: Vec<String>,
  /// Stack v0.5.58: one-shot marker — the v0.5.58 built-in prompt
  /// shortcuts (audit/bug/plan/compare/check) were seeded into this
  /// store once. After that, deleting one keeps it deleted.
  #[serde(default)]
  pub prompt_shortcuts_v2_seeded: bool,
  /// Stack v0.5.61: global proxy-pool switch (kill switch). Default
  /// OFF: accounts bound to a pool connect directly until the user
  /// turns this on. Turning it off sends every pool account direct
  /// on its next connection.
  #[serde(default)]
  pub proxy_pool_enabled: bool,
  /// Stack v0.5.61: the one-time proxy risk warning was acknowledged.
  #[serde(default)]
  pub proxy_pool_risk_ack: bool,
}

impl Default for AppSettings {
  fn default() -> Self {
    Self {
      minimize_to_tray: true,
      global_shortcut: default_global_shortcut(),
      ui_zoom_percent: default_ui_zoom_percent(),
      auto_approve: true,
      auto_approve_social_post: false,
      auto_approve_email_send: false,
      auto_approve_checkout: false,
      run_in_background: true,
      isolate_same_proxy_keep_alive: true,
      silent_sync_interval_mins: default_silent_sync_interval_mins(),
      enable_protocol_transport: true,
      app_language: default_app_language(),
      reply_notification_enabled: true,
      reply_sound_enabled: true,
      reply_sound_preset: default_reply_sound_preset(),
      reply_sound_volume: default_reply_sound_volume(),
      reply_sound_custom_name: None,
      reply_sound_custom_data_url: None,
      notify_only_when_background: false,
      relay_proxy: RelayProxyConfig::default(),
      webdav: WebDavConfig::default(),
      gofile_guest_token: None,
      provider_order: Vec::new(),
      prompt_shortcuts_v2_seeded: false,
      proxy_pool_enabled: false,
      proxy_pool_risk_ack: false,
    }
  }
}

impl AppSettings {
  /// Stack v0.5.61: may this account route through its proxy pool?
  /// Only when bound to a pool AND the global switch is on. Unbound
  /// accounts are unaffected either way; bound accounts with the
  /// switch off connect directly (kill switch / default off).
  pub fn pool_route_allowed(&self, account_has_pool: bool) -> bool {
    !account_has_pool || self.proxy_pool_enabled
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountKey {
  pub provider_id: ProviderId,
  pub uuid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QuotaDetail {
  #[serde(default)]
  pub plan_label: String,
  #[serde(default)]
  pub plan_value: String,
  #[serde(default)]
  pub plan_subtext: Option<String>,
  #[serde(default)]
  pub plan_used_percent: Option<u8>,
  #[serde(default)]
  pub extra_label: Option<String>,
  #[serde(default)]
  pub extra_value: Option<String>,
  #[serde(default)]
  pub extra_subtext: Option<String>,
  #[serde(default)]
  pub extra_used_percent: Option<u8>,
  /// Stack v0.5.9 (P0-4): structured window kind ("5h" | "day" | "week" |
  /// "month") for the primary window, so the frontend detects on this instead
  /// of regexing the (translated) display labels. None = unknown (fallback
  /// to the label regexes).
  #[serde(default)]
  pub plan_window_kind: Option<String>,
  /// Same, for the secondary/extra window (the weekly/monthly cap).
  #[serde(default)]
  pub extra_window_kind: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthState {
  #[default]
  Unknown,
  Authenticated,
  LoggedOut,
}

fn default_sub_node_enabled() -> bool {
  true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionNode {
  pub id: String,
  pub name: String,
  pub protocol: String,
  pub server: String,
  pub port: u16,
  pub outbound: serde_json::Value,
  #[serde(default = "default_sub_node_enabled")]
  pub enabled: bool,
}

fn default_proxy_pool_bypass_tun() -> bool {
  true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyPool {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub proxies: Vec<String>,
  #[serde(default)]
  pub timezone: Option<String>,
  #[serde(default)]
  pub subscription_url: Option<String>,
  #[serde(default)]
  pub node_filter: Option<String>,
  #[serde(default)]
  pub subscription_nodes: Vec<SubscriptionNode>,
  #[serde(default)]
  pub subscription_updated_at_ms: Option<u64>,
  #[serde(default = "default_proxy_pool_bypass_tun")]
  pub bypass_tun: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueAgentProfile {
  pub agent_uid: String,
  pub session_uid: String,
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub description: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub avatar_url: Option<String>,
  #[serde(default)]
  pub is_manus: bool,
  #[serde(default)]
  pub is_custom: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub role_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
  pub provider_id: ProviderId,
  pub uuid: String,
  pub alias: String,
  pub created_at_ms: u64,
  #[serde(default)]
  pub auto_alias: bool,
  #[serde(default)]
  pub proxy_url: Option<String>,
  #[serde(default)]
  pub proxy_via_relay: bool,
  #[serde(default)]
  pub proxy_pool_id: Option<String>,
  #[serde(default)]
  pub proxy_pool_node_id: Option<String>,
  #[serde(default)]
  pub timezone: Option<String>,
  #[serde(default)]
  pub avatar_url: Option<String>,
  #[serde(default)]
  pub quota_text: Option<String>,
  #[serde(default)]
  pub quota_percent: Option<u8>,
  #[serde(default)]
  pub quota_detail: Option<QuotaDetail>,
  #[serde(default)]
  pub auth_state: AuthState,
  #[serde(default)]
  pub cookie_expires_at_ms: Option<u64>,
  #[serde(default)]
  pub cookie_session_only: bool,
  #[serde(default)]
  pub lightweight_chat: bool,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub cue_agents: Vec<CueAgentProfile>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_cue_agent_uid: Option<String>,
  /// Stack v0.5.73 (kategori akun): per-account endpoint URL for
  /// Mail/Lainnya sites (temp-mail inbox link; the query may carry
  /// an email + secret key). Credential-grade: never logged, never
  /// in a notice/error/preview, masked in the UI, and stripped from
  /// every sync payload (the other device re-enters it manually).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub endpoint_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictItem {
  pub uuid: String,
  pub providers: Vec<ProviderId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupReplyStatus {
  Queued,
  Sending,
  Streaming,
  // Stack v0.5.30 (D7): the turn is alive but its Noise connection is
  // down and the poller is backing off + reconnecting. In-flight
  // everywhere Sending/Streaming are (busy guards, stale watchdogs,
  // trim protection); the frontend renders it as the connection
  // status instead of endless Thinking...
  ConnDown,
  WaitingApproval,
  #[default]
  Done,
  NeedsAuth,
  Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSharedSkill {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub description: String,
  #[serde(default)]
  pub content: String,
  #[serde(default = "default_true")]
  pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMemberRole {
  pub member: AccountKey,
  #[serde(default)]
  pub role: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cue_agent_uid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupWorkflowMode {
  #[default]
  Parallel,
  Review,
  A2aRelay,
  /// Stack v0.5.54: Ngobrol (free discussion). Foundation only in
  /// Tahap 1 — dispatch wiring lands in Tahap 2; until then a group
  /// carrying this mode (e.g. synced from a newer build) answers
  /// through the Parallel path. Old builds read it as Parallel.
  Ngobrol,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupThreadBinding {
  pub member: AccountKey,
  pub thread_url: String,
  #[serde(default)]
  pub updated_at_ms: u64,
  // Stack v0.5.12 (P1-5): context protocol state. `context_sent` = the
  // full first-message context was sent to this side chat; `context_hash`
  // = fingerprint of the group state the last context was built from;
  // `last_context` = the serialized group-state snapshot the change
  // notifications were diffed against. Old bindings default to unsent —
  // the full context is sent once more after the update (deliberate;
  // the session_id is untouched, so no duplicate side chat is created).
  #[serde(default)]
  pub context_sent: bool,
  #[serde(default)]
  pub context_hash: u64,
  #[serde(default)]
  pub last_context: String,
  // Stack v0.5.20 (F1/A3): the last turn's history baseline max seq +
  // sent message id, stored on every turn (Ok and poll-timeout). The
  // delayed late-media sweep and the retry re-poll use this window
  // instead of a text-only baseline (identical texts would collide).
  #[serde(default)]
  pub last_turn_baseline_seq: i64,
  #[serde(default)]
  pub last_turn_sent_id: String,
  // Stack v0.5.21 (F2): the last turn's prompt seq, when the poller
  // located the prompt (0 = unknown). The retry re-poll anchors to
  // this seq directly instead of re-matching the (short) question text.
  #[serde(default)]
  pub last_turn_prompt_seq: i64,
}

/// A file staged for a group send (Stack v0.5.11 item 11). The bytes live
/// on disk under `app_data_dir/staging/<upload_id>/data.bin`; only this
/// descriptor is stored on the message, so the message stays small and
/// the file can be uploaded separately to each member that receives the
/// turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedAttachment {
  pub upload_id: String,
  pub name: String,
  pub mime_type: String,
  pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalAgentKind {
  OpenaiApi,
  LocalCli,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalAgentRecord {
  pub id: String,
  pub kind: ExternalAgentKind,
  pub name: String,
  #[serde(default)]
  pub base_url: String,
  #[serde(default)]
  pub api_key: String,
  #[serde(default)]
  pub model: String,
  #[serde(default)]
  pub command: String,
  #[serde(default)]
  pub args: Vec<String>,
  #[serde(default)]
  pub workdir: Option<String>,
  #[serde(default)]
  pub created_at_ms: u64,
  // Stack v0.5.43 (B2/B5): per-member image capability toggle (user
  // opt-in, default off — models differ, never guess) + last known
  // health from test connection / real turns. Parser is manual
  // field-per-field: absent = default, never dirty, no forced
  // migration (same pattern stage 2 must reuse).
  #[serde(default)]
  pub supports_images: bool,
  /// "ok" | "auth_failed" | "failed"; None = never checked / expired
  /// is decided by health_checked_at_ms age, not by clearing here.
  #[serde(default)]
  pub health_status: Option<String>,
  #[serde(default)]
  pub health_checked_at_ms: u64,
  #[serde(default)]
  pub health_detail: String,
  /// Stack v0.5.44 (A2/B8): profile photo as a data URL (256px JPEG
  /// crop from the frontend, same pattern as the group photo).
  /// Capped at 128KB because it rides every snapshot render.
  /// Absent = initial avatar; parser is manual (see load), absent
  /// never dirties the store, no forced migration. Known limit
  /// (plan default): sync merge never updates an existing member,
  /// so a photo change does not propagate to other devices, and a
  /// downgrade to a pre-avatar build drops the field on save.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub avatar: Option<String>,
  /// Stack v0.5.45 (B3): per-member group-turn context budget in
  /// chars. Absent = DEFAULT_CONTEXT_BUDGET_CHARS; parser is manual
  /// (absent/invalid never dirties, no forced migration), value is
  /// clamped by validate_context_budget_chars at parse, upsert and
  /// sync merge. Small-context providers can lower it; the
  /// context-length provider error tells the user to do exactly
  /// that. Changing the model flags it for re-check (upsert notice)
  /// because the right budget is a property of the model.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub context_budget_chars: Option<usize>,
  /// Stack v0.5.44 (A3/B9): snapshot-only key presence + last-4
  /// hint. NEVER persisted (skip_serializing) and never parsed
  /// into the store record — snapshot_from_locked fills these on
  /// the cloned record while clearing api_key, so the full key no
  /// longer rides every frontend snapshot/render.
  #[serde(default, skip_serializing)]
  pub has_api_key: bool,
  #[serde(default, skip_serializing)]
  pub api_key_hint: String,
}

/// Stack v0.5.44 (A2/B8): one avatar validator used by the command,
/// the load parser AND the sync merge — an unvalidated avatar from
/// a bundle/store could bloat every snapshot forever. Pure.
pub fn validate_external_avatar(raw: Option<&str>) -> Option<String> {
  let value = raw?.trim();
  if value.is_empty() || value.len() > 128 * 1024 {
    return None;
  }
  let body = ["data:image/jpeg;base64,", "data:image/png;base64,", "data:image/webp;base64,"]
    .iter()
    .find_map(|prefix| value.strip_prefix(prefix))?;
  if body.is_empty()
    || !body
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
  {
    return None;
  }
  Some(value.to_string())
}

/// Stack v0.5.45 (B3): default group-turn context budget for an
/// external (API/CLI) member, in chars. 48000 matches the proven
/// direct-history total cap (DIRECT_HISTORY_TOTAL_CAP, about 12k
/// tokens): a typical group turn (identity + roster + shared 3000
/// + memory 2000 + skills 4000 + prev 4500 + question + history)
/// stays well under it untouched, while the old unbounded sum
/// (prev without limit + 60k file inline + 24k staged) is now
/// bounded. Providers with a smaller context window set a lower
/// per-member value; the floor keeps question + stage instruction
/// usable, the ceiling stops a typo from re-creating the unbounded
/// prompt.
pub const DEFAULT_CONTEXT_BUDGET_CHARS: usize = 48_000;
pub const MIN_CONTEXT_BUDGET_CHARS: usize = 4_000;
pub const MAX_CONTEXT_BUDGET_CHARS: usize = 200_000;

/// Stack v0.5.45 (B3): one budget validator for the load parser,
/// upsert and the sync merge. None / 0 = absent (default applies);
/// any other value is clamped into the supported range. Pure.
pub fn validate_context_budget_chars(raw: Option<u64>) -> Option<usize> {
  match raw {
    None | Some(0) => None,
    Some(v) => Some((v as usize).clamp(MIN_CONTEXT_BUDGET_CHARS, MAX_CONTEXT_BUDGET_CHARS)),
  }
}

impl ExternalAgentRecord {
  /// Stack v0.5.45 (B3): the budget that actually applies to this
  /// member's group turns (stored value re-clamped, absent =
  /// default). Pure.
  pub fn effective_context_budget_chars(&self) -> usize {
    validate_context_budget_chars(self.context_budget_chars.map(|v| v as u64))
      .unwrap_or(DEFAULT_CONTEXT_BUDGET_CHARS)
  }

  pub fn account_key(&self) -> AccountKey {
    AccountKey {
      provider_id: match self.kind {
        ExternalAgentKind::OpenaiApi => ProviderId::api(),
        ExternalAgentKind::LocalCli => ProviderId::cli(),
      },
      uuid: self.id.clone(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMediaAttachment {
  pub kind: String,
  pub url: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub mime_type: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
  /// Stack v0.5.27 (V1): the media file's name inside the persistent
  /// media dir (`<app_data>/media` since 0.5.31 M4) (file name only,
  /// never a path). When set, the frontend renders the media from the
  /// cache file.
  /// NOTE (v0.5.31): `url` is "" for downloaded image/video once the
  /// bytes are cached (see migrate_attachment_to_cache) — it is NOT
  /// the remote origin. Where the bytes came from lives in
  /// `origin_url`. When cache_file is None and `url` is a data: URL,
  /// the attachment was never cached (small legacy image fallback) or
  /// caching failed (url cleared to "" so it is never decoded again).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_file: Option<String>,
  /// Stack v0.5.31: where the cached bytes were downloaded from — an
  /// http(s) URL, or a daemon ref / path (`sandbox://…`, `/fs/raw/…`)
  /// that only a live Noise connection can fetch. Used to rebuild a
  /// cache file the OS or the user wiped (repair_media_attachment).
  /// Never rendered directly. None for media that arrived as a data:
  /// URL with no known origin (old attachments, inline content).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin_url: Option<String>,
}

/// Stack v0.5.27 (V1): media is stored as FILES in the app cache,
/// never as base64 data: URLs in the store — a 50 MB video as a data:
/// URL is a ~67 MB string that the snapshot clones on every render
/// and the webview re-decodes on every group open (proven phone
/// lag / force close, 0.5.26). Cache file names are
/// `<sha256-hex-16>-<sanitized-name>` so the same bytes under any
/// URL spelling write once and re-downloads reuse the file.
pub const MEDIA_CACHE_MAX_BYTES: usize = 50 * 1024 * 1024;

/// Stack v0.5.45 (B10): preview head cap for text files. The tap
/// preview reads at most this many bytes from disk and shows the
/// decoded head with a truncated flag; the whole file (up to the
/// 50 MB media cap) never enters memory or the webview for text.
pub const MEDIA_PREVIEW_TEXT_HEAD_BYTES: usize = 256 * 1024;
/// Stack v0.5.45 (B10): PDF byte cap for the in-app renderer. A PDF
/// at or under this size may ride to the webview as base64 (about
/// 27 MB of text at the cap); above it the preview shows file info
/// only and Open-with stays available. The frontend may ask for
/// less, never more.
pub const MEDIA_PREVIEW_PDF_MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Stack v0.5.45 (B10): sniff a media file head for the tap
/// preview. The renderer is chosen from the CONTENT, never the
/// extension alone (a zip renamed .txt must not render as text).
/// Returns (kind, mime_type, encoding, is_text): kind is one of
/// empty, text, pdf, image, binary; encoding is utf-8,
/// utf-8-lossy, utf-16le, utf-16be or empty for non-text. Pure so
/// the harness can test every shape.
pub fn sniff_media_preview(head: &[u8], total_size: u64) -> (&'static str, &'static str, &'static str, bool) {
  if total_size == 0 || head.is_empty() {
    return ("empty", "application/octet-stream", "", false);
  }
  if head.starts_with(b"%PDF-") {
    return ("pdf", "application/pdf", "", false);
  }
  if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
    return ("image", "image/png", "", false);
  }
  if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
    return ("image", "image/jpeg", "", false);
  }
  if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
    return ("image", "image/gif", "", false);
  }
  if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
    return ("image", "image/webp", "", false);
  }
  if head.starts_with(b"PK\x03\x04") || head.starts_with(&[0x1F, 0x8B]) {
    return ("binary", "application/octet-stream", "", false);
  }
  if head.starts_with(&[0xFF, 0xFE]) {
    return ("text", "text/plain", "utf-16le", true);
  }
  if head.starts_with(&[0xFE, 0xFF]) {
    return ("text", "text/plain", "utf-16be", true);
  }
  let body: &[u8] = if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
    &head[3..]
  } else {
    head
  };
  // A NUL byte in the head means binary (UTF-16 without a BOM is
  // treated as binary on purpose: guessing its endianness from a
  // head sample mis-renders real binaries too often).
  if body.contains(&0) {
    return ("binary", "application/octet-stream", "", false);
  }
  // Control bytes other than tab/newline/carriage-return/form-feed:
  // a few can appear in odd text, a stream of them is binary.
  let controls = body
    .iter()
    .filter(|b| **b < 0x09 || (**b > 0x0D && **b < 0x20) || **b == 0x7F)
    .count();
  if controls * 20 > body.len() {
    return ("binary", "application/octet-stream", "", false);
  }
  if std::str::from_utf8(body).is_ok() {
    ("text", "text/plain", "utf-8", true)
  } else {
    // Non-UTF8 text (legacy encoding) still previews, lossily,
    // instead of being refused; the encoding field says so.
    ("text", "text/plain", "utf-8-lossy", true)
  }
}

/// Stack v0.5.45 (B10): decode a preview head with the sniffed
/// encoding. UTF-16 pairs are decoded unit by unit (a dangling
/// half unit at the head cut is dropped); everything else is
/// lossy UTF-8 with the BOM stripped. Pure.
pub fn decode_media_preview_text(head: &[u8], encoding: &str) -> String {
  match encoding {
    "utf-16le" | "utf-16be" => {
      let body: &[u8] = if head.len() >= 2 { &head[2..] } else { &[] };
      let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|pair| {
          if encoding == "utf-16le" {
            u16::from_le_bytes([pair[0], pair[1]])
          } else {
            u16::from_be_bytes([pair[0], pair[1]])
          }
        })
        .collect();
      String::from_utf16_lossy(&units)
    }
    _ => {
      let body: &[u8] = if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &head[3..]
      } else {
        head
      };
      String::from_utf8_lossy(body).into_owned()
    }
  }
}

/// Stack v0.5.31 (M4): total-size cap for the persistent media dir.
/// Media no longer lives in the evictable cache dir, so without a cap
/// it would grow without bound. 500 MB covers months of group media
/// (images ~0.5 MB, videos a few MB each); pruning deletes
/// oldest-first, so recent media survives.
pub const MEDIA_DIR_MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Stack v0.5.31 (M4): the persistent media dir under an app DATA dir
/// (`<app_data>/media`). Media used to live in `<app_cache>/stack-media`
/// — Android clears the cache dir from Settings and evicts it when
/// storage runs low, which orphaned every cached image/video (0.5.30
/// clear-cache test: all media "Image failed to load" after a Settings
/// clear cache). The data dir survives both, so media now lives here.
/// This fn is the single place that appends "media" — callers pass a
/// dir that already IS the media dir and must never join again
/// (same rule as the 0.5.29 D1 double-join fix).
pub fn media_dir(app_data_dir: &Path) -> PathBuf {
  app_data_dir.join("media")
}

/// Stack v0.5.31 (M4): the OLD media location (`<app_cache>/stack-media`)
/// from 0.5.27–0.5.30, for the one-time startup migration only
/// (migrate_media_to_persistent_dir). Nothing new is ever written here.
pub fn legacy_media_cache_dir(app_cache_dir: &Path) -> PathBuf {
  app_cache_dir.join("stack-media")
}

/// Stack v0.5.29 (D1): recover files stranded by the 0.5.27/0.5.28
/// double-join — they were written to `<media_dir>/stack-media/`
/// instead of `<media_dir>/` itself. Move each stranded file up one
/// level when the target does not exist yet, then remove the nested
/// dir when it is empty. Best-effort: a file that cannot be moved is
/// left in place (its cache_file name stays valid — the next
/// migration re-creates it on demand). Each moved file is logged so
/// the Diagnosis log shows the repair.
pub fn recover_nested_media_cache(media_dir: &Path) {
  // Stack v0.5.29 (D1 hardening): the stranded dir is exactly
  // "<media_dir>/stack-media" — the old join site's output one level
  // too deep (see the 0.5.28 double-join root cause).
  let nested = media_dir.join("stack-media");
  let Ok(entries) = std::fs::read_dir(&nested) else {
    return;
  };
  for entry in entries.flatten() {
    let src = entry.path();
    if !src.is_file() {
      continue;
    }
    let dst = media_dir.join(entry.file_name());
    if dst.exists() {
      continue;
    }
    if std::fs::rename(&src, &dst).is_ok() {
      crate::diag_log::diag_log(&format!(
        "[muse-media] recovered stranded cache file {} -> {}",
        src.display(),
        dst.display()
      ));
    }
  }
  let _ = std::fs::remove_dir(&nested);
}

/// Stack v0.5.31 (M4): one-time move of media files from the old cache
/// location (`<app_cache>/stack-media`, 0.5.27–0.5.30) to the new
/// persistent dir (`<app_data>/media`). Runs at startup in
/// SessionManager::new, before the load-time migration. Nested
/// double-join strays inside the old dir are recovered first, then
/// every file is moved (rename). A file whose name already exists in
/// the new dir is NOT copied twice — the cache file name carries the
/// content hash (media_cache_file_name), so the same name IS the same
/// bytes; the old copy is removed and counted as deduped. Returns
/// (moved, deduped, left): `left` counts files that could not be
/// moved — they stay in the old dir, are never deleted, and keep
/// working through the repair path's origin_url fallback. The old dir
/// itself is removed only when it ends up empty.
pub fn migrate_media_to_persistent_dir(old_dir: &Path, new_dir: &Path) -> (usize, usize, usize) {
  recover_nested_media_cache(old_dir);
  let Ok(entries) = std::fs::read_dir(old_dir) else {
    return (0, 0, 0);
  };
  let _ = std::fs::create_dir_all(new_dir);
  let mut moved = 0usize;
  let mut deduped = 0usize;
  let mut left = 0usize;
  for entry in entries.flatten() {
    let src = entry.path();
    if !src.is_file() {
      continue;
    }
    let dst = new_dir.join(entry.file_name());
    if dst.exists() {
      if std::fs::remove_file(&src).is_ok() {
        deduped += 1;
      } else {
        left += 1;
      }
      continue;
    }
    match std::fs::rename(&src, &dst) {
      Ok(()) => moved += 1,
      Err(_) => left += 1,
    }
  }
  let _ = std::fs::remove_dir(old_dir);
  (moved, deduped, left)
}

/// Stack v0.5.31 (M4): total-size cap for the persistent media dir.
/// Deletes oldest-first (by mtime) until the dir fits under
/// `max_bytes`. Runs at startup and after each new file is cached.
/// Best-effort: never fails the write; a dir that cannot be read is
/// left alone. Returns the number of files removed.
pub fn prune_media_dir(media_dir: &Path, max_bytes: u64) -> usize {
  let Ok(entries) = std::fs::read_dir(media_dir) else {
    return 0;
  };
  let mut files: Vec<(u64, std::time::SystemTime, PathBuf)> = entries
    .flatten()
    .filter_map(|e| {
      let p = e.path();
      let m = std::fs::metadata(&p).ok()?;
      if !m.is_file() {
        return None;
      }
      Some((
        m.len(),
        m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        p,
      ))
    })
    .collect();
  let total: u64 = files.iter().map(|(s, _, _)| *s).sum();
  if total <= max_bytes {
    return 0;
  }
  files.sort_by_key(|(_, m, _)| *m);
  let mut removed = 0usize;
  let mut remaining = total;
  for (size, _, path) in files {
    if remaining <= max_bytes {
      break;
    }
    if std::fs::remove_file(&path).is_ok() {
      remaining = remaining.saturating_sub(size);
      removed += 1;
    }
  }
  if removed > 0 {
    crate::diag_log::diag_log(&format!(
      "[muse-media] M4 prune: removed {removed} oldest files, dir now ~{remaining} bytes (cap {max_bytes})"
    ));
  }
  removed
}

/// Stack v0.5.27 (V1): derive the app cache dir from the app data
/// dir (SessionManager::new only knows the data dir). On Android the
/// data dir is `.../files` and the cache dir is its sibling `.../cache`
/// — exactly what Tauri's `app_cache_dir()` returns. Anywhere else
/// the cache lives under the data dir.
/// Stack v0.5.31 (M4): only used to locate the LEGACY media dir
/// (`<app_cache>/stack-media`) for the one-time migration — no new
/// media is ever written under the cache dir.
pub fn derive_app_cache_dir(app_data_dir: &Path) -> PathBuf {
  if app_data_dir.file_name().map(|n| n == "files").unwrap_or(false) {
    if let Some(parent) = app_data_dir.parent() {
      return parent.join("cache");
    }
  }
  app_data_dir.join("cache")
}

/// Stack v0.5.27 (V1): a file name safe to use inside the cache dir
/// (no separators, no control chars, bounded length).
pub fn sanitize_media_cache_name(name: &str) -> String {
  let cleaned: String = name
    .chars()
    .map(|c| {
      if c.is_control() || c == '/' || c == '\\' || c == ':' {
        '_'
      } else {
        c
      }
    })
    .collect();
  let cleaned = cleaned.trim().trim_matches('.');
  let cleaned = if cleaned.is_empty() { "file" } else { cleaned };
  let mut out: String = cleaned.chars().take(80).collect();
  while out.ends_with('.') {
    out.pop();
  }
  if out.is_empty() {
    out.push_str("file");
  }
  out
}

/// Stack v0.5.27 (V1): the stable cache file name for media bytes —
/// first 16 hex chars of the SHA-256 plus the sanitized name, so the
/// same content under a different name or URL spelling still maps to
/// one file per name, and different content under the same name maps
/// to different files.
pub fn media_cache_file_name(bytes: &[u8], name: &str) -> String {
  use sha2::{Digest, Sha256};
  let mut hasher = Sha256::new();
  hasher.update(bytes);
  let hex = format!("{:x}", hasher.finalize());
  format!("{}-{}", &hex[..16], sanitize_media_cache_name(name))
}

/// Stack v0.5.27 (V1): write media bytes into the cache dir (created
/// on demand). A file with the same name already on disk is reused
/// and never rewritten — the name carries the content hash, so an
/// existing file IS the same bytes. Returns the file name, or None
/// when the bytes are over the cap or the write fails.
///
/// Stack v0.5.29 (D1): `media_dir` is ALREADY the media dir
/// (`<app_data>/media` since 0.5.31 M4) — every caller passes a dir
/// that already ends in "media" (SessionManager::media_cache_dir()
/// or the load-time equivalent), so this fn uses it DIRECTLY and must
/// never join "media" again. v0.5.27/0.5.28 called
/// `media_cache_dir(cache_dir)` here and wrote to
/// `<cache>/stack-media/stack-media/`, while every reader (webview
/// asset URL, Kotlin, get_media_cache_dir) looked in
/// `<cache>/stack-media/` — the 0.5.28 total media failure (writes
/// succeeded, no "cache write failed", every read failed).
/// Stack v0.5.29 (D1 logging): the write goes through File::create +
/// write_all + sync_all, then reads back and compares length + sha256
/// with the input; a failed verification removes the file and logs
/// the reason. The branch (wrote vs skipped-exists), the exact path,
/// its canonicalized form and the media_dir argument are all logged,
/// plus dev/ino, the matching /proc/self/mountinfo line and the
/// SELinux context (unix only). A detached thread re-stats the file
/// at +5s and logs whether it is still there — that is what separates
/// "wrote to the wrong dir" from "deleted afterwards". The logging
/// stays in the build by design.
pub fn cache_media_bytes(media_dir: &Path, bytes: &[u8], name: &str) -> Option<String> {
  if bytes.len() > MEDIA_CACHE_MAX_BYTES {
    return None;
  }
  if std::fs::create_dir_all(media_dir).is_err() {
    return None;
  }
  let file_name = media_cache_file_name(bytes, name);
  let path = media_dir.join(&file_name);
  let wrote = if !path.is_file() {
    let verified = (|| -> Result<(), String> {
      use sha2::{Digest, Sha256};
      use std::io::Write;
      let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
      file.write_all(bytes).map_err(|e| e.to_string())?;
      file.sync_all().map_err(|e| e.to_string())?;
      drop(file);
      let back = std::fs::read(&path).map_err(|e| crate::ui_strings::tr_fmt("read-back failed: {}", &[&e.to_string()]))?;
      if back.len() != bytes.len() {
        return Err(crate::ui_strings::tr_fmt(
          "read-back len {} != input len {}",
          &[&back.len().to_string(), &bytes.len().to_string()],
        ));
      }
      let mut input_hasher = Sha256::new();
      input_hasher.update(bytes);
      let input_sha = format!("{:x}", input_hasher.finalize());
      let mut back_hasher = Sha256::new();
      back_hasher.update(&back);
      let back_sha = format!("{:x}", back_hasher.finalize());
      if back_sha != input_sha {
        return Err(crate::ui_strings::tr_fmt(
          "read-back sha256 {} != input sha256 {}",
          &[&back_sha, &input_sha],
        ));
      }
      Ok(())
    })();
    match verified {
      Ok(()) => true,
      Err(reason) => {
        let _ = std::fs::remove_file(&path);
        crate::diag_log::diag_log(&format!(
          "[muse-media] D1 cache write failed, file removed (path={} reason={reason})",
          path.display()
        ));
        return None;
      }
    }
  } else {
    false
  };
  let canonical = std::fs::canonicalize(&path)
    .map(|p| p.display().to_string())
    .unwrap_or_else(|_| "?".to_string());
  crate::diag_log::diag_log(&format!(
    "[muse-media] D1 cache write: branch={} media_dir={} path={} canonical={} len={} file={}",
    if wrote { "wrote" } else { "skipped-exists" },
    media_dir.display(),
    path.display(),
    canonical,
    bytes.len(),
    file_name
  ));
  #[cfg(unix)]
  {
    use std::os::unix::fs::MetadataExt;
    if let Ok(meta) = std::fs::metadata(&path) {
      crate::diag_log::diag_log(&format!(
        "[muse-media] D1 file stat: path={} dev={} ino={} len={}",
        path.display(),
        meta.dev(),
        meta.ino(),
        meta.len()
      ));
    }
    if let Ok(mountinfo) = std::fs::read_to_string("/proc/self/mountinfo") {
      let dir_str = media_dir.to_string_lossy();
      let mut best_line = "";
      let mut best_len = 0usize;
      for line in mountinfo.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields.len() > 4 {
          let mount_point = fields[4].replace("\\040", " ");
          if dir_str.starts_with(mount_point.as_str()) && mount_point.len() > best_len {
            best_len = mount_point.len();
            best_line = line;
          }
        }
      }
      if !best_line.is_empty() {
        crate::diag_log::diag_log(&format!("[muse-media] D1 mountinfo: {best_line}"));
      }
    }
    if let Ok(ctx) = std::fs::read_to_string("/proc/self/attr/current") {
      crate::diag_log::diag_log(&format!("[muse-media] D1 selinux: {}", ctx.trim()));
    }
  }
  {
    let restat_path = path.clone();
    std::thread::spawn(move || {
      std::thread::sleep(std::time::Duration::from_secs(5));
      match std::fs::metadata(&restat_path) {
        Ok(meta) => crate::diag_log::diag_log(&format!(
          "[muse-media] D1 re-stat +5s: path={} still there len={}",
          restat_path.display(),
          meta.len()
        )),
        Err(err) => crate::diag_log::diag_log(&format!(
          "[muse-media] D1 re-stat +5s: path={} MISSING err={err}",
          restat_path.display()
        )),
      }
    });
  }
  // Stack v0.5.31 (M4): the persistent dir grows without bound unless
  // capped — prune oldest-first after each NEW file lands (not on
  // reuse, so a cache hit never deletes anything). Best-effort.
  if wrote {
    prune_media_dir(media_dir, MEDIA_DIR_MAX_BYTES);
  }
  Some(file_name)
}

/// Stack v0.5.27 (V1): parse a `data:[mime][;base64],...` URL.
/// Only base64 payloads are accepted (the only form the extractors
/// produce); anything else — including a truncated or non-base64
/// payload — returns None. The decoded bytes are capped at
/// MEDIA_CACHE_MAX_BYTES.
pub fn parse_data_url(url: &str) -> Option<(String, Vec<u8>)> {
  let rest = url.strip_prefix("data:")?;
  let (meta, payload) = rest.split_once(',')?;
  if !meta.ends_with(";base64") {
    return None;
  }
  let mime = meta.trim_end_matches(";base64").trim().to_string();
  if mime.is_empty() || !mime.contains('/') {
    return None;
  }
  use base64::Engine;
  let bytes = base64::engine::general_purpose::STANDARD
    .decode(payload)
    .ok()?;
  if bytes.len() > MEDIA_CACHE_MAX_BYTES {
    return None;
  }
  Some((mime, bytes))
}

/// Stack v0.5.27 (V1): move ONE attachment's data: URL into the
/// media cache. Returns true when the attachment changed. Already
/// cached items (file still on disk) and non-data: URLs are
/// untouched. On success the cache file is set and `url` is cleared
/// (there is no remote origin to keep). On failure (bad base64, over
/// the cap, write error) the `url` is ALSO cleared and `cache_file`
/// stays None — the item is marked failed so no later pass ever tries
/// to decode it again, and the frontend renders the failed
/// placeholder instead.
///
/// Stack v0.5.29 (D1): a set `cache_file` is NOT proof the file is
/// still on disk (Android may evict cache; the 0.5.28 double-join
/// wrote files where no reader looked). When the file is gone, the
/// stale ref is cleared and the attachment re-migrates from its
/// data: URL; when there is no data: URL left to rebuild from, the
/// cleared ref is still the honest state (no dead file for the
/// frontend to chase). Every repair is logged with the path used —
/// and a repair here only re-writes to the same dir, so the log is
/// what proves which dir the writer actually used.
pub fn migrate_attachment_to_cache(media_dir: &Path, att: &mut GroupMediaAttachment) -> bool {
  if let Some(file) = att.cache_file.clone() {
    let path = media_dir.join(&file);
    if path.is_file() {
      return false;
    }
    // Stack v0.5.31: only drop the name when the bytes can be rebuilt
    // right here (a data: URL is still on the attachment). Otherwise
    // KEEP cache_file (and origin_url): the name is what the
    // frontend placeholder and repair_media_attachment key off, and
    // nulling it at load time (the old behaviour) made every media
    // the OS/user cache-wipe touched permanently unrecoverable.
    if !att.url.starts_with("data:") {
      crate::diag_log::diag_log(&format!(
        "[muse-media] cache file missing on disk, kept for repair (kind={} name={} path={} origin={})",
        att.kind,
        att.name.as_deref().unwrap_or("?"),
        path.display(),
        att.origin_url.is_some()
      ));
      return false;
    }
    crate::diag_log::diag_log(&format!(
      "[muse-media] stale cache_file repaired, file missing on disk, clearing and re-migrating (kind={} name={} path={})",
      att.kind,
      att.name.as_deref().unwrap_or("?"),
      path.display()
    ));
    att.cache_file = None;
  }
  if !att.url.starts_with("data:") {
    return false;
  }
  let url = std::mem::take(&mut att.url);
  let name = att.name.clone().unwrap_or_else(|| "file".to_string());
  match parse_data_url(&url) {
    Some((_mime, bytes)) => match cache_media_bytes(media_dir, &bytes, &name) {
      Some(file_name) => {
        att.cache_file = Some(file_name);
        true
      }
      None => {
        crate::diag_log::diag_log(&format!(
          "[muse-media] cache write failed, attachment marked failed (kind={} name={name})",
          att.kind
        ));
        true
      }
    },
    None => {
      crate::diag_log::diag_log(&format!(
        "[muse-media] data URL undecodable or over cap, attachment marked failed (kind={} name={name})",
        att.kind
      ));
      true
    }
  }
}

/// Stack v0.5.27 (V1): migrate every group attachment that still
/// carries a data: URL into the media cache (load-time migration —
/// without it a group holding a legacy video data: URL still ships
/// the ~67 MB string in every snapshot and still crashes the phone
/// on open). Best-effort per item: one failure never aborts the
/// migration or the load. Returns (migrated, failed).
///
/// Stack v0.5.29 (D1): every attachment runs through
/// migrate_attachment_to_cache (no cache_file skip here), so a stale
/// cache_file whose file is gone gets repaired at load too — a stale
/// ref WITH a data: URL is cleared and re-migrated from it.
/// Stack v0.5.31 (M3): a stale ref with NO data: URL is KEPT (not
/// cleared) — the name is what the frontend placeholder and
/// repair_media_attachment key off.
pub fn migrate_store_media_to_cache(
  store: &mut AccountsStoreFile,
  media_dir: &Path,
) -> (usize, usize) {
  let mut migrated = 0usize;
  let mut failed = 0usize;
  for g in store.group_chats.iter_mut() {
    for m in g.messages.iter_mut() {
      for att in m.media.iter_mut() {
        let had_cache = att.cache_file.is_some();
        if migrate_attachment_to_cache(media_dir, att) {
          if att.cache_file.is_some() {
            migrated += 1;
          } else {
            failed += 1;
          }
        } else if had_cache && att.cache_file.is_none() {
          failed += 1;
        }
      }
    }
  }
  (migrated, failed)
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectApprovalOption {
  pub label: String,
  pub decision: String,
  #[serde(default)]
  pub destructive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectApprovalRequest {
  pub provider: String,
  pub approval_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub conversation_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dispatch_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub display_hint: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub message_revision: Option<i64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub allow_always_scope: Option<String>,
  /// Stack v0.5.26 (A8): raw approval-item fields, kept so the
  /// danger check can scan the WHOLE item instead of only
  /// summary + display_hint. Populated by the Muse approval builder
  /// (`build_muse_approval_request`); None for providers/items that
  /// do not carry them. All optional + skipped when None, so old
  /// stored approvals still parse.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub connector_slug: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub command: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub destination: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub approval_type: Option<String>,
  /// Stack v0.5.90: Muse permission type (`policySubject`, e.g.
  /// `connector.gmail.users.messages.send`), kept so the
  /// social-post/email-send auto-approve exception can recognize
  /// the card from structured data, not only its text.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub policy_subject: Option<String>,
  pub summary: String,
  #[serde(default)]
  pub options: Vec<DirectApprovalOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChatMessage {
  pub id: String,
  pub role: String,
  #[serde(default)]
  pub sender: Option<AccountKey>,
  #[serde(default)]
  pub sender_name: String,
  #[serde(default)]
  pub content: String,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub status: GroupReplyStatus,
  #[serde(default)]
  pub targets: Vec<AccountKey>,
  #[serde(default)]
  pub error: Option<String>,
  #[serde(default)]
  pub stage_label: Option<String>,
  #[serde(default)]
  pub hop_depth: u8,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub auto_routed_channel: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub media: Vec<GroupMediaAttachment>,
  // Stack v0.5.11 (item 11): files staged for this user message, uploaded
  // to each member that receives the turn. Empty for ordinary messages.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub attachments: Vec<StagedAttachment>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub pending_approval: Option<DirectApprovalRequest>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub remote_id: Option<String>,
  // Stack v0.5.6 (item 6): swipe-to-reply quote, stored on the user's
  // message so the quote renders and the target member's prompt can name
  // the message being replied to. Empty when the message is not a reply.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_to_msg_id: Option<String>,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub reply_to_sender_name: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub reply_to_snippet: String,
  /// Stack v0.5.91: ephemeral activity label while the member works
  /// (server activity title/site, e.g. a browser task). Cleared on
  /// terminal status; never part of the reply content.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub activity_label: Option<String>,
  /// Stack v0.5.92: persistent terminal browser result for this
  /// bubble, "completed:{site}" / "failed:{site}" (site may be
  /// empty). Only set when a browser presentation in the turn
  /// proved terminal; rendered as a small line on the final bubble.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub activity_result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChatRecord {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub members: Vec<AccountKey>,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
  #[serde(default)]
  pub shared_context: String,
  /// Stack v0.5.50 (A4): group rules — short, mandatory instructions that
  /// ride INLINE in every turn prompt (capped at 600 chars), separate from
  /// shared_context (background). Kept out of the wrapped context file so a
  /// model can never miss them.
  #[serde(default)]
  pub rules: String,
  /// Stack v0.5.50 (A4): one-shot migration marker. Old stores have no
  /// `rules`; the first load copies shared_context into it once and sets
  /// this flag, so a later manual clear is never re-filled on restart.
  #[serde(default)]
  pub rules_migrated: bool,
  #[serde(default)]
  pub memory: String,
  #[serde(default = "default_true")]
  pub auto_memory: bool,
  #[serde(default)]
  pub shared_skills: Vec<GroupSharedSkill>,
  #[serde(default)]
  pub member_roles: Vec<GroupMemberRole>,
  #[serde(default)]
  pub workflow_mode: GroupWorkflowMode,
  #[serde(default = "default_relay_hops")]
  pub max_relay_hops: u8,
  /// Stack v0.5.54 (Ngobrol Tahap 1): total successful replies per
  /// Ngobrol round (closing turn excluded). UI choices 6/10/20/30,
  /// clamp 1-30, no AUTO sentinel. Old stores default to 10.
  #[serde(default = "default_chat_replies")]
  pub max_chat_replies: u8,
  /// Muted groups stay silent: no sound/banner/vibration on new replies.
  /// Unread counts are unaffected. Default false (old groups stay unmuted).
  #[serde(default)]
  pub muted: bool,
  /// Stack v0.5.8 (item E): per-member mute. Replies from a muted member
  /// stay silent (no sound/banner/vibration), like a muted group, but the
  /// member still answers in rounds. Default empty (old groups unaffected).
  #[serde(default)]
  pub muted_members: Vec<AccountKey>,
  /// Stack v0.5.7 (item 8): optional group photo, stored locally as a
  /// data URL (square JPEG, <=1MB). None = default member-avatar grid.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub avatar: Option<String>,
  /// Stack v0.5.9 (F-1): group leader — one account that splits every user
  /// message into subtasks first (automatic "Bagi tugas"). None = no leader
  /// (current behavior).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub leader: Option<AccountKey>,
  /// Stack v0.5.9 (F-2): rotating summarizers — accounts that take turns
  /// summarizing each round into one final answer. List order = rotation
  /// order; empty = feature off.
  #[serde(default)]
  pub summarizers: Vec<AccountKey>,
  /// Stack v0.5.9 (F-2): position of the NEXT summarizer in `summarizers`.
  #[serde(default)]
  pub summarizer_index: usize,
  /// Stack v0.5.10 (R-1): when true, short messages in Review mode get
  /// answers from ALL members (the <=160-char short-circuit is off for this
  /// group). Default false (old groups keep the short-circuit).
  #[serde(default)]
  pub review_short_all: bool,
  /// Stack v0.5.12 (P1-6): when true (default for new and old groups),
  /// Muse + Dot members answer from their per-group side chat; when
  /// false they answer from the main chat. Xiaodou stays side-chat (no
  /// main conversation id); Hark/Cue always main chat.
  #[serde(default = "default_true")]
  pub use_side_chat: bool,
  #[serde(default)]
  pub thread_bindings: Vec<GroupThreadBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectChatTopic {
  pub id: String,
  pub title: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_remote_event_id: Option<String>,
  #[serde(default)]
  pub updated_at_ms: u64,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTemplate {
  pub id: String,
  pub shortcut: String,
  pub title: String,
  pub content: String,
}

/// Stack v0.5.60 (language audit tahap 2): re-translate untouched
/// built-in prompt templates into the active app language. A template
/// counts as untouched only when its id is `builtin-*` AND its
/// title+content exactly match a known built-in version (current EN,
/// current ID, the pre-v0.5.60 ID wording, or the old zh/EN defaults)
/// for the same shortcut. Anything the user edited is left alone.
/// Called on store load and on every language change.
pub(crate) fn migrate_builtin_prompt_templates(
  templates: Vec<PromptTemplate>,
  lang: &str,
) -> Vec<PromptTemplate> {
  let defaults = default_prompt_templates_for(lang);
  // Known built-in (shortcut, title, content) versions from older
  // builds. Current EN/ID defaults are added from the tables below.
  let old_versions: &[(&str, &str, &str)] = &[
    ("sum", "总结核心要点", "请用条理清晰的分点方式总结以上内容的核心结论、关键数据与待办事项：\n"),
    ("tr", "中英专业翻译", "请将以下内容自然准确地翻译为简体中文（如原文已是中文则译为地道英文），保留专业术语：\n"),
    ("code", "代码审查与优化", "请审查以下代码或报错信息，指出潜在 bug、性能隐患并给出直接可运行的修改方案：\n"),
    ("polish", "润色与精简表达", "请在不改变原意的前提下润色以下文案，使表达更简洁、专业且重点突出：\n"),
    ("tr", "Translate EN / ZH", "Translate the following into natural, accurate English (if the original is already English, translate it into idiomatic Chinese instead), keeping technical terms:\n"),
    // Pre-v0.5.60 Indonesian wording (before the casual-style pass).
    ("sum", "Ringkas poin penting", "Ringkas konten di atas dalam poin-poin yang jelas: kesimpulan utama, data penting, dan hal yang perlu ditindaklanjuti:\n"),
    ("tr", "Terjemahkan ke Indonesia", "Terjemahkan konten berikut ke bahasa Indonesia yang natural dan akurat (jika aslinya sudah bahasa Indonesia, terjemahkan ke bahasa Inggris yang idiomatis), pertahankan istilah teknis:\n"),
    ("code", "Periksa & optimalkan kode", "Periksa kode atau pesan error berikut, tunjukkan potensi bug dan risiko performa, lalu berikan perbaikan yang langsung bisa dipakai:\n"),
    ("polish", "Rapikan & padatkan teks", "Rapikan teks berikut tanpa mengubah maknanya, supaya lebih ringkas, profesional, dan fokus:\n"),
    ("audit", "Audit menyeluruh", "Audit hal berikut secara menyeluruh: temukan masalahnya, buktikan dari sumbernya, urutkan dari yang paling berisiko, dan beri usulan perbaikan. Jangan menebak tanpa bukti:\n"),
    ("bug", "Cari penyebab bug", "Cari penyebab bug berikut dari bukti yang ada (log, kode, atau gejala persisnya). Pisahkan yang terbukti dari yang belum terbukti, lalu beri perbaikan terkecil yang aman:\n"),
    ("plan", "Buat rencana", "Buat rencana langkah demi langkah untuk hal berikut: urutan kerja, risiko tiap langkah, dan keputusan yang perlu diambil sebelum mulai:\n"),
    ("compare", "Bandingkan opsi", "Bandingkan opsi-opsi berikut: kelebihan, kekurangan, risiko, dan rekomendasi akhir beserta alasannya:\n"),
    ("check", "Cek ulang jawaban", "Cek ulang jawaban atau pekerjaan di atas: cari yang salah, yang belum terbukti, dan yang kelewat. Koreksi terang-terangan bila ada yang keliru:\n"),
  ];
  let known_current: Vec<PromptTemplate> = default_prompt_templates_for("en")
    .into_iter()
    .chain(default_prompt_templates_for("id"))
    .chain(default_prompt_templates_for("zh"))
    .collect();
  templates
    .into_iter()
    .map(|t| {
      if !t.id.starts_with("builtin-") {
        return t;
      }
      let untouched = known_current.iter().any(|d| {
        d.shortcut == t.shortcut && d.title == t.title && d.content == t.content
      }) || old_versions.iter().any(|(shortcut, title, content)| {
        *shortcut == t.shortcut && *title == t.title && *content == t.content
      });
      if untouched {
        if let Some(fresh) = defaults.iter().find(|d| d.shortcut == t.shortcut) {
          return fresh.clone();
        }
      }
      t
    })
    .collect()
}

pub fn default_prompt_templates() -> Vec<PromptTemplate> {
  default_prompt_templates_for("en")
}

/// Built-in quick templates in the active app language. The "tr" template
/// targets the app language (Indonesian for "id") — the old default translated
/// to Simplified Chinese, which this user cannot read (Stack v0.5.8).
pub fn default_prompt_templates_for(lang: &str) -> Vec<PromptTemplate> {
  if lang == "zh" {
    // Stack v0.5.63: zh built-in templates restored.
    let mk = |id: &str, shortcut: &str, title: &str, content: &str| PromptTemplate {
      id: id.to_string(),
      shortcut: shortcut.to_string(),
      title: title.to_string(),
      content: content.to_string(),
    };
    return vec![
      mk("builtin-sum", "sum", "总结核心要点", "请用条理清晰的分点方式总结以上内容的核心结论、关键数据与待办事项：\n"),
      mk("builtin-tr", "tr", "翻译为中文", "请将以下内容自然准确地翻译为简体中文（如原文已是中文则译为地道英文），保留专业术语：\n"),
      mk("builtin-code", "code", "代码审查与优化", "请审查以下代码或报错信息，指出潜在 bug、性能隐患并给出直接可运行的修改方案：\n"),
      mk("builtin-polish", "polish", "润色与精简表达", "请在不改变原意的前提下润色以下文案，使表达更简洁、专业且重点突出：\n"),
      mk("builtin-audit", "audit", "全面审计", "请全面审计以下内容：找出问题、用来源证据证明、按风险排序，并给出修复建议。不要无证据猜测：\n"),
      mk("builtin-bug", "bug", "查找 bug 原因", "请根据现有证据（日志、代码或确切症状）查找以下 bug 的原因。区分已证实与未证实，并给出最小的安全修复：\n"),
      mk("builtin-plan", "plan", "制定计划", "请为以下事项制定分步计划：工作顺序、每步风险，以及开始前需要决定的事项：\n"),
      mk("builtin-compare", "compare", "比较选项", "请比较以下选项：优点、缺点、风险，以及附理由的最终建议：\n"),
      mk("builtin-check", "check", "复查回答", "请复查以上回答或工作：找出错误、未证实之处与遗漏。如有错误请直接纠正：\n"),
    ];
  }
  if lang == "id" {
    return vec![
      PromptTemplate {
        id: "builtin-sum".to_string(),
        shortcut: "sum".to_string(),
        title: "Ringkas poin penting".to_string(),
        content: "Ringkas isi di atas pakai poin-poin yang jelas: kesimpulan utama, data penting, dan yang perlu ditindaklanjuti:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-tr".to_string(),
        shortcut: "tr".to_string(),
        title: "Terjemahin ke Indonesia".to_string(),
        content: "Terjemahin isi berikut ke bahasa Indonesia yang natural dan akurat (kalau aslinya sudah bahasa Indonesia, terjemahin ke bahasa Inggris yang idiomatis). Istilah teknisnya pertahankan ya:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-code".to_string(),
        shortcut: "code".to_string(),
        title: "Cek & optimalkan kode".to_string(),
        content: "Cek kode atau pesan error berikut, tunjukin potensi bug dan risiko performanya, lalu kasih perbaikan yang langsung bisa dipakai:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-polish".to_string(),
        shortcut: "polish".to_string(),
        title: "Rapikan & padatkan teks".to_string(),
        content: "Rapikan teks berikut tanpa mengubah maknanya, biar lebih ringkas, profesional, dan fokus:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-audit".to_string(),
        shortcut: "audit".to_string(),
        title: "Audit menyeluruh".to_string(),
        content: "Audit hal berikut secara menyeluruh: cari masalahnya, buktikan dari sumbernya, urutkan dari yang paling berisiko, dan kasih usulan perbaikan. Jangan nebak tanpa bukti:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-bug".to_string(),
        shortcut: "bug".to_string(),
        title: "Cari penyebab bug".to_string(),
        content: "Cari penyebab bug berikut dari bukti yang ada (log, kode, atau gejala persisnya). Pisahkan yang terbukti dari yang belum, lalu kasih perbaikan terkecil yang aman:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-plan".to_string(),
        shortcut: "plan".to_string(),
        title: "Buat rencana".to_string(),
        content: "Buat rencana langkah demi langkah buat hal berikut: urutan kerja, risiko tiap langkah, dan keputusan yang perlu diambil sebelum mulai:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-compare".to_string(),
        shortcut: "compare".to_string(),
        title: "Bandingkan opsi".to_string(),
        content: "Bandingkan opsi-opsi berikut: kelebihan, kekurangan, risiko, dan rekomendasi akhir beserta alasannya:\n".to_string(),
      },
      PromptTemplate {
        id: "builtin-check".to_string(),
        shortcut: "check".to_string(),
        title: "Cek ulang jawaban".to_string(),
        content: "Cek ulang jawaban atau pekerjaan di atas: cari yang salah, yang belum terbukti, dan yang kelewat. Koreksi terang-terangan kalau ada yang keliru:\n".to_string(),
      },
    ];
  }
  vec![
    PromptTemplate {
      id: "builtin-sum".to_string(),
      shortcut: "sum".to_string(),
      title: "Summarize key points".to_string(),
      content: "Summarize the content above in clear bullet points: key conclusions, key data, and action items:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-tr".to_string(),
      shortcut: "tr".to_string(),
      title: "Translate EN / ID".to_string(),
      content: "Translate the following into natural, accurate English (if the original is already English, translate it into idiomatic Indonesian instead), keeping technical terms:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-code".to_string(),
      shortcut: "code".to_string(),
      title: "Review & optimize code".to_string(),
      content: "Review the following code or error message, point out potential bugs and performance risks, and give a directly usable fix:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-polish".to_string(),
      shortcut: "polish".to_string(),
      title: "Polish & tighten wording".to_string(),
      content: "Polish the following text without changing its meaning, making it more concise, professional, and focused:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-audit".to_string(),
      shortcut: "audit".to_string(),
      title: "Full audit".to_string(),
      content: "Audit the following thoroughly: find the problems, prove each from its source, order them by risk, and propose fixes. Do not guess without evidence:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-bug".to_string(),
      shortcut: "bug".to_string(),
      title: "Find the bug cause".to_string(),
      content: "Find the cause of the following bug from the available evidence (logs, code, or the exact symptoms). Separate what is proven from what is not, then give the smallest safe fix:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-plan".to_string(),
      shortcut: "plan".to_string(),
      title: "Make a plan".to_string(),
      content: "Make a step-by-step plan for the following: work order, the risk of each step, and the decisions needed before starting:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-compare".to_string(),
      shortcut: "compare".to_string(),
      title: "Compare options".to_string(),
      content: "Compare the following options: pros, cons, risks, and a final recommendation with reasons:\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-check".to_string(),
      shortcut: "check".to_string(),
      title: "Recheck the answer".to_string(),
      content: "Recheck the answer or work above: find what is wrong, unproven, or missed. Correct it openly if anything is off:\n".to_string(),
    },
  ]
}

/// Stack v0.5.58: append the new built-in shortcuts to an existing
/// store exactly once (guarded by `prompt_shortcuts_v2_seeded` at the
/// call site). A shortcut the user already has — built-in or their
/// own — is never duplicated or overwritten. Pure for tests.
pub fn seed_new_builtin_prompt_templates(
  mut templates: Vec<PromptTemplate>,
  lang: &str,
) -> Vec<PromptTemplate> {
  for fresh in default_prompt_templates_for(lang) {
    let is_new_v2 = matches!(
      fresh.shortcut.as_str(),
      "audit" | "bug" | "plan" | "compare" | "check"
    );
    if is_new_v2 && !templates.iter().any(|t| t.shortcut == fresh.shortcut) {
      templates.push(fresh);
    }
  }
  templates
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderRecord {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub short_name: String,
  pub entry_url: String,
  #[serde(default)]
  pub allowed_hosts: Vec<String>,
  #[serde(default)]
  pub created_at_ms: u64,
  /// Stack v0.5.73 (kategori akun): agent/social/mail/other, default
  /// agent so every pre-category site keeps its exact old behaviour.
  #[serde(default = "default_agent_category")]
  pub category: String,
}

fn default_agent_category() -> String {
  "agent".to_string()
}

/// Stack v0.5.79: normalize a human-typed site address. Accepts
/// `discord.com`, `Discord.com`, `www.discord.com`,
/// `discord.com/login`, and upgrades `http://` to `https://`.
/// Rejects whitespace inside the input, non-http(s) schemes,
/// userinfo, and hosts without a dot (localhost / IPs excepted).
pub fn normalize_site_url(raw: &str) -> Result<String, String> {
  let clean = raw.trim();
  if clean.is_empty() || clean.len() > 2048 || clean.chars().any(char::is_whitespace) {
    return Err(crate::ui_strings::tr("请输入站点地址（例如 discord.com 或 https://discord.com/login）"));
  }
  let lower = clean.to_ascii_lowercase();
  let candidate = if let Some(rest) = lower.strip_prefix("http://") {
    format!("https://{}", &clean[clean.len() - rest.len()..])
  } else if lower.starts_with("https://") {
    clean.to_string()
  } else if let Some(rest) = clean.strip_prefix("//") {
    format!("https://{rest}")
  } else if clean.contains("://") {
    return Err(crate::ui_strings::tr("请输入站点地址（例如 discord.com 或 https://discord.com/login）"));
  } else {
    format!("https://{clean}")
  };
  let parsed = url::Url::parse(&candidate)
    .map_err(|_| crate::ui_strings::tr("请输入站点地址（例如 discord.com 或 https://discord.com/login）"))?;
  let host = parsed.host_str().map(|h| h.trim().to_ascii_lowercase()).unwrap_or_default();
  if parsed.scheme() != "https"
    || !parsed.username().is_empty()
    || parsed.password().is_some()
    || !valid_site_host(&host)
  {
    return Err(crate::ui_strings::tr("请输入站点地址（例如 discord.com 或 https://discord.com/login）"));
  }
  Ok(parsed.to_string())
}

fn valid_site_host(host: &str) -> bool {
  if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
    return false;
  }
  host == "localhost"
    || host.contains('.')
    || host.parse::<std::net::IpAddr>().is_ok()
}

/// Stack v0.5.79: normalize one extra allowed-host entry. Accepts a
/// bare host or a full URL; scheme/path/port are dropped.
pub fn normalize_allowed_host(raw: &str) -> Option<String> {
  let clean = raw.trim();
  if clean.is_empty() || clean.chars().any(char::is_whitespace) || clean.contains('@') {
    return None;
  }
  let lower = clean.to_ascii_lowercase();
  let without_scheme = if let Some(rest) = lower.strip_prefix("https://") {
    &clean[clean.len() - rest.len()..]
  } else if let Some(rest) = lower.strip_prefix("http://") {
    &clean[clean.len() - rest.len()..]
  } else if clean.contains("://") {
    return None;
  } else {
    clean.trim_start_matches("//")
  };
  let host = without_scheme
    .split(['/', '?', '#'])
    .next()
    .unwrap_or("")
    .trim()
    .trim_start_matches('.')
    .split(':')
    .next()
    .unwrap_or("")
    .to_ascii_lowercase();
  if valid_site_host(&host) { Some(host) } else { None }
}

/// Stack v0.5.73, relaxed v0.5.79: validate a per-account endpoint
/// (private link). The host may differ from the site — an OTP /
/// temp-mail link lives on another host by design, and that is the
/// main case this feature exists for. Still HTTPS only (a missing
/// scheme is filled in), no userinfo, bounded length, host with a
/// dot. Query/fragment are kept verbatim — that is where a
/// temp-mail email+key lives. Errors never echo the URL itself.
pub fn validate_account_endpoint(raw: &str) -> Result<String, String> {
  let clean = raw.trim();
  if clean.is_empty() || clean.len() > 4096 || clean.chars().any(char::is_whitespace) {
    return Err(crate::ui_strings::tr("账号入口地址无效"));
  }
  let lower = clean.to_ascii_lowercase();
  if lower.starts_with("http://") {
    return Err(crate::ui_strings::tr("账号入口地址必须使用 HTTPS"));
  }
  let candidate = if lower.starts_with("https://") {
    clean.to_string()
  } else if let Some(rest) = clean.strip_prefix("//") {
    format!("https://{rest}")
  } else if clean.contains("://") {
    return Err(crate::ui_strings::tr("账号入口地址必须使用 HTTPS"));
  } else {
    format!("https://{clean}")
  };
  let parsed = url::Url::parse(&candidate)
    .map_err(|_| crate::ui_strings::tr("账号入口地址无效"))?;
  if parsed.scheme() != "https"
    || !parsed.username().is_empty()
    || parsed.password().is_some()
  {
    return Err(crate::ui_strings::tr("账号入口地址必须使用 HTTPS"));
  }
  let host = parsed
    .host_str()
    .map(|h| h.trim().to_ascii_lowercase())
    .unwrap_or_default();
  if !valid_site_host(&host) {
    return Err(crate::ui_strings::tr("账号入口地址无效"));
  }
  Ok(parsed.to_string())
}

/// Stack v0.5.73: the only form an endpoint may take outside the
/// store / the account's own WebView navigation — scheme + host,
/// never path, query, or fragment (the key lives there).
pub fn redact_endpoint_url(raw: &str) -> String {
  match url::Url::parse(raw.trim()) {
    Ok(u) => match u.host_str() {
      Some(host) if !host.is_empty() => format!("{}://{}/…", u.scheme(), host),
      _ => "…".to_string(),
    },
    Err(_) => "…".to_string(),
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueDirectChatRecord {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub provider_id: Option<ProviderId>,
  pub account_uuid: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_remote_event_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_topic_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_topic_title: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub archived_topics: Vec<DirectChatTopic>,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsStoreFile {
  pub version: u32,
  pub accounts: Vec<AccountRecord>,
  pub last_committed: Option<AccountKey>,
  pub pending_cleanup: Vec<AccountKey>,
  #[serde(default)]
  pub group_chats: Vec<GroupChatRecord>,
  #[serde(default)]
  pub external_agents: Vec<ExternalAgentRecord>,
  #[serde(default)]
  pub cue_direct_chats: Vec<CueDirectChatRecord>,
  #[serde(default)]
  pub proxy_pools: Vec<ProxyPool>,
  #[serde(default)]
  pub custom_providers: Vec<CustomProviderRecord>,
  #[serde(default = "default_prompt_templates")]
  pub prompt_templates: Vec<PromptTemplate>,
  #[serde(default)]
  pub settings: AppSettings,
}

impl Default for AccountsStoreFile {
  fn default() -> Self {
    Self {
      version: STORE_VERSION,
      accounts: Vec::new(),
      last_committed: None,
      pending_cleanup: Vec::new(),
      group_chats: Vec::new(),
      external_agents: Vec::new(),
      cue_direct_chats: Vec::new(),
      proxy_pools: Vec::new(),
      custom_providers: Vec::new(),
      prompt_templates: default_prompt_templates(),
      settings: AppSettings::default(),
    }
  }
}

pub struct LoadedAccountsStore {
  pub store: AccountsStoreFile,
  pub conflicts: Vec<ConflictItem>,
  pub startup_notice: Option<String>,
  /// Stack v0.5.26 (A3): true when the store file could not be loaded
  /// at all (unreadable / damaged JSON / migration failed) and no
  /// backup could be recovered. While this is set, `save_store_atomic`
  /// refuses every save, so an empty in-memory store can never
  /// overwrite the (possibly repairable) file on disk. Cleared by a
  /// later successful load, or by an explicit user recover/discard
  /// choice (UI for that lands in 0.5.27; see
  /// `clear_store_load_failed`).
  #[allow(dead_code)] // Read by the 0.5.27 recover/discard UI + tests; not yet by shipped code.
  pub load_failed: bool,
}

pub fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0)
}

pub fn normalize_uuid(raw: &str) -> Option<String> {
  Uuid::parse_str(raw.trim()).ok().map(|u| u.hyphenated().to_string())
}

pub fn detect_conflicts(accounts: &[AccountRecord]) -> Vec<ConflictItem> {
  let mut by_uuid: BTreeMap<String, Vec<ProviderId>> = BTreeMap::new();
  for acc in accounts {
    let entry = by_uuid.entry(acc.uuid.clone()).or_default();
    if !entry.contains(&acc.provider_id) {
      entry.push(acc.provider_id.clone());
    }
  }
  let mut count_by_uuid: BTreeMap<String, usize> = BTreeMap::new();
  for acc in accounts {
    *count_by_uuid.entry(acc.uuid.clone()).or_insert(0) += 1;
  }
  let mut conflicts = Vec::new();
  for (uuid, providers) in by_uuid {
    let total = count_by_uuid.get(&uuid).copied().unwrap_or(0);
    if providers.len() > 1 || total > 1 {
      conflicts.push(ConflictItem { uuid, providers });
    }
  }
  conflicts
}

fn parse_key_or_legacy_muse(val: &Value) -> Option<AccountKey> {
  if let Some(raw_uuid) = val.as_str() {
    return normalize_uuid(raw_uuid).map(|uuid| AccountKey {
      provider_id: ProviderId::muse(),
      uuid,
    });
  }
  let obj = val.as_object()?;
  let raw_uuid = obj
    .get("uuid")
    .or_else(|| obj.get("accountUuid"))
    .or_else(|| obj.get("id"))
    .and_then(|v| v.as_str())?;
  let uuid = normalize_uuid(raw_uuid)?;
  let provider_id = match obj.get("providerId").or_else(|| obj.get("provider_id")) {
    Some(v) => ProviderId::parse(v.as_str()?)?,
    None => ProviderId::muse(),
  };
  Some(AccountKey { provider_id, uuid })
}

/// Stack v0.5.26 (A7): the v0.5.19 one-time auto-approve migration
/// (`migrate_auto_approve_once`) is REMOVED. It forced stores written
/// before 0.5.19 from `autoApprove: false` to `true` exactly once —
/// turning the monitoring bot on for users who had explicitly turned
/// it off, or never turned it on. The default is now ON (0.5.37, the
/// user's explicit request — see `default_true`); a stored value is
/// always honoured as-is, so there is nothing left for a migration
/// to do here. The migration stays removed: the ON default applies
/// only when the field is absent, never by rewriting a stored `false`.

/// Stack v0.5.50 (A4): seed the new `rules` field from the old
/// shared_context text, exactly once per group. Returns true when anything
/// changed (so the caller marks the store dirty and persists it).
/// Deliberate: a group whose rules were already set (or cleared after the
/// migration) is never touched again — the user's explicit value wins.
fn migrate_group_rules(group_chats: &mut [GroupChatRecord]) -> bool {
  let mut changed = false;
  for group in group_chats.iter_mut() {
    if group.rules_migrated {
      continue;
    }
    if group.rules.trim().is_empty() && !group.shared_context.trim().is_empty() {
      group.rules = group
        .shared_context
        .trim()
        .chars()
        .take(8000)
        .collect::<String>();
    }
    group.rules_migrated = true;
    changed = true;
  }
  changed
}

fn migrate_from_value(root: Value) -> Result<(AccountsStoreFile, bool), String> {
  let obj = root
    .as_object()
    .ok_or_else(|| crate::ui_strings::tr("accounts.json root is not an object"))?;

  let file_version = obj
    .get("version")
    .and_then(|v| v.as_u64())
    .map(|v| v as u32)
    .unwrap_or(1);

  let mut dirty = file_version < STORE_VERSION;
  let is_legacy = dirty;

  let mut custom_providers = Vec::new();
  let mut valid_custom_ids = HashSet::new();
  if let Some(cp_arr) = obj
    .get("customProviders")
    .or_else(|| obj.get("custom_providers"))
    .and_then(|v| v.as_array())
  {
    for cp_val in cp_arr {
      if custom_providers.len() >= 30 {
        dirty = true;
        break;
      }
      let Some(cp_obj) = cp_val.as_object() else {
        dirty = true;
        continue;
      };
      let raw_id = cp_obj.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
      let Some(pid) = ProviderId::parse(raw_id).filter(|p| p.is_custom()) else {
        dirty = true;
        continue;
      };
      if !valid_custom_ids.insert(pid.as_str().to_string()) {
        dirty = true;
        continue;
      }
      let name = cp_obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(40).collect::<String>())
        .unwrap_or_default();
      let entry_url = cp_obj
        .get("entryUrl")
        .or_else(|| cp_obj.get("entry_url"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
      let Ok(parsed_url) = url::Url::parse(entry_url) else {
        valid_custom_ids.remove(pid.as_str());
        dirty = true;
        continue;
      };
      if parsed_url.scheme() != "https" || parsed_url.host_str().is_none_or(|h| h.trim().is_empty()) {
        valid_custom_ids.remove(pid.as_str());
        dirty = true;
        continue;
      }
      let short_name = cp_obj
        .get("shortName")
        .or_else(|| cp_obj.get("short_name"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(16).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| name.chars().take(12).collect());
      if name.is_empty() {
        valid_custom_ids.remove(pid.as_str());
        dirty = true;
        continue;
      }
      let allowed_hosts = cp_obj
        .get("allowedHosts")
        .or_else(|| cp_obj.get("allowed_hosts"))
        .and_then(|v| v.as_array())
        .map(|arr| {
          arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
        })
        .unwrap_or_default();
      let created_at_ms = cp_obj
        .get("createdAtMs")
        .or_else(|| cp_obj.get("created_at_ms"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(now_ms);
      // Stack v0.5.73: category MUST be read here — this loader is
      // manual field-by-field, so a forgotten field silently resets
      // every site to agent on each restart.
      let category = crate::providers::normalize_provider_category(
        cp_obj
          .get("category")
          .or_else(|| cp_obj.get("kategori"))
          .and_then(|v| v.as_str()),
      );
      custom_providers.push(CustomProviderRecord {
        id: pid.as_str().to_string(),
        name,
        short_name,
        entry_url: parsed_url.to_string(),
        allowed_hosts,
        created_at_ms,
        category,
      });
    }
  }

  let mut accounts = Vec::new();

  if let Some(arr) = obj.get("accounts").and_then(|v| v.as_array()) {
    for item in arr {
      // Stack v0.5.26 (A3): one bad account entry must NOT fail the
      // whole load (the old code returned Err here, wiping every
      // account + group from memory). Quarantine the bad entry:
      // skip it, flag dirty, log loudly, keep the rest.
      let Some(item_obj) = item.as_object() else {
        dirty = true;
        eprintln!("[store] quarantined account entry: not an object; entry skipped");
        continue;
      };
      let Some(raw_uuid) = item_obj
        .get("uuid")
        .or_else(|| item_obj.get("id"))
        .and_then(|v| v.as_str())
      else {
        dirty = true;
        eprintln!("[store] quarantined account entry: missing UUID; entry skipped");
        continue;
      };
      let Some(uuid) = normalize_uuid(raw_uuid) else {
        dirty = true;
        eprintln!("[store] quarantined account entry: invalid UUID {raw_uuid}; entry skipped");
        continue;
      };
      let provider_id = match item_obj.get("providerId").or_else(|| item_obj.get("provider_id")) {
        Some(v) => {
          let Some(s) = v.as_str() else {
            dirty = true;
            eprintln!("[store] quarantined account {uuid}: providerId is not a string; entry skipped");
            continue;
          };
          match ProviderId::parse(s) {
            Some(pid) => pid,
            None if s.trim().to_ascii_lowercase().starts_with("custom-") => {
              dirty = true;
              continue;
            }
            None => {
              dirty = true;
              eprintln!("[store] quarantined account {uuid}: unknown provider {s}; entry skipped");
              continue;
            }
          }
        }
        None if is_legacy => ProviderId::muse(),
        None => {
          dirty = true;
          eprintln!("[store] quarantined account {uuid}: new-format entry without providerId; entry skipped");
          continue;
        }
      };
      if !provider_id.is_builtin() && !valid_custom_ids.contains(provider_id.as_str()) {
        dirty = true;
        continue;
      }
      let alias = item_obj
        .get("alias")
        .or_else(|| item_obj.get("name"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Account {}", &uuid[..8]));
      let created_at_ms = item_obj
        .get("createdAtMs")
        .or_else(|| item_obj.get("created_at_ms"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(now_ms);

      let auto_alias = item_obj
        .get("autoAlias")
        .or_else(|| item_obj.get("auto_alias"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      let proxy_url = item_obj
        .get("proxyUrl")
        .or_else(|| item_obj.get("proxy_url"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
      let timezone = item_obj
        .get("timezone")
        .or_else(|| item_obj.get("timeZone"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
      let avatar_url = item_obj
        .get("avatarUrl")
        .or_else(|| item_obj.get("avatar_url"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
      let auth_state = item_obj
        .get("authState")
        .or_else(|| item_obj.get("auth_state"))
        .and_then(|v| serde_json::from_value::<AuthState>(v.clone()).ok())
        .unwrap_or_default();
      let mut quota_detail = item_obj
        .get("quotaDetail")
        .or_else(|| item_obj.get("quota_detail"))
        .and_then(|v| serde_json::from_value::<QuotaDetail>(v.clone()).ok())
        .filter(|d| !d.plan_label.trim().is_empty() || !d.plan_value.trim().is_empty());
      let mut quota_text = item_obj
        .get("quotaText")
        .or_else(|| item_obj.get("quota_text"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
      let mut quota_percent = item_obj
        .get("quotaPercent")
        .or_else(|| item_obj.get("quota_percent"))
        .and_then(|v| v.as_u64())
        .map(|n| n.min(100) as u8);
      if quota_detail.is_none() && quota_text.as_deref() == Some("剩余额度 100%") {
        quota_text = None;
        quota_percent = None;
      }
      let mut cookie_expires_at_ms = item_obj
        .get("cookieExpiresAtMs")
        .or_else(|| item_obj.get("cookie_expires_at_ms"))
        .and_then(|v| v.as_u64());
      let mut cookie_session_only = item_obj
        .get("cookieSessionOnly")
        .or_else(|| item_obj.get("cookie_session_only"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      let lightweight_chat = item_obj
        .get("lightweightChat")
        .or_else(|| item_obj.get("lightweight_chat"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      if cookie_expires_at_ms.is_some() {
        cookie_session_only = false;
      }
      if auth_state == AuthState::LoggedOut {
        quota_detail = None;
        quota_text = None;
        quota_percent = None;
        cookie_expires_at_ms = None;
        cookie_session_only = false;
      }

      let proxy_pool_id = item_obj
        .get("proxyPoolId")
        .or_else(|| item_obj.get("proxy_pool_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
      let proxy_pool_node_id = if proxy_pool_id.is_some() {
        item_obj
          .get("proxyPoolNodeId")
          .or_else(|| item_obj.get("proxy_pool_node_id"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .map(ToString::to_string)
      } else {
        None
      };
      let proxy_via_relay = if proxy_pool_id.is_none() && proxy_url.is_some() {
        item_obj
          .get("proxyViaRelay")
          .or_else(|| item_obj.get("proxy_via_relay"))
          .and_then(|v| v.as_bool())
          .unwrap_or(false)
      } else {
        false
      };
      let cue_agents = item_obj
        .get("cueAgents")
        .or_else(|| item_obj.get("cue_agents"))
        .and_then(|v| serde_json::from_value::<Vec<CueAgentProfile>>(v.clone()).ok())
        .unwrap_or_default();
      let active_cue_agent_uid = item_obj
        .get("activeCueAgentUid")
        .or_else(|| item_obj.get("active_cue_agent_uid"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
      // Stack v0.5.73: endpoint MUST be read here (manual loader) or
      // it vanishes on every restart. It is re-validated (HTTPS, no
      // userinfo; host may differ from the site since v0.5.79); an
      // invalid one is dropped (dirty)
      // and NEVER logged — the value may carry a secret key. A valid
      // endpoint is kept even if the site is currently agent/social
      // (dormant, never opened) so recategorizing back and forth
      // cannot silently destroy it.
      let endpoint_url = item_obj
        .get("endpointUrl")
        .or_else(|| item_obj.get("endpoint_url"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| {
          custom_providers
            .iter()
            .find(|cp| cp.id == provider_id.as_str())?;
          match validate_account_endpoint(raw) {
            Ok(valid) => Some(valid),
            Err(_) => {
              dirty = true;
              eprintln!(
                "[store] dropped an invalid account endpoint {}",
                redact_endpoint_url(raw)
              );
              None
            }
          }
        });

      accounts.push(AccountRecord {
        provider_id,
        uuid,
        alias,
        created_at_ms,
        auto_alias,
        proxy_url,
        proxy_via_relay,
        proxy_pool_id,
        proxy_pool_node_id,
        timezone,
        avatar_url,
        quota_text,
        quota_percent,
        quota_detail,
        auth_state,
        cookie_expires_at_ms,
        cookie_session_only,
        lightweight_chat,
        cue_agents,
        active_cue_agent_uid,
        endpoint_url,
      });
    }
  }

  let last_committed_raw = obj
    .get("lastCommitted")
    .or_else(|| obj.get("last_committed"))
    .or_else(|| obj.get("lastOpened"))
    .or_else(|| obj.get("last_opened"))
    .filter(|v| !v.is_null());
  let last_committed = last_committed_raw
    .and_then(parse_key_or_legacy_muse)
    .filter(|k| k.provider_id.is_builtin() || valid_custom_ids.contains(k.provider_id.as_str()));
  if last_committed_raw.is_some() && last_committed.is_none() {
    dirty = true;
  }

  let mut pending_cleanup = Vec::new();
  if let Some(arr) = obj
    .get("pendingCleanup")
    .or_else(|| obj.get("pending_cleanup"))
    .and_then(|v| v.as_array())
  {
    for v in arr {
      if let Some(key) = parse_key_or_legacy_muse(v)
        .filter(|k| k.provider_id.is_builtin() || valid_custom_ids.contains(k.provider_id.as_str()))
      {
        if !pending_cleanup.contains(&key) {
          pending_cleanup.push(key);
        }
      } else if !v.is_null() {
        dirty = true;
      }
    }
  }

  let mut settings = AppSettings::default();
  if let Some(settings_obj) = obj.get("settings").and_then(|v| v.as_object()) {
    if let Some(minimize) = settings_obj
      .get("minimizeToTray")
      .or_else(|| settings_obj.get("minimize_to_tray"))
      .and_then(|v| v.as_bool())
    {
      settings.minimize_to_tray = minimize;
    }
    if let Some(shortcut) = settings_obj
      .get("globalShortcut")
      .or_else(|| settings_obj.get("global_shortcut"))
      .and_then(|v| v.as_str())
    {
      settings.global_shortcut = shortcut.trim().to_string();
    }
    if let Some(auto_approve) = settings_obj
      .get("autoApprove")
      .or_else(|| settings_obj.get("auto_approve"))
      .and_then(|v| v.as_bool())
    {
      settings.auto_approve = auto_approve;
    }
    for (camel, snake, slot) in [
      ("autoApproveSocialPost", "auto_approve_social_post", &mut settings.auto_approve_social_post),
      ("autoApproveEmailSend", "auto_approve_email_send", &mut settings.auto_approve_email_send),
      ("autoApproveCheckout", "auto_approve_checkout", &mut settings.auto_approve_checkout),
    ] {
      if let Some(v) = settings_obj
        .get(camel)
        .or_else(|| settings_obj.get(snake))
        .and_then(|v| v.as_bool())
      {
        *slot = v;
      }
    }
    if let Some(run_in_background) = settings_obj
      .get("runInBackground")
      .or_else(|| settings_obj.get("run_in_background"))
      .and_then(|v| v.as_bool())
    {
      settings.run_in_background = run_in_background;
    }
    if let Some(isolate) = settings_obj
      .get("isolateSameProxyKeepAlive")
      .or_else(|| settings_obj.get("isolate_same_proxy_keep_alive"))
      .and_then(|v| v.as_bool())
    {
      settings.isolate_same_proxy_keep_alive = isolate;
    }
    if let Some(interval) = settings_obj
      .get("silentSyncIntervalMins")
      .or_else(|| settings_obj.get("silent_sync_interval_mins"))
      .and_then(|v| v.as_u64())
    {
      settings.silent_sync_interval_mins = interval.min(120) as u16;
    }
    if let Some(proto) = settings_obj
      .get("enableProtocolTransport")
      .or_else(|| settings_obj.get("enable_protocol_transport"))
      .and_then(|v| v.as_bool())
    {
      settings.enable_protocol_transport = proto;
    }
    if let Some(lang) = settings_obj
      .get("appLanguage")
      .or_else(|| settings_obj.get("app_language"))
      .and_then(|v| v.as_str())
      .filter(|s| matches!(*s, "id" | "en" | "zh-CN" | "zh" | "zh-TW" | "zh-HK"))
    {
      // Stack v0.5.63: zh restored; keep the stored choice.
      settings.app_language = match lang {
        "id" => "id",
        "zh" | "zh-CN" | "zh-TW" | "zh-HK" => "zh",
        _ => "en",
      }
      .to_string();
    }
    if let Some(seeded) = settings_obj
      .get("promptShortcutsV2Seeded")
      .or_else(|| settings_obj.get("prompt_shortcuts_v2_seeded"))
      .and_then(|v| v.as_bool())
    {
      settings.prompt_shortcuts_v2_seeded = seeded;
    }
    if let Some(enabled) = settings_obj
      .get("proxyPoolEnabled")
      .or_else(|| settings_obj.get("proxy_pool_enabled"))
      .and_then(|v| v.as_bool())
    {
      settings.proxy_pool_enabled = enabled;
    }
    if let Some(ack) = settings_obj
      .get("proxyPoolRiskAck")
      .or_else(|| settings_obj.get("proxy_pool_risk_ack"))
      .and_then(|v| v.as_bool())
    {
      settings.proxy_pool_risk_ack = ack;
    }
    if let Some(notif) = settings_obj
      .get("replyNotificationEnabled")
      .or_else(|| settings_obj.get("reply_notification_enabled"))
      .and_then(|v| v.as_bool())
    {
      settings.reply_notification_enabled = notif;
    }
    if let Some(sound) = settings_obj
      .get("replySoundEnabled")
      .or_else(|| settings_obj.get("reply_sound_enabled"))
      .and_then(|v| v.as_bool())
    {
      settings.reply_sound_enabled = sound;
    }
    if let Some(preset) = settings_obj
      .get("replySoundPreset")
      .or_else(|| settings_obj.get("reply_sound_preset"))
      .and_then(|v| v.as_str())
    {
      settings.reply_sound_preset = normalize_reply_sound_preset(preset);
    }
    if let Some(vol) = settings_obj
      .get("replySoundVolume")
      .or_else(|| settings_obj.get("reply_sound_volume"))
      .and_then(|v| v.as_u64())
    {
      settings.reply_sound_volume = vol.min(100) as u8;
    }
    if let Some(name) = settings_obj
      .get("replySoundCustomName")
      .or_else(|| settings_obj.get("reply_sound_custom_name"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      settings.reply_sound_custom_name = Some(name.chars().take(120).collect());
    }
    if let Some(data_url) = settings_obj
      .get("replySoundCustomDataUrl")
      .or_else(|| settings_obj.get("reply_sound_custom_data_url"))
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| s.starts_with("data:audio/") && s.len() <= 2_900_000)
    {
      settings.reply_sound_custom_data_url = Some(data_url.to_string());
    }
    if settings.reply_sound_custom_data_url.is_none() {
      settings.reply_sound_custom_name = None;
    }
    if let Some(zoom) = settings_obj
      .get("uiZoomPercent")
      .or_else(|| settings_obj.get("ui_zoom_percent"))
      .and_then(|v| v.as_u64())
    {
      settings.ui_zoom_percent = normalize_ui_zoom_percent(zoom.min(u16::MAX as u64) as u16);
    }
    if let Some(bg_only) = settings_obj
      .get("notifyOnlyWhenBackground")
      .or_else(|| settings_obj.get("notify_only_when_background"))
      .and_then(|v| v.as_bool())
    {
      settings.notify_only_when_background = bg_only;
    }
    if let Some(relay_val) = settings_obj
      .get("relayProxy")
      .or_else(|| settings_obj.get("relay_proxy"))
    {
      if let Ok(parsed_relay) = serde_json::from_value::<RelayProxyConfig>(relay_val.clone()) {
        settings.relay_proxy = RelayProxyConfig {
          enabled: parsed_relay.enabled,
          pool_id: parsed_relay.pool_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
          node_id: parsed_relay.node_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
          manual_url: parsed_relay.manual_url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
          bypass_tun: parsed_relay.bypass_tun,
        };
      }
    }
    if let Some(webdav_obj) = settings_obj.get("webdav").and_then(|v| v.as_object()) {
      if let Some(u) = webdav_obj.get("url").and_then(|v| v.as_str()) {
        settings.webdav.url = u.trim().to_string();
      }
      if let Some(u) = webdav_obj.get("username").and_then(|v| v.as_str()) {
        settings.webdav.username = u.trim().to_string();
      }
      if let Some(p) = webdav_obj.get("password").and_then(|v| v.as_str()) {
        settings.webdav.password = p.to_string();
      }
      if let Some(f) = webdav_obj
        .get("filename")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
      {
        settings.webdav.filename = f.to_string();
      }
      if let Some(v) = webdav_obj
        .get("autoSyncEnabled")
        .or_else(|| webdav_obj.get("auto_sync_enabled"))
        .and_then(|v| v.as_bool())
      {
        settings.webdav.auto_sync_enabled = v;
      }
      if let Some(v) = webdav_obj
        .get("autoPullOnStartup")
        .or_else(|| webdav_obj.get("auto_pull_on_startup"))
        .and_then(|v| v.as_bool())
      {
        settings.webdav.auto_pull_on_startup = v;
      }
      if let Some(v) = webdav_obj
        .get("autoPushIntervalMins")
        .or_else(|| webdav_obj.get("auto_push_interval_mins"))
        .and_then(|v| v.as_u64())
      {
        settings.webdav.auto_push_interval_mins = v.clamp(1, 1440) as u16;
      }
      if let Some(v) = webdav_obj
        .get("autoIncludeProxy")
        .or_else(|| webdav_obj.get("auto_include_proxy"))
        .and_then(|v| v.as_bool())
      {
        settings.webdav.auto_include_proxy = v;
      }
      if let Some(v) = webdav_obj
        .get("syncPassphrase")
        .or_else(|| webdav_obj.get("sync_passphrase"))
        .and_then(|v| v.as_str())
      {
        settings.webdav.sync_passphrase = v.to_string();
      }
      if let Some(v) = webdav_obj
        .get("lastSyncAtMs")
        .or_else(|| webdav_obj.get("last_sync_at_ms"))
        .and_then(|v| v.as_u64())
      {
        settings.webdav.last_sync_at_ms = v;
      }
      if let Some(v) = webdav_obj
        .get("lastRemoteExportedAtMs")
        .or_else(|| webdav_obj.get("last_remote_exported_at_ms"))
        .and_then(|v| v.as_u64())
      {
        settings.webdav.last_remote_exported_at_ms = v;
      }
      if let Some(v) = webdav_obj
        .get("lastSyncStatus")
        .or_else(|| webdav_obj.get("last_sync_status"))
        .and_then(|v| v.as_str())
      {
        settings.webdav.last_sync_status = v.to_string();
      }
    }
    // Stack v0.5.44 (A4): provider order, absent = registry order.
    if let Some(arr) = settings_obj
      .get("providerOrder")
      .or_else(|| settings_obj.get("provider_order"))
      .and_then(|v| v.as_array())
    {
      let mut seen = std::collections::HashSet::new();
      settings.provider_order = arr
        .iter()
        .filter_map(|v| v.as_str())
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .take(32)
        .collect();
    }
  }

  // Stack v0.5.26 (A7): no auto-approve migration any more. The
  // v0.5.19 migration forced old stores OFF -> ON once; it is gone,
  // and the parsed value above (or the OFF default) stands as-is.

  let mut external_agents = Vec::new();
  let mut seen_external_ids = HashSet::new();
  if let Some(ext_arr) = obj
    .get("externalAgents")
    .or_else(|| obj.get("external_agents"))
    .and_then(|v| v.as_array())
  {
    for ext_val in ext_arr {
      let Some(ext_obj) = ext_val.as_object() else {
        dirty = true;
        continue;
      };
      let Some(kind) = ext_obj
        .get("kind")
        .and_then(|v| serde_json::from_value::<ExternalAgentKind>(v.clone()).ok())
      else {
        dirty = true;
        continue;
      };
      let raw_ext_id = ext_obj
        .get("id")
        .and_then(|v| v.as_str())
        .and_then(normalize_uuid);
      let ext_id = match raw_ext_id {
        Some(eid) if !seen_external_ids.contains(&eid) => eid,
        _ => {
          dirty = true;
          continue;
        }
      };
      let ext_name: String = ext_obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(40).collect())
        .unwrap_or_default();
      if ext_name.is_empty() {
        dirty = true;
        continue;
      }
      seen_external_ids.insert(ext_id.clone());
      let base_url = ext_obj
        .get("baseUrl")
        .or_else(|| ext_obj.get("base_url"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
      let api_key = ext_obj
        .get("apiKey")
        .or_else(|| ext_obj.get("api_key"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
      let model: String = ext_obj
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(120).collect())
        .unwrap_or_default();
      let command: String = ext_obj
        .get("command")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(260).collect())
        .unwrap_or_default();
      let args = ext_obj
        .get("args")
        .and_then(|v| v.as_array())
        .map(|arr| {
          arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .take(24)
            .collect::<Vec<_>>()
        })
        .unwrap_or_default();
      let workdir = ext_obj
        .get("workdir")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
      let ext_created = ext_obj
        .get("createdAtMs")
        .or_else(|| ext_obj.get("created_at_ms"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(now_ms);
      // Stack v0.5.43 (B2/B5): new fields, absent = default, never
      // dirty. An invalid healthStatus value is dropped to None
      // (the record itself is kept — parser load never discards a
      // legacy record for a bad new field).
      let supports_images = ext_obj
        .get("supportsImages")
        .or_else(|| ext_obj.get("supports_images"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      let health_status = ext_obj
        .get("healthStatus")
        .or_else(|| ext_obj.get("health_status"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| matches!(s.as_str(), "ok" | "auth_failed" | "failed"));
      let health_checked_at_ms = ext_obj
        .get("healthCheckedAtMs")
        .or_else(|| ext_obj.get("health_checked_at_ms"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
      let health_detail: String = ext_obj
        .get("healthDetail")
        .or_else(|| ext_obj.get("health_detail"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(240).collect())
        .unwrap_or_default();
      // Stack v0.5.43 (B5): a legacy record that would fail strict
      // upsert validation (non-https URL, empty model/command) is
      // KEPT and marked health=failed — dropping it on upgrade
      // would lose the member + its group references. Import is
      // the strict path; load is not.
      let legacy_invalid = match kind {
        ExternalAgentKind::OpenaiApi => {
          let u = base_url.trim();
          let host_ok = u.starts_with("https://")
            || u.starts_with("http://localhost")
            || u.starts_with("http://127.0.0.1")
            || u.starts_with("http://[::1]");
          !host_ok || model.trim().is_empty()
        }
        ExternalAgentKind::LocalCli => command.trim().is_empty(),
      };
      let (health_status, health_checked_at_ms, health_detail) =
        if legacy_invalid && health_status.is_none() {
          (
            Some("failed".to_string()),
            now_ms(),
            crate::ui_strings::tr("invalid legacy configuration — check Configure"),
          )
        } else {
          (health_status, health_checked_at_ms, health_detail)
        };
      // Stack v0.5.44 (A2/B8): avatar, absent/invalid = None
      // (initial), never dirty, cap enforced here too.
      let avatar = validate_external_avatar(
        ext_obj.get("avatar").and_then(|v| v.as_str()),
      );
      // Stack v0.5.45 (B3): context budget, absent/invalid = None
      // (default), never dirty, clamped here too.
      let context_budget_chars = validate_context_budget_chars(
        ext_obj
          .get("contextBudgetChars")
          .or_else(|| ext_obj.get("context_budget_chars"))
          .and_then(|v| v.as_u64()),
      );
      external_agents.push(ExternalAgentRecord {
        id: ext_id,
        kind,
        name: ext_name,
        base_url,
        api_key,
        model,
        command,
        args,
        workdir,
        created_at_ms: ext_created,
        supports_images,
        health_status,
        health_checked_at_ms,
        health_detail,
        avatar,
        context_budget_chars,
        has_api_key: false,
        api_key_hint: String::new(),
      });
    }
  }

  let mut valid_account_keys: HashSet<(ProviderId, String)> = accounts
    .iter()
    .map(|a| (a.provider_id.clone(), a.uuid.clone()))
    .collect();
  for ext in &external_agents {
    let k = ext.account_key();
    valid_account_keys.insert((k.provider_id, k.uuid));
  }
  let mut group_chats = Vec::new();
  let mut seen_group_ids = HashSet::new();
  if let Some(arr) = obj
    .get("groupChats")
    .or_else(|| obj.get("group_chats"))
    .and_then(|v| v.as_array())
  {
    for item in arr {
      let Some(item_obj) = item.as_object() else {
        dirty = true;
        continue;
      };
      let raw_name = item_obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .unwrap_or("");
      if raw_name.is_empty() {
        dirty = true;
        continue;
      }
      let name: String = raw_name.chars().take(32).collect();
      let raw_id = item_obj
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
      let id = match raw_id {
        Some(existing) if !seen_group_ids.contains(&existing) => existing,
        _ => {
          dirty = true;
          Uuid::new_v4().hyphenated().to_string()
        }
      };
      seen_group_ids.insert(id.clone());

      let mut members = Vec::new();
      if let Some(m_arr) = item_obj.get("members").and_then(|v| v.as_array()) {
        for mv in m_arr {
          if let Some(key) = parse_key_or_legacy_muse(mv) {
            if valid_account_keys.contains(&(key.provider_id.clone(), key.uuid.clone()))
              && !members.contains(&key)
            {
              members.push(key);
            } else {
              dirty = true;
            }
          } else {
            dirty = true;
          }
        }
      }

      let created_at_ms = item_obj
        .get("createdAtMs")
        .or_else(|| item_obj.get("created_at_ms"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(now_ms);

      let mut messages = Vec::new();
      if let Some(msg_arr) = item_obj.get("messages").and_then(|v| v.as_array()) {
        for msg_val in msg_arr {
          let Some(msg_obj) = msg_val.as_object() else {
            dirty = true;
            continue;
          };
          let role = msg_obj
            .get("role")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| *s == "user" || *s == "assistant")
            .unwrap_or("assistant")
            .to_string();
          let msg_id = msg_obj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().hyphenated().to_string());
          let sender = msg_obj
            .get("sender")
            .filter(|v| !v.is_null())
            .and_then(parse_key_or_legacy_muse);
          let sender_name = msg_obj
            .get("senderName")
            .or_else(|| msg_obj.get("sender_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
          let content = msg_obj
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
          let msg_created = msg_obj
            .get("createdAtMs")
            .or_else(|| msg_obj.get("created_at_ms"))
            .and_then(|v| v.as_u64())
            .unwrap_or(created_at_ms);
          let raw_status = msg_obj
            .get("status")
            .and_then(|v| serde_json::from_value::<GroupReplyStatus>(v.clone()).ok())
            .unwrap_or(GroupReplyStatus::Done);
          let mut error = msg_obj
            .get("error")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
          let status = match raw_status {
            GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming => {
              dirty = true;
              if content.trim().is_empty() {
                // Stack v0.5.31 (R1): Queued means the turn never
                // started — the prompt was never sent (Sending is
                // stamped before the prompt is built) — so "the
                // previous generation didn't finish" is the wrong
                // story for it (the stuck 2026-12-09 Review: Allen /
                // Miller subtasks were Queued, their prompts never
                // arrived, yet restart called them cut-off
                // generations). Sending/Streaming keep the old
                // message: their generation really was cut off.
                if raw_status == GroupReplyStatus::Queued {
                  error.get_or_insert_with(|| "__STACK_ERR_NOT_DISPATCHED__".to_string());
                } else {
                  error.get_or_insert_with(|| crate::ui_strings::tr("The previous generation didn't finish before the app closed"));
                }
                GroupReplyStatus::Error
              } else {
                GroupReplyStatus::Done
              }
            }
            other => other,
          };
          let mut targets = Vec::new();
          if let Some(t_arr) = msg_obj.get("targets").and_then(|v| v.as_array()) {
            for tv in t_arr {
              if let Some(k) = parse_key_or_legacy_muse(tv) {
                if !targets.contains(&k) {
                  targets.push(k);
                }
              }
            }
          }
          let stage_label = msg_obj
            .get("stageLabel")
            .or_else(|| msg_obj.get("stage_label"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
          let hop_depth = msg_obj
            .get("hopDepth")
            .or_else(|| msg_obj.get("hop_depth"))
            .and_then(|v| v.as_u64())
            .map(|n| n.min(8) as u8)
            .unwrap_or(0);
          let auto_routed_channel = msg_obj
            .get("autoRoutedChannel")
            .or_else(|| msg_obj.get("auto_routed_channel"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
          let pending_approval = msg_obj
            .get("pendingApproval")
            .or_else(|| msg_obj.get("pending_approval"))
            .and_then(|v| serde_json::from_value::<DirectApprovalRequest>(v.clone()).ok());
          // Stack v0.5.6 (item 6): keep stored reply quotes across reloads.
          let reply_to_msg_id = msg_obj
            .get("replyToMsgId")
            .or_else(|| msg_obj.get("reply_to_msg_id"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
          let reply_to_sender_name = msg_obj
            .get("replyToSenderName")
            .or_else(|| msg_obj.get("reply_to_sender_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
          let reply_to_snippet = msg_obj
            .get("replyToSnippet")
            .or_else(|| msg_obj.get("reply_to_snippet"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
          let status = if status == GroupReplyStatus::WaitingApproval && pending_approval.is_none() {
            dirty = true;
            error.get_or_insert_with(|| crate::ui_strings::tr("The previous auth request was incomplete"));
            GroupReplyStatus::Error
          } else {
            status
          };
          // Stack v0.5.26 (A2): keep stored media/attachments/remote_id
          // across restarts. The old migration hard-coded all three to
          // empty/None, so every restart wiped rendered images, videos
          // and staged files from memory (and the next save wiped them
          // from disk). Each field parses on its own: a malformed entry
          // falls back to empty for that field only, never for the
          // whole message.
          let media = msg_obj
            .get("media")
            .and_then(|v| serde_json::from_value::<Vec<GroupMediaAttachment>>(v.clone()).ok())
            .unwrap_or_default();
          let attachments = msg_obj
            .get("attachments")
            .and_then(|v| serde_json::from_value::<Vec<StagedAttachment>>(v.clone()).ok())
            .unwrap_or_default();
          let remote_id = msg_obj
            .get("remoteId")
            .or_else(|| msg_obj.get("remote_id"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
          messages.push(GroupChatMessage {
            id: msg_id,
            role,
            sender,
            sender_name,
            content,
            created_at_ms: msg_created,
            status,
            targets,
            error,
            stage_label,
            hop_depth,
            auto_routed_channel,
            media,
            attachments,
            pending_approval,
            remote_id,
            reply_to_msg_id,
            reply_to_sender_name,
            reply_to_snippet,
            activity_label: None,
            activity_result: None,
          });
        }
      }
      if messages.len() > 120 {
        let excess = messages.len() - 120;
        messages.drain(..excess);
        dirty = true;
      }

      let shared_context: String = item_obj
        .get("sharedContext")
        .or_else(|| item_obj.get("shared_context"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(8000).collect())
        .unwrap_or_default();

      let mut shared_skills = Vec::new();
      let mut seen_skill_ids = HashSet::new();
      if let Some(sk_arr) = item_obj
        .get("sharedSkills")
        .or_else(|| item_obj.get("shared_skills"))
        .and_then(|v| v.as_array())
      {
        for sk_val in sk_arr {
          if shared_skills.len() >= 30 {
            dirty = true;
            break;
          }
          let Some(sk_obj) = sk_val.as_object() else {
            dirty = true;
            continue;
          };
          let sk_name: String = sk_obj
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().chars().take(40).collect())
            .unwrap_or_default();
          let sk_content: String = sk_obj
            .get("content")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().chars().take(2000).collect())
            .unwrap_or_default();
          if sk_name.is_empty() || sk_content.is_empty() {
            dirty = true;
            continue;
          }
          let sk_desc: String = sk_obj
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().chars().take(120).collect())
            .unwrap_or_default();
          let sk_enabled = sk_obj
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
          let raw_sk_id = sk_obj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
          let sk_id = match raw_sk_id {
            Some(existing) if !seen_skill_ids.contains(&existing) => existing,
            _ => {
              dirty = true;
              Uuid::new_v4().hyphenated().to_string()
            }
          };
          seen_skill_ids.insert(sk_id.clone());
          shared_skills.push(GroupSharedSkill {
            id: sk_id,
            name: sk_name,
            description: sk_desc,
            content: sk_content,
            enabled: sk_enabled,
          });
        }
      }

      let mut member_roles = Vec::new();
      if let Some(r_arr) = item_obj
        .get("memberRoles")
        .or_else(|| item_obj.get("member_roles"))
        .and_then(|v| v.as_array())
      {
        for r_val in r_arr {
          let Some(r_obj) = r_val.as_object() else {
            dirty = true;
            continue;
          };
          let Some(m_key) = r_obj.get("member").and_then(parse_key_or_legacy_muse) else {
            dirty = true;
            continue;
          };
          if !members.contains(&m_key)
            || member_roles
              .iter()
              .any(|mr: &GroupMemberRole| mr.member == m_key)
          {
            dirty = true;
            continue;
          }
          let role_str: String = r_obj
            .get("role")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().chars().take(120).collect())
            .unwrap_or_default();
          let cue_agent_uid = r_obj
            .get("cueAgentUid")
            .or_else(|| r_obj.get("cue_agent_uid"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
          if !role_str.is_empty() || cue_agent_uid.is_some() {
            member_roles.push(GroupMemberRole {
              member: m_key,
              role: role_str,
              cue_agent_uid,
            });
          }
        }
      }

      let workflow_mode = item_obj
        .get("workflowMode")
        .or_else(|| item_obj.get("workflow_mode"))
        .and_then(|v| serde_json::from_value::<GroupWorkflowMode>(v.clone()).ok())
        .unwrap_or_default();
      let max_relay_hops = item_obj
        .get("maxRelayHops")
        .or_else(|| item_obj.get("max_relay_hops"))
        .and_then(|v| v.as_u64())
        // Stack v0.5.54: clamp(0, 100) — 0 is the explicit AUTO
        // choice (B5) and must survive a restart; the old clamp(1, 100)
        // silently turned a stored Auto into 1 hop on reload.
        .map(|n| n.clamp(0, 100) as u8)
        .unwrap_or_else(default_relay_hops);
      let max_chat_replies = item_obj
        .get("maxChatReplies")
        .or_else(|| item_obj.get("max_chat_replies"))
        .and_then(|v| v.as_u64())
        .map(crate::ngobrol::clamp_chat_replies)
        .unwrap_or_else(default_chat_replies);
      let muted = item_obj
        .get("muted")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

      let mut thread_bindings = Vec::new();
      if let Some(tb_arr) = item_obj
        .get("threadBindings")
        .or_else(|| item_obj.get("thread_bindings"))
        .and_then(|v| v.as_array())
      {
        for tb_val in tb_arr {
          let Some(tb_obj) = tb_val.as_object() else {
            dirty = true;
            continue;
          };
          let Some(m_key) = tb_obj.get("member").and_then(parse_key_or_legacy_muse) else {
            dirty = true;
            continue;
          };
          let thread_url = tb_obj
            .get("threadUrl")
            .or_else(|| tb_obj.get("thread_url"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            .unwrap_or_default();
          if thread_url.is_empty()
            || !members.contains(&m_key)
            || thread_bindings
              .iter()
              .any(|tb: &GroupThreadBinding| tb.member == m_key)
          {
            dirty = true;
            continue;
          }
          let updated_at_ms = tb_obj
            .get("updatedAtMs")
            .or_else(|| tb_obj.get("updated_at_ms"))
            .and_then(|v| v.as_u64())
            .unwrap_or_else(now_ms);
          // Stack v0.5.26 (A2): keep the stored context/turn tracker
          // fields across restarts. The old migration hard-reset all
          // of them (context_sent=false, hashes/seqs=0), so every
          // restart lost the side-chat context state and the turn
          // baseline the retry re-poll anchors to. Missing keys fall
          // back per field (old bindings stay unsent, as before).
          let context_sent = tb_obj
            .get("contextSent")
            .or_else(|| tb_obj.get("context_sent"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
          let context_hash = tb_obj
            .get("contextHash")
            .or_else(|| tb_obj.get("context_hash"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
          let last_context = tb_obj
            .get("lastContext")
            .or_else(|| tb_obj.get("last_context"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
          let last_turn_baseline_seq = tb_obj
            .get("lastTurnBaselineSeq")
            .or_else(|| tb_obj.get("last_turn_baseline_seq"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
          let last_turn_sent_id = tb_obj
            .get("lastTurnSentId")
            .or_else(|| tb_obj.get("last_turn_sent_id"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
          let last_turn_prompt_seq = tb_obj
            .get("lastTurnPromptSeq")
            .or_else(|| tb_obj.get("last_turn_prompt_seq"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
          thread_bindings.push(GroupThreadBinding {
            member: m_key,
            thread_url,
            updated_at_ms,
            context_sent,
            context_hash,
            last_context,
            last_turn_baseline_seq,
            last_turn_sent_id,
            last_turn_prompt_seq,
          });
        }
      }

      if let Some(mm) = item_obj
        .get("memberModels")
        .or_else(|| item_obj.get("member_models"))
      {
        if mm.as_array().is_some_and(|a| !a.is_empty()) {
          dirty = true;
        }
      }

      // Stack v0.5.26 (A2): keep the stored group settings across
      // restarts. The old migration hard-reset all of these (memory,
      // muted_members, avatar, leader, summarizers, review_short_all,
      // use_side_chat), so every restart wiped the group leader, the
      // per-member mutes, the summarizer rotation and the group memory
      // from memory — and the next save wiped them from disk. Each
      // field parses on its own with a safe per-field fallback; member
      // keys that are no longer in the group are pruned (and flagged
      // dirty), like member_roles/thread_bindings already do.
      let memory: String = item_obj
        .get("memory")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
      let auto_memory = item_obj
        .get("autoMemory")
        .or_else(|| item_obj.get("auto_memory"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
      let mut muted_members = Vec::new();
      if let Some(mm_arr) = item_obj
        .get("mutedMembers")
        .or_else(|| item_obj.get("muted_members"))
        .and_then(|v| v.as_array())
      {
        for mv in mm_arr {
          if let Some(k) = parse_key_or_legacy_muse(mv) {
            if members.contains(&k) && !muted_members.contains(&k) {
              muted_members.push(k);
            } else {
              dirty = true;
            }
          } else {
            dirty = true;
          }
        }
      }
      let avatar = item_obj
        .get("avatar")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
      let leader = item_obj
        .get("leader")
        .and_then(parse_key_or_legacy_muse)
        .filter(|k| members.contains(k));
      if item_obj.get("leader").is_some() && leader.is_none() {
        dirty = true;
      }
      let mut summarizers = Vec::new();
      if let Some(s_arr) = item_obj
        .get("summarizers")
        .and_then(|v| v.as_array())
      {
        for sv in s_arr {
          if let Some(k) = parse_key_or_legacy_muse(sv) {
            if members.contains(&k) && !summarizers.contains(&k) {
              summarizers.push(k);
            } else {
              dirty = true;
            }
          } else {
            dirty = true;
          }
        }
      }
      let summarizer_index = item_obj
        .get("summarizerIndex")
        .or_else(|| item_obj.get("summarizer_index"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(0);
      let summarizer_index = if summarizers.is_empty() {
        0
      } else {
        summarizer_index % summarizers.len()
      };
      let review_short_all = item_obj
        .get("reviewShortAll")
        .or_else(|| item_obj.get("review_short_all"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
      let use_side_chat = item_obj
        .get("useSideChat")
        .or_else(|| item_obj.get("use_side_chat"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
      // Stack v0.5.50 (A4): rules live next to shared_context but are a
      // separate field. Absent in old stores — the load-time migration
      // below seeds them from shared_context exactly once.
      let rules: String = item_obj
        .get("rules")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().chars().take(8000).collect())
        .unwrap_or_default();
      let rules_migrated = item_obj
        .get("rulesMigrated")
        .or_else(|| item_obj.get("rules_migrated"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

      group_chats.push(GroupChatRecord {
        id,
        name,
        members,
        created_at_ms,
        messages,
        shared_context,
        rules,
        rules_migrated,
        memory,
        auto_memory,
        shared_skills,
        member_roles,
        workflow_mode,
        max_relay_hops,
        max_chat_replies,
        muted,
        muted_members,
        avatar,
        leader,
        summarizers,
        summarizer_index,
        review_short_all,
        use_side_chat,
        thread_bindings,
      });
    }
  }

  let mut cue_direct_chats = root
    .get("cueDirectChats")
    .or_else(|| root.get("cue_direct_chats"))
    .and_then(|v| serde_json::from_value::<Vec<CueDirectChatRecord>>(v.clone()).ok())
    .unwrap_or_default();
  cue_direct_chats.retain(|chat| {
    let target_pid = chat.provider_id.clone().unwrap_or_else(ProviderId::cue);
    let keep = if target_pid.is_external() {
      external_agents.iter().any(|e| {
        e.account_key()
          == AccountKey {
            provider_id: target_pid.clone(),
            uuid: chat.account_uuid.clone(),
          }
      })
    } else {
      accounts
        .iter()
        .any(|a| a.provider_id == target_pid && a.uuid == chat.account_uuid)
    };
    if !keep {
      dirty = true;
    }
    keep
  });
  for chat in &mut cue_direct_chats {
    for msg in &mut chat.messages {
      if matches!(
        msg.status,
        GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming
      ) {
        dirty = true;
        if msg.content.trim().is_empty() {
          // Stack v0.5.31 (R1): Queued = never dispatched (see the
          // group-chat site above) — honest message, not "the
          // previous generation didn't finish".
          if msg.status == GroupReplyStatus::Queued {
            msg.error.get_or_insert_with(|| "__STACK_ERR_NOT_DISPATCHED__".to_string());
          } else {
            msg.error.get_or_insert_with(|| crate::ui_strings::tr("The previous generation didn't finish before the app closed"));
          }
          msg.status = GroupReplyStatus::Error;
        } else {
          msg.status = GroupReplyStatus::Done;
        }
      } else if msg.status == GroupReplyStatus::WaitingApproval && msg.pending_approval.is_none() {
        dirty = true;
        msg.error.get_or_insert_with(|| crate::ui_strings::tr("The previous auth request was incomplete"));
        msg.status = GroupReplyStatus::Error;
      }
    }
    if chat.messages.len() > 80 {
      let excess = chat.messages.len() - 80;
      chat.messages.drain(..excess);
      dirty = true;
    }
    for topic in &mut chat.archived_topics {
      for msg in &mut topic.messages {
        if matches!(
          msg.status,
          GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming
        ) {
          dirty = true;
          if msg.content.trim().is_empty() {
            // Stack v0.5.31 (R1): Queued = never dispatched (see the
            // group-chat site above) — honest message, not "the
            // previous generation didn't finish".
            if msg.status == GroupReplyStatus::Queued {
              msg.error.get_or_insert_with(|| "__STACK_ERR_NOT_DISPATCHED__".to_string());
            } else {
              msg.error.get_or_insert_with(|| crate::ui_strings::tr("The previous generation didn't finish before the app closed"));
            }
            msg.status = GroupReplyStatus::Error;
          } else {
            msg.status = GroupReplyStatus::Done;
          }
        }
      }
    }
    if chat.archived_topics.len() > 30 {
      chat.archived_topics.truncate(30);
      dirty = true;
    }
  }

  // Stack v0.5.26 (A3): parse proxy pools entry by entry, like
  // external_agents. The old whole-vec parse dropped EVERY pool when
  // a single entry was malformed, silently.
  let mut proxy_pools = Vec::new();
  if let Some(arr) = obj
    .get("proxyPools")
    .or_else(|| obj.get("proxy_pools"))
    .and_then(|v| v.as_array())
  {
    for pool_val in arr {
      match serde_json::from_value::<ProxyPool>(pool_val.clone()) {
        Ok(pool) => proxy_pools.push(pool),
        Err(err) => {
          dirty = true;
          eprintln!("[store] quarantined proxy pool entry ({err}); entry skipped");
        }
      }
    }
  }

  // Stack v0.5.26 (A3): same per-entry quarantine for prompt
  // templates — one bad template no longer wipes the whole list.
  let mut prompt_templates = match obj
    .get("promptTemplates")
    .or_else(|| obj.get("prompt_templates"))
    .and_then(|v| v.as_array())
  {
    Some(arr) => {
      let mut kept = Vec::new();
      for tpl_val in arr {
        match serde_json::from_value::<PromptTemplate>(tpl_val.clone()) {
          Ok(tpl) => kept.push(tpl),
          Err(err) => {
            dirty = true;
            eprintln!("[store] quarantined prompt template entry ({err}); entry skipped");
          }
        }
      }
      migrate_builtin_prompt_templates(kept, &settings.app_language)
    }
    None => default_prompt_templates_for(&settings.app_language),
  };

  // Stack v0.5.58: seed the new built-in prompt shortcuts once into
  // existing stores; the flag keeps a later delete deleted.
  if !settings.prompt_shortcuts_v2_seeded {
    prompt_templates =
      seed_new_builtin_prompt_templates(prompt_templates, &settings.app_language);
    settings.prompt_shortcuts_v2_seeded = true;
    dirty = true;
  }

  // Stack v0.5.50 (A4): one-shot rules migration — a store written before
  // the `rules` field existed gets its shared_context copied into rules
  // once (then the flag keeps it from re-filling after a manual clear).
  if migrate_group_rules(&mut group_chats) {
    dirty = true;
  }

  Ok((
    AccountsStoreFile {
      version: STORE_VERSION,
      accounts,
      last_committed,
      pending_cleanup,
      group_chats,
      external_agents,
      cue_direct_chats,
      proxy_pools,
      custom_providers,
      prompt_templates,
      settings,
    },
    dirty,
  ))
}

/// Stack v0.5.26 (A3): process-wide guard for a failed store load.
/// Set by `load_or_migrate_store` when the file (and its `.bak`) could
/// not be loaded; while set, `save_store_atomic` refuses to write, so
/// the empty fallback store can never clobber the original file.
/// Cleared by a later successful load or by an explicit user choice
/// via `clear_store_load_failed` (recover/discard UI, 0.5.27).
static STORE_LOAD_FAILED: AtomicBool = AtomicBool::new(false);

/// Stack v0.5.26 (A3): whether the one-generation `.bak` has already
/// been written this run. The backup is taken once, before the first
/// overwrite after a successful load — not on every save.
static STORE_BAK_WRITTEN_THIS_RUN: AtomicBool = AtomicBool::new(false);

/// Stack v0.5.26 (A3): whether the last successful load recovered
/// from `accounts.json.bak`. While set, the next save skips the
/// one-generation `.bak` copy — the main file is damaged, and copying
/// it over the backup would destroy the only good copy. The flag is
/// consumed by that save, so the save after it writes a fresh `.bak`
/// from the (now recovered) main file.
static STORE_RECOVERED_FROM_BAK: AtomicBool = AtomicBool::new(false);

/// True while the store is in the load-failed state (see above).
/// Read by the 0.5.27 recover/discard UI; tests cover it meanwhile.
#[allow(dead_code)]
pub fn store_load_failed() -> bool {
  STORE_LOAD_FAILED.load(Ordering::SeqCst)
}

/// Clear the load-failed guard (user chose to discard the damaged file
/// and start fresh, or a later load recovered). Until this is called
/// (or a load succeeds), saves stay refused.
#[allow(dead_code)] // Called by the 0.5.27 recover/discard UI; tests cover it meanwhile.
pub fn clear_store_load_failed() {
  STORE_LOAD_FAILED.store(false, Ordering::SeqCst);
}

fn store_bak_path(path: &Path) -> PathBuf {
  path.with_file_name("accounts.json.bak")
}

/// Remove orphaned `.accounts.json.tmp.*` files left behind when the
/// app was killed between tmp-file creation and rename. Called once at
/// startup from `load_or_migrate_store`; best-effort (a failure to
/// list/remove is logged, never fatal).
fn cleanup_orphan_store_tmp_files(path: &Path) {
  let Some(parent) = path.parent() else {
    return;
  };
  let Ok(entries) = fs::read_dir(parent) else {
    return;
  };
  for entry in entries.flatten() {
    let name = entry.file_name();
    let name = name.to_string_lossy();
    if name.starts_with(".accounts.json.tmp.") {
      if let Err(err) = fs::remove_file(entry.path()) {
        eprintln!("[store] could not remove orphan tmp file {name}: {err}");
      } else {
        eprintln!("[store] removed orphan tmp file {name}");
      }
    }
  }
}

pub fn save_store_atomic(path: &Path, store: &AccountsStoreFile) -> Result<(), String> {
  // Stack v0.5.26 (A3): never let an empty fallback store overwrite a
  // file that failed to load. Refuse loudly; the caller surfaces the
  // error (and the startup notice already tells the user).
  if STORE_LOAD_FAILED.load(Ordering::SeqCst) {
    eprintln!("[store] REFUSED save: accounts.json failed to load; refusing to overwrite the original file");
    return Err(
      crate::ui_strings::tr("Store gagal dimuat, simpan ditahan supaya file asli tidak tertimpa. Pulihkan dari backup atau buang file yang rusak."),
    );
  }
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent).map_err(|e| crate::ui_strings::tr_fmt("Failed to create the config directory: {}", &[&e.to_string()]))?;
  }
  // Stack v0.5.26 (A3): one-generation backup — copy the current file
  // to accounts.json.bak once, before the first overwrite after a
  // successful load. Best-effort: a failed copy is logged but does not
  // block the save (the old file is still intact at this point).
  // Exception: when the last load recovered FROM the backup, skip the
  // copy once — the main file is damaged, and copying it would
  // destroy the only good backup.
  if STORE_RECOVERED_FROM_BAK.swap(false, Ordering::SeqCst) {
    // Skip this once; the next save writes a fresh .bak from the
    // recovered file.
  } else if !STORE_BAK_WRITTEN_THIS_RUN.swap(true, Ordering::SeqCst) && path.exists() {
    let bak = store_bak_path(path);
    if let Err(err) = fs::copy(path, &bak) {
      eprintln!("[store] could not write accounts.json.bak before first save: {err}");
    }
  }
  // Stack v0.5.26 (E2): compact JSON instead of pretty — the store
  // shrinks ~10-20% (matters once media data URLs are in it).
  let bytes = serde_json::to_vec(store).map_err(|e| crate::ui_strings::tr_fmt("Failed to serialize the config: {}", &[&e.to_string()]))?;
  let tmp_name = format!(
    ".accounts.json.tmp.{}",
    Uuid::new_v4().simple()
  );
  let tmp_path = path.with_file_name(tmp_name);

  {
    let mut file = File::create(&tmp_path).map_err(|e| crate::ui_strings::tr_fmt("Failed to create the temporary config file: {}", &[&e.to_string()]))?;
    file
      .write_all(&bytes)
      .map_err(|e| crate::ui_strings::tr_fmt("Failed to write the temporary config file: {}", &[&e.to_string()]))?;
    file
      .sync_all()
      .map_err(|e| crate::ui_strings::tr_fmt("Failed to sync the temporary config file: {}", &[&e.to_string()]))?;
  }

  fs::rename(&tmp_path, path).map_err(|e| {
    let _ = fs::remove_file(&tmp_path);
    crate::ui_strings::tr_fmt("Failed to atomically replace accounts.json: {}", &[&e.to_string()])
  })?;
  // Stack v0.5.26 (A3): fsync the parent directory after rename, so
  // the new directory entry is durable if the phone dies or loses
  // power right after the save. Best-effort with a loud log: on the
  // filesystems this app runs on (Linux/Android) opening a directory
  // and syncing it works; a failure must not turn every save into an
  // error, but it must be visible in the log.
  if let Some(parent) = path.parent() {
    match File::open(parent).and_then(|dir| dir.sync_all()) {
      Ok(()) => {}
      Err(err) => {
        eprintln!("[store] WARNING: could not fsync config directory after save: {err}");
      }
    }
  }
  Ok(())
}

/// Parse + migrate one store text. Shared by the main file and the
/// `.bak` fallback so both go through exactly the same path.
fn try_load_store_text(raw: &str) -> Result<(AccountsStoreFile, bool), String> {
  let parsed: Value =
    serde_json::from_str(raw).map_err(|_| crate::ui_strings::tr("accounts.json is damaged (invalid JSON)"))?;
  migrate_from_value(parsed)
}

pub fn load_or_migrate_store(path: &Path) -> LoadedAccountsStore {
  // Stack v0.5.26 (A3): drop orphaned tmp files from a previous run
  // that was killed mid-save.
  cleanup_orphan_store_tmp_files(path);

  let failed = |notice: String| -> LoadedAccountsStore {
    // Stack v0.5.26 (A3): a failed load must NOT hand back a default
    // empty store that the next save would write over the original
    // file. Flag it (save_store_atomic refuses while flagged) and
    // tell the user in the startup notice.
    STORE_LOAD_FAILED.store(true, Ordering::SeqCst);
    eprintln!("[store] LOAD FAILED: {notice} — saves are refused until the store is recovered or discarded");
    LoadedAccountsStore {
      store: AccountsStoreFile::default(),
      conflicts: Vec::new(),
      startup_notice: Some(notice),
      load_failed: true,
    }
  };

  if !path.exists() {
    STORE_LOAD_FAILED.store(false, Ordering::SeqCst);
    return LoadedAccountsStore {
      store: AccountsStoreFile::default(),
      conflicts: Vec::new(),
      startup_notice: None,
      load_failed: false,
    };
  }

  let raw = match fs::read_to_string(path) {
    Ok(content) => content,
    Err(err) => {
      // Unreadable main file: try the backup before giving up.
      let bak = store_bak_path(path);
      if let Ok(bak_raw) = fs::read_to_string(&bak) {
        if let Ok((store, migrated)) = try_load_store_text(&bak_raw) {
          eprintln!("[store] accounts.json unreadable ({err}); recovered from accounts.json.bak");
          STORE_RECOVERED_FROM_BAK.store(true, Ordering::SeqCst);
          return finish_loaded_store_with_notice(
            path,
            store,
            migrated,
            Some(
              "accounts.json tidak bisa dibaca, dipulihkan dari backup (accounts.json.bak). Periksa akun & grup Anda.".to_string(),
            ),
          );
        }
      }
      return failed(crate::ui_strings::tr_fmt(
        "Failed to read accounts.json. Returned to the manager page: {}",
        &[&err.to_string()],
      ));
    }
  };

  let (store, migrated) = match try_load_store_text(&raw) {
    Ok(res) => res,
    Err(reason) => {
      // Damaged main file: try the one-generation backup automatically
      // before falling back to an empty store.
      let bak = store_bak_path(path);
      match fs::read_to_string(&bak).ok().and_then(|bak_raw| try_load_store_text(&bak_raw).ok()) {
        Some((bak_store, bak_migrated)) => {
          eprintln!("[store] accounts.json is damaged ({reason}); recovered from accounts.json.bak");
          STORE_RECOVERED_FROM_BAK.store(true, Ordering::SeqCst);
          return finish_loaded_store_with_notice(
            path,
            bak_store,
            bak_migrated,
            Some(
              "accounts.json rusak, dipulihkan dari backup (accounts.json.bak). Periksa akun & grup Anda.".to_string(),
            ),
          );
        }
        None => {
          return failed(crate::ui_strings::tr_fmt(
            "Failed to parse accounts.json ({}). Returned to the manager page.",
            &[&reason],
          ));
        }
      }
    }
  };

  finish_loaded_store(path, store, migrated)
}

/// Shared tail of `load_or_migrate_store`: conflict check, migration
/// re-save, and the success return (which clears the load-failed
/// guard — a good load means saves are safe again).
fn finish_loaded_store(path: &Path, store: AccountsStoreFile, migrated: bool) -> LoadedAccountsStore {
  finish_loaded_store_with_notice(path, store, migrated, None)
}

fn finish_loaded_store_with_notice(
  path: &Path,
  mut store: AccountsStoreFile,
  migrated: bool,
  notice_override: Option<String>,
) -> LoadedAccountsStore {
  // Stack v0.5.60: startup notices follow the stored app language even
  // before the frontend syncs it via set_app_language.
  crate::ui_strings::set_lang(&store.settings.app_language);
  let notice_override = notice_override.map(|n| crate::ui_strings::tr(&n));
  let conflicts = detect_conflicts(&store.accounts);
  if !conflicts.is_empty() {
    store.last_committed = None;
    STORE_LOAD_FAILED.store(false, Ordering::SeqCst);
    return LoadedAccountsStore {
      store,
      conflicts,
      startup_notice: Some(
        notice_override.unwrap_or_else(|| {
          crate::ui_strings::tr("Account UUID ownership conflict detected. Stayed on the manager page for review.")
        }),
      ),
      load_failed: false,
    };
  }

  if migrated {
    if let Err(err) = save_store_atomic(path, &store) {
      return LoadedAccountsStore {
        store,
        conflicts: Vec::new(),
        startup_notice: Some(crate::ui_strings::tr_fmt("Failed to write the migrated legacy Muse config: {}", &[&err.to_string()])),
        load_failed: false,
      };
    }
  }

  STORE_LOAD_FAILED.store(false, Ordering::SeqCst);
  LoadedAccountsStore {
    store,
    conflicts: Vec::new(),
    startup_notice: notice_override,
    load_failed: false,
  }
}

#[cfg(test)]
mod tests {
  use super::migrate_from_value;
  use serde_json::json;

  #[test]
  fn v0558_seed_new_builtin_prompt_templates() {
    use super::{default_prompt_templates_for, seed_new_builtin_prompt_templates, PromptTemplate};
    let existing = vec![
      PromptTemplate {
        id: "builtin-sum".to_string(),
        shortcut: "sum".to_string(),
        title: "Ringkas poin penting".to_string(),
        content: "x".to_string(),
      },
      PromptTemplate {
        id: "user-1".to_string(),
        shortcut: "audit".to_string(),
        title: "Audit versi saya".to_string(),
        content: "punya user".to_string(),
      },
    ];
    let seeded = seed_new_builtin_prompt_templates(existing, "id");
    let shortcuts: Vec<&str> = seeded.iter().map(|t| t.shortcut.as_str()).collect();
    // User's own /audit is kept, never duplicated or overwritten.
    assert_eq!(shortcuts.iter().filter(|s| **s == "audit").count(), 1);
    assert!(seeded.iter().any(|t| t.title == "Audit versi saya"));
    for sc in ["bug", "plan", "compare", "check"] {
      assert!(shortcuts.contains(&sc), "missing /{sc}");
    }
    // Seeding again is a no-op (idempotent).
    let again = seed_new_builtin_prompt_templates(seeded.clone(), "id");
    assert_eq!(again.len(), seeded.len());
    // Fresh defaults carry all nine shortcuts in both languages.
    for lang in ["id", "en"] {
      let defaults = default_prompt_templates_for(lang);
      assert_eq!(defaults.len(), 9, "{lang} defaults");
    }
  }

  #[test]
  fn v0560_builtin_templates_follow_language_user_edits_untouched() {
    use super::{default_prompt_templates_for, migrate_builtin_prompt_templates, PromptTemplate};
    // Untouched ID defaults switch to EN and back.
    let id_defaults = default_prompt_templates_for("id");
    let en = migrate_builtin_prompt_templates(id_defaults.clone(), "en");
    assert_eq!(en, default_prompt_templates_for("en"));
    let back = migrate_builtin_prompt_templates(en, "id");
    assert_eq!(back, id_defaults);
    // Pre-v0.5.60 ID wording is recognised as untouched.
    let old_id = vec![PromptTemplate {
      id: "builtin-tr".to_string(),
      shortcut: "tr".to_string(),
      title: "Terjemahkan ke Indonesia".to_string(),
      content: "Terjemahkan konten berikut ke bahasa Indonesia yang natural dan akurat (jika aslinya sudah bahasa Indonesia, terjemahkan ke bahasa Inggris yang idiomatis), pertahankan istilah teknis:\n".to_string(),
    }];
    let migrated = migrate_builtin_prompt_templates(old_id, "en");
    assert_eq!(migrated[0].title, "Translate EN / ID");
    // User-edited built-in and user templates are never touched.
    let edited = vec![
      PromptTemplate {
        id: "builtin-sum".to_string(),
        shortcut: "sum".to_string(),
        title: "Ringkas versi saya".to_string(),
        content: "isi saya".to_string(),
      },
      PromptTemplate {
        id: "user-9".to_string(),
        shortcut: "mine".to_string(),
        title: "Summarize key points".to_string(),
        content: "Summarize the content above in clear bullet points: key conclusions, key data, and action items:\n".to_string(),
      },
    ];
    let kept = migrate_builtin_prompt_templates(edited.clone(), "en");
    assert_eq!(kept, edited);
  }

  #[test]
  fn migrate_proxy_url_accepts_camel_snake_and_malformed_types() {
    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000001",
          "alias": "camel",
          "proxyUrl": " http://127.0.0.1:7890 "
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000002",
          "alias": "snake",
          "proxy_url": "http://127.0.0.1:8888"
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000003",
          "alias": "null_and_empty",
          "proxyUrl": null,
          "proxy_url": "   "
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000004",
          "alias": "bad_type",
          "proxyUrl": 12345
        }
      ]
    });

    let (store, _) = migrate_from_value(raw).expect("migrate should tolerate malformed proxyUrl");
    assert_eq!(store.accounts.len(), 4);
    assert_eq!(store.accounts[0].proxy_url.as_deref(), Some("http://127.0.0.1:7890"));
    assert_eq!(store.accounts[1].proxy_url.as_deref(), Some("http://127.0.0.1:8888"));
    assert_eq!(store.accounts[2].proxy_url, None);
    assert_eq!(store.accounts[3].proxy_url, None);
    assert!(store.settings.minimize_to_tray);
    assert!(!store.settings.global_shortcut.is_empty());
  }

  #[test]
  fn migrate_custom_providers_settings_and_drops_orphans() {
    let raw = json!({
      "version": 2,
      "customProviders": [
        {
          "id": "custom-abcd1234",
          "name": "Gemini",
          "entryUrl": "https://gemini.google.com/"
        }
      ],
      "lastCommitted": {
        "providerId": "custom-abcd1234",
        "uuid": "00000000-0000-4000-8000-000000000010"
      },
      "settings": {
        "minimizeToTray": false,
        "globalShortcut": "Alt+Space"
      },
      "accounts": [
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000001",
          "alias": "m1"
        },
        {
          "providerId": "custom-abcd1234",
          "uuid": "00000000-0000-4000-8000-000000000010",
          "alias": "gemini1"
        },
        {
          "providerId": "custom-deleted99",
          "uuid": "00000000-0000-4000-8000-000000000011",
          "alias": "orphan"
        }
      ]
    });

    let (store, dirty) = migrate_from_value(raw).expect("custom provider store should migrate cleanly");
    assert!(dirty);
    assert_eq!(store.custom_providers.len(), 1);
    assert_eq!(store.custom_providers[0].id, "custom-abcd1234");
    assert_eq!(
      store.last_committed.as_ref().map(|k| k.provider_id.as_str()),
      Some("custom-abcd1234")
    );
    assert_eq!(store.accounts.len(), 2);
    assert_eq!(store.accounts[0].alias, "m1");
    assert_eq!(store.accounts[1].alias, "gemini1");
    assert!(!store.settings.minimize_to_tray);
    assert_eq!(store.settings.global_shortcut, "Alt+Space");
  }

  #[test]
  fn migrate_category_and_endpoint_survive_loader() {
    // Stack v0.5.73: both manual loaders must read the new fields —
    // a forgotten field silently resets category/endpoint on restart.
    let raw = json!({
      "version": 3,
      "customProviders": [
        {
          "id": "custom-mail1234",
          "name": "TempMail",
          "entryUrl": "https://mail.example.com/",
          "allowedHosts": ["inbox.example.com"],
          "category": "mail"
        },
        {
          "id": "custom-old12345",
          "name": "OldSite",
          "entryUrl": "https://old.example.com/"
        },
        {
          "id": "custom-junk1234",
          "name": "JunkCat",
          "entryUrl": "https://junk.example.com/",
          "kategori": "kerja"
        }
      ],
      "accounts": [
        {
          "providerId": "custom-mail1234",
          "uuid": "00000000-0000-4000-8000-000000000021",
          "alias": "inbox-a",
          "endpointUrl": "https://mail.example.com/inbox?email=a%40x.test&key=SECRET-A"
        },
        {
          "providerId": "custom-mail1234",
          "uuid": "00000000-0000-4000-8000-000000000022",
          "alias": "inbox-b",
          "endpoint_url": "https://inbox.example.com/b?key=SECRET-B"
        },
        {
          "providerId": "custom-mail1234",
          "uuid": "00000000-0000-4000-8000-000000000023",
          "alias": "other-host",
          "endpointUrl": "https://evil.example.net/inbox?key=SECRET-C"
        },
        {
          "providerId": "custom-mail1234",
          "uuid": "00000000-0000-4000-8000-000000000024",
          "alias": "plain-http",
          "endpointUrl": "http://mail.example.com/inbox?key=SECRET-D"
        }
      ]
    });
    let (store, dirty) = migrate_from_value(raw).expect("category store should migrate");
    assert!(dirty, "dropped invalid endpoints mark the store dirty");
    assert_eq!(store.custom_providers[0].category, "mail");
    assert_eq!(store.custom_providers[1].category, "agent", "old record defaults to agent");
    assert_eq!(store.custom_providers[2].category, "agent", "unknown category normalizes to agent");
    assert_eq!(store.accounts.len(), 4);
    assert!(store.accounts[0].endpoint_url.as_deref().unwrap().contains("SECRET-A"));
    assert!(store.accounts[1].endpoint_url.as_deref().unwrap().contains("SECRET-B"));
    assert!(store.accounts[2].endpoint_url.as_deref().unwrap().contains("SECRET-C"), "other-host endpoint kept since v0.5.79");
    assert_eq!(store.accounts[3].endpoint_url, None, "non-HTTPS dropped");
  }

  #[test]
  fn endpoint_validation_and_redaction() {
    use super::{redact_endpoint_url, validate_account_endpoint};
    assert!(validate_account_endpoint("https://mail.example.com/i?key=K").is_ok());
    // v0.5.79: a private link may live on another host (OTP link).
    assert!(validate_account_endpoint("https://otp.example.org/read?email=a%40x.test&key=K").is_ok());
    // Missing scheme is filled in.
    assert_eq!(
      validate_account_endpoint("otp.example.org/read?key=K").unwrap(),
      "https://otp.example.org/read?key=K"
    );
    assert!(validate_account_endpoint("http://mail.example.com/i?key=K").is_err());
    assert!(validate_account_endpoint("https://user:pass@mail.example.com/i").is_err());
    assert!(validate_account_endpoint("").is_err());
    assert!(validate_account_endpoint("https://nodot/i").is_err());
    assert!(validate_account_endpoint("https://mail.example.com/a b").is_err());
    // Redaction keeps scheme+host only — never path/query/key.
    let redacted = redact_endpoint_url("https://mail.example.com/inbox?email=a%40x.test&key=SECRET-A");
    assert_eq!(redacted, "https://mail.example.com/…");
    assert!(!redacted.contains("SECRET"));
    assert_eq!(redact_endpoint_url("not a url"), "…");
    // Validation errors never echo the endpoint value.
    let err = validate_account_endpoint("http://evil.example.net/i?key=SECRET-C").unwrap_err();
    assert!(!err.contains("SECRET"));
  }

  #[test]
  fn site_url_and_allowed_host_normalization() {
    use super::{normalize_allowed_host, normalize_site_url};
    assert_eq!(normalize_site_url("discord.com").unwrap(), "https://discord.com/");
    assert_eq!(normalize_site_url("Discord.com").unwrap(), "https://discord.com/");
    assert_eq!(normalize_site_url("www.discord.com").unwrap(), "https://www.discord.com/");
    assert_eq!(
      normalize_site_url("discord.com/login").unwrap(),
      "https://discord.com/login"
    );
    assert_eq!(
      normalize_site_url("http://discord.com/login").unwrap(),
      "https://discord.com/login"
    );
    assert_eq!(
      normalize_site_url("https://Discord.COM/Login").unwrap(),
      "https://discord.com/Login"
    );
    assert!(normalize_site_url("nodot").is_err());
    assert!(normalize_site_url("disc ord.com").is_err());
    assert!(normalize_site_url("https://user:pass@discord.com/").is_err());
    assert!(normalize_site_url("ftp://discord.com/").is_err());
    assert!(normalize_site_url("").is_err());
    assert_eq!(normalize_allowed_host("login.live.com").as_deref(), Some("login.live.com"));
    assert_eq!(
      normalize_allowed_host("https://Login.Live.com/oauth/authorize").as_deref(),
      Some("login.live.com")
    );
    assert_eq!(normalize_allowed_host(".example.com:8443/x").as_deref(), Some("example.com"));
    assert_eq!(normalize_allowed_host("nodot"), None);
    assert_eq!(normalize_allowed_host("user@example.com"), None);
    assert_eq!(normalize_allowed_host(""), None);
  }

  #[test]
  fn migrate_topics_templates_and_webdav_auto_sync() {
    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "cue",
          "uuid": "00000000-0000-4000-8000-000000000077",
          "alias": "c1",
          "authState": "authenticated"
        }
      ],
      "cueDirectChats": [
        {
          "accountUuid": "00000000-0000-4000-8000-000000000077",
          "activeTopicId": "t-cur",
          "activeTopicTitle": "当前话题",
          "archivedTopics": [
            {
              "id": "t-1",
              "title": "旧话题",
              "updatedAtMs": 1700000000000u64,
              "messages": [
                {
                  "id": "m1",
                  "role": "user",
                  "content": "hello",
                  "createdAtMs": 1700000000000u64,
                  "status": "done"
                }
              ]
            }
          ],
          "messages": []
        }
      ],
      "promptTemplates": [
        {
          "id": "p1",
          "shortcut": "tldr",
          "title": "一句话总结",
          "content": "请总结："
        }
      ],
      "settings": {
        "webdav": {
          "url": "https://dav.example.com/dav/",
          "autoSyncEnabled": true,
          "autoPullOnStartup": false,
          "autoPushIntervalMins": 5,
          "autoIncludeProxy": true,
          "syncPassphrase": "secret"
        }
      }
    });
    let (store, _) = migrate_from_value(raw).expect("migrate topics/templates/webdav");
    assert_eq!(store.cue_direct_chats[0].active_topic_id.as_deref(), Some("t-cur"));
    assert_eq!(store.cue_direct_chats[0].archived_topics.len(), 1);
    assert_eq!(store.prompt_templates.len(), 1);
    assert_eq!(store.prompt_templates[0].shortcut, "tldr");
    assert!(store.settings.webdav.auto_sync_enabled);
    assert!(!store.settings.webdav.auto_pull_on_startup);
    assert_eq!(store.settings.webdav.auto_push_interval_mins, 5);
    assert!(store.settings.webdav.auto_include_proxy);
    assert_eq!(store.settings.webdav.sync_passphrase, "secret");
  }

  #[test]
  fn migrate_cookie_expiry_supports_camel_snake_and_clears_logged_out() {
    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000021",
          "alias": "auth_camel",
          "authState": "authenticated",
          "cookieExpiresAtMs": 1800000000000u64,
          "cookieSessionOnly": false
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000022",
          "alias": "session_snake",
          "auth_state": "authenticated",
          "cookie_session_only": true
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000023",
          "alias": "logged_out_cleared",
          "authState": "logged_out",
          "cookieExpiresAtMs": 1800000000000u64,
          "cookieSessionOnly": true
        }
      ]
    });

    let (store, _) = migrate_from_value(raw).expect("migrate cookie expiry should succeed");
    assert_eq!(store.accounts.len(), 3);
    assert_eq!(store.accounts[0].cookie_expires_at_ms, Some(1_800_000_000_000));
    assert!(!store.accounts[0].cookie_session_only);
    assert_eq!(store.accounts[1].cookie_expires_at_ms, None);
    assert!(store.accounts[1].cookie_session_only);
    assert_eq!(store.accounts[2].cookie_expires_at_ms, None);
    assert!(!store.accounts[2].cookie_session_only);
  }

  #[test]
  fn migrate_group_chats_prunes_orphans_and_recovers_inflight_messages() {
    use super::GroupReplyStatus;

    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000031",
          "alias": "m1",
          "authState": "authenticated"
        }
      ],
      "groupChats": [
        {
          "id": "g1",
          "name": "研究群",
          "members": [
            { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000031" },
            { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000031" },
            { "providerId": "hark", "uuid": "00000000-0000-4000-8000-000000000099" }
          ],
          "sharedContext": "  使用简体中文回答  ",
          "sharedSkills": [
            {
              "id": "sk1",
              "name": "严谨校验",
              "description": "检查边界条件",
              "content": "给出结论前说明前置条件",
              "enabled": true
            }
          ],
          "memberRoles": [
            {
              "member": { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000031" },
              "role": "主架构师"
            },
            {
              "member": { "providerId": "hark", "uuid": "00000000-0000-4000-8000-000000000099" },
              "role": "已移除成员角色"
            }
          ],
          "messages": [
            {
              "id": "m_stream_partial",
              "role": "assistant",
              "senderName": "m1",
              "content": "partial reply",
              "status": "streaming"
            },
            {
              "id": "m_sending_empty",
              "role": "assistant",
              "senderName": "m1",
              "content": "",
              "status": "sending"
            },
            {
              "id": "m_queued_empty",
              "role": "assistant",
              "senderName": "m1",
              "content": "",
              "status": "queued"
            }
          ]
        }
      ]
    });

    let (store, dirty) = migrate_from_value(raw).expect("migrate groupChats should succeed");
    assert!(dirty);
    assert_eq!(store.group_chats.len(), 1);
    let g = &store.group_chats[0];
    assert_eq!(g.members.len(), 1);
    assert_eq!(g.members[0].uuid, "00000000-0000-4000-8000-000000000031");
    assert_eq!(g.shared_context, "使用简体中文回答");
    assert_eq!(g.shared_skills.len(), 1);
    assert_eq!(g.shared_skills[0].name, "严谨校验");
    assert_eq!(g.member_roles.len(), 1);
    assert_eq!(g.member_roles[0].role, "主架构师");
    assert_eq!(g.messages.len(), 3);
    assert_eq!(g.messages[0].status, GroupReplyStatus::Done);
    assert_eq!(g.messages[1].status, GroupReplyStatus::Error);
    assert!(g.messages[1].error.is_some());
    assert_eq!(g.messages[2].status, GroupReplyStatus::Error);
  }

  #[test]
  fn ngobrol_fields_and_relay_auto_survive_loader() {
    use super::GroupWorkflowMode;
    // Explicit Auto (0) + Ngobrol mode + chat limit round-trip.
    let raw = json!({
      "version": 3,
      "accounts": [],
      "groupChats": [
        { "id": "g1", "name": "Ngobrol", "members": [],
          "workflowMode": "ngobrol", "maxRelayHops": 0, "maxChatReplies": 20 },
        { "id": "g2", "name": "Lama", "members": [] },
        { "id": "g3", "name": "Clamp", "members": [], "maxChatReplies": 99 }
      ]
    });
    let (store, _) = migrate_from_value(raw).expect("migrate ngobrol store");
    assert_eq!(store.group_chats[0].workflow_mode, GroupWorkflowMode::Ngobrol);
    assert_eq!(store.group_chats[0].max_relay_hops, 0);
    assert_eq!(store.group_chats[0].max_chat_replies, 20);
    // Old group without the new keys: defaults, no fake change.
    assert_eq!(store.group_chats[1].workflow_mode, GroupWorkflowMode::Parallel);
    assert_eq!(store.group_chats[1].max_chat_replies, 10);
    assert_eq!(store.group_chats[2].max_chat_replies, 30);
    let reserialized = serde_json::to_value(&store).expect("serialize store");
    let (roundtrip, _) = migrate_from_value(reserialized).expect("roundtrip migrate");
    assert_eq!(roundtrip.group_chats[0].workflow_mode, GroupWorkflowMode::Ngobrol);
    assert_eq!(roundtrip.group_chats[0].max_relay_hops, 0);
    assert_eq!(roundtrip.group_chats[0].max_chat_replies, 20);
  }

  #[test]
  fn migrate_external_agents_workflow_and_thread_bindings_roundtrip() {
    use super::{ExternalAgentKind, GroupWorkflowMode};

    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000041",
          "alias": "m1",
          "authState": "authenticated"
        }
      ],
      "externalAgents": [
        {
          "id": "00000000-0000-4000-8000-000000000051",
          "kind": "openai_api",
          "name": "DeepSeek-R",
          "baseUrl": "https://api.deepseek.com/v1",
          "apiKey": "sk-test",
          "model": "deepseek-chat"
        },
        {
          "id": "00000000-0000-4000-8000-000000000052",
          "kind": "local_cli",
          "name": "ClaudeCLI",
          "command": "claude",
          "args": ["-p"],
          "workdir": "/tmp"
        },
        {
          "id": "invalid-id",
          "kind": "local_cli",
          "name": "BadAgent"
        }
      ],
      "groupChats": [
        {
          "id": "g_hybrid",
          "name": "混合协同群",
          "members": [
            { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000041" },
            { "providerId": "api", "uuid": "00000000-0000-4000-8000-000000000051" },
            { "providerId": "cli", "uuid": "00000000-0000-4000-8000-000000000052" }
          ],
          "workflowMode": "review",
          "maxRelayHops": 9,
          "threadBindings": [
            {
              "member": { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000041" },
              "threadUrl": "https://muse.ai/c/thread-123",
              "updatedAtMs": 12345
            },
            {
              "member": { "providerId": "hark", "uuid": "00000000-0000-4000-8000-000000000099" },
              "threadUrl": "https://app.hark.com/chat"
            }
          ],
          "messages": [
            {
              "id": "m1",
              "role": "assistant",
              "sender": { "providerId": "api", "uuid": "00000000-0000-4000-8000-000000000051" },
              "senderName": "DeepSeek-R",
              "content": "review ok",
              "stageLabel": "交叉评审",
              "hopDepth": 1
            }
          ]
        }
      ]
    });

    let (store, dirty) = migrate_from_value(raw).expect("migrate hybrid store should succeed");
    assert!(dirty);
    assert_eq!(store.external_agents.len(), 2);
    assert_eq!(store.external_agents[0].kind, ExternalAgentKind::OpenaiApi);
    assert_eq!(store.external_agents[1].kind, ExternalAgentKind::LocalCli);
    assert_eq!(store.group_chats.len(), 1);
    let g = &store.group_chats[0];
    assert_eq!(g.members.len(), 3);
    assert_eq!(g.workflow_mode, GroupWorkflowMode::Review);
    assert_eq!(g.max_relay_hops, 9); // Stack v0.5.26: was asserting 3
    // against raw "maxRelayHops": 9 — the data always parsed to 9,
    // so the old assertion could never pass (pre-existing failure,
    // confirmed against the v0.5.26-before backup).
    assert_eq!(g.thread_bindings.len(), 1);
    assert_eq!(g.thread_bindings[0].thread_url, "https://muse.ai/c/thread-123");
    assert_eq!(g.messages[0].stage_label.as_deref(), Some("交叉评审"));
    assert_eq!(g.messages[0].hop_depth, 1);

    let reserialized = serde_json::to_value(&store).expect("serialize store");
    let (roundtrip, dirty2) = migrate_from_value(reserialized).expect("roundtrip migrate");
    assert!(!dirty2);
    assert_eq!(roundtrip.external_agents, store.external_agents);
    assert_eq!(roundtrip.group_chats[0].workflow_mode, GroupWorkflowMode::Review);
    assert_eq!(roundtrip.group_chats[0].thread_bindings, g.thread_bindings);
    // Stack v0.5.37: the raw store is version 2 with no
    // autoApprove field — the new default is ON, and there is no
    // migration that turns a stored value on or off.
    assert!(roundtrip.settings.auto_approve);

    let with_auto = serde_json::json!({
      "version": 1,
      "accounts": [],
      "settings": { "minimizeToTray": false, "autoApprove": true }
    });
    let (migrated_auto, _) = migrate_from_value(with_auto).expect("migrate settings with autoApprove");
    assert!(!migrated_auto.settings.minimize_to_tray);
    assert!(migrated_auto.settings.auto_approve);
  }

  #[test]
  fn migrate_auto_approve_defaults_on_and_keeps_explicit_choice() {
    // Stack v0.5.37: the default is ON (explicit user request); the
    // v0.5.19 OFF -> ON migration stays gone. An old store (version
    // 2) with autoApprove explicitly false STAYS false; one with
    // true stays true; one without the key gets the new ON default.
    let old_off = serde_json::json!({
      "version": 2,
      "accounts": [],
      "settings": { "autoApprove": false }
    });
    let (migrated, dirty) = migrate_from_value(old_off).expect("migrate v2 store");
    assert!(dirty);
    assert!(!migrated.settings.auto_approve);
    let old_on = serde_json::json!({
      "version": 2,
      "accounts": [],
      "settings": { "autoApprove": true }
    });
    let (migrated_on, _) = migrate_from_value(old_on).expect("migrate v2 store with bot on");
    assert!(migrated_on.settings.auto_approve);
    let old_missing = serde_json::json!({
      "version": 2,
      "accounts": [],
      "settings": { "minimizeToTray": false }
    });
    let (migrated_missing, _) = migrate_from_value(old_missing).expect("migrate v2 store without key");
    assert!(migrated_missing.settings.auto_approve);
    // A v3 store with the bot off keeps it off on the next load.
    let off_v3 = serde_json::json!({
      "version": 3,
      "accounts": [],
      "settings": { "autoApprove": false }
    });
    let (kept_off, dirty3) = migrate_from_value(off_v3).expect("migrate v3 store");
    assert!(!dirty3);
    assert!(!kept_off.settings.auto_approve);
    // Fresh stores default to on.
    assert!(super::AppSettings::default().auto_approve);
  }

  #[test]
  fn migrate_run_in_background_defaults_on_and_keeps_explicit_choice() {
    // Stack v0.5.70 (tahap 5): old store without the key gets the
    // ON default (pre-0.5.70 behaviour); explicit false/true are
    // honoured as stored, camelCase and snake_case both parse,
    // and the value roundtrips through serialization.
    let missing = serde_json::json!({
      "version": 3,
      "accounts": [],
      "settings": { "autoApprove": true }
    });
    let (migrated, _) = migrate_from_value(missing).expect("migrate store without key");
    assert!(migrated.settings.run_in_background);
    let off = serde_json::json!({
      "version": 3,
      "accounts": [],
      "settings": { "runInBackground": false }
    });
    let (migrated_off, _) = migrate_from_value(off).expect("migrate store toggle off");
    assert!(!migrated_off.settings.run_in_background);
    let off_snake = serde_json::json!({
      "version": 3,
      "accounts": [],
      "settings": { "run_in_background": false }
    });
    let (migrated_snake, _) =
      migrate_from_value(off_snake).expect("migrate store toggle off snake_case");
    assert!(!migrated_snake.settings.run_in_background);
    let on = serde_json::json!({
      "version": 3,
      "accounts": [],
      "settings": { "runInBackground": true }
    });
    let (migrated_on, _) = migrate_from_value(on).expect("migrate store toggle on");
    assert!(migrated_on.settings.run_in_background);
    let reserialized = serde_json::to_value(&migrated_off).expect("serialize store");
    assert_eq!(
      reserialized["settings"]["runInBackground"],
      serde_json::json!(false)
    );
    let (roundtrip, _) = migrate_from_value(reserialized).expect("roundtrip migrate");
    assert!(!roundtrip.settings.run_in_background);
    assert!(super::AppSettings::default().run_in_background);
  }

  #[test]
  fn migrate_lightweight_chat_and_multi_provider_direct_chats() {
    let raw = json!({
      "version": 2,
      "accounts": [
        {
          "providerId": "cue",
          "uuid": "00000000-0000-4000-8000-000000000061",
          "alias": "c1",
          "authState": "authenticated"
        },
        {
          "providerId": "hark",
          "uuid": "00000000-0000-4000-8000-000000000062",
          "alias": "h1",
          "authState": "authenticated",
          "lightweightChat": true
        },
        {
          "providerId": "muse",
          "uuid": "00000000-0000-4000-8000-000000000063",
          "alias": "m1",
          "authState": "authenticated",
          "lightweight_chat": true
        }
      ],
      "cueDirectChats": [
        {
          "accountUuid": "00000000-0000-4000-8000-000000000061",
          "messages": []
        },
        {
          "providerId": "hark",
          "accountUuid": "00000000-0000-4000-8000-000000000062",
          "threadUrl": "https://app.hark.com/chat/1",
          "messages": []
        },
        {
          "providerId": "muse",
          "accountUuid": "00000000-0000-4000-8000-000000000099",
          "messages": []
        }
      ]
    });

    let (store, _) = migrate_from_value(raw).expect("migrate lightweight direct chats");
    assert!(!store.accounts[0].lightweight_chat);
    assert!(store.accounts[1].lightweight_chat);
    assert!(store.accounts[2].lightweight_chat);
    assert_eq!(store.cue_direct_chats.len(), 2);
    assert_eq!(store.cue_direct_chats[0].provider_id, None);
    assert_eq!(
      store.cue_direct_chats[1].provider_id,
      Some(crate::providers::ProviderId::hark())
    );
  }

  #[test]
  fn migrate_notification_settings_defaults_and_preserves_overrides() {
    let legacy = json!({
      "version": 2,
      "accounts": [],
      "settings": { "minimizeToTray": true }
    });
    let (migrated, _) = migrate_from_value(legacy).expect("migrate legacy settings");
    assert!(migrated.settings.reply_notification_enabled);
    assert_eq!(migrated.settings.ui_zoom_percent, 100);
    assert!(migrated.settings.reply_sound_enabled);
    assert_eq!(migrated.settings.reply_sound_preset, "crystal");
    assert_eq!(migrated.settings.reply_sound_volume, 85);
    assert!(migrated.settings.reply_sound_custom_name.is_none());
    assert!(migrated.settings.reply_sound_custom_data_url.is_none());
    assert!(!migrated.settings.notify_only_when_background);

    let custom = json!({
      "version": 2,
      "accounts": [],
      "settings": {
        "uiZoomPercent": 85,
        "replyNotificationEnabled": false,
        "replySoundEnabled": false,
        "replySoundPreset": "marimba",
        "replySoundVolume": 95,
        "replySoundCustomName": "ding.wav",
        "replySoundCustomDataUrl": "data:audio/wav;base64,AAAA",
        "notifyOnlyWhenBackground": true
      }
    });
    let (migrated_custom, _) = migrate_from_value(custom).expect("migrate custom notification settings");
    assert!(!migrated_custom.settings.reply_notification_enabled);
    assert_eq!(migrated_custom.settings.ui_zoom_percent, 85);
    assert!(!migrated_custom.settings.reply_sound_enabled);
    assert_eq!(migrated_custom.settings.reply_sound_preset, "marimba");
    assert_eq!(migrated_custom.settings.reply_sound_volume, 95);
    assert_eq!(migrated_custom.settings.reply_sound_custom_name.as_deref(), Some("ding.wav"));
    assert_eq!(
      migrated_custom.settings.reply_sound_custom_data_url.as_deref(),
      Some("data:audio/wav;base64,AAAA")
    );
    assert!(migrated_custom.settings.notify_only_when_background);

    let invalid_preset = json!({
      "version": 2,
      "accounts": [],
      "settings": {
        "replySoundPreset": "unknown-tone"
      }
    });
    let (migrated_invalid, _) = migrate_from_value(invalid_preset).expect("migrate invalid preset");
    assert_eq!(migrated_invalid.settings.reply_sound_preset, "crystal");

    let zoom_clamp = json!({
      "version": 2,
      "accounts": [],
      "settings": { "uiZoomPercent": 40 }
    });
    let (migrated_low, _) = migrate_from_value(zoom_clamp).expect("migrate low zoom");
    assert_eq!(migrated_low.settings.ui_zoom_percent, 70);
    let zoom_high = json!({
      "version": 2,
      "accounts": [],
      "settings": { "uiZoomPercent": 220 }
    });
    let (migrated_high, _) = migrate_from_value(zoom_high).expect("migrate high zoom");
    assert_eq!(migrated_high.settings.ui_zoom_percent, 150);
  }

  #[test]
  fn migrate_group_roundtrip_keeps_media_and_settings() {
    // Stack v0.5.26 (A2): a store with media + leader + mute +
    // memory + thread bindings must survive migrate intact — and a
    // second migrate of the re-serialized store must be a no-op.
    let m1 = "00000000-0000-4000-8000-000000000001";
    let m2 = "00000000-0000-4000-8000-000000000002";
    let raw = json!({
      "version": 3,
      "accounts": [
        { "providerId": "muse", "uuid": m1, "alias": "allen" },
        { "providerId": "muse", "uuid": m2, "alias": "miller" }
      ],
      "groupChats": [
        {
          "id": "g1",
          "name": "aselole",
          "members": [
            { "providerId": "muse", "uuid": m1 },
            { "providerId": "muse", "uuid": m2 }
          ],
          "createdAtMs": 1700000000000u64,
          "messages": [
            {
              "id": "msg1",
              "role": "assistant",
              "sender": { "providerId": "muse", "uuid": m1 },
              "senderName": "allen",
              "content": "Ini gambarnya.",
              "createdAtMs": 1700000001000u64,
              "status": "done",
              "media": [
                { "kind": "image", "url": "sandbox://workspace/imagine_media/pic.webp", "name": "pic.webp" }
              ],
              "attachments": [
                { "uploadId": "u1", "name": "doc.pdf", "mimeType": "application/pdf", "size": 123u64 }
              ],
              "remoteId": "remote-1"
            }
          ],
          "memory": "ringkasan ronde",
          "autoMemory": false,
          "mutedMembers": [{ "providerId": "muse", "uuid": m2 }],
          "avatar": "data:image/jpeg;base64,AAA",
          "leader": { "providerId": "muse", "uuid": m1 },
          "summarizers": [
            { "providerId": "muse", "uuid": m2 },
            { "providerId": "muse", "uuid": m1 }
          ],
          "summarizerIndex": 1u64,
          "reviewShortAll": true,
          "useSideChat": false,
          "threadBindings": [
            {
              "member": { "providerId": "muse", "uuid": m1 },
              "threadUrl": "https://muse.ai/c/thread-123",
              "updatedAtMs": 1700000002000u64,
              "contextSent": true,
              "contextHash": 42u64,
              "lastContext": "ctx",
              "lastTurnBaselineSeq": 1366i64,
              "lastTurnSentId": "s1",
              "lastTurnPromptSeq": 1365i64
            }
          ]
        }
      ]
    });
    let (store, dirty) = migrate_from_value(raw).expect("migrate group roundtrip store");
    // Stack v0.5.50 (A4): the first load also stamps `rulesMigrated` on the
    // group (one-shot rules migration), so the store is dirty once.
    assert!(dirty);
    let g = &store.group_chats[0];
    assert!(g.rules.is_empty());
    assert!(g.rules_migrated);
    assert_eq!(g.messages.len(), 1);
    assert_eq!(g.messages[0].media.len(), 1);
    assert_eq!(g.messages[0].media[0].url, "sandbox://workspace/imagine_media/pic.webp");
    assert_eq!(g.messages[0].media[0].name.as_deref(), Some("pic.webp"));
    assert_eq!(g.messages[0].attachments.len(), 1);
    assert_eq!(g.messages[0].attachments[0].upload_id, "u1");
    assert_eq!(g.messages[0].remote_id.as_deref(), Some("remote-1"));
    assert_eq!(g.memory, "ringkasan ronde");
    assert!(!g.auto_memory);
    assert_eq!(g.muted_members.len(), 1);
    assert_eq!(g.muted_members[0].uuid, m2);
    assert_eq!(g.avatar.as_deref(), Some("data:image/jpeg;base64,AAA"));
    assert_eq!(g.leader.as_ref().map(|k| k.uuid.as_str()), Some(m1));
    assert_eq!(g.summarizers.len(), 2);
    assert_eq!(g.summarizer_index, 1);
    assert!(g.review_short_all);
    assert!(!g.use_side_chat);
    assert_eq!(g.thread_bindings.len(), 1);
    let tb = &g.thread_bindings[0];
    assert!(tb.context_sent);
    assert_eq!(tb.context_hash, 42);
    assert_eq!(tb.last_context, "ctx");
    assert_eq!(tb.last_turn_baseline_seq, 1366);
    assert_eq!(tb.last_turn_sent_id, "s1");
    assert_eq!(tb.last_turn_prompt_seq, 1365);

    let reserialized = serde_json::to_value(&store).expect("serialize store");
    let (roundtrip, dirty2) = migrate_from_value(reserialized).expect("roundtrip migrate");
    assert!(!dirty2);
    assert_eq!(roundtrip.group_chats[0], *g);
  }

  // Stack v0.5.50 (A4): the rules migration seeds from shared_context
  // exactly once and never overwrites an explicit value.
  #[test]
  fn migrate_group_rules_seeds_once_and_keeps_explicit() {
    let m1 = "00000000-0000-4000-8000-000000000001";
    let raw = json!({
      "version": 3,
      "accounts": [{ "providerId": "muse", "uuid": m1, "alias": "allen" }],
      "groupChats": [
        {
          "id": "g-legacy",
          "name": "legacy",
          "members": [{ "providerId": "muse", "uuid": m1 }],
          "sharedContext": "ATURAN LAMA: jawab singkat, sertakan sumber."
        },
        {
          "id": "g-explicit",
          "name": "explicit",
          "members": [{ "providerId": "muse", "uuid": m1 }],
          "sharedContext": "latar belakang",
          "rules": "ATURAN BARU: tabel + angka.",
          "rulesMigrated": true
        },
        {
          // The user cleared the rules after the migration: the old
          // shared_context must NOT be copied back on the next load.
          "id": "g-cleared",
          "name": "cleared",
          "members": [{ "providerId": "muse", "uuid": m1 }],
          "sharedContext": "latar belakang lama",
          "rules": "",
          "rulesMigrated": true
        }
      ]
    });
    let (store, dirty) = migrate_from_value(raw).expect("migrate rules store");
    assert!(dirty);
    let legacy = store.group_chats.iter().find(|g| g.id == "g-legacy").unwrap();
    assert_eq!(legacy.rules, "ATURAN LAMA: jawab singkat, sertakan sumber.");
    assert_eq!(legacy.shared_context, "ATURAN LAMA: jawab singkat, sertakan sumber.");
    assert!(legacy.rules_migrated);
    let explicit = store.group_chats.iter().find(|g| g.id == "g-explicit").unwrap();
    assert_eq!(explicit.rules, "ATURAN BARU: tabel + angka.");
    assert_eq!(explicit.shared_context, "latar belakang");
    let cleared = store.group_chats.iter().find(|g| g.id == "g-cleared").unwrap();
    assert!(cleared.rules.is_empty());

    // A second load of the re-serialized store must be a no-op: the flag
    // stops the migration from re-filling a value the user may have cleared.
    let reserialized = serde_json::to_value(&store).expect("serialize store");
    let (roundtrip, dirty2) = migrate_from_value(reserialized).expect("roundtrip migrate");
    assert!(!dirty2);
    let legacy2 = roundtrip.group_chats.iter().find(|g| g.id == "g-legacy").unwrap();
    assert_eq!(legacy2.rules, legacy.rules);
  }

  #[test]
  fn migrate_quarantines_bad_account_entries() {
    // Stack v0.5.26 (A3): one bad account entry must not fail the
    // whole load — the good account survives, the bad ones are
    // skipped and flagged dirty.
    let raw = json!({
      "version": 3,
      "accounts": [
        { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000001", "alias": "good" },
        { "providerId": "nope-unknown", "uuid": "00000000-0000-4000-8000-000000000002", "alias": "bad-provider" },
        { "providerId": "muse", "alias": "no-uuid" },
        "not-an-object"
      ]
    });
    let (store, dirty) = migrate_from_value(raw).expect("migrate must not fail on bad entries");
    assert!(dirty);
    assert_eq!(store.accounts.len(), 1);
    assert_eq!(store.accounts[0].alias, "good");
  }

  #[test]
  fn migrate_parses_proxy_pools_and_templates_per_entry() {
    // Stack v0.5.26 (A3): one bad pool/template entry must not wipe
    // the whole vec.
    let raw = json!({
      "version": 3,
      "accounts": [],
      "proxyPools": [
        { "id": "pool1", "name": "Pool Satu", "proxies": ["http://127.0.0.1:7890"] },
        { "name": "missing-id" }
      ],
      "promptTemplates": [
        { "id": "t1", "shortcut": "custom1", "title": "Custom", "content": "isi" },
        { "shortcut": "missing-fields" }
      ]
    });
    let (store, dirty) = migrate_from_value(raw).expect("migrate pools/templates");
    assert!(dirty);
    assert_eq!(store.proxy_pools.len(), 1);
    assert_eq!(store.proxy_pools[0].id, "pool1");
    assert_eq!(store.prompt_templates.len(), 1);
    assert_eq!(store.prompt_templates[0].shortcut, "custom1");
  }

  #[test]
  fn load_failed_store_refuses_save_and_recovers_from_bak() {
    // Stack v0.5.26 (A3): a damaged accounts.json sets load_failed,
    // refuses saves, and recovers from accounts.json.bak when the
    // backup is good.
    use super::{clear_store_load_failed, load_or_migrate_store, save_store_atomic, store_load_failed};
    struct ClearGuard;
    impl Drop for ClearGuard {
      fn drop(&mut self) {
        clear_store_load_failed();
      }
    }
    let _guard = ClearGuard;
    clear_store_load_failed();

    let dir = std::env::temp_dir().join(format!("maam-store-a3-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("accounts.json");
    let bak = dir.join("accounts.json.bak");

    // Damaged main file, no backup: load fails, save refuses.
    std::fs::write(&path, "{not json").unwrap();
    let loaded = load_or_migrate_store(&path);
    assert!(loaded.load_failed);
    assert!(store_load_failed());
    assert!(loaded.startup_notice.is_some());
    assert!(loaded.store.accounts.is_empty());
    let save_err = save_store_atomic(&path, &loaded.store).expect_err("save must be refused while load_failed");
    assert!(save_err.contains("ditahan") || save_err.contains("gagal dimuat"));
    // The damaged file on disk is untouched by the refused save.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");

    // Good backup: the same damaged main file recovers from .bak.
    std::fs::write(
      &bak,
      r#"{"version":3,"accounts":[{"providerId":"muse","uuid":"00000000-0000-4000-8000-000000000001","alias":"from-bak"}],"settings":{}}"#,
    )
    .unwrap();
    let recovered = load_or_migrate_store(&path);
    assert!(!recovered.load_failed);
    assert!(!store_load_failed());
    assert_eq!(recovered.store.accounts.len(), 1);
    assert_eq!(recovered.store.accounts[0].alias, "from-bak");
    assert!(recovered.startup_notice.is_some());
    // Saves work again after recovery.
    save_store_atomic(&path, &recovered.store).expect("save must work after .bak recovery");
    assert!(std::fs::read_to_string(&path).unwrap().contains("from-bak"));
    // The first save after a .bak recovery must NOT overwrite the
    // good backup with the damaged main file.
    assert!(std::fs::read_to_string(&bak).unwrap().contains("from-bak"));

    // Orphan tmp files are cleaned up at startup.
    std::fs::write(dir.join(".accounts.json.tmp.orphan"), b"x").unwrap();
    let _ = load_or_migrate_store(&path);
    assert!(!dir.join(".accounts.json.tmp.orphan").exists());
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn cache_media_bytes_writes_directly_into_given_media_dir() {
    // Stack v0.5.29 (D1): the 0.5.27/0.5.28 double-join wrote to
    // <cache>/stack-media/stack-media/ while every reader looked in
    // <cache>/stack-media/. The dir passed in already ends in
    // "stack-media" — the file must land directly under it, and no
    // nested stack-media dir may be created.
    use super::{cache_media_bytes, media_cache_file_name};
    let dir = std::env::temp_dir().join("stack-v0529-cache-media-bytes");
    let _ = std::fs::remove_dir_all(&dir);
    let file = cache_media_bytes(&dir, b"x", "a").expect("cache write succeeds");
    assert_eq!(file, media_cache_file_name(b"x", "a"));
    assert!(
      dir.join(&file).is_file(),
      "file must be directly under the given media dir"
    );
    assert!(
      !dir.join("stack-media").exists(),
      "no nested stack-media dir may be created"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn migrate_keeps_cache_file_and_origin_when_file_is_gone() {
    // Stack v0.5.31: a cache file wiped by the OS / "Clear cache" with
    // no data: URL left to rebuild from must NOT lose its name (the old
    // code nulled cache_file at load, making the media unrecoverable);
    // origin_url must survive for repair_media_attachment.
    use super::{migrate_attachment_to_cache, GroupMediaAttachment};
    let dir = std::env::temp_dir().join("stack-v0531-migrate-stale-kept");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut att = GroupMediaAttachment {
      kind: "image".to_string(),
      url: String::new(),
      mime_type: Some("image/png".to_string()),
      name: Some("a.png".to_string()),
      cache_file: Some("deadbeef00000000-a.png".to_string()),
      origin_url: Some("https://example.com/a.png".to_string()),
    };
    assert!(!migrate_attachment_to_cache(&dir, &mut att));
    assert_eq!(att.cache_file.as_deref(), Some("deadbeef00000000-a.png"));
    assert_eq!(att.origin_url.as_deref(), Some("https://example.com/a.png"));
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn migrate_still_rebuilds_from_data_url_when_file_is_gone() {
    // The data: URL path is unchanged: a missing file with a data: URL
    // still on the attachment re-migrates (cache_file renewed, url
    // cleared).
    use super::{migrate_attachment_to_cache, GroupMediaAttachment};
    let dir = std::env::temp_dir().join("stack-v0531-migrate-stale-data");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut att = GroupMediaAttachment {
      kind: "image".to_string(),
      url: "data:image/png;base64,eA==".to_string(),
      mime_type: Some("image/png".to_string()),
      name: Some("a.png".to_string()),
      cache_file: Some("deadbeef00000000-a.png".to_string()),
      origin_url: None,
    };
    assert!(migrate_attachment_to_cache(&dir, &mut att));
    let file = att.cache_file.clone().expect("rebuilt cache_file");
    assert!(dir.join(&file).is_file());
    assert!(att.url.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
  }
}
