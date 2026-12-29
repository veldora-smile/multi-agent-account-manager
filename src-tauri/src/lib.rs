mod diag_log;
mod group_prompts;
mod group_transport;
mod ngobrol;
mod platform;
mod protocol_client;
mod protocol_cue;
mod protocol_dot;
mod protocol_hark;
mod protocol_muse;
mod protocol_xiaodou;
mod providers;
mod proxy_bridge;
mod session_manager;
mod singbox_sidecar;
mod site_adapters;
mod storage;
mod sync_bundle;
mod sync_v2;
mod ui_strings;
mod updater;

use platform::ProxyTestResult;
use session_manager::{
  ImportSyncBundleResponse, ManagerSnapshot, ScanQrResult, SessionManager,
  UpsertExternalAgentResult, APP_TITLE,
};
use site_adapters::SiteAdaptersSnapshot;
use storage::{
  AccountKey, ExternalAgentKind, GroupMemberRole, GroupSharedSkill, GroupWorkflowMode,
  SubscriptionNode,
};
use sync_bundle::{
  ExportSyncBundleResponse, LanSyncShareInfo, WebDavPushResult, WebDavTestResult,
};
#[cfg(desktop)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use updater::UpdateCheckResult;

#[cfg(desktop)]
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(desktop)]
struct TrayItems {
  toggle: tauri::menu::MenuItem<tauri::Wry>,
  quit: tauri::menu::MenuItem<tauri::Wry>,
}

#[tauri::command]
async fn get_manager_state(mgr: State<'_, Arc<SessionManager>>) -> Result<ManagerSnapshot, String> {
  Ok(mgr.get_snapshot().await)
}

#[tauri::command]
async fn select_provider(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
) -> Result<ManagerSnapshot, String> {
  mgr.select_provider(&app, &provider_id).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn add_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
  alias: String,
  proxy_url: Option<String>,
  timezone: Option<String>,
  raw_cookies: Option<String>,
  proxy_pool_id: Option<String>,
  proxy_pool_node_id: Option<String>,
  proxy_via_relay: Option<bool>,
  endpoint_url: Option<String>,
  group_by_endpoint_host: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  mgr
    .add_account(
      &app,
      &provider_id,
      &alias,
      proxy_url.as_deref(),
      timezone.as_deref(),
      raw_cookies.as_deref(),
      proxy_pool_id.as_deref(),
      proxy_pool_node_id.as_deref(),
      proxy_via_relay,
      endpoint_url.as_deref(),
      group_by_endpoint_host,
    )
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn rename_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
  uuid: String,
  alias: String,
  proxy_url: Option<String>,
  timezone: Option<String>,
  proxy_pool_id: Option<String>,
  proxy_pool_node_id: Option<String>,
  proxy_via_relay: Option<bool>,
  endpoint_url: Option<String>,
  group_by_endpoint_host: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  mgr
    .update_account_settings(
      &app,
      &provider_id,
      &uuid,
      &alias,
      proxy_url.as_deref(),
      timezone.as_deref(),
      proxy_pool_id.as_deref(),
      proxy_pool_node_id.as_deref(),
      proxy_via_relay,
      endpoint_url.as_deref(),
      group_by_endpoint_host,
    )
    .await
}

#[tauri::command]
async fn copy_account_cookie(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.copy_account_cookie(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn import_account_cookies(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  raw_cookies: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .import_account_cookies(&app, &provider_id, &uuid, &raw_cookies)
    .await
}

#[tauri::command]
async fn start_cue_browser_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.start_cue_browser_login(&app, &uuid).await
}

#[tauri::command]
async fn import_cue_token_or_cookies(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  raw_input: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.import_cue_token_or_cookies(&app, &uuid, &raw_input).await
}

#[tauri::command]
async fn refresh_cue_account_status(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.refresh_cue_account_status(&app, &uuid).await
}

#[tauri::command]
async fn sync_cue_agents(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.sync_cue_agents(&app, &uuid).await
}

#[tauri::command]
async fn select_cue_agent(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
  agent_uid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.select_cue_agent(&app, &uuid, &agent_uid).await
}

#[tauri::command]
async fn save_cue_custom_role(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
  role_id: Option<String>,
  name: String,
  session_uid: Option<String>,
  role_prompt: Option<String>,
) -> Result<ManagerSnapshot, String> {
  mgr
    .save_cue_custom_role(
      &app,
      &uuid,
      role_id.as_deref(),
      &name,
      session_uid.as_deref(),
      role_prompt.as_deref(),
    )
    .await
}

#[tauri::command]
async fn delete_cue_custom_role(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
  role_id: String,
) -> Result<ManagerSnapshot, String> {
  mgr.delete_cue_custom_role(&app, &uuid, &role_id).await
}

#[tauri::command]
async fn logout_cue_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.logout_cue_account(&app, &uuid).await
}

#[tauri::command]
async fn start_xiaodou_qr_login(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<session_manager::XiaodouQrStartResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.start_xiaodou_qr_login(&uuid).await
}

#[tauri::command]
async fn poll_xiaodou_qr_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  token: String,
) -> Result<session_manager::XiaodouQrPollResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.poll_xiaodou_qr_login(&app, &uuid, &token).await
}

#[tauri::command]
async fn logout_xiaodou_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.logout_xiaodou_account(&app, &uuid).await
}

#[tauri::command]
async fn start_dot_browser_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.start_dot_browser_login(&app, &uuid).await
}

#[tauri::command]
async fn cancel_dot_browser_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.cancel_dot_browser_login(&app, &uuid).await
}

#[tauri::command]
async fn complete_dot_oauth_callback(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  input: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.complete_dot_oauth_callback(&app, &uuid, &input).await
}

#[tauri::command]
async fn logout_dot_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.logout_dot_account(&app, &uuid).await
}

#[tauri::command]
async fn send_xiaodou_sms_code(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  mobile: String,
) -> Result<session_manager::XiaodouSmsSendResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.send_xiaodou_sms_code(&uuid, &mobile).await
}

#[tauri::command]
async fn login_xiaodou_sms_code(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  mobile: String,
  code: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.login_xiaodou_sms_code(&app, &uuid, &mobile, &code).await
}

#[tauri::command]
async fn open_xiaodou_sso_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.open_xiaodou_sso_login(&app, &uuid).await
}

#[tauri::command]
async fn check_xiaodou_login_status(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.check_xiaodou_login_status(&app, &uuid).await
}

#[tauri::command]
async fn cancel_cue_browser_waiting(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.cancel_cue_browser_waiting(&app, &uuid).await
}

#[tauri::command]
async fn reopen_hark_browser_login(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reopen_hark_browser_login(&app, &uuid).await
}

#[tauri::command]
async fn cancel_hark_browser_waiting(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.cancel_hark_browser_waiting(&app, &uuid).await
}

#[tauri::command]
async fn send_cue_direct_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
  content: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.send_cue_direct_message(&app, &uuid, &content).await
}

#[tauri::command]
async fn clear_cue_direct_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.clear_cue_direct_chat(&app, &uuid).await
}

#[tauri::command]
async fn set_account_lightweight_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  enabled: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .set_account_lightweight_chat(&app, &provider_id, &uuid, enabled)
    .await
}

#[tauri::command]
async fn send_direct_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  content: String,
  attachments: Option<Vec<crate::protocol_client::DirectUploadAttachment>>,
  text_attachments: Option<Vec<crate::protocol_client::DirectTextAttachmentMeta>>,
  // Stack v0.5.45 (B6-long-press): optional reply-quote target in
  // this direct chat; absent = plain send, byte-identical to before.
  reply_to_msg_id: Option<String>,
  // Stack v0.5.48 (Quote): optional selected slice of the replied-to
  // message; validated in the backend, absent = whole-message quote.
  reply_to_snippet: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .send_direct_message(&app, &provider_id, &uuid, &content, attachments, text_attachments, reply_to_msg_id, reply_to_snippet)
    .await
}

#[tauri::command]
async fn resolve_direct_approval(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  msg_id: String,
  decision: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .resolve_direct_approval(&app, &provider_id, &uuid, &msg_id, &decision)
    .await
}

// Stack v0.5.37 (A20): resolve a group message's pending approval.
#[tauri::command]
async fn resolve_group_approval(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  msg_id: String,
  decision: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .resolve_group_approval(&app, &group_id, &msg_id, &decision)
    .await
}

#[tauri::command]
async fn clear_direct_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.clear_direct_chat(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn cancel_direct_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  msg_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .cancel_direct_message(&app, &provider_id, &uuid, &msg_id)
    .await
}

#[tauri::command]
async fn retry_direct_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  msg_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .retry_direct_message(&app, &provider_id, &uuid, &msg_id)
    .await
}

#[tauri::command]
async fn export_chat_markdown(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  filename: String,
  content: String,
) -> Result<session_manager::ExportChatMarkdownResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.export_chat_markdown(&app, &filename, &content).await
}

#[tauri::command]
async fn set_protocol_capture_enabled(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  enabled: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_protocol_capture_enabled(&app, enabled).await
}

#[tauri::command]
async fn export_protocol_capture(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<session_manager::ExportProtocolCaptureResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.export_protocol_capture(&app).await
}

#[tauri::command]
async fn remove_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.remove_account(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn reorder_accounts(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  ordered_uuids: Vec<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reorder_accounts(&provider_id, ordered_uuids).await
}

#[tauri::command]
async fn reveal_downloaded_file(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  download_id: u64,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reveal_downloaded_file(download_id).await
}

#[tauri::command]
async fn switch_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.switch_account(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn set_modal_active(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  active: bool,
) -> Result<ManagerSnapshot, String> {
  mgr.set_modal_active(&app, active).await
}

#[tauri::command]
async fn set_ui_zoom(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  zoom_percent: u16,
  persist: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .set_ui_zoom(&app, zoom_percent, persist.unwrap_or(true))
    .await
}

#[tauri::command]
async fn set_desktop_drawer_open(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  open: bool,
) -> Result<(), String> {
  mgr.set_desktop_drawer_open(&app, open).await
}

#[tauri::command]
async fn set_desktop_left_pane_width(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  width: f64,
  top_offset: Option<f64>,
  viewport_width: Option<f64>,
  viewport_height: Option<f64>,
) -> Result<(), String> {
  mgr
    .set_desktop_left_pane_width(&app, width, top_offset, viewport_width, viewport_height)
    .await
}

#[tauri::command]
async fn set_app_theme(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  mode: String,
  effective_dark: bool,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_app_theme(&app, &mode, effective_dark).await
}

#[tauri::command]
async fn set_app_language(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  language: String,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("Only the account manager can change the app language"));
  }
  let english = match language.as_str() {
    "en" | "id" => true,
    "zh-CN" => false,
    _ => return Err(crate::ui_strings::tr("Unsupported app language")),
  };
  // Persist so the Rust side (group-turn prompt templates) can follow the
  // active app language. The frontend also syncs this at startup.
  mgr.set_app_language(&language).await?;

  #[cfg(desktop)]
  {
    let (toggle, quit, tooltip) = if english {
      ("Show / Hide Window", "Quit Stack", "Stack · AI Account Manager")
    } else {
      ("显示 / 隐藏窗口", "退出 Stack", "Stack · AI 助手账号切换器")
    };
    let items = app.state::<TrayItems>();
    items.toggle.set_text(toggle).map_err(|err| err.to_string())?;
    items.quit.set_text(quit).map_err(|err| err.to_string())?;
    if let Some(tray) = app.tray_by_id("main-tray") {
      tray.set_tooltip(Some(tooltip)).map_err(|err| err.to_string())?;
    }
  }

  #[cfg(mobile)]
  platform::mobile::set_ui_language(&app, english, &language).await?;

  Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StorageInfo {
  cache_bytes: u64,
  webview_bytes: u64,
  total_bytes: u64,
  // Stack v0.5.31 (M4): media lives in the persistent <app_data>/media
  // dir now, so it is measured separately (it is NOT freed by clearing
  // the cache — only by the explicit "delete media" button).
  #[serde(default)]
  media_bytes: u64,
  #[serde(default)]
  media_files: u64,
}

fn dir_size_recursive(path: &std::path::Path) -> u64 {
  let mut total: u64 = 0;
  let mut stack: Vec<std::path::PathBuf> = vec![path.to_path_buf()];
  let mut visited: usize = 0;
  while let Some(dir) = stack.pop() {
    let Ok(entries) = std::fs::read_dir(&dir) else {
      continue;
    };
    for entry in entries.flatten() {
      visited += 1;
      if visited > 200_000 {
        return total;
      }
      let Ok(ft) = entry.file_type() else {
        continue;
      };
      if ft.is_symlink() {
        continue;
      }
      if ft.is_dir() {
        stack.push(entry.path());
      } else if let Ok(md) = entry.metadata() {
        total = total.saturating_add(md.len());
      }
    }
  }
  total
}

fn clear_dir_contents_except(path: &std::path::Path, keep_name: &str) {
  if let Ok(entries) = std::fs::read_dir(path) {
    for entry in entries.flatten() {
      let p = entry.path();
      if entry.file_name().to_string_lossy() == keep_name {
        continue;
      }
      if p.is_dir() {
        let _ = std::fs::remove_dir_all(&p);
      } else {
        let _ = std::fs::remove_file(&p);
      }
    }
  }
}

fn collect_storage_info(app: &AppHandle) -> StorageInfo {
  let cache_bytes = app
    .path()
    .cache_dir()
    .map(|d| dir_size_recursive(&d))
    .unwrap_or(0);
  // The WebView profile ("app_webview") lives next to the app data dir on
  // Android; it holds the shared HTTP cache plus cookies/sessions. We only
  // measure it here — clearing never deletes files from it directly.
  let mut webview_bytes: u64 = 0;
  if let Ok(data_dir) = app.path().app_data_dir() {
    if let Some(parent) = data_dir.parent() {
      let wv = parent.join("app_webview");
      if wv.exists() {
        webview_bytes = dir_size_recursive(&wv);
      }
    }
  }
  // Stack v0.5.31 (M4): the persistent media dir is measured separately
  // and counted in the total (it is NOT freed by clearing the cache).
  let mut media_bytes: u64 = 0;
  let mut media_files: u64 = 0;
  if let Ok(data_dir) = app.path().app_data_dir() {
    let media = crate::storage::media_dir(&data_dir);
    media_bytes = dir_size_recursive(&media);
    if let Ok(entries) = std::fs::read_dir(&media) {
      media_files = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .count() as u64;
    }
  }
  StorageInfo {
    cache_bytes,
    webview_bytes,
    media_bytes,
    media_files,
    total_bytes: cache_bytes
      .saturating_add(webview_bytes)
      .saturating_add(media_bytes),
  }
}

#[tauri::command]
async fn get_storage_info(app: AppHandle) -> Result<StorageInfo, String> {
  Ok(collect_storage_info(&app))
}

// Stack v0.5.31 (M4): the explicit "delete media" button (Settings →
// Storage). Deletes every file in the persistent media dir and
// reports what was freed. Attachments that pointed at those files
// become "gone" and show the honest M3 placeholder (repair cannot
// rebuild Muse media) — the button label says so in the UI, and this
// is the ONLY path that deletes media (clear cache never touches it).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaClearResult {
  pub ok: bool,
  pub removed: u64,
  pub freed_bytes: u64,
}

#[tauri::command]
async fn clear_media_files(app: AppHandle) -> Result<MediaClearResult, String> {
  let dir = media_dir(&app)?;
  let mut removed: u64 = 0;
  let mut freed_bytes: u64 = 0;
  if let Ok(entries) = std::fs::read_dir(&dir) {
    for entry in entries.flatten() {
      let p = entry.path();
      if !p.is_file() {
        continue;
      }
      let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
      if std::fs::remove_file(&p).is_ok() {
        removed += 1;
        freed_bytes = freed_bytes.saturating_add(size);
      }
    }
  }
  crate::diag_log::diag_log(&format!(
    "[muse-media] M4 explicit media clear: removed {removed} files, freed {freed_bytes} bytes from {}",
    dir.display()
  ));
  Ok(MediaClearResult {
    ok: true,
    removed,
    freed_bytes,
  })
}

// Stack v0.5.13 (P0-2): in-app diagnostic log. The [muse-sidechat]
// history-shape log used to be eprintln!-only, which release Android
// discards — so the user can now read + copy it from the Me tab and paste
// it back to us instead of us guessing the real history shape.
#[tauri::command]
async fn get_diag_log() -> Vec<String> {
  crate::diag_log::diag_log_lines()
}

#[tauri::command]
async fn clear_diag_log() {
  crate::diag_log::diag_log_clear();
}

// Stack v0.5.14 (upload): let the frontend write into the same
// diagnostic ring buffer the backend uses (Me → Diagnosis). Group
// file upload used to fail with NO trace anywhere — the staging
// failure happened in the frontend invoke path, which had no way to
// reach diag_log. Now runGroupFileUpload logs staging start /
// failure / success here, so the next "gak ada lognya" is impossible.
#[tauri::command]
async fn log_diag(line: String) {
  crate::diag_log::diag_log(&line);
}

#[tauri::command]
async fn clear_app_cache(app: AppHandle) -> Result<StorageInfo, String> {
  // Clear the WebViews' browsing data (HTTP cache, history, form data).
  // This deliberately does NOT touch cookies or local storage — wry's
  // Android implementation never calls CookieManager.removeAllCookies or
  // WebStorage.deleteAllData — so accounts stay logged in and sessions
  // are preserved. The Rust store file (accounts/sessions) is untouched.
  if let Some(win) = app.get_webview_window("manager") {
    win.clear_all_browsing_data().map_err(|e| e.to_string())?;
  }
  // Stack v0.5.31 (M4): media no longer lives in the app cache dir
  // (it moved to the persistent <app_data>/media), so clearing the
  // cache can no longer orphan group media — the Settings clear cache
  // and this in-app clear both leave it untouched. The "stack-media"
  // exception below only guards a leftover OLD dir whose startup
  // migration could not move every file (best-effort); it is not
  // where media lives any more.
  if let Ok(cache_dir) = app.path().cache_dir() {
    clear_dir_contents_except(&cache_dir, "stack-media");
  }
  Ok(collect_storage_info(&app))
}

#[tauri::command]
async fn open_official_site(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  provider_id: String,
) -> Result<ManagerSnapshot, String> {
  mgr.open_official_site(&app, &provider_id).await
}

#[tauri::command]
async fn resolve_uuid_conflict(
  mgr: State<'_, Arc<SessionManager>>,
  keep_provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  mgr.resolve_uuid_conflict(&keep_provider_id, &uuid).await
}

#[tauri::command]
async fn dismiss_notice(mgr: State<'_, Arc<SessionManager>>) -> Result<ManagerSnapshot, String> {
  Ok(mgr.dismiss_notice().await)
}

#[tauri::command]
async fn trigger_quota_sync(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
) -> Result<ManagerSnapshot, String> {
  mgr.trigger_silent_sync(&app, true).await;
  Ok(mgr.get_snapshot().await)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn test_account_proxy(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  proxy_url: String,
  account_uuid: Option<String>,
  proxy_pool_id: Option<String>,
  proxy_pool_node_id: Option<String>,
  proxy_via_relay: Option<bool>,
) -> Result<ProxyTestResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .test_account_proxy(
      &app,
      &provider_id,
      &proxy_url,
      account_uuid.as_deref(),
      proxy_pool_id.as_deref(),
      proxy_pool_node_id.as_deref(),
      proxy_via_relay,
    )
    .await
}

#[tauri::command]
async fn update_relay_proxy_settings(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  enabled: bool,
  pool_id: Option<String>,
  node_id: Option<String>,
  manual_url: Option<String>,
  bypass_tun: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_relay_proxy_settings(
      &app,
      enabled,
      pool_id.as_deref(),
      node_id.as_deref(),
      manual_url.as_deref(),
      bypass_tun,
    )
    .await
}

#[tauri::command]
async fn fetch_subscription_nodes(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  source: String,
) -> Result<Vec<SubscriptionNode>, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.fetch_subscription_nodes(&source).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn save_proxy_pool(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: Option<String>,
  name: String,
  raw_proxies: Vec<String>,
  timezone: Option<String>,
  account_keys: Vec<AccountKey>,
  subscription_url: Option<String>,
  node_filter: Option<String>,
  subscription_nodes: Option<Vec<SubscriptionNode>>,
  bypass_tun: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .save_proxy_pool(
      &app,
      id.as_deref(),
      &name,
      &raw_proxies,
      timezone.as_deref(),
      &account_keys,
      subscription_url.as_deref(),
      node_filter.as_deref(),
      subscription_nodes,
      bypass_tun.unwrap_or(true),
    )
    .await
}

#[tauri::command]
async fn delete_proxy_pool(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  pool_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.delete_proxy_pool(&app, &pool_id).await
}

#[tauri::command]
async fn set_proxy_pool_enabled(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  enabled: bool,
  risk_ack: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_proxy_pool_enabled(&app, enabled, risk_ack).await
}

#[tauri::command]
async fn test_proxy_pool(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  raw_proxies: Vec<String>,
  subscription_nodes: Option<Vec<SubscriptionNode>>,
  bypass_tun: Option<bool>,
) -> Result<Vec<session_manager::ProxyPoolNodeTestResult>, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .test_proxy_pool(
      &app,
      &provider_id,
      &raw_proxies,
      subscription_nodes,
      bypass_tun.unwrap_or(true),
    )
    .await
}

#[tauri::command]
async fn check_accounts_proxy_health(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
) -> Result<Vec<session_manager::AccountProxyHealthResult>, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.check_accounts_proxy_health(&provider_id).await
}

#[tauri::command]
async fn reload_account(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reload_account(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn clear_account_data(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.clear_account_data(&app, &provider_id, &uuid).await
}

#[tauri::command]
async fn update_app_settings(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  minimize_to_tray: bool,
  global_shortcut: String,
  auto_approve: Option<bool>,
  auto_approve_social_post: Option<bool>,
  auto_approve_email_send: Option<bool>,
  auto_approve_checkout: Option<bool>,
  run_in_background: Option<bool>,
  isolate_same_proxy_keep_alive: Option<bool>,
  silent_sync_interval_mins: Option<u16>,
  enable_protocol_transport: Option<bool>,
  ui_zoom_percent: Option<u16>,
  reply_notification_enabled: Option<bool>,
  reply_sound_enabled: Option<bool>,
  reply_sound_preset: Option<String>,
  reply_sound_volume: Option<u8>,
  reply_sound_custom_name: Option<String>,
  reply_sound_custom_data_url: Option<String>,
  clear_reply_sound_custom: Option<bool>,
  notify_only_when_background: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_app_settings(
      &app,
      minimize_to_tray,
      &global_shortcut,
      auto_approve,
      auto_approve_social_post,
      auto_approve_email_send,
      auto_approve_checkout,
      run_in_background,
      isolate_same_proxy_keep_alive,
      silent_sync_interval_mins,
      enable_protocol_transport,
      ui_zoom_percent,
      reply_notification_enabled,
      reply_sound_enabled,
      reply_sound_preset,
      reply_sound_volume,
      reply_sound_custom_name,
      reply_sound_custom_data_url,
      clear_reply_sound_custom,
      notify_only_when_background,
    )
    .await
}

#[tauri::command]
async fn test_reply_notification(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  enable_popup: bool,
  enable_sound: bool,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.test_reply_notification(&app, enable_popup, enable_sound).await
}

#[tauri::command]
async fn switch_direct_chat_topic(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  topic_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .switch_direct_chat_topic(&app, &provider_id, &uuid, &topic_id)
    .await
}

#[tauri::command]
async fn delete_direct_chat_topic(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  topic_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .delete_direct_chat_topic(&app, &provider_id, &uuid, &topic_id)
    .await
}

#[tauri::command]
async fn rename_direct_chat_topic(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  uuid: String,
  topic_id: String,
  title: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .rename_direct_chat_topic(&app, &provider_id, &uuid, &topic_id, &title)
    .await
}

#[tauri::command]
async fn save_prompt_template(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: Option<String>,
  shortcut: String,
  title: String,
  content: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .save_prompt_template(&app, id.as_deref(), &shortcut, &title, &content)
    .await
}

#[tauri::command]
async fn delete_prompt_template(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.delete_prompt_template(&app, &id).await
}

#[tauri::command]
async fn add_custom_provider(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  name: String,
  short_name: Option<String>,
  entry_url: String,
  allowed_hosts: Option<Vec<String>>,
  category: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .add_custom_provider(
      &app,
      &name,
      short_name.as_deref(),
      &entry_url,
      allowed_hosts.unwrap_or_default(),
      category.as_deref(),
    )
    .await
}

#[tauri::command]
async fn update_custom_provider_category(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
  category: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_custom_provider_category(&app, &provider_id, &category)
    .await
}

#[tauri::command]
async fn delete_custom_provider(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  provider_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.delete_custom_provider(&app, &provider_id).await
}


#[tauri::command]
async fn configure_sync_server(
  app: AppHandle,
  state: State<'_, Arc<SessionManager>>,
  url: String,
  pair_code: String,
  passphrase: String,
) -> Result<session_manager::SyncServerActionResult, String> {
  state.configure_sync_server(&app, &url, &pair_code, &passphrase).await
}

#[tauri::command]
async fn push_sync_server(
  app: AppHandle,
  state: State<'_, Arc<SessionManager>>,
) -> Result<session_manager::SyncServerActionResult, String> {
  state.push_sync_server(&app).await
}

#[tauri::command]
async fn preview_pull_sync_server(
  app: AppHandle,
  state: State<'_, Arc<SessionManager>>,
  passphrase: String,
) -> Result<session_manager::SyncPullPreviewResult, String> {
  state.preview_pull_sync_server(&app, &passphrase).await
}

#[tauri::command]
async fn confirm_pull_sync_server(
  app: AppHandle,
  state: State<'_, Arc<SessionManager>>,
) -> Result<session_manager::SyncServerActionResult, String> {
  state.confirm_pull_sync_server(&app).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn update_webdav_auto_sync(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  url: String,
  username: String,
  password: String,
  filename: Option<String>,
  sync_passphrase: String,
  auto_sync_enabled: bool,
  auto_pull_on_startup: bool,
  auto_push_interval_mins: u16,
  auto_include_proxy: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_webdav_auto_sync(
      &app,
      &url,
      &username,
      &password,
      filename.as_deref(),
      &sync_passphrase,
      auto_sync_enabled,
      auto_pull_on_startup,
      auto_push_interval_mins,
      auto_include_proxy,
    )
    .await
}

#[tauri::command]
async fn export_sync_bundle(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  passphrase: String,
  include_proxy: Option<bool>,
  account_keys: Option<Vec<String>>,
) -> Result<ExportSyncBundleResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .export_sync_bundle(
      &app,
      passphrase,
      include_proxy.unwrap_or(false),
      account_keys,
    )
    .await
}

#[tauri::command]
async fn import_sync_bundle(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  bundle_json: String,
  passphrase: String,
  include_proxy: Option<bool>,
) -> Result<ImportSyncBundleResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .import_sync_bundle(&app, bundle_json, passphrase, include_proxy.unwrap_or(false))
    .await
}

#[tauri::command]
async fn start_lan_sync_share(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  passphrase: Option<String>,
  include_proxy: Option<bool>,
  account_keys: Option<Vec<String>>,
) -> Result<LanSyncShareInfo, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .start_lan_sync_share(
      &app,
      passphrase,
      include_proxy.unwrap_or(false),
      account_keys,
    )
    .await
}

#[tauri::command]
async fn start_relay_sync_share(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  relay_url: Option<String>,
  include_proxy: Option<bool>,
  account_keys: Option<Vec<String>>,
) -> Result<LanSyncShareInfo, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .start_relay_sync_share(
      &app,
      relay_url,
      include_proxy.unwrap_or(false),
      account_keys,
    )
    .await
}

#[tauri::command]
async fn stop_lan_sync_share(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.stop_lan_sync_share(&app).await
}

#[tauri::command]
async fn pull_lan_sync_share(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  address: String,
  passphrase: String,
  include_proxy: Option<bool>,
) -> Result<ImportSyncBundleResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .pull_lan_sync_share(&app, address, passphrase, include_proxy.unwrap_or(false))
    .await
}

#[tauri::command]
async fn scan_sync_qr_code(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<ScanQrResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.scan_sync_qr_code(&app).await
}

#[tauri::command]
async fn test_webdav_sync(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  url: String,
  username: String,
  password: String,
  filename: Option<String>,
) -> Result<WebDavTestResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .test_webdav_sync(&app, url, username, password, filename)
    .await
}

#[tauri::command]
async fn push_webdav_sync(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  url: String,
  username: String,
  password: String,
  filename: Option<String>,
  passphrase: String,
  include_proxy: Option<bool>,
  account_keys: Option<Vec<String>>,
) -> Result<WebDavPushResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .push_webdav_sync(
      &app,
      url,
      username,
      password,
      filename,
      passphrase,
      include_proxy.unwrap_or(false),
      account_keys,
    )
    .await
}

#[tauri::command]
async fn pull_webdav_sync(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  url: String,
  username: String,
  password: String,
  filename: Option<String>,
  passphrase: String,
  include_proxy: Option<bool>,
) -> Result<ImportSyncBundleResponse, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .pull_webdav_sync(
      &app,
      url,
      username,
      password,
      filename,
      passphrase,
      include_proxy.unwrap_or(false),
    )
    .await
}

#[tauri::command]
async fn select_group_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.select_group_chat(&app, group_id).await
}

#[tauri::command]
async fn exit_group_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.exit_group_chat(&app).await
}

#[tauri::command]
async fn set_group_avatar(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  avatar: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_avatar(&app, group_id, avatar).await
}

#[tauri::command]
async fn set_external_agent_avatar(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: String,
  avatar: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_external_agent_avatar(id, avatar).await
}

#[tauri::command]
async fn reorder_group_chats(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  ordered_ids: Vec<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reorder_group_chats(ordered_ids).await
}

#[tauri::command]
async fn reorder_providers(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  ordered_ids: Vec<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reorder_providers(ordered_ids).await
}

#[tauri::command]
async fn create_group_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  name: String,
  members: Vec<AccountKey>,
  // Stack v0.5.14: side/main choice from the create-group modal
  // (default side chat when the frontend sends nothing).
  use_side_chat: Option<bool>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.create_group_chat(&app, name, members, use_side_chat).await
}

#[tauri::command]
async fn update_group_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  name: String,
  members: Vec<AccountKey>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.update_group_chat(&app, group_id, name, members).await
}

#[tauri::command]
async fn delete_group_chat(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.delete_group_chat(&app, group_id).await
}

#[tauri::command]
async fn send_group_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  content: String,
  target_members: Option<Vec<AccountKey>>,
  auto_channels: Option<Vec<String>>,
  plan_task: Option<bool>,
  reply_to_msg_id: Option<String>,
  // Stack v0.5.48 (Quote): optional selected slice of the replied-to
  // message; validated in the backend, absent = whole-message quote.
  reply_to_snippet: Option<String>,
  // Stack v0.5.11 (item 11): files staged for this send (finish_upload
  // descriptors; empty / absent for ordinary sends).
  attachments: Option<Vec<crate::storage::StagedAttachment>>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .send_group_message(&app, group_id, content, target_members, auto_channels, plan_task.unwrap_or(false), reply_to_msg_id, reply_to_snippet, attachments.unwrap_or_default())
    .await
}

/// Stack v0.5.11 (item 11): staged group file upload — begin a new
/// staged upload. Returns the upload id the frontend streams 1 MB
/// slices to via append_upload_chunk.
#[tauri::command]
async fn begin_upload(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  name: String,
  mime_type: String,
  size: u64,
) -> Result<String, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  // Stack v0.5.14 (upload): log staging failures to the diag ring
  // buffer — group uploads used to fail with no trace anywhere.
  match mgr.begin_upload(name, mime_type, size).await {
    Ok(id) => Ok(id),
    Err(e) => {
      crate::diag_log::diag_log(&format!("[group-upload] begin_upload failed: {e}"));
      Err(e)
    }
  }
}

/// Stack v0.5.11 (item 11): append one base64 chunk (1 MB slice) to a
/// staged upload. `seq` must be the next expected sequence number;
/// re-sending an already-accepted seq succeeds idempotently.
#[tauri::command]
async fn append_upload_chunk(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  upload_id: String,
  seq: u32,
  data_base64: String,
) -> Result<bool, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  match mgr.append_upload_chunk(upload_id, seq, data_base64).await {
    Ok(done) => Ok(done),
    Err(e) => {
      crate::diag_log::diag_log(&format!("[group-upload] append_upload_chunk seq={seq} failed: {e}"));
      Err(e)
    }
  }
}

/// Stack v0.5.11 (item 11): finish a staged upload after all chunks
/// arrived. Verifies the on-disk size matches the declared size and
/// returns the descriptor the frontend passes to send_group_message.
#[tauri::command]
async fn finish_upload(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  upload_id: String,
) -> Result<crate::storage::StagedAttachment, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  match mgr.finish_upload(upload_id).await {
    Ok(att) => Ok(att),
    Err(e) => {
      crate::diag_log::diag_log(&format!("[group-upload] finish_upload failed: {e}"));
      Err(e)
    }
  }
}

/// Stack v0.5.11 (item 11): discard a staged upload (user removed the
/// file chip / send failed and the user gave up). Returns false when
/// there was nothing to remove.
#[tauri::command]
async fn cancel_upload(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  upload_id: String,
) -> Result<bool, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.cancel_upload(upload_id).await
}

#[tauri::command]
async fn retry_group_message(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  msg_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.retry_group_message(&app, group_id, msg_id).await
}

#[tauri::command]
async fn sync_group_message_reply(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  msg_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.sync_group_message_reply(&app, group_id, msg_id).await
}

#[tauri::command]
async fn clear_group_messages(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.clear_group_messages(group_id).await
}

#[tauri::command]
async fn start_group_new_topic(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  keep_shared_context: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.start_group_new_topic(group_id, keep_shared_context).await
}

#[tauri::command]
async fn update_group_knowledge(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  shared_context: String,
  shared_skills: Vec<GroupSharedSkill>,
  member_roles: Vec<GroupMemberRole>,
  memory: String,
  auto_memory: bool,
  // Stack v0.5.50 (A4): optional so an older frontend cannot wipe rules.
  rules: Option<String>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_group_knowledge(
      group_id,
      shared_context,
      shared_skills,
      member_roles,
      memory,
      auto_memory,
      rules,
    )
    .await
}

// Stack v0.5.50 (A4): dedicated command for the group rules field — short,
/// always-inline instructions (<= 600 chars reach the prompt). Separate from
/// shared_context so rules are never buried in the wrapped context file.
#[tauri::command]
async fn update_group_rules(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  rules: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.update_group_rules(group_id, rules).await
}

#[tauri::command]
async fn append_group_shared_context(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  snippet: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.append_group_shared_context(group_id, snippet).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn upsert_external_agent(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: Option<String>,
  kind: ExternalAgentKind,
  name: String,
  base_url: String,
  api_key: String,
  model: String,
  command: String,
  args: Vec<String>,
  workdir: Option<String>,
  supports_images: bool,
  clear_api_key: bool,
  // Stack v0.5.45 (B3): optional; absent keeps the stored budget.
  context_budget_chars: Option<usize>,
) -> Result<UpsertExternalAgentResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .upsert_external_agent(
      id,
      kind,
      name,
      base_url,
      api_key,
      model,
      command,
      args,
      workdir,
      supports_images,
      clear_api_key,
      context_budget_chars,
    )
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn test_external_agent(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: Option<String>,
  kind: ExternalAgentKind,
  name: String,
  base_url: String,
  api_key: String,
  model: String,
  command: String,
  args: Vec<String>,
  workdir: Option<String>,
  clear_api_key: bool,
) -> Result<group_transport::ExternalTestResult, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .test_external_agent(
      id, kind, name, base_url, api_key, model, command, args, workdir, clear_api_key,
    )
    .await
}


#[tauri::command]
async fn list_external_models(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: Option<String>,
  base_url: String,
  api_key: String,
  clear_api_key: bool,
) -> Result<Vec<String>, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.list_external_models(id, base_url, api_key, clear_api_key).await
}

#[tauri::command]
async fn delete_external_agent(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.delete_external_agent(id).await
}

#[tauri::command]
async fn update_group_workflow(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  workflow_mode: GroupWorkflowMode,
  max_relay_hops: u8,
  max_chat_replies: Option<u8>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr
    .update_group_workflow(group_id, workflow_mode, max_relay_hops, max_chat_replies)
    .await
}

/// Stack v0.5.55 (Ngobrol Tahap 2): Berhenti button for a live
/// Ngobrol round.
#[tauri::command]
async fn stop_ngobrol_round(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.stop_ngobrol_round(group_id).await
}

#[tauri::command]
async fn set_group_muted(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  muted: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_muted(group_id, muted).await
}

/// Stack v0.5.9 (F-1): set (or clear with `None`) the group leader.
#[tauri::command]
async fn set_group_leader(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  member: Option<AccountKey>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_leader(group_id, member).await
}

/// Stack v0.5.9 (F-2): replace the rotating-summarizer list (list order =
/// rotation order).
#[tauri::command]
async fn set_group_summarizers(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  members: Vec<AccountKey>,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_summarizers(group_id, members).await
}

/// Stack v0.5.10 (R-1): per-group Review short-circuit switch — when
/// `enabled`, short messages (<=160 chars) get answers from all members.
#[tauri::command]
async fn set_group_review_short_all(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  enabled: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_review_short_all(group_id, enabled).await
}

/// Stack v0.5.12 (P1-6): per-group main/side chat switch.
#[tauri::command]
async fn set_group_side_chat(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  enabled: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_side_chat(group_id, enabled).await
}

/// Stack v0.5.8 (item E): mute/unmute one member of a group.
#[tauri::command]
async fn set_group_member_muted(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  member: AccountKey,
  muted: bool,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.set_group_member_muted(group_id, member, muted).await
}

#[tauri::command]
async fn reset_group_thread_binding(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  group_id: String,
  member: AccountKey,
) -> Result<ManagerSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reset_group_thread_binding(group_id, member).await
}

#[tauri::command]
async fn get_site_adapters(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<SiteAdaptersSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  Ok(mgr.get_site_adapters().await)
}

#[tauri::command]
async fn save_site_adapter_overrides(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
  raw_json: String,
) -> Result<SiteAdaptersSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.save_site_adapter_overrides(raw_json).await
}

#[tauri::command]
async fn reset_site_adapter_overrides(
  mgr: State<'_, Arc<SessionManager>>,
  webview: tauri::Webview,
) -> Result<SiteAdaptersSnapshot, String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  mgr.reset_site_adapter_overrides().await
}

/// Personal Stack update check (fork GitHub Releases feed, never the
/// upstream author's). Stack v0.5.73 tahap 8: `force` is the manual
/// About check (bypasses the 6 h backend cache); the silent startup
/// check passes false/absent. No auto-install anywhere.
#[tauri::command]
async fn check_stack_update(
  app: AppHandle,
  force: Option<bool>,
) -> Result<UpdateCheckResult, String> {
  updater::check_stack_update(&app, force.unwrap_or(false)).await
}

/// Text received via Android ACTION_SEND ("Share to Stack"). Returns the
/// pending shared text once, then clears it. Desktop: always None.
#[tauri::command]
async fn get_pending_shared_text(app: AppHandle) -> Result<Option<String>, String> {
  #[cfg(mobile)]
  {
    platform::mobile::get_pending_shared_text(&app).await
  }
  #[cfg(not(mobile))]
  {
    let _ = app;
    Ok(None)
  }
}

#[tauri::command]
async fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
  updater::open_external_url(&app, &url).await
}

// Stack v0.5.27 (V1/V2/V3/V4): native media file actions. The media dir
// is the PERSISTENT `<app_data>/media` (0.5.31 M4 — storage::media_dir),
// NOT the evictable app cache dir any more; the frontend resolves a
// media URL as convertFileSrc(mediaDir + '/' + cache_file), so
// get_media_cache_dir returns the media dir itself.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaActionResult {
  pub ok: bool,
  #[serde(default)]
  pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSaveResult {
  pub ok: bool,
  #[serde(default)]
  pub path: String,
}

fn media_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
  // Stack v0.5.31 (M4): storage::media_dir is the single place that
  // appends "media" — this fn must not join it a second time (same
  // rule as the 0.5.29 D1 double-join fix).
  Ok(crate::storage::media_dir(
    &app.path().app_data_dir().map_err(|e| e.to_string())?,
  ))
}

/// Resolve a bare media file name inside the media cache dir. The frontend
/// never sends an absolute path; anything with a separator is reduced to
/// its last segment, and the result must be an existing file.
#[cfg(not(mobile))]
fn resolve_media_cache_file(
  app: &AppHandle,
  file_name: &str,
) -> Result<std::path::PathBuf, String> {
  let name = file_name
    .split(|c| c == '/' || c == '\\')
    .last()
    .unwrap_or("")
    .trim();
  if name.is_empty() || name == "." || name == ".." {
    return Err(crate::ui_strings::tr("Invalid media file name"));
  }
  let path = media_dir(app)?.join(name);
  if !path.is_file() {
    return Err(crate::ui_strings::tr("Media file not found in cache"));
  }
  Ok(path)
}

#[cfg(not(mobile))]
fn unique_download_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
  let cleaned: String = name
    .chars()
    .map(|c| {
      if c.is_control() || c == '/' || c == '\\' {
        '_'
      } else {
        c
      }
    })
    .collect();
  let cleaned = cleaned.trim();
  let cleaned = if cleaned.is_empty() {
    "stack-file"
  } else {
    cleaned
  };
  let target = dir.join(cleaned);
  if !target.exists() {
    return target;
  }
  let (stem, ext) = match cleaned.rfind('.') {
    Some(i) if i > 0 => (&cleaned[..i], &cleaned[i..]),
    _ => (cleaned, ""),
  };
  let mut n = 1;
  loop {
    let candidate = dir.join(format!("{stem} ({n}){ext}"));
    if !candidate.exists() {
      return candidate;
    }
    n += 1;
  }
}

#[cfg(not(mobile))]
fn open_media_file_desktop(app: &AppHandle, file_name: &str) -> MediaActionResult {
  match resolve_media_cache_file(app, file_name) {
    Ok(path) => match open::that_detached(&path) {
      Ok(()) => MediaActionResult {
        ok: true,
        message: String::new(),
      },
      Err(e) => MediaActionResult {
        ok: false,
        message: crate::ui_strings::tr_fmt("Could not open the file: {}", &[&e.to_string()]),
      },
    },
    Err(e) => MediaActionResult {
      ok: false,
      message: e,
    },
  }
}

#[tauri::command]
async fn get_media_cache_dir(app: AppHandle) -> Result<String, String> {
  // Stack v0.5.31 (M4): the name stays (the frontend invokes it), but
  // the dir is now the persistent <app_data>/media, not the old
  // <app_cache>/stack-media.
  let dir = media_dir(&app)?;
  // Best-effort: make sure the dir exists so convertFileSrc never points
  // at a missing folder before the first media file lands.
  let _ = std::fs::create_dir_all(&dir);
  Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command]
async fn share_media_file(
  app: AppHandle,
  file_name: String,
  mime_type: String,
  display_name: String,
) -> Result<MediaActionResult, String> {
  #[cfg(mobile)]
  {
    platform::mobile::share_media_file(&app, &file_name, &mime_type, &display_name)
      .await
      .map(|r| MediaActionResult {
        ok: r.ok,
        message: r.message,
      })
  }
  #[cfg(not(mobile))]
  {
    // Desktop has no Android share sheet: open the cached file with the
    // system default app instead.
    let _ = (mime_type, display_name);
    Ok(open_media_file_desktop(&app, &file_name))
  }
}

#[tauri::command]
async fn save_media_file(
  app: AppHandle,
  file_name: String,
  mime_type: String,
  display_name: String,
) -> Result<MediaSaveResult, String> {
  #[cfg(mobile)]
  {
    platform::mobile::save_media_file(&app, &file_name, &mime_type, &display_name)
      .await
      .map(|r| MediaSaveResult {
        ok: r.ok,
        path: r.path,
      })
  }
  #[cfg(not(mobile))]
  {
    let _ = mime_type;
    let src = resolve_media_cache_file(&app, &file_name)?;
    let downloads = app.path().download_dir().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(&downloads);
    let dest_name = if display_name.trim().is_empty() {
      file_name.clone()
    } else {
      display_name
    };
    let dest = unique_download_path(&downloads, &dest_name);
    std::fs::copy(&src, &dest).map_err(|e| e.to_string())?;
    Ok(MediaSaveResult {
      ok: true,
      path: dest.to_string_lossy().into_owned(),
    })
  }
}

#[tauri::command]
async fn open_media_file(
  app: AppHandle,
  file_name: String,
  mime_type: String,
  // Stack v0.5.45 (B10): true = "Open with..." chooser (Android
  // Intent.createChooser) instead of the default app. Absent or
  // false keeps the exact old behaviour. Desktop has no chooser:
  // the file opens with the system default app either way.
  chooser: Option<bool>,
) -> Result<MediaActionResult, String> {
  #[cfg(mobile)]
  {
    platform::mobile::open_media_file(&app, &file_name, &mime_type, chooser.unwrap_or(false))
      .await
      .map(|r| MediaActionResult {
        ok: r.ok,
        message: r.message,
      })
  }
  #[cfg(not(mobile))]
  {
    let _ = (mime_type, chooser);
    Ok(open_media_file_desktop(&app, &file_name))
  }
}

/// Stack v0.5.45 (B10): in-app file preview read. Stat plus a
/// bounded head read plus content sniff for a file already in the
/// local media dir; text returns the decoded head (256 KB cap),
/// PDF returns base64 bytes only at or under the 20 MB cap, every
/// other kind returns info only. The cache write and read paths
/// that already work are untouched: this only reads.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPreviewResult {
  pub ok: bool,
  #[serde(default)]
  pub message: String,
  pub file_name: String,
  pub size_bytes: u64,
  /// Sniffed from content, never the extension alone.
  pub mime_type: String,
  /// "empty" | "text" | "pdf" | "image" | "binary"
  pub kind: String,
  pub is_text: bool,
  /// "utf-8" | "utf-8-lossy" | "utf-16le" | "utf-16be" | ""
  pub encoding: String,
  /// Decoded text head when kind is text, else null.
  pub text: Option<String>,
  /// True when the file is longer than the returned head or bytes.
  pub truncated: bool,
  /// Base64 file bytes for PDF at or under the cap, else null.
  pub bytes_base64: Option<String>,
  /// True when kind is pdf but the file exceeds the byte cap:
  /// show info plus Open-with, do not try to render.
  pub too_large_for_bytes: bool,
}

fn media_preview_error(file_name: &str, message: String) -> MediaPreviewResult {
  MediaPreviewResult {
    ok: false,
    message,
    file_name: file_name.to_string(),
    size_bytes: 0,
    mime_type: "application/octet-stream".to_string(),
    kind: "binary".to_string(),
    is_text: false,
    encoding: String::new(),
    text: None,
    truncated: false,
    bytes_base64: None,
    too_large_for_bytes: false,
  }
}

/// Stack v0.5.45 (B10): resolve a bare cache file name inside the
/// media dir for preview. Stricter than the desktop open path: any
/// separator or dot segment is refused outright (the frontend only
/// ever sends the bare cache_file name), and the canonicalized
/// file must sit directly inside the canonicalized media dir, so a
/// symlink cannot escape it.
fn resolve_media_preview_file(
  app: &AppHandle,
  file_name: &str,
) -> Result<std::path::PathBuf, String> {
  let name = file_name.trim();
  if name.is_empty()
    || name == "."
    || name == ".."
    || name.contains('/')
    || name.contains('\\')
    || name.contains('\0')
  {
    return Err(crate::ui_strings::tr("媒体文件名无效"));
  }
  let dir = media_dir(app)?;
  let path = dir.join(name);
  let canon_dir = dir
    .canonicalize()
    .map_err(|_| crate::ui_strings::tr("媒体文件不存在或已被清除"))?;
  let canon_path = path
    .canonicalize()
    .map_err(|_| crate::ui_strings::tr("媒体文件不存在或已被清除"))?;
  if canon_path.parent() != Some(canon_dir.as_path()) || !canon_path.is_file() {
    return Err(crate::ui_strings::tr("媒体文件名无效"));
  }
  Ok(canon_path)
}

#[tauri::command]
async fn read_media_preview(
  app: AppHandle,
  file_name: String,
  // Optional smaller byte cap from the frontend; clamped to the
  // hard caps, never above them.
  max_bytes: Option<usize>,
) -> Result<MediaPreviewResult, String> {
  use base64::Engine as _;
  use std::io::Read as _;
  let path = match resolve_media_preview_file(&app, &file_name) {
    Ok(path) => path,
    Err(message) => return Ok(media_preview_error(&file_name, message)),
  };
  let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
  let head_cap = crate::storage::MEDIA_PREVIEW_TEXT_HEAD_BYTES;
  let mut head: Vec<u8> = Vec::new();
  match std::fs::File::open(&path) {
    Ok(file) => {
      let _ = file.take(head_cap as u64).read_to_end(&mut head);
    }
    Err(_) => {
      return Ok(media_preview_error(
        &file_name,
        crate::ui_strings::tr("媒体文件不存在或已被清除"),
      ));
    }
  }
  let (kind, mime_type, encoding, is_text) =
    crate::storage::sniff_media_preview(&head, size_bytes);
  let mut result = MediaPreviewResult {
    ok: true,
    message: String::new(),
    file_name: file_name.clone(),
    size_bytes,
    mime_type: mime_type.to_string(),
    kind: kind.to_string(),
    is_text,
    encoding: encoding.to_string(),
    text: None,
    truncated: size_bytes > head.len() as u64,
    bytes_base64: None,
    too_large_for_bytes: false,
  };
  if is_text {
    result.text = Some(crate::storage::decode_media_preview_text(&head, encoding));
    return Ok(result);
  }
  if kind == "pdf" {
    let cap = (max_bytes.unwrap_or(usize::MAX) as u64)
      .min(crate::storage::MEDIA_PREVIEW_PDF_MAX_BYTES);
    if size_bytes <= cap {
      // Bounded by the cap check above; read at most cap bytes.
      let mut bytes: Vec<u8> = Vec::new();
      if let Ok(file) = std::fs::File::open(&path) {
        let _ = file.take(cap).read_to_end(&mut bytes);
      }
      if bytes.len() as u64 == size_bytes {
        result.bytes_base64 =
          Some(base64::engine::general_purpose::STANDARD.encode(&bytes));
        result.truncated = false;
      } else {
        result.too_large_for_bytes = true;
      }
    } else {
      result.too_large_for_bytes = true;
      result.truncated = true;
    }
  }
  Ok(result)
}

#[tauri::command]
async fn share_text_file(
  app: AppHandle,
  file_name: String,
  content: String,
) -> Result<MediaSaveResult, String> {
  #[cfg(mobile)]
  {
    platform::mobile::share_text_file(&app, &file_name, &content)
      .await
      .map(|r| MediaSaveResult {
        ok: r.ok,
        path: r.path,
      })
  }
  #[cfg(not(mobile))]
  {
    // Desktop has no share sheet: the file is still written to Downloads
    // and the frontend falls back to the "saved in Download/…" notice.
    let downloads = app.path().download_dir().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(&downloads);
    let dest = unique_download_path(&downloads, &file_name);
    std::fs::write(&dest, content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(MediaSaveResult {
      ok: true,
      path: dest.to_string_lossy().into_owned(),
    })
  }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterializeMediaResult {
  ok: bool,
  cache_file: Option<String>,
}

// Stack v0.5.27 (V1): decode a stored legacy data: URL attachment into
// the media cache so the frontend can share/save/open it natively.
#[tauri::command]
async fn materialize_media_attachment(
  mgr: State<'_, Arc<SessionManager>>,
  group_id: String,
  msg_id: String,
  media_index: usize,
) -> Result<MaterializeMediaResult, String> {
  let (ok, cache_file) = mgr.materialize_media_attachment(&group_id, &msg_id, media_index).await;
  Ok(MaterializeMediaResult {
    ok,
    cache_file: if cache_file.is_empty() {
      None
    } else {
      Some(cache_file)
    },
  })
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairMediaResult {
  /// "ok" | "failed" | "gone" — see SessionManager::repair_media_attachment.
  status: String,
  cache_file: Option<String>,
}

// Stack v0.5.31: rebuild a media cache file that the OS or the user
// wiped (frontend retry button on a failed image/video).
#[tauri::command]
async fn repair_media_attachment(
  app: AppHandle,
  mgr: State<'_, Arc<SessionManager>>,
  group_id: String,
  msg_id: String,
  media_index: usize,
) -> Result<RepairMediaResult, String> {
  let (status, cache_file) = mgr
    .repair_media_attachment(&app, &group_id, &msg_id, media_index)
    .await;
  Ok(RepairMediaResult {
    status: status.to_string(),
    cache_file,
  })
}

// Stack v0.5.27 (V9): the A3 store-load-failed flag (0.5.26 backend) as
// frontend-readable commands so the Me banner can offer
// recover/discard. "Pulihkan" only unblocks saves; the .bak was
// already tried automatically at load time.
#[tauri::command]
fn store_load_failed() -> bool {
  crate::storage::store_load_failed()
}

#[tauri::command]
fn clear_store_load_failed() {
  crate::storage::clear_store_load_failed()
}

#[tauri::command]
async fn get_community_qr(force: Option<bool>) -> Result<updater::CommunityQrInfo, String> {
  updater::fetch_community_qr(force.unwrap_or(false)).await
}

#[tauri::command]
async fn window_control(
  app: AppHandle,
  webview: tauri::Webview,
  action: String,
) -> Result<(), String> {
  if webview.label() != "manager" {
    return Err(crate::ui_strings::tr("This action is only available from the account manager page"));
  }
  #[cfg(desktop)]
  {
    let Some(win) = app.get_window("main") else {
      return Ok(());
    };
    match action.as_str() {
      "start_dragging" => {
        win.start_dragging().map_err(|e| format!("Failed to drag the window: {e}"))?;
      }
      "minimize" => {
        win.minimize().map_err(|e| format!("Failed to minimize: {e}"))?;
      }
      "toggle_maximize" => {
        let max = win.is_maximized().unwrap_or(false);
        if max {
          win.unmaximize().map_err(|e| format!("Failed to restore the window: {e}"))?;
        } else {
          win.maximize().map_err(|e| crate::ui_strings::tr_fmt("最大化失败: {e}", &[&(e).to_string()]))?;
        }
      }
      "close" => {
        win.close().map_err(|e| format!("Failed to close the window: {e}"))?;
      }
      _ => {}
    }
  }
  #[cfg(not(desktop))]
  let _ = (app, action);
  Ok(())
}

#[cfg(desktop)]
fn resolve_default_app_data_dir() -> Option<std::path::PathBuf> {
  #[cfg(target_os = "macos")]
  {
    return std::env::var_os("HOME").map(|home| {
      std::path::PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("com.ldjx.accountmanager")
    });
  }
  #[cfg(windows)]
  {
    return std::env::var_os("APPDATA")
      .map(|appdata| std::path::PathBuf::from(appdata).join("com.ldjx.accountmanager"));
  }
  #[cfg(all(not(target_os = "macos"), not(windows)))]
  {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
      return Some(std::path::PathBuf::from(xdg).join("com.ldjx.accountmanager"));
    }
    std::env::var_os("HOME").map(|home| {
      std::path::PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("com.ldjx.accountmanager")
    })
  }
}

#[cfg(desktop)]
fn try_forward_cue_callback_from_cli() -> bool {
  use std::io::Write;

  let mut args = std::env::args().skip(1);
  let mut callback_url: Option<String> = None;
  while let Some(arg) = args.next() {
    if arg == "--cue-callback" {
      callback_url = args.next();
      break;
    }
  }
  let Some(raw_url) = callback_url else {
    return false;
  };
  let Some(app_data_dir) = resolve_default_app_data_dir() else {
    return true;
  };
  let Ok(port_raw) = std::fs::read_to_string(app_data_dir.join("cue-callback-port")) else {
    return true;
  };
  let Ok(port) = port_raw.trim().parse::<u16>() else {
    return true;
  };
  let query = url::form_urlencoded::Serializer::new(String::new())
    .append_pair("url", &raw_url)
    .finish();
  if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
    let req = format!(
      "GET /cue-callback?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(req.as_bytes());
    let _ = stream.flush();
  }
  true
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  #[cfg(desktop)]
  if try_forward_cue_callback_from_cli() {
    return;
  }

  let builder = tauri::Builder::default()
    .plugin(tauri_plugin_notification::init());

  #[cfg(desktop)]
  let builder = builder.plugin(tauri_plugin_global_shortcut::Builder::new().build());

  #[cfg(mobile)]
  let builder = builder.plugin(platform::mobile::init());

  builder
    .setup(|app| {
      let app_data_dir = app.path().app_data_dir()?;
      let session_mgr = Arc::new(SessionManager::new(app_data_dir));
      // Stack v0.5.31 (M4): the media dir derives straight from the
      // real app_data_dir in SessionManager::new — no derived cache
      // dir, no set_media_cache_dir override any more. Log the final
      // dir so the Diagnosis log shows where media actually lands.
      crate::diag_log::diag_log(&format!(
        "[muse-media] M4 startup: persistent media dir={}",
        session_mgr.media_cache_dir().display()
      ));
      app.manage(Arc::clone(&session_mgr));

      #[cfg(desktop)]
      {
        use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let toggle_item = MenuItem::with_id(app, "tray_toggle", "Show / Hide Window", true, None::<&str>)?;
        let sep_item = PredefinedMenuItem::separator(app)?;
        let quit_item = MenuItem::with_id(app, "tray_quit", "Quit Stack", true, None::<&str>)?;
        let tray_menu = Menu::with_items(app, &[&toggle_item, &sep_item, &quit_item])?;
        let tray_icon = match app.default_window_icon().cloned() {
          Some(icon) => icon,
          None => tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?,
        };
        let _tray = TrayIconBuilder::with_id("main-tray")
          .icon(tray_icon)
          .menu(&tray_menu)
          .tooltip("Stack · AI Assistant Account Manager")
          .show_menu_on_left_click(false)
          .on_menu_event(|app_handle, event| match event.id().as_ref() {
            "tray_toggle" => SessionManager::toggle_main_window(app_handle),
            "tray_quit" => {
              QUIT_REQUESTED.store(true, Ordering::SeqCst);
              app_handle.exit(0);
            }
            _ => {}
          })
          .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
              button: MouseButton::Left,
              button_state: MouseButtonState::Up,
              ..
            } = event
            {
              SessionManager::toggle_main_window(tray.app_handle());
            }
          })
          .build(app)?;
        app.manage(TrayItems {
          toggle: toggle_item,
          quit: quit_item,
        });

        let main_window_builder = tauri::window::WindowBuilder::new(app, "main")
          .title(APP_TITLE)
          .inner_size(1240.0, 800.0)
          .min_inner_size(760.0, 520.0);
        #[cfg(target_os = "macos")]
        let main_window_builder = main_window_builder
          .title_bar_style(tauri::TitleBarStyle::Overlay)
          .hidden_title(true);
        #[cfg(windows)]
        let main_window_builder = main_window_builder.decorations(false);
        let main_window = main_window_builder.build()?;

        let manager_builder =
          tauri::webview::WebviewBuilder::new("manager", tauri::WebviewUrl::App("index.html".into()))
            .disable_drag_drop_handler()
            .on_navigation(|url| {
              url.scheme() == "tauri"
                || url.domain() == Some("tauri.localhost")
                || (cfg!(dev) && url.host_str() == Some("localhost"))
            });

        let _manager_wv = main_window.add_child(
          manager_builder,
          tauri::LogicalPosition::new(0.0, 0.0),
          tauri::LogicalSize::new(1240.0, 800.0),
        )?;
        let initial_zoom = session_mgr.ui_zoom_factor();
        #[cfg(windows)]
        platform::lock_windows_manager_webview_zoom(&_manager_wv, initial_zoom);
        #[cfg(not(windows))]
        let _ = _manager_wv.set_zoom(initial_zoom);

        let app_for_resize = app.handle().clone();
        let mgr_for_resize = Arc::clone(&session_mgr);
        main_window.on_window_event(move |event| match event {
          tauri::WindowEvent::Resized(_)
          | tauri::WindowEvent::Moved(_)
          | tauri::WindowEvent::ScaleFactorChanged { .. } => {
            let app_inner = app_for_resize.clone();
            let mgr_inner = Arc::clone(&mgr_for_resize);
            tauri::async_runtime::spawn(async move {
              mgr_inner.recompute_desktop_bounds(&app_inner).await;
            });
          }
          tauri::WindowEvent::Focused(focused) => {
            mgr_for_resize.set_main_window_focused(*focused);
            if *focused {
              let app_inner = app_for_resize.clone();
              let mgr_inner = Arc::clone(&mgr_for_resize);
              tauri::async_runtime::spawn(async move {
                mgr_inner.trigger_silent_sync(&app_inner, false).await;
              });
            }
          }
          tauri::WindowEvent::CloseRequested { api, .. } => {
            if !QUIT_REQUESTED.load(Ordering::SeqCst) && mgr_for_resize.minimize_to_tray_enabled() {
              api.prevent_close();
              mgr_for_resize.set_main_window_focused(false);
              if let Some(win) = app_for_resize.get_window("main") {
                let _ = win.hide();
              }
            }
          }
          _ => {}
        });
      }

      #[cfg(mobile)]
      {
        let _ = APP_TITLE;
        let mobile_wv = tauri::WebviewWindowBuilder::new(
          app,
          "manager",
          tauri::WebviewUrl::App("index.html".into()),
        )
        .build()?;
        #[cfg(target_os = "ios")]
        let _ = mobile_wv.set_zoom(session_mgr.ui_zoom_factor());
        #[cfg(target_os = "android")]
        let _ = mobile_wv;
      }

      {
        use tauri::Emitter;
        use tauri_plugin_notification::NotificationExt;
        let app_notif = app.handle().clone();
        let mgr_notif = Arc::clone(&session_mgr);
        let _ = app.notification().on_action(move |performed| {
          if performed.action_id() == "dismiss" {
            return;
          }
          #[cfg(desktop)]
          if let Some(win) = app_notif.get_window("main") {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
          }
          if let Some(notif_id) = performed.notification().map(|n| n.id()) {
            if let Some(target) = mgr_notif.take_notification_target(notif_id) {
              let _ = app_notif.emit("notification-open-target", &target);
            }
          }
        });
      }

      let app_for_boot = app.handle().clone();
      let mgr_for_boot = Arc::clone(&session_mgr);
      #[cfg(desktop)]
      if matches!(
        std::env::var("MAAM_PROTOCOL_SMOKE_TEST").as_deref(),
        Ok("1") | Ok("cue")
      ) {
        let app_smoke = app.handle().clone();
        let mgr_smoke = Arc::clone(&session_mgr);
        tauri::async_runtime::spawn(async move {
          mgr_smoke.run_protocol_smoke_test(&app_smoke).await;
        });
      }
      tauri::async_runtime::spawn(async move {
        mgr_for_boot.run_startup_tasks(&app_for_boot).await;
      });

      Ok(())
    })
    .invoke_handler(tauri::generate_handler![
      get_manager_state,
      select_provider,
      add_account,
      rename_account,
      test_account_proxy,
      update_relay_proxy_settings,
      fetch_subscription_nodes,
      save_proxy_pool,
      delete_proxy_pool,
      test_proxy_pool,
      set_proxy_pool_enabled,
      check_accounts_proxy_health,
      copy_account_cookie,
      import_account_cookies,
      start_cue_browser_login,
      import_cue_token_or_cookies,
      refresh_cue_account_status,
      sync_cue_agents,
      select_cue_agent,
      save_cue_custom_role,
      delete_cue_custom_role,
      logout_cue_account,
      start_xiaodou_qr_login,
      poll_xiaodou_qr_login,
      logout_xiaodou_account,
      start_dot_browser_login,
      cancel_dot_browser_login,
      complete_dot_oauth_callback,
      logout_dot_account,
      send_xiaodou_sms_code,
      login_xiaodou_sms_code,
      open_xiaodou_sso_login,
      check_xiaodou_login_status,
      cancel_cue_browser_waiting,
      reopen_hark_browser_login,
      cancel_hark_browser_waiting,
      send_cue_direct_message,
      clear_cue_direct_chat,
      set_account_lightweight_chat,
      send_direct_message,
      resolve_direct_approval,
      resolve_group_approval,
      clear_direct_chat,
      cancel_direct_message,
      retry_direct_message,
      export_chat_markdown,
      set_protocol_capture_enabled,
      export_protocol_capture,
      remove_account,
      reorder_accounts,
      reload_account,
      clear_account_data,
      reveal_downloaded_file,
      switch_account,
      set_modal_active,
      set_ui_zoom,
      set_desktop_drawer_open,
      set_desktop_left_pane_width,
      set_app_theme,
      set_app_language,
      open_official_site,
      resolve_uuid_conflict,
      dismiss_notice,
      trigger_quota_sync,
      update_app_settings,
      test_reply_notification,
      switch_direct_chat_topic,
      delete_direct_chat_topic,
      rename_direct_chat_topic,
      save_prompt_template,
      delete_prompt_template,
      add_custom_provider,
      update_custom_provider_category,
      delete_custom_provider,
      update_webdav_auto_sync,
      select_group_chat,
      exit_group_chat,
      set_group_avatar,
      set_external_agent_avatar,
      reorder_group_chats,
      reorder_providers,
      create_group_chat,
      update_group_chat,
      delete_group_chat,
      send_group_message,
      retry_group_message,
      sync_group_message_reply,
      clear_group_messages,
      start_group_new_topic,
      update_group_knowledge,
      update_group_rules,
      append_group_shared_context,
      upsert_external_agent,
      delete_external_agent,
      test_external_agent,
      list_external_models,
      update_group_workflow,
      stop_ngobrol_round,
      set_group_muted,
      set_group_member_muted,
      set_group_leader,
      set_group_summarizers,
      set_group_review_short_all,
      set_group_side_chat,
      begin_upload,
      append_upload_chunk,
      finish_upload,
      cancel_upload,
      reset_group_thread_binding,
      get_site_adapters,
      save_site_adapter_overrides,
      reset_site_adapter_overrides,
      check_stack_update,
      get_pending_shared_text,
      get_community_qr,
      window_control,
      open_external_url,
      get_media_cache_dir,
      share_media_file,
      save_media_file,
      open_media_file,
      read_media_preview,
      share_text_file,
      materialize_media_attachment,
      repair_media_attachment,
      store_load_failed,
      clear_store_load_failed,
      export_sync_bundle,
      import_sync_bundle,
      start_lan_sync_share,
      start_relay_sync_share,
      stop_lan_sync_share,
      pull_lan_sync_share,
      scan_sync_qr_code,
      test_webdav_sync,
      push_webdav_sync,
      pull_webdav_sync,
      configure_sync_server,
      push_sync_server,
      preview_pull_sync_server,
      confirm_pull_sync_server,
      get_storage_info,
      get_diag_log,
      clear_diag_log,
      log_diag,
      clear_app_cache,
      clear_media_files,
    ])
    .build(tauri::generate_context!())
    .expect("error while building tauri application")
    .run(|app_handle, event| {
      // Stack v0.5.70 (tahap 5): mobile foreground tracking for the
      // run-in-background toggle (Android onPause/onResume via
      // WindowEvent::Suspended/Resumed, mobile-only variants).
      #[cfg(mobile)]
      match &event {
        tauri::RunEvent::WindowEvent {
          event: tauri::WindowEvent::Suspended,
          ..
        } => {
          if let Some(mgr) = app_handle.try_state::<Arc<SessionManager>>() {
            mgr.set_app_foreground(false);
          }
        }
        tauri::RunEvent::WindowEvent {
          event: tauri::WindowEvent::Resumed,
          ..
        } => {
          if let Some(mgr) = app_handle.try_state::<Arc<SessionManager>>() {
            mgr.set_app_foreground(true);
          }
        }
        _ => {}
      }
      if matches!(event, tauri::RunEvent::Exit) {
        singbox_sidecar::shutdown_all();
      }
      #[cfg(target_os = "macos")]
      if let tauri::RunEvent::Reopen {
        has_visible_windows: false,
        ..
      } = event
      {
        if let Some(win) = app_handle.get_window("main") {
          let _ = win.unminimize();
          let _ = win.show();
          let _ = win.set_focus();
        }
      }
      #[cfg(not(target_os = "macos"))]
      let _ = app_handle;
    });
}
