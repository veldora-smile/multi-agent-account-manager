// Stack v0.5.62: sync server tahap A (snapshot manual, zero-knowledge).
// Merge v2 terpisah dari apply_sync_bundle lama (union-only, tetap hidup
// untuk LAN/WebDAV/file). Di sini: LWW per kelompok field, tombstone,
// cookie hanya bila lebih baru, anti-kosong, diff dry-run.
//
// Stempel waktu tidak ditanam di tiap record (itu menyentuh semua jalur
// mutasi). Sebagai gantinya perangkat menyimpan baseline hash per
// entitas dari sync terakhir; entitas yang hash-nya berubah sejak
// baseline dianggap diedit "sekarang" saat push/pull, entitas baseline
// yang hilang jadi tombstone. Pertama kali sync: push memberi stempel
// sekarang ke semua (snapshot otoritatif), pull memberi stempel 0 ke
// lokal (perangkat yang bergabung menerima snapshot).

use crate::providers::ProviderId;
use crate::storage::{
  normalize_uuid, validate_external_avatar, AccountKey, AccountRecord, AccountsStoreFile,
  AuthState, CueDirectChatRecord, GroupChatMessage,
  GroupChatRecord, GroupReplyStatus,
};
use crate::sync_bundle::SyncBundlePayload;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const SYNC_V2_SCHEMA: u32 = 2;
pub const MAX_SYNC_V2_BODY_BYTES: usize = 32 * 1024 * 1024;
const TOMBSTONE_KEEP_MS: u64 = 90 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncStamp {
  #[serde(default)]
  pub updated_at_ms: u64,
  #[serde(default)]
  pub device_id: String,
}

impl SyncStamp {
  pub fn new(updated_at_ms: u64, device_id: &str) -> Self {
    Self { updated_at_ms, device_id: device_id.to_string() }
  }
  /// LWW: timestamp menang; seri -> device_id lebih besar menang
  /// (deterministik di semua perangkat).
  pub fn beats(&self, other: &SyncStamp) -> bool {
    (self.updated_at_ms, self.device_id.as_str()) > (other.updated_at_ms, other.device_id.as_str())
  }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMeta {
  #[serde(default)]
  pub stamps: BTreeMap<String, SyncStamp>,
  #[serde(default)]
  pub tombstones: BTreeMap<String, SyncStamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncV2Payload {
  pub schema_version: u32,
  pub exported_at_ms: u64,
  pub device_id: String,
  pub bundle: SyncBundlePayload,
  #[serde(default)]
  pub meta: SyncMeta,
}

/// Keadaan lokal perangkat untuk sync server. Disimpan di file terpisah
/// (sync-server.json di app data), TIDAK masuk snapshot frontend dan
/// TIDAK ikut sync: token perangkat + kunci turunan hanya di perangkat.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncServerLocalState {
  #[serde(default)]
  pub server_url: String,
  #[serde(default)]
  pub device_id: String,
  #[serde(default)]
  pub device_token: String,
  #[serde(default)]
  pub salt_b64: String,
  #[serde(default)]
  pub derived_key_b64: String,
  #[serde(default)]
  pub last_version: u64,
  #[serde(default)]
  pub last_sync_at_ms: u64,
  #[serde(default)]
  pub last_status: String,
  #[serde(default)]
  pub baseline_hashes: BTreeMap<String, String>,
  #[serde(default)]
  pub stamps: BTreeMap<String, SyncStamp>,
  #[serde(default)]
  pub tombstones: BTreeMap<String, SyncStamp>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncServerPublicState {
  pub server_url: String,
  pub paired: bool,
  pub has_key: bool,
  pub last_version: u64,
  pub last_sync_at_ms: u64,
  pub last_status: String,
}

impl SyncServerLocalState {
  pub fn public(&self) -> SyncServerPublicState {
    SyncServerPublicState {
      server_url: self.server_url.clone(),
      paired: !self.device_token.is_empty(),
      has_key: !self.derived_key_b64.is_empty(),
      last_version: self.last_version,
      last_sync_at_ms: self.last_sync_at_ms,
      last_status: self.last_status.clone(),
    }
  }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiffSummary {
  pub new_accounts: usize,
  pub changed_accounts: usize,
  pub deleted_accounts: usize,
  pub new_groups: usize,
  pub changed_groups: usize,
  pub deleted_groups: usize,
  pub new_messages: usize,
  pub cookie_updates: usize,
  pub other_changes: usize,
  pub remote_version: u64,
  pub exported_at_ms: u64,
}

pub fn account_key(provider: &ProviderId, uuid: &str) -> String {
  format!("account:{}:{}", provider.as_str(), uuid.to_ascii_lowercase())
}
pub fn cookie_key(provider: &ProviderId, uuid: &str) -> String {
  format!("cookie:{}:{}", provider.as_str(), uuid.to_ascii_lowercase())
}

fn hash_json<T: Serialize>(value: &T) -> String {
  let bytes = serde_json::to_vec(value).unwrap_or_default();
  let digest = Sha256::digest(&bytes);
  digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Potongan field yang ikut LWW per entitas. Proxy/auth/quota TIDAK
/// ikut: proxy lokal per perangkat (keputusan user), auth/quota keadaan
/// lokal. Avatar + rules ikut (tujuan tahap A).
fn entity_slices(bundle: &SyncBundlePayload) -> BTreeMap<String, String> {
  let mut out = BTreeMap::new();
  for a in &bundle.accounts {
    out.insert(
      account_key(&a.provider_id, &a.uuid),
      hash_json(&(
        &a.alias, a.auto_alias, &a.timezone, &a.avatar_url, a.lightweight_chat,
        &a.cue_agents, &a.active_cue_agent_uid,
      )),
    );
  }
  for (key, specs) in &bundle.account_cookies {
    if let Some((provider, uuid)) = key.split_once(':') {
      if let Some(pid) = ProviderId::parse(provider) {
        out.insert(cookie_key(&pid, uuid), hash_json(specs));
      }
    }
  }
  for e in &bundle.external_agents {
    out.insert(
      format!("external:{}", e.id.to_ascii_lowercase()),
      hash_json(&(
        e.kind, &e.name, &e.base_url, &e.api_key, &e.model, &e.command, &e.args,
        &e.workdir, e.supports_images, &e.avatar, e.context_budget_chars,
      )),
    );
  }
  for g in &bundle.group_chats {
    out.insert(
      format!("group:{}:meta", g.id),
      hash_json(&(&g.name, &g.avatar)),
    );
    out.insert(
      format!("group:{}:config", g.id),
      hash_json(&(
        &g.members, &g.member_roles, &g.shared_context, &g.rules, g.rules_migrated,
        &g.shared_skills, g.workflow_mode, g.max_relay_hops, g.max_chat_replies,
        g.muted, &g.muted_members, &g.leader, &g.summarizers, g.summarizer_index,
        g.review_short_all, g.use_side_chat,
      )),
    );
    out.insert(
      format!("group:{}:memory", g.id),
      hash_json(&(&g.memory, g.auto_memory)),
    );
  }
  for t in &bundle.prompt_templates {
    out.insert(format!("template:{}", t.id), hash_json(t));
  }
  for p in &bundle.custom_providers {
    out.insert(format!("provider:{}", p.id), hash_json(p));
  }
  for d in &bundle.cue_direct_chats {
    let pid = d.provider_id.clone().unwrap_or_else(ProviderId::cue);
    out.insert(
      format!("direct:{}:{}", pid.as_str(), d.account_uuid.to_ascii_lowercase()),
      hash_json(&(&d.thread_url, &d.active_topic_id, &d.active_topic_title)),
    );
  }
  out
}

pub fn payload_from_store(store: &AccountsStoreFile, exported_at_ms: u64) -> SyncBundlePayload {
  let mut accounts = store.accounts.clone();
  for a in &mut accounts {
    // Proxy lokal: tidak pernah masuk snapshot sync server.
    // Stack v0.5.73: endpoint akun (bisa berisi key) juga tidak —
    // perangkat kedua isi ulang manual.
    a.endpoint_url = None;
    a.proxy_url = None;
    a.proxy_pool_id = None;
    a.proxy_pool_node_id = None;
    a.proxy_via_relay = false;
  }
  SyncBundlePayload {
    schema_version: 1,
    exported_at_ms,
    source_platform: crate::platform::current_platform_name().to_string(),
    accounts,
    account_cookies: BTreeMap::new(),
    group_chats: store.group_chats.clone(),
    external_agents: store.external_agents.clone(),
    cue_direct_chats: store.cue_direct_chats.clone(),
    custom_providers: store.custom_providers.clone(),
    prompt_templates: store.prompt_templates.clone(),
  }
}

/// Hitung meta efektif perangkat ini dari baseline. `authoritative`
/// true saat push pertama (semua entitas stempel sekarang), false saat
/// pull (entitas tanpa baseline stempel 0 agar snapshot menang).
pub fn effective_meta(
  bundle: &SyncBundlePayload,
  state: &SyncServerLocalState,
  now: u64,
  authoritative: bool,
) -> (SyncMeta, BTreeMap<String, String>) {
  let hashes = entity_slices(bundle);
  let mut stamps = BTreeMap::new();
  for (key, hash) in &hashes {
    let stamp = match state.baseline_hashes.get(key) {
      Some(base) if base == hash => state
        .stamps
        .get(key)
        .cloned()
        .unwrap_or_else(|| SyncStamp::new(0, &state.device_id)),
      Some(_) => SyncStamp::new(now, &state.device_id),
      None => {
        if authoritative || state.last_version > 0 {
          // Entitas baru sejak sync terakhir (atau push pertama).
          SyncStamp::new(now, &state.device_id)
        } else {
          SyncStamp::new(0, &state.device_id)
        }
      }
    };
    stamps.insert(key.clone(), stamp);
  }
  // Tombstone: entitas baseline yang sekarang hilang.
  let mut tombstones = state.tombstones.clone();
  for key in state.baseline_hashes.keys() {
    if !hashes.contains_key(key) && !key.starts_with("cookie:") {
      // Grup punya 3 kunci; tombstone grup memakai kunci dasar.
      let base = group_base_key(key).unwrap_or_else(|| key.clone());
      tombstones
        .entry(base)
        .or_insert_with(|| SyncStamp::new(now, &state.device_id));
    }
  }
  // Entitas yang hidup lagi membatalkan tombstone-nya.
  tombstones.retain(|key, _| {
    !hashes.contains_key(key)
      && !hashes.keys().any(|k| group_base_key(k).as_deref() == Some(key.as_str()))
  });
  tombstones.retain(|_, s| now.saturating_sub(s.updated_at_ms) <= TOMBSTONE_KEEP_MS);
  (SyncMeta { stamps, tombstones }, hashes)
}

fn group_base_key(key: &str) -> Option<String> {
  let rest = key.strip_prefix("group:")?;
  let (id, _) = rest.rsplit_once(':')?;
  Some(format!("group:{id}"))
}

fn stamp_of<'a>(meta: &'a SyncMeta, key: &str) -> SyncStamp {
  meta.stamps.get(key).cloned().unwrap_or_default()
}

fn normalize_message(mut m: GroupChatMessage) -> GroupChatMessage {
  if matches!(
    m.status,
    GroupReplyStatus::Queued
      | GroupReplyStatus::Sending
      | GroupReplyStatus::Streaming
      | GroupReplyStatus::ConnDown
      | GroupReplyStatus::WaitingApproval
  ) {
    m.stage_label = None;
    m.pending_approval = None;
    m.status = if m.content.trim().is_empty() {
      GroupReplyStatus::Error
    } else {
      GroupReplyStatus::Done
    };
  }
  m
}

fn merge_messages(
  local: Vec<GroupChatMessage>,
  remote: Vec<GroupChatMessage>,
  cap: usize,
) -> (Vec<GroupChatMessage>, usize) {
  let mut by_id: HashMap<String, GroupChatMessage> = HashMap::new();
  let mut added = 0usize;
  for m in local {
    by_id.insert(m.id.clone(), m);
  }
  for m in remote {
    let m = normalize_message(m);
    match by_id.get(&m.id) {
      None => {
        added += 1;
        by_id.insert(m.id.clone(), m);
      }
      Some(existing) => {
        // Isi yang lebih lengkap menang; status final mengalahkan
        // in-flight lokal yang basi.
        let better = m.content.len() > existing.content.len()
          || (existing.status != GroupReplyStatus::Done
            && m.status == GroupReplyStatus::Done
            && !m.content.trim().is_empty());
        if better {
          by_id.insert(m.id.clone(), m);
        }
      }
    }
  }
  let mut msgs: Vec<_> = by_id.into_values().collect();
  msgs.sort_by(|a, b| {
    a.created_at_ms
      .cmp(&b.created_at_ms)
      .then_with(|| a.id.cmp(&b.id))
  });
  if msgs.len() > cap {
    // Buang yang tertua yang sudah final; in-flight dipertahankan.
    // Penjaga anti-kuras: tidak pernah membuang lebih dari len-cap.
    let excess = msgs.len() - cap;
    let mut dropped = 0usize;
    let mut kept = Vec::with_capacity(msgs.len());
    for m in msgs {
      let in_flight = matches!(
        m.status,
        GroupReplyStatus::Queued
          | GroupReplyStatus::Sending
          | GroupReplyStatus::Streaming
          | GroupReplyStatus::ConnDown
          | GroupReplyStatus::WaitingApproval
      );
      if dropped < excess && !in_flight {
        dropped += 1;
      } else {
        kept.push(m);
      }
    }
    msgs = kept;
  }
  (msgs, added)
}

pub struct MergeOutcome {
  pub store: AccountsStoreFile,
  pub meta: SyncMeta,
  pub cookie_keys: Vec<String>,
  pub diff: SyncDiffSummary,
}

/// Merge v2 murni: lokal + meta efektif lokal + payload remote.
/// Tidak menyentuh disk/cookie; pemanggil yang menerapkan.
pub fn merge_v2(
  local: &AccountsStoreFile,
  local_meta: &SyncMeta,
  remote: &SyncV2Payload,
) -> Result<MergeOutcome, String> {
  if remote.schema_version != SYNC_V2_SCHEMA {
    return Err(crate::ui_strings::tr("Sync snapshot version is not supported"));
  }
  let rb = &remote.bundle;
  let rm = &remote.meta;
  // Anti-kosong: snapshot remote kosong tanpa tombstone tidak boleh
  // menimpa lokal yang berisi.
  if rb.accounts.is_empty()
    && rb.group_chats.is_empty()
    && rm.tombstones.is_empty()
    && (!local.accounts.is_empty() || !local.group_chats.is_empty())
  {
    return Err(crate::ui_strings::tr(
      "The server snapshot is empty, so nothing was applied",
    ));
  }

  let mut store = local.clone();
  let mut diff = SyncDiffSummary {
    remote_version: 0,
    exported_at_ms: remote.exported_at_ms,
    ..Default::default()
  };
  let mut merged_stamps: BTreeMap<String, SyncStamp> = BTreeMap::new();
  let mut merged_tombstones: BTreeMap<String, SyncStamp> = BTreeMap::new();
  for (k, v) in local_meta.tombstones.iter().chain(rm.tombstones.iter()) {
    let entry = merged_tombstones.entry(k.clone()).or_insert_with(|| v.clone());
    if v.beats(entry) {
      *entry = v.clone();
    }
  }
  let deleted = |key: &str, local_stamp: &SyncStamp, remote_stamp: Option<&SyncStamp>| -> bool {
    match merged_tombstones.get(key) {
      Some(t) => {
        t.beats(local_stamp)
          && remote_stamp.map(|r| t.beats(r) || t == r).unwrap_or(true)
      }
      None => false,
    }
  };

  // --- Custom providers ---
  for cp in &rb.custom_providers {
    let key = format!("provider:{}", cp.id);
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if deleted(&key, &ls, Some(&rs)) {
      continue;
    }
    if ProviderId::parse(&cp.id).filter(|p| p.is_custom()).is_none()
      || !cp.entry_url.trim().starts_with("https://")
      || cp.name.trim().is_empty()
    {
      continue;
    }
    // Stack v0.5.73: category rides the record; unknown values from
    // a newer/older build normalize to agent, never break the merge.
    let mut cp = cp.clone();
    cp.category = crate::providers::normalize_provider_category(Some(&cp.category));
    let cp = &cp;
    match store.custom_providers.iter_mut().find(|p| p.id == cp.id) {
      Some(existing) => {
        if rs.beats(&ls) && *existing != *cp {
          *existing = cp.clone();
          diff.other_changes += 1;
        }
        merged_stamps.insert(key, if rs.beats(&ls) { rs } else { ls });
      }
      None => {
        if store.custom_providers.len() < 30 {
          store.custom_providers.push(cp.clone());
          diff.other_changes += 1;
        }
        merged_stamps.insert(key, rs);
      }
    }
  }
  store.custom_providers.retain(|p| {
    let key = format!("provider:{}", p.id);
    !deleted(&key, &stamp_of(local_meta, &key), None)
      || rb.custom_providers.iter().any(|r| r.id == p.id)
  });

  // --- Prompt templates ---
  for tpl in &rb.prompt_templates {
    if tpl.id.trim().is_empty() || tpl.shortcut.trim().is_empty() || tpl.title.trim().is_empty() {
      continue;
    }
    let key = format!("template:{}", tpl.id);
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if deleted(&key, &ls, Some(&rs)) {
      continue;
    }
    match store.prompt_templates.iter_mut().find(|t| t.id == tpl.id) {
      Some(existing) => {
        if rs.beats(&ls) && *existing != *tpl {
          *existing = tpl.clone();
          diff.other_changes += 1;
        }
        merged_stamps.insert(key, if rs.beats(&ls) { rs } else { ls });
      }
      None => {
        // Shortcut bentrok beda id: yang lebih baru menang.
        if let Some(clash) = store
          .prompt_templates
          .iter_mut()
          .find(|t| t.shortcut.eq_ignore_ascii_case(&tpl.shortcut))
        {
          let clash_key = format!("template:{}", clash.id);
          if rs.beats(&stamp_of(local_meta, &clash_key)) {
            *clash = tpl.clone();
            diff.other_changes += 1;
          }
        } else {
          store.prompt_templates.push(tpl.clone());
          diff.other_changes += 1;
        }
        merged_stamps.insert(key, rs);
      }
    }
  }
  store.prompt_templates.retain(|t| {
    let key = format!("template:{}", t.id);
    !deleted(&key, &stamp_of(local_meta, &key), None)
      || rb.prompt_templates.iter().any(|r| r.id == t.id)
  });

  // --- Accounts ---
  for incoming in &rb.accounts {
    let Some(uuid) = normalize_uuid(&incoming.uuid) else { continue };
    if crate::providers::resolve_provider(&incoming.provider_id).is_none()
      && !incoming.provider_id.is_custom()
    {
      continue;
    }
    if store
      .accounts
      .iter()
      .any(|a| a.uuid == uuid && a.provider_id != incoming.provider_id)
    {
      continue;
    }
    let key = account_key(&incoming.provider_id, &uuid);
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if deleted(&key, &ls, Some(&rs)) {
      continue;
    }
    match store
      .accounts
      .iter_mut()
      .find(|a| a.provider_id == incoming.provider_id && a.uuid == uuid)
    {
      Some(existing) => {
        if rs.beats(&ls) {
          let before = (
            existing.alias.clone(), existing.avatar_url.clone(), existing.timezone.clone(),
          );
          if !incoming.alias.trim().is_empty() {
            existing.alias = incoming.alias.clone();
            existing.auto_alias = incoming.auto_alias;
          }
          existing.avatar_url = incoming.avatar_url.clone();
          existing.timezone = incoming.timezone.clone();
          existing.lightweight_chat = incoming.lightweight_chat;
          existing.cue_agents = incoming.cue_agents.clone();
          existing.active_cue_agent_uid = incoming.active_cue_agent_uid.clone();
          if before
            != (
              existing.alias.clone(),
              existing.avatar_url.clone(),
              existing.timezone.clone(),
            )
          {
            diff.changed_accounts += 1;
          }
        }
        if incoming.created_at_ms > 0
          && (existing.created_at_ms == 0 || incoming.created_at_ms < existing.created_at_ms)
        {
          existing.created_at_ms = incoming.created_at_ms;
        }
        merged_stamps.insert(key, if rs.beats(&ls) { rs } else { ls });
      }
      None => {
        let mut rec: AccountRecord = incoming.clone();
        rec.uuid = uuid;
        // Stack v0.5.73: endpoint never arrives via sync.
        rec.endpoint_url = None;
        rec.proxy_url = None;
        rec.proxy_pool_id = None;
        rec.proxy_pool_node_id = None;
        rec.proxy_via_relay = false;
        rec.auth_state = AuthState::Unknown;
        rec.quota_text = None;
        rec.quota_percent = None;
        rec.quota_detail = None;
        rec.cookie_expires_at_ms = None;
        rec.cookie_session_only = false;
        if rec.alias.trim().is_empty() {
          rec.alias = format!("Account {}", &rec.uuid[..8]);
          rec.auto_alias = true;
        }
        store.accounts.push(rec);
        diff.new_accounts += 1;
        merged_stamps.insert(key, rs);
      }
    }
  }
  let before_accounts = store.accounts.len();
  store.accounts.retain(|a| {
    let key = account_key(&a.provider_id, &a.uuid);
    !deleted(&key, &stamp_of(local_meta, &key), None)
      || rb
        .accounts
        .iter()
        .any(|r| r.provider_id == a.provider_id && r.uuid.eq_ignore_ascii_case(&a.uuid))
  });
  diff.deleted_accounts = before_accounts - store.accounts.len();

  // --- External agents ---
  for ext in &rb.external_agents {
    let key = format!("external:{}", ext.id.to_ascii_lowercase());
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if deleted(&key, &ls, Some(&rs)) {
      continue;
    }
    let Ok(mut record) = crate::group_transport::normalize_external_agent_input(
      Some(&ext.id),
      ext.kind,
      &ext.name,
      &ext.base_url,
      &ext.api_key,
      &ext.model,
      &ext.command,
      ext.args.clone(),
      ext.workdir.as_deref(),
      Some(ext.created_at_ms),
      ext.supports_images,
      ext.context_budget_chars,
    ) else {
      continue;
    };
    record.avatar = validate_external_avatar(ext.avatar.as_deref());
    match store.external_agents.iter_mut().find(|e| e.id == record.id) {
      Some(existing) => {
        if rs.beats(&ls) {
          record.health_status = existing.health_status.clone();
          record.health_checked_at_ms = existing.health_checked_at_ms;
          record.health_detail = existing.health_detail.clone();
          if *existing != record {
            diff.other_changes += 1;
          }
          *existing = record;
        }
        merged_stamps.insert(key, if rs.beats(&ls) { rs } else { ls });
      }
      None => {
        store.external_agents.push(record);
        diff.other_changes += 1;
        merged_stamps.insert(key, rs);
      }
    }
  }
  store.external_agents.retain(|e| {
    let key = format!("external:{}", e.id.to_ascii_lowercase());
    !deleted(&key, &stamp_of(local_meta, &key), None)
      || rb.external_agents.iter().any(|r| r.id == e.id)
  });

  // --- Groups ---
  let valid_members: HashSet<AccountKey> = store
    .accounts
    .iter()
    .map(|a| AccountKey { provider_id: a.provider_id.clone(), uuid: a.uuid.clone() })
    .chain(store.external_agents.iter().map(|e| e.account_key()))
    .collect();
  let member_valid = |m: &AccountKey| -> bool { valid_members.contains(m) };
  for grp in &rb.group_chats {
    if grp.id.trim().is_empty() || grp.name.trim().is_empty() {
      continue;
    }
    let base = format!("group:{}", grp.id);
    let meta_key = format!("{base}:meta");
    let config_key = format!("{base}:config");
    let memory_key = format!("{base}:memory");
    let newest_remote = [meta_key.as_str(), config_key.as_str(), memory_key.as_str()]
      .iter()
      .map(|k| stamp_of(rm, k))
      .max_by(|a, b| (a.updated_at_ms, &a.device_id).cmp(&(b.updated_at_ms, &b.device_id)))
      .unwrap_or_default();
    let newest_local = [meta_key.as_str(), config_key.as_str(), memory_key.as_str()]
      .iter()
      .map(|k| stamp_of(local_meta, k))
      .max_by(|a, b| (a.updated_at_ms, &a.device_id).cmp(&(b.updated_at_ms, &b.device_id)))
      .unwrap_or_default();
    if deleted(&base, &newest_local, Some(&newest_remote)) {
      continue;
    }
    let mut incoming = grp.clone();
    if incoming.avatar.as_ref().map(|a| a.len()).unwrap_or(0) > 1024 * 1024 {
      incoming.avatar = None;
    }
    match store.group_chats.iter_mut().find(|g| g.id == grp.id) {
      Some(existing) => {
        let mut changed = false;
        let (rms, lms) = (stamp_of(rm, &meta_key), stamp_of(local_meta, &meta_key));
        if rms.beats(&lms) {
          if existing.name != incoming.name || existing.avatar != incoming.avatar {
            changed = true;
          }
          existing.name = incoming.name.clone();
          existing.avatar = incoming.avatar.clone();
        }
        merged_stamps.insert(meta_key, if rms.beats(&lms) { rms } else { lms });
        let (rcs, lcs) = (stamp_of(rm, &config_key), stamp_of(local_meta, &config_key));
        if rcs.beats(&lcs) {
          let mut members = incoming.members.clone();
          members.retain(|m| member_valid(m));
          if existing.members != members
            || existing.rules != incoming.rules
            || existing.workflow_mode != incoming.workflow_mode
            || existing.leader != incoming.leader
          {
            changed = true;
          }
          existing.members = members;
          existing.member_roles = incoming
            .member_roles
            .iter()
            .filter(|r| member_valid(&r.member))
            .cloned()
            .collect();
          existing.shared_context = incoming.shared_context.clone();
          existing.rules = incoming.rules.clone();
          existing.rules_migrated = incoming.rules_migrated;
          existing.shared_skills = incoming.shared_skills.clone();
          existing.workflow_mode = incoming.workflow_mode;
          existing.max_relay_hops = incoming.max_relay_hops;
          existing.max_chat_replies = incoming.max_chat_replies;
          existing.muted = incoming.muted;
          existing.muted_members = incoming.muted_members.clone();
          existing.leader = incoming.leader.clone();
          existing.summarizers = incoming.summarizers.clone();
          existing.summarizer_index = incoming.summarizer_index;
          existing.review_short_all = incoming.review_short_all;
          existing.use_side_chat = incoming.use_side_chat;
        }
        merged_stamps.insert(config_key, if rcs.beats(&lcs) { rcs } else { lcs });
        let (rmem, lmem) = (stamp_of(rm, &memory_key), stamp_of(local_meta, &memory_key));
        if rmem.beats(&lmem) {
          if existing.memory != incoming.memory {
            changed = true;
          }
          existing.memory = incoming.memory.clone();
          existing.auto_memory = incoming.auto_memory;
        }
        merged_stamps.insert(memory_key, if rmem.beats(&lmem) { rmem } else { lmem });
        // Thread bindings: lokal menang (sesi side chat per perangkat),
        // yang belum ada ditambah.
        for tb in incoming.thread_bindings {
          if !existing.thread_bindings.iter().any(|t| t.member == tb.member) {
            existing.thread_bindings.push(tb);
          }
        }
        let local_msgs = std::mem::take(&mut existing.messages);
        let (merged, added) = merge_messages(local_msgs, incoming.messages, 120);
        existing.messages = merged;
        diff.new_messages += added;
        if changed {
          diff.changed_groups += 1;
        }
      }
      None => {
        incoming.members.retain(|m| member_valid(m));
        if incoming.members.is_empty() {
          continue;
        }
        incoming.member_roles.retain(|r| member_valid(&r.member));
        let (merged, added) = merge_messages(Vec::new(), incoming.messages.clone(), 120);
        incoming.messages = merged;
        diff.new_messages += added;
        store.group_chats.push(incoming);
        diff.new_groups += 1;
        for k in [meta_key, config_key, memory_key] {
          merged_stamps.insert(k.clone(), stamp_of(rm, &k));
        }
      }
    }
  }
  let before_groups = store.group_chats.len();
  store.group_chats.retain(|g| {
    let base = format!("group:{}", g.id);
    let newest_local = ["meta", "config", "memory"]
      .iter()
      .map(|s| stamp_of(local_meta, &format!("{base}:{s}")))
      .max_by(|a, b| (a.updated_at_ms, &a.device_id).cmp(&(b.updated_at_ms, &b.device_id)))
      .unwrap_or_default();
    !deleted(&base, &newest_local, None) || rb.group_chats.iter().any(|r| r.id == g.id)
  });
  diff.deleted_groups = before_groups - store.group_chats.len();
  // Member yang akunnya terhapus tombstone dikeluarkan dari grup.
  let valid_keys: HashSet<AccountKey> = store
    .accounts
    .iter()
    .map(|a| AccountKey { provider_id: a.provider_id.clone(), uuid: a.uuid.clone() })
    .chain(store.external_agents.iter().map(|e| e.account_key()))
    .collect();
  for g in &mut store.group_chats {
    g.members.retain(|m| valid_keys.contains(m));
    g.member_roles.retain(|r| valid_keys.contains(&r.member));
    if let Some(leader) = &g.leader {
      if !valid_keys.contains(leader) {
        g.leader = None;
      }
    }
  }

  // --- Direct chats ---
  for dc in &rb.cue_direct_chats {
    let Some(uuid) = normalize_uuid(&dc.account_uuid) else { continue };
    let pid = dc.provider_id.clone().unwrap_or_else(ProviderId::cue);
    let owner = AccountKey { provider_id: pid.clone(), uuid: uuid.clone() };
    if !valid_keys.contains(&owner) {
      continue;
    }
    let key = format!("direct:{}:{}", pid.as_str(), uuid);
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if deleted(&key, &ls, Some(&rs)) {
      continue;
    }
    let mut incoming: CueDirectChatRecord = dc.clone();
    incoming.account_uuid = uuid.clone();
    incoming.provider_id = if pid.is_cue() { None } else { Some(pid.clone()) };
    match store.cue_direct_chats.iter_mut().find(|c| {
      c.provider_id.as_ref().unwrap_or(&ProviderId::cue()) == &pid && c.account_uuid == uuid
    }) {
      Some(existing) => {
        if rs.beats(&ls) {
          existing.thread_url = incoming.thread_url.clone();
          existing.active_topic_id = incoming.active_topic_id.clone();
          existing.active_topic_title = incoming.active_topic_title.clone();
          existing.last_remote_event_id = incoming.last_remote_event_id.clone();
        }
        for topic in incoming.archived_topics {
          if !existing.archived_topics.iter().any(|t| t.id == topic.id) {
            existing.archived_topics.push(topic);
          }
        }
        existing.archived_topics.truncate(30);
        let local_msgs = std::mem::take(&mut existing.messages);
        let (merged, added) = merge_messages(local_msgs, incoming.messages, 80);
        existing.messages = merged;
        diff.new_messages += added;
        merged_stamps.insert(key, if rs.beats(&ls) { rs } else { ls });
      }
      None => {
        let (merged, added) = merge_messages(Vec::new(), incoming.messages.clone(), 80);
        incoming.messages = merged;
        diff.new_messages += added;
        store.cue_direct_chats.push(incoming);
        merged_stamps.insert(key, rs);
      }
    }
  }
  store.cue_direct_chats.retain(|c| {
    let pid = c.provider_id.clone().unwrap_or_else(ProviderId::cue);
    let key = format!("direct:{}:{}", pid.as_str(), c.account_uuid.to_ascii_lowercase());
    valid_keys.contains(&AccountKey { provider_id: pid, uuid: c.account_uuid.clone() })
      && (!deleted(&key, &stamp_of(local_meta, &key), None)
        || rb.cue_direct_chats.iter().any(|r| r.account_uuid == c.account_uuid))
  });

  // Stempel lokal entitas yang tidak ada di remote dipertahankan.
  for (k, v) in &local_meta.stamps {
    merged_stamps.entry(k.clone()).or_insert_with(|| v.clone());
  }
  // Tombstone yang kalah dari entitas hidup dibuang.
  let alive: HashSet<String> = entity_slices(&payload_from_store(&store, 0))
    .keys()
    .cloned()
    .collect();
  merged_tombstones.retain(|key, t| {
    let entity_stamp = merged_stamps.get(key).cloned().unwrap_or_default();
    !(alive.contains(key) && entity_stamp.beats(t))
      && !alive
        .iter()
        .any(|k| group_base_key(k).as_deref() == Some(key.as_str())
          && merged_stamps.get(k).map(|s| s.beats(t)).unwrap_or(false))
  });

  // --- Cookies: hanya bila stempel remote lebih baru ---
  let mut cookie_keys = Vec::new();
  for (raw_key, specs) in &rb.account_cookies {
    if specs.is_empty() {
      continue;
    }
    let Some((provider, uuid)) = raw_key.split_once(':') else { continue };
    let Some(pid) = ProviderId::parse(provider) else { continue };
    let Some(uuid) = normalize_uuid(uuid) else { continue };
    if !store.accounts.iter().any(|a| a.provider_id == pid && a.uuid == uuid) {
      continue;
    }
    let key = cookie_key(&pid, &uuid);
    let rs = stamp_of(rm, &key);
    let ls = stamp_of(local_meta, &key);
    if rs.beats(&ls) {
      cookie_keys.push(format!("{}:{}", pid.as_str(), uuid));
      merged_stamps.insert(key, rs);
    } else {
      merged_stamps.insert(key, ls);
    }
  }
  diff.cookie_updates = cookie_keys.len();

  // Anti-kosong hasil akhir.
  if (!local.accounts.is_empty() && store.accounts.is_empty())
    || (!local.group_chats.is_empty() && store.group_chats.is_empty())
  {
    // Hanya sah bila tombstone menjelaskan semua penghapusan.
    let explained = diff.deleted_accounts + diff.deleted_groups > 0
      && merged_tombstones.len() >= diff.deleted_accounts + diff.deleted_groups;
    if !explained {
      return Err(crate::ui_strings::tr(
        "Sync would empty local data, so nothing was applied",
      ));
    }
  }

  Ok(MergeOutcome {
    store,
    meta: SyncMeta { stamps: merged_stamps, tombstones: merged_tombstones },
    cookie_keys,
    diff,
  })
}

/// Baseline sesudah push/pull berhasil: hash keadaan akhir + stempel.
pub fn baseline_after(
  bundle: &SyncBundlePayload,
  meta: &SyncMeta,
) -> (BTreeMap<String, String>, BTreeMap<String, SyncStamp>) {
  (entity_slices(bundle), meta.stamps.clone())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::platform::ImportedCookieSpec;
  use crate::storage::{AuthState, GroupWorkflowMode};

  fn account(uuid: &str, alias: &str) -> AccountRecord {
    AccountRecord {
      provider_id: ProviderId::muse(),
      uuid: uuid.to_string(),
      alias: alias.to_string(),
      created_at_ms: 1,
      auto_alias: false,
      proxy_url: None,
      proxy_via_relay: false,
      proxy_pool_id: None,
      proxy_pool_node_id: None,
      timezone: None,
      avatar_url: None,
      quota_text: None,
      quota_percent: None,
      quota_detail: None,
      auth_state: AuthState::Unknown,
      cookie_expires_at_ms: None,
      cookie_session_only: false,
      lightweight_chat: false,
      cue_agents: Vec::new(),
      active_cue_agent_uid: None,
      endpoint_url: None,
    }
  }

  fn group(id: &str, name: &str, member: &AccountRecord) -> GroupChatRecord {
    GroupChatRecord {
      id: id.to_string(),
      name: name.to_string(),
      members: vec![AccountKey {
        provider_id: member.provider_id.clone(),
        uuid: member.uuid.clone(),
      }],
      created_at_ms: 1,
      messages: Vec::new(),
      shared_context: String::new(),
      rules: String::new(),
      rules_migrated: true,
      memory: String::new(),
      auto_memory: true,
      shared_skills: Vec::new(),
      member_roles: Vec::new(),
      workflow_mode: GroupWorkflowMode::Parallel,
      max_relay_hops: 0,
      max_chat_replies: 10,
      muted: false,
      muted_members: Vec::new(),
      avatar: None,
      leader: None,
      summarizers: Vec::new(),
      summarizer_index: 0,
      review_short_all: false,
      use_side_chat: true,
      thread_bindings: Vec::new(),
    }
  }

  fn payload(store: &AccountsStoreFile, meta: SyncMeta) -> SyncV2Payload {
    SyncV2Payload {
      schema_version: SYNC_V2_SCHEMA,
      exported_at_ms: 100,
      device_id: "dev-b".to_string(),
      bundle: payload_from_store(store, 100),
      meta,
    }
  }

  fn meta_all(store: &AccountsStoreFile, ts: u64, device: &str) -> SyncMeta {
    let bundle = payload_from_store(store, ts);
    let stamps = entity_slices(&bundle)
      .keys()
      .map(|k| (k.clone(), SyncStamp::new(ts, device)))
      .collect();
    SyncMeta { stamps, tombstones: BTreeMap::new() }
  }

  #[test]
  fn edit_and_rules_spread_delete_spreads() {
    let acc = account("11111111-1111-4111-8111-111111111111", "a@x");
    let mut local = AccountsStoreFile::default();
    local.accounts = vec![acc.clone()];
    local.group_chats = vec![group("g1", "Lama", &acc), group("g2", "Hapus", &acc)];
    let local_meta = meta_all(&local, 10, "dev-a");

    let mut remote_store = local.clone();
    remote_store.group_chats[0].name = "Baru".to_string();
    remote_store.group_chats[0].rules = "aturan baru".to_string();
    remote_store.group_chats.retain(|g| g.id != "g2");
    let mut remote_meta = meta_all(&remote_store, 20, "dev-b");
    remote_meta.tombstones.insert(
      "group:g2".to_string(),
      SyncStamp::new(20, "dev-b"),
    );
    let out = merge_v2(&local, &local_meta, &payload(&remote_store, remote_meta)).unwrap();
    assert_eq!(out.store.group_chats.len(), 1);
    assert_eq!(out.store.group_chats[0].name, "Baru");
    assert_eq!(out.store.group_chats[0].rules, "aturan baru");
    assert_eq!(out.diff.deleted_groups, 1);
    // Idempoten: apply lagi tidak berubah.
    let remote2 = payload(&remote_store, meta_all(&remote_store, 20, "dev-b"));
    let out2 = merge_v2(&out.store, &out.meta, &remote2).unwrap();
    assert_eq!(out2.store.group_chats.len(), 1);
    assert_eq!(out2.diff.new_messages, 0);
  }

  #[test]
  fn old_cookie_does_not_overwrite_newer_local() {
    let acc = account("11111111-1111-4111-8111-111111111111", "a@x");
    let mut local = AccountsStoreFile::default();
    local.accounts = vec![acc];
    let mut local_meta = meta_all(&local, 10, "dev-a");
    local_meta.stamps.insert(
      cookie_key(&ProviderId::muse(), "11111111-1111-4111-8111-111111111111"),
      SyncStamp::new(50, "dev-a"),
    );
    let mut remote = payload(&local, meta_all(&local, 20, "dev-b"));
    remote.bundle.account_cookies.insert(
      "muse:11111111-1111-4111-8111-111111111111".to_string(),
      vec![ImportedCookieSpec {
        name: "sid".to_string(),
        value: "lama".to_string(),
        domain: ".muse.ai".to_string(),
        path: "/".to_string(),
        secure: true,
        http_only: true,
        same_site: None,
        max_age_secs: None,
      }],
    );
    remote.meta.stamps.insert(
      cookie_key(&ProviderId::muse(), "11111111-1111-4111-8111-111111111111"),
      SyncStamp::new(20, "dev-b"),
    );
    let out = merge_v2(&local, &local_meta, &remote).unwrap();
    assert!(out.cookie_keys.is_empty());
    // Cookie lebih baru diterapkan.
    remote.meta.stamps.insert(
      cookie_key(&ProviderId::muse(), "11111111-1111-4111-8111-111111111111"),
      SyncStamp::new(60, "dev-b"),
    );
    let out = merge_v2(&local, &local_meta, &remote).unwrap();
    assert_eq!(out.cookie_keys.len(), 1);
  }

  #[test]
  fn category_syncs_but_endpoint_never_does() {
    // Stack v0.5.73: category rides the custom-provider record;
    // the per-account endpoint (may carry a key) is stripped on
    // export and never applied on merge — a local endpoint survives
    // a merge untouched.
    use crate::storage::CustomProviderRecord;
    let site = CustomProviderRecord {
      id: "custom-mail1234".to_string(),
      name: "TempMail".to_string(),
      short_name: "Mail".to_string(),
      entry_url: "https://mail.example.com/".to_string(),
      allowed_hosts: Vec::new(),
      created_at_ms: 1,
      category: "mail".to_string(),
    };
    let mut acc = account("11111111-1111-4111-8111-111111111111", "inbox-a");
    acc.provider_id = ProviderId::parse("custom-mail1234").unwrap();
    acc.endpoint_url = Some("https://mail.example.com/i?key=SECRET-A".to_string());

    let mut local = AccountsStoreFile::default();
    local.custom_providers = vec![site.clone()];
    local.accounts = vec![acc.clone()];
    let exported = payload_from_store(&local, 10);
    assert_eq!(exported.custom_providers[0].category, "mail");
    assert_eq!(exported.accounts[0].endpoint_url, None, "endpoint stripped from sync payload");

    // Remote recategorizes the site and (hand-made bundle) tries to
    // smuggle an endpoint in: category spreads, endpoint does not,
    // and the local endpoint is preserved.
    let mut remote_store = local.clone();
    remote_store.custom_providers[0].category = "social".to_string();
    let mut remote = payload(&remote_store, meta_all(&remote_store, 20, "dev-b"));
    remote.bundle.accounts[0].endpoint_url =
      Some("https://mail.example.com/i?key=SECRET-REMOTE".to_string());
    let out = merge_v2(&local, &meta_all(&local, 10, "dev-a"), &remote).unwrap();
    assert_eq!(out.store.custom_providers[0].category, "social");
    assert_eq!(
      out.store.accounts[0].endpoint_url.as_deref(),
      Some("https://mail.example.com/i?key=SECRET-A"),
      "local endpoint preserved, remote one ignored"
    );

    // A brand-new account arriving via sync gets no endpoint.
    let empty_local = AccountsStoreFile::default();
    let out = merge_v2(
      &empty_local,
      &SyncMeta::default(),
      &remote,
    )
    .unwrap();
    assert_eq!(out.store.accounts.len(), 1);
    assert_eq!(out.store.accounts[0].endpoint_url, None);
    assert_eq!(out.store.custom_providers[0].category, "social");
  }

  #[test]
  fn empty_remote_never_empties_local() {
    let acc = account("11111111-1111-4111-8111-111111111111", "a@x");
    let mut local = AccountsStoreFile::default();
    local.accounts = vec![acc];
    let empty = AccountsStoreFile::default();
    let err = merge_v2(
      &local,
      &meta_all(&local, 10, "dev-a"),
      &payload(&empty, SyncMeta::default()),
    )
    .err()
    .unwrap();
    assert!(err.contains("empty") || err.contains("kosong"));
  }

  #[test]
  fn effective_meta_detects_edit_and_delete_from_baseline() {
    let acc = account("11111111-1111-4111-8111-111111111111", "a@x");
    let mut store = AccountsStoreFile::default();
    store.accounts = vec![acc.clone()];
    store.group_chats = vec![group("g1", "Satu", &acc)];
    let bundle = payload_from_store(&store, 10);
    let (meta, hashes) = effective_meta(
      &bundle,
      &SyncServerLocalState {
        device_id: "dev-a".to_string(),
        last_version: 1,
        ..Default::default()
      },
      10,
      true,
    );
    let state = SyncServerLocalState {
      device_id: "dev-a".to_string(),
      last_version: 1,
      baseline_hashes: hashes,
      stamps: meta.stamps,
      ..Default::default()
    };
    // Edit nama + hapus grup.
    store.group_chats.clear();
    store.accounts[0].alias = "baru@x".to_string();
    let bundle2 = payload_from_store(&store, 30);
    let (meta2, _) = effective_meta(&bundle2, &state, 30, false);
    assert_eq!(
      meta2.stamps[&account_key(&ProviderId::muse(), &acc.uuid)].updated_at_ms,
      30
    );
    assert!(meta2.tombstones.contains_key("group:g1"));
  }
}
