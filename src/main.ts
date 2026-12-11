import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { escapeHtml, getLanguage, setLanguage, t, tHtml } from "./i18n";
import "./styles.css";
import type {
  AccountKey,
  AccountRecord,
  AiReplyNotificationPayload,
  CommunityQrInfo,
  CueDirectChatRecord,
  CustomProviderRecord,
  DirectChatTopic,
  DirectUploadAttachment,
  DownloadNoticeEvent,
  ExternalAgentKind,
  ExternalAgentRecord,
  ExportSyncBundleResponse,
  GroupChatMessage,
  GroupChatRecord,
  GroupMediaAttachment,
  GroupMemberRole,
  GroupSharedSkill,
  GroupWorkflowMode,
  ImportSyncBundleResponse,
  InstallUpdateOutcome,
  LanSyncShareInfo,
  ManagerSnapshot,
  NotificationClickTarget,
  PromptTemplate,
  ProviderId,
  ProviderInfo,
  ProxyPool,
  ProxyTestResult,
  QuotaDetail,
  ScanQrResult,
  SiteAdaptersSnapshot,
  SubscriptionNode,
  SyncImportSummary,
  ThemeMode,
  UpdateCheckResult,
  UpdateProgressEvent,
  WebDavPushResult,
  WebDavTestResult,
} from "./types";

// Stack v0.5.17 (a-8): app version injected at build time by Vite
// (`define` in vite.config.ts, read from src-tauri/tauri.conf.json — the
// same source the Android build uses), so the Me footer can never go
// stale like the hardcoded "v0.5.13" did.
declare const __STACK_VERSION__: string;

type AccountDraft = {
  draft: string;
  proxyDraft: string;
  proxyViaRelayDraft?: boolean;
  proxyPoolIdDraft: string;
  proxyPoolNodeIdDraft: string;
  timezoneDraft: string;
  cookieDraft?: string;
  cookieImporting?: boolean;
  error?: string;
  saving?: boolean;
  proxyTesting?: boolean;
  proxyTestResult?: ProxyTestResult | null;
  confirmClear?: boolean;
  lightweightChat?: boolean;
};

const TIMEZONE_PRESETS: Array<{ label: string; value: string }> = [
  { label: "跟随系统", value: "" },
  { label: "纽约", value: "America/New_York" },
  { label: "洛杉矶", value: "America/Los_Angeles" },
  { label: "伦敦", value: "Europe/London" },
  { label: "东京", value: "Asia/Tokyo" },
  { label: "新加坡", value: "Asia/Singapore" },
  { label: "上海", value: "Asia/Shanghai" },
  { label: "UTC", value: "UTC" },
];

type ProxyPoolNodeTestResult = {
  nodeId?: string;
  proxy: string;
  ok: boolean;
  latencyMs: number;
  message: string;
};

type ProxyPoolSubLatency = {
  ok: boolean;
  latencyMs: number;
  message: string;
};

type AccountProxyHealthResult = {
  providerId: ProviderId;
  uuid: string;
  configured: boolean;
  ok: boolean;
  latencyMs: number | null;
  message: string;
  routeLabel?: string;
};

const proxyHealthMap = new Map<string, AccountProxyHealthResult>();
let proxyHealthInFlight = false;

function proxyHealthKey(providerId: ProviderId, uuid: string): string {
  return `${providerId}:${uuid}`;
}

function resolvePoolNodeDisplayName(pool: ProxyPool, nodeId: string | null | undefined): string | null {
  const clean = (nodeId ?? "").trim();
  if (!clean) return null;
  if (clean.startsWith("manual:")) {
    return clean.slice("manual:".length);
  }
  const found = (pool.subscriptionNodes ?? []).find((n) => n.enabled && n.id === clean);
  return found ? found.name : null;
}

function resolveAccountPoolSummary(
  snapshot: ManagerSnapshot,
  acc: AccountRecord
): { poolName: string; pinnedNodeName: string | null } | null {
  if (!acc.proxyPoolId) return null;
  const pool = (snapshot.proxyPools ?? []).find((pl) => pl.id === acc.proxyPoolId);
  if (!pool) return null;
  return {
    poolName: pool.name,
    pinnedNodeName: resolvePoolNodeDisplayName(pool, acc.proxyPoolNodeId),
  };
}

function resolveProxyPoolTestProviderId(
  selected: AccountKey[],
  fallback: ProviderId,
  isSubTab: boolean,
  providers: ProviderInfo[]
): ProviderId {
  if (selected.length > 0) {
    const overseas = selected.find((a) => a.providerId !== "xiaodou");
    return overseas ? overseas.providerId : selected[0].providerId;
  }
  if (isSubTab && fallback === "xiaodou") {
    const overseasProvider = providers.find((p) => p.id !== "xiaodou");
    return overseasProvider ? overseasProvider.id : fallback;
  }
  return fallback;
}

async function refreshProxyHealth(providerId: ProviderId): Promise<void> {
  if (proxyHealthInFlight) return;
  proxyHealthInFlight = true;
  try {
    const list = await invoke<AccountProxyHealthResult[]>("check_accounts_proxy_health", {
      providerId,
    });
    for (const item of list) {
      proxyHealthMap.set(proxyHealthKey(item.providerId, item.uuid), item);
    }
    if (modal.kind === "none") {
      rerenderPreservingScroll();
    }
  } catch {
  } finally {
    proxyHealthInFlight = false;
  }
}

const ICON_PROXY_STATUS = `<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6"/><path d="M2.3 8h11.4"/><path d="M8 2a8.6 8.6 0 0 1 2.4 6A8.6 8.6 0 0 1 8 14a8.6 8.6 0 0 1-2.4-6A8.6 8.6 0 0 1 8 2z"/></svg>`;

interface StorageInfo {
  cacheBytes: number;
  webviewBytes: number;
  totalBytes: number;
  // Stack v0.5.31 (M4): persistent media dir size + file count.
  mediaBytes?: number;
  mediaFiles?: number;
}

interface MediaClearResult {
  ok: boolean;
  removed: number;
  freedBytes: number;
}

type ModalMode =
  | { kind: "none" }
  | { kind: "group-mode"; groupId: string }
  | { kind: "group-help"; groupId: string }
  | ({ kind: "add"; providerId: ProviderId } & AccountDraft)
  | ({ kind: "rename"; account: AccountRecord } & AccountDraft)
  | { kind: "remove"; account: AccountRecord }
  | {
      kind: "proxy-pool";
      poolId: string | null;
      nameDraft: string;
      proxiesDraft: string;
      timezoneDraft: string;
      bypassTunDraft: boolean;
      selectedAccounts: AccountKey[];
      sourceTab: "sub" | "manual";
      subUrlDraft: string;
      subFilterDraft: string;
      subNodes: SubscriptionNode[];
      subFetching?: boolean;
      subError?: string;
      subTestMap?: Record<string, ProxyPoolSubLatency>;
      testing?: boolean;
      testResults?: ProxyPoolNodeTestResult[];
      saving?: boolean;
      error?: string;
      relayEnabledDraft: boolean;
      relayPoolIdDraft: string;
      relayNodeIdDraft: string;
      relayManualUrlDraft: string;
      relayBypassTunDraft: boolean;
      relaySaving?: boolean;
      relayError?: string;
      relaySavedMsg?: string;
    }
  | {
      kind: "group";
      group?: GroupChatRecord;
      nameDraft: string;
      selectedMembers: AccountKey[];
      // Stack v0.5.9 (F-1/F-2): leader + rotating summarizers picked here.
      leaderDraft?: AccountKey | null;
      summarizersDraft?: AccountKey[];
      // Stack v0.5.14: side/main choice picked in the CREATE modal
      // (default side chat). Edit mode keeps the existing per-group
      // toggle instead (modal-group-side-chat-btn).
      useSideChatDraft?: boolean;
      error?: string;
      saving?: boolean;
    }
  | {
      kind: "group-knowledge";
      group: GroupChatRecord;
      tab: "context" | "skills" | "roles" | "adapters" | "memory";
      contextDraft: string;
      memoryDraft: string;
      autoMemory: boolean;
      skillsDraft: GroupSharedSkill[];
      rolesDraft: GroupMemberRole[];
      skillNameDraft: string;
      skillDescDraft: string;
      skillContentDraft: string;
      editingSkillId: string | null;
      adaptersSnap?: SiteAdaptersSnapshot | null;
      adaptersJsonDraft: string;
      adaptersLoaded?: boolean;
      error?: string;
      saving?: boolean;
    }
  | {
      kind: "external-agents";
      editingId: string | null;
      formKind: ExternalAgentKind;
      nameDraft: string;
      baseUrlDraft: string;
      apiKeyDraft: string;
      modelDraft: string;
      commandDraft: string;
      argsDraft: string;
      workdirDraft: string;
      error?: string;
      saving?: boolean;
    }
  | { kind: "delete-group"; group: GroupChatRecord }
  | {
      kind: "settings";
      minimizeToTray: boolean;
      globalShortcut: string;
      autoApprove: boolean;
      isolateSameProxyKeepAlive: boolean;
      silentSyncIntervalMins: number;
      enableProtocolTransport: boolean;
      uiZoomPercent: number;
      replyNotificationEnabled: boolean;
      replySoundEnabled: boolean;
      replySoundPreset: string;
      replySoundVolume: number;
      replySoundCustomName: string | null;
      replySoundCustomDataUrl: string | null;
      clearReplySoundCustom: boolean;
      notifyOnlyWhenBackground: boolean;
      storageInfo?: StorageInfo | null;
      storageBusy?: boolean;
      storageMsg?: string;
      error?: string;
      saving?: boolean;
    }
  | {
      kind: "sync";
      tab: "lan" | "webdav" | "file";
      includeProxy: boolean;
      selectedAccountKeys: string[];
      accountPickerExpanded: boolean;
      relayEnabled: boolean;
      relayUrlDraft: string;
      lanSharePassDraft: string;
      lanShareInfo?: LanSyncShareInfo | null;
      lanShareBusy?: boolean;
      lanPullAddrDraft: string;
      lanPullPassDraft: string;
      lanPullBusy?: boolean;
      lanScanBusy?: boolean;
      webdavUrlDraft: string;
      webdavUserDraft: string;
      webdavPassDraft: string;
      webdavFilenameDraft: string;
      webdavSyncPassDraft: string;
      webdavAutoEnabled: boolean;
      webdavAutoPullStartup: boolean;
      webdavAutoIntervalMins: number;
      webdavAutoIncludeProxy: boolean;
      webdavTestBusy?: boolean;
      webdavPushBusy?: boolean;
      webdavPullBusy?: boolean;
      webdavAutoSaving?: boolean;
      webdavHint?: string;
      fileExportPassDraft: string;
      fileExportResult?: ExportSyncBundleResponse | null;
      fileExportBusy?: boolean;
      fileImportJsonDraft: string;
      fileImportFileName?: string;
      fileImportPassDraft: string;
      fileImportBusy?: boolean;
      importSummary?: SyncImportSummary | null;
      copyHint?: string;
      error?: string;
    }
  | { kind: "update" }
  | { kind: "community"; loading: boolean; data: CommunityQrInfo | null; error?: string }
  | { kind: "cue-auth"; providerId?: ProviderId; uuid: string }
  | {
      kind: "wizard";
      step: 1 | 2 | 3;
      choice: string | null;
      aliasDraft: string;
      busy: boolean;
      error?: string;
      addedProviderId: string | null;
      addedUuid: string | null;
    }
  | {
      kind: "share-pick";
      text: string;
      busy: boolean;
      error?: string;
    }
  | {
      kind: "custom-provider";
      nameDraft: string;
      shortNameDraft: string;
      entryUrlDraft: string;
      allowedHostsDraft: string;
      saving?: boolean;
      error?: string;
      /** Stack v0.5.9 (C-4): explicit acknowledgment of the flag/suspend risk. */
      riskAck?: boolean;
    }
  | {
      kind: "prompt-templates";
      editingId: string | null;
      shortcutDraft: string;
      titleDraft: string;
      contentDraft: string;
      saving?: boolean;
      error?: string;
    }
  | {
      kind: "dashboard";
      providerFilter: string;
      statusFilter: "all" | "alerts" | "available";
      refreshingAll?: boolean;
    };

let directTopicsOpen = false;
let pendingScrollMessageId: string | null = null;
let dashboardProviderFilter = "all";
let dashboardStatusFilter: "all" | "alerts" | "available" = "all";
let dashboardRefreshingAll = false;

const UNREAD_STORAGE_KEY = "maam_unread_counts_v1";
let unreadCountsMap: Record<string, number> = loadUnreadCountsMap();

function loadUnreadCountsMap(): Record<string, number> {
  try {
    const raw = localStorage.getItem(UNREAD_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        const out: Record<string, number> = {};
        for (const [k, v] of Object.entries(parsed)) {
          if (typeof v === "number" && v > 0) {
            out[k] = Math.floor(v);
          }
        }
        return out;
      }
    }
  } catch {
  }
  return {};
}

function saveUnreadCountsMap(): void {
  try {
    localStorage.setItem(UNREAD_STORAGE_KEY, JSON.stringify(unreadCountsMap));
  } catch {
  }
}

function unreadKeyForGroup(groupId: string): string {
  return `group:${groupId}`;
}

function unreadKeyForAccount(providerId: string, uuid: string): string {
  return `acc:${providerId}:${uuid}`;
}

function getUnreadCount(key: string): number {
  return unreadCountsMap[key] ?? 0;
}

function totalUnreadCount(): number {
  let sum = 0;
  for (const v of Object.values(unreadCountsMap)) {
    sum += v;
  }
  return sum;
}

function clearAllUnread(): void {
  unreadCountsMap = {};
  saveUnreadCountsMap();
}

function clearUnreadForTarget(key: string): boolean {
  if (!unreadCountsMap[key]) return false;
  delete unreadCountsMap[key];
  saveUnreadCountsMap();
  return true;
}

function incrementUnreadForTarget(key: string): void {
  unreadCountsMap[key] = (unreadCountsMap[key] ?? 0) + 1;
  saveUnreadCountsMap();
}

function clearUnreadForActiveSelection(state: ManagerSnapshot | null): boolean {
  if (!state) return false;
  if (viewMode === "groups" && state.activeGroupId) {
    return clearUnreadForTarget(unreadKeyForGroup(state.activeGroupId));
  }
  if (viewMode === "provider" && state.activeAccount) {
    return clearUnreadForTarget(
      unreadKeyForAccount(state.activeAccount.providerId, state.activeAccount.uuid)
    );
  }
  return false;
}

function renderUnreadBadgeHtml(count: number, cls = "wx-unread-badge"): string {
  if (count <= 0) return "";
  return `<span class="${cls}">${count > 99 ? "99+" : count}</span>`;
}

let cueStageBusy = false;
let cueTokenDraft = "";
let cueStageError = "";
let cueShowTokenPaste = false;
let cueDirectSending = false;
let dotCallbackDraft = "";
let dotShowManualPaste = false;
type XiaodouQrState = {
  uuid: string;
  token: string;
  qrDataUrl: string;
  status: "loading" | "new" | "scanned" | "confirmed" | "expired" | "refused" | "error";
  message?: string;
};
let xiaodouQrState: XiaodouQrState | null = null;
let xiaodouQrPollTimer: number | null = null;
let xiaodouQrPollingInflight = false;
let xiaodouCookieDraft = "";
let xiaodou登录Tab: "sms" | "qr" | "cookie" = "sms";
let xiaodouSmsHint = "";

function clearXiaodouAuthDrafts(): void {
  stopXiaodouQrPolling();
  xiaodouQrState = null;
  xiaodouCookieDraft = "";
  xiaodouSmsHint = "";
}

function stopXiaodouQrPolling(): void {
  if (xiaodouQrPollTimer !== null) {
    window.clearInterval(xiaodouQrPollTimer);
    xiaodouQrPollTimer = null;
  }
  xiaodouQrPollingInflight = false;
}

async function loadXiaodouQrCode(uuid: string): Promise<void> {
  stopXiaodouQrPolling();
  xiaodouQrState = {
    uuid,
    token: "",
    qrDataUrl: "",
    status: "loading",
  };
  rerenderPreservingScroll();
  try {
    const res = await invoke<{ token: string; qrDataUrl: string; expireTime: number }>(
      "start_xiaodou_qr_login",
      { uuid }
    );
    if (xiaodouQrState?.uuid !== uuid) return;
    xiaodouQrState = {
      uuid,
      token: res.token,
      qrDataUrl: res.qrDataUrl,
      status: "new",
    };
    rerenderPreservingScroll();
  } catch (err) {
    if (xiaodouQrState?.uuid !== uuid) return;
    xiaodouQrState = {
      uuid,
      token: "",
      qrDataUrl: "",
      status: "error",
      message: String(err),
    };
    rerenderPreservingScroll();
  }
}

function ensureXiaodouQrLifecycle(
  target:
    | {
        providerId: ProviderId;
        uuid: string;
        account?: AccountRecord;
      }
    | null
): void {
  const needsQr = Boolean(
    target &&
      target.providerId === "xiaodou" &&
      target.account &&
      target.account.authState !== "authenticated" &&
      xiaodou登录Tab === "qr"
  );
  if (!needsQr || !target) {
    stopXiaodouQrPolling();
    return;
  }
  const uuid = target.uuid;
  if (!xiaodouQrState || xiaodouQrState.uuid !== uuid) {
    void loadXiaodouQrCode(uuid);
    return;
  }
  if (xiaodouQrState.status !== "new" && xiaodouQrState.status !== "scanned") {
    stopXiaodouQrPolling();
    return;
  }
  if (xiaodouQrPollTimer !== null) {
    return;
  }
  xiaodouQrPollTimer = window.setInterval(async () => {
    if (
      xiaodouQrPollingInflight ||
      !xiaodouQrState ||
      xiaodouQrState.uuid !== uuid ||
      !xiaodouQrState.token ||
      (xiaodouQrState.status !== "new" && xiaodouQrState.status !== "scanned")
    ) {
      return;
    }
    xiaodouQrPollingInflight = true;
    const tok = xiaodouQrState.token;
    try {
      const res = await invoke<{
        status: "new" | "scanned" | "confirmed" | "expired" | "refused" | "error";
        message?: string | null;
        snapshot?: ManagerSnapshot | null;
      }>("poll_xiaodou_qr_login", { uuid, token: tok });
      if (!xiaodouQrState || xiaodouQrState.uuid !== uuid || xiaodouQrState.token !== tok) {
        return;
      }
      if (res.status === "confirmed") {
        clearXiaodouAuthDrafts();
        cueStageError = "";
        if (res.snapshot) {
          snapshot = res.snapshot;
        }
        rerenderPreservingScroll();
        return;
      }
      const changed =
        xiaodouQrState.status !== res.status ||
        (xiaodouQrState.message ?? "") !== (res.message ?? "");
      xiaodouQrState.status = res.status;
      if (res.message !== undefined) {
        xiaodouQrState.message = res.message ?? undefined;
      }
      if (res.status === "expired" || res.status === "refused" || res.status === "error") {
        stopXiaodouQrPolling();
      }
      if (changed) {
        rerenderPreservingScroll();
      }
    } catch (err) {
      stopXiaodouQrPolling();
      if (xiaodouQrState && xiaodouQrState.uuid === uuid) {
        xiaodouQrState.status = "error";
        xiaodouQrState.message = String(err);
        rerenderPreservingScroll();
      }
    } finally {
      xiaodouQrPollingInflight = false;
    }
  }, 2000);
}
let harkStageBusy = false;
let harkStageError = "";
let directSearchOpen = false;
let directSearchQuery = "";
let groupSearchOpen = false;
let groupSearchQuery = "";
/** Stack v0.5.9 (C-1): debounce timers for the live search inputs — every
 * keystroke used to trigger a full re-render (and the recreated <input> lost
 * focus), which made fast typing feel stuck on Android WebView. */
let groupSearchDebounce: ReturnType<typeof setTimeout> | null = null;
let groupMemberSearchDebounce: ReturnType<typeof setTimeout> | null = null;
/** Stack v0.5.5: per-group dismissal of the slim "group ready" banner (in-memory only). */
const dismissedGroupReadyBanner = new Set<string>();
/** Stack v0.5.8: per-group expansion of the capped empty-state member list (in-memory only). */
const expandedEmptyMembers = new Set<string>();
/** Stack v0.5.9 (F-3): Review-stage collapse. Draft/review messages of a
 * finished round render as a compact one-line row (tap to expand); the
 * final/summary stays expanded. Per-message expansion is session-only;
 * the global switch persists in localStorage. */
const expandedReviewMsgIds = new Set<string>();
const REVIEW_STAGES_KEY = "maam_show_review_stages_v1";
let showReviewStages = false;
try {
  showReviewStages = localStorage.getItem(REVIEW_STAGES_KEY) === "1";
} catch {
  showReviewStages = false;
}
/** Stack v0.5.5: member search query inside the create/edit group modal. */
let groupMemberSearchQuery = "";
type DirectDraftAttachment = {
  name: string;
  mimeType: string;
  size: number;
  isBinary: boolean;
  textContent?: string;
  dataBase64?: string;
  previewDataUrl?: string;
};
const cueDirectDrafts: Record<string, string> = {};
const directAttachedFiles: Record<string, DirectDraftAttachment[]> = {};

type ProviderLogoSpec = { src: string; fullBleed: boolean; monoDark?: boolean };

const PROVIDER_LOGOS: Record<string, ProviderLogoSpec> = {
  muse: { src: "/logos/muse.png", fullBleed: true },
  hark: { src: "/logos/hark.svg", fullBleed: false, monoDark: true },
  cue: { src: "/logos/cue.png", fullBleed: true },
  xiaodou: { src: "/logos/xiaodou.png", fullBleed: true },
  dot: { src: "/logos/dot.png", fullBleed: false },
};

const GROUP_SKILL_PRESETS: Array<Omit<GroupSharedSkill, "id" | "enabled">> = [
  {
    name: "Ultra-Concise Replies",
    description: "Keep every member to conclusions and key points — no small talk or preamble.",
    content: "Reply in English; give the conclusion, key reasoning, and an actionable plan directly. No pleasantries or redundant preamble.",
  },
  {
    name: "Architecture & Risk Review",
    description: "Review from stability, edge cases, security, and performance.",
    content: "When reviewing a technical plan, check edge cases, race conditions, permissions and security, and resource usage first. Call out trade-offs and potential risks explicitly.",
  },
  {
    name: "Cross-Check Facts",
    description: "Point out gaps in earlier messages or assumptions before adding new conclusions.",
    content: "If the shared context or earlier members' messages contain contradictions, flawed assumptions, or gaps, point out the correction first, then add your own judgment.",
  },
];

const EXTERNAL_AGENT_PRESETS: Array<{
  label: string;
  kind: ExternalAgentKind;
  name: string;
  baseUrl: string;
  model: string;
  command: string;
  args: string;
}> = [
  {
    label: "OpenAI",
    kind: "openai_api",
    name: "GPT-4o",
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-4o",
    command: "",
    args: "",
  },
  {
    label: "DeepSeek",
    kind: "openai_api",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    model: "deepseek-chat",
    command: "",
    args: "",
  },
  {
    label: "Ollama (Local)",
    kind: "openai_api",
    name: "Ollama-Qwen",
    baseUrl: "http://127.0.0.1:11434/v1",
    model: "qwen2.5:14b",
    command: "",
    args: "",
  },
  {
    label: "Claude CLI",
    kind: "local_cli",
    name: "Claude-Code",
    baseUrl: "",
    model: "",
    command: "claude",
    args: "-p",
  },
  {
    label: "Codex CLI",
    kind: "local_cli",
    name: "Codex-CLI",
    baseUrl: "",
    model: "",
    command: "codex",
    args: "exec {prompt}",
  },
];

const ICON_REFRESH = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.5 2v6h-6M21.34 15.57a10 10 0 1 1-.57-8.38l5.67-5.67"/></svg>`;
const ICON_EDIT = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z"/></svg>`;
const ICON_TRASH = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>`;
const ICON_USER_PLUS = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><line x1="19" y1="8" x2="19" y2="14"/><line x1="22" y1="11" x2="16" y2="11"/></svg>`;
const ICON_UPDATE = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>`;
const ICON_SETTINGS = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>`;
const ICON_THEME_DARK = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>`;
const ICON_THEME_LIGHT = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><line x1="12" y1="2" x2="12" y2="4"/><line x1="12" y1="20" x2="12" y2="22"/><line x1="4.93" y1="4.93" x2="6.34" y2="6.34"/><line x1="17.66" y1="17.66" x2="19.07" y2="19.07"/><line x1="2" y1="12" x2="4" y2="12"/><line x1="20" y1="12" x2="22" y2="12"/><line x1="6.34" y1="17.66" x2="4.93" y2="19.07"/><line x1="19.07" y1="4.93" x2="17.66" y2="6.34"/></svg>`;
const ICON_THEME_SYSTEM = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/></svg>`;
const ICON_BOLT = `<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>`;
const ICON_SORT = `<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M6 12h12"/><path d="M10 18h4"/></svg>`;
const ICON_GROUP = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/><path d="M8 10h.01"/><path d="M12 10h.01"/><path d="M16 10h.01"/></svg>`;
const ICON_PIN = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/><line x1="12" x2="12" y1="7" y2="13"/><line x1="15" x2="9" y1="10" y2="10"/></svg>`;
const ICON_MUTE = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9"/><path d="M13.7 21a2 2 0 0 1-3.4 0"/><line x1="2" y1="2" x2="22" y2="22"/></svg>`;
const ICON_CROWN = `<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 18.5h19"/><path d="M3.5 17.5 2 8l5.5 3.5L12 5l4.5 6.5L22 8l-1.5 9.5z"/></svg>`;
/** Stack v0.5.18 (F6): file icon for the group-message file card. */
const ICON_FILE = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="9" y1="13" x2="15" y2="13"/><line x1="9" y1="17" x2="15" y2="17"/></svg>`;
const ICON_CHECK_ALL = `<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12.5 6.5 17 11 12.5"/><path d="M8.5 12.5 13 17 22 8"/></svg>`;
const ICON_SYNC = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17 2l4 4-4 4"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><path d="M7 22l-4-4 4-4"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>`;
const ICON_QR_SCAN = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><line x1="7" x2="17" y1="12" y2="12"/></svg>`;
const ICON_COPY = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>`;
/** Stack v0.5.41 (S1): text-selection icon for the "Select text" sheet action. */
const ICON_SELECT_TEXT = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" stroke-dasharray="3 2"/><line x1="12" y1="8" x2="12" y2="16"/><line x1="9" y1="12" x2="15" y2="12"/></svg>`;
/** Stack v0.5.6 (item 6): swipe-to-reply button on a member's bubble. */
const ICON_REPLY = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 14 4 9 9 4"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/></svg>`;
const ICON_SEARCH = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>`;
/** Stack v0.5.5: icon-only send button for the group composer. */
const ICON_SEND = `<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><line x1="12" y1="19" x2="12" y2="5"/><polyline points="5 12 12 5 19 12"/></svg>`;
const ICON_EXPORT = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/></svg>`;
const ICON_CONTACTS = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M17 21v-2a4 4 0 0 0-4-4H5a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M23 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>`;
const ICON_ME = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="4"/><path d="M20 21a8 8 0 0 0-16 0"/></svg>`;
const ICON_PLUS = `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/></svg>`;
const ICON_CHAT_BUBBLE = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z"/></svg>`;
const ICON_CONTACTS_RAIL = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>`;
const ICON_POOL_RAIL = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M3.6 9h16.8"/><path d="M3.6 15h16.8"/><path d="M11.5 3a15 15 0 0 0 0 18"/><path d="M12.5 3a15 15 0 0 1 0 18"/></svg>`;
const ICON_MORE_DOTS = `<svg width="17" height="17" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/></svg>`;
const ICON_CHEVRON_DOWN = `<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polyline points="6 9 12 15 18 9"/></svg>`;
const ICON_CHEVRON_RIGHT = `<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6"/></svg>`;
const ICON_COMMUNITY = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><path d="M14 14h3v3h-3z"/><path d="M20 14v7h-6"/></svg>`;
const ICON_WIN_MIN = `<svg width="10" height="10" viewBox="0 0 12 12" stroke="currentColor" stroke-width="1.4"><line x1="2" y1="6" x2="10" y2="6"/></svg>`;
const ICON_WIN_MAX = `<svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.2"><rect x="2.5" y="2.5" width="7" height="7" rx="0.8"/></svg>`;
const ICON_WIN_CLOSE = `<svg width="10" height="10" viewBox="0 0 12 12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><line x1="2.5" y1="2.5" x2="9.5" y2="9.5"/><line x1="9.5" y1="2.5" x2="2.5" y2="9.5"/></svg>`;
const ICON_DASHBOARD = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="9" rx="1"/><rect x="14" y="3" width="7" height="5" rx="1"/><rect x="14" y="12" width="7" height="9" rx="1"/><rect x="3" y="16" width="7" height="5" rx="1"/></svg>`;
const ICON_TEMPLATE = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L3 14h9l-1 8 10-12h-9l1-8z"/></svg>`;
const ICON_HISTORY = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15 14"/></svg>`;

const CUSTOM_SITE_PRESETS: Array<{ name: string; shortName: string; entryUrl: string; allowedHosts: string }> = [
  { name: "ChatGPT", shortName: "GPT", entryUrl: "https://chatgpt.com/", allowedHosts: "auth.openai.com, openai.com" },
  { name: "Claude", shortName: "Claude", entryUrl: "https://claude.ai/", allowedHosts: "accounts.google.com" },
  { name: "Gemini", shortName: "Gemini", entryUrl: "https://gemini.google.com/", allowedHosts: "accounts.google.com" },
  { name: "Kimi", shortName: "Kimi", entryUrl: "https://kimi.moonshot.cn/", allowedHosts: "kimi.com" },
  { name: "Grok", shortName: "Grok", entryUrl: "https://grok.com/", allowedHosts: "x.ai, accounts.x.ai" },
];

function customProviderBadgeColor(providerId: string): string {
  const palette = ["#2563eb", "#7c3aed", "#059669", "#d97706", "#db2777", "#0891b2"];
  let hash = 0;
  for (let i = 0; i < providerId.length; i += 1) {
    hash = (hash * 31 + providerId.charCodeAt(i)) >>> 0;
  }
  return palette[hash % palette.length];
}

function findBestAvailableAccount(
  state: ManagerSnapshot,
  providerId: string,
  excludeUuid?: string
): AccountRecord | null {
  const candidates = state.accounts.filter((a) => {
    if (a.providerId !== providerId) return false;
    if (excludeUuid && a.uuid === excludeUuid) return false;
    if (a.authState !== "authenticated") return false;
    if (findAccountPageError(state, a)) return false;
    const presence = resolveAccountPresence(state, a);
    if (presence.state === "limited" || presence.state === "offline") return false;
    return true;
  });
  if (candidates.length === 0) return null;
  candidates.sort((a, b) => {
    const ra = typeof a.quotaPercent === "number" ? Math.max(0, 100 - a.quotaPercent) : 50;
    const rb = typeof b.quotaPercent === "number" ? Math.max(0, 100 - b.quotaPercent) : 50;
    return rb - ra;
  });
  return candidates[0];
}

// Stack v0.5.38: dashboard order — most quota USED first (usage =
// 100 - quotaPercent); accounts with no quota number go last, so the
// most-drained accounts are always at the top of the cards/table.
// (Different from findBestAvailableAccount above, which treats a
// missing quota as 50 — the middle — when picking a fallback.)
// Applies on top of the existing status/provider filters.
function sortDashboardAccountsByUsage(accs: AccountRecord[]): AccountRecord[] {
  return [...accs].sort((a, b) => {
    const aHas = typeof a.quotaPercent === "number";
    const bHas = typeof b.quotaPercent === "number";
    if (aHas && !bHas) return -1;
    if (!aHas && bHas) return 1;
    if (!aHas && !bHas) return 0;
    const usageA = 100 - (a.quotaPercent as number);
    const usageB = 100 - (b.quotaPercent as number);
    return usageB - usageA;
  });
}

interface GlobalSearchHit {
  kind: "group" | "direct";
  groupId?: string;
  providerId?: string;
  accountUuid?: string;
  topicId?: string | null;
  msgId: string;
  title: string;
  badge: string;
  snippet: string;
  createdAtMs: number;
}

function makeSearchSnippet(content: string, queryLower: string): string {
  const flat = content.replace(/\s+/g, " ").trim();
  const idx = flat.toLowerCase().indexOf(queryLower);
  if (idx < 0) return flat.slice(0, 72);
  const start = Math.max(0, idx - 18);
  const end = Math.min(flat.length, idx + queryLower.length + 46);
  return `${start > 0 ? "…" : ""}${flat.slice(start, end)}${end < flat.length ? "…" : ""}`;
}

function searchAllMessages(state: ManagerSnapshot, rawQuery: string, limit = 24): GlobalSearchHit[] {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return [];
  const hits: GlobalSearchHit[] = [];
  const provMap = new Map(state.providers.map((p) => [p.id, p]));
  const accMap = new Map(state.accounts.map((a) => [`${a.providerId}:${a.uuid}`, a]));
  const extMap = new Map((state.externalAgents ?? []).map((e) => [e.id, e]));

  for (const g of state.groupChats) {
    for (let i = g.messages.length - 1; i >= 0; i -= 1) {
      const m = g.messages[i];
      if (!m.content || !m.content.toLowerCase().includes(q)) continue;
      hits.push({
        kind: "group",
        groupId: g.id,
        msgId: m.id,
        title: g.name,
        badge: m.senderName || (m.role === "user" ? t("我") : t("群聊")),
        snippet: makeSearchSnippet(m.content, q),
        createdAtMs: m.createdAtMs,
      });
    }
  }

  for (const dc of state.cueDirectChats ?? []) {
    const pid = dc.providerId ?? "cue";
    const acc = accMap.get(`${pid}:${dc.accountUuid}`);
    const ext = extMap.get(dc.accountUuid);
    const prov = provMap.get(pid);
    const title = acc?.alias || ext?.name || dc.accountUuid;
    const badge = prov ? t(prov.shortName) : pid;

    for (let i = dc.messages.length - 1; i >= 0; i -= 1) {
      const m = dc.messages[i];
      if (!m.content || !m.content.toLowerCase().includes(q)) continue;
      hits.push({
        kind: "direct",
        providerId: pid,
        accountUuid: dc.accountUuid,
        topicId: null,
        msgId: m.id,
        title,
        badge,
        snippet: makeSearchSnippet(m.content, q),
        createdAtMs: m.createdAtMs,
      });
    }
    for (const topic of dc.archivedTopics ?? []) {
      for (let i = topic.messages.length - 1; i >= 0; i -= 1) {
        const m = topic.messages[i];
        if (!m.content || !m.content.toLowerCase().includes(q)) continue;
        hits.push({
          kind: "direct",
          providerId: pid,
          accountUuid: dc.accountUuid,
          topicId: topic.id,
          msgId: m.id,
          title: `${title} · ${topic.title}`,
          badge,
          snippet: makeSearchSnippet(m.content, q),
          createdAtMs: m.createdAtMs,
        });
      }
    }
  }

  hits.sort((a, b) => b.createdAtMs - a.createdAtMs);
  return hits.slice(0, limit);
}

function collectDashboardAlertItems(state: ManagerSnapshot): Array<{
  acc: AccountRecord;
  providerName: string;
  issueType: "logged_out" | "limited" | "cookie_expired" | "cookie_expiring" | "error";
  issueText: string;
  replacement: AccountRecord | null;
}> {
  const enabledProviders = new Map(
    state.providers.filter((p) => p.enabled).map((p) => [p.id, p])
  );
  const items: Array<{
    acc: AccountRecord;
    providerName: string;
    issueType: "logged_out" | "limited" | "cookie_expired" | "cookie_expiring" | "error";
    issueText: string;
    replacement: AccountRecord | null;
  }> = [];

  for (const acc of state.accounts) {
    const prov = enabledProviders.get(acc.providerId);
    if (!prov) continue;
    const pageError = findAccountPageError(state, acc);
    const presence = resolveAccountPresence(state, acc);
    const cookieInfo = formatCookieExpiry(acc);

    if (acc.authState === "logged_out") {
      items.push({
        acc,
        providerName: t(prov.shortName),
        issueType: "logged_out",
        issueText: t("登录已失效"),
        replacement: findBestAvailableAccount(state, acc.providerId, acc.uuid),
      });
    } else if (pageError) {
      items.push({
        acc,
        providerName: t(prov.shortName),
        issueType: "error",
        issueText: pageError,
        replacement: findBestAvailableAccount(state, acc.providerId, acc.uuid),
      });
    } else if (presence.state === "limited") {
      items.push({
        acc,
        providerName: t(prov.shortName),
        issueType: "limited",
        issueText: t("额度耗尽{0}", presence.resetText ? ` (${presence.resetText})` : ""),
        replacement: findBestAvailableAccount(state, acc.providerId, acc.uuid),
      });
    } else if (cookieInfo && (cookieInfo.tone === "expired" || cookieInfo.tone === "critical")) {
      items.push({
        acc,
        providerName: t(prov.shortName),
        issueType: cookieInfo.tone === "expired" ? "cookie_expired" : "cookie_expiring",
        issueText: cookieInfo.shortText,
        replacement: findBestAvailableAccount(state, acc.providerId, acc.uuid),
      });
    }
  }
  return items;
}

const syncingMsgIds = new Set<string>();

/** Stack v0.5.26 (W4/B6): group-message retry in flight — same shape as
 * syncingMsgIds, so a double-tap cannot fire two retries. */
const retryingMsgIds = new Set<string>();

/** Stack v0.5.38: WA-iPhone-style long-press floating menu for one
 * group message (was a Telegram-style bottom sheet until v0.5.37).
 * Null when closed. Rendered next to renderModal. */
let groupActionSheet: {
  msgId: string;
  senderName: string;
  hasText: boolean;
  canReply: boolean;
  canSync: boolean;
  imageRef: MediaRef | null;
} | null = null;

// Stack v0.5.36 (R21): WA-iPhone-style long-press spotlight — the held
// bubble's screen rect + sanitized HTML, captured when the sheet opens,
// so the held message can be rendered sharp above the blurred backdrop
// (see renderGroupActionSheet). Cleared whenever the sheet closes.
/** Stack v0.5.37 (U4a/U4b): screen rect of the held bubble. Height is
 * part of the rect now — without it a bad rect let the clone grow to
 * full-screen height (screenshot 09:30: 41 px-wide vertical strip). */
type HeldSpotlightRect = { left: number; top: number; width: number; height: number };
let heldSpotlightRect: HeldSpotlightRect | null = null;
let heldSpotlightHtml: string | null = null;
/** Stack v0.5.38: the floating menu + spotlight animate in ONLY on the
 * render that opens the sheet. render() rebuilds #app wholesale, so a
 * plain CSS entry animation would replay on every later render (a new
 * message, a streaming tick) and the menu would keep sliding in.
 * openSheet sets this before its rebuild; render() clears it after
 * refreshHeldSpotlight(). */
let heldMenuAnimateIn = false;
/** Stack v0.5.41 (L1b): final menu placement computed BEFORE the opening
 * render (see computeFinalSpotlightLayout) — renderGroupActionSheet
 * inlines it, so the menu never flashes at the CSS fallback top:8px;
 * left:8px. Null = no precomputed placement (positionHeldMenu is the
 * post-render fallback). Cleared whenever the sheet closes. */
let heldMenuFinalPlacement: HeldMenuPlacement | null = null;
/** Stack v0.5.41 (L1b): geometry key of the last spotlight/menu style
 * write — refreshHeldSpotlight is idempotent and writes nothing when
 * the geometry is unchanged (the 0.5.40 version wrote styles three
 * times per render, painting three intermediate layouts). */
let heldSpotlightAppliedGeom: string | null = null;

/** Stack v0.5.41 (S1): text-select mode — the user picked "Select text"
 * on one bubble and is choosing part of its text to copy. Null when
 * off. The floating bar (renderTextSelectBar) offers Copy / Done. */
let textSelectMode: { msgId: string; groupId: string } | null = null;
/** Stack v0.5.41 (S1): msgId whose bubble text must be selected right
 * after the next render (the sheet-action dispatch closes the sheet
 * first, then render() rebuilds the DOM — the selection can only be
 * applied once the fresh bubble exists). */
let pendingTextSelectMsgId: string | null = null;
/** Stack v0.5.41 (S1): the document-level tap-outside / Escape listener
 * is attached exactly once (bindEvents runs on every render). */
let textSelectOutsideBound = false;
/** Stack v0.5.42 (S1): the document-level sheet-action click listener
 * and the touch/click probes are attached exactly once (bindEvents
 * runs on every render). */
let sheetActionClickBound = false;
let sheetActionProbesBound = false;
/** Stack v0.5.42 (S1): the bindEvents-local sync function, exposed to
 * the once-bound delegated sheet-action handler below — it stays
 * defined inside bindEvents (shared with the error-box Sync button),
 * so bindEvents refreshes this reference on every render and the
 * handler always calls the latest closure. */
let sheetActionSyncById: ((msgId: string) => Promise<void>) | null = null;

function closeGroupActionSheet(): void {
  // Stack v0.5.41 (L1b): un-hide the live row the sheet was holding
  // (refreshHeldSpotlight hides it with visibility:hidden while the
  // sheet is open so the clone does not double with the original).
  // The node is about to be rebuilt by render() anyway; clearing the
  // inline style covers closes that do not re-render immediately.
  const heldMsgId = groupActionSheet?.msgId;
  if (heldMsgId) {
    const liveRow = liveHeldRow(heldMsgId);
    if (liveRow) liveRow.style.visibility = "";
  }
  groupActionSheet = null;
  heldSpotlightRect = null;
  heldSpotlightHtml = null;
  heldMenuAnimateIn = false;
  heldMenuFallbackPoint = null;
  heldSpotlightLoggedGeom = null;
  heldMenuFinalPlacement = null;
  heldSpotlightAppliedGeom = null;
}

/** Stack v0.5.38: dismiss with the exit animation (tap-outside /
 * Cancel only) — the overlay gets .group-action-sheet-closing and is
 * removed after the 120 ms fade/scale-out, so the menu does not just
 * vanish. Action buttons close instantly instead: their action runs
 * right away and provides its own feedback. */
function dismissGroupActionSheetAnimated(): void {
  const overlay = document.querySelector<HTMLElement>("#group-action-sheet-overlay");
  if (!overlay) {
    closeGroupActionSheet();
    render();
    return;
  }
  overlay.classList.add("group-action-sheet-closing");
  // Stack v0.5.42 (S1): the menu is a sibling of the overlay now, so
  // it needs its own closing class (the old descendant selector no
  // longer reaches it).
  document.querySelector<HTMLElement>(".group-action-menu")?.classList.add("group-action-sheet-closing");
  window.setTimeout(() => {
    closeGroupActionSheet();
    render();
  }, 120);
}

/** Stack v0.5.37 (U4a): a spotlight rect is only trusted when it looks
 * like a real message row — wide enough to hold text, and fully inside
 * the viewport. Anything else means the node was detached mid-hold (the
 * wholesale re-render vs the 500 ms long-press timer) and the sheet
 * must render WITHOUT the spotlight (blur only) rather than with a
 * squeezed clone. Stack v0.5.38: the rect is the whole .group-msg row
 * now (avatar + name + bubble), so it is wider than the old
 * bubble-only rect — the 80 px floor still holds. */
function isValidSpotlightRect(r: HeldSpotlightRect): boolean {
  return (
    Number.isFinite(r.left) &&
    Number.isFinite(r.top) &&
    Number.isFinite(r.width) &&
    Number.isFinite(r.height) &&
    r.width >= 80 &&
    r.height >= 20 &&
    r.left >= 0 &&
    r.top >= 0 &&
    r.left + r.width <= window.innerWidth + 1 &&
    r.top + r.height <= window.innerHeight + 1
  );
}

/** Stack v0.5.39 (B2): the long-press point (touch / right-click),
 * so the floating menu can be placed near the finger when the row
 * rect is gone entirely (SS1 Miller: menu stranded at the CSS
 * fallback top:8px; left:8px). Set in the touchstart / contextmenu
 * handlers, cleared when the sheet closes. */
let heldMenuFallbackPoint: { x: number; y: number } | null = null;
/** Stack v0.5.39 (B2/B3): geometry key of the last logged
 * long-press layout, so the Diagnosis log records geometry CHANGES
 * (capture / refresh / menu move) instead of one line per render. */
let heldSpotlightLoggedGeom: string | null = null;

/** Stack v0.5.39 (B2): clamp a spotlight rect into the viewport —
 * a row clipped by the viewport keeps its VISIBLE part as the clone
 * instead of losing the clone entirely (SS1: the old code returned
 * null for any out-of-viewport rect, so the sheet rendered blur +
 * menu only). Null only when the visible part is a sliver (width
 * < 80 or height < 20) or the numbers are not finite. Pure, so the
 * Node geometry test reads it verbatim from this file. */
function clampSpotlightRectToViewport(r: HeldSpotlightRect, vw: number, vh: number): HeldSpotlightRect | null {
  const left = Math.max(0, r.left);
  const top = Math.max(0, r.top);
  const right = Math.min(vw, r.left + r.width);
  const bottom = Math.min(vh, r.top + r.height);
  const width = right - left;
  const height = bottom - top;
  if (!Number.isFinite(width) || !Number.isFinite(height) || width < 80 || height < 20) return null;
  return { left, top, width, height };
}

/** Stack v0.5.40 (L1): center a spotlight rect in the viewport when
 * the row is clipped top/bottom — the 0.5.39 clamp keeps only the
 * visible part as the clone (SS1), so a row near the bottom edge
 * still sits half off-screen (phone test 2026-12-10 15:38 WIB: the
 * "5 files" card's bottom rows were cut off). A rect that already
 * fits fully is returned unchanged (0.5.39 behaviour kept); a
 * clipped rect that fits the viewport is shifted vertically to the
 * center; a rect taller than the viewport is pinned to top:8 (show
 * its top). Left/width never change. Pure, so the Node geometry
 * test reads it verbatim from this file. */
function computeCenteredSpotlightRect(r: HeldSpotlightRect, vw: number, vh: number): HeldSpotlightRect | null {
  if (
    !Number.isFinite(r.left) ||
    !Number.isFinite(r.top) ||
    !Number.isFinite(r.width) ||
    !Number.isFinite(r.height) ||
    !Number.isFinite(vw) ||
    !Number.isFinite(vh)
  )
    return null;
  if (r.top >= 0 && r.top + r.height <= vh) return r;
  if (r.height > vh - 16) return { left: r.left, top: 8, width: r.width, height: r.height };
  const top = Math.max(8, Math.min((vh - r.height) / 2, vh - r.height - 8));
  return { left: r.left, top, width: r.width, height: r.height };
}

/** Stack v0.5.39 (B3): does a placed menu rect intersect the held
 * row rect? Pure (see clampSpotlightRectToViewport). */
function heldMenuIntersectsRow(top: number, left: number, mw: number, mh: number, r: HeldSpotlightRect): boolean {
  return top < r.top + r.height && top + mh > r.top && left < r.left + r.width && left + mw > r.left;
}

/** Stack v0.5.39 (B3): overlap area of a placed menu rect with the
 * held row rect (0 when they do not touch). Pure. */
function heldMenuOverlapArea(top: number, left: number, mw: number, mh: number, r: HeldSpotlightRect): number {
  const xOverlap = Math.max(0, Math.min(left + mw, r.left + r.width) - Math.max(left, r.left));
  const yOverlap = Math.max(0, Math.min(top + mh, r.top + r.height) - Math.max(top, r.top));
  return xOverlap * yOverlap;
}

type HeldMenuPlacement = { top: number; left: number };

/** Stack v0.5.39 (B3): pure floating-menu placement for a held row —
 * the same side preference as 0.5.38 (below when the row sits high,
 * above when it sits low), PLUS the intersection guard: a clamped
 * placement that still covers the row loses to the other side when
 * the other side is clear; when both sides intersect but one side
 * FITS, the smaller overlap wins. The row is NEVER covered when a
 * clear side exists. Stack v0.5.42 (L1b-menu): when NEITHER side
 * fits, there is no minimal-overlap pick anymore — the side
 * preference decides (below when the row sits in the upper half of
 * the viewport, above when it sits in the lower half), so the menu
 * hugs the row's edge instead of landing at top=8 like the old 8,8
 * bug. Pure, so the Node geometry test reads it verbatim from this file. */
function computeHeldMenuPlacement(r: HeldSpotlightRect, mw: number, mh: number, vw: number, vh: number): HeldMenuPlacement {
  const gap = 8;
  const rowBottom = r.top + r.height;
  const rowRight = r.left + r.width;
  const rowCenter = r.left + r.width / 2;
  let left = rowCenter < vw / 2 ? r.left : rowRight - mw;
  left = Math.max(gap, Math.min(left, vw - mw - gap));
  const clampTop = (t: number) => Math.max(gap, Math.min(t, vh - mh - gap));
  const below = clampTop(rowBottom + gap);
  const above = clampTop(r.top - gap - mh);
  const belowFits = rowBottom + gap + mh <= vh - gap;
  const aboveFits = r.top - gap - mh >= gap;
  // Stack v0.5.42 (L1b-menu): NO-FIT branch — neither side fits, so
  // do NOT pick by smallest overlap (0.5.41 did that and landed the
  // menu at top=8, visually identical to the old 8,8 bug). Pick by
  // side preference instead: below when the row sits in the upper
  // half of the viewport, above when it sits in the lower half. The
  // winning side is already clamped to the viewport edge nearest the
  // row (below = vh-mh-gap, above = gap), so the menu hugs the row's
  // edge. top=8 only happens on the above side, i.e. only when the
  // row really is low.
  if (!belowFits && !aboveFits) {
    return { top: r.top < vh / 2 ? below : above, left };
  }
  const first = belowFits || (!aboveFits && vh - (rowBottom + gap) >= r.top - gap) ? below : above;
  const second = first === below ? above : below;
  if (!heldMenuIntersectsRow(first, left, mw, mh, r)) return { top: first, left };
  if (!heldMenuIntersectsRow(second, left, mw, mh, r)) return { top: second, left };
  return heldMenuOverlapArea(first, left, mw, mh, r) <= heldMenuOverlapArea(second, left, mw, mh, r)
    ? { top: first, left }
    : { top: second, left };
}

type HeldMenuSize = { width: number; height: number };
type FinalSpotlightLayout = { spotRect: HeldSpotlightRect; menuTop: number; menuLeft: number };

/** Stack v0.5.41 (L1b): how many items the long-press menu shows for a
 * sheet — Reply + Copy + Select text + Sync + Pin + image actions +
 * Cancel, each gated the same way renderGroupActionSheet gates them.
 * Pure (the menu size estimate below needs it). */
function heldMenuItemCount(sheet: {
  canReply: boolean;
  hasText: boolean;
  canSync: boolean;
  imageRef: MediaRef | null;
}): number {
  return (
    (sheet.canReply ? 1 : 0) +
    (sheet.hasText ? 3 : 0) + // Copy + Select text + Pin
    (sheet.canSync ? 1 : 0) +
    (sheet.imageRef ? 2 : 0) +
    1 // Cancel
  );
}

/** Stack v0.5.41 (L1b): pre-render estimate of the floating menu size,
 * from the item count — title (~30 px) + one 44 px row per item
 * (min-height in CSS) + the Cancel margin + the menu padding. The
 * width sits inside the CSS min/max-width (200–260 px). Used only
 * before the first layout, when the menu cannot be measured yet;
 * refreshHeldSpotlight measures the real menu afterwards. Pure, so
 * the Node geometry test reads it verbatim from this file. */
function estimateHeldMenuSize(itemCount: number): HeldMenuSize {
  const n = Math.max(1, itemCount);
  return { width: 220, height: 12 + 30 + n * 44 + 6 };
}

/** Stack v0.5.41 (L1b): the FINAL long-press layout in ONE call — grow
 * the clone to its full content height (capped to the viewport), center
 * a clipped row, then place the menu from the FINAL rect (B3 guard
 * included via computeHeldMenuPlacement). The 0.5.40 code did these
 * three steps as three sequential style writes (position -> grow ->
 * center -> menu), so the opening render painted three intermediate
 * layouts: the clone at the raw rect, then grown, then centered, and
 * the menu at the CSS 8,8 fallback until positionHeldMenu ran — the
 * double row + misplaced menu + flicker in the 05:53 video. Callers
 * compute this BEFORE the first render and inline the result, so the
 * opening HTML is already final. Pure, so the Node geometry test
 * reads it verbatim from this file. */
function computeFinalSpotlightLayout(rowRect: HeldSpotlightRect, contentHeight: number, menuSize: HeldMenuSize, vw: number, vh: number): FinalSpotlightLayout | null {
  if (
    !Number.isFinite(rowRect.left) ||
    !Number.isFinite(rowRect.top) ||
    !Number.isFinite(rowRect.width) ||
    !Number.isFinite(rowRect.height) ||
    !Number.isFinite(contentHeight) ||
    !Number.isFinite(menuSize.width) ||
    !Number.isFinite(menuSize.height) ||
    !Number.isFinite(vw) ||
    !Number.isFinite(vh)
  )
    return null;
  const maxHeight = Math.max(20, vh - 16);
  const finalHeight = Math.max(rowRect.height, Math.min(contentHeight, maxHeight));
  const grown: HeldSpotlightRect = { left: rowRect.left, top: rowRect.top, width: rowRect.width, height: finalHeight };
  const centered = computeCenteredSpotlightRect(grown, vw, vh);
  if (!centered) return null;
  const placed = computeHeldMenuPlacement(centered, menuSize.width, menuSize.height, vw, vh);
  return { spotRect: centered, menuTop: placed.top, menuLeft: placed.left };
}

/** Stack v0.5.39 (B2): menu placement when there is NO row rect at
 * all — centered on the long-press point, or centered in the viewport
 * when there is no point. Clamped inside the viewport, never the CSS
 * fallback (top:8px; left:8px). Pure, Node-tested like the others. */
function computeHeldMenuFallbackPlacement(mw: number, mh: number, vw: number, vh: number, point: { x: number; y: number } | null): HeldMenuPlacement {
  const gap = 8;
  const top = point ? point.y - mh / 2 : (vh - mh) / 2;
  const left = point ? point.x - mw / 2 : (vw - mw) / 2;
  return {
    top: Math.max(gap, Math.min(top, vh - mh - gap)),
    left: Math.max(gap, Math.min(left, vw - mw - gap)),
  };
}

/** Stack v0.5.39 (B2/B3): log one Diagnosis line for a long-press
 * layout, but only when the geometry actually changed — the layout
 * is recomputed at the end of every render(), so logging every time
 * would flood the ring buffer while the sheet is open. */
function logHeldSpotlightGeom(stage: string): void {
  const menuEl = document.querySelector<HTMLElement>(".group-action-menu");
  const r = heldSpotlightRect;
  const key = r
    ? `${stage}|${Math.round(r.left)},${Math.round(r.top)},${Math.round(r.width)}x${Math.round(r.height)}|menu ${menuEl?.style.top ?? "?"},${menuEl?.style.left ?? "?"}`
    : `${stage}|null`;
  if (key === heldSpotlightLoggedGeom) return;
  heldSpotlightLoggedGeom = key;
  logDiag(`[muse-longpress] ${key}`);
}

/** Stack v0.5.38: the live message ROW for a message id — the whole
 * .group-msg node (avatar + sender name + bubble), not just the
 * bubble. The clone is the full row, so the held message reads as one
 * unit (WA iPhone). Null when the message is gone from the DOM. */
function liveHeldRow(msgId: string): HTMLElement | null {
  const row = document.querySelector<HTMLElement>(
    `.group-msg[data-msg-id="${CSS.escape(msgId)}"]`
  );
  return row && row.isConnected ? row : null;
}

/** Stack v0.5.38: sanitized clone HTML for the spotlight — the whole
 * row this time (see liveHeldRow). Ids are stripped so the clone never
 * duplicates an id in the live DOM. A playing <video> is neutered
 * (src/autoplay/sources removed) so the clone never restarts at 0:00
 * or decodes twice — a plain <video> with no src keeps its box and
 * poster, if any. */
function spotlightHtmlForRow(row: HTMLElement): string {
  const clone = row.cloneNode(true) as HTMLElement;
  // Stack v0.5.42 (L1b-clone): the clone must NEVER inherit the live
  // row's hidden state — refreshHeldSpotlight hides the live row with
  // visibility:hidden while the sheet is open, and a second openSheet
  // cloned the already-hidden row verbatim (0.5.41: the clone was
  // invisible on the phone). Strip visibility (and a display:none,
  // if any) from the clone itself so it is always visible, however
  // many times openSheet runs.
  clone.style.visibility = "";
  if (clone.style.display === "none") clone.style.display = "";
  clone.querySelectorAll("video").forEach((v) => {
    v.removeAttribute("src");
    v.removeAttribute("autoplay");
    v.querySelectorAll("source").forEach((s) => s.remove());
  });
  return clone.outerHTML.replace(/\sid="[^"]*"/g, "").replace(/\sid='[^']*'/g, "");
}

/** Stack v0.5.38: position the floating action menu next to the held
 * row — above the row when the row sits low (the proven 0.5.37
 * failure: a bottom sheet covering the bottom-most message), below
 * it when the row sits high. The held row is NEVER covered: the menu
 * edge stops 8 px clear of the row, and the menu is clamped into the
 * viewport. Horizontally the menu hugs the row's own edge (left edge
 * for a row on the left half, right edge for a row on the right half),
 * clamped to 8 px margins. Runs synchronously at the end of render(),
 * so the menu never flashes at a stale spot.
 * Stack v0.5.39 (B2/B3): the placement math lives in the pure
 * computeHeldMenuPlacement (intersection guard included); when there
 * is NO row rect at all the menu goes near the long-press point (or
 * viewport center) via computeHeldMenuFallbackPlacement — it must
 * never sit at the CSS fallback top:8px; left:8px (SS1 Miller). */
function positionHeldMenu(): void {
  const menuEl = document.querySelector<HTMLElement>(".group-action-menu");
  if (!menuEl) return;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const mw = menuEl.offsetWidth;
  const mh = menuEl.offsetHeight;
  if (mw === 0 || mh === 0) return;
  if (!heldSpotlightRect) {
    // Stack v0.5.39 (B2): no row rect — near the press point / center.
    // (No logDiag here: positionHeldMenu runs at the end of every
    // render(), and the change-gated logHeldSpotlightGeom in
    // refreshHeldSpotlight already records this placement once.)
    const placed = computeHeldMenuFallbackPlacement(mw, mh, vw, vh, heldMenuFallbackPoint);
    menuEl.style.top = `${placed.top}px`;
    menuEl.style.left = `${placed.left}px`;
    return;
  }
  const placed = computeHeldMenuPlacement(heldSpotlightRect, mw, mh, vw, vh);
  menuEl.style.top = `${placed.top}px`;
  menuEl.style.left = `${placed.left}px`;
}

/** Stack v0.5.38: refresh the spotlight clone AND the floating menu
 * from the live row after a re-render — called at the end of render(),
 * after restoreChatMessageScrollPositions(), and after openSheet's
 * rebuild. Only the clone/menu position is touched: never the
 * streaming fast path, never scroll logic. When the row is gone from
 * the DOM the sheet closes (the held message no longer exists).
 * Stack v0.5.39 (B2): when the row is clipped by the viewport the
 * rect is CLAMPED to the visible part (clone kept) instead of hiding
 * the clone and stranding the menu; only a sliver hides the clone,
 * and the menu then goes to the press point. (B3): after the clone
 * mounts, its real content height (scrollHeight) is measured — if
 * the content is taller than the box (SS3: file card clipped by
 * overflow:hidden), the box GROWS to fit (capped to the viewport)
 * before the menu is placed from it. Geometry changes are logged
 * once via logHeldSpotlightGeom (see there).
 * Stack v0.5.41 (L1b): the grow + center + menu placement now happen
 * in ONE pure call (computeFinalSpotlightLayout) and the write is
 * IDEMPOTENT — no style write at all when the geometry is unchanged
 * (the 0.5.40 version wrote styles three times per render, painting
 * three intermediate layouts). The live row is hidden with
 * visibility:hidden while the sheet is open so the clone does not
 * double with the original (video 05:53 frame 0.00s); the layout is
 * kept so scroll never jumps. */
function refreshHeldSpotlight(): void {
  const spotEl = document.querySelector<HTMLElement>(".group-action-sheet-spotlight");
  const menuEl = document.querySelector<HTMLElement>(".group-action-menu");
  if (!groupActionSheet || !heldSpotlightHtml) {
    if (spotEl) spotEl.style.display = "none";
    if (menuEl) menuEl.style.display = "none";
    return;
  }
  const row = liveHeldRow(groupActionSheet.msgId);
  if (!row) {
    // Stack v0.5.38: the held message left the DOM (deleted/trimmed)
    // — close the sheet instead of floating a menu over nothing.
    closeGroupActionSheet();
    render();
    return;
  }
  // Stack v0.5.41 (L1b): hide the ORIGINAL row while the sheet is open
  // — the clone sits above the dimmed backdrop, so a visible original
  // doubles the row (video 05:53: frame 0.00s showed the row twice).
  // visibility:hidden keeps the layout (no scroll jump), unlike
  // display:none. The clone is pointer-events:none, so taps still pass
  // through to the overlay. Restored by closeGroupActionSheet.
  if (row.style.visibility !== "hidden") row.style.visibility = "hidden";
  const r = row.getBoundingClientRect();
  const candidate: HeldSpotlightRect = {
    left: r.left,
    top: r.top,
    width: r.width,
    height: r.height,
  };
  const clamped = isValidSpotlightRect(candidate)
    ? candidate
    : clampSpotlightRectToViewport(candidate, window.innerWidth, window.innerHeight);
  if (!clamped) {
    // No usable visible part — hide only the clone; the menu goes to
    // the press point (B2), never the 8,8 fallback.
    if (spotEl) spotEl.style.display = "none";
    heldSpotlightRect = null;
    positionHeldMenu();
    logHeldSpotlightGeom("refresh-no-rect");
    return;
  }
  // Stack v0.5.41 (L1b): ONE layout computation (grow + center + menu
  // placement, see computeFinalSpotlightLayout) instead of the 0.5.40
  // sequence of three style writes (position -> grow -> center ->
  // menu), each of which could paint. The menu size is measured live
  // when possible; before its first layout the pre-open estimate is
  // used (positionHeldMenu stays the post-render fallback).
  const menuSize: HeldMenuSize =
    menuEl && menuEl.offsetWidth > 0 && menuEl.offsetHeight > 0
      ? { width: menuEl.offsetWidth, height: menuEl.offsetHeight }
      : estimateHeldMenuSize(heldMenuItemCount(groupActionSheet));
  const contentHeight = spotEl ? spotEl.scrollHeight : clamped.height;
  const layout = computeFinalSpotlightLayout(clamped, contentHeight, menuSize, window.innerWidth, window.innerHeight);
  if (!layout) {
    positionHeldMenu();
    logHeldSpotlightGeom("refresh-no-layout");
    return;
  }
  heldSpotlightRect = layout.spotRect;
  heldMenuFinalPlacement = { top: layout.menuTop, left: layout.menuLeft };
  // Idempotent: write styles only when the geometry actually changed —
  // render() rebuilds #app wholesale ~every 450 ms while streaming, and
  // rewriting identical styles each time repaints the overlay (the
  // 0.5s total-flicker frame in the video).
  const geomKey = `${Math.round(layout.spotRect.left)},${Math.round(layout.spotRect.top)},${Math.round(layout.spotRect.width)}x${Math.round(layout.spotRect.height)}|menu ${Math.round(layout.menuTop)},${Math.round(layout.menuLeft)}`;
  // (A hidden clone must still be un-hidden even when the geometry is
  // unchanged — e.g. the row scrolled back after a no-rect pass.)
  if (geomKey === heldSpotlightAppliedGeom && spotEl?.style.display !== "none") return;
  heldSpotlightAppliedGeom = geomKey;
  if (spotEl) {
    if (spotEl.style.display === "none") spotEl.style.display = "";
    spotEl.style.left = `${layout.spotRect.left}px`;
    spotEl.style.top = `${layout.spotRect.top}px`;
    spotEl.style.width = `${layout.spotRect.width}px`;
    spotEl.style.height = `${layout.spotRect.height}px`;
  }
  if (menuEl) {
    menuEl.style.top = `${layout.menuTop}px`;
    menuEl.style.left = `${layout.menuLeft}px`;
  }
  logHeldSpotlightGeom("refresh");
}

/** Stack v0.5.27 (V1/V4): a media attachment as the frontend needs it
 * for native save/share/open — the cache file name (R1, Rust) plus the
 * ids needed to materialize a legacy data: URL attachment. */
type MediaRef = {
  cacheFile: string | null;
  mimeType: string | null;
  name: string;
  groupId: string | null;
  msgId: string | null;
  mediaIndex: number | null;
  url: string;
};

/** Stack v0.5.27 (V1): videos that already failed to decode, keyed by
 * msgId + media index. Remembered for the session so reopening a group
 * never auto-decodes them again; the failed button may still retry,
 * at most MAX_VIDEO_RETRIES times per group view. */
const failedVideoKeys = new Set<string>();
/** Stack v0.5.31: media (image or video) whose cache file is gone and
 * cannot be rebuilt (repair_media_attachment → "gone"): keyed like
 * videoKey (msgId:index), session-scoped. Rendered as an honest
 * placeholder instead of a retry button that can only fail again. */
const lostMediaKeys = new Set<string>();
const videoRetryCounts = new Map<string, number>();
/** Stack v0.5.28 (S6): render failures already written to the Diagnosis
 * log, keyed by media src / video key (+ retry attempt for video).
 * A re-render rebuilds the DOM, so without this the same broken image
 * would log once per render. */
const loggedRenderFailures = new Set<string>();
const MAX_VIDEO_RETRIES = 2;
let lastVideoGroupId: string | null = null;
function videoKey(msgId: string, mediaIndex: number): string {
  return `${msgId}:${mediaIndex}`;
}

/** Stack v0.5.31: "this media is gone for good" placeholder (system
 * Clear cache / eviction wiped the file and nothing can rebuild it). */
function renderLostMediaPlaceholder(key: string): string {
  return `<div class="group-media-lost" data-media-lost="${escapeHtml(key)}">${escapeHtml(
    t("媒体已不在此设备上，请让成员重新发送")
  )}</div>`;
}

/** Stack v0.5.27 (V9): A3 store load-failed state (backend flag from
 * 0.5.26). Null = the command is not exposed / state unknown, so no
 * banner is shown; true = show the recover/discard banner in Me. */
let storeLoadFailed: boolean | null = null;
let storeLoadFailedDismissed = false;
async function checkStoreLoadFailed(): Promise<void> {
  try {
    storeLoadFailed = await invoke<boolean>("store_load_failed");
  } catch {
    // Command not exposed yet (R3) — stay hidden, never crash startup.
    storeLoadFailed = null;
    return;
  }
  if (storeLoadFailed) rerenderPreservingScroll();
}

/** Stack v0.5.30 (D4): in-app video fullscreen overlay (same pattern as
 * the image lightbox below). The native path is dead: the generated
 * RustWebChromeClient.onShowCustomView immediately calls
 * onCustomViewHidden, so video.requestFullscreen() can never show
 * anything in this WebView — the old requestVideoFullscreen fell back
 * to a silent play(). The overlay instead renders a second <video>
 * with the same source; startAt/paused survive re-renders (a render
 * rebuilds #app, which also resets the inline player to its poster). */
let videoFullscreen: {
  url: string;
  name: string;
  startAt: number;
  paused: boolean;
} | null = null;

/** Stack v0.5.26 (W4/D4): in-app media lightbox. Items are the images
 * currently on screen (group or direct), in DOM order. Stack v0.5.27
 * (V4): each item also carries its cache identity so the Unduh/Bagikan
 * buttons can save/share it natively. */
let mediaLightbox: {
  items: Array<{
    url: string;
    name: string;
    cacheFile: string | null;
    mimeType: string | null;
    msgId: string | null;
    mediaIndex: number | null;
    groupId: string | null;
  }>;
  index: number;
  zoomed: boolean;
} | null = null;

/** Stack v0.5.26 (W4/B8): diagnosis log viewer — view-only text filter
 * (applied straight to the <pre>, no re-render so focus is kept) and an
 * expanded overlay mode. */
let diagLogFilter = "";
let diagLogExpanded = false;

/** Stack v0.5.25 (F7): client-side bound for the manual "Sync reply"
 * button — the backend re-poll is a single history fetch (no 240 s poll
 * loop), so a sync that has not settled in 2 minutes is stuck, not
 * waiting for a late reply. The race in the click handler lets the
 * spinner clear at this bound; the underlying invoke keeps running and
 * its late result still lands via callCommand. */
const SYNC_MSG_TIMEOUT_MS = 120_000;

const THEME_STORAGE_KEY = "maam_theme_mode";
const systemDarkQuery = window.matchMedia("(prefers-color-scheme: dark)");
let themeMode: ThemeMode = loadSavedThemeMode();
let nativeLanguageUpdate = Promise.resolve();

function syncNativeLanguage(): Promise<void> {
  const language = getLanguage();
  nativeLanguageUpdate = nativeLanguageUpdate
    .then(() => invoke<void>("set_app_language", { language }))
    .catch((err) => {
      // Stack v0.5.8: don't swallow the failure — a failed sync leaves the
      // backend (group prompts, notifications, toasts) in the previous
      // language, which is exactly how Chinese text leaked back in.
      console.warn("set_app_language failed", err);
      if (snapshot) {
        snapshot.notice = t("同步应用语言失败，群聊提示可能仍用旧语言");
        rerenderPreservingScroll();
      }
    });
  return nativeLanguageUpdate;
}

function loadSavedThemeMode(): ThemeMode {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") {
      return raw;
    }
  } catch {
    // ignore storage errors
  }
  return "system";
}

function effectiveTheme(): "light" | "dark" {
  if (themeMode === "system") {
    return systemDarkQuery.matches ? "dark" : "light";
  }
  return themeMode;
}

function applyTheme(): void {
  const effective = effectiveTheme();
  document.documentElement.dataset.theme = effective;
  void invoke("set_app_theme", {
    mode: themeMode,
    effectiveDark: effective === "dark",
  }).catch(() => {});
}

function themeLabel(mode: ThemeMode): string {
  if (mode === "dark") return t("深色");
  if (mode === "light") return t("浅色");
  return t("跟随");
}

function themeIcon(mode: ThemeMode): string {
  if (mode === "dark") return ICON_THEME_DARK;
  if (mode === "light") return ICON_THEME_LIGHT;
  return ICON_THEME_SYSTEM;
}

function cycleThemeMode(): void {
  themeMode = themeMode === "system" ? "light" : themeMode === "light" ? "dark" : "system";
  try {
    localStorage.setItem(THEME_STORAGE_KEY, themeMode);
  } catch {
    // ignore storage errors
  }
  applyTheme();
  rerenderPreservingScroll();
}

applyTheme();
systemDarkQuery.addEventListener("change", () => {
  if (themeMode === "system") {
    applyTheme();
    if (snapshot) {
      rerenderPreservingScroll();
    }
  }
});

let snapshot: ManagerSnapshot | null = null;
let modal: ModalMode = { kind: "none" };
let optimisticSwitching: AccountKey | null = null;
let busy = false;
let viewMode: "provider" | "groups" = "provider";
let mobileGroupListOpen = false;
/** Stack v0.5.7 (item 7): double-tap-to-exit window for the Android back button. */
let androidBackConfirmUntil = 0;
/** Stack v0.5.13 (P0-2): in-app diagnostic log viewer state. The lines
 * come from the Rust ring buffer (get_diag_log) — the [muse-sidechat]
 * history-shape log is invisible on release Android otherwise. */
let diagLogOpen = false;
let diagLogLines: string[] | null = null;
let diagLogBusy = false;
type MobileTab = "messages" | "contacts" | "me";
let mobileTab: MobileTab = "messages";
let mobileQuickMenuOpen = false;
let mobileContactQuery = "";
let mobileMessagesQuery = "";
let mobileGroupToolsOpen = false;
// Stack v0.5.18 (c): WA-style "..." dropdown in the mobile group header.
let mobileGroupHeaderMenuOpen = false;

/** Stack v0.5.30 (D10): open/close the "..." header menu WITHOUT
 * rebuilding all of #app — the menu is always in the DOM now (hidden
 * with .is-closed when shut), so this just flips classes. The
 * entrance animation runs only on the closed -> open transition; a
 * plain render() rebuilds the menu without .animate-in, so it never
 * replays while a member is replying (same gating as
 * .wx-detail-drawer.animate-in, v0.5.25 F10). Falls back to a full
 * rerenderPreservingScroll() when the menu element is not on screen
 * (e.g. the toggle fired outside the group stage). */
function setMobileHeaderMenuOpen(open: boolean): void {
  const wasOpen = mobileGroupHeaderMenuOpen;
  mobileGroupHeaderMenuOpen = open;
  const menuEl = document.querySelector<HTMLElement>(".wx-mob-header-menu");
  if (!menuEl) {
    rerenderPreservingScroll();
    return;
  }
  menuEl.classList.toggle("is-open", open);
  menuEl.classList.toggle("is-closed", !open);
  menuEl.classList.remove("animate-in");
  if (open && !wasOpen) {
    // Force a reflow so the animation starts from its first frame.
    void menuEl.offsetWidth;
    menuEl.classList.add("animate-in");
  }
  document
    .querySelector("#mobile-group-tools-toggle-btn")
    ?.classList.toggle("active", open);
}
// Stack v0.5.18 (b): member-list expand state, reset when the drawer reopens.
let mobileMembersExpanded = false;
let desktopMembersExpanded = false;
const MOBILE_COLLAPSED_GROUPS_KEY = "maam.mobile.collapsedGroups";
const DESKTOP_COLLAPSED_GROUPS_KEY = "maam.desktop.collapsedGroups";
const DESKTOP_PINNED_IDS_KEY = "maam.desktop.pinnedIds";
const DESKTOP_SIDEBAR_LAYOUT_KEY = "maam_desktop_sidebar_layout_v1";
const DESKTOP_RAIL_DEFAULT_W = 72;
const DESKTOP_RAIL_MIN_W = 52;
const DESKTOP_RAIL_MAX_W = 124;
const DESKTOP_RAIL_COLLAPSE_THRESHOLD = 36;
const DESKTOP_LIST_DEFAULT_W = 268;
const DESKTOP_LIST_MIN_W = 180;
const DESKTOP_LIST_MAX_W = 400;
const DESKTOP_LIST_COLLAPSE_THRESHOLD = 130;

const REPLY_SOUND_PRESETS = [
  { id: "crystal", label: "清脆琉璃", src: "/sounds/crystal.mp3" },
  { id: "pop", label: "轻快气泡", src: "/sounds/pop.mp3" },
  { id: "marimba", label: "温暖木琴", src: "/sounds/marimba.mp3" },
  { id: "piano", label: "柔和钢琴", src: "/sounds/piano.mp3" },
] as const;

function resolveReplySoundPreset(id?: string | null) {
  const normalized = (id || "").trim().toLowerCase();
  return REPLY_SOUND_PRESETS.find((item) => item.id === normalized) ?? REPLY_SOUND_PRESETS[0];
}

let sharedNotifyAudioCtx: AudioContext | null = null;
let sharedNotifyAudioEl: HTMLAudioElement | null = null;
let sharedNotifyAudioStopTimer: number | null = null;
let lastReplySoundAt = 0;

function ensureNotifyAudioContext(): AudioContext | null {
  try {
    const Ctor =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!Ctor) return null;
    if (!sharedNotifyAudioCtx || sharedNotifyAudioCtx.state === "closed") {
      sharedNotifyAudioCtx = new Ctor();
    }
    if (sharedNotifyAudioCtx.state === "suspended") {
      void sharedNotifyAudioCtx.resume().catch(() => {});
    }
    return sharedNotifyAudioCtx;
  } catch {
    return null;
  }
}

async function playBuiltInChime(vol: number): Promise<void> {
  const ctx = ensureNotifyAudioContext();
  if (!ctx || vol <= 0) return;
  if (ctx.state === "suspended") {
    try {
      await ctx.resume();
    } catch {
    }
  }
  const t0 = ctx.currentTime;
  const master = ctx.createGain();
  master.gain.setValueAtTime(1, t0);
  const compressor = ctx.createDynamicsCompressor();
  compressor.threshold.setValueAtTime(-12, t0);
  compressor.knee.setValueAtTime(12, t0);
  compressor.ratio.setValueAtTime(6, t0);
  master.connect(compressor);
  compressor.connect(ctx.destination);

  const playNote = (
    freq: number,
    startOffset: number,
    duration: number,
    mainPeak: number,
    harmonicPeak: number
  ) => {
    const osc = ctx.createOscillator();
    const osc2 = ctx.createOscillator();
    const g1 = ctx.createGain();
    const g2 = ctx.createGain();
    osc.type = "triangle";
    osc.frequency.setValueAtTime(freq, t0 + startOffset);
    osc2.type = "sine";
    osc2.frequency.setValueAtTime(freq * 2, t0 + startOffset);

    g1.gain.setValueAtTime(0.0001, t0 + startOffset);
    g1.gain.exponentialRampToValueAtTime(Math.max(0.001, mainPeak), t0 + startOffset + 0.014);
    g1.gain.exponentialRampToValueAtTime(0.0001, t0 + startOffset + duration);

    g2.gain.setValueAtTime(0.0001, t0 + startOffset);
    g2.gain.exponentialRampToValueAtTime(Math.max(0.001, harmonicPeak), t0 + startOffset + 0.012);
    g2.gain.exponentialRampToValueAtTime(0.0001, t0 + startOffset + duration * 0.85);

    osc.connect(g1);
    osc2.connect(g2);
    g1.connect(master);
    g2.connect(master);
    osc.start(t0 + startOffset);
    osc2.start(t0 + startOffset);
    osc.stop(t0 + startOffset + duration + 0.03);
    osc2.stop(t0 + startOffset + duration + 0.03);
  };

  playNote(880, 0, 0.18, 0.58 * vol, 0.24 * vol);
  playNote(1318.51, 0.11, 0.28, 0.62 * vol, 0.24 * vol);
}

function playReplyNotificationSound(
  force = false,
  override?: { volume?: number; preset?: string | null; customDataUrl?: string | null }
): void {
  const now = Date.now();
  if (!force && now - lastReplySoundAt < 1200) return;
  lastReplySoundAt = now;

  const rawVol = override?.volume ?? snapshot?.settings?.replySoundVolume ?? 85;
  const vol = Math.max(0, Math.min(100, rawVol)) / 100;
  if (vol <= 0) return;

  const customDataUrl =
    override && "customDataUrl" in override
      ? override.customDataUrl ?? null
      : snapshot?.settings?.replySoundCustomDataUrl ?? null;

  const preset = resolveReplySoundPreset(
    override && "preset" in override ? override.preset : snapshot?.settings?.replySoundPreset
  );
  const audioSrc =
    customDataUrl && customDataUrl.startsWith("data:audio/") ? customDataUrl : preset.src;

  void (async () => {
    try {
      if (sharedNotifyAudioStopTimer !== null) {
        clearTimeout(sharedNotifyAudioStopTimer);
        sharedNotifyAudioStopTimer = null;
      }
      if (sharedNotifyAudioEl) {
        sharedNotifyAudioEl.pause();
        sharedNotifyAudioEl.currentTime = 0;
      }
      const audio = new Audio(audioSrc);
      audio.volume = vol;
      sharedNotifyAudioEl = audio;
      sharedNotifyAudioStopTimer = window.setTimeout(() => {
        if (sharedNotifyAudioEl === audio) {
          audio.pause();
          audio.currentTime = 0;
        }
        sharedNotifyAudioStopTimer = null;
      }, 4000);
      await audio.play();
      return;
    } catch {
    }
    try {
      const ctx = ensureNotifyAudioContext();
      if (ctx) {
        if (ctx.state === "suspended") await ctx.resume();
        const res = await fetch(audioSrc);
        const buf = await res.arrayBuffer();
        const decoded = await ctx.decodeAudioData(buf);
        const src = ctx.createBufferSource();
        src.buffer = decoded;
        const gain = ctx.createGain();
        gain.gain.value = vol;
        src.connect(gain);
        gain.connect(ctx.destination);
        src.start(0, 0, Math.min(4, decoded.duration || 4));
        return;
      }
    } catch {
    }
    await playBuiltInChime(vol);
  })();
}

type DesktopSidebarLayout = {
  railVisible: boolean;
  listVisible: boolean;
  railWidth: number;
  listWidth: number;
};

function loadDesktopSidebarLayout(): DesktopSidebarLayout {
  const def: DesktopSidebarLayout = {
    railVisible: true,
    listVisible: true,
    railWidth: DESKTOP_RAIL_DEFAULT_W,
    listWidth: DESKTOP_LIST_DEFAULT_W,
  };
  try {
    const raw = localStorage.getItem(DESKTOP_SIDEBAR_LAYOUT_KEY);
    if (!raw) return def;
    const p = JSON.parse(raw) as Partial<DesktopSidebarLayout>;
    return {
      railVisible: typeof p.railVisible === "boolean" ? p.railVisible : true,
      listVisible: typeof p.listVisible === "boolean" ? p.listVisible : true,
      railWidth:
        typeof p.railWidth === "number" && Number.isFinite(p.railWidth)
          ? Math.max(DESKTOP_RAIL_MIN_W, Math.min(DESKTOP_RAIL_MAX_W, Math.round(p.railWidth)))
          : DESKTOP_RAIL_DEFAULT_W,
      listWidth:
        typeof p.listWidth === "number" && Number.isFinite(p.listWidth)
          ? Math.max(DESKTOP_LIST_MIN_W, Math.min(DESKTOP_LIST_MAX_W, Math.round(p.listWidth)))
          : DESKTOP_LIST_DEFAULT_W,
    };
  } catch {
    return def;
  }
}

let desktopSidebarLayout: DesktopSidebarLayout = loadDesktopSidebarLayout();
let desktopLayoutAnimTimer: number | null = null;
let desktopBackendWidthRaf: number | null = null;
let lastSyncedDesktopLayoutKey = "";

function saveDesktopSidebarLayout(): void {
  try {
    localStorage.setItem(DESKTOP_SIDEBAR_LAYOUT_KEY, JSON.stringify(desktopSidebarLayout));
  } catch {
  }
}

function getEffectiveRailWidth(): number {
  return desktopSidebarLayout.railVisible ? desktopSidebarLayout.railWidth : 0;
}

function getEffectiveListWidth(): number {
  const raw = desktopSidebarLayout.listVisible ? desktopSidebarLayout.listWidth : 0;
  if (raw <= 0) return 0;
  const vw = window.innerWidth;
  if (Number.isFinite(vw) && vw > 320) {
    const rw = getEffectiveRailWidth();
    const maxList = Math.max(0, Math.floor(vw - rw - 260));
    return Math.min(raw, maxList);
  }
  return raw;
}

function getDesktopLeftPaneWidth(): number {
  return getEffectiveRailWidth() + getEffectiveListWidth();
}

const UI_ZOOM_MIN = 70;
const UI_ZOOM_MAX = 150;
const UI_ZOOM_STEP = 5;
const UI_ZOOM_PRESETS = [80, 90, 100, 110, 125] as const;

function clampUiZoomPercent(v?: number | null): number {
  const raw = Number(v);
  if (!Number.isFinite(raw)) return 100;
  return Math.max(UI_ZOOM_MIN, Math.min(UI_ZOOM_MAX, Math.round(raw)));
}

function syncAndroidDocumentZoom(zoomPercent: number): void {
  if (snapshot?.platform !== "android") return;
  const clamped = clampUiZoomPercent(zoomPercent);
  document.documentElement.style.zoom = clamped === 100 ? "" : String(clamped / 100);
}

function scheduleDesktopLayoutSyncAfterZoom(): void {
  if (!snapshot || isMobilePlatform(snapshot.platform)) return;
  lastSyncedDesktopLayoutKey = "";
  requestAnimationFrame(() => {
    syncDesktopLeftPaneWidthToBackend(true);
  });
  window.setTimeout(() => {
    lastSyncedDesktopLayoutKey = "";
    syncDesktopLeftPaneWidthToBackend(true);
  }, 80);
}

async function applyFrontendUiZoom(zoomPercent: number, persist: boolean): Promise<void> {
  const clamped = clampUiZoomPercent(zoomPercent);
  syncAndroidDocumentZoom(clamped);
  try {
    const nextSnap = await invoke<ManagerSnapshot>("set_ui_zoom", {
      zoomPercent: clamped,
      persist,
    });
    if (persist) {
      snapshot = nextSnap;
      syncViewModeFromSnapshot(nextSnap);
      if (modal.kind === "settings") {
        modal.uiZoomPercent = clamped;
      }
      rerenderPreservingScroll();
    }
  } catch {
  }
  scheduleDesktopLayoutSyncAfterZoom();
}

function syncDesktopLeftPaneWidthToBackend(immediate = false): void {
  if (!snapshot || isMobilePlatform(snapshot.platform)) return;
  const push = () => {
    desktopBackendWidthRaf = null;
    if (!snapshot || isMobilePlatform(snapshot.platform)) return;
    const stageEl = document.querySelector<HTMLElement>(".wx-stage");
    const headerEl = document.querySelector<HTMLElement>(".wx-stage-header");
    const rawWidth = stageEl
      ? stageEl.getBoundingClientRect().left
      : getDesktopLeftPaneWidth();
    const rawTop = headerEl ? headerEl.getBoundingClientRect().bottom : 52;
    const width = Number.isFinite(rawWidth) ? Math.max(0, rawWidth) : getDesktopLeftPaneWidth();
    const topOffset = Number.isFinite(rawTop) && rawTop > 0 ? rawTop : 52;
    const vw = Number.isFinite(window.innerWidth) ? window.innerWidth : 0;
    const vh = Number.isFinite(window.innerHeight) ? window.innerHeight : 0;
    const key = `${width.toFixed(1)}|${topOffset.toFixed(1)}|${vw.toFixed(1)}|${vh.toFixed(1)}`;
    if (lastSyncedDesktopLayoutKey === key) return;
    lastSyncedDesktopLayoutKey = key;
    void invoke<void>("set_desktop_left_pane_width", {
      width,
      topOffset,
      viewportWidth: vw > 0 ? vw : undefined,
      viewportHeight: vh > 0 ? vh : undefined,
    }).catch(() => {});
  };
  if (immediate) {
    if (desktopBackendWidthRaf !== null) {
      cancelAnimationFrame(desktopBackendWidthRaf);
      desktopBackendWidthRaf = null;
    }
    push();
    return;
  }
  if (desktopBackendWidthRaf === null) {
    desktopBackendWidthRaf = requestAnimationFrame(push);
  }
}

function applyDesktopSidebarDom(animate = false): void {
  const shell = document.querySelector<HTMLElement>(".desktop-shell.wx-desktop");
  if (!shell) return;
  if (desktopLayoutAnimTimer !== null) {
    clearTimeout(desktopLayoutAnimTimer);
    desktopLayoutAnimTimer = null;
  }
  if (animate) {
    shell.classList.add("wx-layout-animating");
    desktopLayoutAnimTimer = window.setTimeout(() => {
      shell.classList.remove("wx-layout-animating");
      desktopLayoutAnimTimer = null;
    }, 180);
  } else {
    shell.classList.remove("wx-layout-animating");
  }

  const rw = getEffectiveRailWidth();
  const lw = getEffectiveListWidth();
  const isMac = snapshot?.platform === "macos";
  const safePx = isMac ? 78 : 0;
  const listSearchPl = desktopSidebarLayout.listVisible ? Math.max(10, safePx - rw) : 10;
  const stageHeaderPl = desktopSidebarLayout.listVisible
    ? 16
    : Math.max(16, safePx - rw);

  shell.style.setProperty("--wx-rail-w", `${rw}px`);
  shell.style.setProperty("--wx-list-w", `${lw}px`);
  shell.style.setProperty("--wx-list-search-pl", `${listSearchPl}px`);
  shell.style.setProperty("--wx-stage-header-pl", `${stageHeaderPl}px`);

  const rail = shell.querySelector<HTMLElement>(".wx-rail");
  if (rail) {
    rail.classList.toggle("is-collapsed", !desktopSidebarLayout.railVisible);
    rail.classList.toggle("is-compact", rw > 0 && rw <= 58);
    rail.classList.toggle("is-wide", rw >= 95);
  }
  const railResizer = shell.querySelector<HTMLElement>("#wx-rail-resizer");
  if (railResizer) {
    railResizer.style.display = desktopSidebarLayout.railVisible ? "" : "none";
  }

  const listCol = shell.querySelector<HTMLElement>(".wx-middle-col");
  if (listCol) {
    listCol.classList.toggle("is-collapsed", !desktopSidebarLayout.listVisible);
    listCol.classList.toggle("is-narrow", lw > 0 && lw < 215);
  }
  const listResizer = shell.querySelector<HTMLElement>("#wx-list-resizer");
  if (listResizer) {
    listResizer.style.display = desktopSidebarLayout.listVisible ? "" : "none";
  }

  shell.querySelectorAll<HTMLElement>("[data-toggle-desktop-pane='rail']").forEach((btn) => {
    btn.classList.toggle("active", desktopSidebarLayout.railVisible);
  });
  shell.querySelectorAll<HTMLElement>("[data-toggle-desktop-pane='list']").forEach((btn) => {
    btn.classList.toggle("active", desktopSidebarLayout.listVisible);
  });
}

function loadStringSetStorage(key: string): string[] {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveStringSetStorage(key: string, values: Set<string>): void {
  try {
    localStorage.setItem(key, JSON.stringify([...values]));
  } catch {
    // ignore storage errors
  }
}

const CHAT_PLATFORM_FILTER_KEY = "maam_chat_platform_filter_v1";
let chatPlatformFilter: string = (() => {
  try {
    return localStorage.getItem(CHAT_PLATFORM_FILTER_KEY) || "all";
  } catch {
    return "all";
  }
})();
let lastChatFilterBarScrollLeft = 0;

function setChatPlatformFilter(next: string): void {
  chatPlatformFilter = next;
  try {
    localStorage.setItem(CHAT_PLATFORM_FILTER_KEY, next);
  } catch {
    // ignore storage errors
  }
}

const mobileCollapsedGroups = new Set<string>(loadStringSetStorage(MOBILE_COLLAPSED_GROUPS_KEY));
type DesktopTab = "chats" | "contacts" | "pools";
let desktopTab: DesktopTab = "chats";
let desktopSearchQuery = "";
let desktopQuickMenuOpen = false;
let desktopDrawerOpen = false;
let groupTargetPopoverOpen = false;
const desktopCollapsedGroups = new Set<string>(loadStringSetStorage(DESKTOP_COLLAPSED_GROUPS_KEY));
const desktopPinnedIds = new Set<string>(loadStringSetStorage(DESKTOP_PINNED_IDS_KEY));

function canShowDesktopDrawer(): boolean {
  return desktopDrawerOpen && window.innerWidth - getDesktopLeftPaneWidth() >= 620;
}

async function setDesktopDrawerOpen(open: boolean): Promise<void> {
  desktopDrawerOpen = open;
  // Stack v0.5.18 (b): a freshly opened drawer starts capped at 5 members.
  if (open) desktopMembersExpanded = false;
  try {
    await invoke<void>("set_desktop_drawer_open", { open });
  } catch {
  }
  rerenderPreservingScroll();
}

function saveCollapsedMobileGroups(): void {
  saveStringSetStorage(MOBILE_COLLAPSED_GROUPS_KEY, mobileCollapsedGroups);
}

function resolveElementProviderId(el: HTMLElement | null, fallback: ProviderId): ProviderId {
  const pid =
    el?.dataset.providerId ||
    el?.closest<HTMLElement>("[data-provider-id]")?.dataset.providerId;
  return (pid as ProviderId) || fallback;
}
let lastGroupListScroll = 0;
/** Stack v0.5.30 (D9): saved scrollTop of the mobile group-settings
 * drawer — secondary to the flex-shrink fix above; keeps the drawer
 * from snapping back to the top when render() rebuilds #app. Reset to
 * 0 while the drawer is closed so a fresh open starts at the top. */
let mobileGroupDrawerScrollTop = 0;
let shouldAnimateModal = false;
/** Stack v0.5.25 (F10): ids of group messages already painted, so only
 * newly arrived bubbles play the entrance animation — render() rebuilds
 * #app wholesale, so an animation on every bubble would replay on each
 * snapshot update. Seeded per group: switching groups (or first paint)
 * shows the history without animating it. */
const seenGroupMsgIds = new Set<string>();
let seenGroupMsgGroupId: string | null = null;
let modalOverlayScrollTop = 0;
let groupMemberPickerScrollTop = 0;
let modalCardScrollTop = 0;
/** Stack v0.5.37 (D2): saved scrollTop of the dashboard list
 * (.dash-table-wrap) — re-renders (e.g. quota refresh) used to snap
 * it back to the top. */
let dashTableScrollTop = 0;
/** Stack v0.5.37 (X5): whether the group composer had focus when a
 * modal opened — focus returns to it when the modal closes. */
let chatInputFocusedBeforeModal = false;

function modalOverlayClass(): string {
  return shouldAnimateModal ? "inline-modal animate-in" : "inline-modal";
}
const groupDrafts: Record<string, string> = {};
const groupTargets: Record<string, AccountKey[]> = {};
const groupAutoChannels: Record<string, string[]> = {};
/** Stack v0.5.6 (item 6): swipe-to-reply target per group — the member
 * message being replied to. Cleared when the reply is sent. */
const groupReplyTo: Record<
  string,
  { msgId: string; senderKey: AccountKey; senderName: string; snippet: string }
> = {};
/** Stack v0.5.6 (item 2): accounts whose verification banner the user
 * dismissed on the Messages list this session (reappears next cold start
 * if the session is still dead). */
const dismissedVerifyBannerUuids = new Set<string>();
/** Stack v0.5.6 (item 8): pull-to-refresh in flight on the Messages list. */
let ptrRefreshing = false;
/** Stack v0.5.14 (Kontak refresh): quota sync in flight from the
 * Contacts tab refresh button (same trigger_quota_sync as the
 * Messages pull-to-refresh). */
let contactsRefreshing = false;

/** Quick tasks (Stack v0.5.4): chips on Messages prefill the group composer. */
const QUICK_TASKS: Array<{ id: string; label: string; template: string; mode: GroupWorkflowMode }> = [
  {
    id: "summarize",
    label: "总结",
    template: "请简明扼要地总结以下文本，只保留要点：\n\n",
    mode: "parallel",
  },
  {
    id: "translate",
    label: "翻译",
    template: "请把以下文本自然地翻译成印尼语：\n\n",
    mode: "parallel",
  },
  {
    id: "draft",
    label: "写草稿",
    template: "请为以下文本写一份草稿，整洁且可直接发送：\n\n",
    mode: "review",
  },
  {
    id: "code",
    label: "检查代码",
    template: "请检查以下代码：找出 bug、安全问题并给出改进建议：\n\n",
    mode: "review",
  },
];
let pendingQuickTask: { template: string; mode: GroupWorkflowMode } | null = null;

/** Reminders (Stack v0.5.4): session-expired (daily), token ≥85% (weekly),
 *  backup older than 14 days. Throttled in localStorage; dismissible. */
const REMINDER_DAY_MS = 24 * 60 * 60 * 1000;
function reminderTodayKey(): string {
  return new Date().toISOString().slice(0, 10);
}
function reminderWeekKey(): string {
  const now = new Date();
  const year = now.getFullYear();
  const week = Math.floor((now.getTime() - new Date(year, 0, 1).getTime()) / (7 * REMINDER_DAY_MS));
  return `${year}-W${week}`;
}
function reminderShown(key: string, value: string): boolean {
  try {
    return localStorage.getItem(key) === value;
  } catch {
    return false;
  }
}
function markReminderShown(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // ignore
  }
}
function getLastBackupMs(): number {
  try {
    return Number(localStorage.getItem("stack_last_backup_ms") ?? "0") || 0;
  } catch {
    return 0;
  }
}
function markBackupDone(): void {
  try {
    localStorage.setItem("stack_last_backup_ms", String(Date.now()));
  } catch {
    // ignore
  }
}

type MeReminderItem =
  | { kind: "session"; providerId: string; uuid: string; label: string }
  | { kind: "token"; providerId: string; uuid: string; label: string; usage: number }
  | { kind: "backup"; label: string };

function collectMeReminders(state: ManagerSnapshot): MeReminderItem[] {
  const items: MeReminderItem[] = [];
  const today = reminderTodayKey();
  const week = reminderWeekKey();
  for (const acc of state.accounts) {
    if (acc.authState === "logged_out") {
      const key = `stack_reminder_session_${acc.uuid}`;
      if (!reminderShown(key, today)) {
        items.push({ kind: "session", providerId: acc.providerId, uuid: acc.uuid, label: acc.alias || acc.providerId });
      }
    }
    if (typeof acc.quotaPercent === "number") {
      const usage = 100 - acc.quotaPercent;
      if (usage >= 85) {
        const key = `stack_reminder_token_${acc.uuid}`;
        if (!reminderShown(key, week)) {
          items.push({ kind: "token", providerId: acc.providerId, uuid: acc.uuid, label: acc.alias || acc.providerId, usage });
        }
      }
    }
  }
  if (Date.now() - getLastBackupMs() > 14 * REMINDER_DAY_MS) {
    if (!reminderShown("stack_reminder_backup", today)) {
      items.push({ kind: "backup", label: "" });
    }
  }
  return items;
}

function renderMeReminders(state: ManagerSnapshot): string {
  const items = collectMeReminders(state);
  if (items.length === 0) return "";
  const rows = items
    .map((item) => {
      if (item.kind === "session") {
        return `
          <div class="me-reminder-card">
            <span class="me-reminder-icon">${ICON_REFRESH}</span>
            <div class="me-reminder-main">
              <div class="me-reminder-title">${escapeHtml(t("会话已过期：{0}", item.label))}</div>
              <div class="me-reminder-sub">${escapeHtml(t("登录已失效，请重新登录以继续使用。"))}</div>
            </div>
            <button class="btn primary me-reminder-action" type="button" data-reminder-action="session" data-reminder-provider="${escapeHtml(item.providerId)}" data-reminder-uuid="${escapeHtml(item.uuid)}">${tHtml("重新登录")}</button>
            <button class="me-reminder-dismiss" type="button" data-reminder-dismiss="session" data-reminder-uuid="${escapeHtml(item.uuid)}" aria-label="${tHtml("忽略")}">×</button>
          </div>`;
      }
      if (item.kind === "token") {
        return `
          <div class="me-reminder-card">
            <span class="me-reminder-icon">${ICON_DASHBOARD}</span>
            <div class="me-reminder-main">
              <div class="me-reminder-title">${escapeHtml(t("{0} 本周用量已达 {1}%", item.label, item.usage))}</div>
              <div class="me-reminder-sub">${escapeHtml(t("本周额度用量已超过 85%，请注意用量。"))}</div>
            </div>
            <button class="btn primary me-reminder-action" type="button" data-reminder-action="token" data-reminder-uuid="${escapeHtml(item.uuid)}">${tHtml("查看额度")}</button>
            <button class="me-reminder-dismiss" type="button" data-reminder-dismiss="token" data-reminder-uuid="${escapeHtml(item.uuid)}" aria-label="${tHtml("忽略")}">×</button>
          </div>`;
      }
      return `
        <div class="me-reminder-card">
          <span class="me-reminder-icon">${ICON_SYNC}</span>
          <div class="me-reminder-main">
            <div class="me-reminder-title">${escapeHtml(t("已有 14 天没有备份"))}</div>
            <div class="me-reminder-sub">${escapeHtml(t("备份是加密的 .maam 文件，账号信息不会丢失。"))}</div>
          </div>
          <button class="btn primary me-reminder-action" type="button" data-reminder-action="backup">${tHtml("立即备份")}</button>
          <button class="me-reminder-dismiss" type="button" data-reminder-dismiss="backup" aria-label="${tHtml("忽略")}">×</button>
        </div>`;
    })
    .join("");
  return `
    <div class="me-section-title">${tHtml("提醒")}</div>
    <div class="me-reminders">${rows}</div>`;
}

async function applyPendingQuickTask(gid: string, maxRelayHops: number): Promise<void> {
  const task = pendingQuickTask;
  if (!task) return;
  pendingQuickTask = null;
  if (!(groupDrafts[gid] ?? "").trim()) {
    groupDrafts[gid] = t(task.template);
  }
  await callCommand("update_group_workflow", {
    groupId: gid,
    workflowMode: task.mode,
    maxRelayHops,
  });
}
let newTopicConfirmGroupId: string | null = null;
type ChatScrollState = {
  scrollTop: number;
  atBottom: boolean;
};
const chatScrollStates: Record<string, ChatScrollState> = {};
const forceChatScrollBottomKeys = new Set<string>();
let groupSending = false;
/** Stack v0.5.15 (§7.1): "Bagi tugas" (split-task) button DELETED by
 * user decision — the Review/Relay plan-task flow can no longer be
 * triggered from the UI. The backend `plan_task` parameter is kept
 * (it is also used by the review flow), only the UI trigger is gone. */

/** Stack v0.5.11 (item 11): files staged for the group composer, per
 * group. Binary files are streamed to the backend in 1 MB chunks
 * (begin/append/finish_upload); text files ride the same path. Staged
 * files are cleared after a successful send and kept on failure so the
 * user can retry. */
type GroupStagedFile = {
  localId: string;
  name: string;
  mimeType: string;
  size: number;
  status: "staging" | "ready" | "error";
  progress: number;
  uploadId: string | null;
  cancelled: boolean;
  // Stack v0.5.12 (P0-3): the failure reason, shown on the chip and in
  // the notice (the WebView console is not visible on the phone, so the
  // error must surface in the UI). `file` is kept so a failed upload
  // can be retried without re-picking it (a File is a handle, not a
  // copy — retaining it costs no extra memory).
  errorDetail?: string;
  file?: File;
};
const groupStagedFiles: Record<string, GroupStagedFile[]> = {};
const GROUP_MAX_ATTACHMENTS = 3;
const GROUP_MAX_FILE_BYTES = 50 * 1024 * 1024;
const GROUP_UPLOAD_CHUNK_BYTES = 256 * 1024;
/** Stack v0.5.11 (amendment): only Muse + Hark members receive binary
 * files. Cue / Dot / Xiaodou members have no binary upload path — they
 * get text files inline only. */
const GROUP_TEXT_ONLY_PROVIDERS = new Set(["cue", "dot", "xiaodou"]);
const GROUP_TEXT_EXTS = new Set([
  "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "csv", "log",
  "ts", "tsx", "js", "jsx", "rs", "py", "go", "java", "kt", "swift", "c",
  "cpp", "h", "css", "scss", "html", "sql", "sh", "zsh", "env", "conf", "ini",
]);

function isGroupTextFile(name: string, mimeType: string): boolean {
  if (mimeType.toLowerCase().startsWith("text/")) return true;
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  return GROUP_TEXT_EXTS.has(ext);
}

function groupHasTextOnlyMembers(gid: string): boolean {
  const g = (snapshot?.groupChats ?? []).find((x) => x.id === gid);
  return (g?.members ?? []).some((m) => GROUP_TEXT_ONLY_PROVIDERS.has(m.providerId));
}

/** Stack v0.5.11 (amendment): warn when binary files are about to go to a
 * group that has Cue / Dot / Xiaodou members — they never receive them. */
function maybeWarnGroupBinaryLimit(
  gid: string,
  files: Array<{ name: string; mime_type: string }>
): void {
  if (!snapshot) return;
  if (!files.some((f) => !isGroupTextFile(f.name, f.mime_type))) return;
  if (!groupHasTextOnlyMembers(gid)) return;
  snapshot = {
    ...snapshot,
    notice: t(
      "二进制文件不会发送给 Cue / Dot / 小豆成员——他们不支持二进制文件，只能接收文本文件。"
    ),
  };
}

// Stack v0.5.15 (§2): StagedAttachment has
// #[serde(rename_all = "camelCase")] (storage.rs), so the descriptor
// keys MUST be camelCase — snake_case made send_group_message fail
// deserialization (the v0.5.11–v0.5.14 silent upload break).
function groupReadyAttachments(gid: string): Array<{
  uploadId: string;
  name: string;
  mimeType: string;
  size: number;
}> {
  return (groupStagedFiles[gid] ?? [])
    .filter((f) => f.status === "ready" && f.uploadId)
    .map((f) => ({
      uploadId: f.uploadId as string,
      name: f.name,
      mimeType: f.mimeType,
      size: f.size,
    }));
}

function groupStagingInFlight(gid: string): boolean {
  return (groupStagedFiles[gid] ?? []).some((f) => f.status === "staging");
}

/** Stack v0.5.12 (P0-3): files that failed to upload. A send must never
 * silently drop them — the user chooses: send without the failed file,
 * or cancel and fix it first. */
function groupFailedAttachments(gid: string): GroupStagedFile[] {
  return (groupStagedFiles[gid] ?? []).filter((f) => f.status === "error");
}

/** Stack v0.5.12 (P0-3): hold-send gate, used by BOTH send paths.
 * Returns true when the send may proceed. When a file failed, ask the
 * user: OK sends without the failed file (it is dropped from the staged
 * list), Cancel aborts the send. */
function confirmSendWithoutFailedGroupFiles(gid: string): boolean {
  const failed = groupFailedAttachments(gid);
  if (failed.length === 0) return true;
  // Stack v0.5.14 (upload): show the failure reason in the gate
  // dialog too — v0.5.13 showed only the file name, so the user had
  // to guess why the upload failed. Composed into the existing key's
  // {0}, so no new locale key is needed.
  const names = failed
    .map((f) => (f.errorDetail ? `${f.name} (${f.errorDetail})` : f.name))
    .join(", ");
  const ok = window.confirm(
    t("以下文件上传失败：{0}。是否不带这些文件直接发送？", names)
  );
  if (ok) {
    groupStagedFiles[gid] = (groupStagedFiles[gid] ?? []).filter(
      (f) => f.status !== "error"
    );
  }
  return ok;
}

function arrayBufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode.apply(
      null,
      bytes.subarray(i, i + CHUNK) as unknown as number[]
    );
  }
  return btoa(binary);
}

function updateGroupAttachProgress(entry: GroupStagedFile): void {
  const el = document.querySelector(
    `[data-group-attach-progress="${entry.localId}"]`
  );
  if (el) el.textContent = `${Math.round(entry.progress * 100)}%`;
}

async function stageGroupFile(gid: string, file: File): Promise<void> {
  const entry: GroupStagedFile = {
    localId: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    name: file.name,
    mimeType: (file.type || "application/octet-stream").trim(),
    size: file.size,
    status: "staging",
    progress: 0,
    uploadId: null,
    cancelled: false,
    file,
  };
  (groupStagedFiles[gid] ??= []).push(entry);
  render();
  restoreScrollPosition();
  await runGroupFileUpload(entry);
  // Early heads-up (amendment): a binary file was just staged for a group
  // with Cue / Dot / Xiaodou members — they will never receive it.
  if (entry.status === "ready") {
    maybeWarnGroupBinaryLimit(gid, [
      { name: entry.name, mime_type: entry.mimeType },
    ]);
  }
  render();
  restoreScrollPosition();
}

/** Stack v0.5.12 (P0-3): retry a failed staged file from the same entry
 * (the File handle was kept). The old upload's staging is cancelled
 * first — safe now, because the error is already recorded on the entry
 * — then the upload runs again from scratch. */
async function retryGroupStagedFile(gid: string, entry: GroupStagedFile): Promise<void> {
  if (!entry.file || entry.status !== "error") return;
  if (entry.uploadId) {
    // Stack v0.5.15 (§2): Tauri v2 JS keys are camelCase.
    await invoke<boolean>("cancel_upload", { uploadId: entry.uploadId }).catch(
      () => {}
    );
  }
  entry.status = "staging";
  entry.progress = 0;
  entry.uploadId = null;
  entry.errorDetail = undefined;
  entry.cancelled = false;
  render();
  restoreScrollPosition();
  const uploadOk = await runGroupFileUpload(entry);
  if (uploadOk) {
    maybeWarnGroupBinaryLimit(gid, [
      { name: entry.name, mime_type: entry.mimeType },
    ]);
  }
  render();
  restoreScrollPosition();
}

/** Stack v0.5.14 (upload): write one line to the backend diagnostic
 * ring buffer (Me → Diagnosis) — fire and forget, never blocks the
 * upload. v0.5.13 had no upload log at all, so a failed upload left
 * no trace ("gak ada lognya"). */
function logDiag(line: string): void {
  invoke("log_diag", { line }).catch(() => {});
}

/** Stack v0.5.28 (S6): per-feature failure logging — every feature
 * failure writes ONE terse line to the Diagnosis log with a
 * `[feature:<name>]` tag, so the failing feature is identifiable from
 * the phone alone. Failures only, never success spam. `log_diag`
 * takes a single `line` key (already camelCase — see S4 audit). */
function logFeatureFailure(feature: string, detail: string): void {
  logDiag(`[feature:${feature}] ${detail}`);
}

/** Stack v0.5.29 (D1): when a cached render fails, probe the same URL
 * with fetch and log the HTTP status + first body bytes, so the
 * Diagnosis log distinguishes asset-handler 404 (file not where the
 * reader looked) from 403 (scope) and from 200-with-broken-bytes.
 * Fire-and-forget; reads only the first chunk, then cancels, so a
 * video URL never downloads the whole file. Callers already dedup
 * via loggedRenderFailures, so this runs once per failed URL. */
async function probeRenderFailureUrl(url: string, label: string): Promise<void> {
  try {
    const res = await fetch(url);
    let first = "";
    try {
      const reader = res.body?.getReader();
      if (reader) {
        const chunk = await reader.read();
        await reader.cancel().catch(() => {});
        if (chunk.value) {
          first = new TextDecoder()
            .decode(chunk.value)
            .slice(0, 120)
            .replace(/[\x00-\x1f\x7f]+/g, " ");
        }
      }
    } catch {
      // Body unreadable — the status alone is still useful.
    }
    logFeatureFailure(
      "render-media",
      `${label} fetch probe: status=${res.status} body=${first} url=${url}`
    );
  } catch (err) {
    logFeatureFailure(
      "render-media",
      `${label} fetch probe threw: ${String(err)} url=${url}`
    );
  }
}

/** Stack v0.5.12 (P0-3): the chunked upload for one staged file.
 * Per-chunk retry (up to 3 attempts — the Rust side is idempotent per
 * seq). On failure the error is CAPTURED on the entry (errorDetail)
 * and shown in a notice — the v0.5.11 `catch {}` swallowed it, which is
 * why the phone only ever showed a bare "Gagal mengunggah". The staging
 * is deliberately NOT auto-deleted here: the user can see the reason,
 * retry from the chip, or remove the chip (which cancels the upload).
 * Stack v0.5.14: the file is PROBED before begin_upload — a gallery
 * content:// File whose slice cannot be read (NotReadableError /
 * SecurityError) or whose size reports 0 is caught here with the real
 * DOMException name, instead of failing opaquely at the first chunk.
 * Chunks are 256 KB (was 1 MB) — large base64 invoke payloads over the
 * Android bridge were a suspected failure mode. Every stage logs to
 * the diag buffer with the stage name, so the next failure is
 * diagnosable from the phone alone. */
async function runGroupFileUpload(entry: GroupStagedFile): Promise<boolean> {
  let file = entry.file;
  if (!file) {
    entry.status = "error";
    entry.errorDetail = "missing file handle";
    logDiag(`[group-upload] ${entry.name}: missing file handle`);
    return false;
  }
  let stage = "probe";
  let seq = 0;
  try {
    // Probe: can the first slice actually be read? (Android gallery
    // content:// files sometimes report a size but refuse to read.)
    const probeSize = Math.min(64 * 1024, file.size);
    if (probeSize > 0) {
      await file.slice(0, probeSize).arrayBuffer();
    } else if (file.size === 0) {
      // Size 0 may be a lie (the picker reports 0 for content://
      // files): read the whole file once to learn the real size.
      const buf = await file.arrayBuffer();
      if (buf.byteLength > 0) {
        const real = new Blob([buf], {
          type: file.type || "application/octet-stream",
        });
        logDiag(
          `[group-upload] ${entry.name}: size reported 0, real size ${buf.byteLength} — proceeding with read bytes`
        );
        file = new File([real], file.name, {
          type: file.type,
          lastModified: file.lastModified,
        });
        entry.file = file;
        entry.size = file.size;
      }
    }
    const chunks = Math.max(1, Math.ceil(file.size / GROUP_UPLOAD_CHUNK_BYTES));
    logDiag(
      `[group-upload] start ${entry.name} size=${file.size} chunks=${chunks} mime=${entry.mimeType}`
    );
    stage = "begin";
    // Stack v0.5.15 (§2): Tauri v2 JS keys are camelCase — the phone
    // error was "command begin_upload missing required key mimeType".
    const uploadId = await invoke<string>("begin_upload", {
      name: entry.name,
      mimeType: entry.mimeType,
      size: entry.size,
    });
    entry.uploadId = uploadId;
    for (
      let start = 0;
      start < file.size;
      start += GROUP_UPLOAD_CHUNK_BYTES
    ) {
      if (entry.cancelled) {
        await invoke<boolean>("cancel_upload", { uploadId }).catch(
          () => {}
        );
        return false;
      }
      const slice = file.slice(
        start,
        Math.min(start + GROUP_UPLOAD_CHUNK_BYTES, file.size)
      );
      stage = `read seq=${seq}`;
      const buf = await slice.arrayBuffer();
      stage = `append seq=${seq}`;
      let ok = false;
      let lastErr: unknown = null;
      for (let attempt = 0; attempt < 3 && !ok; attempt++) {
        try {
          ok = await invoke<boolean>("append_upload_chunk", {
            uploadId,
            seq,
            dataBase64: arrayBufferToBase64(buf),
          });
        } catch (e) {
          lastErr = e;
          if (attempt < 2) await new Promise((r) => setTimeout(r, 500));
        }
      }
      if (!ok) {
        throw lastErr instanceof Error ? lastErr : new Error("append_failed");
      }
      seq += 1;
      entry.progress = Math.min(1, (start + slice.size) / file.size);
      updateGroupAttachProgress(entry);
    }
    if (file.size === 0) {
      // Empty file: still send one empty chunk so the backend can finish it.
      // (Unreachable in practice — begin_upload rejects size 0 first — but
      // kept so the path still works if that check is ever relaxed.)
      stage = "append seq=0 (empty)";
      await invoke<boolean>("append_upload_chunk", {
        uploadId,
        seq: 0,
        dataBase64: "",
      });
    }
    stage = "finish";
    await invoke<{
      uploadId: string;
      name: string;
      mimeType: string;
      size: number;
    }>("finish_upload", { uploadId });
    entry.status = "ready";
    entry.progress = 1;
    logDiag(`[group-upload] done ${entry.name} size=${file.size}`);
    return true;
  } catch (e) {
    entry.status = "error";
    entry.errorDetail =
      e instanceof Error ? e.message || "unknown error" : String(e ?? "unknown error");
    // A DOMException carries its name on `.name`, not in the message —
    // keep it, it is the diagnosis (NotReadableError / SecurityError).
    if (e instanceof DOMException && e.name) {
      entry.errorDetail = `${e.name}: ${entry.errorDetail}`;
    }
    logDiag(
      `[group-upload] FAILED ${entry.name} stage=${stage} error=${entry.errorDetail}`
    );
    if (snapshot) {
      snapshot = {
        ...snapshot,
        notice: t("上传文件「{0}」失败：{1}", entry.name, entry.errorDetail),
      };
    }
    return false;
  }
}

/** Stack v0.5.11 (item 11): files over 50 MB are not staged — upload once
 * to Gofile and drop the download link into the composer text instead. */
async function uploadGroupFileToGofile(gid: string, file: File): Promise<void> {
  try {
    const form = new FormData();
    form.append("file", file, file.name);
    const res = await fetch("https://upload.gofile.io/uploadFile", {
      method: "POST",
      body: form,
    });
    const json = (await res.json()) as {
      status?: string;
      data?: { downloadPage?: string };
    };
    const link = json?.data?.downloadPage;
    if (!res.ok || json?.status !== "ok" || !link) {
      throw new Error("gofile_failed");
    }
    const line = t("文件：{0} —— 请先下载这个文件，再开始处理。", link);
    const cur = groupDrafts[gid] ?? "";
    groupDrafts[gid] = cur ? `${cur}\n${line}` : line;
  } catch {
    if (snapshot) {
      snapshot = {
        ...snapshot,
        notice: t("上传文件到 Gofile 失败，未附加任何文件。"),
      };
    }
  }
  render();
  restoreScrollPosition();
}

async function appendGroupFiles(
  gid: string,
  files: FileList | File[] | null
): Promise<void> {
  if (!files || files.length === 0) return;
  const current = groupStagedFiles[gid] ?? (groupStagedFiles[gid] = []);
  for (const file of Array.from(files)) {
    if (current.length >= GROUP_MAX_ATTACHMENTS) {
      if (snapshot) {
        snapshot = { ...snapshot, notice: t("单次最多附加 3 个文件") };
      }
      render();
      break;
    }
    if (file.size > GROUP_MAX_FILE_BYTES) {
      await uploadGroupFileToGofile(gid, file);
      continue;
    }
    // stageGroupFile pushes synchronously on entry, so the length check
    // above stays correct when several files are picked at once.
    void stageGroupFile(gid, file);
  }
}

function removeGroupStagedFile(gid: string, idx: number): void {
  const arr = groupStagedFiles[gid] ?? [];
  const entry = arr[idx];
  if (!entry) return;
  entry.cancelled = true;
  if (entry.uploadId) {
    void invoke<boolean>("cancel_upload", { uploadId: entry.uploadId }).catch(
      () => {}
    );
  }
  arr.splice(idx, 1);
  render();
  restoreScrollPosition();
}
let lastRenderedUpdateStage: string | null = null;
const copyingCookies = new Set<string>();
let downloadToast: DownloadNoticeEvent | null = null;
let downloadToastTimer: number | undefined;
let lastDesktopNoticeText: string | null = null;
let desktopNoticeTimer: number | undefined;
let desktopNoticeHovering = false;
let draggingAccountUuid: string | null = null;

function clearDesktopNoticeTimer(): void {
  if (desktopNoticeTimer !== undefined) {
    window.clearTimeout(desktopNoticeTimer);
    desktopNoticeTimer = undefined;
  }
}

function dismissDesktopNoticeNow(): void {
  clearDesktopNoticeTimer();
  desktopNoticeHovering = false;
  lastDesktopNoticeText = null;
  if (snapshot?.notice) {
    snapshot = { ...snapshot, notice: null };
    rerenderPreservingScroll();
  }
  void invoke("dismiss_notice").catch(() => {});
}

/**
 * Stack v0.5.26 (W4/B6): is this notice an error? The old check only
 * matched Chinese words, so Indonesian/English error notices vanished
 * after 2.8 s instead of staying 5 s. Match on meaning (status words in
 * all three languages), not on one language's spelling.
 */
function isErrorNoticeText(text: string): boolean {
  return /失败|错误|异常|拒绝|无法|失效|超时|重新登录|gagal|tidak bisa|tidak ada|kedaluwarsa|ditolak|login ulang|error|timeout|timed out|failed|expired|denied|log in again/i.test(
    text
  );
}

function scheduleDesktopNoticeDismiss(text: string): void {
  clearDesktopNoticeTimer();
  const isErr = isErrorNoticeText(text);
  const delayMs = isErr ? 5000 : 2800;
  desktopNoticeTimer = window.setTimeout(() => {
    desktopNoticeTimer = undefined;
    if (desktopNoticeHovering) return;
    if (snapshot?.notice?.trim() === text) {
      dismissDesktopNoticeNow();
    }
  }, delayMs);
}

function syncDesktopNoticeAutoDismiss(state: ManagerSnapshot): void {
  const cur = state.notice?.trim() || null;
  if (!cur) {
    clearDesktopNoticeTimer();
    desktopNoticeHovering = false;
    lastDesktopNoticeText = null;
    return;
  }
  if (cur !== lastDesktopNoticeText) {
    lastDesktopNoticeText = cur;
    desktopNoticeHovering = false;
    scheduleDesktopNoticeDismiss(cur);
  }
}

function renderDesktopNoticeToast(state: ManagerSnapshot): string {
  const text = state.notice?.trim();
  if (!text) return "";
  const isErr = isErrorNoticeText(text);
  return `
    <div id="wx-top-toast" class="wx-top-toast ${isErr ? "is-error" : "is-info"}" role="status" aria-live="polite">
      <span class="wx-top-toast-dot" aria-hidden="true"></span>
      <span class="wx-top-toast-text" title="${escapeHtml(text)}">${escapeHtml(text)}</span>
      <button id="dismiss-notice-btn" class="wx-top-toast-close" type="button" title="${tHtml("关闭提示")}" aria-label="${tHtml("关闭提示")}">×</button>
    </div>
  `;
}

function clearDownloadToastTimer(): void {
  if (downloadToastTimer !== undefined) {
    window.clearTimeout(downloadToastTimer);
    downloadToastTimer = undefined;
  }
}

function scheduleDownloadToastDismiss(): void {
  clearDownloadToastTimer();
  if (!downloadToast || downloadToast.status === "started") return;
  downloadToastTimer = window.setTimeout(() => {
    downloadToast = null;
    rerenderPreservingScroll();
  }, 12000);
}

const updateState: {
  checking: boolean;
  installing: boolean;
  result: UpdateCheckResult | null;
  progress: UpdateProgressEvent | null;
  error: string | null;
  outcomeStatus: string | null;
  outcomeMessage: string | null;
  lastCheckedAt: number;
  lastFailedAt: number;
} = {
  checking: false,
  installing: false,
  result: null,
  progress: null,
  error: null,
  outcomeStatus: null,
  outcomeMessage: null,
  lastCheckedAt: 0,
  lastFailedAt: 0,
};

const AUTO_UPDATE_CHECK_KEY = "maam.autoUpdateCheck";

function isAutoUpdateCheckEnabled(): boolean {
  try {
    return localStorage.getItem(AUTO_UPDATE_CHECK_KEY) !== "0";
  } catch {
    return true;
  }
}

function setAutoUpdateCheckEnabled(v: boolean): void {
  try {
    localStorage.setItem(AUTO_UPDATE_CHECK_KEY, v ? "1" : "0");
  } catch {
  }
}

const scrollOffsets: Record<string, number> = {};

function toggleDesktopPin(itemId: string): void {
  if (desktopPinnedIds.has(itemId)) {
    desktopPinnedIds.delete(itemId);
  } else {
    desktopPinnedIds.add(itemId);
  }
  saveStringSetStorage(DESKTOP_PINNED_IDS_KEY, desktopPinnedIds);
}

function toggleDesktopCollapsedGroup(groupKey: string): void {
  if (desktopCollapsedGroups.has(groupKey)) {
    desktopCollapsedGroups.delete(groupKey);
  } else {
    desktopCollapsedGroups.add(groupKey);
  }
  saveStringSetStorage(DESKTOP_COLLAPSED_GROUPS_KEY, desktopCollapsedGroups);
}

type AccountPresenceState = "online" | "low" | "limited" | "offline" | "unknown";

function resolveAccountPresence(
  state: ManagerSnapshot,
  acc: AccountRecord
): {
  state: AccountPresenceState;
  label: string;
  resetText: string;
} {
  const pageError = findAccountPageError(state, acc);
  if (acc.authState === "logged_out" || Boolean(pageError)) {
    return {
      state: "offline",
      label: pageError ? t("异常") : t("需重登"),
      resetText: "",
    };
  }
  const quotaState = resolveQuotaState(acc);
  const resetText = formatShortResetText(acc.quotaDetail?.planSubtext ?? null);
  if (quotaState.status === "critical") {
    return {
      state: "limited",
      label: quotaState.label || t("已限额"),
      resetText,
    };
  }
  if (quotaState.status === "low") {
    return {
      state: "low",
      label: quotaState.label || t("偏低"),
      resetText,
    };
  }
  if (acc.authState === "authenticated") {
    return {
      state: "online",
      label: t("在线可聊"),
      resetText,
    };
  }
  return {
    state: "unknown",
    label: t("待检测"),
    resetText,
  };
}

function renderPresencePip(presence: { state: AccountPresenceState; label: string; resetText: string }): string {
  const title = presence.resetText
    ? `${presence.label} · ${presence.resetText}`
    : presence.label;
  if (presence.state === "limited") {
    return `<span class="wx-presence-dot limited" title="${escapeHtml(title)}">${tHtml("限")}</span>`;
  }
  if (presence.state === "offline") {
    return `<span class="wx-presence-dot offline" title="${escapeHtml(title)}">!</span>`;
  }
  if (presence.state === "low") {
    return `<span class="wx-presence-dot low" title="${escapeHtml(title)}"></span>`;
  }
  if (presence.state === "online") {
    return `<span class="wx-presence-dot online" title="${escapeHtml(title)}"></span>`;
  }
  return `<span class="wx-presence-dot unknown" title="${escapeHtml(title)}"></span>`;
}

type SidebarQuotaTone = "normal" | "extra" | "low" | "limited";

interface SidebarQuotaSummary {
  tone: SidebarQuotaTone;
  barPct: number | null;
  wideText: string;
  narrowText: string;
  resetText: string;
  title: string;
}

function formatCompactSidebarReset(raw: string | null): string {
  const short = formatShortResetText(raw);
  if (!short) return "";
  if (!/(重置|有效|后|天|小时|分|秒|reset|expire|valid|\d)/i.test(short)) {
    return "";
  }
  return short.replace(/^约\s*/, "").trim();
}

function buildSidebarQuotaSummary(
  acc: AccountRecord,
  presence: { state: AccountPresenceState; label: string; resetText: string },
  quotaState: { status: QuotaStatus; label: string; extraDepleted: boolean }
): SidebarQuotaSummary | null {
  if (presence.state === "offline") return null;
  const d = acc.quotaDetail;
  const hasAnyQuota = Boolean(
    d || (acc.quotaText && acc.quotaText.trim()) || typeof acc.quotaPercent === "number"
  );
  if (!hasAnyQuota) return null;

  const tone: SidebarQuotaTone =
    presence.state === "limited"
      ? "limited"
      : quotaState.status === "extra"
        ? "extra"
        : quotaState.status === "low" || presence.state === "low"
          ? "low"
          : "normal";

  const resetText = formatCompactSidebarReset(d?.planSubtext ?? null);

  if (tone === "limited") {
    const limitedLabel =
      quotaState.label && quotaState.label !== t("用尽") ? quotaState.label : t("已限额");
    return {
      tone: "limited",
      barPct: 100,
      wideText: limitedLabel,
      narrowText: t("已限额"),
      resetText,
      title: [translateQuotaText(acc.quotaText || "") || limitedLabel, translateQuotaText(d?.planSubtext ?? "")].filter(Boolean).join(" · "),
    };
  }

  if (d) {
    const kinds = quotaWindowKinds(d);
    const extraIsCap = kinds.extra !== null;
    if (extraIsCap) {
      const primaryPct =
        typeof d.planUsedPercent === "number"
          ? Math.max(0, Math.min(100, d.planUsedPercent))
          : null;
      const secondaryPct =
        typeof d.extraUsedPercent === "number"
          ? Math.max(0, Math.min(100, d.extraUsedPercent))
          : null;
      const primaryKey = kinds.plan === "5h" ? "5h {0}%" : "日 {0}%";
      const secondaryKey = kinds.extra === "week" ? "周 {0}%" : "月 {0}%";
      const parts: string[] = [];
      if (primaryPct !== null) parts.push(t(primaryKey, primaryPct));
      if (secondaryPct !== null) parts.push(t(secondaryKey, secondaryPct));
      const fallback = splitQuotaValue(d.planValue).main || translateQuotaText(acc.quotaText || "") || "";
      const wideText = parts.length > 0 ? parts.join(" · ") : fallback;
      const narrowText = primaryPct !== null ? t(primaryKey, primaryPct) : fallback;
      return {
        tone,
        barPct: primaryPct,
        wideText,
        narrowText,
        resetText,
        title: [translateQuotaText(acc.quotaText || "") || wideText, translateQuotaText(d.planSubtext ?? "")].filter(Boolean).join(" · "),
      };
    }

    if (quotaState.status === "extra") {
      const shortExtra = formatShortExtraText(d, quotaState.extraDepleted) || t("用额外");
      const extraPct =
        typeof d.extraUsedPercent === "number"
          ? Math.max(0, Math.min(100, d.extraUsedPercent))
          : null;
      return {
        tone: "extra",
        barPct: extraPct ?? 100,
        wideText: shortExtra,
        narrowText: extraPct !== null ? t("额外 {0}%", extraPct) : t("用额外"),
        resetText: formatCompactSidebarReset(d.extraSubtext ?? d.planSubtext ?? null),
        title:
          // Stack v0.5.9 (P0-3): translate each part (was a raw join).
          [d.extraLabel, d.extraValue, d.extraSubtext]
            .filter((x): x is string => Boolean(x))
            .map((part) => translateQuotaText(part))
            .filter(Boolean)
            .join(" · ") || shortExtra,
      };
    }

    if (typeof d.planUsedPercent === "number") {
      const usedPct = Math.max(0, Math.min(100, d.planUsedPercent));
      const hasUsableExtra =
        Boolean(d.extraLabel || d.extraValue || d.extraUsedPercent !== null) &&
        !quotaState.extraDepleted;
      const baseText = t("已用 {0}%", usedPct);
      const wideText = hasUsableExtra ? `${baseText} · ${t("+额外")}` : baseText;
      return {
        tone,
        barPct: usedPct,
        wideText,
        narrowText: `${usedPct}%`,
        resetText,
        title: [translateQuotaText(acc.quotaText || "") || wideText, translateQuotaText(d.planSubtext ?? "")].filter(Boolean).join(" · "),
      };
    }

    const parsedMain = splitQuotaValue(d.planValue).main || translateQuotaText(acc.quotaText || "") || "";
    const pct =
      typeof acc.quotaPercent === "number"
        ? Math.max(0, Math.min(100, acc.quotaPercent))
        : null;
    return {
      tone,
      barPct: pct,
      wideText: parsedMain,
      narrowText: parsedMain,
      resetText,
      title: [translateQuotaText(acc.quotaText || "") || parsedMain, translateQuotaText(d.planSubtext ?? "")].filter(Boolean).join(" · "),
    };
  }

  const remPct =
    typeof acc.quotaPercent === "number"
      ? Math.max(0, Math.min(100, acc.quotaPercent))
      : null;
  const usedBar = remPct !== null ? Math.max(0, Math.min(100, 100 - remPct)) : null;
  const text =
    translateQuotaText(acc.quotaText || "") || (usedBar !== null ? t("已用 {0}%", usedBar) : "");
  if (!text) return null;
  return {
    tone,
    barPct: usedBar,
    wideText: text,
    narrowText: usedBar !== null ? `${usedBar}%` : text,
    resetText: "",
    title: text,
  };
}

function renderSidebarQuotaStrip(acc: AccountRecord, summary: SidebarQuotaSummary | null): string {
  if (!summary) return "";
  const barHtml =
    summary.barPct !== null
      ? `<span class="wx-quota-bar ${summary.tone}"><i style="width:${summary.barPct}%"></i></span>`
      : "";
  const resetHtml = summary.resetText
    ? `<span class="wx-quota-reset">${escapeHtml(summary.resetText)}</span>`
    : "";
  return `
    <div class="wx-quota-strip ${summary.tone}" data-quota-hover-provider="${escapeHtml(acc.providerId)}" data-quota-hover-uuid="${escapeHtml(acc.uuid)}">
      ${barHtml}
      <span class="wx-quota-text wx-quota-text-wide">${escapeHtml(summary.wideText)}</span>
      <span class="wx-quota-text wx-quota-text-narrow">${escapeHtml(summary.narrowText)}</span>
      ${resetHtml}
    </div>
  `;
}

let activeQuotaHoverKey = "";
let activeQuotaHoverHtml = "";
let suppressQuotaScrollHideUntil = 0;

function hideQuotaHoverPopover(): void {
  activeQuotaHoverKey = "";
  activeQuotaHoverHtml = "";
  const el = document.querySelector<HTMLElement>("#wx-quota-hover-popover");
  if (el) {
    el.style.display = "none";
  }
}

function showQuotaHoverPopover(stripEl: HTMLElement, fromRerender = false): void {
  if (!snapshot || isMobilePlatform(snapshot.platform) || modal.kind !== "none") {
    hideQuotaHoverPopover();
    return;
  }
  const providerId = stripEl.dataset.quotaHoverProvider;
  const uuid = stripEl.dataset.quotaHoverUuid;
  if (!providerId || !uuid) {
    hideQuotaHoverPopover();
    return;
  }
  const acc = snapshot.accounts.find((a) => a.providerId === providerId && a.uuid === uuid);
  if (!acc || (!acc.quotaDetail && !acc.quotaText)) {
    hideQuotaHoverPopover();
    return;
  }
  const key = `${providerId}:${uuid}`;

  let pop = document.querySelector<HTMLElement>("#wx-quota-hover-popover");
  if (!pop) {
    pop = document.createElement("div");
    pop.id = "wx-quota-hover-popover";
    pop.className = "wx-quota-popover";
    document.body.appendChild(pop);
  }

  const prov = snapshot.providers.find((p) => p.id === acc.providerId);
  const quotaState = resolveQuotaState(acc);
  const presence = resolveAccountPresence(snapshot, acc);
  const badgeTone =
    presence.state === "limited"
      ? "limited"
      : quotaState.status === "extra"
        ? "extra"
        : quotaState.status === "low" || presence.state === "low"
          ? "low"
          : "normal";
  const badgeText =
    badgeTone === "limited"
      ? t("已限额")
      : badgeTone === "extra"
        ? t("用额外")
        : badgeTone === "low"
          ? t("额度偏低")
          : t("在线可用");
  const detailHtml = acc.quotaDetail
    ? `${renderQuotaDetailPanel(acc.quotaDetail, quotaState.status, quotaState.extraDepleted)}${
        acc.quotaDetail.extraSubtext
          ? `<div class="wx-quota-popover-note">${escapeHtml(translateQuotaText(acc.quotaDetail.extraSubtext))}</div>`
          : ""
      }`
    : `<div class="wx-quota-popover-fallback">${escapeHtml(translateQuotaText(acc.quotaText || ""))}</div>`;

  const nextHtml = `
    <div class="wx-quota-popover-head">
      <div class="wx-quota-popover-title-wrap">
        <span class="wx-quota-popover-title">${escapeHtml(displayAccountAlias(acc.alias))}</span>
        <span class="wx-quota-popover-sub">${escapeHtml(prov ? t(prov.shortName) : acc.providerId)}</span>
      </div>
      <span class="wx-quota-popover-badge ${badgeTone}"><i></i>${escapeHtml(badgeText)}</span>
    </div>
    <div class="wx-quota-popover-body">${detailHtml}</div>
  `;

  const rowRect = (stripEl.closest<HTMLElement>(".wx-chat-row, .wx-contact-row") || stripEl).getBoundingClientRect();
  const middleCol = stripEl.closest<HTMLElement>(".wx-middle-col");
  const colRect = middleCol?.getBoundingClientRect() ?? rowRect;
  const left = Math.max(8, Math.round(colRect.left + 8));
  const width = Math.max(168, Math.round(colRect.width - 16));
  const wasVisible = pop.style.display === "block" && pop.style.visibility !== "hidden";

  if (wasVisible && activeQuotaHoverKey === key && activeQuotaHoverHtml === nextHtml && !fromRerender) {
    return;
  }

  activeQuotaHoverKey = key;
  if (activeQuotaHoverHtml !== nextHtml) {
    pop.innerHTML = nextHtml;
    activeQuotaHoverHtml = nextHtml;
  }

  pop.style.left = `${left}px`;
  pop.style.width = `${width}px`;
  if (!wasVisible) {
    pop.style.visibility = "hidden";
    pop.style.display = "block";
  }

  const popHeight = pop.offsetHeight || 96;
  const top =
    rowRect.bottom + 6 + popHeight <= window.innerHeight - 8
      ? Math.round(rowRect.bottom + 6)
      : Math.max(8, Math.round(rowRect.top - popHeight - 6));
  pop.style.top = `${top}px`;
  pop.style.visibility = "visible";
}

function renderGroupAvatarGrid(
  state: ManagerSnapshot,
  group: GroupChatRecord,
  sizeClass = ""
): string {
  // Stack v0.5.7 (item 8): a custom group photo replaces the member grid.
  if (group.avatar) {
    return `<div class="wx-group-grid-photo ${sizeClass}"><img src="${escapeHtml(group.avatar)}" alt="" /></div>`;
  }
  const members = group.members.slice(0, 4);
  if (members.length === 0) {
    return `<div class="wx-group-grid-empty ${sizeClass}">${tHtml("群")}</div>`;
  }
  const cells = members
    .map((m) => {
      const meta = resolveMemberMeta(state, m);
      const avUrl = resolveAccountAvatarUrl(meta.acc);
      if (avUrl) {
        return `<span class="wx-gg-cell"><img src="${escapeHtml(avUrl)}" alt="" /></span>`;
      }
      const ch = Array.from((meta.alias || "A").trim())[0] || "A";
      const pid = m.providerId;
      const tone =
        pid === "cue"
          ? "cue"
          : pid === "hark"
            ? "hark"
            : pid === "muse"
              ? "muse"
              : pid === "xiaodou"
                ? "xiaodou"
                : pid === "dot"
                  ? "dot"
                  : pid === "api" || pid === "cli"
                  ? "ext"
                  : "default";
      return `<span class="wx-gg-cell ${tone}">${escapeHtml(ch.toUpperCase())}</span>`;
    })
    .join("");
  return `<div class="wx-group-grid count-${members.length} ${sizeClass}">${cells}</div>`;
}

async function openCommunityModal(force = false): Promise<void> {
  await setModal({ kind: "community", loading: true, data: null });
  try {
    const data = await invoke<CommunityQrInfo>("get_community_qr", { force });
    if (modal.kind === "community") {
      modal = { kind: "community", loading: false, data };
      rerenderPreservingScroll();
    }
  } catch (err) {
    if (modal.kind === "community") {
      modal = { kind: "community", loading: false, data: null, error: String(err) };
      rerenderPreservingScroll();
    }
  }
}

function renderAppLogoSvg(className: string): string {
  return `<svg class="${className}" viewBox="0 0 512 512" aria-label="Stack" role="img"><rect x="20" y="20" width="472" height="472" rx="112" fill="#5e7a63"/><rect x="127" y="130" width="302" height="210" rx="36" fill="#a9bfa5"/><rect x="83" y="172" width="302" height="210" rx="36" fill="#f4f6f2"/><circle cx="234" cy="247" r="33" fill="#5e7a63"/><path d="M 167 333 C 167 308 190 290 220 290 H 248 C 278 290 301 308 301 333 Q 301 342 292 342 H 176 Q 167 342 167 333 Z" fill="#5e7a63"/></svg>`;
}

function renderDesktopLeftRail(state: ManagerSnapshot): string {
  const enabledProviders = new Set(state.providers.filter((p) => p.enabled).map((p) => p.id));
  const anyGroupNeedsAuth = state.groupChats.some(groupHasNeedsAuth);
  const needsAuthCount = state.accounts.filter(
    (a) =>
      enabledProviders.has(a.providerId) &&
      (a.authState === "logged_out" || Boolean(findAccountPageError(state, a)))
  ).length;
  const unreadTotal = totalUnreadCount();
  const badgeCount = unreadTotal > 0 ? unreadTotal : (anyGroupNeedsAuth ? 1 : 0) + needsAuthCount;

  return `
    <aside class="wx-rail" data-wx-drag="1">
      <div class="wx-rail-drag-spacer" data-wx-drag="1"></div>
      <div class="wx-rail-brand" data-wx-drag="1" title="${tHtml("叠号 · AI 助手多账号工作台")}">
        ${renderAppLogoSvg("wx-rail-brand-img")}
      </div>
      <nav class="wx-rail-nav" aria-label="${tHtml("主导航")}">
        <button class="wx-rail-btn ${desktopTab === "chats" ? "active" : ""}" data-desktop-tab="chats" title="${tHtml("消息与对话")}" type="button">
          <span class="wx-rail-icon">
            ${ICON_CHAT_BUBBLE}
            ${badgeCount > 0 ? `<span class="wx-badge-dot">${badgeCount > 99 ? "99+" : badgeCount}</span>` : ""}
          </span>
          <span class="wx-rail-label">${tHtml("消息")}</span>
        </button>
        <button class="wx-rail-btn ${desktopTab === "contacts" ? "active" : ""}" data-desktop-tab="contacts" title="${tHtml("通讯录（AI 平台与账号）")}" type="button">
          <span class="wx-rail-icon">${ICON_CONTACTS_RAIL}</span>
          <span class="wx-rail-label">${tHtml("通讯录")}</span>
        </button>
        <button class="wx-rail-btn ${desktopTab === "pools" ? "active" : ""}" data-desktop-tab="pools" title="${tHtml("代理池路由")}" type="button">
          <span class="wx-rail-icon">${ICON_POOL_RAIL}</span>
          <span class="wx-rail-label">${tHtml("代理池")}</span>
        </button>
      </nav>
      <div class="wx-rail-footer">
        <button id="sync-btn" class="wx-rail-util-btn" title="${tHtml("跨设备多端加密同步")}" type="button">
          ${ICON_SYNC}
          <span>${tHtml("同步")}</span>
        </button>
        <button id="theme-toggle-btn" class="wx-rail-util-btn" title="${tHtml("外观主题：{0}（点击切换）", themeLabel(themeMode))}" type="button">
          ${themeIcon(themeMode)}
          <span>${themeLabel(themeMode)}</span>
        </button>
        <button id="check-update-btn" class="wx-rail-util-btn ${updateState.result?.hasUpdate ? "has-update" : ""}" title="${updateState.result?.hasUpdate ? t("发现新版本 v{0}（点击更新）", escapeHtml(updateState.result.latestVersion)) : t("检查更新")}" type="button">
          ${ICON_UPDATE}
          <span>${updateState.result?.hasUpdate ? t("新版") : t("更新")}</span>
          ${updateState.result?.hasUpdate ? `<span class="update-dot" aria-hidden="true"></span>` : ""}
        </button>
        <button id="community-btn" class="wx-rail-util-btn" title="${tHtml("加入 AI 交流群 · QQ 1134249277")}" type="button">
          ${ICON_COMMUNITY}
          <span>${tHtml("交流群")}</span>
        </button>
        <button id="settings-btn" class="wx-rail-util-btn ${state.globalShortcutError ? "has-warn" : ""}" title="${state.globalShortcutError ? escapeHtml(state.globalShortcutError) : t("托盘常驻与全局快捷键设置")}" type="button">
          ${ICON_SETTINGS}
          <span>${tHtml("设置")}</span>
          ${state.globalShortcutError ? `<span class="warn-dot" aria-hidden="true"></span>` : ""}
        </button>
      </div>
    </aside>
    <div id="wx-rail-resizer" class="wx-col-resizer wx-rail-resizer" title="${tHtml("拖拽缩放导航栏宽度（双击恢复默认，拖至最左收起）")}"></div>
  `;
}

function renderDesktopPaneToggleGroup(): string {
  return `
    <div class="wx-pane-toggle-group" role="group" aria-label="${tHtml("侧栏折叠控制")}">
      <button class="wx-pane-toggle-btn ${desktopSidebarLayout.railVisible ? "active" : ""}" data-toggle-desktop-pane="rail" title="${desktopSidebarLayout.railVisible ? t("收起导航与设置栏") : t("展开导航与设置栏")}" type="button">
        <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="8.5" y1="3" x2="8.5" y2="21"/></svg>
        <span>${tHtml("导航")}</span>
      </button>
      <button class="wx-pane-toggle-btn ${desktopSidebarLayout.listVisible ? "active" : ""}" data-toggle-desktop-pane="list" title="${desktopSidebarLayout.listVisible ? t("收起账号与会话列表") : t("展开账号与会话列表")}" type="button">
        <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="11.5" y1="3" x2="11.5" y2="21"/></svg>
        <span>${tHtml("列表")}</span>
      </button>
    </div>
  `;
}

function renderDesktopQuickMenu(state: ManagerSnapshot): string {
  if (!desktopQuickMenuOpen) return "";
  const enabledProviders = state.providers.filter((p) => p.enabled);
  return `
    <div id="desktop-quick-backdrop" class="wx-plus-backdrop"></div>
    <div class="wx-plus-menu" role="menu">
      <button class="wx-plus-item" data-desktop-quick-action="create-group" type="button">
        <span class="wx-plus-icon">${ICON_GROUP}</span>
        <span>${tHtml("发起多 AI 群聊")}</span>
      </button>
      <div class="wx-plus-divider"></div>
      ${enabledProviders
        .map(
          (p) => `
        <button class="wx-plus-item" data-desktop-quick-add="${escapeHtml(p.id)}" type="button">
          <span class="wx-plus-icon">${renderProviderLogo(p, "wx-plus-logo")}</span>
          <span>${tHtml("新增 {0} 账号", escapeHtml(t(p.shortName)))}</span>
        </button>
      `
        )
        .join("")}
      <div class="wx-plus-divider"></div>
      <button class="wx-plus-item" data-desktop-quick-action="custom-provider" type="button">
        <span class="wx-plus-icon">${ICON_PLUS}</span>
        <span>${tHtml("添加自定义 AI 站点")}</span>
      </button>
      <button class="wx-plus-item" data-desktop-quick-action="external" type="button">
        <span class="wx-plus-icon">${ICON_CONTACTS}</span>
        <span>${tHtml("管理 API / CLI 成员")}</span>
      </button>
      <button class="wx-plus-item" data-desktop-quick-action="proxy-pool" type="button">
        <span class="wx-plus-icon">${ICON_POOL_RAIL}</span>
        <span>${tHtml("管理代理池")}</span>
      </button>
      <button class="wx-plus-item" data-desktop-quick-action="sync" type="button">
        <span class="wx-plus-icon">${ICON_SYNC}</span>
        <span>${tHtml("多端加密同步")}</span>
      </button>
    </div>
  `;
}

type ChatFilterPill = {
  id: string;
  label: string;
  hasUnread: boolean;
  hasAlert: boolean;
};

function buildChatPlatformFilterPills(state: ManagerSnapshot): ChatFilterPill[] {
  const pills: ChatFilterPill[] = [{ id: "all", label: t("全部"), hasUnread: false, hasAlert: false }];
  if (state.groupChats.length > 0) {
    pills.push({
      id: "group",
      label: t("群聊"),
      hasUnread: state.groupChats.some((g) => getUnreadCount(unreadKeyForGroup(g.id)) > 0),
      hasAlert: state.groupChats.some((g) => groupHasNeedsAuth(g)),
    });
  }
  const byProvider = new Map<string, AccountRecord[]>();
  for (const acc of state.accounts) {
    const arr = byProvider.get(acc.providerId);
    if (arr) arr.push(acc);
    else byProvider.set(acc.providerId, [acc]);
  }
  for (const prov of state.providers) {
    if (!prov.enabled) continue;
    const accs = byProvider.get(prov.id) ?? [];
    if (prov.isCustom && accs.length === 0) continue;
    pills.push({
      id: prov.id,
      label: t(prov.shortName),
      hasUnread: accs.some((a) => getUnreadCount(unreadKeyForAccount(a.providerId, a.uuid)) > 0),
      hasAlert: accs.some((a) => {
        const p = resolveAccountPresence(state, a);
        return p.state === "offline" || p.state === "limited";
      }),
    });
  }
  const exts = state.externalAgents ?? [];
  if (exts.length > 0) {
    pills.push({
      id: "external",
      label: "API/CLI",
      hasUnread: exts.some((e) =>
        getUnreadCount(unreadKeyForAccount(e.kind === "openai_api" ? "api" : "cli", e.id)) > 0
      ),
      hasAlert: false,
    });
  }
  return pills;
}

function resolveEffectiveChatFilter(pills: ChatFilterPill[]): string {
  return pills.some((p) => p.id === chatPlatformFilter) ? chatPlatformFilter : "all";
}

function matchesChatFilterForHit(hit: GlobalSearchHit, filter: string): boolean {
  if (filter === "all") return true;
  if (filter === "group") return hit.kind === "group";
  if (filter === "external") {
    return hit.kind !== "group" && (hit.providerId === "api" || hit.providerId === "cli");
  }
  return hit.kind !== "group" && hit.providerId === filter;
}

function renderChatPlatformFilterBar(state: ManagerSnapshot, variant: "desktop" | "mobile"): string {
  const pills = buildChatPlatformFilterPills(state);
  if (pills.length <= 2) return "";
  const activeId = resolveEffectiveChatFilter(pills);
  return `
    <div class="wx-chat-filter-bar ${variant === "mobile" ? "is-mobile" : ""}" role="tablist">
      ${pills
        .map((p) => {
          const active = p.id === activeId;
          const dotHtml =
            !active && p.hasUnread
              ? `<span class="wx-filter-dot unread"></span>`
              : !active && p.hasAlert
                ? `<span class="wx-filter-dot alert"></span>`
                : "";
          return `<button class="wx-chat-filter-pill ${active ? "active" : ""}" data-chat-filter="${escapeHtml(p.id)}" role="tab" aria-selected="${active}" type="button">${escapeHtml(p.label)}${dotHtml}</button>`;
        })
        .join("")}
    </div>
  `;
}

function renderDesktopChatsTab(state: ManagerSnapshot, query: string): string {
  const providerMap = new Map(state.providers.map((p) => [p.id, p]));
  const directChatMap = new Map<string, CueDirectChatRecord>();
  for (const dc of state.cueDirectChats ?? []) {
    directChatMap.set(`${dc.providerId ?? "cue"}:${dc.accountUuid}`, dc);
  }
  const q = query.trim().toLowerCase();
  const effectiveFilter = resolveEffectiveChatFilter(buildChatPlatformFilterPills(state));

  type ChatEntry = {
    id: string;
    pinned: boolean;
    active: boolean;
    orderRank: number;
    timeMs: number;
    html: string;
  };

  const entries: ChatEntry[] = [];

  if (effectiveFilter === "all" || effectiveFilter === "group") {
    for (const g of state.groupChats) {
    const memberNames = g.members
      .map((m) => resolveMemberMeta(state, m).alias)
      .join(" ");
    if (
      q &&
      !g.name.toLowerCase().includes(q) &&
      !memberNames.toLowerCase().includes(q)
    ) {
      continue;
    }
    const lastMsg = g.messages[g.messages.length - 1];
    const lastTs = lastMsg?.createdAtMs ?? g.createdAtMs;
    const rawPreview = lastMsg
      ? lastMsg.content.trim()
        ? `${lastMsg.senderName || (lastMsg.role === "user" ? t("我") : "AI")}: ${lastMsg.content.trim()}`
        : lastMsg.media && lastMsg.media.length > 0
          ? t("{0}: [附件 {1}]", lastMsg.senderName || "AI", lastMsg.media.length)
          : t("{0} 位成员协同", g.members.length)
      : t("{0} 个 AI 成员 · 点击进入协同", g.members.length);
    const active = viewMode === "groups" && state.activeGroupId === g.id;
    const needsAuth = groupHasNeedsAuth(g);
    const id = `group:${g.id}`;
    const pinned = desktopPinnedIds.has(id);
    const unread = getUnreadCount(unreadKeyForGroup(g.id));

    entries.push({
      id,
      pinned,
      active,
      orderRank: 0,
      timeMs: lastTs,
      html: `
        <div class="wx-chat-row ${active ? "active" : ""} ${pinned ? "pinned" : ""}" data-select-group-id="${escapeHtml(g.id)}">
          <div class="wx-chat-avatar wx-group-avatar-wrap">
            ${renderGroupAvatarGrid(state, g)}
            ${unread > 0 ? renderUnreadBadgeHtml(unread) : needsAuth ? `<span class="wx-presence-dot offline" title="${tHtml("部分成员需重新认证")}">!</span>` : ""}
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(g.name)}</span>
              ${g.muted ? `<span class="wx-mute-icon" title="${tHtml("已静音")}">${ICON_MUTE}</span>` : ""}
              <span class="wx-brand-tag group">${tHtml("群({0})", g.members.length)}</span>
              <span class="wx-chat-time">${escapeHtml(formatShortTime(lastTs))}</span>
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview">${escapeHtml(rawPreview)}</span>
              <button class="wx-pin-btn ${pinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(id)}" title="${pinned ? t("取消置顶") : t("置顶会话")}" type="button">${pinned ? t("已置顶") : t("置顶")}</button>
            </div>
          </div>
        </div>
      `,
    });
  }
  }

  for (const acc of state.accounts) {
    if (effectiveFilter !== "all" && effectiveFilter !== acc.providerId) continue;
    const prov = providerMap.get(acc.providerId);
    if (!prov || !prov.enabled) continue;
    const directChat = directChatMap.get(`${acc.providerId}:${acc.uuid}`);
    const lastDirect = directChat?.messages[directChat.messages.length - 1];
    const pageError = findAccountPageError(state, acc);
    const quotaState = resolveQuotaState(acc);
    if (
      q &&
      !acc.alias.toLowerCase().includes(q) &&
      !prov.name.toLowerCase().includes(q) &&
      !prov.shortName.toLowerCase().includes(q) &&
      !(acc.proxyUrl ?? "").toLowerCase().includes(q)
    ) {
      continue;
    }
    const active = viewMode === "provider" && isSameKey(state.activeAccount, acc);
    const switching = isSameKey(effectiveSwitchingKey(state), acc);
    const lightweight = usesNativeDirectStage(acc);
    const presence = resolveAccountPresence(state, acc);
    const sidebarQuota = buildSidebarQuotaSummary(acc, presence, quotaState);
    const id = `acc:${acc.providerId}:${acc.uuid}`;
    const pinned = desktopPinnedIds.has(id);
    const isAlertSub = presence.state === "offline" || presence.state === "limited";
    let preview = lightweight ? t("⚡ 轻量原生对话") : t("网页隔离会话");
    if (presence.state === "offline") {
      preview = pageError || t("登录态失效，请重登");
    } else if (presence.state === "limited" && !lastDirect) {
      preview = t("已限额{0}", presence.resetText ? ` · ${presence.resetText}` : "");
    } else if (lastDirect) {
      preview = lastDirect.content.trim()
        ? `${lastDirect.role === "user" ? t("我: ") : ""}${lastDirect.content.trim()}`
        : t("[附件 {0}]", lastDirect.media?.length ?? 1);
    } else if (!sidebarQuota && acc.quotaText) {
      preview = acc.quotaText;
    } else if (sidebarQuota) {
      preview = lightweight ? t("点击开始对话") : t("点击打开会话");
    }
    const timeMs = lastDirect?.createdAtMs ?? acc.createdAtMs;
    const timeText = lastDirect ? formatShortTime(lastDirect.createdAtMs) : "";
    const unread = getUnreadCount(unreadKeyForAccount(acc.providerId, acc.uuid));

    entries.push({
      id,
      pinned,
      active,
      orderRank: 1,
      timeMs,
      html: `
        <div class="wx-chat-row ${active ? "active" : ""} ${switching ? "switching" : ""} ${pinned ? "pinned" : ""} ${presence.state === "limited" ? "is-limited" : ""}" data-provider-id="${escapeHtml(acc.providerId)}" data-switch-uuid="${escapeHtml(acc.uuid)}">
          <div class="wx-chat-avatar ${isAlertSub ? "warn" : ""}">
            ${(() => {
              const av = resolveAccountAvatarUrl(acc);
              return av ? `<img src="${escapeHtml(av)}" alt="" class="wx-avatar-img" />` : `<span>${escapeHtml(computeAvatarText(acc))}</span>`;
            })()}
            <span class="wx-micro-badge">${renderProviderLogo(prov, "wx-micro-logo")}</span>
            ${unread > 0 ? renderUnreadBadgeHtml(unread) : renderPresencePip(presence)}
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(displayAccountAlias(acc.alias))}</span>
              <span class="wx-brand-tag ${lightweight ? "proto" : "web"}">${escapeHtml(t(prov.shortName))}${lightweight ? t(" ⚡协议") : t(" · 网页")}</span>
              ${timeText ? `<span class="wx-chat-time">${escapeHtml(timeText)}</span>` : ""}
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview ${presence.state === "limited" ? "limited" : isAlertSub ? "warn" : ""}">${escapeHtml(preview)}</span>
              <button class="wx-pin-btn ${pinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(id)}" title="${pinned ? t("取消置顶") : t("置顶会话")}" type="button">${pinned ? t("已置顶") : t("置顶")}</button>
            </div>
            ${renderSidebarQuotaStrip(acc, sidebarQuota)}
          </div>
        </div>
      `,
    });
  }

  for (const ext of state.externalAgents ?? []) {
    if (effectiveFilter !== "all" && effectiveFilter !== "external") continue;
    const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
    if (
      q &&
      !ext.name.toLowerCase().includes(q) &&
      !(ext.model || "").toLowerCase().includes(q) &&
      !(ext.command || "").toLowerCase().includes(q)
    ) {
      continue;
    }
    const directChat = directChatMap.get(`${pid}:${ext.id}`);
    const lastDirect = directChat?.messages[directChat.messages.length - 1];
    const active =
      viewMode === "provider" &&
      state.activeAccount?.providerId === pid &&
      state.activeAccount?.uuid === ext.id;
    const id = `ext:${ext.id}`;
    const pinned = desktopPinnedIds.has(id);
    const preview = lastDirect?.content.trim()
      ? `${lastDirect.role === "user" ? t("我: ") : ""}${lastDirect.content.trim()}`
      : ext.kind === "openai_api"
        ? ext.model || ext.baseUrl || "OpenAI API"
        : [ext.command, ...ext.args].join(" ") || t("本地 CLI");
    const timeMs = lastDirect?.createdAtMs ?? ext.createdAtMs;
    const timeText = lastDirect ? formatShortTime(lastDirect.createdAtMs) : "";

    entries.push({
      id,
      pinned,
      active,
      orderRank: 2,
      timeMs,
      html: `
        <div class="wx-chat-row ${active ? "active" : ""} ${pinned ? "pinned" : ""}" data-desktop-ext-id="${escapeHtml(ext.id)}">
          <div class="wx-chat-avatar wx-ext-avatar">
            <span>${escapeHtml(Array.from(ext.name.trim())[0] || "A")}</span>
            ${active ? `<span class="wx-online-pip"></span>` : ""}
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(ext.name)}</span>
              <span class="wx-brand-tag ext">${ext.kind === "openai_api" ? "API" : "CLI"}</span>
              ${timeText ? `<span class="wx-chat-time">${escapeHtml(timeText)}</span>` : ""}
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview">${escapeHtml(preview)}</span>
              <button class="wx-pin-btn ${pinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(id)}" title="${pinned ? t("取消置顶") : t("置顶会话")}" type="button">${pinned ? t("已置顶") : t("置顶")}</button>
            </div>
          </div>
        </div>
      `,
    });
  }

  entries.sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    if (a.orderRank !== b.orderRank) return a.orderRank - b.orderRank;
    if (a.orderRank === 0) return b.timeMs - a.timeMs;
    return 0;
  });

  const searchHits = q
    ? searchAllMessages(state, query).filter((h) => matchesChatFilterForHit(h, effectiveFilter))
    : [];
  const hitsHtml =
    searchHits.length > 0
      ? `
        <div class="wx-search-hits-section">
          <div class="wx-search-hits-title">${tHtml("聊天记录 ({0})", searchHits.length)}</div>
          ${searchHits
            .map((h) => {
              const attrs =
                h.kind === "group"
                  ? `data-jump-hit-group="${escapeHtml(h.groupId!)}" data-jump-msg-id="${escapeHtml(h.msgId)}"`
                  : `data-jump-hit-provider="${escapeHtml(h.providerId!)}" data-jump-hit-uuid="${escapeHtml(h.accountUuid!)}" data-jump-hit-topic="${escapeHtml(h.topicId ?? "")}" data-jump-msg-id="${escapeHtml(h.msgId)}"`;
              return `
                <button class="wx-search-hit-row" ${attrs} type="button">
                  <div class="wx-search-hit-top">
                    <span class="wx-search-hit-name">${escapeHtml(h.title)}</span>
                    <span class="wx-brand-tag">${escapeHtml(h.badge)}</span>
                    <span class="wx-chat-time">${escapeHtml(formatShortTime(h.createdAtMs))}</span>
                  </div>
                  <div class="wx-search-hit-snippet">${escapeHtml(h.snippet)}</div>
                </button>
              `;
            })
            .join("")}
        </div>
      `
      : "";

  if (entries.length === 0 && searchHits.length === 0) {
    if (effectiveFilter !== "all") {
      const filterProv = providerMap.get(effectiveFilter);
      return `
        <div class="wx-empty-col">
          <div class="wx-empty-text">${tHtml("当前分类下暂无匹配会话")}</div>
          <div class="wx-empty-actions">
            ${filterProv && filterProv.enabled ? `<button class="wx-pill-btn primary" data-desktop-quick-add="${escapeHtml(filterProv.id)}" type="button">${tHtml("新增 {0} 账号", escapeHtml(t(filterProv.shortName)))}</button>` : ""}
            <button class="wx-pill-btn ${filterProv && filterProv.enabled ? "" : "primary"}" data-chat-filter="all" type="button">${tHtml("查看全部会话")}</button>
          </div>
        </div>
      `;
    }
    return `
      <div class="wx-empty-col">
        <div class="wx-empty-text">${q ? t("未找到匹配的会话或聊天记录") : t("暂无账号或群聊")}</div>
        <div class="wx-empty-actions">
          <button class="wx-pill-btn primary" data-desktop-quick-action="create-group" type="button">${tHtml("+ 发起群聊")}</button>
          <button class="wx-pill-btn" data-desktop-quick-add="cue" type="button">${tHtml("+ 添加账号")}</button>
        </div>
      </div>
    `;
  }

  return `<div class="wx-chat-list">${entries.map((e) => e.html).join("")}${hitsHtml}</div>`;
}

function renderDesktopContactsTab(
  state: ManagerSnapshot,
  provider: ProviderInfo,
  query: string
): string {
  const q = query.trim().toLowerCase();
  const enabledProviders = state.providers.filter((p) => p.enabled);
  const canReorder =
    modal.kind === "none" && state.conflicts.length === 0 && !busy;

  const sectionsHtml = enabledProviders
    .map((p) => {
      const pAccounts = state.accounts.filter((a) => a.providerId === p.id);
      const filtered = q
        ? pAccounts.filter(
            (a) =>
              a.alias.toLowerCase().includes(q) ||
              p.name.toLowerCase().includes(q) ||
              p.shortName.toLowerCase().includes(q) ||
              (a.proxyUrl ?? "").toLowerCase().includes(q)
          )
        : pAccounts;
      if (q && filtered.length === 0 && !p.name.toLowerCase().includes(q)) {
        return "";
      }
      const groupKey = `provider:${p.id}`;
      const collapsed = !q && desktopCollapsedGroups.has(groupKey);
      const isSelectedProv = p.id === provider.id;

      return `
        <div class="wx-contact-section ${isSelectedProv ? "current-prov" : ""}">
          <div class="wx-group-head" data-toggle-desktop-group="${escapeHtml(groupKey)}">
            <span class="wx-chevron">${collapsed ? ICON_CHEVRON_RIGHT : ICON_CHEVRON_DOWN}</span>
            <span class="wx-group-logo-wrap">${renderProviderLogo(p, "wx-group-logo")}</span>
            <span class="wx-group-title">${escapeHtml(p.name)}</span>
            <span class="wx-group-count">${filtered.length}</span>
            ${p.isCustom ? `<button class="wx-group-add-btn danger" data-delete-custom-provider="${escapeHtml(p.id)}" title="${tHtml("删除自定义站点「{0}」", escapeHtml(p.name))}" type="button">${ICON_TRASH}</button>` : ""}
            <button class="wx-group-add-btn" data-desktop-add-provider="${escapeHtml(p.id)}" title="${tHtml("新增 {0} 账号", escapeHtml(t(p.shortName)))}" type="button">${ICON_PLUS}</button>
          </div>
          ${
            collapsed
              ? ""
              : `<div class="wx-contact-items">
                  ${
                    filtered.length === 0
                      ? `<div class="wx-contact-empty" data-desktop-add-provider="${escapeHtml(p.id)}">${tHtml("点击添加第一个 {0} 账号", escapeHtml(t(p.shortName)))}</div>`
                      : filtered
                          .map((acc) => {
                            const active = viewMode === "provider" && isSameKey(state.activeAccount, acc);
                            const switching = isSameKey(effectiveSwitchingKey(state), acc);
                            const quotaState = resolveQuotaState(acc);
                            const pageError = findAccountPageError(state, acc);
                            const presence = resolveAccountPresence(state, acc);
                            const sidebarQuota = buildSidebarQuotaSummary(acc, presence, quotaState);
                            const isAlertSub = presence.state === "offline" || presence.state === "limited";
                            const poolSummary = resolveAccountPoolSummary(state, acc);
                            const poolRouteText = poolSummary
                              ? poolSummary.pinnedNodeName
                                ? t("池:{0}·{1}", poolSummary.poolName, poolSummary.pinnedNodeName)
                                : t("池:{0}", poolSummary.poolName)
                              : acc.proxyUrl
                                ? t("独立代理")
                                : "";
                            const statusSub =
                              presence.state === "offline"
                                ? pageError || t("需重登")
                                : !sidebarQuota
                                  ? presence.state === "limited"
                                    ? t("已限额{0}", presence.resetText ? ` · ${presence.resetText}` : "")
                                    : translateQuotaText(acc.quotaText || "")
                                  : "";
                            const subParts = [
                              statusSub,
                              poolRouteText,
                              usesNativeDirectStage(acc) ? t("⚡协议") : t("网页"),
                            ].filter(Boolean);
                            return `
                              <div class="wx-contact-row account-row ${active ? "active" : ""} ${switching ? "switching" : ""} ${presence.state === "limited" ? "is-limited" : ""}" data-provider-id="${escapeHtml(acc.providerId)}" data-switch-uuid="${escapeHtml(acc.uuid)}" ${isSelectedProv && canReorder ? `draggable="true"` : ""}>
                                <div class="wx-contact-avatar ${isAlertSub ? "warn" : ""}">
                                  ${(() => {
                                    const av = resolveAccountAvatarUrl(acc);
                                    return av ? `<img src="${escapeHtml(av)}" alt="" class="wx-avatar-img" />` : `<span>${escapeHtml(computeAvatarText(acc))}</span>`;
                                  })()}
                                  ${renderPresencePip(presence)}
                                </div>
                                <div class="wx-contact-meta">
                                  <div class="wx-contact-name-row">
                                    <span class="wx-contact-name">${escapeHtml(displayAccountAlias(acc.alias))}</span>
                                  </div>
                                  <div class="wx-contact-sub ${presence.state === "limited" ? "limited" : isAlertSub ? "warn" : ""}">${escapeHtml(subParts.join(" · ") || t("点击打开会话"))}</div>
                                  ${renderSidebarQuotaStrip(acc, sidebarQuota)}
                                </div>
                                <div class="wx-row-ops row-ops">
                                  <button class="wx-row-op-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-rename-uuid="${escapeHtml(acc.uuid)}" title="${tHtml("编辑")}" type="button">${ICON_EDIT}</button>
                                  <button class="wx-row-op-btn danger" data-provider-id="${escapeHtml(acc.providerId)}" data-remove-uuid="${escapeHtml(acc.uuid)}" title="${tHtml("移除")}" type="button">${ICON_TRASH}</button>
                                </div>
                              </div>
                            `;
                          })
                          .join("")
                  }
                </div>`
          }
        </div>
      `;
    })
    .join("");

  const extAgents = (state.externalAgents ?? []).filter(
    (e) =>
      !q ||
      e.name.toLowerCase().includes(q) ||
      (e.model || "").toLowerCase().includes(q) ||
      (e.command || "").toLowerCase().includes(q)
  );
  const extCollapsed = !q && desktopCollapsedGroups.has("ext:all");
  const extSectionHtml = `
    <div class="wx-contact-section">
      <div class="wx-group-head" data-toggle-desktop-group="ext:all">
        <span class="wx-chevron">${extCollapsed ? ICON_CHEVRON_RIGHT : ICON_CHEVRON_DOWN}</span>
        <span class="wx-group-icon-pill ext">AI</span>
        <span class="wx-group-title">${tHtml("API / CLI 智能体")}</span>
        <span class="wx-group-count">${extAgents.length}</span>
        <button class="wx-group-add-btn" data-desktop-quick-action="external" title="${tHtml("管理 API / CLI")}" type="button">${ICON_EDIT}</button>
      </div>
      ${
        extCollapsed
          ? ""
          : `<div class="wx-contact-items">
              ${
                extAgents.length === 0
                  ? `<div class="wx-contact-empty" data-desktop-quick-action="external">${tHtml("点击接入 OpenAI API 或本地 CLI")}</div>`
                  : extAgents
                      .map((e) => {
                        const pid: ProviderId = e.kind === "openai_api" ? "api" : "cli";
                        const active =
                          viewMode === "provider" &&
                          state.activeAccount?.providerId === pid &&
                          state.activeAccount?.uuid === e.id;
                        return `
                          <div class="wx-contact-row ${active ? "active" : ""}" data-desktop-ext-id="${escapeHtml(e.id)}">
                            <div class="wx-contact-avatar wx-ext-avatar">
                              <span>${escapeHtml(Array.from(e.name.trim())[0] || "A")}</span>
                              ${active ? `<span class="wx-online-pip"></span>` : ""}
                            </div>
                            <div class="wx-contact-meta">
                              <div class="wx-contact-name-row">
                                <span class="wx-contact-name">${escapeHtml(e.name)}</span>
                                <span class="wx-brand-tag ext">${e.kind === "openai_api" ? "API" : "CLI"}</span>
                              </div>
                              <div class="wx-contact-sub">${escapeHtml(e.kind === "openai_api" ? e.model || e.baseUrl : [e.command, ...e.args].join(" "))}</div>
                            </div>
                          </div>
                        `;
                      })
                      .join("")
              }
            </div>`
      }
    </div>
  `;

  const matchedGroups = state.groupChats.filter(
    (g) => !q || g.name.toLowerCase().includes(q)
  );
  const groupsCollapsed = !q && desktopCollapsedGroups.has("groups:all");
  const groupsSectionHtml = `
    <div class="wx-contact-section">
      <div class="wx-group-head" data-toggle-desktop-group="groups:all">
        <span class="wx-chevron">${groupsCollapsed ? ICON_CHEVRON_RIGHT : ICON_CHEVRON_DOWN}</span>
        <span class="wx-group-icon-pill group">${ICON_GROUP}</span>
        <span class="wx-group-title">${tHtml("多 AI 协同群聊")}</span>
        <span class="wx-group-count">${matchedGroups.length}</span>
        <button class="wx-group-add-btn" data-desktop-quick-action="create-group" title="${tHtml("发起新群聊")}" type="button">${ICON_PLUS}</button>
      </div>
      ${
        groupsCollapsed
          ? ""
          : `<div class="wx-contact-items">
              ${
                matchedGroups.length === 0
                  ? `<div class="wx-contact-empty" data-desktop-quick-action="create-group">${tHtml("点击发起第一个多 AI 群聊")}</div>`
                  : matchedGroups
                      .map((g) => {
                        const active = viewMode === "groups" && state.activeGroupId === g.id;
                        return `
                          <div class="wx-contact-row ${active ? "active" : ""}" data-select-group-id="${escapeHtml(g.id)}">
                            <div class="wx-contact-avatar wx-group-avatar-wrap">
                              ${renderGroupAvatarGrid(state, g, "mini")}
                            </div>
                            <div class="wx-contact-meta">
                              <div class="wx-contact-name-row">
                                <span class="wx-contact-name">${escapeHtml(g.name)}</span>
                              </div>
                              <div class="wx-contact-sub">${tHtml("{0} 个成员 · {1} 条消息", g.members.length, g.messages.length)}</div>
                            </div>
                          </div>
                        `;
                      })
                      .join("")
              }
            </div>`
      }
    </div>
  `;

  const alertCount = collectDashboardAlertItems(state).length;
  return `
    <div class="wx-contacts-toolbar">
      <button id="smart-switch-btn" class="wx-tool-chip" title="${tHtml("智能切到 {0} 最高额度账号", escapeHtml(t(provider.shortName)))}" type="button">${ICON_BOLT}<span>${tHtml("智能切号")}</span></button>
      <button id="sort-quota-btn" class="wx-tool-chip" title="${tHtml("按剩余额度降序排列 {0}", escapeHtml(t(provider.shortName)))}" type="button">${ICON_SORT}<span>${tHtml("额度排序")}</span></button>
      <button id="sync-all-btn" class="wx-tool-chip" title="${tHtml("刷新全平台可用额度")}" type="button">${ICON_REFRESH}<span>${tHtml("刷额度")}</span></button>
      <button id="open-dashboard-btn" class="wx-tool-chip ${alertCount > 0 ? "has-alert" : ""}" title="${tHtml("额度与登录态总览看板")}" type="button"><span>${tHtml("总览")}</span>${alertCount > 0 ? `<span class="wx-tool-alert-dot">${alertCount > 99 ? "99+" : alertCount}</span>` : ""}</button>
      <button class="wx-tool-chip" data-desktop-quick-action="custom-provider" title="${tHtml("添加自定义隔离网页站点")}" type="button">${ICON_PLUS}<span>${tHtml("自定义站点")}</span></button>
    </div>
    <div class="wx-contacts-scroll-body">
      ${sectionsHtml}
      ${extSectionHtml}
      ${groupsSectionHtml}
    </div>
  `;
}

function renderDesktopPoolsTab(state: ManagerSnapshot, query: string): string {
  const pools = state.proxyPools ?? [];
  const q = query.trim().toLowerCase();
  const filtered = q
    ? pools.filter(
        (p) =>
          p.name.toLowerCase().includes(q) ||
          p.proxies.some((x) => x.toLowerCase().includes(q)) ||
          (p.subscriptionUrl ?? "").toLowerCase().includes(q) ||
          (p.subscriptionNodes ?? []).some((n) => n.name.toLowerCase().includes(q)) ||
          (p.timezone ?? "").toLowerCase().includes(q)
      )
    : pools;
  const boundCountByPool = new Map<string, AccountRecord[]>();
  for (const acc of state.accounts) {
    if (acc.proxyPoolId) {
      const arr = boundCountByPool.get(acc.proxyPoolId) ?? [];
      arr.push(acc);
      boundCountByPool.set(acc.proxyPoolId, arr);
    }
  }
  const directCustomProxies = state.accounts.filter(
    (a) =>
      !a.proxyPoolId &&
      a.proxyUrl &&
      (!q ||
        a.alias.toLowerCase().includes(q) ||
        a.proxyUrl.toLowerCase().includes(q))
  );

  return `
    <div class="wx-pools-col">
      <div class="wx-pools-head-card">
        <div>
          <div class="wx-pools-title">${tHtml("全局代理池")}</div>
          <div class="wx-pools-sub">${tHtml("共 {0} 个代理池 · 自动健康检查与轮询隔离", pools.length)}</div>
        </div>
        <button id="proxy-pool-btn" class="wx-pill-btn primary" type="button">${tHtml("管理代理池")}</button>
      </div>
      ${
        filtered.length === 0
          ? `<div class="wx-empty-col">
               <div class="wx-empty-text">${q ? t("未找到匹配的代理池") : t("尚未创建代理池")}</div>
               <button class="wx-pill-btn primary" data-desktop-quick-action="proxy-pool" type="button">${tHtml("+ 新建代理池")}</button>
             </div>`
          : `<div class="wx-pool-list">
              ${filtered
                .map((pool) => {
                  const bound = boundCountByPool.get(pool.id) ?? [];
                  const subCount = (pool.subscriptionNodes ?? []).filter((n) => n.enabled).length;
                  const totalNodes = pool.proxies.length + subCount;
                  return `
                    <div class="wx-pool-card" data-desktop-quick-action="proxy-pool">
                      <div class="wx-pool-card-top">
                        <span class="wx-pool-name">${escapeHtml(pool.name)}</span>
                        <span class="wx-brand-tag">${tHtml("{0} 节点{1}", totalNodes, subCount > 0 ? t(" · 含订阅") : "")}</span>
                      </div>
                      <div class="wx-pool-meta">
                        <span>${tHtml("时区: {0}", escapeHtml(pool.timezone || t("跟随系统")))}</span>
                        <span>${tHtml("已绑 {0} 账号", bound.length)}</span>
                      </div>
                      ${
                        bound.length > 0
                          ? `<div class="wx-pool-accounts">${bound
                              .slice(0, 4)
                              .map((a) => `<span class="wx-pool-acc-chip">${escapeHtml(displayAccountAlias(a.alias))}</span>`)
                              .join("")}${bound.length > 4 ? `<span class="wx-pool-acc-chip">+${bound.length - 4}</span>` : ""}</div>`
                          : ""
                      }
                    </div>
                  `;
                })
                .join("")}
            </div>`
      }
      ${
        directCustomProxies.length > 0
          ? `<div class="wx-pool-standalone">
               <div class="wx-group-title">${tHtml("独立代理账号 ({0})", directCustomProxies.length)}</div>
               ${directCustomProxies
                 .map(
                   (a) => `
                 <div class="wx-contact-row" data-provider-id="${escapeHtml(a.providerId)}" data-switch-uuid="${escapeHtml(a.uuid)}">
                   <div class="wx-contact-avatar"><span>${escapeHtml(computeAvatarText(a))}</span></div>
                   <div class="wx-contact-meta">
                     <div class="wx-contact-name">${escapeHtml(displayAccountAlias(a.alias))}</div>
                     <div class="wx-contact-sub">${escapeHtml(a.proxyUrl || "")}</div>
                   </div>
                 </div>
               `
                 )
                 .join("")}
             </div>`
          : ""
      }
    </div>
  `;
}

function renderDesktopMiddleColumn(state: ManagerSnapshot, provider: ProviderInfo): string {
  let bodyHtml = "";
  if (desktopTab === "chats") {
    bodyHtml = renderDesktopChatsTab(state, desktopSearchQuery);
  } else if (desktopTab === "contacts") {
    bodyHtml = renderDesktopContactsTab(state, provider, desktopSearchQuery);
  } else {
    bodyHtml = renderDesktopPoolsTab(state, desktopSearchQuery);
  }
  const placeholder =
    desktopTab === "chats"
      ? t("搜索会话、AI 或群聊...")
      : desktopTab === "contacts"
        ? t("搜索平台、账号、代理...")
        : t("搜索代理池或节点...");

  return `
    <section class="middle-column wx-middle-col">
      <div class="wx-search-bar" data-wx-drag="1">
        <div class="wx-search-box">
          <span class="wx-search-icon">${ICON_SEARCH}</span>
          <input id="desktop-search-input" class="wx-search-input" type="text" placeholder="${placeholder}" value="${escapeHtml(desktopSearchQuery)}" autocomplete="off" />
          ${desktopSearchQuery ? `<button id="desktop-search-clear" class="wx-search-clear" title="${tHtml("清除搜索")}" type="button">×</button>` : ""}
        </div>
        <button id="desktop-quick-plus-btn" class="wx-plus-btn ${desktopQuickMenuOpen ? "active" : ""}" title="${tHtml("快速新建 / 管理")}" type="button">${ICON_PLUS}</button>
      </div>
      ${renderDesktopQuickMenu(state)}
      ${desktopTab === "chats" ? renderChatPlatformFilterBar(state, "desktop") : ""}
      ${renderConflictsHtml(state)}
      <div class="wx-list-scroll account-list">
        ${bodyHtml}
      </div>
      <div id="wx-list-resizer" class="wx-col-resizer wx-list-resizer" title="${tHtml("拖拽缩放账号列表宽度（双击恢复默认，拖至最左收起）")}"></div>
    </section>
  `;
}

function renderDesktopDetailDrawer(
  state: ManagerSnapshot,
  _provider: ProviderInfo,
  isGroupsView: boolean
): string {
  const closeHeader = `
    <div class="wx-drawer-header">
      <span>${tHtml("详情信息")}</span>
      <button id="desktop-drawer-close-btn" class="wx-drawer-close" title="${tHtml("收起详情")}" type="button">×</button>
    </div>
  `;

  if (isGroupsView) {
    const group =
      state.groupChats.find((g) => g.id === state.activeGroupId) ??
      state.groupChats[0] ??
      null;
    if (!group) return "";
    const modeLabel =
      group.workflowMode === "review"
        ? t("串行交叉评审")
        : group.workflowMode === "a2a_relay"
          ? t("接力协同 (A2A)")
          : t("并行广播");
    // Stack v0.5.18 (b): cap the member list at 5, expand via "Lihat semua".
    const totalMembers = group.members.length;
    const membersShown =
      desktopMembersExpanded || totalMembers <= 5
        ? group.members
        : group.members.slice(0, 5);
    return `
      <aside class="wx-detail-drawer">
        ${closeHeader}
        <div class="wx-drawer-body">
          <!-- Stack v0.5.15 (§11): Tele/WA-style group settings menu —
               header, per-row member list, Settings, Actions. All button
               ids / data attributes are unchanged, only the layout. -->
          <div class="group-settings-head">
            ${group.avatar
              ? `<img class="group-settings-head-photo" src="${escapeHtml(group.avatar)}" alt="" />`
              : `<span class="group-settings-head-avatars">${group.members
                  .slice(0, 3)
                  .map((m) => {
                    const meta = resolveMemberMeta(state, m);
                    const ch = Array.from((meta.alias || "A").trim())[0] || "A";
                    return `<span class="wx-drawer-grid-avatar">${escapeHtml(ch.toUpperCase())}</span>`;
                  })
                  .join("")}</span>`}
            <div class="group-settings-head-text">
              <span class="group-settings-head-name">${escapeHtml(group.name)}</span>
              <span class="group-settings-head-sub">${escapeHtml(t("群聊 · {0} 位成员", group.members.length))} · ${escapeHtml(modeLabel)} · ${tHtml("{0} 条", group.messages.length)} · ${tHtml("{0} 启用", group.sharedSkills.filter((s) => s.enabled).length)}</span>
            </div>
          </div>
          <div class="group-settings-section-title">${tHtml("群成员 ({0})", group.members.length)}</div>
          <div class="group-settings-list">
            ${membersShown
              .map((m) => {
                const meta = resolveMemberMeta(state, m);
                const role = group.memberRoles.find(
                  (r) => sameAccountKey(r.member, m)
                )?.role;
                const memberAttr = isExternalProviderId(m.providerId)
                  ? `data-desktop-ext-id="${escapeHtml(m.uuid)}"`
                  : `data-provider-id="${escapeHtml(m.providerId)}" data-switch-uuid="${escapeHtml(m.uuid)}"`;
                const ch = Array.from((meta.alias || "A").trim())[0] || "A";
                const accRec = !isExternalProviderId(m.providerId) ? findAccountRecord(state, m) : undefined;
                const mPresence = accRec ? resolveAccountPresence(state, accRec) : null;
                // Stack v0.5.8 (item E): per-member mute toggle on the corner.
                const isMemberMuted = (group.mutedMembers ?? []).some((mm) =>
                  sameAccountKey(mm, m)
                );
                // Stack v0.5.9 (F-1): group leader badge + crown toggle.
                const isLeader = Boolean(group.leader && sameAccountKey(group.leader, m));
                return `
                  <div class="group-settings-member-row">
                  <button class="group-settings-member-main" ${memberAttr} title="${escapeHtml(`${displayAccountAlias(meta.alias)} (${meta.providerShort})${role ? ` · ${role}` : ""}`)}" type="button">
                    <span class="wx-drawer-grid-avatar">
                      ${(() => {
                        const av = resolveAccountAvatarUrl(accRec);
                        return av ? `<img src="${escapeHtml(av)}" alt="" class="wx-avatar-img" />` : `<span>${escapeHtml(ch.toUpperCase())}</span>`;
                      })()}
                      ${mPresence ? renderPresencePip(mPresence) : ""}
                    </span>
                    <span class="group-settings-member-name">${escapeHtml(displayAccountAlias(meta.alias))}</span>
                    ${isLeader ? `<span class="group-chip-crown" title="${tHtml("Leader")}">${ICON_CROWN}</span>` : ""}
                    ${role ? `<span class="group-settings-row-value">${escapeHtml(role)}</span>` : ""}
                  </button>
                  <button class="wx-drawer-grid-mute-btn ${isMemberMuted ? "muted" : ""}" data-mute-member-provider="${escapeHtml(m.providerId)}" data-mute-member-uuid="${escapeHtml(m.uuid)}" data-mute-member-muted="${isMemberMuted ? "1" : "0"}" title="${escapeHtml(isMemberMuted ? t("取消静音该成员") : t("静音该成员"))}" type="button">${ICON_MUTE}</button>
                  <button class="wx-drawer-grid-leader-btn ${isLeader ? "active" : ""}" data-set-leader-btn="1" data-leader-group-id="${escapeHtml(group.id)}" data-leader-provider="${escapeHtml(m.providerId)}" data-leader-uuid="${escapeHtml(m.uuid)}" data-leader-active="${isLeader ? "1" : "0"}" title="${escapeHtml(isLeader ? t("取消 leader") : t("设为 leader"))}" type="button">${ICON_CROWN}</button>
                  </div>
                `;
              })
              .join("")}
            ${totalMembers > 5 ? `
            <button id="drawer-group-members-show-all-btn" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${escapeHtml(desktopMembersExpanded ? t("收起") : t("查看全部成员 ({0})", totalMembers))}</span>
              <span class="group-settings-row-chev">›</span>
            </button>` : ""}
            <button id="drawer-group-edit-add-btn" class="group-settings-row" type="button" title="${tHtml("添加 / 调整群成员")}">
              <span class="group-settings-row-label">＋ ${tHtml("添加 / 调整群成员")}</span>
              <span class="group-settings-row-chev">›</span>
            </button>
          </div>
          ${renderNextSummarizerLine(group, state)}
          ${
            group.sharedContext.trim()
              ? `<div class="wx-drawer-section-title">${tHtml("共享上下文")}</div>
                 <div class="wx-drawer-context-box">${escapeHtml(group.sharedContext.trim())}</div>`
              : ""
          }
          ${
            group.memory?.trim()
              ? `<div class="wx-drawer-section-title">${tHtml("群记忆")}</div>
                 <div class="wx-drawer-context-box">${escapeHtml(group.memory.trim())}</div>`
              : ""
          }
          <div class="group-settings-section-title">${tHtml("设置")}</div>
          <div class="group-settings-list">
            <div class="group-settings-row static">
              <span class="group-settings-row-label">${tHtml("对话模式")}</span>
              <span class="group-settings-row-value">${escapeHtml(modeLabel)}</span>
            </div>
            ${group.members.some((m) => m.providerId === "muse" || m.providerId === "dot") ? `<button id="drawer-group-side-chat-btn" class="group-settings-row" type="button" title="${tHtml("侧边对话：Muse / Dot 成员在该群的专属对话里回答；关闭则在主对话里回答")}"><span class="group-settings-row-label">${tHtml("对话位置")}</span><span class="group-settings-row-value">${escapeHtml(group.useSideChat !== false ? t("侧边对话") : t("主对话"))}</span><span class="group-settings-row-chev">›</span></button>` : ""}
            ${group.workflowMode === "review" ? `<button id="drawer-group-review-short-all-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("短消息全体作答")}</span><span class="group-settings-row-value">${escapeHtml(group.reviewShortAll ? "✓" : "")}</span></button><div class="group-settings-row-sub">${escapeHtml(t("短消息（≤160字）仅首位成员作答；开启后，每条短消息都由全体成员作答。"))}</div>` : ""}
            <button id="drawer-group-mute-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${group.muted ? t("取消静音该群聊") : t("静音该群聊")}</span><span class="group-settings-row-value">${escapeHtml(group.muted ? "✓" : "")}</span></button>
          </div>
          <div class="group-settings-section-title">${tHtml("操作")}</div>
          <div class="group-settings-list">
            <button id="drawer-group-edit-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("编辑群名与成员")}</span><span class="group-settings-row-chev">›</span></button>
            <button id="drawer-group-knowledge-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("配置共享上下文与技能")}</span><span class="group-settings-row-chev">›</span></button>
            <button class="group-settings-row" data-desktop-pin-id="${escapeHtml(`group:${group.id}`)}" type="button"><span class="group-settings-row-label">${desktopPinnedIds.has(`group:${group.id}`) ? t("取消置顶群聊") : t("置顶该群聊")}</span><span class="group-settings-row-value">${escapeHtml(desktopPinnedIds.has(`group:${group.id}`) ? "✓" : "")}</span></button>
            <button id="drawer-group-export-btn" class="group-settings-row" type="button" ${group.messages.length === 0 ? "disabled" : ""}><span class="group-settings-row-label">${tHtml("导出聊天记录 (MD)")}</span><span class="group-settings-row-chev">›</span></button>
            <button id="drawer-group-clear-btn" class="group-settings-row danger" type="button" ${group.messages.length === 0 ? "disabled" : ""}><span class="group-settings-row-label">${tHtml("清空群聊记录")}</span><span class="group-settings-row-chev">›</span></button>
            <button id="drawer-group-delete-btn" class="group-settings-row danger" type="button"><span class="group-settings-row-label">${tHtml("删除群聊")}</span><span class="group-settings-row-chev">›</span></button>
          </div>
        </div>
      </aside>
    `;
  }

  if (!state.activeAccount) return "";
  if (isExternalProviderId(state.activeAccount.providerId)) {
    const ext = findExternalAgent(state, state.activeAccount);
    if (!ext) return "";
    const pinId = `ext:${ext.id}`;
    return `
      <aside class="wx-detail-drawer">
        ${closeHeader}
        <div class="wx-drawer-body">
          <div class="wx-drawer-card">
            <div class="wx-drawer-title-row">
              <span class="wx-drawer-name">${escapeHtml(ext.name)}</span>
              <span class="wx-brand-tag ext">${ext.kind === "openai_api" ? "OpenAI API" : t("本地 CLI")}</span>
            </div>
            ${
              ext.kind === "openai_api"
                ? `<div class="wx-drawer-kv"><span>${tHtml("模型")}</span><strong>${escapeHtml(ext.model || "-")}</strong></div>
                   <div class="wx-drawer-kv"><span>${tHtml("接口地址")}</span><strong>${escapeHtml(ext.baseUrl || "-")}</strong></div>`
                : `<div class="wx-drawer-kv"><span>${tHtml("命令")}</span><strong>${escapeHtml(ext.command)}</strong></div>
                   <div class="wx-drawer-kv"><span>${tHtml("工作目录")}</span><strong>${escapeHtml(ext.workdir || t("默认"))}</strong></div>`
            }
          </div>
          <div class="wx-drawer-section-title">${tHtml("智能体操作")}</div>
          <div class="wx-drawer-actions">
            <button class="wx-drawer-btn" data-desktop-pin-id="${escapeHtml(pinId)}" type="button">${desktopPinnedIds.has(pinId) ? t("取消置顶") : t("置顶会话")}</button>
            <button id="drawer-ext-edit-btn" class="wx-drawer-btn" type="button">${tHtml("编辑直连配置")}</button>
            <button class="wx-drawer-btn" data-desktop-quick-action="external" type="button">${tHtml("管理全部 API / CLI")}</button>
          </div>
        </div>
      </aside>
    `;
  }

  const acc = findAccountRecord(state, state.activeAccount);
  if (!acc) return "";
  const prov = state.providers.find((p) => p.id === acc.providerId);
  const quotaState = resolveQuotaState(acc);
  const cookieExp = formatCookieExpiry(acc);
  const poolSummary = resolveAccountPoolSummary(state, acc);
  const drawerHealth = proxyHealthMap.get(proxyHealthKey(acc.providerId, acc.uuid));
  const drawerProxyText = poolSummary
    ? drawerHealth?.routeLabel
      ? drawerHealth.routeLabel
      : poolSummary.pinnedNodeName
        ? t("池 · {0} · {1} (固定)", poolSummary.poolName, poolSummary.pinnedNodeName)
        : t("池 · {0} (自动)", poolSummary.poolName)
    : acc.proxyUrl || t("直连网络");
  const pinId = `acc:${acc.providerId}:${acc.uuid}`;
  const lightweight = usesNativeDirectStage(acc);
  const presence = resolveAccountPresence(state, acc);
  const canToggleLightweight =
    (acc.providerId === "hark" || acc.providerId === "muse") &&
    (acc.authState === "authenticated" || Boolean(acc.lightweightChat));

  return `
    <aside class="wx-detail-drawer">
      ${closeHeader}
      <div class="wx-drawer-body">
        <div class="wx-drawer-card">
          <div class="wx-drawer-title-row">
            <span class="wx-drawer-name" title="${escapeHtml(displayAccountAlias(acc.alias))}">${escapeHtml(displayAccountAlias(acc.alias))}</span>
            <span class="wx-brand-tag">${escapeHtml(prov ? t(prov.shortName) : acc.providerId)}</span>
          </div>
          <div class="wx-drawer-kv"><span>${tHtml("运行模式")}</span><strong>${acc.providerId === "cue" || acc.providerId === "xiaodou" || acc.providerId === "dot" ? t("⚡ 纯原生协议") : lightweight ? t("⚡ 轻量原生协议") : t("网页隔离模式")}</strong></div>
          <div class="wx-drawer-kv"><span>${tHtml("账号状态")}</span><strong class="${presence.state === "offline" || presence.state === "limited" ? "text-warn" : ""}" title="${escapeHtml(`${presence.label}${presence.resetText ? ` (${presence.resetText})` : ""}`)}">${escapeHtml(presence.label)}${presence.resetText ? ` (${escapeHtml(presence.resetText)})` : ""}</strong></div>
          ${cookieExp ? `<div class="wx-drawer-kv"><span>Cookie</span><strong class="${cookieExp.tone === "critical" || cookieExp.tone === "expired" ? "text-warn" : ""}" title="${escapeHtml(cookieExp.tooltip)}">${escapeHtml(cookieExp.shortText)}</strong></div>` : ""}
        </div>

        ${
          acc.quotaDetail
            ? `<div class="wx-drawer-section-title">${tHtml("额度与套餐")}</div>
               <div class="wx-drawer-card">${renderQuotaDetailPanel(acc.quotaDetail, quotaState.status, quotaState.extraDepleted)}</div>`
            : acc.quotaText
              ? `<div class="wx-drawer-section-title">${tHtml("可用额度")}</div>
                 <div class="wx-drawer-card"><div class="wx-drawer-kv"><span>${tHtml("状态")}</span><strong title="${escapeHtml(acc.quotaText)}">${escapeHtml(acc.quotaText)}</strong></div></div>`
              : ""
        }

        <div class="wx-drawer-section-title">${tHtml("网络与环境隔离")}</div>
        <div class="wx-drawer-card">
          <div class="wx-drawer-kv"><span>${tHtml("代理路由")}</span><strong title="${escapeHtml(drawerProxyText)}">${escapeHtml(drawerProxyText)}</strong></div>
          <div class="wx-drawer-kv"><span>${tHtml("伪装时区")}</span><strong title="${escapeHtml(acc.timezone || t("跟随系统"))}">${escapeHtml(acc.timezone || t("跟随系统"))}</strong></div>
        </div>

        <div class="wx-drawer-section-title">${tHtml("快捷操作")}</div>
        <div class="wx-drawer-actions">
          <button class="wx-drawer-btn" data-desktop-pin-id="${escapeHtml(pinId)}" type="button">${desktopPinnedIds.has(pinId) ? t("取消置顶") : t("置顶该账号")}</button>
          <button class="wx-drawer-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-rename-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("编辑名称 / 代理 / Cookie")}</button>
          ${
            canToggleLightweight
              ? `<button class="wx-drawer-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-toggle-lightweight-uuid="${escapeHtml(acc.uuid)}" data-lightweight-enabled="${lightweight ? "1" : "0"}" type="button">${lightweight ? t("切换网页隔离模式") : t("切换轻量原生对话")}</button>`
              : ""
          }
          ${
            acc.providerId !== "cue" &&
            (supportsAccountProxy(state.platform) || isMobilePlatform(state.platform))
              ? `<button class="wx-drawer-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-copy-cookie-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("复制 Cookie")}</button>`
              : ""
          }
          <button class="wx-drawer-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-reload-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("刷新账号页面")}</button>
          <button class="wx-drawer-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-relogin-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("清理会话并重登")}</button>
          ${
            acc.providerId === "cue"
              ? `<button id="cue-browser-login-btn" class="wx-drawer-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重新授权登录")}</button>
                 <button id="cue-toggle-paste-btn" class="wx-drawer-btn" type="button">${tHtml("粘贴 Token / Cookie")}</button>
                 <button id="cue-logout-btn" class="wx-drawer-btn danger" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出当前账号")}</button>`
              : ""
          }
          ${
            acc.providerId === "xiaodou"
              ? `<button id="xiaodou-logout-btn" class="wx-drawer-btn danger" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出当前账号")}</button>`
              : ""
          }
          ${
            acc.providerId === "dot"
              ? `<button id="dot-browser-login-btn" class="wx-drawer-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重新授权登录")}</button>
                 <button id="dot-toggle-paste-btn" class="wx-drawer-btn" type="button">${tHtml("粘贴回调 / Token")}</button>
                 <button id="dot-logout-btn" class="wx-drawer-btn danger" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出当前账号")}</button>`
              : ""
          }
          <button class="wx-drawer-btn danger" data-provider-id="${escapeHtml(acc.providerId)}" data-remove-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("移除该账号")}</button>
        </div>
      </div>
    </aside>
  `;
}

function renderWindowsCaptionControls(platform: ManagerSnapshot["platform"]): string {
  if (platform !== "windows") return "";
  return `
    <div class="wx-win-controls">
      <button id="win-minimize-btn" class="wx-win-btn" title="${tHtml("最小化")}" aria-label="${tHtml("最小化")}" type="button">${ICON_WIN_MIN}</button>
      <button id="win-maximize-btn" class="wx-win-btn" title="${tHtml("最大化 / 还原")}" aria-label="${tHtml("最大化")}" type="button">${ICON_WIN_MAX}</button>
      <button id="win-close-btn" class="wx-win-btn close" title="${tHtml("关闭")}" aria-label="${tHtml("关闭")}" type="button">${ICON_WIN_CLOSE}</button>
    </div>
  `;
}

function renderDesktopStageArea(
  state: ManagerSnapshot,
  provider: ProviderInfo,
  isGroupsView: boolean
): string {
  const drawerOpen = canShowDesktopDrawer();
  const activeAcc = !isGroupsView ? findAccountRecord(state, state.activeAccount) : undefined;
  const activeExt = !isGroupsView ? findExternalAgent(state, state.activeAccount) : undefined;
  const activeGroup = isGroupsView
    ? (state.groupChats.find((g) => g.id === state.activeGroupId) ?? state.groupChats[0])
    : undefined;
  const isWebViewStage =
    !isGroupsView &&
    Boolean(activeAcc) &&
    !usesNativeDirectStage(activeAcc) &&
    !effectiveSwitchingKey(state) &&
    state.conflicts.length === 0;
  const winControls = renderWindowsCaptionControls(state.platform);

  if (isWebViewStage && activeAcc) {
    const prov = state.providers.find((p) => p.id === activeAcc.providerId) ?? provider;
    const quotaState = resolveQuotaState(activeAcc);
    const presence = resolveAccountPresence(state, activeAcc);
    const poolSummary = resolveAccountPoolSummary(state, activeAcc);
    const routeLabel = poolSummary
      ? poolSummary.pinnedNodeName
        ? t("代理池: {0} · {1}", poolSummary.poolName, poolSummary.pinnedNodeName)
        : t("代理池: {0}", poolSummary.poolName)
      : activeAcc.proxyUrl
        ? t("独立代理")
        : "";
    const supportsLightweight =
      (activeAcc.providerId === "hark" || activeAcc.providerId === "muse") &&
      (activeAcc.authState === "authenticated" || Boolean(activeAcc.lightweightChat));
    const modeHtml = supportsLightweight
      ? `
        <div class="wx-mode-seg" role="group" aria-label="${tHtml("对话模式切换")}">
          <button class="wx-mode-opt" data-provider-id="${escapeHtml(activeAcc.providerId)}" data-toggle-lightweight-uuid="${escapeHtml(activeAcc.uuid)}" data-lightweight-enabled="0" title="${tHtml("切换到轻量原生协议对话")}" type="button">${tHtml("⚡ 协议")}</button>
          <span class="wx-mode-opt active">${tHtml("网页")}</span>
        </div>
      `
      : `<span class="wx-stage-mode-pill webview">${tHtml("网页隔离")}</span>`;
    return `
      <main class="wx-stage wx-stage-webview">
        <header class="wx-stage-header" data-wx-drag="1">
          <div class="wx-stage-title-wrap" data-wx-drag="1">
            ${renderDesktopPaneToggleGroup()}
            <span class="wx-hdr-presence ${presence.state}" title="${escapeHtml(presence.label)}"></span>
            <span class="wx-stage-title">${escapeHtml(displayAccountAlias(activeAcc.alias))}</span>
            <span class="wx-brand-tag">${escapeHtml(t(prov.shortName))}</span>
            ${modeHtml}
            ${
              presence.state === "limited"
                ? `<button class="wx-limit-switch-btn" data-smart-switch-provider="${escapeHtml(activeAcc.providerId)}" type="button" title="${tHtml("当前账号已达限额，点击智能切到有余量的账号")}">${tHtml("已限额{0} · 智能切号", presence.resetText ? ` · ${escapeHtml(presence.resetText)}` : "")}</button>`
                : activeAcc.quotaText
                  ? `<span class="wx-stage-quota-pill ${quotaState.status}">${escapeHtml(activeAcc.quotaText)}</span>`
                  : ""
            }
            ${routeLabel ? `<span class="wx-stage-route-pill">${escapeHtml(routeLabel)}</span>` : ""}
          </div>
          <div class="wx-stage-actions">
            <button class="wx-hdr-btn icon-only" data-provider-id="${escapeHtml(activeAcc.providerId)}" data-reload-uuid="${escapeHtml(activeAcc.uuid)}" type="button" title="${tHtml("刷新网页")}">${ICON_REFRESH}</button>
            <button id="desktop-drawer-toggle-btn" class="wx-hdr-btn icon-only ${drawerOpen ? "active" : ""}" type="button" title="${drawerOpen ? t("收起详情面板") : t("展开详情面板")}">${ICON_MORE_DOTS}</button>
            ${winControls}
          </div>
        </header>
        <div class="wx-stage-split">
          <div class="wx-webview-mount-hole"></div>
          ${drawerOpen ? renderDesktopDetailDrawer(state, provider, false) : ""}
        </div>
      </main>
    `;
  }

  const hasTarget = isGroupsView ? Boolean(activeGroup) : Boolean(activeAcc || activeExt);
  const stageBodyHtml = isGroupsView ? renderGroupRightStage(state) : renderRightStage(state, provider);
  const hasTopHeader =
    stageBodyHtml.includes("wx-direct-header") || stageBodyHtml.includes("wx-group-header");
  return `
    <main class="wx-stage">
      <div class="wx-stage-split">
        <div class="wx-stage-primary">
          ${hasTopHeader ? "" : `<div class="wx-stage-drag-bar" data-wx-drag="1">${renderDesktopPaneToggleGroup()}</div>`}
          ${stageBodyHtml}
          ${winControls}
          ${
            hasTarget && state.conflicts.length === 0
              ? `<button id="desktop-drawer-toggle-btn" class="wx-drawer-corner-btn ${drawerOpen ? "active" : ""}" type="button" title="${drawerOpen ? t("收起详情面板") : t("展开详情面板")}">${ICON_MORE_DOTS}</button>`
              : ""
          }
        </div>
        ${drawerOpen && hasTarget && state.conflicts.length === 0 ? renderDesktopDetailDrawer(state, provider, isGroupsView) : ""}
      </div>
    </main>
  `;
}

function isSameKey(a: AccountKey | null, b: AccountRecord): boolean {
  return Boolean(a && a.providerId === b.providerId && a.uuid === b.uuid);
}

function sameAccountKey(a: AccountKey, b: AccountKey): boolean {
  return a.providerId === b.providerId && a.uuid === b.uuid;
}

function isMobilePlatform(platform: ManagerSnapshot["platform"] | undefined): boolean {
  return platform === "android" || platform === "ios";
}

function syncViewModeFromSnapshot(state: ManagerSnapshot | null): void {
  if (!state) return;
  if (state.activeGroupId) {
    viewMode = "groups";
  } else if (state.activeAccount || state.switchingAccount) {
    viewMode = "provider";
  }
}

function findAccountPageError(
  state: ManagerSnapshot | null,
  key: AccountKey
): string | null {
  if (!state?.accountErrors) return null;
  const hit = state.accountErrors.find(
    (e) => e.providerId === key.providerId && e.uuid === key.uuid
  );
  return hit && hit.message.trim() ? hit.message.trim() : null;
}

function isAccountGroupEligible(state: ManagerSnapshot, acc: AccountRecord): boolean {
  const provider = state.providers.find((p) => p.id === acc.providerId);
  if (!provider || !provider.enabled) return false;
  if (acc.authState !== "authenticated") return false;
  if (typeof acc.cookieExpiresAtMs === "number" && acc.cookieExpiresAtMs <= Date.now()) {
    return false;
  }
  if (findAccountPageError(state, acc)) return false;
  return true;
}

function formatShortTime(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatChatDividerTime(ms: number): string {
  const d = new Date(ms);
  const now = new Date();
  const timeStr = formatShortTime(ms);
  const sameYear = d.getFullYear() === now.getFullYear();
  const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const targetStart = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((todayStart - targetStart) / 86_400_000);
  if (diffDays === 0) return timeStr;
  if (diffDays === 1) return t("昨天 {0}", timeStr);
  if (sameYear) return t("{0}月{1}日 {2}", d.getMonth() + 1, d.getDate(), timeStr);
  return t("{0}年{1}月{2}日 {3}", d.getFullYear(), d.getMonth() + 1, d.getDate(), timeStr);
}

function shouldShowChatTimeDivider(prevMs: number | null, currMs: number): boolean {
  if (prevMs === null) return true;
  if (currMs - prevMs >= 5 * 60 * 1000) return true;
  const p = new Date(prevMs);
  const c = new Date(currMs);
  return (
    p.getFullYear() !== c.getFullYear() ||
    p.getMonth() !== c.getMonth() ||
    p.getDate() !== c.getDate()
  );
}

function renderUserAvatarHtml(): string {
  return `<div class="chat-user-avatar" aria-hidden="true">${ICON_ME}</div>`;
}

function groupHasNeedsAuth(group: GroupChatRecord): boolean {
  return group.messages.some((m) => m.status === "needs_auth");
}

function isExternalProviderId(providerId: ProviderId): boolean {
  return providerId === "api" || providerId === "cli";
}

function findAccountRecord(state: ManagerSnapshot, key: AccountKey | null): AccountRecord | undefined {
  if (!key || isExternalProviderId(key.providerId)) return undefined;
  return state.accounts.find((a) => a.providerId === key.providerId && a.uuid === key.uuid);
}

function findExternalAgent(state: ManagerSnapshot, key: AccountKey | null): ExternalAgentRecord | undefined {
  if (!key || !isExternalProviderId(key.providerId)) return undefined;
  return (state.externalAgents ?? []).find((e) => e.id === key.uuid);
}

function resolveMemberMeta(
  state: ManagerSnapshot,
  key: AccountKey
): {
  key: AccountKey;
  isExternal: boolean;
  acc?: AccountRecord;
  ext?: ExternalAgentRecord;
  alias: string;
  providerShort: string;
  loggedOut: boolean;
  pageError: string | null;
  warm: boolean;
  isDeepSeekWeb: boolean;
} {
  if (isExternalProviderId(key.providerId)) {
    const ext = findExternalAgent(state, key);
    return {
      key,
      isExternal: true,
      ext,
      alias: ext?.name ?? key.uuid.slice(0, 6),
      providerShort: key.providerId === "api" ? "API" : "CLI",
      loggedOut: !ext,
      pageError: null,
      warm: Boolean(ext),
      isDeepSeekWeb: false,
    };
  }
  const acc = findAccountRecord(state, key);
  const pInfo = state.providers.find((p) => p.id === key.providerId);
  const loggedOut = !acc || acc.authState === "logged_out";
  return {
    key,
    isExternal: false,
    acc,
    alias: acc?.alias ?? key.uuid.slice(0, 6),
    providerShort: pInfo ? t(pInfo.shortName) : key.providerId.toUpperCase(),
    loggedOut,
    pageError: loggedOut ? null : findAccountPageError(state, key),
    warm: state.warmAccounts.some((w) => sameAccountKey(w, key)),
    isDeepSeekWeb: isDeepSeekWebMember(state, key),
  };
}

function resolveMemberCategory(
  state: ManagerSnapshot,
  key: AccountKey
): { id: string; label: string } {
  if (key.providerId === "api") {
    return { id: "api", label: "OpenAI API" };
  }
  if (key.providerId === "cli") {
    return { id: "cli", label: t("本地 CLI") };
  }
  const pInfo = state.providers.find((p) => p.id === key.providerId);
  return {
    id: pInfo?.id ?? key.providerId,
    label: pInfo ? t(pInfo.shortName) : key.providerId.toUpperCase(),
  };
}

function groupByMemberCategory<T extends { key: AccountKey }>(
  state: ManagerSnapshot,
  items: T[]
): Array<{ id: string; label: string; items: T[] }> {
  const buckets = new Map<string, { id: string; label: string; items: T[] }>();
  for (const item of items) {
    const cat = resolveMemberCategory(state, item.key);
    let bucket = buckets.get(cat.id);
    if (!bucket) {
      bucket = { ...cat, items: [] };
      buckets.set(cat.id, bucket);
    }
    bucket.items.push(item);
  }
  const orderedIds: string[] = [
    ...state.providers.map((p) => p.id),
    "api",
    "cli",
  ];
  const result: Array<{ id: string; label: string; items: T[] }> = [];
  for (const id of orderedIds) {
    const b = buckets.get(id);
    if (b && b.items.length > 0) {
      result.push(b);
      buckets.delete(id);
    }
  }
  for (const b of buckets.values()) {
    if (b.items.length > 0) {
      result.push(b);
    }
  }
  return result;
}

function resolveGroupMessageSenderName(state: ManagerSnapshot, msg: GroupChatMessage): string {
  if (msg.sender && isExternalProviderId(msg.sender.providerId)) {
    return findExternalAgent(state, msg.sender)?.name || msg.senderName;
  }
  const acc = findAccountRecord(state, msg.sender);
  return acc?.alias || msg.senderName;
}

/** Stack v0.5.30 (D8): per-bubble send time (HH:MM, phone-local),
 * bottom-right inside the bubble, WA/Telegram style. createdAtMs is
 * populated for every source — the backend backfills 0 with now_ms
 * (session_manager.rs:10222, group_transport.rs:77/111) — but a
 * 0/empty value still falls back to "now" at render time rather than
 * showing 07:00 (epoch) or nothing. */
function bubbleTimeHtml(msg: GroupChatMessage): string {
  const ms = msg.createdAtMs > 0 ? msg.createdAtMs : Date.now();
  return `<span class="group-msg-time">${escapeHtml(formatShortTime(ms))}</span>`;
}

/** Stack v0.5.6 (item 6): quote shown above a user's reply message. */
function renderGroupReplyQuote(msg: GroupChatMessage): string {
  if (!msg.replyToMsgId || !msg.replyToSnippet) return "";
  return `<div class="group-msg-quote"><span class="group-msg-quote-name">${escapeHtml(msg.replyToSenderName || "")}</span><span class="group-msg-quote-text">${escapeHtml(msg.replyToSnippet)}</span></div>`;
}

/** Stack v0.5.18 (F6): short type label for a group-message file card —
 * the extension from the file name, else the mime subtype. */
function groupMediaFileMeta(m: GroupMediaAttachment): string {
  const name = (m.name || "").trim();
  const dot = name.lastIndexOf(".");
  if (dot > 0 && dot < name.length - 1) {
    const ext = name.slice(dot + 1).replace(/[^A-Za-z0-9]/g, "");
    if (ext) return ext.toUpperCase();
  }
  const mime = (m.mimeType || "").trim();
  const slash = mime.indexOf("/");
  if (slash >= 0) {
    const sub = mime.slice(slash + 1).replace(/[^A-Za-z0-9]/g, "");
    if (!sub || sub.toLowerCase() === "octet-stream") return "";
    if (sub.toLowerCase() === "plain") return "TXT";
    return sub.toUpperCase();
  }
  return "";
}

/** Stack v0.5.18 (F6): a grabbed file (real attachment or plain link)
 * renders as a tappable file card — icon + name (+ type when known) —
 * attached to the member's reply bubble. Images / videos are untouched. */
function renderGroupMediaFile(
  m: GroupMediaAttachment,
  msgId?: string,
  mediaIndex?: number
): string {
  const name = m.name || t("查看附件");
  const meta = groupMediaFileMeta(m);
  // Stack v0.5.27 (V3): identity attributes so the document click
  // handler can route the tap to the native open/materialize path
  // instead of letting the webview swallow the data: URL.
  const idAttrs =
    msgId !== undefined && mediaIndex !== undefined
      ? ` data-media-msg-id="${escapeHtml(msgId)}" data-media-index="${mediaIndex}"`
      : "";
  return `<a class="group-media-file" href="${escapeHtml(m.url)}" target="_blank" rel="noopener noreferrer" title="${escapeHtml(name)}"${idAttrs}><span class="group-media-file-icon">${ICON_FILE}</span><span class="group-media-file-body"><span class="group-media-file-name">${escapeHtml(name)}</span>${meta ? `<span class="group-media-file-meta">${escapeHtml(meta)}</span>` : ""}</span></a>`;
}

/** Stack v0.5.30 (D3/D6): collapsed media groups (web references /
 * files) — one row per message + kind; tap the row to expand, tap
 * again to collapse. Kept in a module set (like expandedReviewMsgIds)
 * because render() rebuilds #app wholesale. */
const expandedMediaGroups = new Set<string>();

/** Stack v0.5.30 (D3): is this "file" attachment really a web
 * reference from browsing, not a file the member deliberately sent?
 * Verified against the Rust extractor (protocol_muse.rs, read-only):
 * browsing references arrive as kind "file" with mime text/html
 * (muse_mime_for_filename maps html/htm -> text/html) or as "link"
 * preview parts routed into file cards; a deliberately sent file
 * carries a real MIME (text/plain, application/pdf, text/markdown,
 * ...) and/or a filename extension, usually with a cache_file. */
function mediaIsWebReference(m: GroupMediaAttachment): boolean {
  if (m.kind !== "file") return false;
  const mime = (m.mimeType ?? "").trim().toLowerCase();
  if (mime === "text/html" || mime.startsWith("text/html;")) return true;
  const name = (m.name ?? "").trim().toLowerCase();
  if (name.endsWith(".html") || name.endsWith(".htm")) return true;
  const path = (m.url || "").split(/[?#]/)[0]?.toLowerCase() ?? "";
  return path.endsWith(".html") || path.endsWith(".htm");
}

/** Stack v0.5.30 (D3): one media attachment as it appears inside a
 * bubble — image button (lightbox), lazy video poster, or file card.
 * Extracted verbatim from the two group-bubble render sites so the
 * D3/D6 grouping below applies to both. */
function renderGroupMediaItem(
  m: GroupMediaAttachment,
  msgId: string,
  mediaIndex: number
): string {
  if (m.kind === "image") {
    if (lostMediaKeys.has(videoKey(msgId, mediaIndex))) {
      return renderLostMediaPlaceholder(videoKey(msgId, mediaIndex));
    }
    const cacheFile = mediaCacheFile(m);
    const imgSrc = groupMediaImageSrc(m);
    return `<button class="group-media-img-btn" type="button" data-media-lightbox-url="${escapeHtml(m.url)}" data-media-lightbox-name="${escapeHtml(m.name || t("生成图片"))}" title="${escapeHtml(m.name || t("点击查看大图"))}" aria-label="${escapeHtml(m.name || t("点击查看大图"))}"${mediaImageButtonAttrs(m, msgId, mediaIndex)}><img class="group-media-img" src="${escapeHtml(imgSrc)}" alt="${escapeHtml(m.name || t("生成图片"))}" loading="lazy"${cacheFile && !mediaCacheAssetUrl(m) ? ` data-media-cache-file="${escapeHtml(cacheFile)}"` : ""} /></button>`;
  }
  if (m.kind === "video") {
    return renderGroupMediaVideo(m, msgId, mediaIndex);
  }
  return renderGroupMediaFile(m, msgId, mediaIndex);
}

/** Stack v0.5.30 (D6a): is this "file" attachment really just a bare
 * hyperlink the extractor turned into a card? Verified against Rust
 * (protocol_muse.rs:7673, read-only): muse_plain_link_file_attachment
 * turns a bare hyperlink — no MIME, no known extension — into kind
 * "file", mime None, name = host-derived file name (e.g. a lone
 * "https://example.com" becomes a big file card). A real file has a
 * MIME or a filename extension; Gofile links lead to a real file or a
 * meaningful preview, so they stay (compact) cards. */
function mediaUrlPathHasFileExt(url: string): boolean {
  const path = url.split(/[?#]/)[0] ?? "";
  const last = path.split("/").pop() ?? "";
  const dot = last.lastIndexOf(".");
  if (dot <= 0 || dot === last.length - 1) return false;
  return /^[a-z0-9]{1,10}$/i.test(last.slice(dot + 1));
}

function mediaIsPlainLinkCard(m: GroupMediaAttachment): boolean {
  if (m.kind !== "file") return false;
  if ((m.mimeType ?? "").trim()) return false;
  const url = (m.url || "").trim();
  if (!/^https?:\/\//i.test(url)) return false;
  let host = "";
  try {
    host = new URL(url).hostname.toLowerCase();
  } catch {
    return false;
  }
  if (host === "gofile.io" || host.endsWith(".gofile.io")) return false;
  return !mediaUrlPathHasFileExt(url);
}

/** Stack v0.5.30 (D6a): a bare hyperlink renders as inline clickable
 * text instead of a big file card — same <a class="md-link"> the
 * message text already uses for links, so it stays openable. */
function renderGroupMediaPlainLink(m: GroupMediaAttachment): string {
  const url = (m.url || "").trim();
  const display = (m.name || "").trim() || url;
  return `<a class="md-link group-media-plain-link" href="${escapeHtml(url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(display)}</a>`;
}

/** Stack v0.5.30 (D3): the collapse toggle row for a folded media
 * group — one row, tap to expand, tap again to collapse. */
function renderMediaCollapseRow(
  msgId: string,
  group: "web" | "file",
  count: number,
  expanded: boolean
): string {
  const label =
    group === "web"
      ? t("共 {0} 个网页参考", String(count))
      : t("共 {0} 个文件", String(count));
  return `<button class="group-media-collapse-btn" type="button" data-media-collapse="${escapeHtml(msgId)}:${group}"><span>${escapeHtml(label)}</span><span class="group-media-collapse-chev">${expanded ? "▾" : "▸"}</span></button>`;
}

/** Stack v0.5.30 (D3/D6): a message's media attachments — images,
 * videos and plain-link attachments render as before (links inline,
 * never as cards); web-reference cards fold into one "N referensi web"
 * row once there are WEB_REF_COLLAPSE_MIN or more (the answer text
 * stays visible above them; only the cards hide); deliberate file
 * cards fold into one "N file" row once there are FILE_COLLAPSE_MIN
 * or more. Below the thresholds everything renders normally. Folded
 * groups move after the other media (they are noise / bulk, not the
 * reply's content). */
const WEB_REF_COLLAPSE_MIN = 3;
const FILE_COLLAPSE_MIN = 4;
/** Stack v0.5.31 (E4): expanded state for image grids with 5+ images
 * (same pattern as expandedMediaGroups above — render() rebuilds #app
 * wholesale, so the state lives in a module set). Key: `${msgId}:img${firstIndex}`. */
const expandedImageGrids = new Set<string>();
const IMAGE_GRID_MAX_VISIBLE = 4;

/** Stack v0.5.31 (E4): one run of consecutive images as a WA/Telegram
 * grid — 1 image renders exactly as before (full-width); 2 images side
 * by side; 3–4 in a 2×2 grid; 5+ shows the first 4 + a "+N" tile that
 * expands the grid inline (tap again to collapse). The tile is a
 * plain button, not a media item, so it never enters the lightbox
 * item list; every image keeps its own lightbox button, so tap-to-
 * lightbox, Unduh/Bagikan and long-press are unchanged. */
function renderImageRun(
  run: Array<{ m: GroupMediaAttachment; mediaIndex: number }>,
  msgId: string
): string {
  if (run.length === 0) return "";
  if (run.length === 1) {
    return renderGroupMediaItem(run[0].m, msgId, run[0].mediaIndex);
  }
  const key = `${msgId}:img${run[0].mediaIndex}`;
  const expanded = expandedImageGrids.has(key);
  const shown = expanded ? run : run.slice(0, IMAGE_GRID_MAX_VISIBLE);
  const extra = run.length - shown.length;
  const moreTile =
    extra > 0
      ? `<button class="group-media-img-grid-more" type="button" data-media-grid-expand="${escapeHtml(key)}" aria-label="${escapeHtml(t("查看所有图片"))}">+${extra}</button>`
      : expanded
        ? `<button class="group-media-img-grid-more" type="button" data-media-grid-expand="${escapeHtml(key)}" aria-label="${escapeHtml(t("收起"))}">−</button>`
        : "";
  return `<div class="group-media-img-grid">${shown
    .map(({ m, mediaIndex }) => renderGroupMediaItem(m, msgId, mediaIndex))
    .join("")}${moreTile}</div>`;
}
/** Stack v0.5.36 (R17): video grouping (c) — display-only. A single
 * video generation yields a source video plus "Part N" cut clips; the
 * parts land in different bubbles. When one member's reply has
 * multiple video bubbles AND at least two sibling bubbles' texts
 * mention "Part N" (case-insensitive) AND this bubble's video does NOT
 * mention a part, this bubble's video is the source video — label it
 * "video sumber". NEVER hide, drop or collapse any video. If the
 * pattern is ambiguous (no Part N mentions, only one, or no
 * non-referencing video bubble), every video shows normally with NO
 * grouping. Group view only (the direct-chat call site does not pass
 * the flag). A "reply" is the consecutive same-sender run around the
 * message. Pure, so the rule can be unit-tested. */
function groupVideoIsSourceBubble(msgs: GroupChatMessage[], idx: number): boolean {
  const msg = msgs[idx];
  if (!msg || msg.role === "user") return false;
  if (!(msg.media ?? []).some((m) => m.kind === "video")) return false;
  if (/part\s*\d+/i.test(msg.content ?? "")) return false;
  const senderKey = (m: GroupChatMessage): string =>
    m.sender ? `${m.sender.providerId}:${m.sender.uuid}` : `role:${m.role}`;
  const key = senderKey(msg);
  let start = idx;
  while (start > 0 && senderKey(msgs[start - 1]) === key) start--;
  let end = idx;
  while (end + 1 < msgs.length && senderKey(msgs[end + 1]) === key) end++;
  const run = msgs.slice(start, end + 1);
  const videoBubbles = run.filter((m) => (m.media ?? []).some((x) => x.kind === "video"));
  if (videoBubbles.length < 2) return false;
  const partMentions = run.filter((m) => /part\s*\d+/i.test(m.content ?? "")).length;
  if (partMentions < 2) return false;
  return true;
}
function renderGroupMessageMedia(
  mediaItems: GroupMediaAttachment[],
  msgId: string,
  isSourceVideo = false
): string {
  if (mediaItems.length === 0) return "";
  const webRefs: Array<{ m: GroupMediaAttachment; mediaIndex: number }> = [];
  const files: Array<{ m: GroupMediaAttachment; mediaIndex: number }> = [];
  const rest: string[] = [];
  // Stack v0.5.31 (E4): consecutive images accumulate into one grid
  // run; a video (or anything else) flushes the run first, so mixed
  // image/video order is preserved.
  let imgRun: Array<{ m: GroupMediaAttachment; mediaIndex: number }> = [];
  const flushImgRun = () => {
    if (imgRun.length > 0) {
      rest.push(renderImageRun(imgRun, msgId));
      imgRun = [];
    }
  };
  mediaItems.forEach((m, mediaIndex) => {
    if (mediaIsWebReference(m)) {
      webRefs.push({ m, mediaIndex });
    } else if (mediaIsPlainLinkCard(m)) {
      flushImgRun();
      rest.push(renderGroupMediaPlainLink(m));
    } else if (m.kind === "file") {
      files.push({ m, mediaIndex });
    } else if (m.kind === "image") {
      imgRun.push({ m, mediaIndex });
    } else {
      flushImgRun();
      rest.push(renderGroupMediaItem(m, msgId, mediaIndex));
    }
  });
  flushImgRun();
  const key = `${msgId}:web`;
  let webHtml = "";
  if (webRefs.length >= WEB_REF_COLLAPSE_MIN) {
    const expanded = expandedMediaGroups.has(key);
    webHtml = expanded
      ? `<div class="group-media-collapse">${renderMediaCollapseRow(msgId, "web", webRefs.length, true)}<div class="group-media-collapse-items">${webRefs.map(({ m, mediaIndex }) => renderGroupMediaItem(m, msgId, mediaIndex)).join("")}</div></div>`
      : renderMediaCollapseRow(msgId, "web", webRefs.length, false);
  } else {
    webHtml = webRefs
      .map(({ m, mediaIndex }) => renderGroupMediaItem(m, msgId, mediaIndex))
      .join("");
  }
  const fileKey = `${msgId}:file`;
  let filesHtml = "";
  if (files.length >= FILE_COLLAPSE_MIN) {
    const expanded = expandedMediaGroups.has(fileKey);
    filesHtml = expanded
      ? `<div class="group-media-collapse">${renderMediaCollapseRow(msgId, "file", files.length, true)}<div class="group-media-collapse-items">${files.map(({ m, mediaIndex }) => renderGroupMediaItem(m, msgId, mediaIndex)).join("")}</div></div>`
      : renderMediaCollapseRow(msgId, "file", files.length, false);
  } else {
    filesHtml = files
      .map(({ m, mediaIndex }) => renderGroupMediaItem(m, msgId, mediaIndex))
      .join("");
  }
  const sourceLabel = isSourceVideo
    ? `<div class="group-media-source-label">${tHtml("源视频")}</div>`
    : "";
  return `<div class="group-msg-media">${sourceLabel}${rest.join("")}${filesHtml}${webHtml}</div>`;
}

/** Stack v0.5.27 (V1): media attachments may carry `cache_file` (R1,
 * Rust) — the file name inside the native media cache. The frontend
 * type in types.ts does not declare it yet (R1 owns the Rust shape),
 * so read it through this local extension instead of editing types.ts. */
type MediaWithCache = GroupMediaAttachment & {
  cache_file?: string | null;
  cacheFile?: string | null;
};

function mediaCacheFile(m: GroupMediaAttachment): string | null {
  const raw =
    (m as MediaWithCache).cache_file ?? (m as MediaWithCache).cacheFile ?? null;
  const name = typeof raw === "string" ? raw.trim() : "";
  return name ? name : null;
}

function mediaIsDataUrl(m: GroupMediaAttachment): boolean {
  return m.url.trimStart().toLowerCase().startsWith("data:");
}

/** Approximate decoded size of a data: URL (base64 length * 3/4).
 * Only used for the ≤2 MB legacy-image rule — never for video. */
function mediaDataUrlBytes(m: GroupMediaAttachment): number {
  const comma = m.url.indexOf(",");
  const b64 = comma >= 0 ? m.url.slice(comma + 1) : "";
  return Math.floor(b64.length * 0.75);
}

/** Media-cache dir (command `get_media_cache_dir`, R3). Fetched once
 * and cached; a missing command resolves to null instead of throwing,
 * so cached media simply falls back to its remote URL. */
let mediaCacheDir: string | null = null;
let mediaCacheDirPromise: Promise<string | null> | null = null;
function getMediaCacheDir(): Promise<string | null> {
  if (mediaCacheDir !== null) return Promise.resolve(mediaCacheDir);
  if (!mediaCacheDirPromise) {
    mediaCacheDirPromise = invoke<string>("get_media_cache_dir")
      .then((dir) => {
        mediaCacheDir =
          typeof dir === "string" && dir.trim() ? dir.replace(/\/+$/, "") : null;
        return mediaCacheDir;
      })
      .catch(() => null);
  }
  return mediaCacheDirPromise;
}

/** Stack v0.5.31: ask Rust to rebuild a media cache file that went
 * missing. "ok" = the file is on disk (cacheFile is its name); "gone"
 * = nothing to rebuild from; "failed" = a download was tried / the
 * command threw — retrying later may work. */
async function repairCachedMedia(
  groupId: string | null,
  msgId: string,
  mediaIndex: number
): Promise<{ status: "ok" | "failed" | "gone"; cacheFile: string | null }> {
  if (!groupId) return { status: "failed", cacheFile: null };
  try {
    const res = await invoke<{ status?: string; cacheFile?: string | null }>(
      "repair_media_attachment",
      { groupId, msgId, mediaIndex }
    );
    const status = res?.status === "ok" || res?.status === "gone" ? res.status : "failed";
    logFeatureFailure(
      "repair-media",
      `group=${groupId} msg=${msgId} index=${mediaIndex} status=${res?.status ?? "null"}`
    );
    return { status, cacheFile: res?.cacheFile ?? null };
  } catch (err) {
    logFeatureFailure(
      "repair-media",
      `group=${groupId} msg=${msgId} index=${mediaIndex} threw: ${String(err)}`
    );
    return { status: "failed", cacheFile: null };
  }
}

/** Asset URL for a cached attachment, or null when the cache dir is
 * not known yet / the command is unavailable. Never builds asset://
 * URLs by hand. */
function mediaCacheAssetUrl(m: GroupMediaAttachment): string | null {
  const file = mediaCacheFile(m);
  if (!file || !mediaCacheDir) return null;
  return convertFileSrc(`${mediaCacheDir}/${file}`);
}

/** Full asset URL for a playable/downloadable attachment: the cache
 * file when present (awaiting the cache dir if needed), else a remote
 * http(s) URL. Returns null for data: URLs and sandbox:// URLs with
 * no cache file — those must never be decoded or played directly. */
async function resolveMediaAssetUrl(m: GroupMediaAttachment): Promise<string | null> {
  const cached = mediaCacheAssetUrl(m);
  if (cached) return cached;
  if (mediaCacheFile(m)) {
    await getMediaCacheDir();
    return mediaCacheAssetUrl(m);
  }
  if (/^https?:\/\//i.test(m.url)) return m.url;
  return null;
}

/** Stack v0.5.27 (V1): <img> src for a member image. Cached images
 * use the asset URL once the cache dir is known; until then a 1x1
 * placeholder is rendered and bindEvents hydrates the real src (never
 * a giant data: URL in the DOM). Small legacy data: images (≤2 MB, no
 * cache_file) keep the proven direct render; a huge legacy data: image
 * with no cache file renders the placeholder instead of decoding. */
const MEDIA_PLACEHOLDER_1PX =
  "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
function groupMediaImageSrc(m: GroupMediaAttachment): string {
  const cached = mediaCacheAssetUrl(m);
  if (cached) return cached;
  if (mediaCacheFile(m)) return MEDIA_PLACEHOLDER_1PX;
  // Stack v0.5.35 (R6): an empty url resolved to the webview base URL
  // ("image failed to load: http://tauri.localhost/"). Never emit <img src="">.
  if (!m.url) return MEDIA_PLACEHOLDER_1PX;
  if (mediaIsDataUrl(m) && mediaDataUrlBytes(m) > 2 * 1024 * 1024) {
    return MEDIA_PLACEHOLDER_1PX;
  }
  return m.url;
}

/** Data attributes shared by the image button (lightbox + V4 actions)
 * and the <img> itself (cache hydration). */
function mediaImageButtonAttrs(
  m: GroupMediaAttachment,
  msgId: string,
  mediaIndex: number
): string {
  const cacheFile = mediaCacheFile(m);
  return ` data-media-msg-id="${escapeHtml(msgId)}" data-media-index="${mediaIndex}"${
    cacheFile ? ` data-media-cache-file="${escapeHtml(cacheFile)}"` : ""
  }${m.mimeType ? ` data-media-mime="${escapeHtml(m.mimeType)}"` : ""}`;
}

/** Stack v0.5.27 (V1): lazy video — no <video> element is ever
 * rendered when a group opens. A poster button (name + play icon) is
 * rendered instead; tapping it creates exactly one <video> from the
 * cached asset URL. A video whose only source is a data: URL with no
 * cache_file is never decoded: it renders as a failed placeholder. */
function renderGroupMediaVideo(
  m: GroupMediaAttachment,
  msgId: string,
  mediaIndex: number
): string {
  const key = videoKey(msgId, mediaIndex);
  const name = m.name || t("视频");
  if (lostMediaKeys.has(key)) {
    return `<div class="group-media-video-wrap">${renderLostMediaPlaceholder(key)}</div>`;
  }
  if (failedVideoKeys.has(key) || (!mediaCacheFile(m) && mediaIsDataUrl(m))) {
    if (!mediaCacheFile(m) && mediaIsDataUrl(m)) failedVideoKeys.add(key);
    return `<div class="group-media-video-wrap"><button class="group-media-failed" type="button" data-media-video-failed="${escapeHtml(key)}" data-media-video-msg-id="${escapeHtml(msgId)}" data-media-video-index="${mediaIndex}">${escapeHtml(t("视频加载失败，点击重试"))}</button></div>`;
  }
  return `<div class="group-media-video-wrap"><button class="group-media-video-poster" type="button" data-media-video-poster="${escapeHtml(key)}" data-media-video-msg-id="${escapeHtml(msgId)}" data-media-video-index="${mediaIndex}"><span class="group-media-video-play" aria-hidden="true">▶</span><span class="group-media-video-poster-body"><span class="group-media-video-poster-name">${escapeHtml(name)}</span><span class="group-media-video-poster-hint">${escapeHtml(t("播放视频"))}</span></span></button></div>`;
}

/** Stack v0.5.27 (V6): the relay chain ends silently in Rust; when R1
 * (option b) closes the chain it tags the closing message's stageLabel
 * with the reason. Show that reason as a closing notice on the bubble
 * instead of letting the relay end without a word. The plan's two
 * phrases are matched in Indonesian/English/Chinese; any other label
 * starting with the "Relay selesai/finished" prefix is shown verbatim
 * (what Rust sent). */
function relayEndNoticeHtml(msg: GroupChatMessage): string {
  const label = (msg.stageLabel ?? "").trim();
  if (!label) return "";
  const lower = label.toLowerCase();
  const isAllSpoken =
    lower.includes("semua anggota sudah bicara") ||
    lower.includes("all members have spoken") ||
    lower.includes("所有成员已发言");
  const isHopLimit =
    lower.includes("batas hop tercapai") ||
    lower.includes("hop limit") ||
    lower.includes("接力上限");
  const isRelayEnd =
    isAllSpoken ||
    isHopLimit ||
    lower.startsWith("relay selesai") ||
    lower.startsWith("relay finished") ||
    lower.startsWith("relay 已结束");
  if (!isRelayEnd) return "";
  const text = isAllSpoken
    ? t("Relay 已结束：所有成员已发言")
    : isHopLimit
      ? t("Relay 已结束：已达到接力上限")
      : label;
  return `<div class="relay-end-notice">${escapeHtml(text)}</div>`;
}

/** Find one media attachment by message id + index, across the active
 * group and all direct chats. Returns the group id when the message
 * belongs to a group (needed to materialize legacy attachments). */
function findMediaAttachment(
  state: ManagerSnapshot,
  msgId: string,
  mediaIndex: number
): { m: GroupMediaAttachment; groupId: string | null } | null {
  for (const g of state.groupChats) {
    const msg = g.messages.find((x) => x.id === msgId);
    const m = msg?.media?.[mediaIndex];
    if (m) return { m, groupId: g.id };
  }
  for (const dc of state.cueDirectChats ?? []) {
    const msg = dc.messages.find((x) => x.id === msgId);
    const m = msg?.media?.[mediaIndex];
    if (m) return { m, groupId: null };
  }
  return null;
}

function setSnapshotNotice(text: string): void {
  if (snapshot) {
    snapshot = { ...snapshot, notice: text };
  }
  rerenderPreservingScroll();
}

/** Stack v0.5.27 (V4/V3): resolve a cache file for an image/file that
 * only exists as a legacy data: URL — materialize it via R1 first.
 * Returns null when there is nothing materializable (no cache file,
 * no group to materialize in). */
async function resolveMediaCacheFile(ref: MediaRef): Promise<string | null> {
  if (ref.cacheFile) return ref.cacheFile;
  if (ref.groupId && ref.msgId && ref.mediaIndex !== null) {
    try {
      const res = await invoke<{
        ok: boolean;
        cacheFile?: string | null;
        cache_file?: string | null;
      }>(
        "materialize_media_attachment",
        // Stack v0.5.28 (S4): Tauri 2.12 expects camelCase keys from JS.
        { groupId: ref.groupId, msgId: ref.msgId, mediaIndex: ref.mediaIndex }
      );
      // Stack v0.5.31: MaterializeMediaResult serializes camelCase
      // (#[serde(rename_all = "camelCase")] in lib.rs) — the old code
      // read cache_file, which is always undefined, so a successful
      // materialize was reported as a failure.
      const materialized = res?.cacheFile ?? res?.cache_file ?? null;
      if (res?.ok && materialized) return materialized;
      // Stack v0.5.28 (S6): materialize was attempted and failed.
      // Stack v0.5.35 (R6): log ONCE per (group,msg,index) — the old path
      // logged on every render and flooded the 400-line Diagnosis ring.
      const matKey = `mat:${ref.groupId}:${ref.msgId}:${ref.mediaIndex}`;
      if (!loggedRenderFailures.has(matKey)) {
        loggedRenderFailures.add(matKey);
        logFeatureFailure(
          "materialize",
          `group=${ref.groupId} msg=${ref.msgId} index=${ref.mediaIndex} ok=${res?.ok ?? "null"}`
        );
      }
    } catch (err) {
      // Command missing / materialize failed — caller shows the notice.
      const matKey = `mat:${ref.groupId}:${ref.msgId}:${ref.mediaIndex}:threw`;
      if (!loggedRenderFailures.has(matKey)) {
        loggedRenderFailures.add(matKey);
        logFeatureFailure(
          "materialize",
          `group=${ref.groupId} msg=${ref.msgId} index=${ref.mediaIndex} threw: ${String(err)}`
        );
      }
    }
  }
  return null;
}

function guessImageMime(name: string): string | null {
  const lower = name.toLowerCase();
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
  if (lower.endsWith(".webp")) return "image/webp";
  if (lower.endsWith(".gif")) return "image/gif";
  if (lower.endsWith(".mp4")) return "video/mp4";
  return null;
}

/** Stack v0.5.27 (V4): download (save) or share one image through the
 * native commands (R3). Never blob+anchor. Every failure ends in a
 * notice, never silence. */
async function saveOrShareImage(
  ref: MediaRef,
  mode: "save" | "share"
): Promise<void> {
  const file = await resolveMediaCacheFile(ref);
  if (!file) {
    // Stack v0.5.28 (S6): nothing materializable — a failure branch.
    logFeatureFailure(
      mode === "save" ? "save-image" : "share-image",
      `${ref.name || ref.msgId}: no cache file, nothing materializable`
    );
    setSnapshotNotice(t("图片尚未就绪，无法下载"));
    return;
  }
  const mime = ref.mimeType || guessImageMime(ref.name) || "image/png";
  try {
    const res = await invoke<{ ok: boolean; path?: string | null; message?: string | null }>(
      mode === "save" ? "save_media_file" : "share_media_file",
      // Stack v0.5.28 (S4): Tauri 2.12 expects camelCase keys from JS.
      { fileName: file, mimeType: mime, displayName: ref.name }
    );
    if (res?.ok) {
      setSnapshotNotice(mode === "save" ? t("图片已保存") : t("图片已分享"));
    } else {
      logFeatureFailure(
        mode === "save" ? "save-image" : "share-image",
        `${file} ok=false${res?.message ? `: ${res.message}` : ""}`
      );
      setSnapshotNotice(
        mode === "save" ? t("图片下载失败") : t("图片分享失败")
      );
    }
  } catch (err) {
    logFeatureFailure(
      mode === "save" ? "save-image" : "share-image",
      `${file} threw: ${String(err)}`
    );
    setSnapshotNotice(mode === "save" ? t("图片下载失败") : t("图片分享失败"));
  }
}

/** Stack v0.5.28 (S13): save / share one already-resolved file through
 * the native commands (never blob+anchor). Used as the fallback when no
 * app can open a file — a dead end is replaced by a working alternative.
 * Every failure is logged with a feature tag (S6). */
async function saveOrShareGroupFile(
  file: string,
  ref: MediaRef,
  mode: "save" | "share"
): Promise<void> {
  const feature = mode === "save" ? "save-file" : "share-file";
  try {
    const res = await invoke<{ ok: boolean; path?: string | null; message?: string | null }>(
      mode === "save" ? "save_media_file" : "share_media_file",
      // Stack v0.5.28 (S4): Tauri 2.12 expects camelCase keys from JS.
      {
        fileName: file,
        mimeType: ref.mimeType || "application/octet-stream",
        displayName: ref.name,
      }
    );
    if (res?.ok) {
      setSnapshotNotice(
        mode === "save" ? t("文件已保存到下载文件夹") : t("文件已分享")
      );
    } else {
      logFeatureFailure(
        feature,
        `${file} ok=false${res?.message ? `: ${res.message}` : ""}`
      );
      setSnapshotNotice(
        mode === "save" ? t("文件保存失败") : t("文件分享失败")
      );
    }
  } catch (err) {
    logFeatureFailure(feature, `${file} threw: ${String(err)}`);
    setSnapshotNotice(
      mode === "save" ? t("文件保存失败") : t("文件分享失败")
    );
  }
}

/** Stack v0.5.27 (V3): open one file card through the native command.
 * Cached file → open directly; legacy data: URL → materialize first;
 * http(s) → external browser as before. Failures get a notice.
 * Stack v0.5.28 (S13): when the open fails because NO app can open the
 * file ("No app can open this file" from Kotlin), offer save-to-Downloads
 * first, then share, instead of a dead end. A file genuinely missing
 * from the cache still gets the plain "file not found" notice. */
async function openGroupMediaFile(msgId: string, mediaIndex: number): Promise<void> {
  if (!snapshot) {
    setSnapshotNotice(t("文件无法打开"));
    return;
  }
  const found = findMediaAttachment(snapshot, msgId, mediaIndex);
  if (!found) {
    setSnapshotNotice(t("文件无法打开"));
    return;
  }
  const { m, groupId } = found;
  const ref: MediaRef = {
    cacheFile: mediaCacheFile(m),
    mimeType: m.mimeType ?? null,
    name: m.name || t("查看附件"),
    groupId,
    msgId,
    mediaIndex,
    url: m.url,
  };
  const file = await resolveMediaCacheFile(ref);
  if (file) {
    try {
      const res = await invoke<{ ok: boolean; message?: string | null }>(
        "open_media_file",
        // Stack v0.5.28 (S4): Tauri 2.12 expects camelCase keys from JS.
        { fileName: file, mimeType: ref.mimeType || "application/octet-stream" }
      );
      if (!res?.ok) {
        const msg = res?.message ?? "";
        logFeatureFailure(
          "open-file",
          `${file} ok=false${msg ? `: ${msg}` : ""}`
        );
        if (/no app can open/i.test(msg)) {
          // S13 fallback: save to Downloads, else offer share.
          if (window.confirm(t("没有应用可以打开此文件，是否保存到下载文件夹？"))) {
            await saveOrShareGroupFile(file, ref, "save");
          } else if (window.confirm(t("是否通过分享发送此文件？"))) {
            await saveOrShareGroupFile(file, ref, "share");
          } else {
            setSnapshotNotice(t("文件无法打开"));
          }
        } else if (/not found/i.test(msg)) {
          // Stack v0.5.35 (R6): the cache file was wiped — rebuild it from
          // the stored origin first, then retry the open once.
          const rep = await repairCachedMedia(groupId, msgId, mediaIndex);
          if (rep.status === "ok" && rep.cacheFile) {
            const retry = await invoke<{ ok: boolean; message?: string | null }>(
              "open_media_file",
              {
                fileName: rep.cacheFile,
                mimeType: ref.mimeType || "application/octet-stream",
              }
            ).catch(() => null);
            if (retry?.ok) return;
          }
          setSnapshotNotice(
            rep.status === "gone" ? t("文件已丢失且无法重建") : t("文件不存在")
          );
        } else {
          setSnapshotNotice(
            msg ? `${t("文件无法打开")}：${msg}` : t("文件无法打开")
          );
        }
      }
    } catch (err) {
      logFeatureFailure("open-file", `${file} threw: ${String(err)}`);
      setSnapshotNotice(t("文件无法打开"));
    }
    return;
  }
  if (/^https?:\/\//i.test(m.url)) {
    void invoke("open_external_url", { url: m.url }).catch(() => {});
    return;
  }
  setSnapshotNotice(t("附件尚未就绪"));
}

/** Stack v0.5.27 (V9): the A3 recover/discard banner in Me/settings.
 * "Pulihkan" unblocks saves (clear_store_load_failed) — the .bak was
 * already tried automatically at startup, so if the flag is still set
 * the backup could not be read either; the notice says so honestly
 * instead of claiming a restore happened. */
function renderStoreLoadFailedBanner(): string {
  if (!storeLoadFailed || storeLoadFailedDismissed) return "";
  return `
    <div class="store-load-failed-banner" role="alert">
      <div class="store-load-failed-title">${tHtml("数据文件损坏")}</div>
      <div class="store-load-failed-desc">${tHtml("数据文件已损坏，备份也无法读取，请选择如何处理。")}</div>
      <div class="store-load-failed-actions">
        <button id="store-recover-btn" class="btn primary" type="button">${tHtml("从备份恢复")}</button>
        <button id="store-discard-btn" class="btn" type="button">${tHtml("丢弃并重新开始")}</button>
      </div>
    </div>`;
}

async function resolveStoreLoadFailed(choice: "recover" | "discard"): Promise<void> {
  try {
    await invoke("clear_store_load_failed");
  } catch {
    // Command not exposed yet — dismiss locally anyway; the flag only
    // gates saves, and the empty store is already in use.
  }
  storeLoadFailed = false;
  storeLoadFailedDismissed = true;
  setSnapshotNotice(
    choice === "recover"
      ? t("已解除保存锁定，请检查账号与群聊是否完整")
      : t("已丢弃损坏的数据，从空白开始")
  );
}

/** Stack v0.5.6 (item 6): arm the composer to reply to a member's message.
 * The backend then targets only that member for the turn. */
function startGroupReply(state: ManagerSnapshot, msg: GroupChatMessage): void {
  if (!state.activeGroupId || !msg.sender || !msg.content.trim()) return;
  const senderName = resolveGroupMessageSenderName(state, msg);
  const snippet = msg.content.replace(/\s+/g, " ").trim().slice(0, 120);
  groupReplyTo[state.activeGroupId] = {
    msgId: msg.id,
    senderKey: msg.sender,
    senderName,
    snippet,
  };
  render();
  document.querySelector<HTMLTextAreaElement>("#group-chat-input")?.focus();
}

function resolveAccountAvatarUrl(
  acc?: { providerId?: string; avatarUrl?: string | null } | null
): string | undefined {
  if (acc?.avatarUrl) return acc.avatarUrl;
  if (acc?.providerId === "dot") return "/logos/dot.png";
  return undefined;
}

function renderMemberAvatarNode(
  _state: ManagerSnapshot,
  acc: AccountRecord | undefined,
  fallbackName: string,
  extraClass = "",
  externalKind?: ExternalAgentKind
): string {
  if (externalKind) {
    const extCls = externalKind === "openai_api" ? "ext-api" : "ext-cli";
    const badge = externalKind === "openai_api" ? "API" : "CLI";
    return `<div class="avatar ${extCls} ${escapeHtml(extraClass)}">${badge}</div>`;
  }
  const avUrl = resolveAccountAvatarUrl(acc);
  if (avUrl) {
    return `<div class="avatar has-photo ${escapeHtml(extraClass)}"><img src="${escapeHtml(avUrl)}" class="avatar-photo" alt="" draggable="false" /></div>`;
  }
  const cls = acc ? acc.providerId : "custom";
  const initial = Array.from((acc?.alias || fallbackName).trim())[0]?.toUpperCase() || "#";
  return `<div class="avatar ${cls} ${escapeHtml(extraClass)}">${escapeHtml(initial)}</div>`;
}

function effectiveSwitchingKey(state: ManagerSnapshot): AccountKey | null {
  return state.switchingAccount ?? optimisticSwitching;
}

function renderProviderLogo(provider: ProviderInfo, extraClass = ""): string {
  const cfg = PROVIDER_LOGOS[provider.id];
  if (cfg) {
    const cls = `${extraClass} ${cfg.fullBleed ? "full-bleed" : ""} ${cfg.monoDark ? "mono-dark-logo" : ""}`.trim();
    return `<img src="${cfg.src}" alt="${escapeHtml(t(provider.shortName))}" class="${cls}" draggable="false" />`;
  }
  const initial = Array.from(provider.shortName.trim())[0]?.toUpperCase() || "A";
  const color = provider.isCustom ? customProviderBadgeColor(provider.id) : "";
  const styleAttr = color ? ` style="background:${color};color:#fff"` : "";
  return `<span class="group-provider-tag ${escapeHtml(extraClass)}"${styleAttr}>${escapeHtml(initial)}</span>`;
}

function renderCategoryIcon(
  state: ManagerSnapshot,
  cat: { id: string; label: string }
): string {
  if (cat.id === "api") {
    return `<span class="cat-ext-icon ext-api" aria-hidden="true">API</span>`;
  }
  if (cat.id === "cli") {
    return `<span class="cat-ext-icon ext-cli" aria-hidden="true">&gt;_</span>`;
  }
  const provider = state.providers.find((p) => p.id === cat.id);
  if (provider) {
    return renderProviderLogo(provider, "cat-logo-img");
  }
  const initial = Array.from(cat.label.trim())[0]?.toUpperCase() || "A";
  return `<span class="group-provider-tag">${escapeHtml(initial)}</span>`;
}

function computeAvatarText(acc: AccountRecord): string {
  if (acc.autoAlias) {
    return "@";
  }
  const clean = acc.alias.trim();
  const first = Array.from(clean)[0];
  return first ? first.toUpperCase() : "#";
}

function displayAccountAlias(alias: string): string {
  // The backend uses "已登录账号" as the placeholder alias when an
  // account is signed in but no display name could be resolved.
  // Show its translation instead of the raw Chinese placeholder.
  return alias === "已登录账号"
    ? t("已登录账号")
    : alias === "待登录账号"
      ? t("待登录账号")
      : alias;
}

/**
 * Stack v0.5.5: short display name for member chips and picker rows.
 * Account aliases are usually raw email handles (alex.allen1991@haimail.top);
 * chips must show the readable name part ("alex.allen1991"), never the
 * full truncated handle. Non-email aliases pass through unchanged.
 */
function shortMemberDisplayName(alias: string): string {
  const clean = displayAccountAlias(alias).trim();
  const at = clean.indexOf("@");
  if (at > 0) return clean.slice(0, at);
  return clean;
}

/**
 * Stack v0.5.8: translate quota fragments that still arrive in Chinese from
 * the provider webview quota hooks (the Rust protocol path is translated
 * server-side now, but the injected-JS blobs keep producing Chinese labels).
 * Anything already translated (or unknown) passes through unchanged.
 */
function translateQuotaText(raw: string): string {
  const s = (raw ?? "").trim();
  if (!s) return "";
  const exact: Record<string, string> = {
    "正在同步额度…": t("正在同步额度…"),
    "额度充足": t("额度充足"),
    "无限额度": t("无限额度"),
    "额度偏低": t("额度偏低"),
    "已用尽": t("已用尽"),
    "额度已用尽": t("已用尽"),
    "每日积分": t("每日积分"),
    "订阅版": t("订阅版"),
    "赠送版": t("赠送版"),
    "免费版": t("免费版"),
    "基础额度": t("基础额度"),
    "Hark 用量": t("Hark 用量"),
    "Hark 额度": t("Hark 额度"),
    "Muse 额度": t("Muse 额度"),
    "Cue 额度": t("Cue 额度"),
    "小豆额度": t("小豆额度"),
    "Dot 额度": t("Dot 额度"),
    "额外的使用额度": t("额外的使用额度"),
    "每日上限": t("每日上限"),
    "每月上限": t("每月上限"),
    "从不过期": t("从不过期"),
  };
  if (exact[s]) return exact[s];
  let m = s.match(/^剩余额度\s*(\d+(?:\.\d+)?)\s*%$/);
  if (m) return t("剩余额度 {0}%", m[1]);
  m = s.match(/^剩余额度\s*(\d+(?:\.\d+)?)$/);
  if (m) return t("剩余额度 {0}", m[1]);
  m = s.match(/^已使用\s*(\d+(?:\.\d+)?)\s*%$/);
  if (m) return t("已用 {0}%", m[1]);
  // Stack v0.5.9 (P0-3): "剩余 X/Y" (e.g. "剩余 1800/7200") escaped before.
  m = s.match(/^剩余\s*(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)$/);
  if (m) return t("剩余 {0} / {1}", m[1], m[2]);
  m = s.match(/^(?:剩余|余)\s*(\d+(?:\.\d+)?)\s*(?:积分|credits?|tokens?)?$/);
  if (m) return t("剩余 {0}", m[1]);
  m = s.match(/^(\d+(?:\.\d+)?)\s*积分$/);
  if (m) return t("{0} 积分", m[1]);
  m = s.match(/^约\s*(\d+)\s*天\s*(\d+)\s*小时后重置$/);
  if (m) return t("约 {0} 天 {1} 小时后重置", m[1], m[2]);
  m = s.match(/^约\s*(\d+)\s*天后重置$/);
  if (m) return t("约 {0} 天后重置", m[1]);
  m = s.match(/^约\s*(\d+)\s*小时\s*(\d+)\s*分后重置$/);
  if (m) return t("约 {0} 小时 {1} 分后重置", m[1], m[2]);
  m = s.match(/^约\s*(\d+)\s*小时后重置$/);
  if (m) return t("约 {0} 小时后重置", m[1]);
  m = s.match(/^约\s*(\d+)\s*分钟后重置$/);
  if (m) return t("约 {0} 分钟后重置", m[1]);
  // "将在 X 重置" — X may be a Chinese date ("今天 14:30", "3月5日 14:30",
  // "2026年3月5日 14:30"). Normalize the date words, keep the time.
  m = s.match(/^将在\s*(.+?)\s*重置$/);
  if (m) return t("{0}重置", normalizeChineseResetDate(m[1]));
  m = s.match(/^有效期至\s*(.+)$/);
  if (m) return t("有效期至 {0}", m[1]);
  m = s.match(/^当前\s*(.+?)\s*\/\s*(.+)$/);
  if (m) return t("当前 {0} / {1}", m[1], m[2]);
  m = s.match(/^周期[:：]\s*(.+)$/);
  if (m) return t("周期：{0}", m[1]);
  return s;
}

/** Turn a Chinese reset-date fragment into a language-neutral form. */
function normalizeChineseResetDate(s: string): string {
  let out = s.trim();
  out = out.replace(/^今天/, t("今天")).replace(/^明天/, t("明天"));
  out = out.replace(/(\d+)年(\d+)月(\d+)日/g, "$1/$2/$3");
  out = out.replace(/(\d+)月(\d+)日/g, "$1/$2");
  return out;
}

function splitQuotaValue(raw: string): { main: string; note: string | null } {
  const m = raw.trim().match(/^(.*?)\s*[（(]([^）)]+)[）)]\s*$/);
  if (m && m[1].trim()) {
    return { main: translateQuotaText(m[1].trim()), note: translateQuotaText(m[2].trim()) };
  }
  return { main: translateQuotaText(raw.trim()), note: null };
}

type QuotaStatus = "normal" | "extra" | "low" | "critical";

/** Stack v0.5.9 (P0-4): structured window kinds from the backend ("5h" | "day" |
 * "week" | "month"). Falls back to regexing the (translated) labels when the
 * backend did not provide one (older cached data / other providers). */
function quotaWindowKinds(d: QuotaDetail | null | undefined): {
  plan: string | null;
  extra: string | null;
} {
  if (!d) return { plan: null, extra: null };
  const plan =
    d.planWindowKind ??
    (/5小时|5h|5 jam/i.test(d.planLabel) ? "5h" : null);
  let extra: string | null = d.extraWindowKind ?? null;
  if (extra === null && d.extraLabel) {
    if (/周|weekly|mingguan/i.test(d.extraLabel)) extra = "week";
    else if (/月|monthly|bulanan/i.test(d.extraLabel)) extra = "month";
  }
  return { plan, extra };
}

function resolveQuotaState(acc: AccountRecord): {
  status: QuotaStatus;
  label: string;
  extraDepleted: boolean;
} {
  if (acc.quotaDetail) {
    const d = acc.quotaDetail;
    const planUsed = d.planUsedPercent;
    const planVal = d.planValue || "";
    // Stack v0.5.8: the Rust protocol path now produces translated values,
    // so the status detection must recognize every language form.
    const planDepleted =
      (planUsed !== null && planUsed >= 100) ||
      planVal.includes("用尽") ||
      planVal.includes("DEPLETED") ||
      planVal.includes("Depleted") ||
      planVal.includes("Habis");
    const planLow =
      !planDepleted &&
      ((planUsed !== null && planUsed >= 85) ||
        planVal.includes("偏低") ||
        planVal.includes("LOW") ||
        planVal.includes("Quota low") ||
        planVal.includes("Kuota rendah"));
    const hasExtra = Boolean(
      d.extraLabel || d.extraValue || d.extraUsedPercent !== null
    );
    const extraUsed = d.extraUsedPercent;
    const extraVal = d.extraValue || "";
    const extraDepleted =
      hasExtra &&
      ((extraUsed !== null && extraUsed >= 100) ||
        extraVal.includes("用尽") ||
        extraVal.includes("耗尽") ||
        extraVal.includes("DEPLETED") ||
        extraVal.includes("Depleted") ||
        extraVal.includes("Habis") ||
        /剩余\s*0(\s|个|口|$)/.test(extraVal) ||
        /Remaining\s*0(\s|credits?|$)/i.test(extraVal) ||
        /Sisa\s*0(\s|kredit|$)/i.test(extraVal));
    const extraLow =
      hasExtra &&
      !extraDepleted &&
      ((extraUsed !== null && extraUsed >= 85) ||
        extraVal.includes("偏低") ||
        extraVal.includes("LOW") ||
        extraVal.includes("Quota low") ||
        extraVal.includes("Kuota rendah"));
    const kinds = quotaWindowKinds(d);
    const extraIsCap = kinds.extra !== null;

    if (extraIsCap) {
      if (planDepleted) {
        return {
          status: "critical",
          label: kinds.plan === "5h" ? t("已限额") : t("日满"),
          extraDepleted,
        };
      }
      if (extraDepleted) {
        return {
          status: "critical",
          label: kinds.extra === "week" ? t("周满") : t("月满"),
          extraDepleted,
        };
      }
      if (planLow || extraLow) {
        return { status: "low", label: t("偏低"), extraDepleted };
      }
      return { status: "normal", label: "", extraDepleted };
    }

    if (planDepleted) {
      if (!hasExtra || extraDepleted) {
        return { status: "critical", label: t("用尽"), extraDepleted };
      }
      if (extraLow) {
        return { status: "low", label: t("偏低"), extraDepleted };
      }
      return { status: "extra", label: t("用额外"), extraDepleted };
    }
    if (planLow) {
      if (!hasExtra || extraDepleted) {
        return { status: "low", label: t("偏低"), extraDepleted };
      }
      return { status: "normal", label: "", extraDepleted };
    }
    return { status: "normal", label: "", extraDepleted };
  }

  // Stack v0.5.9 (P0-5): the fallback must recognize the translated forms too
  // (the structured path above already does); previously only Chinese was checked.
  const qtFallback = acc.quotaText || "";
  const qtDepleted =
    qtFallback.includes("用尽") ||
    /depleted/i.test(qtFallback) ||
    /habis/i.test(qtFallback) ||
    /quota reached/i.test(qtFallback);
  const qtLow =
    qtFallback.includes("偏低") ||
    /quota low/i.test(qtFallback) ||
    /kuota rendah/i.test(qtFallback) ||
    qtFallback.includes("LOW");
  if (acc.quotaPercent === 0 || qtDepleted) {
    return { status: "critical", label: t("用尽"), extraDepleted: false };
  }
  if (
    (typeof acc.quotaPercent === "number" && acc.quotaPercent <= 15) ||
    qtLow
  ) {
    return { status: "low", label: t("偏低"), extraDepleted: false };
  }
  return { status: "normal", label: "", extraDepleted: false };
}

function scoreAccountAvailability(
  acc: AccountRecord,
  pageError?: string | null
): {
  tier: number;
  score: number;
  available: boolean;
} {
  if (acc.authState === "logged_out" || pageError) {
    return { tier: 0, score: -1, available: false };
  }
  const q = resolveQuotaState(acc);
  if (q.status === "critical") {
    return { tier: 1, score: 0, available: false };
  }
  const d = acc.quotaDetail;
  if (d) {
    if (d.planUsedPercent === null && /无限|UNLIMITED/i.test(d.planValue)) {
      return { tier: 6, score: 100, available: true };
    }
    const extraIsCap = quotaWindowKinds(d).extra !== null;
    if (q.status === "extra") {
      const extraRem =
        typeof d.extraUsedPercent === "number" ? Math.max(0, 100 - d.extraUsedPercent) : 50;
      return { tier: 2, score: 200 + extraRem, available: true };
    }
    let rem =
      typeof d.planUsedPercent === "number"
        ? Math.max(0, 100 - d.planUsedPercent)
        : typeof acc.quotaPercent === "number"
          ? acc.quotaPercent
          : 50;
    if (extraIsCap && typeof d.extraUsedPercent === "number") {
      rem = Math.min(rem, Math.max(0, 100 - d.extraUsedPercent));
    }
    return { tier: q.status === "low" ? 3 : 5, score: rem, available: true };
  }
  if (typeof acc.quotaPercent === "number") {
    return { tier: q.status === "low" ? 3 : 5, score: acc.quotaPercent, available: true };
  }
  if (acc.authState === "authenticated") {
    return { tier: 4, score: 50, available: true };
  }
  return { tier: 2, score: 50, available: true };
}

function compareAccountAvailability(
  a: AccountRecord,
  b: AccountRecord,
  state?: ManagerSnapshot | null
): number {
  const sa = scoreAccountAvailability(a, state ? findAccountPageError(state, a) : null);
  const sb = scoreAccountAvailability(b, state ? findAccountPageError(state, b) : null);
  if (sb.tier !== sa.tier) return sb.tier - sa.tier;
  return sb.score - sa.score;
}

function formatShortResetText(raw: string | null): string {
  const clean = (raw ?? "").trim();
  if (!clean) return "";
  // Stack v0.5.8: translate JS-blob Chinese reset text first (the Rust
  // protocol path already arrives translated and passes through unchanged).
  const translated = translateQuotaText(clean);
  const m = translated.match(/^(?:每周限额将在|周限额重置时间[:：]?|将在)\s*(.+?)\s*$/);
  if (m && m[1]) {
    const inner = m[1].trim();
    return inner.endsWith("重置") ? inner : t("{0}重置", inner);
  }
  return translated;
}

function formatShortExtraText(
  detail: QuotaDetail,
  extraDepleted: boolean
): string | null {
  if (
    !detail.extraLabel &&
    !detail.extraValue &&
    detail.extraUsedPercent === null
  ) {
    return null;
  }
  const kinds = quotaWindowKinds(detail);
  const prefix =
    kinds.extra === "month"
      ? t("月")
      : kinds.extra === "week"
        ? t("周")
        : t("额外");
  if (extraDepleted) {
    return t("{0} 100% · 已耗尽", prefix);
  }
  const parsed = splitQuotaValue(detail.extraValue ?? "");
  const pctPart =
    typeof detail.extraUsedPercent === "number"
      ? `${detail.extraUsedPercent}%`
      : parsed.main.replace(/^已使用\s*/, "").trim();
  const notePart = parsed.note
    ? parsed.note
        .replace(/^剩余\s*/, "余 ")
        .replace(/个?口令$/, "")
        .replace(/\s*tokens?$/i, "")
        .trim()
    : "";
  if (pctPart && notePart) {
    return `${prefix} ${pctPart} · ${notePart}`;
  }
  if (notePart) {
    return `${prefix} · ${notePart}`;
  }
  if (pctPart) {
    return `${prefix} ${pctPart}`;
  }
  return detail.extraLabel ?? t("额外额度");
}

type CookieExpiryTone = "normal" | "warn" | "critical" | "expired" | "session";

interface CookieExpiryDisplay {
  tone: CookieExpiryTone;
  shortText: string;
  detailText: string;
  tooltip: string;
}

function formatLocalDateTime(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatCookieExpiry(acc: AccountRecord): CookieExpiryDisplay | null {
  if (acc.authState === "logged_out") return null;

  if (typeof acc.cookieExpiresAtMs === "number") {
    const diffMs = acc.cookieExpiresAtMs - Date.now();
    const absStr = formatLocalDateTime(acc.cookieExpiresAtMs);
    if (diffMs <= 0) {
      return {
        tone: "expired",
        shortText: t("Cookie 已过期"),
        detailText: t("Cookie 已于 {0} 过期（需重新登录或刷新）", absStr),
        tooltip: t("Cookie 过期时间：{0}", absStr),
      };
    }

    const days = Math.floor(diffMs / 86_400_000);
    const hours = Math.floor((diffMs % 86_400_000) / 3_600_000);
    const mins = Math.max(1, Math.floor((diffMs % 3_600_000) / 60_000));

    const shortText =
      days >= 365
        ? t("Cookie 约 {0} 年", (days / 365).toFixed(1).replace(/\.0$/, ""))
        : days >= 1
          ? t("Cookie 剩 {0} 天", days)
          : hours >= 1
            ? t("Cookie 剩 {0} 小时", hours)
            : t("Cookie 剩 {0} 分钟", mins);

    const fullRem =
      days >= 1 && hours > 0
        ? t("{0} 天 {1} 小时", days, hours)
        : days >= 1
          ? t("{0} 天", days)
          : hours >= 1
            ? t("{0} 小时 {1} 分钟", hours, mins)
            : t("{0} 分钟", mins);

    const tone: CookieExpiryTone =
      diffMs <= 24 * 3_600_000
        ? "critical"
        : diffMs <= 7 * 86_400_000
          ? "warn"
          : "normal";

    return {
      tone,
      shortText,
      detailText: t("Cookie 有效期至 {0}（剩余 {1}）", absStr, fullRem),
      tooltip: t("Cookie 有效期至 {0}", absStr),
    };
  }

  if (acc.cookieSessionOnly) {
    return {
      tone: "session",
      shortText: t("仅本次会话有效"),
      detailText: t("会话级 Cookie（关闭应用后可能需重新登录）"),
      tooltip: t("浏览器会话级 Cookie，未设置固定过期时间"),
    };
  }

  return null;
}

function renderQuotaDetailPanel(
  detail: QuotaDetail,
  status: QuotaStatus,
  extraDepleted: boolean
): string {
  const shortVal =
    typeof detail.planUsedPercent === "number"
      ? `${detail.planUsedPercent}%`
      : splitQuotaValue(detail.planValue).main;
  const clamped =
    typeof detail.planUsedPercent === "number"
      ? Math.max(0, Math.min(100, detail.planUsedPercent))
      : null;
  const barHtml =
    clamped !== null
      ? `<div class="quota-bar-track ${status}"><div class="quota-bar-fill ${status} ${clamped > 0 ? "has-fill" : ""}" style="width:${clamped}%"></div></div>`
      : `<div class="quota-compact-spacer"></div>`;

  const rawReset = detail.planSubtext ?? "";
  const shortReset = formatShortResetText(rawReset);
  const shortExtra = formatShortExtraText(detail, extraDepleted);
  const fullExtraTitle = [
    detail.extraLabel,
    detail.extraValue,
    detail.extraSubtext,
  ]
    .filter((p): p is string => Boolean(p))
    .map((part) => translateQuotaText(part))
    .join(" · ");

  const metaHtml =
    shortReset || shortExtra
      ? `
        <div class="quota-compact-meta">
          <span class="quota-sub-text" title="${escapeHtml(translateQuotaText(rawReset))}">${escapeHtml(shortReset)}</span>
          ${shortExtra ? `<span class="quota-extra-pill ${status}" title="${escapeHtml(fullExtraTitle)}">${escapeHtml(shortExtra)}</span>` : ""}
        </div>
      `
      : "";

  return `
    <div class="quota-compact-main">
      <span class="quota-plan-label ${status}">${escapeHtml(translateQuotaText(detail.planLabel))}</span>
      ${barHtml}
      <span class="quota-val ${status}">${escapeHtml(shortVal)}</span>
    </div>
    ${metaHtml}
  `;
}

function saveChatMessageScrollPositions(): void {
  document.querySelectorAll<HTMLElement>(".group-messages[data-chat-scroll-key]").forEach((msgEl) => {
    const key = msgEl.dataset.chatScrollKey;
    if (!key || msgEl.clientHeight <= 0) return;
    const atBottom = msgEl.scrollHeight - msgEl.scrollTop - msgEl.clientHeight <= 64;
    chatScrollStates[key] = {
      scrollTop: msgEl.scrollTop,
      atBottom,
    };
  });
}

function restoreChatMessageScrollPositions(): void {
  document.querySelectorAll<HTMLElement>(".group-messages[data-chat-scroll-key]").forEach((msgEl) => {
    const key = msgEl.dataset.chatScrollKey;
    if (!key) return;
    const saved = chatScrollStates[key];
    const forceBottom = forceChatScrollBottomKeys.has(key);
    if (forceBottom || !saved || saved.atBottom) {
      msgEl.scrollTop = msgEl.scrollHeight;
      if (forceBottom && msgEl.clientHeight > 0) {
        forceChatScrollBottomKeys.delete(key);
      }
      if (msgEl.clientHeight > 0) {
        chatScrollStates[key] = {
          scrollTop: msgEl.scrollTop,
          atBottom: true,
        };
      }
    } else {
      msgEl.scrollTop = saved.scrollTop;
    }
  });
  if (pendingScrollMessageId) {
    const targetId = pendingScrollMessageId;
    const hitEl = document.querySelector<HTMLElement>(`.group-msg[data-msg-id="${CSS.escape(targetId)}"]`);
    if (hitEl) {
      pendingScrollMessageId = null;
      hitEl.scrollIntoView({ behavior: "smooth", block: "center" });
      hitEl.classList.add("is-search-hit");
      window.setTimeout(() => {
        hitEl.classList.remove("is-search-hit");
      }, 2200);
    }
  }
}

function saveScrollPosition(): void {
  if (!snapshot) return;
  const listEl = document.querySelector<HTMLElement>(".account-list");
  if (listEl) {
    if (viewMode === "groups") {
      lastGroupListScroll = listEl.scrollTop;
    } else {
      scrollOffsets[snapshot.selectedProviderId] = listEl.scrollTop;
    }
  }
  const mobileScrollEl = document.querySelector<HTMLElement>(".mobile-im-scroll");
  if (mobileScrollEl) {
    scrollOffsets[`mobile:${mobileTab}`] = mobileScrollEl.scrollTop;
  }
  const desktopScrollEl = document.querySelector<HTMLElement>(".wx-list-scroll");
  if (desktopScrollEl) {
    scrollOffsets[`desktop:${desktopTab}`] = desktopScrollEl.scrollTop;
  }
  const chatFilterBarEl = document.querySelector<HTMLElement>(".wx-chat-filter-bar");
  if (chatFilterBarEl) {
    lastChatFilterBarScrollLeft = chatFilterBarEl.scrollLeft;
  }
  saveChatMessageScrollPositions();
  const modalOverlayEl = document.querySelector<HTMLElement>(".inline-modal");
  if (modalOverlayEl) {
    modalOverlayScrollTop = modalOverlayEl.scrollTop;
  }
  const pickerEl = document.querySelector<HTMLElement>(".group-member-picker");
  if (pickerEl) {
    groupMemberPickerScrollTop = pickerEl.scrollTop;
  }
  const modalCardEl = document.querySelector<HTMLElement>(".modal-card");
  if (modalCardEl) {
    modalCardScrollTop = modalCardEl.scrollTop;
  }
  // Stack v0.5.37 (D2): save the dashboard list's scrollTop before
  // render — a quota refresh used to snap it back to the top.
  const dashTableEl = document.querySelector<HTMLElement>(".dash-table-wrap");
  if (dashTableEl) {
    dashTableScrollTop = dashTableEl.scrollTop;
  }
  // Stack v0.5.36 (R18): save the full-screen group-settings body's
  // scrollTop (the fixed drawer is gone); no settings view on screen
  // means the next open starts at the top.
  const groupDrawerEl = document.querySelector<HTMLElement>(".wx-mob-settings-full-body");
  if (groupDrawerEl) {
    mobileGroupDrawerScrollTop = groupDrawerEl.scrollTop;
  } else {
    mobileGroupDrawerScrollTop = 0;
  }
}

function restoreScrollPosition(): void {
  if (!snapshot) return;
  suppressQuotaScrollHideUntil = Date.now() + 180;
  const listEl = document.querySelector<HTMLElement>(".account-list");
  if (listEl) {
    listEl.scrollTop =
      viewMode === "groups"
        ? lastGroupListScroll
        : (scrollOffsets[snapshot.selectedProviderId] ?? 0);
  }
  const mobileScrollEl = document.querySelector<HTMLElement>(".mobile-im-scroll");
  if (mobileScrollEl) {
    mobileScrollEl.scrollTop = scrollOffsets[`mobile:${mobileTab}`] ?? 0;
  }
  const desktopScrollEl = document.querySelector<HTMLElement>(".wx-list-scroll");
  if (desktopScrollEl) {
    desktopScrollEl.scrollTop = scrollOffsets[`desktop:${desktopTab}`] ?? 0;
  }
  const chatFilterBarEl = document.querySelector<HTMLElement>(".wx-chat-filter-bar");
  if (chatFilterBarEl) {
    chatFilterBarEl.scrollLeft = lastChatFilterBarScrollLeft;
  }
  restoreChatMessageScrollPositions();
  if (modal.kind !== "none") {
    const modalOverlayEl = document.querySelector<HTMLElement>(".inline-modal");
    if (modalOverlayEl) {
      modalOverlayEl.scrollTop = modalOverlayScrollTop;
    }
    const pickerEl = document.querySelector<HTMLElement>(".group-member-picker");
    if (pickerEl) {
      pickerEl.scrollTop = groupMemberPickerScrollTop;
    }
    const modalCardEl = document.querySelector<HTMLElement>(".modal-card");
    if (modalCardEl) {
      modalCardEl.scrollTop = modalCardScrollTop;
    }
  }
  // Stack v0.5.37 (D2): restore the dashboard list's scroll position.
  const dashTableEl = document.querySelector<HTMLElement>(".dash-table-wrap");
  if (dashTableEl) {
    dashTableEl.scrollTop = dashTableScrollTop;
  }
  // Stack v0.5.36 (R18): restore the full-screen group-settings body's scrollTop.
  const groupDrawerEl = document.querySelector<HTMLElement>(".wx-mob-settings-full-body");
  if (groupDrawerEl) {
    groupDrawerEl.scrollTop = mobileGroupDrawerScrollTop;
  }
}

function rerenderPreservingScroll(): void {
  saveScrollPosition();
  render();
  restoreScrollPosition();
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let idx = 0;
  let val = bytes;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return idx === 0 ? `${Math.round(val)} B` : `${val.toFixed(1)} ${units[idx]}`;
}

function formatProgressSummary(evt: UpdateProgressEvent): string {
  if (evt.stage === "verifying") return t("校验中");
  if (evt.stage === "installing") return t("正在替换");
  if (evt.stage === "ready") return t("完成");
  if (evt.stage === "needs_permission") return t("待授权");
  const pct = typeof evt.percent === "number" ? `${evt.percent}%` : "";
  const transferred = evt.total
    ? `${formatBytes(evt.downloaded)} / ${formatBytes(evt.total)}`
    : evt.downloaded > 0
      ? formatBytes(evt.downloaded)
      : "";
  if (pct && transferred) return `${pct} · ${transferred}`;
  return pct || transferred;
}

async function runCheckForUpdates(silent: boolean): Promise<void> {
  if (updateState.checking || updateState.installing) return;
  updateState.checking = true;
  if (!silent) {
    updateState.error = null;
    updateState.outcomeStatus = null;
    updateState.outcomeMessage = null;
    if (modal.kind === "update") {
      rerenderPreservingScroll();
    }
  }
  try {
    const res = await invoke<UpdateCheckResult>("check_stack_update");
    updateState.result = res;
    updateState.error = null;
    updateState.lastCheckedAt = Date.now();
    updateState.lastFailedAt = 0;
  } catch (err) {
    updateState.lastFailedAt = Date.now();
    if (!silent) {
      updateState.error = String(err);
    }
  } finally {
    updateState.checking = false;
    if (!silent || updateState.result?.hasUpdate || modal.kind === "update") {
      rerenderPreservingScroll();
    }
  }
}

async function maybeAutoCheckForUpdates(): Promise<void> {
  if (!isAutoUpdateCheckEnabled()) return;
  if (updateState.checking || updateState.installing) return;
  const now = Date.now();
  if (updateState.lastCheckedAt === 0) {
    if (updateState.lastFailedAt === 0 || now - updateState.lastFailedAt >= 2 * 60 * 1000) {
      await runCheckForUpdates(true);
    }
    return;
  }
  const interval = updateState.result?.hasUpdate ? 2 * 60 * 60 * 1000 : 30 * 60 * 1000;
  if (now - updateState.lastCheckedAt >= interval) {
    await runCheckForUpdates(true);
  }
}

async function runDownloadAndInstall(): Promise<void> {
  const res = updateState.result;
  if (!res?.downloadUrl || updateState.checking || updateState.installing) return;
  updateState.installing = true;
  updateState.error = null;
  updateState.outcomeStatus = null;
  updateState.outcomeMessage = null;
  lastRenderedUpdateStage = "downloading";
  updateState.progress = {
    stage: "downloading",
    downloaded: 0,
    total: res.size,
    percent: 0,
    message: t("正在准备下载..."),
  };
  rerenderPreservingScroll();
  try {
    const outcome = await invoke<InstallUpdateOutcome>("download_and_install_update", {
      request: {
        version: res.latestVersion,
        downloadUrl: res.downloadUrl,
        sha256: res.sha256,
        filename: res.filename,
      },
    });
    updateState.outcomeStatus = outcome.status;
    updateState.outcomeMessage = outcome.message;
  } catch (err) {
    updateState.error = String(err);
  } finally {
    updateState.installing = false;
    rerenderPreservingScroll();
  }
}

async function setModal(next: ModalMode): Promise<void> {
  if (modal.kind === "sync" && next.kind !== "sync" && modal.lanShareInfo) {
    void invoke("stop_lan_sync_share").catch(() => {});
  }
  const prevKind = modal.kind;
  const wasActive = prevKind !== "none";
  const isActive = next.kind !== "none";
  // Stack v0.5.37 (X5): remember whether the group composer had
  // focus when a modal opened, so focus can return to it when the
  // modal closes. The U5 visualViewport keyboard logic is untouched.
  if (!wasActive && isActive) {
    chatInputFocusedBeforeModal = document.activeElement?.id === "group-chat-input";
  }
  if (isActive) {
    hideQuotaHoverPopover();
  }
  if (prevKind === "cue-auth" && next.kind !== "cue-auth") {
    cueStageBusy = false;
    cueDirectSending = false;
  }
  if (next.kind !== prevKind) {
    if (prevKind === "settings" && modal.kind === "settings" && next.kind !== "settings") {
      const savedZoom = clampUiZoomPercent(snapshot?.settings?.uiZoomPercent);
      if (modal.uiZoomPercent !== savedZoom) {
        void applyFrontendUiZoom(savedZoom, false);
      }
    }
    shouldAnimateModal = isActive;
    modalOverlayScrollTop = 0;
    groupMemberPickerScrollTop = 0;
    modalCardScrollTop = 0;
  }
  modal = next;
  if (wasActive !== isActive) {
    try {
      snapshot = await invoke<ManagerSnapshot>("set_modal_active", {
        active: isActive,
      });
    } catch (err) {
      if (snapshot) {
        snapshot = { ...snapshot, notice: String(err) };
      }
    }
  }
  render();
  // Stack v0.5.37 (X5): modal closed — return focus to the group
  // composer if it had focus before the modal opened.
  if (wasActive && !isActive && chatInputFocusedBeforeModal) {
    chatInputFocusedBeforeModal = false;
    document
      .querySelector<HTMLTextAreaElement>("#group-chat-input")
      ?.focus({ preventScroll: true });
  }
  if (next.kind === "add" || next.kind === "rename") {
    const input = document.querySelector<HTMLInputElement>("#modal-alias-input");
    if (input) {
      input.focus();
      input.select();
    }
  } else if (next.kind === "group") {
    const input = document.querySelector<HTMLInputElement>("#modal-group-name-input");
    if (input) {
      input.focus();
      input.select();
    }
  } else if (next.kind === "group-knowledge") {
    document.querySelector<HTMLTextAreaElement>("#modal-group-context-input")?.focus();
  } else if (next.kind === "settings") {
    document.querySelector<HTMLInputElement>("#modal-shortcut-input")?.focus();
  } else if (next.kind === "remove" || next.kind === "delete-group") {
    document.querySelector<HTMLButtonElement>("#modal-confirm-btn")?.focus();
  }
}

let navSwitchGen = 0;

async function callCommand(
  cmd: string,
  args: Record<string, unknown> = {},
  optimisticTarget: AccountKey | null = null
): Promise<boolean> {
  const isNavCmd =
    cmd === "switch_account" || cmd === "select_group_chat" || cmd === "select_provider";
  const isGroupSendCmd = cmd === "send_group_message";
  if (isNavCmd) {
    const myGen = ++navSwitchGen;
    saveScrollPosition();
    if (optimisticTarget) {
      optimisticSwitching = optimisticTarget;
      if (snapshot) {
        snapshot = { ...snapshot, activeAccount: null };
      }
      render();
      restoreScrollPosition();
    }
    try {
      const nextSnap = await invoke<ManagerSnapshot>(cmd, args);
      if (myGen !== navSwitchGen) return true;
      snapshot = nextSnap;
      syncViewModeFromSnapshot(snapshot);
      return true;
    } catch (err) {
      if (myGen === navSwitchGen && snapshot) {
        snapshot = { ...snapshot, notice: String(err) };
      }
      return false;
    } finally {
      if (myGen === navSwitchGen) {
        optimisticSwitching = null;
        render();
        restoreScrollPosition();
      }
    }
  }
  if (isGroupSendCmd) {
    saveScrollPosition();
    try {
      snapshot = await invoke<ManagerSnapshot>(cmd, args);
      syncViewModeFromSnapshot(snapshot);
      return true;
    } catch (err) {
      if (snapshot) {
        snapshot = { ...snapshot, notice: String(err) };
      }
      return false;
    } finally {
      render();
      restoreScrollPosition();
    }
  }
  // Stack v0.5.26 (W4/A1): a tap rejected while another command is in
  // flight must never fail silently — tell the user (in their language)
  // that the previous command is still running.
  if (busy) {
    console.warn("[stack] callCommand rejected (busy):", cmd);
    if (snapshot) {
      snapshot = { ...snapshot, notice: t("上一个命令仍在执行，请稍后再试") };
    }
    render();
    restoreScrollPosition();
    return false;
  }
  busy = true;
  saveScrollPosition();
  if (optimisticTarget) {
    optimisticSwitching = optimisticTarget;
    if (snapshot) {
      snapshot = { ...snapshot, activeAccount: null };
    }
    render();
    restoreScrollPosition();
  }
  // Stack v0.5.26 (W4/A1): loose 120 s timeout (same bound as
  // SYNC_MSG_TIMEOUT_MS, the F7 0.5.25 pattern) so one hung invoke can
  // never wedge `busy` forever. The underlying invoke keeps running and
  // its late result still lands via the continuation below — the timeout
  // only releases the UI lock and lets the user retry.
  const invokeP = invoke<ManagerSnapshot>(cmd, args);
  try {
    const timeoutP = new Promise<null>((resolve) => {
      window.setTimeout(() => resolve(null), SYNC_MSG_TIMEOUT_MS);
    });
    const raced = await Promise.race([invokeP, timeoutP]);
    if (raced === null) {
      console.warn("[stack] callCommand timed out (busy released):", cmd);
      invokeP
        .then((nextSnap) => {
          snapshot = nextSnap;
          syncViewModeFromSnapshot(snapshot);
          render();
          restoreScrollPosition();
        })
        .catch((lateErr) => {
          if (snapshot) {
            snapshot = { ...snapshot, notice: String(lateErr) };
          }
          render();
          restoreScrollPosition();
        });
      if (snapshot) {
        snapshot = { ...snapshot, notice: t("上一个命令执行超时，已自动放行，请重试") };
      }
      return false;
    }
    snapshot = raced;
    syncViewModeFromSnapshot(snapshot);
    return true;
  } catch (err) {
    if (
      (cmd === "add_account" && modal.kind === "add") ||
      (cmd === "rename_account" && modal.kind === "rename") ||
      (cmd === "clear_account_data" && modal.kind === "rename") ||
      (cmd === "import_account_cookies" && modal.kind === "rename") ||
      ((cmd === "create_group_chat" || cmd === "update_group_chat") && modal.kind === "group") ||
      ((cmd === "update_group_knowledge" || cmd === "reset_group_thread_binding") &&
        modal.kind === "group-knowledge") ||
      ((cmd === "upsert_external_agent" || cmd === "delete_external_agent") &&
        modal.kind === "external-agents") ||
      (cmd === "update_app_settings" && modal.kind === "settings")
    ) {
      modal.error = String(err);
    } else if (snapshot) {
      snapshot = { ...snapshot, notice: String(err) };
    }
    return false;
  } finally {
    optimisticSwitching = null;
    busy = false;
    render();
    restoreScrollPosition();
  }
}

function currentProvider(state: ManagerSnapshot): ProviderInfo {
  return (
    state.providers.find((p) => p.id === state.selectedProviderId) ??
    state.providers[0]
  );
}

function renderUpdateModal(): string {
  const res = updateState.result;
  const curVer = res ? res.currentVersion : "...";
  const hasUpdate = Boolean(res?.hasUpdate);
  const title = hasUpdate
    ? t("发现新版本 v{0}", escapeHtml(res!.latestVersion))
    : t("检查更新");

  const versionRow = res
    ? `
      <div class="update-version-row">
        <span class="update-version-pill">${tHtml("当前 v{0}", escapeHtml(curVer))}</span>
        ${
          hasUpdate
            ? `<span>→</span><span class="update-version-pill latest">${tHtml("最新 v{0}", escapeHtml(res.latestVersion))}</span>`
            : ""
        }
        ${res.size ? `<span class="update-size-label">${escapeHtml(formatBytes(res.size))}</span>` : ""}
      </div>
    `
    : `<div class="modal-desc">${tHtml("正在连接 Stack 更新服务检查版本信息...")}</div>`;

  let bodyHtml = "";
  if (updateState.checking && !res) {
    bodyHtml = `
      <div class="update-progress-wrap">
        <div class="update-progress-track"><div class="update-progress-fill indeterminate"></div></div>
      </div>
    `;
  } else if (res) {
    if (hasUpdate) {
      bodyHtml += res.releaseNotes.trim()
        ? `<div class="update-notes">${escapeHtml(res.releaseNotes.trim())}</div>`
        : `<div class="update-notes">${escapeHtml(t("包含稳定性改进与问题修复。"))}</div>`;
      if (!res.downloadUrl && !res.releasePageUrl) {
        bodyHtml += `<div class="modal-desc">${tHtml("当前发布尚未包含安装包，请稍后再试。")}</div>`;
      }
    } else if (res.feedUnreachable) {
      bodyHtml += `<div class="modal-desc">${escapeHtml(t("没有更新信息，请检查网络后重试。"))}</div>`;
    } else {
      bodyHtml += `<div class="modal-desc">${escapeHtml(t("当前已是最新版本。"))}</div>`;
    }
  }

  const prog = updateState.progress;
  const showProgress =
    prog &&
    prog.stage !== "error" &&
    (updateState.installing ||
      updateState.outcomeStatus === "restarting" ||
      prog.stage === "ready");
  if (showProgress) {
    lastRenderedUpdateStage = prog.stage;
    const isIndeterminate = prog.percent === null;
    const widthStyle = isIndeterminate ? "" : `style="width:${Math.max(0, Math.min(100, prog.percent!))}%"`;
    bodyHtml += `
      <div class="update-progress-wrap">
        <div class="update-progress-meta">
          <span id="update-progress-text">${escapeHtml(prog.message)}</span>
          <span id="update-progress-pct" class="update-progress-pct">${escapeHtml(formatProgressSummary(prog))}</span>
        </div>
        <div class="update-progress-track">
          <div id="update-progress-bar" class="update-progress-fill ${isIndeterminate ? "indeterminate" : ""}" ${widthStyle}></div>
        </div>
      </div>
    `;
  }

  if (updateState.outcomeMessage) {
    bodyHtml += `<div class="update-outcome-box">${escapeHtml(updateState.outcomeMessage)}</div>`;
  }
  if (updateState.error) {
    bodyHtml += `<div class="update-error-box">${escapeHtml(updateState.error)}</div>`;
  }

  const canInstall = hasUpdate && Boolean(res?.downloadUrl);
  const disablePrimary =
    updateState.checking ||
    updateState.installing ||
    updateState.outcomeStatus === "restarting";
  const primaryBtn = canInstall
    ? `<button id="update-install-btn" class="btn primary" type="button" ${disablePrimary ? "disabled" : ""}>${
        updateState.installing
          ? t("更新中...")
          : updateState.outcomeStatus === "needs_permission"
            ? t("已授权，继续安装")
            : snapshot?.platform === "ios"
              ? t("前往下载 IPA")
              : t("立即下载并更新")
      }</button>`
    : `<button id="update-recheck-btn" class="btn primary" type="button" ${disablePrimary ? "disabled" : ""}>${
        updateState.checking ? t("检查中...") : t("重新检查")
      }</button>`;

  const isDownloadPage = Boolean(res?.releasePageUrl) && /gofile\.io\/d\//i.test(res!.releasePageUrl);
  const pageBtn = res?.releasePageUrl
    ? `<button id="update-open-page-btn" class="btn" type="button">${tHtml(isDownloadPage ? "打开下载页" : "发布页")}</button>`
    : "";

  return `
    <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
      <div class="modal-card">
        <div class="modal-title">${title}</div>
        ${versionRow}
        ${bodyHtml}
        <div class="modal-footer">
          <button id="modal-cancel-btn" class="btn" type="button" ${updateState.installing ? "disabled" : ""}>${tHtml("关闭")}</button>
          ${hasUpdate ? `<button id="update-remind-later-btn" class="btn" type="button">${tHtml("稍后提醒")}</button>` : ""}
          ${hasUpdate ? `<button id="update-disable-auto-btn" class="btn" type="button">${tHtml("不再自动检查更新")}</button>` : ""}
          <button id="update-community-btn" class="btn" type="button">${tHtml("交流群")}</button>
          ${pageBtn}
          ${primaryBtn}
        </div>
      </div>
    </div>
  `;
}

function supportsAccountProxy(platform: ManagerSnapshot["platform"]): boolean {
  return (
    platform === "macos" ||
    platform === "windows" ||
    platform === "ios" ||
    platform === "android"
  );
}

function formatGroupPickerHint(
  eligibleCount: number,
  ineligibleCount: number,
  selectedCount: number,
  hasPickerContent: boolean
): string {
  if (eligibleCount === 0 && !hasPickerContent) {
    return t("暂无可用成员，请先登录网页账号或添加 API / CLI 成员。");
  }
  if (ineligibleCount > 0) {
    return t("已自动过滤 {0} 个未登录或登录失效网页账号（已选 {1}/30）。", ineligibleCount, selectedCount);
  }
  return t("支持网页账号与 API / CLI 混合协同（已选 {0}/30）。", selectedCount);
}

/** Add-account wizard (Stack v0.5.4). Guided 3-step flow in Indonesian. */
type WizardChoiceKind = "web" | "api" | "custom";
interface WizardChoice {
  id: string;
  kind: WizardChoiceKind;
  name: string;
  desc: string;
}

function wizardChoices(state: ManagerSnapshot): WizardChoice[] {
  const list: WizardChoice[] = state.providers
    .filter((p) => p.enabled)
    .map((p) => ({
      id: p.id,
      kind: "web" as WizardChoiceKind,
      name: p.name,
      desc: t("通过 {0} 官网页面登录。", p.name),
    }));
  // Stack v0.5.7: the DeepSeek web option was removed — automated access
  // to chat.deepseek.com got the user's account suspended for a year.
  // DeepSeek stays available as an API / CLI member with an official key.
  list.push({
    id: "api",
    kind: "api",
    name: t("API / CLI 成员"),
    desc: t("使用 API key / CLI 命令。"),
  });
  list.push({
    id: "custom",
    kind: "custom",
    name: t("其他网站"),
    desc: t("列表中没有的其他 AI 网站。"),
  });
  return list;
}

function wizardChoiceById(state: ManagerSnapshot, id: string | null): WizardChoice | null {
  if (!id) return null;
  return wizardChoices(state).find((c) => c.id === id) ?? null;
}

function renderWizardModal(state: ManagerSnapshot): string {
  if (modal.kind !== "wizard") return "";
  const wiz = modal;
  const choices = wizardChoices(state);
  const choice = wizardChoiceById(state, wiz.choice);
  const steps = [t("选择服务"), t("登录"), t("完成")];
  const stepsHtml = steps
    .map(
      (label, idx) => `
        <div class="wizard-step ${wiz.step === idx + 1 ? "active" : ""} ${wiz.step > idx + 1 ? "done" : ""}">
          <span class="wizard-step-num">${wiz.step > idx + 1 ? "✓" : idx + 1}</span>
          <span class="wizard-step-label">${escapeHtml(label)}</span>
        </div>`
    )
    .join(`<div class="wizard-step-sep"></div>`);

  let bodyHtml = "";
  if (wiz.step === 1) {
    bodyHtml = `
      <div class="modal-desc">${tHtml("选择要添加的服务。登录通过服务官网页面完成，Stack 不会保存你的密码。")}</div>
      <div class="wizard-choices">
        ${choices
          .map(
            (c) => `
          <button class="wizard-choice ${wiz.choice === c.id ? "selected" : ""}" type="button" data-wizard-choice="${escapeHtml(c.id)}">
            <span class="wizard-choice-avatar">${escapeHtml(c.name.slice(0, 1).toUpperCase())}</span>
            <span class="wizard-choice-text">
              <span class="wizard-choice-name">${escapeHtml(c.name)}</span>
              <span class="wizard-choice-desc">${escapeHtml(c.desc)}</span>
            </span>
            <span class="wizard-choice-check">${wiz.choice === c.id ? "✓" : ""}</span>
          </button>`
          )
          .join("")}
      </div>`;
  } else if (wiz.step === 2 && choice) {
    const step2Intro =
      choice.kind === "web"
        ? t("将创建 {0} 账号，之后请在 {0} 官网页面登录。别名可以留空。", choice.name)
          : choice.kind === "api"
            ? t("请在以下表单中填写 API key 或 CLI 命令。")
            : t("请填写要添加的 AI 网站地址。");
    const actionLabel =
      choice.kind === "web"
        ? t("创建账号并继续")
          : choice.kind === "api"
            ? t("打开 API / CLI 表单")
            : t("打开网站表单");
    bodyHtml = `
      <div class="modal-desc">${escapeHtml(step2Intro)}</div>
      ${choice.kind === "web" ? `
        <label class="field-label" for="wizard-alias">${tHtml("别名（可选）")}</label>
        <input id="wizard-alias" class="text-input" type="text" value="${escapeHtml(wiz.aliasDraft)}" placeholder="${escapeHtml(t("例如：工作用 Muse"))}" />
      ` : ""}
      ${wiz.error ? `<div class="field-error">${escapeHtml(wiz.error)}</div>` : ""}
      <div class="modal-actions">
        <button id="wizard-back-btn" class="btn" type="button">${tHtml("返回")}</button>
        <button id="wizard-next-btn" class="btn primary" type="button" ${wiz.busy ? "disabled" : ""}>${escapeHtml(wiz.busy ? t("处理中…") : actionLabel)}</button>
      </div>`;
  } else if (wiz.step === 3) {
    bodyHtml = `
      <div class="wizard-done">
        <div class="wizard-done-icon">✓</div>
        <div class="modal-desc">${escapeHtml(t("账号已创建。现在请在服务官网页面登录。"))}</div>
      </div>
      <div class="modal-actions">
        <button id="wizard-open-login-btn" class="btn primary" type="button">${tHtml("打开登录")}</button>
        <button id="wizard-done-btn" class="btn" type="button">${tHtml("完成")}</button>
      </div>`;
  }

  const footerHtml =
    wiz.step === 1
      ? `
      <div class="modal-actions">
        <button id="wizard-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
        <button id="wizard-next-btn" class="btn primary" type="button" ${wiz.choice ? "" : "disabled"}>${tHtml("下一步")}</button>
      </div>`
      : "";
  return `
    <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
      <div class="modal-card wizard-modal-card">
        <div class="modal-title">${escapeHtml(t("添加账号"))}</div>
        <div class="wizard-steps">${stepsHtml}</div>
        ${bodyHtml}
        ${footerHtml}
      </div>
    </div>`;
}

/** Share-to-Stack (Stack v0.5.4): read a pending ACTION_SEND text once. */
async function checkPendingSharedText(): Promise<void> {
  if (modal.kind !== "none") return;
  try {
    const text = await invoke<string | null>("get_pending_shared_text");
    if (text && text.trim()) {
      await setModal({ kind: "share-pick", text: text.trim(), busy: false });
    }
  } catch {
    // No share plugin on this platform; ignore silently.
  }
}

function renderSharePickModal(state: ManagerSnapshot): string {
  if (modal.kind !== "share-pick") return "";
  const preview = modal.text.length > 500 ? `${modal.text.slice(0, 500)}…` : modal.text;
  const groups = state.groupChats;
  const accounts = state.accounts.filter((a) => a.authState !== "logged_out");
  const groupRows = groups
    .map(
      (g) => `
        <button class="wizard-choice" type="button" data-share-group-id="${escapeHtml(g.id)}">
          <span class="wizard-choice-avatar">▣</span>
          <span class="wizard-choice-text">
            <span class="wizard-choice-name">${escapeHtml(g.name)}</span>
            <span class="wizard-choice-desc">${escapeHtml(t("群聊 · {0} 位成员", g.members.length))}</span>
          </span>
        </button>`
    )
    .join("");
  const accountRows = accounts
    .map(
      (a) => `
        <button class="wizard-choice" type="button" data-share-account-provider="${escapeHtml(a.providerId)}" data-share-account-uuid="${escapeHtml(a.uuid)}">
          <span class="wizard-choice-avatar">${escapeHtml((displayAccountAlias(a.alias) || a.providerId).slice(0, 1).toUpperCase())}</span>
          <span class="wizard-choice-text">
            <span class="wizard-choice-name">${escapeHtml(displayAccountAlias(a.alias) || a.providerId)}</span>
            <span class="wizard-choice-desc">${escapeHtml(t("账号 {0} · 复制文本后粘贴到聊天", a.providerId))}</span>
          </span>
        </button>`
    )
    .join("");
  return `
    <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
      <div class="modal-card wizard-modal-card">
        <div class="modal-title">${escapeHtml(t("分享到 Stack"))}</div>
        <div class="modal-desc">${escapeHtml(t("来自其他应用的文本。请选择目标——文本将填入群聊输入框，或复制后粘贴到账号聊天中。"))}</div>
        <div class="share-pick-preview">${escapeHtml(preview)}</div>
        ${modal.error ? `<div class="field-error">${escapeHtml(modal.error)}</div>` : ""}
        <div class="wizard-choices">
          ${groupRows || ""}
          ${accountRows || ""}
          ${!groupRows && !accountRows ? `<div class="modal-desc">${escapeHtml(t("还没有群聊或账号。请先在 Messages 中创建群聊。"))}</div>` : ""}
        </div>
        <div class="modal-actions">
          <button id="share-pick-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
        </div>
      </div>
    </div>`;
}

/** Stack v0.5.38: WA-iPhone-style long-press floating menu for one
 * group message. The bottom sheet is gone (it covered the bottom-most
 * message, proven 2026-12-10 11:42–11:43) — the menu floats next to
 * the held row instead (positionHeldMenu: above it when the row sits
 * low, below it when it sits high; never covering it). Same actions
 * as before, reusing the existing data-attribute handlers via the
 * sheet-action binding in bindEvents. Stack v0.5.41 (L1b): the menu
 * carries the precomputed final inline top/left (heldMenuFinalPlacement,
 * set by openSheet before the opening render) — positionHeldMenu is
 * only the post-render fallback now, so the menu never flashes at the
 * CSS default top:8px; left:8px. Stack v0.5.42 (S1): the menu is a
 * SIBLING of the overlay, not its child — its own fixed element with
 * a z-index above the overlay — so it no longer sits inside an
 * element with backdrop-filter (the D3 hit-testing suspect), while
 * the blur stays on the overlay untouched. */
function renderGroupActionSheet(): string {
  const sheet = groupActionSheet;
  if (!sheet) return "";
  const item = (action: string, icon: string, label: string) => `
      <button class="group-action-sheet-btn" data-sheet-action="${action}" data-sheet-msg-id="${escapeHtml(sheet.msgId)}" type="button" role="menuitem">
        <span class="group-action-sheet-icon" aria-hidden="true">${icon}</span>
        <span>${escapeHtml(label)}</span>
      </button>`;
  // Stack v0.5.36 (R21): WA-iPhone spotlight — the held ROW (avatar +
  // name + bubble), rendered sharp above the blurred backdrop at its
  // original screen position. The overlay's backdrop-filter blurs only
  // what is BEHIND the overlay; this clone is a child of the overlay,
  // so it stays sharp. It is pointer-events:none, so a tap on it
  // passes through to the overlay (tap-outside closes the sheet, same
  // as before). The animate-in class runs only on the opening render
  // (heldMenuAnimateIn), never on later re-renders.
  const animateClass = heldMenuAnimateIn ? " animate-in" : "";
  const spotlight =
    heldSpotlightRect && heldSpotlightHtml
      ? `<div class="group-action-sheet-spotlight${animateClass}" style="left:${heldSpotlightRect.left}px;top:${heldSpotlightRect.top}px;width:${heldSpotlightRect.width}px;height:${heldSpotlightRect.height}px;" aria-hidden="true">${heldSpotlightHtml}</div>`
      : "";
  return `
    <div class="group-action-sheet-overlay${animateClass}" id="group-action-sheet-overlay" role="dialog" aria-modal="true" aria-label="${tHtml("消息操作")}">
      ${spotlight}
    </div>
    <div class="group-action-menu${animateClass}" role="menu"${heldMenuFinalPlacement ? ` style="top:${heldMenuFinalPlacement.top}px;left:${heldMenuFinalPlacement.left}px;"` : ""}>
      <div class="group-action-sheet-title">${escapeHtml(sheet.senderName)}</div>
      ${sheet.canReply ? item("reply", ICON_REPLY, t("回复")) : ""}
      ${sheet.hasText ? item("copy", ICON_COPY, t("复制")) : ""}
      ${sheet.hasText ? item("select-text", ICON_SELECT_TEXT, t("选择文本")) : ""}
      ${sheet.canSync ? item("sync", ICON_REFRESH, t("同步回复")) : ""}
      ${sheet.hasText ? item("pin", ICON_PIN, t("沉淀到共享上下文")) : ""}
      ${sheet.imageRef ? item("download-image", ICON_UPDATE, t("下载图片")) : ""}
      ${sheet.imageRef ? item("share-image", ICON_EXPORT, t("分享图片")) : ""}
      <button class="group-action-sheet-btn cancel" id="group-action-sheet-cancel-btn" type="button">${tHtml("取消")}</button>
    </div>`;
}

/** Stack v0.5.41 (S1): the selectable text element of one message — the
 * same .group-msg-text node the streaming fast path updates. Null when
 * the bubble has no text or is gone from the DOM. */
function textSelectTargetEl(msgId: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    `.group-msg[data-msg-id="${CSS.escape(msgId)}"] .group-msg-text`
  );
}

/** Stack v0.5.41 (S1): leave text-select mode and drop any selection. */
function exitTextSelectMode(): void {
  const sel = window.getSelection();
  if (sel) sel.removeAllRanges();
  textSelectMode = null;
  pendingTextSelectMsgId = null;
}

/** Stack v0.5.41 (S1): activate / maintain text-select mode after a
 * render. Pending activation (the sheet closed first, so the fresh
 * bubble only exists now) selects the WHOLE bubble text via the
 * Selection API — the native handles appear and the user drags to
 * narrow. Stack v0.5.42 (S1): that full selection happens ONLY on
 * activation (pendingTextSelectMsgId set); a maintenance render must
 * NOT touch the selection — the old code re-selected the whole bubble
 * whenever the user had no live selection, so any re-render (a
 * streaming tick ~450 ms) reset a drag-narrowed selection. The mode
 * ends when the group changes or the bubble leaves the DOM. Returns
 * true when it just exited an active mode (caller re-renders to drop
 * the bar). */
function syncTextSelectMode(state: ManagerSnapshot): boolean {
  if (pendingTextSelectMsgId) {
    const msgId = pendingTextSelectMsgId;
    pendingTextSelectMsgId = null;
    const el = textSelectTargetEl(msgId);
    if (el && state.activeGroupId) {
      textSelectMode = { msgId, groupId: state.activeGroupId };
      const sel = window.getSelection();
      if (sel) {
        sel.removeAllRanges();
        const range = document.createRange();
        range.selectNodeContents(el);
        sel.addRange(range);
      }
      // Stack v0.5.42 (S1): diagnostic — the line that proves the
      // select-text activation actually applied a selection.
      logDiag(`[muse-sheet-action] text-select applied msgId=${msgId} t=${Date.now()}`);
    }
  }
  if (!textSelectMode) return false;
  if (textSelectMode.groupId !== state.activeGroupId) {
    exitTextSelectMode();
    return true;
  }
  const el = textSelectTargetEl(textSelectMode.msgId);
  if (!el) {
    // Stack v0.5.42 (S1): diagnostic — the bubble is gone, so the
    // mode exits instead of selecting nothing.
    logDiag(`[muse-sheet-action] text-select target null msgId=${textSelectMode.msgId}`);
    exitTextSelectMode();
    return true;
  }
  return false;
}

/** Stack v0.5.42 (S1): ONE document-level click listener for sheet
 * actions — replaces the per-button binding that used to live in
 * bindEvents. render() rebuilds #app wholesale, so a listener on the
 * buttons themselves can go stale mid-tap (a re-render replaces the
 * node the finger is on); a listener on document catches buttons
 * created by any later render. Behaviour when the binding is healthy
 * is identical to the old per-button handler: close first, then
 * dispatch. Bound exactly once; reads the live `snapshot`, never a
 * stale bindEvents closure (bindEvents runs on every render).
 * HONEST LIMIT: delegation cannot resurrect a click the browser
 * never generated (D1 touchcancel / D2 suppression) — it only closes
 * the "binding lost on re-render" hole. The probes below are what
 * tell those cases apart. */
function bindSheetActionClickOnce(): void {
  if (sheetActionClickBound) return;
  sheetActionClickBound = true;
  document.addEventListener("click", async (e) => {
    const btn = (e.target as HTMLElement | null)?.closest?.("[data-sheet-action]") as HTMLElement | null;
    if (!btn || !groupActionSheet) return;
    const action = btn.dataset.sheetAction;
    const sheetMsgId = btn.dataset.sheetMsgId;
    // Stack v0.5.42 (S1): diagnostic — the first line that proves
    // whether a tap on a menu button ever reached the handler. Do NOT
    // remove before the S1 root cause is proven.
    logDiag(`[muse-sheet-action] click action=${action ?? "?"} msgId=${sheetMsgId ?? "?"} t=${Date.now()}`);
    // Stack v0.5.27 (V4): capture the image ref before the sheet is
    // closed — the download/share actions need it.
    const sheetImageRef = groupActionSheet?.imageRef ?? null;
    closeGroupActionSheet();
    const state = snapshot;
    if (!state) {
      render();
      return;
    }
    if (action === "download-image" && sheetImageRef) {
      await saveOrShareImage(sheetImageRef, "save");
      return;
    }
    if (action === "share-image" && sheetImageRef) {
      await saveOrShareImage(sheetImageRef, "share");
      return;
    }
    if (action === "select-text" && sheetMsgId && state.activeGroupId) {
      // Stack v0.5.41 (S1): enter select mode on the LIVE bubble
      // after the sheet closes — the clone is pointer-events:none
      // and dies with the sheet, so selection targets the real row.
      // syncTextSelectMode (bindEvents) applies the selection once
      // the rebuild has recreated the bubble.
      textSelectMode = { msgId: sheetMsgId, groupId: state.activeGroupId };
      pendingTextSelectMsgId = sheetMsgId;
      // Stack v0.5.42 (S1): diagnostic — the mode was armed; the
      // matching "text-select applied" line comes from
      // syncTextSelectMode after the rebuild.
      logDiag(`[muse-sheet-action] select-text mode set msgId=${sheetMsgId} t=${Date.now()}`);
      render();
      return;
    }
    if (!sheetMsgId || !state.activeGroupId) {
      render();
      return;
    }
    const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
    const msg = activeGroup?.messages.find((m) => m.id === sheetMsgId);
    if (action === "reply" && msg) {
      startGroupReply(state, msg);
      return;
    }
    if (action === "copy" && msg?.content) {
      await copyTextWithFlash(msg.content, null);
      render();
      return;
    }
    if (action === "sync") {
      if (sheetActionSyncById) await sheetActionSyncById(sheetMsgId);
      return;
    }
    if (action === "pin" && msg?.content.trim()) {
      const prefix =
        msg.role === "user" ? t("[用户]") : `[${resolveGroupMessageSenderName(state, msg)}]`;
      await callCommand("append_group_shared_context", {
        groupId: state.activeGroupId,
        snippet: `${prefix}: ${msg.content.trim()}`,
      });
      return;
    }
    render();
  });
}

/** Stack v0.5.42 (S1): diagnostic probes — touchstart / touchend /
 * click on menu buttons, attached once at document level. They only
 * log while a sheet is open, so a tap that never becomes a click
 * still leaves a trace: touchstart + touchend with no click and a
 * render() line in between means D1 (render swapped the node
 * mid-tap); touchstart + touchend with no click and NO render in
 * between means D2/D3 (the WebView suppressed the click or the
 * hit-test missed). Paired with the per-render log in render() and
 * the handler log in bindSheetActionClickOnce. Do NOT remove before
 * the S1 root cause is proven. */
function bindSheetActionProbesOnce(): void {
  if (sheetActionProbesBound) return;
  sheetActionProbesBound = true;
  const probe = (kind: string) => (e: Event) => {
    if (!groupActionSheet) return;
    const btn = (e.target as HTMLElement | null)?.closest?.("[data-sheet-action]") as HTMLElement | null;
    if (!btn) return;
    logDiag(`[muse-sheet-action] probe ${kind} action=${btn.dataset.sheetAction ?? "?"} msgId=${btn.dataset.sheetMsgId ?? "?"} t=${Date.now()}`);
  };
  document.addEventListener("touchstart", probe("touchstart"), { passive: true });
  document.addEventListener("touchend", probe("touchend"), { passive: true });
  document.addEventListener("click", probe("click"));
}

/** Stack v0.5.41 (S1): tap-outside / Escape exits text-select mode.
 * Attached exactly once — bindEvents runs on every render. A tap
 * inside the bar or inside the selected bubble is not "outside".
 * (Android hardware Back leaves the group chat — see session_manager —
 * which ends the mode via the group check in syncTextSelectMode.) */
function bindTextSelectOutsideOnce(): void {
  if (textSelectOutsideBound) return;
  textSelectOutsideBound = true;
  document.addEventListener("click", (e) => {
    if (!textSelectMode) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest?.("#text-select-bar")) return;
    if (target?.closest?.(`.group-msg[data-msg-id="${CSS.escape(textSelectMode.msgId)}"]`)) return;
    exitTextSelectMode();
    render();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && textSelectMode) {
      exitTextSelectMode();
      render();
    }
  });
}

/** Stack v0.5.41 (S1): small floating bar while text-select mode is
 * active (reuses .mini-btn) — Copy copies the current selection (the
 * whole bubble when nothing was narrowed), Done exits. Hidden when
 * the mode belongs to another group (group switches re-render). */
function renderTextSelectBar(): string {
  if (!textSelectMode) return "";
  if (snapshot && textSelectMode.groupId !== snapshot.activeGroupId) return "";
  return `
    <div id="text-select-bar" class="text-select-bar" role="toolbar" aria-label="${tHtml("选择文本")}">
      <button class="mini-btn primary-text" id="text-select-copy-btn" type="button">${tHtml("复制")}</button>
      <button class="mini-btn" id="text-select-done-btn" type="button">${tHtml("完成")}</button>
    </div>`;
}

/** Stack v0.5.26 (W4/D4): in-app image lightbox — tap an image to open
 * fullscreen, tap again to toggle zoom, swipe (or use ‹ ›) to move
 * between the images on screen. */
function renderMediaLightbox(): string {
  const lb = mediaLightbox;
  if (!lb || lb.items.length === 0) return "";
  const cur = lb.items[lb.index];
  // Stack v0.5.27 (V4): Unduh/Bagikan live in a footer row below the
  // nav buttons — never over the image. Usable when the image has a
  // cache file, or when it can be materialized from its group message;
  // otherwise the buttons render nonaktif and a tap explains why.
  const usable =
    cur.cacheFile !== null ||
    (cur.groupId !== null && cur.msgId !== null && cur.mediaIndex !== null);
  return `
    <div class="media-lightbox-overlay" id="media-lightbox-overlay" role="dialog" aria-modal="true">
      <div class="media-lightbox-top">
        <span class="media-lightbox-count">${lb.index + 1} / ${lb.items.length}</span>
        <button class="media-lightbox-close" id="media-lightbox-close-btn" type="button" aria-label="${tHtml("关闭")}">×</button>
      </div>
      <div class="media-lightbox-stage ${lb.zoomed ? "is-zoomed" : ""}" id="media-lightbox-stage">
        <img class="media-lightbox-img" src="${escapeHtml(cur.url)}" alt="${escapeHtml(cur.name)}" />
      </div>
      <div class="media-lightbox-caption">${escapeHtml(cur.name)}</div>
      <div class="media-lightbox-nav">
        <button class="media-lightbox-nav-btn" id="media-lightbox-prev-btn" type="button" ${lb.items.length <= 1 ? "disabled" : ""} aria-label="${tHtml("上一张图片")}">‹</button>
        <button class="media-lightbox-nav-btn" id="media-lightbox-next-btn" type="button" ${lb.items.length <= 1 ? "disabled" : ""} aria-label="${tHtml("下一张图片")}">›</button>
      </div>
      <div class="media-lightbox-actions">
        <button class="media-lightbox-action-btn ${usable ? "" : "is-disabled"}" id="media-lightbox-download-btn" type="button" ${usable ? "" : `aria-disabled="true"`}>${tHtml("下载图片")}</button>
        <button class="media-lightbox-action-btn ${usable ? "" : "is-disabled"}" id="media-lightbox-share-btn" type="button" ${usable ? "" : `aria-disabled="true"`}>${tHtml("分享图片")}</button>
      </div>
    </div>`;
}

/** Stack v0.5.30 (D4): video fullscreen overlay — a second <video>
 * with the same source, filling the screen. Rendered next to the
 * image lightbox in every render() branch. */
function renderVideoFullscreenOverlay(): string {
  const vf = videoFullscreen;
  if (!vf) return "";
  return `
    <div class="media-video-fullscreen-overlay" id="media-video-fullscreen-overlay" role="dialog" aria-modal="true">
      <div class="media-video-fullscreen-top">
        <span class="media-video-fullscreen-name">${escapeHtml(vf.name)}</span>
        <button class="media-lightbox-close" id="media-video-fullscreen-close-btn" type="button" aria-label="${tHtml("关闭")}">×</button>
      </div>
      <div class="media-video-fullscreen-stage">
        <video class="media-video-fullscreen-video" src="${escapeHtml(vf.url)}" controls playsinline${vf.paused ? "" : " autoplay"}></video>
      </div>
    </div>`;
}

function renderModal(state: ManagerSnapshot, provider: ProviderInfo): string {
  const platform = state.platform;
  if (modal.kind === "none") return "";
  if (modal.kind === "update") {
    return renderUpdateModal();
  }
  if (modal.kind === "wizard") {
    return renderWizardModal(state);
  }
  if (modal.kind === "share-pick") {
    return renderSharePickModal(state);
  }
  if (modal.kind === "community") {
    const info = modal.data;
    const qqQrSrc = info?.qrDataUrl || "/community-qr.jpg";
    const wechatQrSrc = info?.wechatQrDataUrl || "/community-wechat-qr.jpg";
    const groupNumber = info?.wechatId || "1134249277";
    const telegramUrl = info?.telegramUrl || "https://t.me/+MvesIGdQFGxiODk9";
    const qrBody = modal.loading
      ? `<div class="community-qr-placeholder"><div class="community-spinner"></div><span>${tHtml("正在获取最新交流群二维码…")}</span></div>`
      : `
        <div class="community-qr-grid">
          <div class="community-qr-item">
            <div class="community-qr-label">${tHtml("QQ 交流群")}</div>
            <div class="community-qr-frame"><img src="${escapeHtml(qqQrSrc)}" alt="${tHtml("QQ交流群二维码")}" class="community-qr-img" /></div>
          </div>
          <div class="community-qr-item">
            <div class="community-qr-label">${tHtml("微信交流群")}</div>
            <div class="community-qr-frame"><img src="${escapeHtml(wechatQrSrc)}" alt="${tHtml("微信交流群二维码")}" class="community-qr-img" /></div>
          </div>
        </div>
      `;

    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card community-modal-card">
          <div class="modal-title">${escapeHtml(t(info?.title || "加入「叠号」AI交流群"))}</div>
          <div class="modal-desc">${escapeHtml(t(info?.subtitle || "问题反馈 · 许愿新 AI 平台适配 · 交流多账号玩法"))}</div>
          <div class="community-qr-stage">${qrBody}</div>
          <div class="community-tip-box">${escapeHtml(t(info?.groupTip || "可扫码加入 QQ 群（群号 1134249277）或微信群，也可直接加入 Telegram 群组。"))}</div>
          <div class="community-wechat-row">
            <span>${tHtml("QQ 群号：")}<code>${escapeHtml(groupNumber)}</code></span>
            <button id="community-copy-wechat-btn" class="btn mini-test-btn" data-copy-wechat="${escapeHtml(groupNumber)}" type="button">${tHtml("复制群号")}</button>
          </div>
          <div class="community-wechat-row">
            <span>${tHtml("Telegram 群组：")}</span>
            <button id="community-open-telegram-btn" class="btn mini-test-btn" data-telegram-url="${escapeHtml(telegramUrl)}" type="button">${tHtml("打开 Telegram 群")}</button>
            <button id="community-copy-telegram-btn" class="btn mini-test-btn" data-copy-telegram="${escapeHtml(telegramUrl)}" type="button">${tHtml("复制链接")}</button>
          </div>
          ${info?.updatedAt ? `<div class="modal-hint">${tHtml("更新时间：{0}", escapeHtml(info.updatedAt))}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button">${tHtml("关闭")}</button>
            <button id="community-open-github-btn" class="btn" data-github-url="${escapeHtml(info?.githubUrl || "https://github.com/ldjx7/multi-agent-account-manager/discussions")}" type="button">${tHtml("GitHub 讨论区")}</button>
            <button id="community-refresh-btn" class="btn primary" type="button" ${modal.loading ? "disabled" : ""}>${modal.loading ? t("刷新中...") : t("刷新二维码")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "sync") {
    const busyAny = Boolean(
      modal.lanShareBusy ||
        modal.lanPullBusy ||
        modal.lanScanBusy ||
        modal.webdavTestBusy ||
        modal.webdavPushBusy ||
        modal.webdavPullBusy ||
        modal.webdavAutoSaving ||
        modal.fileExportBusy ||
        modal.fileImportBusy
    );
    const shareInfo = modal.lanShareInfo;
    const isRelayActive = shareInfo?.mode === "relay";
    const exportRes = modal.fileExportResult;
    const summary = modal.importSummary;
    const selectedKeySet = new Set(modal.selectedAccountKeys.map((k) => k.toLowerCase()));
    const totalSyncAccounts = state.accounts.length;
    const selectedSyncAccounts = state.accounts.filter((a) =>
      selectedKeySet.has(`${a.providerId}:${a.uuid}`.toLowerCase())
    ).length;
    const syncAccountPickerHtml =
      totalSyncAccounts > 0
        ? `
          <div class="sync-account-picker">
            <div class="sync-account-picker-head">
              <span id="sync-account-picker-count">${tHtml("同步 / 导出账号：{0}", selectedSyncAccounts === totalSyncAccounts ? t("全部 {0} 个", totalSyncAccounts) : t("已选 {0} / {1} 个", selectedSyncAccounts, totalSyncAccounts))}</span>
              <button id="sync-account-picker-toggle" class="mini-btn" type="button" ${busyAny ? "disabled" : ""}>${modal.accountPickerExpanded ? t("收起") : t("选择账号")}</button>
            </div>
            ${
              modal.accountPickerExpanded
                ? `
              <div class="sync-account-picker-actions">
                <button id="sync-account-select-all" class="mini-btn" type="button" ${busyAny ? "disabled" : ""}>${tHtml("全选")}</button>
                <button id="sync-account-select-none" class="mini-btn" type="button" ${busyAny ? "disabled" : ""}>${tHtml("清空")}</button>
              </div>
              <div class="sync-account-picker-list">
                ${state.accounts
                  .map((acc) => {
                    const key = `${acc.providerId}:${acc.uuid}`;
                    const checked = selectedKeySet.has(key.toLowerCase());
                    const providerLabel = acc.providerId === "muse" ? "Muse" : acc.providerId === "hark" ? "Hark" : acc.providerId === "cue" ? "Cue" : acc.providerId === "xiaodou" ? "Xiaodou" : acc.providerId === "dot" ? "Dot" : acc.providerId;
                    const authLabel = acc.authState === "authenticated" ? t("已登录") : t("未登录");
                    return `
                      <label class="sync-account-pick-item">
                        <input class="sync-account-pick-cb" type="checkbox" data-account-key="${escapeHtml(key)}" ${checked ? "checked" : ""} ${busyAny ? "disabled" : ""} />
                        <span class="sync-account-pick-tag">${escapeHtml(providerLabel)}</span>
                        <span class="sync-account-pick-name">${escapeHtml(displayAccountAlias(acc.alias))}</span>
                        <span class="sync-account-pick-auth ${acc.authState === "authenticated" ? "ok" : ""}">${authLabel}</span>
                      </label>
                    `;
                  })
                  .join("")}
              </div>
            `
                : ""
            }
          </div>
        `
        : "";
    const tabBody =
      modal.tab === "lan"
        ? `
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("作为发送端（生成临时加密共享）")}</div>
            <label class="sync-relay-toggle">
              <input id="sync-relay-toggle" type="checkbox" ${modal.relayEnabled ? "checked" : ""} ${busyAny ? "disabled" : ""} />
              <span>${tHtml("启用官网 / Cloudflare 加密中转通道（默认关闭，跨网或开代理时可选）")}</span>
            </label>
            ${
              modal.relayEnabled
                ? `
              <div class="sync-privacy-note">${tHtml("不收集任何用户数据：每次同步均在本地随机生成一次性 256-bit 密钥进行 AES-256-GCM 端到端加密，密钥仅包含在二维码/同步串中，绝不上传服务端；服务端仅临时暂存纯密文，无法解密，3 分钟或拉取完成后立即销毁。")}</div>
              <div class="sync-inline-row">
                <input id="sync-relay-url" class="modal-input" maxlength="260" placeholder="${tHtml("官网或自建 Cloudflare Worker 地址（https://...）")}" value="${escapeHtml(modal.relayUrlDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
                <button id="sync-lan-start-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.lanShareBusy ? t("上传密文中...") : isRelayActive ? t("重新生成") : t("生成随机加密中转码")}</button>
              </div>
            `
                : `
              <div class="modal-hint">${tHtml("默认仅通过本地局域网点对点直连（3 分钟或最多 3 次拉取后自动关闭）。")}</div>
              <div class="sync-inline-row">
                <input id="sync-lan-share-pass" class="modal-input" maxlength="64" placeholder="${tHtml("同步口令（留空自动生成 6 位数字 PIN）")}" value="${escapeHtml(modal.lanSharePassDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
                <button id="sync-lan-start-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.lanShareBusy ? t("开启中...") : shareInfo && !isRelayActive ? t("重新开启") : t("开启共享")}</button>
              </div>
            `
            }
            ${
              shareInfo
                ? `
              <div class="sync-qr-wrap">
                <div class="sync-qr-box">${shareInfo.qrSvg}</div>
                <div class="sync-meta-grid">
                  <span class="sync-meta-label">${isRelayActive ? t("中转通道") : t("局域网地址")}</span>
                  <span class="sync-meta-val">${escapeHtml(shareInfo.address)}</span>
                  <span class="sync-meta-label">${isRelayActive ? t("端到端加密") : t("同步口令")}</span>
                  <span class="sync-meta-val">${escapeHtml(shareInfo.passphrase)}</span>
                  <span class="sync-meta-label">${tHtml("打包内容")}</span>
                  <span>${tHtml("{0} 个账号（含 {1} 个登录态）", shareInfo.accountCount, shareInfo.cookieAccountCount)}</span>
                  <span class="sync-meta-label">${isRelayActive ? t("销毁策略") : t("有效期")}</span>
                  <span>${tHtml("约 3 分钟 / 最多 {0} 次拉取{1}", shareInfo.maxDownloads, isRelayActive ? t("后自动销毁") : "")}</span>
                </div>
                <div class="sync-ops-row">
                  <button id="sync-lan-copy-uri-btn" class="mini-btn" type="button">${tHtml("复制同步串")}</button>
                  <button id="sync-lan-stop-btn" class="mini-btn danger-btn" type="button">${isRelayActive ? t("立即销毁并停止") : t("停止共享")}</button>
                </div>
              </div>
            `
                : ""
            }
          </div>
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("作为接收端（扫码或输入同步串拉取）")}</div>
            ${
              isMobilePlatform(state.platform)
                ? `<button id="sync-lan-scan-btn" class="btn primary sync-scan-btn" type="button" ${busyAny ? "disabled" : ""}>${ICON_QR_SCAN}<span>${modal.lanScanBusy ? t("正在识别并同步...") : t("扫码直接同步")}</span></button>`
                : ""
            }
            <input id="sync-lan-pull-addr" class="modal-input" maxlength="512" placeholder="${tHtml("输入局域网地址或粘贴 maam-sync:// 同步串（支持局域网与中转码）")}" value="${escapeHtml(modal.lanPullAddrDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
            <div class="sync-inline-row">
              <input id="sync-lan-pull-pass" class="modal-input" maxlength="128" placeholder="${tHtml("口令或二维码自动填入的端到端密钥片段")}" value="${escapeHtml(modal.lanPullPassDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
              <button id="sync-lan-pull-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.lanPullBusy ? t("拉取中...") : t("拉取并合并")}</button>
            </div>
          </div>
        `
        : modal.tab === "webdav"
          ? `
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("WebDAV 服务器配置")}</div>
            <div class="modal-hint">${tHtml("支持坚果云、Nextcloud、AList / OpenList、NAS 等标准 WebDAV（公网需使用 HTTPS，局域网可用 HTTP）。连接或同步成功后会自动记住地址与凭据。")}</div>
            <input id="sync-webdav-url" class="modal-input" maxlength="512" placeholder="${tHtml("WebDAV 地址（如 https://dav.jianguoyun.com/dav/diehao/）")}" value="${escapeHtml(modal.webdavUrlDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
            <div class="sync-inline-row">
              <input id="sync-webdav-user" class="modal-input" maxlength="128" placeholder="${tHtml("用户名 / 邮箱")}" value="${escapeHtml(modal.webdavUserDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
              <input id="sync-webdav-pass" class="modal-input" type="password" maxlength="256" placeholder="${tHtml("应用密码")}" value="${escapeHtml(modal.webdavPassDraft)}" autocomplete="off" ${busyAny ? "disabled" : ""} />
            </div>
            <div class="sync-inline-row">
              <input id="sync-webdav-filename" class="modal-input" maxlength="128" placeholder="${tHtml("同步文件名（默认 maam-sync.maam）")}" value="${escapeHtml(modal.webdavFilenameDraft)}" autocomplete="off" spellcheck="false" ${busyAny ? "disabled" : ""} />
              <button id="sync-webdav-test-btn" class="btn" type="button" ${busyAny ? "disabled" : ""}>${modal.webdavTestBusy ? t("测试中...") : t("测试连接")}</button>
            </div>
            ${modal.webdavHint ? `<div class="modal-hint">${escapeHtml(modal.webdavHint)}</div>` : ""}
          </div>
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("端到端加密上传与增量拉取")}</div>
            <div class="sync-privacy-note">${tHtml("所有账号、时区、群聊与 Cookie（代理配置按上方开关决定）均在本地使用 AES-256-GCM 加密后上传，WebDAV 网盘仅保存密文（自动同步口令仅安全保存于本机，不上传服务端）；拉取采用增量合并，不删除本机已有账号。")}</div>
            <input id="sync-webdav-sync-pass" class="modal-input" type="password" maxlength="128" placeholder="${tHtml("设置/输入端到端加密口令（至少 4 位，两端需一致）")}" value="${escapeHtml(modal.webdavSyncPassDraft)}" autocomplete="off" ${busyAny ? "disabled" : ""} />
            <div class="sync-ops-row">
              <button id="sync-webdav-push-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.webdavPushBusy ? t("加密上传中...") : t("加密上传到 WebDAV")}</button>
              <button id="sync-webdav-pull-btn" class="btn" type="button" ${busyAny ? "disabled" : ""}>${modal.webdavPullBusy ? t("拉取解密中...") : t("从 WebDAV 拉取并合并")}</button>
            </div>
          </div>
          <div class="sync-section webdav-auto-box">
            <div class="sync-section-title">${tHtml("无感自动同步")}</div>
            <div class="modal-hint">${tHtml("启用后启动时自动拉取最新云端变更，账号/聊天/代理变动后后台静默加密推送（推送前先拉取合并远端更新防覆盖）。")}</div>
            <label class="sync-relay-toggle">
              <input id="sync-webdav-auto-enabled" type="checkbox" ${modal.webdavAutoEnabled ? "checked" : ""} ${busyAny ? "disabled" : ""} />
              <span>${tHtml("开启后台定时自动推送变更")}</span>
            </label>
            <label class="sync-relay-toggle">
              <input id="sync-webdav-auto-pull" type="checkbox" ${modal.webdavAutoPullStartup ? "checked" : ""} ${busyAny ? "disabled" : ""} />
              <span>${tHtml("应用启动时自动从 WebDAV 拉取并合并")}</span>
            </label>
            <label class="sync-relay-toggle">
              <input id="sync-webdav-auto-proxy" type="checkbox" ${modal.webdavAutoIncludeProxy ? "checked" : ""} ${busyAny ? "disabled" : ""} />
              <span>${tHtml("自动同步中包含代理配置")}</span>
            </label>
            <div class="sync-inline-row">
              <label class="modal-desc" for="sync-webdav-auto-interval">${tHtml("定时同步间隔（分钟）")}</label>
              <select id="sync-webdav-auto-interval" class="modal-input webdav-interval-select" ${busyAny ? "disabled" : ""}>
                ${(() => {
                  const intervalMins = modal.webdavAutoIntervalMins;
                  return [5, 15, 30, 60]
                    .map(
                      (m) =>
                        `<option value="${m}" ${intervalMins === m ? "selected" : ""}>${tHtml("每 {0} 分钟", m)}</option>`
                    )
                    .join("");
                })()}
              </select>
              <button id="sync-webdav-auto-save-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.webdavAutoSaving ? t("保存中...") : t("保存自动同步设置")}</button>
            </div>
            ${
              state.settings.webdav?.lastSyncStatus
                ? `<div class="modal-hint">${tHtml("最近同步：{0}{1}", escapeHtml(state.settings.webdav.lastSyncStatus), state.settings.webdav.lastSyncAtMs ? ` (${escapeHtml(formatLocalDateTime(state.settings.webdav.lastSyncAtMs))})` : "")}</div>`
                : ""
            }
          </div>
        `
          : `
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("导出加密备份（.maam）")}</div>
            <div class="modal-hint">${tHtml("AES-256-GCM 端到端加密包含所有账号、时区、群聊与 Cookie 登录态（代理配置按上方开关决定）。")}</div>
            <div class="sync-inline-row">
              <input id="sync-file-export-pass" class="modal-input" type="password" maxlength="128" placeholder="${tHtml("设置加密口令（至少 4 位）")}" value="${escapeHtml(modal.fileExportPassDraft)}" autocomplete="off" ${busyAny ? "disabled" : ""} />
              <button id="sync-file-export-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.fileExportBusy ? t("导出中...") : t("导出备份")}</button>
            </div>
            ${
              exportRes
                ? `
              <div class="modal-hint">${tHtml("已加密 {0} 个账号（{1} 个含 Cookie）。{2}", exportRes.accountCount, exportRes.cookieAccountCount, exportRes.savedPath ? `<br/>${tHtml("已保存：")}<code>${escapeHtml(exportRes.savedPath)}</code>` : "")}</div>
              <div class="sync-ops-row">
                ${exportRes.downloadId != null ? `<button id="sync-file-reveal-btn" class="mini-btn" type="button">${tHtml("打开文件位置")}</button>` : ""}
                <button id="sync-file-download-btn" class="mini-btn" type="button">${tHtml("保存 .maam 文件")}</button>
                <button id="sync-file-copy-btn" class="mini-btn" type="button">${tHtml("复制密文")}</button>
              </div>
            `
                : ""
            }
          </div>
          <div class="sync-section">
            <div class="sync-section-title">${tHtml("导入并解密备份")}</div>
            <input id="sync-file-picker" class="sync-file-input" type="file" accept=".maam,.json,application/json,text/plain" ${busyAny ? "disabled" : ""} />
            ${modal.fileImportFileName ? `<div class="modal-hint">${tHtml("已读取文件：{0}", escapeHtml(modal.fileImportFileName))}</div>` : ""}
            <textarea id="sync-file-import-json" class="modal-textarea compact-cookie-textarea" rows="3" placeholder="${tHtml("或直接在此粘贴 .maam 加密备份全文")}" spellcheck="false" ${busyAny ? "disabled" : ""}>${escapeHtml(modal.fileImportJsonDraft)}</textarea>
            <div class="sync-inline-row">
              <input id="sync-file-import-pass" class="modal-input" type="password" maxlength="128" placeholder="${tHtml("输入备份时的解密口令")}" value="${escapeHtml(modal.fileImportPassDraft)}" autocomplete="off" ${busyAny ? "disabled" : ""} />
              <button id="sync-file-import-btn" class="btn primary" type="button" ${busyAny ? "disabled" : ""}>${modal.fileImportBusy ? t("导入中...") : t("解密并导入")}</button>
            </div>
          </div>
        `;
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card sync-modal-card">
          <div class="modal-title">${tHtml("多端加密同步")}</div>
          <div class="sync-tabs">
            <button id="sync-tab-lan" class="sync-tab-btn ${modal.tab === "lan" ? "active" : ""}" type="button" ${busyAny ? "disabled" : ""}>${tHtml("扫码 / 局域网")}</button>
            <button id="sync-tab-webdav" class="sync-tab-btn ${modal.tab === "webdav" ? "active" : ""}" type="button" ${busyAny ? "disabled" : ""}>${tHtml("WebDAV 云同步")}</button>
            <button id="sync-tab-file" class="sync-tab-btn ${modal.tab === "file" ? "active" : ""}" type="button" ${busyAny ? "disabled" : ""}>${tHtml("加密备份文件")}</button>
          </div>
          <label class="sync-relay-toggle">
            <input id="sync-include-proxy-toggle" type="checkbox" ${modal.includeProxy ? "checked" : ""} ${busyAny ? "disabled" : ""} />
            <span>${tHtml("同步 / 导出时包含账号代理配置（默认关闭，跨设备建议关闭）")}</span>
          </label>
          ${syncAccountPickerHtml}
          ${tabBody}
          ${
            summary
              ? `<div class="sync-summary-box">${tHtml("同步成功：新增 {0} 个账号，更新 {1} 个账号，写入 {2} 个登录态{3}{4}", summary.addedAccounts, summary.updatedAccounts, summary.importedCookieAccounts, summary.mergedGroups > 0 ? t("，合并 {0} 个群聊", summary.mergedGroups) : "", summary.skippedCookieAccounts > 0 ? t("（{0} 个 Cookie 写入跳过）", summary.skippedCookieAccounts) : "")}</div>`
              : ""
          }
          ${modal.copyHint ? `<div class="modal-hint">${escapeHtml(modal.copyHint)}</div>` : ""}
          ${modal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(modal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button" ${busyAny ? "disabled" : ""}>${tHtml("关闭")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "settings") {
    const saving = Boolean(modal.saving);
    const shortcutPresets = [
      { label: t("默认"), val: "CommandOrControl+Shift+M" },
      { label: "Alt+Space", val: "Alt+Space" },
      { label: "Cmd/Ctrl+Alt+A", val: "CommandOrControl+Alt+A" },
      { label: t("禁用"), val: "" },
    ];
    const statusText = state.globalShortcutActive
      ? t("快捷键已生效")
      : state.globalShortcutError
        ? state.globalShortcutError
        : state.settings.globalShortcut
          ? t("未激活")
          : t("已禁用");
    const intervalPresets = [
      { label: t("5 分钟"), val: 5 },
      { label: t("15 分钟"), val: 15 },
      { label: t("30 分钟"), val: 30 },
      { label: t("仅手动"), val: 0 },
    ];
    const isMobile = isMobilePlatform(state.platform);
    const supportsProxy = supportsAccountProxy(state.platform);
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card settings-modal-card">
          <div class="modal-title">${isMobile ? t("应用设置") : t("桌面端设置")}</div>
          <label class="setting-row" for="modal-language-select">
            <span class="setting-label">${tHtml("界面语言")}</span>
            <select id="modal-language-select" class="modal-input setting-select">
              <option value="zh-CN" lang="zh-CN" ${getLanguage() === "zh-CN" ? "selected" : ""}>简体中文</option>
              <option value="en" lang="en" ${getLanguage() === "en" ? "selected" : ""}>English</option>
              <option value="id" lang="id" ${getLanguage() === "id" ? "selected" : ""}>Bahasa Indonesia</option>
            </select>
          </label>
          <div class="notify-sound-panel">
            <div class="notify-sound-row">
              <span class="notify-sound-label">${tHtml("字体与界面缩放")}</span>
              <div class="notify-sound-controls">
                <input id="modal-ui-zoom-slider" class="notify-volume-slider" type="range" min="${UI_ZOOM_MIN}" max="${UI_ZOOM_MAX}" step="${UI_ZOOM_STEP}" value="${escapeHtml(String(modal.uiZoomPercent))}" ${saving ? "disabled" : ""} />
                <span id="modal-ui-zoom-pct" class="notify-volume-pct">${escapeHtml(String(modal.uiZoomPercent))}%</span>
                <button id="modal-ui-zoom-reset-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("重置")}</button>
              </div>
            </div>
            <div class="notify-sound-row">
              <span class="notify-sound-label">${tHtml("常用档位")}</span>
              <div class="notify-sound-presets">
                ${(() => {
                  const currentZoom = modal.uiZoomPercent;
                  return UI_ZOOM_PRESETS.map((pct) => {
                    const active = currentZoom === pct;
                    return `<button class="notify-preset-btn${active ? " active" : ""}" type="button" data-ui-zoom-preset="${pct}" ${saving ? "disabled" : ""}>${pct}%</button>`;
                  }).join("");
                })()}
              </div>
            </div>
            <div class="modal-hint">${isMobile ? tHtml("调整应用内字体与界面显示比例。") : tHtml("同步调整界面与内置网页字号，桌面端也支持 Cmd/Ctrl + +/-/0 快捷缩放，右侧网页支持 Ctrl + 滚轮微调。")}</div>
          </div>
          ${!isMobile ? `
          <label class="setting-row" for="modal-tray-checkbox">
            <span class="setting-label">${tHtml("关闭主窗口时最小化到系统托盘")}</span>
            <input id="modal-tray-checkbox" class="setting-checkbox" type="checkbox" ${modal.minimizeToTray ? "checked" : ""} ${saving ? "disabled" : ""} />
          </label>
          ` : ""}
          <label class="setting-row" for="modal-auto-approve-checkbox">
            <span class="setting-label">${isMobile ? t("自动审批权限请求（协议模式）") : t("自动审批权限请求（前台与后台保活账号）")}</span>
            <input id="modal-auto-approve-checkbox" class="setting-checkbox" type="checkbox" ${modal.autoApprove ? "checked" : ""} ${saving ? "disabled" : ""} />
          </label>
          <div class="modal-hint">${isMobile ? t("开启后，单聊/群聊协议模式的工具授权请求将自动允许，并跳过删除/退出/支付等高危操作。") : t("开启后，单聊/群聊协议模式与保活网页的工具授权请求将自动允许，并跳过删除/退出/支付等高危操作。")}</div>
          <div class="modal-hint auto-approve-risk">${t("自动审批会用已登录的账号自动轮询审批——账号可能被系统标记，仅在你了解风险时开启。")}</div>
          ${!isMobile ? `
          <label class="setting-row" for="modal-isolate-proxy-checkbox">
            <span class="setting-label">${tHtml("同代理仅保活当前账号（防多号同 IP 限流）")}</span>
            <input id="modal-isolate-proxy-checkbox" class="setting-checkbox" type="checkbox" ${modal.isolateSameProxyKeepAlive ? "checked" : ""} ${saving ? "disabled" : ""} />
          </label>
          <div class="modal-hint">${tHtml("开启后，未配独立代理或共用同一代理的同平台账号仅保持当前活跃窗口，切号自动释放旧窗口；关闭则恢复全部后台预热保活。")}</div>
          ` : ""}
          <label class="setting-row" for="modal-protocol-transport-checkbox">
            <span class="setting-label">${tHtml("启用协议直连加速（Hark / Muse / Cue / 小豆，失败自动回退 WebView）")}</span>
            <input id="modal-protocol-transport-checkbox" class="setting-checkbox" type="checkbox" ${modal.enableProtocolTransport ? "checked" : ""} ${saving ? "disabled" : ""} />
          </label>
          <div class="setting-field">
            <div class="setting-field-head">
              <span class="modal-desc">${tHtml("消息提醒与提示音（协议直聊 / 群聊回复）")}</span>
              <button id="modal-test-notify-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("测试通知")}</button>
            </div>
            <label class="setting-row" for="modal-reply-notification-checkbox">
              <span class="setting-label">${tHtml("AI 回复时弹出系统通知")}</span>
              <input id="modal-reply-notification-checkbox" class="setting-checkbox" type="checkbox" ${modal.replyNotificationEnabled ? "checked" : ""} ${saving ? "disabled" : ""} />
            </label>
            <label class="setting-row" for="modal-reply-sound-checkbox">
              <span class="setting-label">${tHtml("AI 回复时播放提示音")}</span>
              <input id="modal-reply-sound-checkbox" class="setting-checkbox" type="checkbox" ${modal.replySoundEnabled ? "checked" : ""} ${saving ? "disabled" : ""} />
            </label>
            <div class="notify-sound-panel">
              <div class="notify-sound-row">
                <span class="notify-sound-label">${tHtml("提示音音量")}</span>
                <div class="notify-sound-controls">
                  <input id="modal-reply-sound-volume" class="notify-volume-slider" type="range" min="10" max="100" step="5" value="${escapeHtml(String(modal.replySoundVolume))}" ${saving ? "disabled" : ""} />
                  <span id="modal-reply-sound-volume-pct" class="notify-volume-pct">${escapeHtml(String(modal.replySoundVolume))}%</span>
                  <button id="modal-preview-sound-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("试听")}</button>
                </div>
              </div>
              <div class="notify-sound-row">
                <span class="notify-sound-label">${tHtml("内置音效")}</span>
                <div class="notify-sound-presets">
                  ${(() => {
                    const currentPreset = modal.replySoundPreset;
                    const hasCustomSound = Boolean(modal.replySoundCustomDataUrl);
                    return REPLY_SOUND_PRESETS.map((preset) => {
                      const active = !hasCustomSound && currentPreset === preset.id;
                      return `<button class="notify-preset-btn${active ? " active" : ""}" type="button" data-reply-sound-preset="${preset.id}" ${saving ? "disabled" : ""}>${tHtml(preset.label)}</button>`;
                    }).join("");
                  })()}
                </div>
              </div>
              <div class="notify-sound-row">
                <span class="notify-sound-label">${tHtml("通知音效")}</span>
                ${(() => {
                  const soundTitle = modal.replySoundCustomDataUrl
                    ? modal.replySoundCustomName || t("自定义通知音")
                    : `${t("内置")} · ${t(resolveReplySoundPreset(modal.replySoundPreset).label)}`;
                  return `<span class="notify-sound-name" title="${escapeHtml(soundTitle)}">${escapeHtml(soundTitle)}</span>`;
                })()}
                <div class="notify-sound-actions">
                  <input id="modal-reply-sound-file" type="file" accept="audio/*,.mp3,.wav,.ogg,.m4a,.aac,.flac,.webm" hidden />
                  <button id="modal-pick-sound-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("选择音频")}</button>
                  ${modal.replySoundCustomDataUrl ? `<button id="modal-clear-sound-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("恢复默认")}</button>` : ""}
                </div>
              </div>
              <div class="modal-hint">${tHtml("内置 4 套通知音效，也可上传 MP3 / WAV / M4A / OGG 自定义音频（2MB 以内）。")}</div>
            </div>
            <label class="setting-row" for="modal-notify-background-only-checkbox">
              <span class="setting-label">${tHtml("仅窗口后台或非当前会话时提醒")}</span>
              <input id="modal-notify-background-only-checkbox" class="setting-checkbox" type="checkbox" ${modal.notifyOnlyWhenBackground ? "checked" : ""} ${saving ? "disabled" : ""} />
            </label>
            <div class="modal-hint">${tHtml("覆盖协议直聊与群聊 AI 回复，可随时关闭通知或声音；网页模式不触发。")}</div>
          </div>
          ${!isMobile ? `
          <div class="setting-field">
            <div class="setting-field-head">
              <label class="modal-desc" for="modal-sync-interval-input">${tHtml("后台静默保活 / 额度检测间隔（分钟）")}</label>
            </div>
            <input id="modal-sync-interval-input" class="modal-input" type="number" min="0" max="120" step="1" value="${escapeHtml(String(modal.silentSyncIntervalMins))}" ${saving ? "disabled" : ""} />
            <div class="preset-chips">
              ${intervalPresets
                .map(
                  (p) =>
                    `<button class="preset-chip" data-sync-interval-preset="${p.val}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(p.label)}</button>`
                )
                .join("")}
            </div>
            <div class="modal-hint">${tHtml("窗口切回与定时检查均受此间隔限制；设为 0 则仅手动刷新。")}</div>
          </div>
          <div class="setting-field">
            <div class="setting-field-head">
              <label class="modal-desc" for="modal-shortcut-input">${tHtml("全局呼出 / 隐藏快捷键")}</label>
              <span class="shortcut-status-pill ${state.globalShortcutActive ? "ok" : state.globalShortcutError ? "err" : ""}" title="${escapeHtml(statusText)}">${escapeHtml(state.globalShortcutActive ? t("已生效") : state.globalShortcutError ? t("注册失败") : t("未启用"))}</span>
            </div>
            <input id="modal-shortcut-input" class="modal-input" maxlength="80" placeholder="${tHtml("CommandOrControl+Shift+M（留空禁用）")}" value="${escapeHtml(modal.globalShortcut)}" autocomplete="off" spellcheck="false" ${saving ? "disabled" : ""} />
            <div class="preset-chips">
              ${shortcutPresets
                .map(
                  (p) =>
                    `<button class="preset-chip" data-shortcut-preset="${escapeHtml(p.val)}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(p.label)}</button>`
                )
                .join("")}
            </div>
            ${state.globalShortcutError && !modal.error ? `<div class="modal-hint error-hint">${escapeHtml(state.globalShortcutError)}</div>` : `<div class="modal-hint">${tHtml("在任意应用中按下快捷键即可显示或隐藏主窗口；托盘菜单可完全退出。")}</div>`}
          </div>
          ` : ""}
          ${supportsProxy ? `
          <div class="setting-field">
            <div class="setting-field-head">
              <span class="modal-desc">${tHtml("多账号独立代理池（路由器模式）")}</span>
              <button id="settings-open-proxy-pool-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("管理代理池 ({0})", (state.proxyPools ?? []).length)}</button>
            </div>
            <div class="modal-hint">${tHtml("也可在账号列表顶部工具栏直接点击「代理池」，支持 HTTP / SOCKS5（含账密）与故障自动切换。")}</div>
          </div>
          ` : ""}
          ${!isMobile ? `
          <div class="setting-field">
            <label class="setting-row" for="modal-proto-capture-checkbox">
              <span class="setting-label">${tHtml("协议接口抓包诊断（调试授权弹窗与上传）")}</span>
              <input id="modal-proto-capture-checkbox" class="setting-checkbox" type="checkbox" ${state.protocolCaptureEnabled ? "checked" : ""} ${saving ? "disabled" : ""} />
            </label>
            <div class="setting-field-head">
              <span class="modal-hint">${tHtml("开启后在右侧账号页面触发一次「允许/拒绝」或图片上传，再点击导出（自动脱敏 Cookie 与密钥）。")}</span>
              <button id="modal-export-proto-capture-btn" class="btn mini-test-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("导出抓包")}</button>
            </div>
          </div>
          ` : ""}
          <div class="setting-field">
            <div class="setting-field-head">
              <span class="modal-desc">${tHtml("存储空间")}</span>
            </div>
            <div class="storage-rows">
              <div class="storage-row"><span>${tHtml("网页缓存")}</span><strong>${modal.storageInfo ? formatBytes(modal.storageInfo.webviewBytes) : "…"}</strong></div>
              <div class="storage-row"><span>${tHtml("应用缓存文件")}</span><strong>${modal.storageInfo ? formatBytes(modal.storageInfo.cacheBytes) : "…"}</strong></div>
              <div class="storage-row"><span>${tHtml("媒体文件")}</span><strong>${modal.storageInfo ? `${formatBytes(modal.storageInfo.mediaBytes ?? 0)}${(modal.storageInfo.mediaFiles ?? 0) > 0 ? ` (${modal.storageInfo.mediaFiles})` : ""}` : "…"}</strong></div>
              <div class="storage-row total"><span>${tHtml("总计")}</span><strong>${modal.storageInfo ? formatBytes(modal.storageInfo.totalBytes) : "…"}</strong></div>
            </div>
            <div class="modal-hint">${tHtml("清理缓存只删文件缓存，不会退出登录：Cookie、会话与账号不受影响。")}</div>
            <button id="modal-clear-cache-btn" class="btn" type="button" ${saving || modal.storageBusy ? "disabled" : ""}>${modal.storageBusy ? t("清理中...") : t("清理缓存")}</button>
            <div class="modal-hint">${tHtml("删除媒体会删掉所有已保存的图片、视频与文件，之后只显示提示、请让成员重新发送。清理缓存不会删媒体。")}</div>
            <button id="modal-clear-media-btn" class="btn" type="button" ${saving || modal.storageBusy ? "disabled" : ""}>${modal.storageBusy ? t("清理中...") : t("删除媒体")}</button>
            ${modal.storageMsg ? `<div class="modal-hint">${escapeHtml(modal.storageMsg)}</div>` : ""}
          </div>
          ${modal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(modal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${saving ? t("保存中...") : t("保存")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "add" || modal.kind === "rename") {
    const creating = modal.kind === "add";
    const saving = Boolean(modal.saving);
    const proxyTesting = Boolean(modal.proxyTesting);
    const supportsProxy = supportsAccountProxy(platform);
    const targetProviderId = modal.kind === "add" ? modal.providerId : null;
    const targetProvider = targetProviderId
      ? (state.providers.find((p) => p.id === targetProviderId) ?? provider)
      : provider;
    const title = creating
      ? t("新增 {0} 账号", escapeHtml(targetProvider.shortName))
      : t("账号设置");
    const aliasPlaceholder = creating
      ? t("备注名称（留空则自动获取登录邮箱）")
      : t("备注名称（留空保留原备注）");
    const testRes = modal.proxyTestResult;
    const renameAcc = modal.kind === "rename" ? modal.account : null;
    const currentAcc = renameAcc
      ? (state.accounts.find(
          (a) => a.providerId === renameAcc.providerId && a.uuid === renameAcc.uuid
        ) ?? renameAcc)
      : null;
    const cookieInfo = currentAcc ? formatCookieExpiry(currentAcc) : null;
    const accountModal = modal;
    const pools = state.proxyPools ?? [];
    const selectedPool = accountModal.proxyPoolIdDraft
      ? pools.find((pl) => pl.id === accountModal.proxyPoolIdDraft) ?? null
      : null;
    const poolNodeOptions = selectedPool
      ? [
          ...(selectedPool.subscriptionNodes ?? [])
            .filter((n) => n.enabled)
            .map((n) => ({
              id: n.id,
              label: `[${n.protocol.toUpperCase()}] ${n.name}`,
            })),
          ...selectedPool.proxies.map((p) => ({
            id: `manual:${p}`,
            label: t("[手动] {0}", p),
          })),
        ]
      : [];
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card">
          <div class="modal-title">${title}</div>
          <input id="modal-alias-input" class="modal-input" maxlength="60" placeholder="${aliasPlaceholder}" aria-label="${tHtml("备注名称")}" value="${escapeHtml(modal.draft)}" ${saving ? "disabled" : ""} />
          ${supportsProxy ? `
            ${pools.length > 0 ? `
              <label class="modal-desc" for="modal-proxy-pool-select">${tHtml("代理方式（绑定代理池或使用独立代理）")}</label>
              <select id="modal-proxy-pool-select" class="modal-input modal-select" ${saving || proxyTesting ? "disabled" : ""}>
                <option value="" ${!selectedPool ? "selected" : ""}>${tHtml("不使用代理池（独立代理 / 系统直连）")}</option>
                ${pools
                  .map(
                    (pl) =>
                      `<option value="${escapeHtml(pl.id)}" ${accountModal.proxyPoolIdDraft === pl.id ? "selected" : ""}>${tHtml("代理池 · {0}", escapeHtml(pl.name))}</option>`
                  )
                  .join("")}
              </select>
            ` : ""}
            ${
              selectedPool
                ? `
                  <label class="modal-desc" for="modal-proxy-pool-node-select">${tHtml("池内指定节点（可选，默认按账号自动分散）")}</label>
                  <div class="proxy-input-row">
                    <select id="modal-proxy-pool-node-select" class="modal-input modal-select" ${saving || proxyTesting ? "disabled" : ""}>
                      <option value="" ${!accountModal.proxyPoolNodeIdDraft ? "selected" : ""}>${tHtml("自动分配（故障自动切换）")}</option>
                      ${poolNodeOptions
                        .map(
                          (opt) =>
                            `<option value="${escapeHtml(opt.id)}" ${accountModal.proxyPoolNodeIdDraft === opt.id ? "selected" : ""}>${escapeHtml(opt.label)}</option>`
                        )
                        .join("")}
                    </select>
                    <button id="proxy-test-btn" class="btn mini-test-btn" type="button" ${saving || proxyTesting ? "disabled" : ""}>${proxyTesting ? t("探测中...") : t("测速查IP")}</button>
                  </div>
                `
                : `
                  <label class="modal-desc" for="modal-proxy-input">${tHtml("独立代理（HTTP / SOCKS5，留空使用系统网络）")}</label>
                  <div class="proxy-input-row">
                    <input id="modal-proxy-input" class="modal-input" maxlength="512" placeholder="${tHtml("http://127.0.0.1:7890 或 socks5://user:pass@ip:port")}" value="${escapeHtml(modal.proxyDraft)}" autocomplete="off" spellcheck="false" ${saving ? "disabled" : ""} />
                    <button id="proxy-test-btn" class="btn mini-test-btn" type="button" ${saving || proxyTesting ? "disabled" : ""}>${proxyTesting ? t("探测中...") : t("测速查IP")}</button>
                  </div>
                  ${
                    !isMobilePlatform(state.platform)
                      ? `
                        <label class="modal-check-row">
                          <input id="modal-proxy-via-relay-toggle" class="setting-checkbox" type="checkbox" ${modal.proxyViaRelayDraft ? "checked" : ""} ${saving || proxyTesting ? "disabled" : ""} />
                          <span>${tHtml("经全局前置线路中转（二级链式代理：前置线路 → 落地 IP）")}</span>
                        </label>
                        ${
                          modal.proxyViaRelayDraft
                            ? `<div class="modal-hint">${
                                state.settings.relayProxy?.enabled
                                  ? tHtml("当前已启用前置线路；开启后本机无需运行 Clash / 小火箭即可完成「前置线路 → 落地 IP」双层链式访问。")
                                  : tHtml("尚未在「代理池」中启用全局前置线路；请先在右上角「代理池」设置并开启前置中转。")
                              }</div>`
                            : ""
                        }
                      `
                      : ""
                  }
                `
            }
            ${testRes ? `<div id="proxy-test-result" class="proxy-test-box ${testRes.ok ? "ok" : "err"}">${escapeHtml(testRes.message)}</div>` : ""}
            <div class="modal-hint">${
              selectedPool
                ? tHtml("固定节点后该账号优先走所选节点；若全部池节点挂掉则拦截直连。点击「测速查IP」可实时验证命中节点与出口 IP。")
                : tHtml(
                    "仅作用于内嵌页面与协议直连（外部浏览器与更新检查不走此代理）；支持 Resin 粘性模板 {0}、{1}、{2}。",
                    "<code>{account}</code>",
                    "<code>{provider}</code>",
                    "<code>{short_uuid}</code>"
                  )
            }</div>
          ` : ""}
          <label class="modal-desc" for="modal-timezone-input">${tHtml("自定义时区（留空跟随系统）")}</label>
          <input id="modal-timezone-input" class="modal-input" maxlength="64" placeholder="${tHtml("IANA 时区（例如 America/New_York、Asia/Tokyo）")}" value="${escapeHtml(modal.timezoneDraft)}" autocomplete="off" spellcheck="false" ${saving ? "disabled" : ""} />
          <div class="preset-chips">
            ${TIMEZONE_PRESETS.map(
              (p) =>
                `<button class="preset-chip" data-timezone-preset="${escapeHtml(p.value)}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(t(p.label))}</button>`
            ).join("")}
          </div>
          <div class="modal-hint">${platform === "windows" ? t("通过 WebView2 原生接口按账号独立生效，留空则使用系统时区。") : t("文档加载前注入该账号独立页面，支持夏令时，留空则使用系统时区。")}</div>
          ${!creating && (currentAcc?.providerId === "hark" || currentAcc?.providerId === "muse") ? `
            <label class="modal-check-row">
              <input id="modal-lightweight-toggle" class="setting-checkbox" type="checkbox" ${modal.lightweightChat ? "checked" : ""} ${saving ? "disabled" : ""} />
              <span>${tHtml("原生轻量单聊模式（直接用协议卡片对话并释放右侧 WebView 内存；遇到授权确认或复杂网页操作时可随时切回网页端）")}</span>
            </label>
          ` : ""}
          ${cookieInfo ? `<div class="cookie-detail-box ${cookieInfo.tone}" title="${escapeHtml(cookieInfo.tooltip)}"><span class="cookie-expiry-dot"></span><span>${escapeHtml(cookieInfo.detailText)}</span></div>` : ""}
          <div class="cookie-import-section">
            <label class="modal-desc" for="modal-cookie-import-input">${creating ? t("导入 Cookie（可选，支持从 Chrome 等浏览器登录后粘贴）") : t("导入 Cookie（支持从 Chrome 等浏览器登录后粘贴）")}</label>
            <textarea id="modal-cookie-import-input" class="modal-textarea compact-cookie-textarea" rows="3" placeholder="${tHtml("粘贴 Cookie 请求头（a=1; b=2）、Netscape cookies.txt 或浏览器导出的 JSON 数组...")}" ${saving ? "disabled" : ""}>${escapeHtml(modal.cookieDraft ?? "")}</textarea>
            ${creating ? `
              <div class="modal-hint">${tHtml("留空则创建后手动登录；粘贴 Cookie 后点击「创建并打开」将直接导入并登录。")}</div>
            ` : `
              <div class="cookie-import-actions">
                <span class="modal-hint">${tHtml("适用于 Google OAuth 无法在内置窗口直接登录的场景；导入后自动刷新当前账号。")}</span>
                <button id="modal-import-cookie-btn" class="btn mini-test-btn" type="button" ${saving || modal.cookieImporting ? "disabled" : ""}>${modal.cookieImporting ? t("导入中...") : t("导入 Cookie")}</button>
              </div>
            `}
          </div>
          ${modal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(modal.error)}</div>` : ""}
          <div class="modal-footer">
            ${!creating ? `<button id="modal-clear-data-btn" class="btn danger-outline left-action" type="button" ${saving ? "disabled" : ""}>${modal.confirmClear ? t("确认清空？") : t("清空登录缓存")}</button>` : ""}
            <button id="modal-cancel-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${saving ? (creating ? t("创建中...") : t("保存中...")) : (creating ? t("创建并打开") : t("保存"))}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "group") {
    const gModal = modal;
    const editing = Boolean(gModal.group);
    const saving = Boolean(gModal.saving);
    const extAgents = state.externalAgents ?? [];
    const eligibleCount =
      state.accounts.filter((a) => isAccountGroupEligible(state, a)).length + extAgents.length;
    const ineligibleCount = state.accounts.length + extAgents.length - eligibleCount;

    /** Stack v0.5.5: member search inside the create/edit group modal. */
    const memberQuery = groupMemberSearchQuery.trim().toLowerCase();
    const memberMatchesQuery = (hay: string): boolean =>
      !memberQuery || hay.toLowerCase().includes(memberQuery);

    const providerGroupsHtml = state.providers
      .filter((p) => p.enabled)
      .map((p) => {
        const accs = state.accounts.filter((a) => {
          if (a.providerId !== p.id) return false;
          if (!memberMatchesQuery(a.alias)) return false;
          if (isAccountGroupEligible(state, a)) return true;
          return Boolean(
            editing &&
              a.authState !== "logged_out" &&
              gModal.selectedMembers.some((m) => m.providerId === a.providerId && m.uuid === a.uuid)
          );
        });
        if (accs.length === 0) return "";
        return `
          <div class="group-picker-section">
            <div class="group-picker-provider">${renderProviderLogo(p, "group-picker-plogo")}<span>${escapeHtml(t(p.shortName))}</span></div>
            <div class="group-member-list">
              ${accs
                .map((acc) => {
                  const checked = gModal.selectedMembers.some(
                    (m) => m.providerId === acc.providerId && m.uuid === acc.uuid
                  );
                  const cookieHint = formatCookieExpiry(acc);
                  const shortName = shortMemberDisplayName(acc.alias);
                  const fullName = displayAccountAlias(acc.alias);
                  return `
                    <button
                      class="group-member-option ${checked ? "selected" : ""}"
                      data-toggle-group-member="1"
                      data-member-provider="${escapeHtml(acc.providerId)}"
                      data-member-uuid="${escapeHtml(acc.uuid)}"
                      type="button"
                      ${saving ? "disabled" : ""}
                    >
                      <span class="group-check-box">${checked ? "✓" : ""}</span>
                      ${renderMemberAvatarNode(state, acc, fullName, "mini")}
                      <span class="group-option-meta">
                        <span class="group-option-name">${escapeHtml(shortName)}</span>
                        ${shortName !== fullName ? `<span class="group-option-sub">${escapeHtml(fullName)}</span>` : ""}
                        ${isDeepSeekWebMember(state, { providerId: acc.providerId, uuid: acc.uuid }) ? `<span class="group-option-sub ds-disabled-tag">${escapeHtml(t("已停用"))}</span>` : ""}
                        ${cookieHint ? `<span class="group-option-sub">${escapeHtml(cookieHint.shortText)}</span>` : ""}
                      </span>
                    </button>
                  `;
                })
                .join("")}
            </div>
          </div>
        `;
      })
      .filter(Boolean)
      .join("");

    const extKindGroups: Array<{ kind: ExternalAgentKind; title: string; pid: "api" | "cli" }> = [
      { kind: "openai_api", title: "OpenAI API", pid: "api" },
      { kind: "local_cli", title: t("本地 CLI"), pid: "cli" },
    ];
    const externalGroupHtml = extKindGroups
      .map(({ kind, title, pid }) => {
        const list = extAgents.filter(
          (e) => e.kind === kind && memberMatchesQuery(`${e.name} ${e.model ?? ""} ${e.command ?? ""}`)
        );
        if (list.length === 0) return "";
        return `
          <div class="group-picker-section">
            <div class="group-picker-provider"><span>${escapeHtml(title)}</span><span class="group-provider-tag">${tHtml("直连")}</span></div>
            <div class="group-member-list">
              ${list
                .map((ext) => {
                  const checked = gModal.selectedMembers.some(
                    (m) => m.providerId === pid && m.uuid === ext.id
                  );
                  const sub =
                    ext.kind === "openai_api"
                      ? ext.model
                      : ext.command;
                  return `
                    <button
                      class="group-member-option ${checked ? "selected" : ""}"
                      data-toggle-group-member="1"
                      data-member-provider="${pid}"
                      data-member-uuid="${escapeHtml(ext.id)}"
                      type="button"
                      ${saving ? "disabled" : ""}
                    >
                      <span class="group-check-box">${checked ? "✓" : ""}</span>
                      ${renderMemberAvatarNode(state, undefined, ext.name, "mini", ext.kind)}
                      <span class="group-option-meta">
                        <span class="group-option-name">${escapeHtml(ext.name)}</span>
                        <span class="group-option-sub">${escapeHtml(sub)}</span>
                      </span>
                    </button>
                  `;
                })
                .join("")}
            </div>
          </div>
        `;
      })
      .filter(Boolean)
      .join("");

    const pickerContent = `${providerGroupsHtml}${externalGroupHtml}`;
    const hintText = formatGroupPickerHint(
      eligibleCount,
      ineligibleCount,
      gModal.selectedMembers.length,
      Boolean(pickerContent)
    );

    // Stack v0.5.7 (item 8): group photo — read the fresh record from the
    // snapshot (the modal's copy is stale after a photo change).
    const avatarGroup =
      editing && gModal.group
        ? (state.groupChats.find((x) => x.id === gModal.group!.id) ?? gModal.group)
        : null;
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card group-modal-card">
          <div class="modal-title">${editing ? t("编辑「{0}」", escapeHtml(gModal.group!.name)) : t("创建群聊")}</div>
          <input id="modal-group-name-input" class="modal-input" maxlength="32" placeholder="${tHtml("群聊名称（如：产品头脑风暴）")}" aria-label="${tHtml("群聊名称")}" value="${escapeHtml(gModal.nameDraft)}" ${saving ? "disabled" : ""} />
          ${avatarGroup ? `
          <div class="group-photo-row">
            <div class="group-photo-preview">${avatarGroup.avatar ? `<img src="${escapeHtml(avatarGroup.avatar)}" alt="" />` : renderGroupAvatarGrid(state, avatarGroup, "mini")}</div>
            <div class="group-photo-actions">
              <span class="group-photo-label">${tHtml("群头像")}</span>
              <label class="btn" for="group-avatar-file-input">${tHtml("更换群头像")}</label>
              <input id="group-avatar-file-input" type="file" accept="image/*" hidden />
              ${avatarGroup.avatar ? `<button id="group-avatar-remove-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("移除群头像")}</button>` : ""}
            </div>
          </div>` : ""}
          <input id="modal-group-search-input" class="modal-input" maxlength="80" placeholder="${tHtml("搜索成员姓名或账号…")}" aria-label="${tHtml("搜索成员姓名或账号…")}" value="${escapeHtml(groupMemberSearchQuery)}" autocomplete="off" ${saving ? "disabled" : ""} />
          <div class="group-picker-head-row">
            <div class="modal-desc">${tHtml("选择参与群聊的网页账号或 API / CLI 成员")}</div>
            <button id="open-external-agents-from-group-btn" class="mini-btn primary-text" type="button" ${saving ? "disabled" : ""}>${tHtml("+ 管理 API/CLI")}</button>
          </div>
          <div class="group-member-picker">
            ${pickerContent || `<div class="group-picker-empty">${tHtml("当前没有可用成员，可登录网页或点击右上角添加 API / CLI")}</div>`}
          </div>
          ${renderGroupRolesSection(gModal, state)}
          ${renderGroupEditSideChatRow(gModal, state, saving)}
          ${renderGroupCreateSideChatRow(gModal, saving)}
          <div id="modal-group-hint" class="modal-hint">${escapeHtml(hintText)}</div>
          ${gModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(gModal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn primary" type="button" ${saving || gModal.selectedMembers.length === 0 ? "disabled" : ""}>${saving ? (editing ? t("保存中...") : t("创建中...")) : (editing ? t("保存") : t("创建群聊"))}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "group-knowledge") {
    const kModal = modal;
    const saving = Boolean(kModal.saving);
    const enabledCount = kModal.skillsDraft.filter((s) => s.enabled).length;
    const latestGroup = state.groupChats.find((g) => g.id === kModal.group.id) ?? kModal.group;

    let tabBody = "";
    if (kModal.tab === "context") {
      tabBody = `
        <div class="modal-desc">${tHtml("所有被 @ 唤醒的成员在首次进入或配置变更后自动增量同步此上下文，API / CLI 成员每轮自动携带。")}</div>
        <textarea
          id="modal-group-context-input"
          class="modal-textarea"
          rows="8"
          maxlength="8000"
          placeholder="${tHtml("例如：项目采用 Tauri + Rust + TypeScript；核心约束是低内存；当前正在排查…")}"
          ${saving ? "disabled" : ""}
        >${escapeHtml(kModal.contextDraft)}</textarea>
        <div class="modal-hint"><span id="modal-group-context-count">${kModal.contextDraft.length}</span>${tHtml("/8000 字符 · 也可点消息「沉淀上下文」或顶部「沉淀本轮结论」")}</div>
      `;
    } else if (kModal.tab === "memory") {
      tabBody = `
        <div class="modal-desc">${tHtml("群记忆会一直跟着这个群聊：成员在以后的会话里都会参考它。每次聊完一轮，结论要点会自动记进来，也可以手动写。")}</div>
        <textarea
          id="modal-group-memory-input"
          class="modal-textarea"
          rows="8"
          maxlength="4000"
          placeholder="${tHtml("例如：已决定用 Tauri 做客户端；用户喜欢简洁风格；价格上限 500 元…")}"
          ${saving ? "disabled" : ""}
        >${escapeHtml(kModal.memoryDraft)}</textarea>
        <div class="modal-hint"><span id="modal-group-memory-count">${kModal.memoryDraft.length}</span>${tHtml("/4000 字符")}</div>
        <label class="setting-row" for="modal-group-auto-memory-checkbox">
          <span class="setting-label">${tHtml("每轮结束后自动记录结论要点")}</span>
          <input id="modal-group-auto-memory-checkbox" class="setting-checkbox" type="checkbox" ${kModal.autoMemory ? "checked" : ""} ${saving ? "disabled" : ""} />
        </label>
        <div class="modal-hint">${tHtml("关闭后记忆不会再自动增加，但已记的内容还在，可手动编辑或清空。")}</div>
        <div class="modal-footer" style="padding: 4px 0 0;">
          <button id="modal-group-memory-clear-btn" class="btn" type="button" ${saving || !kModal.memoryDraft.trim() ? "disabled" : ""}>${tHtml("清空记忆")}</button>
        </div>
      `;
    } else if (kModal.tab === "skills") {
      const presetsHtml = GROUP_SKILL_PRESETS.map((p, idx) => {
        const added = kModal.skillsDraft.some((s) => s.name === p.name);
        return `<button class="skill-preset-chip" data-add-skill-preset="${idx}" type="button" title="${escapeHtml(t(p.description))}" ${saving || added ? "disabled" : ""}>${added ? "✓" : "+"} ${escapeHtml(t(p.name))}</button>`;
      }).join("");

      const skillsHtml =
        kModal.skillsDraft.length === 0
          ? `<div class="group-picker-empty">${tHtml("暂未添加共享技能，可点击上方预设或下方自定义添加。")}</div>`
          : kModal.skillsDraft
              .map(
                (s) => `
              <div class="skill-card ${s.enabled ? "" : "disabled"}">
                <div class="skill-card-head">
                  <label class="skill-toggle-label">
                    <input type="checkbox" data-toggle-skill-id="${escapeHtml(s.id)}" ${s.enabled ? "checked" : ""} ${saving ? "disabled" : ""} />
                    <span class="skill-card-name">${escapeHtml(t(s.name))}</span>
                  </label>
                  <div class="skill-card-ops">
                    <button class="mini-btn" data-edit-skill-id="${escapeHtml(s.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("编辑")}</button>
                    <button class="mini-btn danger-text" data-delete-skill-id="${escapeHtml(s.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("删除")}</button>
                  </div>
                </div>
                <div class="skill-card-desc">${escapeHtml(t(s.description || s.content))}</div>
              </div>
            `
              )
              .join("");

      tabBody = `
        <div class="skill-presets-row">
          <span class="skill-presets-label">${tHtml("预设：")}</span>
          ${presetsHtml}
        </div>
        <div class="skills-list">${skillsHtml}</div>
        <div class="skill-editor-box">
          <div class="skill-editor-title">${kModal.editingSkillId ? t("编辑共享技能") : t("添加自定义技能")}</div>
          <input id="modal-skill-name-input" class="modal-input" maxlength="48" placeholder="${tHtml("技能名称（如：代码审查规范）")}" value="${escapeHtml(kModal.skillNameDraft)}" ${saving ? "disabled" : ""} />
          <input id="modal-skill-desc-input" class="modal-input" maxlength="120" placeholder="${tHtml("简短说明（选填）")}" value="${escapeHtml(kModal.skillDescDraft)}" ${saving ? "disabled" : ""} />
          <textarea id="modal-skill-content-input" class="modal-textarea" rows="3" maxlength="2000" placeholder="${tHtml("输入注入给各 AI 成员的技能指令原文…")}" ${saving ? "disabled" : ""}>${escapeHtml(kModal.skillContentDraft)}</textarea>
          <div class="skill-editor-actions">
            ${kModal.editingSkillId ? `<button id="modal-skill-cancel-edit-btn" class="mini-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消编辑")}</button>` : ""}
            <button id="modal-skill-save-btn" class="mini-btn primary-text" type="button" ${saving ? "disabled" : ""}>${kModal.editingSkillId ? t("更新技能") : t("+ 添加技能")}</button>
          </div>
        </div>
      `;
    } else if (kModal.tab === "roles") {
      const roleRowsHtml = latestGroup.members
        .map((m) => {
          const meta = resolveMemberMeta(state, m);
          const roleRec = kModal.rolesDraft.find((r) => sameAccountKey(r.member, m));
          const curRole = roleRec?.role ?? "";
          const curCueAgentUid = roleRec?.cueAgentUid ?? "";
          const cueAgentsList =
            !meta.isExternal && meta.acc?.providerId === "cue" ? (meta.acc.cueAgents ?? []) : [];
          const cueRoleSelectHtml =
            cueAgentsList.length > 0
              ? `
                <select
                  class="modal-input modal-select role-cue-agent-select"
                  data-role-cue-agent-provider="${escapeHtml(m.providerId)}"
                  data-role-cue-agent-uuid="${escapeHtml(m.uuid)}"
                  ${saving ? "disabled" : ""}
                >
                  <option value="" ${!curCueAgentUid ? "selected" : ""}>${tHtml("默认 Cue Agent（按群聊会话自动）")}</option>
                  ${cueAgentsList
                    .map(
                      (ag) =>
                        `<option value="${escapeHtml(ag.agentUid)}" ${curCueAgentUid === ag.agentUid ? "selected" : ""}>${tHtml("Cue 角色：{0}", escapeHtml(ag.name))}</option>`
                    )
                    .join("")}
                </select>
              `
              : "";
          const binding = !meta.isExternal
            ? (latestGroup.threadBindings ?? []).find((tb) => sameAccountKey(tb.member, m))
            : undefined;
          let boundShort = "";
          if (binding) {
            try {
              const u = new URL(binding.threadUrl);
              boundShort = `${u.hostname}${u.pathname}`;
            } catch {
              boundShort = binding.threadUrl;
            }
          }
          const bindingHtml = meta.isExternal
            ? `<div class="role-thread-row"><span class="thread-stateless-tag">${tHtml("无状态直连（每轮携带完整上下文）")}</span></div>`
            : binding
              ? `
                <div class="role-thread-row">
                  <span class="thread-bound-pill" title="${escapeHtml(binding.threadUrl)}">${tHtml("已绑定专属会话 · {0}", escapeHtml(boundShort))}</span>
                  <button class="mini-btn" data-reset-thread-provider="${escapeHtml(m.providerId)}" data-reset-thread-uuid="${escapeHtml(m.uuid)}" type="button" ${saving ? "disabled" : ""}>${tHtml("重置会话")}</button>
                </div>
              `
              : `<div class="role-thread-row"><span class="thread-unbound-tag">${tHtml("首次发消息时自动创建专属会话（不污染日常聊天）")}</span></div>`;

          return `
            <div class="role-row">
              <div class="role-member-meta">
                ${renderMemberAvatarNode(state, meta.acc, meta.alias, "mini", meta.ext?.kind)}
                <span class="role-member-name">${escapeHtml(meta.alias)}</span>
                <span class="group-provider-tag">${escapeHtml(meta.providerShort)}</span>
              </div>
              <input
                class="modal-input role-input"
                maxlength="120"
                data-role-provider="${escapeHtml(m.providerId)}"
                data-role-uuid="${escapeHtml(m.uuid)}"
                placeholder="${tHtml("成员分工（如：前端性能优化与交互评审）")}"
                value="${escapeHtml(curRole)}"
                ${saving ? "disabled" : ""}
              />
              ${cueRoleSelectHtml}
              ${bindingHtml}
            </div>
          `;
        })
        .join("");

      tabBody = `
        <div class="modal-desc">${tHtml("配置各成员专属分工指令，并可查看/重置网页成员绑定的群聊独立会话 URL。")}</div>
        <div class="role-list">${roleRowsHtml || `<div class="group-picker-empty">${tHtml("暂无成员")}</div>`}</div>
      `;
    } else {
      const snap = kModal.adaptersSnap;
      const chipsHtml = (snap?.adapters ?? [])
        .map(
          (a) =>
            `<span class="adapter-chip" title="${escapeHtml(a.hostPatterns.join(", "))}">${escapeHtml(a.name)} (${escapeHtml(a.id)})</span>`
        )
        .join("");
      tabBody = `
        <div class="modal-desc">${tHtml("声明式网站适配器（内置 Muse / Hark 规则，可按需热覆盖选择器）与 Fetch/SSE 只读挂钩协同工作。")}</div>
        <div class="adapter-chip-row">${chipsHtml || `<span class="modal-hint">${tHtml("正在读取规则…")}</span>`}</div>
        <div class="modal-hint">${tHtml("覆盖规则文件（保存即热生效，无需重编译）：")}<code>${escapeHtml(snap?.overridePath ?? "site_adapters.json")}</code></div>
        <textarea
          id="modal-adapters-json-input"
          class="modal-textarea code"
          rows="7"
          placeholder='${tHtml("可选：输入 JSON 数组覆盖内置规则，例如 [{\"id\":\"muse\",\"name\":\"Muse\",\"hostPatterns\":[\"muse.ai\"],\"composerSelectors\":[\"textarea\"]}]")}'
          ${saving ? "disabled" : ""}
        >${escapeHtml(kModal.adaptersJsonDraft)}</textarea>
        <div class="skill-editor-actions">
          <button id="modal-adapters-reset-btn" class="mini-btn" type="button" ${saving || !snap?.hasOverrides ? "disabled" : ""}>${tHtml("恢复内置默认")}</button>
        </div>
      `;
    }

    const confirmLabel =
      kModal.tab === "adapters"
        ? saving ? t("保存中...") : t("保存并热生效")
        : saving ? t("保存中...") : t("保存配置");

    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card group-knowledge-modal-card">
          <div class="modal-title">${tHtml("共享上下文 & 技能 · {0}", escapeHtml(latestGroup.name))}</div>
          <div class="knowledge-tabs">
            <button class="knowledge-tab ${kModal.tab === "context" ? "active" : ""}" data-knowledge-tab="context" type="button" ${saving ? "disabled" : ""}>${tHtml("共享上下文")}</button>
            <button class="knowledge-tab ${kModal.tab === "memory" ? "active" : ""}" data-knowledge-tab="memory" type="button" ${saving ? "disabled" : ""}>${tHtml("群记忆{0}", kModal.memoryDraft.trim() ? " •" : "")}</button>
            <button class="knowledge-tab ${kModal.tab === "skills" ? "active" : ""}" data-knowledge-tab="skills" type="button" ${saving ? "disabled" : ""}>${tHtml("共享技能 ({0})", enabledCount)}</button>
            <button class="knowledge-tab ${kModal.tab === "roles" ? "active" : ""}" data-knowledge-tab="roles" type="button" ${saving ? "disabled" : ""}>${tHtml("分工 &amp; 会话")}</button>
            <button class="knowledge-tab ${kModal.tab === "adapters" ? "active" : ""}" data-knowledge-tab="adapters" type="button" ${saving ? "disabled" : ""}>${tHtml("站点规则{0}", kModal.adaptersSnap?.hasOverrides ? " *" : "")}</button>
          </div>
          ${tabBody}
          ${kModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(kModal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${confirmLabel}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "external-agents") {
    const eModal = modal;
    const saving = Boolean(eModal.saving);
    const agents = state.externalAgents ?? [];
    const presetsHtml = EXTERNAL_AGENT_PRESETS.map(
      (p, idx) =>
        `<button class="skill-preset-chip" data-ext-preset-idx="${idx}" type="button" ${saving ? "disabled" : ""}>+ ${escapeHtml(t(p.label))}</button>`
    ).join("");
    const listHtml =
      agents.length === 0
        ? `<div class="group-picker-empty">${tHtml("暂未配置 API 或本地 CLI 成员，可点击下方预设或手动添加。")}</div>`
        : agents
            .map((ext) => {
              const desc =
                ext.kind === "openai_api"
                  ? `${ext.model} · ${ext.baseUrl}`
                  : `${ext.command} ${ext.args.join(" ")}`.trim();
              return `
                <div class="ext-agent-card">
                  <div class="ext-agent-main">
                    ${renderMemberAvatarNode(state, undefined, ext.name, "mini", ext.kind)}
                    <div class="ext-agent-meta">
                      <div class="ext-agent-name">${escapeHtml(ext.name)}</div>
                      <div class="ext-agent-sub">${escapeHtml(desc)}</div>
                    </div>
                  </div>
                  <div class="skill-card-ops">
                    <button class="mini-btn primary-text" data-ext-direct-id="${escapeHtml(ext.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("单聊")}</button>
                    <button class="mini-btn" data-edit-ext-id="${escapeHtml(ext.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("编辑")}</button>
                    <button class="mini-btn danger-text" data-delete-ext-id="${escapeHtml(ext.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("删除")}</button>
                  </div>
                </div>
              `;
            })
            .join("");

    const fieldsHtml =
      eModal.formKind === "openai_api"
        ? `
          <input id="ext-agent-url-input" class="modal-input" maxlength="260" placeholder="${tHtml("Base URL（例如 https://api.deepseek.com/v1 或 http://127.0.0.1:11434/v1）")}" value="${escapeHtml(eModal.baseUrlDraft)}" ${saving ? "disabled" : ""} />
          <input id="ext-agent-key-input" class="modal-input" maxlength="512" type="password" placeholder="${tHtml("API Key（本机 Ollama 可留空）")}" value="${escapeHtml(eModal.apiKeyDraft)}" ${saving ? "disabled" : ""} />
          <input id="ext-agent-model-input" class="modal-input" maxlength="120" placeholder="${tHtml("模型名称（例如 gpt-4o / deepseek-chat / qwen2.5:14b）")}" value="${escapeHtml(eModal.modelDraft)}" ${saving ? "disabled" : ""} />
        `
        : `
          <input id="ext-agent-cmd-input" class="modal-input" maxlength="260" placeholder="${tHtml("CLI 命令（例如 claude / codex / gemini）")}" value="${escapeHtml(eModal.commandDraft)}" ${saving ? "disabled" : ""} />
          <input id="ext-agent-args-input" class="modal-input" maxlength="400" placeholder="${tHtml("命令参数，空格分隔（例如 -p 或 exec {prompt}；无 {prompt} 时走 stdin）")}" value="${escapeHtml(eModal.argsDraft)}" ${saving ? "disabled" : ""} />
          <input id="ext-agent-workdir-input" class="modal-input" maxlength="260" placeholder="${tHtml("工作目录（选填，例如 /Users/name/project）")}" value="${escapeHtml(eModal.workdirDraft)}" ${saving ? "disabled" : ""} />
        `;

    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card group-knowledge-modal-card">
          <div class="modal-title">${tHtml("API / 本地 CLI 混合成员")}</div>
          <div class="modal-desc">${tHtml("配置直连 OpenAI 兼容接口或本地 CLI（如 Claude Code / Codex），与网页端账号混编入同一个群聊。")}</div>
          <div class="ext-agent-list">${listHtml}</div>
          <div class="skill-presets-row">
            <span class="skill-presets-label">${tHtml("快速填充：")}</span>
            ${presetsHtml}
          </div>
          <div class="skill-editor-box">
            <div class="ext-form-head">
              <span class="skill-editor-title">${eModal.editingId ? t("编辑成员") : t("新增直连成员")}</span>
              <div class="ext-kind-switch">
                <button class="mini-btn ${eModal.formKind === "openai_api" ? "primary-text" : ""}" data-ext-kind="openai_api" type="button" ${saving ? "disabled" : ""}>OpenAI API</button>
                <button class="mini-btn ${eModal.formKind === "local_cli" ? "primary-text" : ""}" data-ext-kind="local_cli" type="button" ${saving ? "disabled" : ""}>${tHtml("本地 CLI")}</button>
              </div>
            </div>
            <input id="ext-agent-name-input" class="modal-input" maxlength="40" placeholder="${tHtml("群聊显示名称（如：Claude-Code / DeepSeek）")}" value="${escapeHtml(eModal.nameDraft)}" ${saving ? "disabled" : ""} />
            ${fieldsHtml}
            <div class="skill-editor-actions">
              ${eModal.editingId ? `<button id="ext-agent-cancel-edit-btn" class="mini-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消编辑")}</button>` : ""}
              <button id="ext-agent-save-btn" class="mini-btn primary-text" type="button" ${saving ? "disabled" : ""}>${saving ? t("保存中...") : eModal.editingId ? t("更新成员") : t("+ 保存成员")}</button>
            </div>
          </div>
          ${eModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(eModal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${tHtml("完成")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "delete-group") {
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card">
          <div class="modal-title">${tHtml("删除群聊「{0}」", escapeHtml(modal.group.name))}</div>
          <div class="modal-desc">${tHtml("将删除该群聊及本地群聊记录。各成员账号与原生网页历史不受影响。")}</div>
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn danger" type="button">${tHtml("确认删除")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "proxy-pool") {
    const ppModal = modal;
    const pools = state.proxyPools ?? [];
    const saving = Boolean(ppModal.saving);
    const testing = Boolean(ppModal.testing);
    const subFetching = Boolean(ppModal.subFetching);
    const busyPool = saving || testing || subFetching;
    const editing = Boolean(ppModal.poolId);
    const poolAccounts = state.accounts;
    const providerMap = new Map(state.providers.map((p) => [p.id, t(p.shortName)]));
    const isDesktop = !isMobilePlatform(platform);
    const activeTab: "sub" | "manual" = isDesktop ? ppModal.sourceTab : "manual";
    const testTargetProviderId = resolveProxyPoolTestProviderId(
      ppModal.selectedAccounts,
      provider.id,
      activeTab === "sub",
      state.providers
    );
    const testTargetShortName = providerMap.get(testTargetProviderId) ?? testTargetProviderId;
    const manualCount = ppModal.proxiesDraft
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((s) => s && !s.startsWith("#")).length;
    const filterTerms = ppModal.subFilterDraft
      .split(/[|,，\s]+/)
      .map((s) => s.trim().toLowerCase())
      .filter(Boolean);
    const matchesSubFilter = (name: string) =>
      filterTerms.length === 0 || filterTerms.some((term) => name.toLowerCase().includes(term));
    const visibleSubNodes = ppModal.subNodes.filter((n) => matchesSubFilter(n.name));
    const enabledSubCount = ppModal.subNodes.filter((n) => n.enabled).length;
    const hasSubLatencies = Object.keys(ppModal.subTestMap ?? {}).length > 0;
    const renderSubLatency = (n: SubscriptionNode) => {
      if (testing && n.enabled) {
        return `<span class="pool-sub-latency pending">${tHtml("测速中")}</span>`;
      }
      const result = ppModal.subTestMap?.[n.id];
      if (!result) return "";
      if (result.ok) {
        const cls = result.latencyMs < 300 ? "fast" : result.latencyMs <= 1000 ? "medium" : "slow";
        return `<span class="pool-sub-latency ${cls}" title="${escapeHtml(result.message || `${result.latencyMs}ms`)}">${result.latencyMs}ms</span>`;
      }
      const shortErr = /403|451|受限|封锁|拦截/.test(result.message)
        ? t("受限")
        : /429|限流/.test(result.message)
          ? t("限流")
          : /407|鉴权/.test(result.message)
            ? t("鉴权")
            : /timeout|超时/i.test(result.message)
              ? t("超时")
              : t("失败");
      return `<span class="pool-sub-latency err" title="${escapeHtml(result.message)}">${shortErr}</span>`;
    };

    const relayPool = ppModal.relayPoolIdDraft
      ? pools.find((p) => p.id === ppModal.relayPoolIdDraft) ?? null
      : null;
    const relayPoolNodeOpts = relayPool
      ? [
          ...(relayPool.subscriptionNodes ?? [])
            .filter((n) => n.enabled)
            .map((n) => ({
              id: n.id,
              label: `[${n.protocol.toUpperCase()}] ${n.name}`,
            })),
          ...relayPool.proxies.map((p) => ({
            id: `manual:${p}`,
            label: t("[手动] {0}", p),
          })),
        ]
      : [];
    const relayBusy = Boolean(ppModal.relaySaving);

    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card proxy-pool-modal">
          <div class="modal-title">${tHtml("路由器代理池（多对多绑定）")}</div>
          <div class="pool-tabs-row">
            ${pools
              .map((p) => {
                const cnt = p.proxies.length + (p.subscriptionNodes ?? []).filter((n) => n.enabled).length;
                return `<button class="pool-tab-btn ${ppModal.poolId === p.id ? "active" : ""}" data-select-pool="${escapeHtml(p.id)}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(p.name)} <span>(${cnt})</span></button>`;
              })
              .join("")}
            <button id="pool-new-tab-btn" class="pool-tab-btn ${!ppModal.poolId ? "active" : ""}" type="button" ${saving ? "disabled" : ""}>${tHtml("+ 新建池")}</button>
          </div>
          <div class="modal-scroll-body">
          ${
            isDesktop
              ? `
                <div class="relay-proxy-card">
                  <div class="relay-proxy-head">
                    <label class="relay-proxy-title-row">
                      <input id="relay-enabled-checkbox" type="checkbox" ${ppModal.relayEnabledDraft ? "checked" : ""} ${relayBusy ? "disabled" : ""} />
                      <span>${tHtml("全局前置线路代理（二级中转，免开本机系统代理）")}</span>
                    </label>
                    <button id="relay-save-btn" class="btn mini-test-btn" type="button" ${relayBusy ? "disabled" : ""}>${relayBusy ? t("保存中...") : t("保存前置线路")}</button>
                  </div>
                  <div class="relay-proxy-grid">
                    <div>
                      <label class="modal-desc" for="relay-pool-select">${tHtml("选择中转代理池或手填节点")}</label>
                      <select id="relay-pool-select" class="modal-input modal-select" ${relayBusy ? "disabled" : ""}>
                        <option value="" ${!relayPool ? "selected" : ""}>${tHtml("手填节点地址")}</option>
                        ${pools
                          .map(
                            (p) =>
                              `<option value="${escapeHtml(p.id)}" ${ppModal.relayPoolIdDraft === p.id ? "selected" : ""}>${tHtml("代理池 · {0}", escapeHtml(p.name))}</option>`
                          )
                          .join("")}
                      </select>
                    </div>
                    ${
                      relayPool
                        ? `
                          <div>
                            <label class="modal-desc" for="relay-node-select">${tHtml("前置池内节点（可选）")}</label>
                            <select id="relay-node-select" class="modal-input modal-select" ${relayBusy ? "disabled" : ""}>
                              <option value="" ${!ppModal.relayNodeIdDraft ? "selected" : ""}>${tHtml("自动选择池内首个可用节点")}</option>
                              ${relayPoolNodeOpts
                                .map(
                                  (opt) =>
                                    `<option value="${escapeHtml(opt.id)}" ${ppModal.relayNodeIdDraft === opt.id ? "selected" : ""}>${escapeHtml(opt.label)}</option>`
                                )
                                .join("")}
                            </select>
                          </div>
                        `
                        : `
                          <div>
                            <label class="modal-desc" for="relay-manual-url-input">${tHtml("手填节点地址")}</label>
                            <input id="relay-manual-url-input" class="modal-input" maxlength="512" placeholder="http://127.0.0.1:7890 / socks5://..." value="${escapeHtml(ppModal.relayManualUrlDraft)}" autocomplete="off" spellcheck="false" ${relayBusy ? "disabled" : ""} />
                          </div>
                        `
                    }
                  </div>
                  <label class="pool-bypass-tun-row" style="margin-top:0">
                    <input id="relay-bypass-tun-checkbox" type="checkbox" ${ppModal.relayBypassTunDraft ? "checked" : ""} ${relayBusy ? "disabled" : ""} />
                    <span>${tHtml("绕过系统 TUN 直连节点（避免与小火箭/Clash 双层代理）")}</span>
                  </label>
                  ${ppModal.relayError ? `<div class="update-error-box" role="alert">${escapeHtml(ppModal.relayError)}</div>` : ""}
                  ${ppModal.relaySavedMsg ? `<div class="relay-proxy-status">${escapeHtml(ppModal.relaySavedMsg)}</div>` : ""}
                </div>
              `
              : ""
          }
          <div class="proxy-pool-grid">
            <div class="proxy-pool-col">
              <label class="modal-desc" for="pool-name-input">${tHtml("代理池名称")}</label>
              <input id="pool-name-input" class="modal-input" maxlength="40" placeholder="${tHtml("例如：美西住宅池")}" value="${escapeHtml(ppModal.nameDraft)}" ${saving ? "disabled" : ""} />
              <div class="pool-source-box">
                <div class="pool-source-header">
                  ${
                    isDesktop
                      ? `
                        <div class="pool-source-tabs" role="tablist">
                          <button class="pool-source-tab ${activeTab === "sub" ? "active" : ""}" data-pool-source-tab="sub" type="button" role="tab" aria-selected="${activeTab === "sub"}" ${busyPool ? "disabled" : ""}>${tHtml("订阅节点")} <span>(${enabledSubCount})</span></button>
                          <button class="pool-source-tab ${activeTab === "manual" ? "active" : ""}" data-pool-source-tab="manual" type="button" role="tab" aria-selected="${activeTab === "manual"}" ${busyPool ? "disabled" : ""}>${tHtml("手动节点")} <span id="pool-manual-count">(${manualCount})</span></button>
                        </div>
                      `
                      : `<span class="modal-desc">${tHtml("手动节点列表（HTTP / SOCKS5）")}</span>`
                  }
                  <button id="pool-test-btn" class="btn mini-test-btn" type="button" title="${escapeHtml(t("按「{0}」入口真实测速", testTargetShortName))}" ${busyPool ? "disabled" : ""}>${testing ? t("测速中...") : t("测速")}</button>
                </div>
                ${
                  activeTab === "sub"
                    ? `
                      <div class="sync-inline-row">
                        <input id="pool-sub-url-input" class="modal-input" maxlength="2048" placeholder="${tHtml("粘贴机场订阅链接（Clash / Base64）或 vless:// / ss:// 节点链接")}" value="${escapeHtml(ppModal.subUrlDraft)}" autocomplete="off" spellcheck="false" ${busyPool ? "disabled" : ""} />
                        <button id="pool-sub-fetch-btn" class="btn mini-test-btn" type="button" ${busyPool ? "disabled" : ""}>${subFetching ? t("解析中...") : t("拉取解析")}</button>
                      </div>
                      ${
                        ppModal.subError
                          ? `<div class="update-error-box pool-sub-error" role="alert">${escapeHtml(ppModal.subError)}</div>`
                          : ""
                      }
                      ${
                        ppModal.subNodes.length > 0
                          ? `
                            <div class="sync-inline-row pool-sub-filter-row">
                              <input id="pool-sub-filter-input" class="modal-input" maxlength="80" placeholder="${tHtml("按地区/关键词过滤，如：美国|日本|新加坡")}" value="${escapeHtml(ppModal.subFilterDraft)}" ${busyPool ? "disabled" : ""} />
                              <button id="pool-sub-select-matched-btn" class="mini-link-btn" type="button" ${busyPool ? "disabled" : ""}>${tHtml("仅选匹配")}</button>
                              <button id="pool-sub-select-all-btn" class="mini-link-btn" type="button" ${busyPool ? "disabled" : ""}>${tHtml("全选")}</button>
                              <button id="pool-sub-clear-btn" class="mini-link-btn" type="button" ${busyPool ? "disabled" : ""}>${tHtml("清空")}</button>
                              ${hasSubLatencies ? `<button id="pool-sub-keep-ok-btn" class="mini-link-btn" type="button" ${busyPool ? "disabled" : ""}>${tHtml("仅留可用")}</button><button id="pool-sub-sort-btn" class="mini-link-btn" type="button" ${busyPool ? "disabled" : ""}>${tHtml("按延迟")}</button>` : ""}
                            </div>
                            <div class="pool-sub-list">
                              ${
                                visibleSubNodes.length === 0
                                  ? `<div class="modal-hint">${tHtml("无匹配「{0}」的节点", escapeHtml(ppModal.subFilterDraft))}</div>`
                                  : visibleSubNodes
                                      .map(
                                        (n) => `
                                      <label class="pool-sub-item ${n.enabled ? "checked" : ""}">
                                        <input type="checkbox" data-sub-node-id="${escapeHtml(n.id)}" ${n.enabled ? "checked" : ""} ${busyPool ? "disabled" : ""} />
                                        <span class="pool-proto-tag">${escapeHtml(n.protocol.toUpperCase())}</span>
                                        <span class="pool-sub-name" title="${escapeHtml(`${n.server}:${n.port}`)}">${escapeHtml(n.name)}</span>
                                        ${renderSubLatency(n)}
                                      </label>
                                    `
                                      )
                                      .join("")
                              }
                            </div>
                          `
                          : `<div class="modal-hint">${tHtml("支持 vmess / vless / ss / trojan / hysteria2 / tuic。仅监听本机随机端口供绑定账号使用，不改系统代理。")}</div>`
                      }
                    `
                    : `
                      <textarea id="pool-proxies-input" class="modal-input pool-textarea" rows="4" placeholder="http://{account}:TOKEN@127.0.0.1:2260&#10;http://127.0.0.1:17891-17895&#10;socks5://user:pass@1.2.3.4:1080" spellcheck="false" ${saving ? "disabled" : ""}>${escapeHtml(ppModal.proxiesDraft)}</textarea>
                      ${
                        ppModal.testResults && ppModal.testResults.length > 0
                          ? `<div class="pool-test-list">
                              ${ppModal.testResults
                                .map(
                                  (r) =>
                                    `<div class="pool-test-item ${r.ok ? "ok" : "err"}"><span class="pool-test-url">${escapeHtml(r.proxy)}</span><span>${r.ok ? `${r.latencyMs}ms` : escapeHtml(r.message)}</span></div>`
                                )
                                .join("")}
                            </div>`
                          : ""
                      }
                    `
                }
              </div>
              <label class="modal-desc" for="pool-timezone-input">${tHtml("联动默认时区（可选）")}</label>
              <input id="pool-timezone-input" class="modal-input" maxlength="64" placeholder="${tHtml("如 America/Los_Angeles（新绑定账号自动应用）")}" value="${escapeHtml(ppModal.timezoneDraft)}" ${saving ? "disabled" : ""} />
              <div class="preset-chips">
                ${TIMEZONE_PRESETS.map(
                  (p) =>
                    `<button class="preset-chip" data-pool-timezone-preset="${escapeHtml(p.value)}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(t(p.label))}</button>`
                ).join("")}
              </div>
              <label class="pool-bypass-tun-row">
                <input id="pool-bypass-tun-checkbox" type="checkbox" ${ppModal.bypassTunDraft ? "checked" : ""} ${saving ? "disabled" : ""} />
                <span>${tHtml("绕过系统 TUN 直连节点（避免与小火箭/Clash 双层代理）")}</span>
              </label>
            </div>
            <div class="proxy-pool-col">
              <div class="pool-label-row">
                <span class="modal-desc">${tHtml("批量绑定账号（已选 {0} / {1}）", ppModal.selectedAccounts.length, poolAccounts.length)}</span>
                <div class="pool-quick-actions">
                  <button id="pool-select-all-btn" class="mini-link-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("全选")}</button>
                  <button id="pool-select-unassigned-btn" class="mini-link-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("仅未配代理")}</button>
                  <button id="pool-clear-select-btn" class="mini-link-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("清空")}</button>
                </div>
              </div>
              <div class="pool-account-list">
                ${
                  poolAccounts.length === 0
                    ? `<div class="modal-hint">${tHtml("暂无可绑定账号")}</div>`
                    : poolAccounts
                        .map((acc) => {
                          const checked = ppModal.selectedAccounts.some((k) => isSameKey(k, acc));
                          const pShort = providerMap.get(acc.providerId) ?? acc.providerId;
                          const currentPoolObj = ppModal.poolId
                            ? pools.find((p) => p.id === ppModal.poolId)
                            : undefined;
                          const pinnedName =
                            acc.proxyPoolId === ppModal.poolId && currentPoolObj
                              ? resolvePoolNodeDisplayName(currentPoolObj, acc.proxyPoolNodeId)
                              : null;
                          const otherPool =
                            acc.proxyPoolId && acc.proxyPoolId !== ppModal.poolId
                              ? pools.find((p) => p.id === acc.proxyPoolId)?.name
                              : null;
                          const badge = otherPool
                            ? `<span class="pool-acc-tag">${tHtml("池:{0}", escapeHtml(otherPool))}</span>`
                            : pinnedName
                              ? `<span class="pool-acc-tag" title="${tHtml("已在账号设置中固定此节点")}">${tHtml("固定:{0}", escapeHtml(pinnedName))}</span>`
                              : acc.proxyUrl
                                ? `<span class="pool-acc-tag">${tHtml("独立代理")}</span>`
                                : "";
                          return `
                            <label class="pool-account-item ${checked ? "checked" : ""}">
                              <input type="checkbox" data-pool-account-provider="${escapeHtml(acc.providerId)}" data-pool-account-uuid="${escapeHtml(acc.uuid)}" ${checked ? "checked" : ""} ${saving ? "disabled" : ""} />
                              <span class="pool-acc-tag">${escapeHtml(pShort)}</span>
                              <span class="pool-acc-name">${escapeHtml(displayAccountAlias(acc.alias))}</span>
                              ${badge}
                            </label>
                          `;
                        })
                        .join("")
                }
              </div>
              <div class="modal-hint">${tHtml(
                "支持端口区间与 Resin 粘性会话模板：用户名可用 {0}（自动派生为 {1}）、{2}、{3}、{4}。故障时自动切换池内节点，全部不可用时拦截保护不走直连。",
                "<code>{account}</code>",
                `<code>${tHtml("平台.账号ID")}</code>`,
                "<code>{provider}</code>",
                "<code>{short_uuid}</code>",
                "<code>{alias}</code>"
              )}</div>
            </div>
          </div>
          ${ppModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(ppModal.error)}</div>` : ""}
          </div>
          <div class="modal-footer">
            ${editing ? `<button id="pool-delete-btn" class="btn danger-outline left-action" type="button" ${saving ? "disabled" : ""}>${tHtml("删除此池")}</button>` : ""}
            <button id="modal-cancel-btn" class="btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消")}</button>
            <button id="modal-confirm-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${saving ? t("保存中...") : t("保存并应用")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "custom-provider") {
    const cpModal = modal;
    const saving = Boolean(cpModal.saving);
    const customList: CustomProviderRecord[] = state.customProviders ?? [];
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card group-knowledge-modal-card">
          <div class="modal-title">${tHtml("自定义隔离网页站点")}</div>
          <div class="modal-desc">${tHtml("添加任意 AI 网站（需 HTTPS），享受多号 Cookie 隔离与独立代理路由。")}</div>
          <div class="update-error-box custom-site-warning">⚠️ ${tHtml("警告：通过应用内 WebView 登录不是普通浏览器访问。服务商可能检测到这种访问并标记或封停您的账号——就像 DeepSeek 那样。请确认您接受这一风险后再继续。")}</div>
          <div class="skill-presets-row custom-site-presets">
            <span class="skill-presets-label">${tHtml("常用站点预设：")}</span>
            ${CUSTOM_SITE_PRESETS.map(
              (preset, idx) =>
                `<button class="preset-chip" data-custom-site-preset="${idx}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(preset.name)}</button>`
            ).join("")}
          </div>
          <div class="skill-editor-box">
            <div class="sync-inline-row">
              <input id="custom-site-name" class="modal-input" maxlength="32" placeholder="${tHtml("站点名称（如 ChatGPT）")}" value="${escapeHtml(cpModal.nameDraft)}" ${saving ? "disabled" : ""} />
              <input id="custom-site-short" class="modal-input" maxlength="12" placeholder="${tHtml("简称（如 GPT）")}" value="${escapeHtml(cpModal.shortNameDraft)}" ${saving ? "disabled" : ""} />
            </div>
            <input id="custom-site-url" class="modal-input" maxlength="256" placeholder="${tHtml("入口网址（如 https://chatgpt.com/）")}" value="${escapeHtml(cpModal.entryUrlDraft)}" ${saving ? "disabled" : ""} />
            <input id="custom-site-hosts" class="modal-input" maxlength="256" placeholder="${tHtml("附加 OAuth 登录域名（逗号分隔，如 accounts.google.com，可选）")}" value="${escapeHtml(cpModal.allowedHostsDraft)}" ${saving ? "disabled" : ""} />
            <div class="skill-editor-actions">
              <label class="custom-site-risk-ack"><input id="custom-site-risk-ack" type="checkbox" ${cpModal.riskAck ? "checked" : ""} ${saving ? "disabled" : ""} /> ${tHtml("我了解这一风险")}</label>
              <button id="custom-site-save-btn" class="btn primary" type="button" ${saving || !cpModal.riskAck ? "disabled" : ""}>${saving ? t("添加中...") : t("+ 添加自定义站点")}</button>
            </div>
          </div>
          ${
            customList.length > 0
              ? `<div class="ext-agent-list">
                  ${customList
                    .map(
                      (cp) => `
                    <div class="ext-agent-item">
                      <div class="ext-agent-main">
                        <div class="ext-agent-title">
                          <span>${escapeHtml(cp.name)}</span>
                          <span class="group-provider-tag" style="background:${customProviderBadgeColor(cp.id)};color:#fff">${escapeHtml(cp.shortName)}</span>
                        </div>
                        <div class="ext-agent-sub">${escapeHtml(cp.entryUrl)}</div>
                      </div>
                      <button class="mini-btn danger" data-delete-custom-provider="${escapeHtml(cp.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("删除")}</button>
                    </div>
                  `
                    )
                    .join("")}
                </div>`
              : `<div class="modal-hint">${tHtml("暂未添加自定义站点")}</div>`
          }
          ${cpModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(cpModal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${tHtml("完成")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "prompt-templates") {
    const tModal = modal;
    const saving = Boolean(tModal.saving);
    const templates: PromptTemplate[] = state.promptTemplates ?? [];
    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card group-knowledge-modal-card">
          <div class="modal-title">${tHtml("Prompt 快捷指令模板")}</div>
          <div class="modal-desc">${tHtml("在直聊或群聊输入框键入")} <code>/</code> ${tHtml("即可按指令缩写过滤并一键插入模板内容。")}</div>
          <div class="tpl-list">
            ${
              templates.length === 0
                ? `<div class="modal-hint">${tHtml("暂无模板，可在下方新增。")}</div>`
                : templates
                    .map(
                      (t) => `
                    <div class="tpl-item">
                      <div class="tpl-item-main">
                        <div class="tpl-item-head">
                          <code class="tpl-shortcut">/${escapeHtml(t.shortcut)}</code>
                          <span class="tpl-title">${escapeHtml(t.title)}</span>
                        </div>
                        <div class="tpl-preview">${escapeHtml(t.content)}</div>
                      </div>
                      <div class="tpl-item-ops">
                        <button class="mini-btn" data-edit-tpl-id="${escapeHtml(t.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("编辑")}</button>
                        <button class="mini-btn danger" data-delete-tpl-id="${escapeHtml(t.id)}" type="button" ${saving ? "disabled" : ""}>${tHtml("删除")}</button>
                      </div>
                    </div>
                  `
                    )
                    .join("")
            }
          </div>
          <div class="skill-editor-box">
            <div class="ext-form-head">
              <span class="skill-editor-title">${tModal.editingId ? t("编辑模板") : t("新增模板")}</span>
            </div>
            <div class="sync-inline-row">
              <input id="tpl-shortcut-input" class="modal-input" maxlength="24" placeholder="${tHtml("指令缩写（如 sum / tr / code）")}" value="${escapeHtml(tModal.shortcutDraft)}" ${saving ? "disabled" : ""} />
              <input id="tpl-title-input" class="modal-input" maxlength="40" placeholder="${tHtml("模板名称（如 总结要点）")}" value="${escapeHtml(tModal.titleDraft)}" ${saving ? "disabled" : ""} />
            </div>
            <textarea id="tpl-content-input" class="modal-textarea" rows="3" maxlength="2000" placeholder="${tHtml("输入提示词正文内容…")}" ${saving ? "disabled" : ""}>${escapeHtml(tModal.contentDraft)}</textarea>
            <div class="skill-editor-actions">
              ${tModal.editingId ? `<button id="tpl-cancel-edit-btn" class="mini-btn" type="button" ${saving ? "disabled" : ""}>${tHtml("取消编辑")}</button>` : ""}
              <button id="tpl-save-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${saving ? t("保存中...") : tModal.editingId ? t("保存修改") : t("+ 新增模板")}</button>
            </div>
          </div>
          ${tModal.error ? `<div id="modal-error-box" class="update-error-box" role="alert">${escapeHtml(tModal.error)}</div>` : ""}
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn primary" type="button" ${saving ? "disabled" : ""}>${tHtml("完成")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "dashboard") {
    const dModal = modal;
    /** Stack v0.5.5: on phones the quota table becomes per-account cards. */
    const isMobileDash = isMobilePlatform(state.platform);
    const enabledProvs = state.providers.filter((p) => p.enabled);
    const enabledSet = new Set(enabledProvs.map((p) => p.id));
    const provMap = new Map(enabledProvs.map((p) => [p.id, p]));
    const allAccs = state.accounts.filter((a) => enabledSet.has(a.providerId));
    const alerts = collectDashboardAlertItems(state);
    let availableCount = 0;
    let alertAccCount = 0;
    let expiringCookieCount = 0;

    for (const a of allAccs) {
      const pres = resolveAccountPresence(state, a);
      const err = findAccountPageError(state, a);
      const ck = formatCookieExpiry(a);
      if (a.authState === "authenticated" && !err && pres.state !== "limited") {
        availableCount += 1;
      } else {
        alertAccCount += 1;
      }
      if (ck && (ck.tone === "critical" || ck.tone === "expired")) {
        expiringCookieCount += 1;
      }
    }

    // Stack v0.5.38: dashboard is ordered by most quota used first
    // (sortDashboardAccountsByUsage) — the filter below only narrows,
    // the sort orders. Applies to the phone cards and the desktop
    // table alike (both render this same list).
    const filteredAccs = sortDashboardAccountsByUsage(
      allAccs.filter((a) => {
        if (dModal.providerFilter !== "all" && a.providerId !== dModal.providerFilter) {
          return false;
        }
        const pres = resolveAccountPresence(state, a);
        const err = findAccountPageError(state, a);
        const ck = formatCookieExpiry(a);
        const hasIssue =
          a.authState !== "authenticated" ||
          Boolean(err) ||
          pres.state === "limited" ||
          (ck && (ck.tone === "critical" || ck.tone === "expired"));
        if (dModal.statusFilter === "alerts") return Boolean(hasIssue);
        if (dModal.statusFilter === "available") {
          return a.authState === "authenticated" && !err && pres.state !== "limited";
        }
        return true;
      })
    );

    return `
      <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
        <div class="modal-card dashboard-modal-card">
          <div class="dash-head-row">
            <div>
              <div class="modal-title">${tHtml("额度与登录态总览看板")}</div>
              <div class="modal-desc">${tHtml("集中监控全平台账号额度、重置时间与 Cookie 有效期，异常状态支持一键切到最佳可用号。")}</div>
            </div>
            <button id="dash-refresh-all-btn" class="btn primary" type="button" ${dModal.refreshingAll ? "disabled" : ""}>${dModal.refreshingAll ? t("刷新中...") : t("刷新全部额度")}</button>
          </div>
          <div class="dash-kpi-grid">
            <div class="dash-kpi-card">
              <div class="dash-kpi-label">${tHtml("总账号")}</div>
              <div class="dash-kpi-val">${allAccs.length}</div>
            </div>
            <div class="dash-kpi-card ok">
              <div class="dash-kpi-label">${tHtml("可用账号")}</div>
              <div class="dash-kpi-val">${availableCount}</div>
            </div>
            <div class="dash-kpi-card ${alertAccCount > 0 ? "warn" : ""}">
              <div class="dash-kpi-label">${tHtml("限额 / 异常")}</div>
              <div class="dash-kpi-val">${alertAccCount}</div>
            </div>
            <div class="dash-kpi-card ${expiringCookieCount > 0 ? "danger" : ""}">
              <div class="dash-kpi-label">${tHtml("Cookie 临期/过期")}</div>
              <div class="dash-kpi-val">${expiringCookieCount}</div>
            </div>
          </div>
          ${
            alerts.length > 0
              ? `
                <div class="dash-alerts-box">
                  <div class="dash-alerts-title">${tHtml("需要关注的账号 ({0})", alerts.length)}</div>
                  <div class="dash-alerts-list">
                    ${alerts
                      .map(
                        (al) => `
                      <div class="dash-alert-item">
                        <div class="dash-alert-info">
                          <span class="wx-brand-tag">${escapeHtml(al.providerName)}</span>
                          <span class="dash-alert-alias">${escapeHtml(displayAccountAlias(al.acc.alias))}</span>
                          <span class="dash-alert-msg">${escapeHtml(al.issueText)}</span>
                        </div>
                        <div class="dash-alert-ops">
                          ${
                            al.replacement
                              ? `<button class="btn mini-test-btn primary" data-dash-switch-provider="${escapeHtml(al.replacement.providerId)}" data-dash-switch-uuid="${escapeHtml(al.replacement.uuid)}" type="button">${tHtml("一键切至「{0}」", escapeHtml(al.replacement.alias))}</button>`
                              : `<button class="btn mini-test-btn" data-dash-switch-provider="${escapeHtml(al.acc.providerId)}" data-dash-switch-uuid="${escapeHtml(al.acc.uuid)}" type="button">${tHtml("去处理")}</button>`
                          }
                        </div>
                      </div>
                    `
                      )
                      .join("")}
                  </div>
                </div>
              `
              : ""
          }
          <div class="dash-filters-row">
            <div class="dash-filter-group">
              <button class="wx-tool-chip ${dModal.statusFilter === "all" ? "active" : ""}" data-dash-status="all" type="button">${tHtml("全部状态")}</button>
              <button class="wx-tool-chip ${dModal.statusFilter === "available" ? "active" : ""}" data-dash-status="available" type="button">${tHtml("仅可用")}</button>
              <button class="wx-tool-chip ${dModal.statusFilter === "alerts" ? "active" : ""}" data-dash-status="alerts" type="button">${tHtml("仅告警 ({0})", alerts.length)}</button>
            </div>
            <div class="dash-filter-group">
              <button class="wx-tool-chip ${dModal.providerFilter === "all" ? "active" : ""}" data-dash-provider="all" type="button">${tHtml("全平台")}</button>
              ${enabledProvs
                .map(
                  (p) =>
                    `<button class="wx-tool-chip ${dModal.providerFilter === p.id ? "active" : ""}" data-dash-provider="${escapeHtml(p.id)}" type="button">${escapeHtml(t(p.shortName))}</button>`
                )
                .join("")}
            </div>
          </div>
          <div class="dash-table-wrap">
            ${
              filteredAccs.length === 0
                ? `<div class="modal-hint">${tHtml("当前筛选条件下暂无账号。")}</div>`
                : isMobileDash
                  ? `<div class="dash-cards">
                      ${filteredAccs
                        .map((acc) => {
                          const prov = provMap.get(acc.providerId);
                          const pres = resolveAccountPresence(state, acc);
                          const err = findAccountPageError(state, acc);
                          const ck = formatCookieExpiry(acc);
                          const statusTxt =
                            acc.authState === "logged_out"
                              ? t("已失效")
                              : err
                                ? t("状态异常")
                                : pres.state === "limited"
                                  ? t("已限额")
                                  : t("正常");
                          const statusCls =
                            acc.authState === "logged_out" || err
                              ? "err"
                              : pres.state === "limited"
                                ? "warn"
                                : "ok";
                          const usagePct = acc.quotaDetail?.planUsedPercent ?? null;
                          const usageCls = usagePct !== null && usagePct >= 85 ? "high" : "";
                          return `
                            <div class="dash-acc-card">
                              <div class="dash-acc-top">
                                ${renderMemberAvatarNode(state, acc, acc.alias, "mini")}
                                <div class="dash-acc-id">
                                  <div class="dash-acc-name">${escapeHtml(displayAccountAlias(acc.alias))}</div>
                                  <div class="dash-acc-prov">${escapeHtml(prov ? t(prov.shortName) : acc.providerId)}</div>
                                </div>
                                <span class="dash-status-pill ${statusCls}">${escapeHtml(statusTxt)}</span>
                              </div>
                              ${usagePct !== null ? `<div class="dash-usage-row"><div class="dash-usage-bar ${usageCls}"><span style="width: ${Math.min(100, Math.max(0, usagePct))}%"></span></div><span class="dash-usage-pct">${usagePct}%</span></div>` : ""}
                              <div class="dash-acc-lines">
                                <div class="dash-acc-quota">${escapeHtml(translateQuotaText(acc.quotaText || "") || (pres.state === "limited" ? t("已耗尽") : "—"))}</div>
                                ${pres.resetText ? `<div class="dash-sub-note">${tHtml("重置: {0}", escapeHtml(pres.resetText))}</div>` : ""}
                                <div><span class="dash-cookie-pill ${ck?.tone ?? "normal"}">${escapeHtml(ck?.shortText ?? (acc.authState === "logged_out" ? t("未登录") : t("有效/未知")))}</span></div>
                              </div>
                              <div class="dash-acc-actions">
                                <button class="mini-btn" data-dash-switch-provider="${escapeHtml(acc.providerId)}" data-dash-switch-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("切换")}</button>
                              </div>
                            </div>
                          `;
                        })
                        .join("")}
                    </div>`
                  : `<table class="dash-table">
                    <thead>
                      <tr>
                        <th>${tHtml("平台 / 账号")}</th>
                        <th>${tHtml("登录态")}</th>
                        <th>${tHtml("额度 / 重置")}</th>
                        <th>${tHtml("Cookie 有效期")}</th>
                        <th>${tHtml("操作")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      ${filteredAccs
                        .map((acc) => {
                          const prov = provMap.get(acc.providerId);
                          const pres = resolveAccountPresence(state, acc);
                          const err = findAccountPageError(state, acc);
                          const ck = formatCookieExpiry(acc);
                          const statusTxt =
                            acc.authState === "logged_out"
                              ? t("已失效")
                              : err
                                ? t("状态异常")
                                : pres.state === "limited"
                                  ? t("已限额")
                                  : t("正常");
                          const statusCls =
                            acc.authState === "logged_out" || err
                              ? "err"
                              : pres.state === "limited"
                                ? "warn"
                                : "ok";
                          return `
                            <tr>
                              <td>
                                <div class="dash-acc-cell">
                                  <span class="wx-brand-tag">${escapeHtml(prov ? t(prov.shortName) : acc.providerId)}</span>
                                  <span>${escapeHtml(displayAccountAlias(acc.alias))}</span>
                                </div>
                              </td>
                              <td><span class="dash-status-pill ${statusCls}">${escapeHtml(statusTxt)}</span></td>
                              <td>
                                <div>${escapeHtml(acc.quotaText || (pres.state === "limited" ? t("已耗尽") : "—"))}</div>
                                ${pres.resetText ? `<div class="dash-sub-note">${tHtml("重置: {0}", escapeHtml(pres.resetText))}</div>` : ""}
                              </td>
                              <td><span class="dash-cookie-pill ${ck?.tone ?? "normal"}">${escapeHtml(ck?.shortText ?? (acc.authState === "logged_out" ? t("未登录") : t("有效/未知")))}</span></td>
                              <td><button class="mini-btn" data-dash-switch-provider="${escapeHtml(acc.providerId)}" data-dash-switch-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("切换")}</button></td>
                            </tr>
                          `;
                        })
                        .join("")}
                    </tbody>
                  </table>`
            }
          </div>
          <div class="modal-footer">
            <button id="modal-cancel-btn" class="btn primary" type="button">${tHtml("关闭")}</button>
          </div>
        </div>
      </div>
    `;
  }
  if (modal.kind === "cue-auth") {
    const cueModal = modal;
    const modalPid = cueModal.providerId ?? "cue";
    const fullscreenOverlay = isMobilePlatform(state.platform)
      ? "direct-fullscreen-overlay"
      : "";
    if (modalPid === "api" || modalPid === "cli") {
      const ext = (state.externalAgents ?? []).find((e) => e.id === cueModal.uuid);
      if (!ext) return "";
      return `
        <div class="${modalOverlayClass()} ${fullscreenOverlay}" role="dialog" aria-modal="true">
          ${renderExternalDirectStageCard(state, ext, true)}
        </div>
      `;
    }
    const acc = state.accounts.find(
      (a) => a.providerId === modalPid && a.uuid === cueModal.uuid
    );
    if (!acc) return "";
    const accProvider = state.providers.find((p) => p.id === acc.providerId) ?? provider;
    const directOverlay =
      acc.authState === "authenticated" ? fullscreenOverlay : "";
    return `
      <div class="${modalOverlayClass()} ${directOverlay}" role="dialog" aria-modal="true">
        ${renderNativeDirectStageCard(state, accProvider, acc, true)}
      </div>
    `;
  }
  // Stack v0.5.7 (item 9): mode bottom sheet — the active mode is a pill
  // in the group header; tapping it opens this sheet with the 3 modes +
  // descriptions, and hop buttons when Relay A2A is active. The buttons
  // reuse data-workflow-mode / data-relay-hops (bound in bindEvents).
  if (modal.kind === "group-mode") {
    const gm = modal;
    const g = state.groupChats.find((x) => x.id === gm.groupId);
    if (!g) return "";
    const mode: GroupWorkflowMode = g.workflowMode ?? "parallel";
    const hops = g.maxRelayHops ?? 2;
    const modeBtn = (m: GroupWorkflowMode, label: string, desc: string) => `
      <button class="group-mode-sheet-opt ${mode === m ? "active" : ""}" data-workflow-mode="${m}" type="button">
        <span class="group-mode-sheet-opt-name">${escapeHtml(label)}</span>
        <span class="group-mode-sheet-opt-desc">${escapeHtml(desc)}</span>
      </button>`;
    return `
    <div class="${modalOverlayClass()} group-mode-sheet-overlay" role="dialog" aria-modal="true">
      <div class="modal-card group-mode-sheet">
        <!-- Stack v0.5.26 (W4/D6): drag handle + swipe-down to dismiss
             (bound in bindEvents); Cancel is full-width, see CSS. -->
        <div class="group-mode-sheet-grabber" aria-hidden="true"></div>
        <div class="modal-title">${tHtml("对话模式")}</div>
        ${modeBtn("parallel", t("并行"), formatModeExplainer("parallel"))}
        ${modeBtn("review", t("评审流"), formatModeExplainer("review"))}
        ${modeBtn("a2a_relay", t("A2A接力"), formatModeExplainer("a2a_relay"))}
        ${
          mode === "a2a_relay"
            ? `<div class="group-mode-sheet-hops-label">${tHtml("接力跳数")}</div>
              <div class="workflow-hops-group sheet">
                ${[1, 2, 3, 5, 10, 30, 100]
                  .map(
                    (h) =>
                      `<button class="workflow-hop-btn ${hops === h ? "active" : ""}" data-relay-hops="${h}" type="button">${tHtml(`${h}跳`)}</button>`
                  )
                  .join("")}
              </div>`
            : ""
        }
        ${
          // Stack v0.5.10 (R-1): Review short-circuit toggle + cap note.
          // The toggle also lives in the mobile tools drawer and the
          // desktop group drawer — all three call the same command.
          mode === "review"
            ? `<div class="group-mode-sheet-review">
              <button class="group-mode-sheet-toggle ${g.reviewShortAll ? "active" : ""}" data-review-short-all="1" data-group-id="${escapeHtml(g.id)}" type="button">
                <span class="group-mode-sheet-toggle-label">${escapeHtml(g.reviewShortAll ? `✓ ${t("短消息全体作答")}` : t("短消息全体作答"))}</span>
                <span class="group-mode-sheet-toggle-state">${tHtml(g.reviewShortAll ? "已开启" : "未启用")}</span>
              </button>
              <div class="group-mode-sheet-note">${tHtml("短消息（≤160字）仅首位成员作答；开启后，每条短消息都由全体成员作答。")}</div>
              <div class="group-mode-sheet-note">${tHtml("每轮评审最多 6 位成员参与（首位起草 + 最多 4 位评审 + 定稿）")}</div>
            </div>`
            : ""
        }
        <div class="modal-footer">
          <button id="modal-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
        </div>
      </div>
    </div>
  `;
  }
  // Stack v0.5.11 (item 5): "?" help popup — every group feature in plain
  // language. The 3 mode descriptions reuse formatModeExplainer so the
  // sheet and the popup can never drift apart. Closes with the shared
  // #modal-cancel-btn (bound in bindEvents).
  if (modal.kind === "group-help") {
    const helpItem = (label: string, body: string) => `
      <div class="group-help-item"><strong>${escapeHtml(label)}</strong><span>${escapeHtml(body)}</span></div>`;
    return `
    <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
      <div class="modal-card">
        <div class="modal-title">${tHtml("群功能帮助")}</div>
        <div class="group-help-list">
          ${helpItem(t("并行"), formatModeExplainer("parallel"))}
          ${helpItem(t("评审流"), formatModeExplainer("review"))}
          ${helpItem(t("A2A接力"), formatModeExplainer("a2a_relay"))}
          ${helpItem(t("Leader"), t("Leader：每条消息先由 leader 拆成子任务并点名分工。"))}
          ${helpItem(t("总结人"), t("总结人：可以有多位，轮流汇总每轮回答。"))}
          ${helpItem(t("群静音"), t("群静音：关闭整个群的通知声音与横幅，未读数照常显示。"))}
          ${helpItem(t("成员静音"), t("成员静音：只关闭该成员回复的通知，未读数照常显示。"))}
          ${helpItem(t("右滑回复"), t("右滑回复：向右滑动某位成员的回复，只让该成员回答。"))}
          ${helpItem(t("专属会话"), t("专属会话：每个群都有以群名命名的专属会话，话题互不干扰。"))}
          ${helpItem(t("侧边对话"), t("侧边对话：Muse / Dot 成员在该群的专属对话里回答，话题互不干扰；关闭后在主对话里回答。小豆始终用侧边对话；Hark / Cue 始终用主对话。"))}
          ${helpItem(t("发送文件"), t("发送文件：一次最多 3 个文件，单个文件不超过 50MB；更大的文件请用链接发送，二进制文件不会发给 Cue / Dot / 小豆成员（他们只接收文本文件）。"))}
        </div>
        <div class="modal-footer">
          <button id="modal-cancel-btn" class="btn" type="button">${tHtml("关闭")}</button>
        </div>
      </div>
    </div>
  `;
  }
  return `
    <div class="${modalOverlayClass()}" role="dialog" aria-modal="true">
      <div class="modal-card">
        <div class="modal-title">${tHtml("移除「{0}」", escapeHtml(modal.account.alias))}</div>
        <div class="modal-desc">${tHtml("将关闭该视图并彻底清除本机独立浏览资料（Cookie 与存储）。云端账号及历史对话仍由官方保留。")}</div>
        <div class="modal-footer">
          <button id="modal-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
          <button id="modal-confirm-btn" class="btn danger" type="button">${tHtml("确认移除")}</button>
        </div>
      </div>
    </div>
  `;
}

function renderAccountRowHtml(
  state: ManagerSnapshot,
  acc: AccountRecord,
  idx: number,
  totalCount: number,
  isMobile: boolean,
  canReorder: boolean,
  supportsProxy: boolean,
  supportsCookieCopy: boolean
): string {
  const switchingKey = effectiveSwitchingKey(state);
  const switching = isSameKey(switchingKey, acc);
  const active = !switching && isSameKey(state.activeAccount, acc);
  const avatarText = computeAvatarText(acc);
  const isLoggedOut = acc.authState === "logged_out";
  const pageError = isLoggedOut ? null : findAccountPageError(state, acc);
  const hasPageError = Boolean(pageError);
  const hasDetail = !isLoggedOut && !hasPageError && Boolean(acc.quotaDetail);
  const cookieInfo = isLoggedOut || hasPageError ? null : formatCookieExpiry(acc);

  const quotaState =
    isLoggedOut || hasPageError
      ? { status: "normal" as QuotaStatus, label: "", extraDepleted: false }
      : resolveQuotaState(acc);
  const {
    status: alertStatus,
    label: alertLabel,
    extraDepleted,
  } = quotaState;

  const isMac = navigator.userAgent.includes("Mac");
  const shortcutHint =
    !isMobile && idx < 9
      ? `<span class="shortcut-pill" title="${tHtml("快捷切号")}">${isMac ? "⌘" : "^"}${idx + 1}</span>`
      : "";
  const boundPool = acc.proxyPoolId
    ? (state.proxyPools ?? []).find((p) => p.id === acc.proxyPoolId)
    : undefined;
  const hasConfiguredProxy = Boolean(boundPool || acc.proxyUrl);
  const health = proxyHealthMap.get(proxyHealthKey(acc.providerId, acc.uuid));
  let proxyBadgeHtml = "";
  if (supportsProxy) {
    if (!hasConfiguredProxy) {
      proxyBadgeHtml = `<span class="proxy-status-icon is-system" title="${tHtml("未配置独立代理（使用系统网络）")}">${ICON_PROXY_STATUS}</span>`;
    } else if (!health) {
      const label = boundPool ? t("代理池「{0}」检测中…", boundPool.name) : t("独立代理检测中… ({0})", acc.proxyUrl);
      proxyBadgeHtml = `<span class="proxy-status-icon is-pending" title="${escapeHtml(label)}">${ICON_PROXY_STATUS}</span>`;
    } else if (health.ok) {
      const msText = typeof health.latencyMs === "number" ? `${health.latencyMs}ms` : t("已连通");
      const label = boundPool
        ? `${health.message}`
        : t("代理正常 · {0} ({1})", msText, acc.proxyUrl);
      proxyBadgeHtml = `<span class="proxy-status-icon is-ok" title="${escapeHtml(label)}">${ICON_PROXY_STATUS}</span>`;
    } else {
      const label = boundPool ? health.message : t("代理异常 · {0} ({1})", health.message, acc.proxyUrl);
      proxyBadgeHtml = `<span class="proxy-status-icon is-err" title="${escapeHtml(label)}">${ICON_PROXY_STATUS}</span>`;
    }
  }
  const shortTimezone = acc.timezone ? (acc.timezone.split("/").pop() ?? acc.timezone) : "";
  const timezoneBadgeHtml = acc.timezone
    ? `<span class="proxy-pill tz-pill" title="${tHtml("时区：{0}", escapeHtml(acc.timezone))}">${escapeHtml(shortTimezone)}</span>`
    : "";
  const alertBadgeHtml = switching
    ? `<span class="loading-status-badge">${tHtml("加载中…")}</span>`
    : isLoggedOut
      ? `<span class="auth-status-badge">${tHtml("未登录")}</span>`
      : hasPageError
        ? `<span class="auth-status-badge error">${tHtml("状态异常")}</span>`
        : alertStatus !== "normal"
          ? `<span class="quota-warning-badge ${alertStatus}">${alertLabel}</span>`
          : "";

  let compactSubHtml = "";
  if (switching && !hasDetail && !hasPageError) {
    compactSubHtml = `<div class="account-sub loading-text"><span class="quota-label-text">${tHtml("正在加载…")}</span></div>`;
  } else if (isLoggedOut) {
    const loginHint = active
      ? isMobile
        ? t("登录已失效，点击进入重新登录")
        : t("登录已失效，请在右侧重新登录")
      : acc.autoAlias
        ? t("尚未登录，点击前往登录")
        : t("登录已失效，点击重新登录");
    compactSubHtml = `<div class="account-sub auth-logged-out"><span class="auth-dot-inline"></span><span class="quota-label-text">${loginHint}</span></div>`;
  } else if (hasPageError) {
    compactSubHtml = `<div class="account-sub auth-page-error"><span class="auth-dot-inline error"></span><span class="quota-label-text">${escapeHtml(pageError!)}</span><button class="inline-relogin-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-relogin-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("清理重登")}</button></div>`;
  } else if (!hasDetail) {
    const fallbackLabel = acc.autoAlias
      ? t("登录后自动同步额度")
      : t("正在同步额度明细…");
    const quotaLabel = acc.quotaText ?? fallbackLabel;
    const isEmpty =
      acc.quotaPercent === 0 || Boolean(acc.quotaText?.includes("用尽"));
    const isLow =
      !isEmpty &&
      ((typeof acc.quotaPercent === "number" && acc.quotaPercent <= 20) ||
        Boolean(acc.quotaText?.includes("偏低")));
    const subClass = isEmpty
      ? "account-sub quota-empty"
      : isLow
        ? "account-sub quota-low"
        : "account-sub";
    const barHtml =
      typeof acc.quotaPercent === "number"
        ? `<span class="mini-quota-track"><span class="mini-quota-fill ${isEmpty ? "empty" : isLow ? "low" : ""}" style="width:${Math.max(0, Math.min(100, acc.quotaPercent))}%"></span></span>`
        : "";
    compactSubHtml = `<div class="${subClass}">${barHtml}<span class="quota-label-text">${escapeHtml(quotaLabel)}</span></div>`;
  }

  const rowClass = [
    "account-row",
    hasDetail ? "has-detail" : "",
    active ? "active" : "",
    switching ? "switching" : "",
    isLoggedOut ? "logged-out" : "",
    hasPageError ? "has-page-error" : "",
    alertStatus !== "normal" ? `alert-${alertStatus}` : "",
  ]
    .filter(Boolean)
    .join(" ");

  const avatarClass = [
    "avatar",
    acc.autoAlias ? "pending-identity" : acc.providerId,
  ].join(" ");

  const resolvedAvatarUrl = resolveAccountAvatarUrl(acc);
  const avatarNodeHtml = resolvedAvatarUrl
    ? `<div class="avatar has-photo"><img src="${escapeHtml(resolvedAvatarUrl)}" class="avatar-photo" alt="" draggable="false" /></div>`
    : `<div class="${avatarClass}">${escapeHtml(avatarText)}</div>`;

  const showManualAliasHint =
    !isLoggedOut &&
    !hasPageError &&
    acc.authState === "authenticated" &&
    acc.autoAlias &&
    acc.alias === "已登录账号";

  return `
    <div class="${rowClass}" data-provider-id="${escapeHtml(acc.providerId)}" data-switch-uuid="${escapeHtml(acc.uuid)}" ${!isMobile && canReorder ? `draggable="true"` : ""}>
      <div class="account-header">
        <div class="avatar-wrap">
          ${avatarNodeHtml}
          ${switching ? `<span class="avatar-spinner"></span>` : ""}
          ${active ? `<span class="status-dot ${isLoggedOut ? "offline" : hasPageError ? "error" : ""}"></span>` : ""}
        </div>
        <div class="account-meta">
          <div class="account-alias-row">
            <span class="account-alias" title="${escapeHtml(displayAccountAlias(acc.alias))}">${escapeHtml(displayAccountAlias(acc.alias))}</span>
            ${proxyBadgeHtml}
            ${(acc.providerId === "hark" || acc.providerId === "muse" || acc.providerId === "dot") && acc.lightweightChat ? `<span class="proxy-badge lightweight-pill" title="${tHtml("已开启原生轻量单聊")}">${tHtml("轻量")}</span>` : ""}
            ${shortcutHint}
            ${timezoneBadgeHtml}
            ${alertBadgeHtml}
          </div>
          ${showManualAliasHint ? `<div class="alias-manual-hint"><span>${tHtml("未获取到邮箱")}</span><button class="inline-rename-link" data-provider-id="${escapeHtml(acc.providerId)}" data-rename-uuid="${escapeHtml(acc.uuid)}" type="button">${tHtml("手动改名")}</button></div>` : ""}
          ${compactSubHtml}
          ${!hasDetail && !isLoggedOut && !hasPageError && !switching && cookieInfo ? `<div class="cookie-expiry-line inline ${cookieInfo.tone}" title="${escapeHtml(cookieInfo.tooltip)}"><span class="cookie-expiry-dot"></span><span>${escapeHtml(cookieInfo.shortText)}</span></div>` : ""}
        </div>
        <div class="row-ops">
          ${canReorder ? `
            <div class="reorder-stack">
              <button class="reorder-btn" data-move-uuid="${escapeHtml(acc.uuid)}" data-move-dir="up" title="${tHtml("上移")}" aria-label="${tHtml("上移")}" type="button" ${idx === 0 ? "disabled" : ""}>▲</button>
              <button class="reorder-btn" data-move-uuid="${escapeHtml(acc.uuid)}" data-move-dir="down" title="${tHtml("下移")}" aria-label="${tHtml("下移")}" type="button" ${idx === totalCount - 1 ? "disabled" : ""}>▼</button>
            </div>
          ` : ""}
          ${!isMobile ? `
            <button class="action-icon-btn ${switching ? "spinning" : ""}" data-provider-id="${escapeHtml(acc.providerId)}" data-reload-uuid="${escapeHtml(acc.uuid)}" title="${tHtml("强制刷新页面")}" type="button" ${switching ? "disabled" : ""}>${ICON_REFRESH}</button>
          ` : ""}
          ${(acc.providerId === "hark" || acc.providerId === "muse") && (acc.authState === "authenticated" || acc.lightweightChat) ? `
            <button class="action-icon-btn lightweight-toggle-btn ${acc.lightweightChat ? "active" : ""}" data-provider-id="${escapeHtml(acc.providerId)}" data-toggle-lightweight-uuid="${escapeHtml(acc.uuid)}" data-lightweight-enabled="${acc.lightweightChat ? "1" : "0"}" title="${acc.lightweightChat ? t("当前为原生轻量单聊，点击切回网页端") : t("开启原生轻量单聊（省内存防遮挡）")}" aria-label="${tHtml("切换原生轻量单聊")}" type="button">${ICON_BOLT}</button>
          ` : ""}
          ${supportsCookieCopy ? `
            <button class="action-icon-btn copy-cookie-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-copy-cookie-uuid="${escapeHtml(acc.uuid)}" data-copy-label="${tHtml("复制 Cookie")}" aria-label="${tHtml("复制 Cookie")}" type="button">
              <span class="copy-cookie-icon" aria-hidden="true"></span>
            </button>
          ` : ""}
          <button class="action-icon-btn" data-provider-id="${escapeHtml(acc.providerId)}" data-rename-uuid="${escapeHtml(acc.uuid)}" title="${tHtml("账号设置")}" type="button">${ICON_EDIT}</button>
          <button class="action-icon-btn danger" data-provider-id="${escapeHtml(acc.providerId)}" data-remove-uuid="${escapeHtml(acc.uuid)}" title="${tHtml("从本机移除")}" type="button">${ICON_TRASH}</button>
        </div>
      </div>
      ${!isLoggedOut && !hasPageError && acc.quotaDetail ? renderQuotaDetailPanel(acc.quotaDetail, alertStatus, extraDepleted) : ""}
      ${hasDetail && cookieInfo ? `<div class="cookie-expiry-line ${cookieInfo.tone}" title="${escapeHtml(cookieInfo.tooltip)}"><span class="cookie-expiry-dot"></span><span>${escapeHtml(cookieInfo.shortText)}</span></div>` : ""}
    </div>
  `;
}

function renderConflictsHtml(state: ManagerSnapshot): string {
  return state.conflicts
    .map(
      (c) => `
      <div class="conflict-box">
        <div>${tHtml("检测到 UUID 归属冲突（{0}…），请选择保留归属服务：", escapeHtml(c.uuid.slice(0, 8)))}</div>
        <div class="conflict-actions">
          ${c.providers
            .map(
              (pid) =>
                `<button class="mini-btn" data-resolve-uuid="${escapeHtml(c.uuid)}" data-resolve-provider="${escapeHtml(pid)}" type="button">${tHtml("归属 {0}", escapeHtml(pid.toUpperCase()))}</button>`
            )
            .join("")}
        </div>
      </div>
    `
    )
    .join("");
}

function renderMobileQuickMenu(state: ManagerSnapshot): string {
  if (!mobileQuickMenuOpen) return "";
  const enabledProviders = state.providers.filter((p) => p.enabled);
  return `
    <div id="mobile-quick-backdrop" class="mobile-quick-backdrop"></div>
    <div class="mobile-quick-menu" role="menu">
      <button class="mobile-quick-item" data-quick-action="create-group" type="button">${ICON_GROUP}<span>${tHtml("发起群聊")}</span></button>
      ${enabledProviders
        .map(
          (p) =>
            `<button class="mobile-quick-item" data-quick-add-provider="${escapeHtml(p.id)}" type="button">${renderProviderLogo(p, "mobile-quick-logo")}<span>${tHtml("新增 {0} 账号", escapeHtml(t(p.shortName)))}</span></button>`
        )
        .join("")}
      <button class="mobile-quick-item" data-quick-action="wizard" type="button">${ICON_USER_PLUS}<span>${tHtml("添加账号")}</span></button>
      <button class="mobile-quick-item" data-quick-action="external" type="button">${ICON_USER_PLUS}<span>${tHtml("API / CLI 成员")}</span></button>
      <button class="mobile-quick-item" data-quick-action="sync" type="button">${ICON_SYNC}<span>${tHtml("多端加密同步")}</span></button>
    </div>
  `;
}

function renderMobileMessagesTab(state: ManagerSnapshot): string {
  const conflictsHtml = renderConflictsHtml(state);
  // Stack v0.5.6 (item 2): verification banner for accounts whose session
  // the silent cold-start check found dead. Tapping opens the account
  // (same jump as member avatars); × dismisses it for this session.
  const verifyBannerHtml = state.accounts
    .filter((a) => a.authState === "logged_out" && !dismissedVerifyBannerUuids.has(a.uuid))
    .map((a) => {
      const label = a.alias || a.providerId;
      return `<div class="verify-banner" data-jump-provider="${escapeHtml(a.providerId)}" data-jump-uuid="${escapeHtml(a.uuid)}" role="button">
        <span class="verify-banner-text">${escapeHtml(t("账号 {0} 需要验证，点击打开").replace("{0}", label))}</span>
        <button class="verify-banner-dismiss" data-dismiss-verify-uuid="${escapeHtml(a.uuid)}" type="button" aria-label="${tHtml("关闭")}">✕</button>
      </div>`;
    })
    .join("");
  const q = mobileMessagesQuery.trim().toLowerCase();
  const effectiveFilter = resolveEffectiveChatFilter(buildChatPlatformFilterPills(state));
  const providerMap = new Map(state.providers.map((p) => [p.id, p]));
  const directChatMap = new Map(
    (state.cueDirectChats ?? []).map((c) => [`${c.providerId ?? "cue"}:${c.accountUuid}`, c])
  );

  type ImEntry = {
    id: string;
    pinned: boolean;
    sortMs: number;
    rank: number;
    html: string;
  };
  const entries: ImEntry[] = [];

  if (effectiveFilter === "all" || effectiveFilter === "group") {
    for (const g of state.groupChats) {
    const memberNames = g.members
      .map((m) => resolveMemberMeta(state, m).alias)
      .filter(Boolean)
      .join(" ");
    if (
      q &&
      !g.name.toLowerCase().includes(q) &&
      !memberNames.toLowerCase().includes(q)
    ) {
      continue;
    }
    const active = state.activeGroupId === g.id && viewMode === "groups";
    const hasNeedsAuth = groupHasNeedsAuth(g);
    const isStreaming = g.messages.some(
      (m) =>
        m.status === "queued" ||
        m.status === "sending" ||
        m.status === "streaming" ||
        m.status === "conn_down"
    );
    const lastMsg = g.messages[g.messages.length - 1];
    const lastSenderName = lastMsg ? resolveGroupMessageSenderName(state, lastMsg) : "";
    const preview = lastMsg
      ? lastMsg.status === "needs_auth"
        ? t("[待授权] {0}", lastSenderName)
        : lastMsg.role === "user"
          ? t("我: {0}", lastMsg.content)
          : lastMsg.status === "queued"
            ? t("{0}: 排队等待回复…", lastSenderName)
            : lastMsg.content
              ? `${lastSenderName}: ${lastMsg.content}`
              : lastMsg.media && lastMsg.media.length > 0
                ? t("{0}: [附件 {1}]", lastSenderName, lastMsg.media.length)
                : t("{0} 正在回复…", lastSenderName)
      : t("{0} 位成员 · 点击开始群聊", g.members.length);
    const timeText = lastMsg ? formatShortTime(lastMsg.createdAtMs) : "";
    const unread = getUnreadCount(unreadKeyForGroup(g.id));

    const groupPinId = `group:${g.id}`;
    const groupPinned = desktopPinnedIds.has(groupPinId);
    entries.push({
      id: groupPinId,
      pinned: groupPinned,
      sortMs: lastMsg?.createdAtMs ?? g.createdAtMs,
      rank: lastMsg ? 0 : 1,
      html: `
        <div class="wx-chat-row wx-mob-chat-row ${active ? "active" : ""} ${groupPinned ? "pinned" : ""}" data-select-group-id="${escapeHtml(g.id)}">
          <div class="wx-chat-avatar wx-group-avatar-wrap">
            ${renderGroupAvatarGrid(state, g)}
            ${unread > 0 ? renderUnreadBadgeHtml(unread) : hasNeedsAuth ? `<span class="wx-presence-dot offline" title="${tHtml("部分成员需重新认证")}">!</span>` : ""}
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(g.name)}</span>
              ${g.muted ? `<span class="wx-mute-icon" title="${tHtml("已静音")}">${ICON_MUTE}</span>` : ""}
              <span class="wx-brand-tag group">${tHtml("群({0})", g.members.length)}</span>
              ${isStreaming ? `<span class="loading-status-badge">${tHtml("回复中")}</span>` : ""}
              ${timeText ? `<span class="wx-chat-time">${escapeHtml(timeText)}</span>` : ""}
              <button class="wx-mob-pin-btn ${groupPinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(groupPinId)}" title="${groupPinned ? t("取消置顶") : t("置顶会话")}" type="button" aria-label="${groupPinned ? t("取消置顶") : t("置顶会话")}">${ICON_PIN}</button>
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview ${hasNeedsAuth ? "warn" : ""}">${escapeHtml(preview)}</span>
            </div>
          </div>
        </div>
      `,
    });
  }
  }

  for (const acc of state.accounts) {
    if (effectiveFilter !== "all" && effectiveFilter !== acc.providerId) continue;
    const prov = providerMap.get(acc.providerId);
    if (!prov || !prov.enabled) continue;
    if (
      q &&
      !acc.alias.toLowerCase().includes(q) &&
      !prov.name.toLowerCase().includes(q) &&
      !prov.shortName.toLowerCase().includes(q) &&
      !(acc.quotaText ?? "").toLowerCase().includes(q)
    ) {
      continue;
    }
    const directChat = directChatMap.get(`${acc.providerId}:${acc.uuid}`);
    const lastMsg = directChat?.messages[directChat.messages.length - 1];
    const active = viewMode === "provider" && isSameKey(state.activeAccount, acc);
    const switching = isSameKey(effectiveSwitchingKey(state), acc);
    const lightweight = usesNativeDirectStage(acc);
    const presence = resolveAccountPresence(state, acc);
    const quotaState = resolveQuotaState(acc);
    const pageError = findAccountPageError(state, acc);
    const isAlertSub = presence.state === "offline" || presence.state === "limited";
    const sidebarQuota = buildSidebarQuotaSummary(acc, presence, quotaState);
    let preview = lightweight ? t("⚡ 轻量原生对话") : t("网页隔离会话");
    if (presence.state === "offline") {
      preview = pageError || t("登录态失效，请重登");
    } else if (presence.state === "limited" && !lastMsg) {
      preview = t("已限额{0}", presence.resetText ? ` · ${presence.resetText}` : "");
    } else if (lastMsg) {
      preview =
        lastMsg.role === "user"
          ? t("我: {0}", lastMsg.content)
          : lastMsg.content.trim() ||
            (lastMsg.media && lastMsg.media.length > 0
              ? t("[附件 {0}]", lastMsg.media.length)
              : lastMsg.status === "error"
                ? t("[失败] {0}", lastMsg.error ?? t("发送失败"))
                : t("正在回复…"));
    } else if (!sidebarQuota && acc.quotaText) {
      preview = acc.quotaText;
    } else if (sidebarQuota) {
      preview = lightweight ? t("点击开始对话") : t("点击打开会话");
    }

    const timeText = lastMsg ? formatShortTime(lastMsg.createdAtMs) : "";
    const unread = getUnreadCount(unreadKeyForAccount(acc.providerId, acc.uuid));

    const accPinId = `acc:${acc.providerId}:${acc.uuid}`;
    const accPinned = desktopPinnedIds.has(accPinId);
    entries.push({
      id: accPinId,
      pinned: accPinned,
      sortMs: lastMsg?.createdAtMs ?? acc.createdAtMs,
      rank: lastMsg ? 0 : 2,
      html: `
        <div class="wx-chat-row wx-mob-chat-row ${active ? "active" : ""} ${switching ? "switching" : ""} ${accPinned ? "pinned" : ""} ${presence.state === "limited" ? "is-limited" : ""}" data-provider-id="${escapeHtml(acc.providerId)}" data-switch-uuid="${escapeHtml(acc.uuid)}">
          <div class="wx-chat-avatar ${isAlertSub ? "warn" : ""}">
            ${(() => {
              const av = resolveAccountAvatarUrl(acc);
              return av ? `<img src="${escapeHtml(av)}" alt="" class="wx-avatar-img" draggable="false" />` : `<span>${escapeHtml(computeAvatarText(acc))}</span>`;
            })()}
            <span class="wx-micro-badge">${renderProviderLogo(prov, "wx-micro-logo")}</span>
            ${unread > 0 ? renderUnreadBadgeHtml(unread) : renderPresencePip(presence)}
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(displayAccountAlias(acc.alias))}</span>
              <span class="wx-brand-tag ${lightweight ? "proto" : "web"}">${escapeHtml(t(prov.shortName))}${lightweight ? t(" ⚡协议") : t(" · 网页")}</span>
              ${timeText ? `<span class="wx-chat-time">${escapeHtml(timeText)}</span>` : ""}
              <button class="wx-mob-pin-btn ${accPinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(accPinId)}" title="${accPinned ? t("取消置顶") : t("置顶会话")}" type="button" aria-label="${accPinned ? t("取消置顶") : t("置顶会话")}">${ICON_PIN}</button>
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview ${presence.state === "limited" ? "limited" : isAlertSub ? "warn" : ""}">${escapeHtml(preview)}</span>
            </div>
            ${renderSidebarQuotaStrip(acc, sidebarQuota)}
          </div>
        </div>
      `,
    });
  }

  for (const ext of state.externalAgents ?? []) {
    if (effectiveFilter !== "all" && effectiveFilter !== "external") continue;
    const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
    if (
      q &&
      !ext.name.toLowerCase().includes(q) &&
      !(ext.model ?? "").toLowerCase().includes(q) &&
      !(ext.command ?? "").toLowerCase().includes(q)
    ) {
      continue;
    }
    const directChat = directChatMap.get(`${pid}:${ext.id}`);
    const lastMsg = directChat?.messages[directChat.messages.length - 1];
    const preview = lastMsg
      ? lastMsg.role === "user"
        ? t("我: {0}", lastMsg.content)
        : lastMsg.content.trim() ||
          (lastMsg.status === "error" ? t("[失败] {0}", lastMsg.error ?? t("发送失败")) : t("正在回复…"))
      : ext.kind === "openai_api"
        ? ext.model || ext.baseUrl || "OpenAI API"
        : `${ext.command} ${ext.args.join(" ")}`.trim() || t("本地 CLI");
    const timeText = lastMsg ? formatShortTime(lastMsg.createdAtMs) : "";

    const extPinId = `ext:${ext.id}`;
    const extPinned = desktopPinnedIds.has(extPinId);
    entries.push({
      id: extPinId,
      pinned: extPinned,
      sortMs: lastMsg?.createdAtMs ?? ext.createdAtMs,
      rank: lastMsg ? 0 : 3,
      html: `
        <div class="wx-chat-row wx-mob-chat-row ${extPinned ? "pinned" : ""}" data-mobile-ext-chat-id="${escapeHtml(ext.id)}">
          <div class="wx-chat-avatar wx-ext-avatar">
            <span>${escapeHtml(Array.from(ext.name.trim())[0] || "A")}</span>
          </div>
          <div class="wx-chat-body">
            <div class="wx-chat-top">
              <span class="wx-chat-name">${escapeHtml(ext.name)}</span>
              <span class="wx-brand-tag ext">${ext.kind === "openai_api" ? "API" : "CLI"}</span>
              ${timeText ? `<span class="wx-chat-time">${escapeHtml(timeText)}</span>` : ""}
              <button class="wx-mob-pin-btn ${extPinned ? "pinned" : ""}" data-desktop-pin-id="${escapeHtml(extPinId)}" title="${extPinned ? t("取消置顶") : t("置顶会话")}" type="button" aria-label="${extPinned ? t("取消置顶") : t("置顶会话")}">${ICON_PIN}</button>
            </div>
            <div class="wx-chat-sub">
              <span class="wx-chat-preview">${escapeHtml(preview)}</span>
            </div>
          </div>
        </div>
      `,
    });
  }

  entries.sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
    if (a.rank !== b.rank) return a.rank - b.rank;
    if (a.rank === 0) return b.sortMs - a.sortMs;
    return 0;
  });

  const mobSearchHits = q
    ? searchAllMessages(state, mobileMessagesQuery).filter((h) =>
        matchesChatFilterForHit(h, effectiveFilter)
      )
    : [];
  const mobHitsHtml =
    mobSearchHits.length > 0
      ? `
        <div class="wx-search-hits-section">
          <div class="wx-search-hits-title">${tHtml("聊天记录 ({0})", mobSearchHits.length)}</div>
          ${mobSearchHits
            .map((h) => {
              const attrs =
                h.kind === "group"
                  ? `data-jump-hit-group="${escapeHtml(h.groupId!)}" data-jump-msg-id="${escapeHtml(h.msgId)}"`
                  : `data-jump-hit-provider="${escapeHtml(h.providerId!)}" data-jump-hit-uuid="${escapeHtml(h.accountUuid!)}" data-jump-hit-topic="${escapeHtml(h.topicId ?? "")}" data-jump-msg-id="${escapeHtml(h.msgId)}"`;
              return `
                <button class="wx-search-hit-row" ${attrs} type="button">
                  <div class="wx-search-hit-top">
                    <span class="wx-search-hit-name">${escapeHtml(h.title)}</span>
                    <span class="wx-brand-tag">${escapeHtml(h.badge)}</span>
                    <span class="wx-chat-time">${escapeHtml(formatShortTime(h.createdAtMs))}</span>
                  </div>
                  <div class="wx-search-hit-snippet">${escapeHtml(h.snippet)}</div>
                </button>
              `;
            })
            .join("")}
        </div>
      `
      : "";

  const bodyHtml =
    entries.length === 0 && mobSearchHits.length === 0
      ? effectiveFilter !== "all"
        ? (() => {
            const filterProv = providerMap.get(effectiveFilter);
            return `
        <div class="empty-list">
          <div class="empty-icon-circle">${ICON_GROUP}</div>
          <div>${tHtml("当前分类下暂无匹配会话")}</div>
          <div>${q ? t("尝试切换为全部或更换关键词") : t("点击下方按钮切回全部会话")}</div>
          <div class="im-empty-actions">
            ${filterProv && filterProv.enabled ? `<button class="btn primary" data-quick-add-provider="${escapeHtml(filterProv.id)}" type="button">${tHtml("新增 {0} 账号", escapeHtml(t(filterProv.shortName)))}</button>` : ""}
            <button class="btn ${filterProv && filterProv.enabled ? "" : "primary"}" data-chat-filter="all" type="button">${tHtml("查看全部会话")}</button>
          </div>
        </div>
      `;
          })()
        : `
        <div class="empty-list">
          <div class="empty-icon-circle">${ICON_GROUP}</div>
          <div>${q ? t("未找到匹配的对话或聊天记录") : t("暂无对话与账号")}</div>
          <div>${q ? t("换个关键词试试") : t("点击右上角 + 新增 AI 账号或发起多账号群聊")}</div>
          <div class="im-empty-actions">
            <button id="mobile-goto-contacts-btn" class="btn" type="button">${tHtml("前往联系人")}</button>
            <button id="create-group-btn" class="btn primary" type="button">${tHtml("+ 发起群聊")}</button>
          </div>
        </div>
      `
      : `<div class="im-chat-list wx-mob-chat-list">${entries.map((e) => e.html).join("")}${mobHitsHtml}</div>`;

  return `
    <div class="mobile-im-header wx-mob-header">
      <div class="mobile-im-title">Stack</div>
      <div class="mobile-im-header-actions">
        ${totalUnreadCount() > 0 ? `<button id="mobile-mark-all-read-btn" class="ghost-icon-btn mobile-plus-btn" type="button" title="${tHtml("全部标为已读")}" aria-label="${tHtml("全部标为已读")}">${ICON_CHECK_ALL}</button>` : ""}
        <button id="mobile-quick-menu-btn" class="ghost-icon-btn mobile-plus-btn" type="button" title="${tHtml("快捷菜单")}" aria-label="${tHtml("快捷菜单")}">${ICON_PLUS}</button>
      </div>
      ${renderMobileQuickMenu(state)}
    </div>
    <div class="mobile-search-bar wx-mob-search-bar">
      <span class="mobile-search-icon">${ICON_SEARCH}</span>
      <input id="mobile-messages-search" class="mobile-search-input" type="search" placeholder="${tHtml("搜索对话、账号或群聊")}" value="${escapeHtml(mobileMessagesQuery)}" />
      ${mobileMessagesQuery ? `<button id="mobile-messages-search-clear" class="mini-link-btn" type="button">${tHtml("清空")}</button>` : ""}
    </div>
    ${renderChatPlatformFilterBar(state, "mobile")}
    <div class="mobile-quick-tasks">
      <span class="mobile-quick-tasks-label">${tHtml("快捷任务：")}</span>
      ${QUICK_TASKS.map(
        (q) => `<button class="mobile-quick-task-chip" type="button" data-quick-task="${q.id}">${tHtml(q.label)}</button>`
      ).join("")}
    </div>
    ${conflictsHtml}
    ${verifyBannerHtml}
    <div class="ptr-indicator ${ptrRefreshing ? "refreshing" : ""}">
      ${ptrRefreshing
        ? `<span class="ptr-spinner"></span><span>${tHtml("正在同步额度…")}</span>`
        : `<span>${tHtml("继续下拉刷新")}</span>`}
    </div>
    <div class="mobile-im-scroll">${bodyHtml}</div>
  `;
}

function renderMobileContactsTab(state: ManagerSnapshot): string {
  const conflictsHtml = renderConflictsHtml(state);
  const query = mobileContactQuery.trim().toLowerCase();
  const forceExpand = query.length > 0;
  const enabledProviders = state.providers.filter((p) => p.enabled);

  const filteredGroups = query
    ? state.groupChats.filter((g) => g.name.toLowerCase().includes(query))
    : state.groupChats;
  const groupsCollapsed = !forceExpand && mobileCollapsedGroups.has("groups");
  const groupsHtml = `
    <div class="qq-section">
      <div class="qq-section-head" data-toggle-qq-group="groups">
        <span class="qq-chevron ${groupsCollapsed ? "collapsed" : ""}">▾</span>
        <span class="qq-section-icon">${ICON_GROUP}</span>
        <span class="qq-section-title">${tHtml("我的群聊")}</span>
        <span class="qq-section-count">${filteredGroups.length}</span>
        <button id="create-group-btn" class="qq-head-add-btn" type="button" title="${tHtml("创建群聊")}" aria-label="${tHtml("创建群聊")}">${ICON_PLUS}</button>
      </div>
      ${
        groupsCollapsed
          ? ""
          : `<div class="qq-section-body">
              ${
                filteredGroups.length === 0
                  ? `<div class="qq-empty-hint">${query ? t("无匹配群聊") : t("暂无群聊，点击右侧 + 创建")}</div>`
                  : filteredGroups
                      .map((g) => {
                        const active = state.activeGroupId === g.id;
                        const hasNeedsAuth = groupHasNeedsAuth(g);
                        const avatarStack = g.members
                          .slice(0, 3)
                          .map((m) => {
                            const meta = resolveMemberMeta(state, m);
                            return renderMemberAvatarNode(
                              state,
                              meta.acc,
                              meta.alias || t("成员"),
                              "group-mini-avatar",
                              meta.ext?.kind
                            );
                          })
                          .join("");
                        return `
                          <div class="group-row qq-group-item ${active ? "active" : ""}" data-select-group-id="${escapeHtml(g.id)}">
                            <div class="group-avatar-stack">
                              ${avatarStack || `<div class="avatar custom group-mini-avatar">${tHtml("群")}</div>`}
                            </div>
                            <div class="group-row-meta">
                              <div class="group-row-top">
                                <span class="account-alias">${escapeHtml(g.name)}</span>
                                <span class="group-count-pill">${tHtml("{0}人", g.members.length)}</span>
                                ${hasNeedsAuth ? `<span class="quota-warning-badge low">${tHtml("待授权")}</span>` : ""}
                              </div>
                            </div>
                            <div class="row-ops">
                              <button class="action-icon-btn" data-edit-group-id="${escapeHtml(g.id)}" title="${tHtml("编辑群成员与名称")}" type="button">${ICON_EDIT}</button>
                              <button class="action-icon-btn danger" data-delete-group-id="${escapeHtml(g.id)}" title="${tHtml("删除群聊")}" type="button">${ICON_TRASH}</button>
                            </div>
                          </div>
                        `;
                      })
                      .join("")
              }
            </div>`
      }
    </div>
  `;

  const providerSectionsHtml = enabledProviders
    .map((p) => {
      const groupKey = `provider:${p.id}`;
      const allProviderAccs = state.accounts.filter((a) => a.providerId === p.id);
      const filteredAccs = query
        ? allProviderAccs.filter(
            (a) =>
              a.alias.toLowerCase().includes(query) ||
              (a.quotaText ?? "").toLowerCase().includes(query)
          )
        : allProviderAccs;
      if (query && filteredAccs.length === 0) return "";
      const collapsed = !forceExpand && mobileCollapsedGroups.has(groupKey);
      const authedCount = allProviderAccs.filter((a) => a.authState === "authenticated").length;
      const countText =
        allProviderAccs.length > 0 ? `${authedCount}/${allProviderAccs.length}` : "0";
      return `
        <div class="qq-section">
          <div class="qq-section-head" data-toggle-qq-group="${escapeHtml(groupKey)}">
            <span class="qq-chevron ${collapsed ? "collapsed" : ""}">▾</span>
            <span class="qq-section-logo">${renderProviderLogo(p, "qq-logo-img")}</span>
            <span class="qq-section-title">${escapeHtml(p.name)}</span>
            <span class="qq-section-count">${countText}</span>
            ${p.isCustom ? `<button class="qq-head-add-btn" data-delete-custom-provider="${escapeHtml(p.id)}" type="button" title="${tHtml("删除自定义站点")}">${ICON_TRASH}</button>` : ""}
            <button class="qq-head-add-btn" data-quick-add-provider="${escapeHtml(p.id)}" type="button" title="${tHtml("新增 {0} 账号", escapeHtml(t(p.shortName)))}" aria-label="${tHtml("新增账号")}">${ICON_PLUS}</button>
          </div>
          ${
            collapsed
              ? ""
              : `<div class="qq-section-body">
                  ${
                    filteredAccs.length === 0
                      ? `<div class="qq-empty-hint">${tHtml("暂无账号，点击右侧 + 新增")}</div>`
                      : filteredAccs
                          .map((acc, idx) =>
                            renderAccountRowHtml(
                              state,
                              acc,
                              idx,
                              filteredAccs.length,
                              true,
                              false,
                              false,
                              false
                            )
                          )
                          .join("")
                  }
                </div>`
          }
        </div>
      `;
    })
    .join("");

  const extAgents = state.externalAgents ?? [];
  const filteredExts = query
    ? extAgents.filter(
        (e) =>
          e.name.toLowerCase().includes(query) ||
          (e.model ?? "").toLowerCase().includes(query)
      )
    : extAgents;
  const extCollapsed = !forceExpand && mobileCollapsedGroups.has("external");
  const extSectionHtml =
    query && filteredExts.length === 0
      ? ""
      : `
        <div class="qq-section">
          <div class="qq-section-head" data-toggle-qq-group="external">
            <span class="qq-chevron ${extCollapsed ? "collapsed" : ""}">▾</span>
            <span class="qq-section-icon">${ICON_USER_PLUS}</span>
            <span class="qq-section-title">${tHtml("API / CLI 成员")}</span>
            <span class="qq-section-count">${filteredExts.length}</span>
            <button id="manage-external-agents-btn" class="qq-head-manage-btn" type="button">${tHtml("管理")}</button>
          </div>
          ${
            extCollapsed
              ? ""
              : `<div class="qq-section-body">
                  ${
                    filteredExts.length === 0
                      ? `<div class="qq-empty-hint">${tHtml("暂无外部成员，点击「管理」添加 OpenAI API")}</div>`
                      : filteredExts
                          .map(
                            (ext) => `
                            <div class="im-chat-row qq-ext-item" data-mobile-ext-chat-id="${escapeHtml(ext.id)}">
                              <div class="avatar-wrap">${renderMemberAvatarNode(state, undefined, ext.name, "", ext.kind)}</div>
                              <div class="im-chat-main">
                                <div class="im-chat-top">
                                  <span class="im-chat-name">${escapeHtml(ext.name)}</span>
                                  <span class="group-count-pill">${ext.kind === "openai_api" ? "API" : "CLI"}</span>
                                </div>
                                <div class="im-chat-preview">${escapeHtml(ext.kind === "openai_api" ? `${ext.model} · ${ext.baseUrl}` : `${ext.command} ${ext.args.join(" ")}`.trim())}</div>
                              </div>
                            </div>
                          `
                          )
                          .join("")
                  }
                </div>`
          }
        </div>
      `;

  return `
    <div class="mobile-im-header wx-mob-header">
      <div class="mobile-im-title">${tHtml("联系人")}</div>
      <div class="mobile-im-header-actions">
        <button id="mobile-contacts-refresh-btn" class="ghost-icon-btn mobile-plus-btn ${contactsRefreshing ? "spinning" : ""}" type="button" title="${tHtml("刷额度")}" aria-label="${tHtml("刷额度")}" ${contactsRefreshing ? "disabled" : ""}>${ICON_REFRESH}</button>
        <button id="mobile-quick-menu-btn" class="ghost-icon-btn mobile-plus-btn" type="button" title="${tHtml("快捷菜单")}" aria-label="${tHtml("快捷菜单")}">${ICON_PLUS}</button>
      </div>
      ${renderMobileQuickMenu(state)}
    </div>
    <div class="mobile-search-bar wx-mob-search-bar">
      <span class="mobile-search-icon">${ICON_SEARCH}</span>
      <input id="mobile-contact-search" class="mobile-search-input" type="search" placeholder="${tHtml("搜索账号或群聊")}" value="${escapeHtml(mobileContactQuery)}" />
      ${mobileContactQuery ? `<button id="mobile-contact-search-clear" class="mini-link-btn" type="button">${tHtml("清空")}</button>` : ""}
    </div>
    ${conflictsHtml}
    <div class="mobile-im-scroll">
      <div class="qq-group-list">
        ${groupsHtml}
        ${providerSectionsHtml}
        ${extSectionHtml}
      </div>
    </div>
  `;
}

function renderMobileMeTab(state: ManagerSnapshot): string {
  const hasUpdate = Boolean(updateState.result?.hasUpdate);
  const supportsPool = supportsAccountProxy(state.platform);
  const poolCount = (state.proxyPools ?? []).length;
  const extCount = (state.externalAgents ?? []).length;

  return `
    <div class="mobile-im-header wx-mob-header">
      <div class="mobile-im-title">${tHtml("我")}</div>
    </div>
    <div class="mobile-im-scroll">
      <div class="me-scroll-content">
        <div class="me-profile-card">
          ${/* Stack v0.5.30 (D11): Me header logo is the transparent
               app icon (public/stack-chibi-transparent.png, copied to
               dist by Vite like /logos/*.png) — NOT the generic-person
               SVG. Only this call site changes; the desktop brand rail
               still uses renderAppLogoSvg("wx-rail-brand-img"). */
            `<img class="me-profile-logo" src="/stack-chibi-transparent.png" alt="Stack" />`}
          <div class="me-profile-meta">
            <div class="me-profile-name">Stack</div>
            <div class="me-profile-sub">${tHtml("{0} 个账号 · {1} 个群聊 · {2} 个 API/CLI", state.accounts.length, state.groupChats.length, extCount)}</div>
          </div>
        </div>

        ${renderMeReminders(state)}

        ${renderStoreLoadFailedBanner()}

        <div class="me-section-title">${tHtml("账号与协作")}</div>
        <div class="me-section">
          <button id="open-wizard-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_USER_PLUS}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("添加账号")}</span>
              <span class="me-cell-sub">${tHtml("分步向导：Muse、API / CLI 等")}</span>
            </span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="open-dashboard-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_DASHBOARD}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("额度与登录态看板")}</span>
              <span class="me-cell-sub">${tHtml("剩余额度、Cookie 有效期总览与一键切换")}</span>
            </span>
            ${collectDashboardAlertItems(state).length > 0 ? `<span class="me-update-badge">${tHtml("{0} 提醒", collectDashboardAlertItems(state).length)}</span>` : ""}
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="open-custom-provider-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_PLUS}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("自定义隔离网页站点")}</span>
              <span class="me-cell-sub">${tHtml("添加 ChatGPT / Claude / Gemini 或任意 AI 网站")}</span>
            </span>
            <span class="me-cell-val">${(state.customProviders ?? []).length}</span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="open-prompt-templates-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_TEMPLATE}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("Prompt 快捷指令模板")}</span>
              <span class="me-cell-sub">${tHtml("在对话输入 / 快速调用常用提示词")}</span>
            </span>
            <span class="me-cell-val">${(state.promptTemplates ?? []).length}</span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="sync-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_SYNC}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("多端加密同步")}</span>
              <span class="me-cell-sub">${tHtml("局域网 / WebDAV / 文件导入导出")}</span>
            </span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="manage-external-agents-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_USER_PLUS}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("API / CLI 外部成员")}</span>
              <span class="me-cell-sub">${tHtml("OpenAI 兼容接口成员管理")}</span>
            </span>
            <span class="me-cell-val">${extCount}</span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="create-group-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_GROUP}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("发起多账号群聊")}</span>
              <span class="me-cell-sub">${tHtml("多模型并行 / 评审 / A2A 接力")}</span>
            </span>
            <span class="me-cell-arrow">›</span>
          </button>
          ${
            supportsPool
              ? `
                <button id="proxy-pool-btn" class="me-cell" type="button">
                  <span class="me-cell-icon">${ICON_PROXY_STATUS}</span>
                  <span class="me-cell-main">
                    <span class="me-cell-label">${tHtml("代理池管理")}</span>
                    <span class="me-cell-sub">${tHtml("为协议请求与账号分配代理池")}</span>
                  </span>
                  <span class="me-cell-val">${poolCount}</span>
                  <span class="me-cell-arrow">›</span>
                </button>
              `
              : ""
          }
        </div>

        <div class="me-section-title">${tHtml("偏好与系统")}</div>
        <div class="me-section">
          <button id="settings-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_SETTINGS}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("应用设置")}</span>
              <span class="me-cell-sub">${supportsPool ? t("自动审批 · 协议直连 · 代理池") : t("自动审批 · 协议直连")}</span>
            </span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="theme-toggle-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${themeIcon(themeMode)}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("外观主题")}</span>
            </span>
            <span class="me-cell-val">${themeLabel(themeMode)}</span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="check-update-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_UPDATE}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("检查更新")}</span>
            </span>
            ${hasUpdate ? `<span class="me-update-badge">v${escapeHtml(updateState.result!.latestVersion)}</span>` : ""}
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="community-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_COMMUNITY}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("AI 交流群")}</span>
              <span class="me-cell-sub">${tHtml("QQ 群 1134249277 · 微信群 · Telegram 群")}</span>
            </span>
            <span class="me-cell-arrow">›</span>
          </button>
          <button id="toggle-auto-update-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_UPDATE}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("自动检查更新")}</span>
              <span class="me-cell-sub">${tHtml("启动与使用中定期检查新版本")}</span>
            </span>
            <span class="me-cell-val">${isAutoUpdateCheckEnabled() ? t("已开启") : t("已关闭")}</span>
            <span class="me-cell-arrow">›</span>
          </button>
        </div>
        <div class="me-section-title">${tHtml("诊断")}</div>
        <div class="me-section">
          <button id="diag-log-toggle-btn" class="me-cell" type="button">
            <span class="me-cell-icon">${ICON_SETTINGS}</span>
            <span class="me-cell-main">
              <span class="me-cell-label">${tHtml("日志诊断")}</span>
              <span class="me-cell-sub">${tHtml("查看日志，复制后发给开发者")}</span>
            </span>
            <span class="me-cell-arrow">${diagLogOpen ? "▾" : "›"}</span>
          </button>
          ${diagLogOpen
            ? `<div class="diag-log-box ${diagLogExpanded ? "is-expanded" : ""}">
              <div class="diag-log-actions">
                <button id="diag-log-refresh-btn" class="btn" type="button" ${diagLogBusy ? "disabled" : ""}>${tHtml("刷新")}</button>
                <button id="diag-log-copy-btn" class="btn" type="button" ${!diagLogLines?.length ? "disabled" : ""}>${tHtml("复制")}</button>
                <button id="diag-log-download-btn" class="btn" type="button" ${!diagLogLines?.length ? "disabled" : ""}>${tHtml("下载 .txt")}</button>
                <button id="diag-log-expand-btn" class="btn" type="button">${tHtml("全屏查看")}</button>
                <button id="diag-log-clear-btn" class="btn" type="button" ${!diagLogLines?.length ? "disabled" : ""}>${tHtml("清空")}</button>
              </div>
              <input id="diag-log-filter-input" class="diag-log-filter" type="search" placeholder="${tHtml("搜索日志…")}" value="${escapeHtml(diagLogFilter)}" aria-label="${tHtml("搜索日志…")}" />
              <pre class="diag-log-pre">${escapeHtml(diagLogVisibleText())}</pre>
            </div>`
            : ""}
        </div>
        <div class="me-version-footer">Stack · v${__STACK_VERSION__}</div>
      </div>
    </div>
  `;
}

function renderDownloadToast(): string {
  if (!downloadToast) return "";
  const isStarted = downloadToast.status === "started";
  const isDone = downloadToast.status === "completed";
  const isFail = downloadToast.status === "failed";
  const label = isStarted
    ? t("正在下载：{0}", downloadToast.filename)
    : isDone
      ? t("下载完成：{0}", downloadToast.filename)
      : t("下载失败：{0}{1}", downloadToast.filename, downloadToast.error ? `（${downloadToast.error}）` : "");
  return `
    <div id="download-toast" class="download-toast ${isFail ? "error" : isDone ? "success" : ""}" role="status" aria-live="polite">
      <span class="download-toast-text" title="${escapeHtml(label)}">${escapeHtml(label)}</span>
      ${isDone ? `<button id="download-reveal-btn" class="download-toast-action" data-download-id="${downloadToast.id}" type="button">${tHtml("在文件夹中显示")}</button>` : ""}
      <button id="download-close-btn" class="download-toast-close" type="button" aria-label="${tHtml("关闭下载提示")}">✕</button>
    </div>
  `;
}

function usesNativeDirectStage(acc: AccountRecord | undefined): boolean {
  if (!acc) return false;
  if (acc.providerId === "xiaodou" || acc.providerId === "dot") return true;
  if (acc.authState !== "authenticated") return false;
  return (
    acc.providerId === "cue" ||
    ((acc.providerId === "hark" || acc.providerId === "muse") && Boolean(acc.lightweightChat))
  );
}

type DirectShellConfig = {
  providerId: ProviderId;
  uuid: string;
  displayName: string;
  avatarHtml: string;
  badgeHtml: string;
  subHtml: string;
  presenceDotHtml?: string;
  modeSegHtml?: string;
  quotaPillHtml?: string;
  limitBannerHtml?: string;
  cueAgentBarHtml?: string;
  extraHeaderActionsHtml: string;
  drawerHtml?: string;
  emptyTitle: string;
  emptyDesc: string;
  isModal: boolean;
  canSwitchWebView: boolean;
  logoutBtnHtml?: string;
};

async function copyTextWithFlash(text: string, btn: HTMLElement | null, doneLabel = t("已复制")): Promise<void> {
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    if (btn) {
      const prev = btn.textContent;
      btn.textContent = doneLabel;
      setTimeout(() => {
        if (btn.isConnected && prev !== null) {
          btn.textContent = prev;
        }
      }, 1200);
    }
  } catch {
    // ignore clipboard failures in restricted views
  }
}

/**
 * Stack v0.5.13 (P0-2): render the in-app diagnostic log for display /
 * copy. Stored lines are `<unix_ms>|<text>`; the timestamp becomes a
 * local time prefix. Exported text uses the same format so the user can
 * paste the whole log back to the developer.
 */
function formatDiagLogLines(lines: string[]): string {
  return lines
    .map((raw) => {
      const sep = raw.indexOf("|");
      if (sep < 0) return raw;
      const ts = Number(raw.slice(0, sep));
      const time = Number.isFinite(ts) && ts > 0 ? new Date(ts).toLocaleTimeString() : "";
      return time ? `${time} ${raw.slice(sep + 1)}` : raw.slice(sep + 1);
    })
    .join("\n");
}

/** Stack v0.5.26 (W4/B8): text shown in the diagnosis log viewer — the
 * view-only filter applies here and in the input handler, so a refresh
 * and a keystroke can never disagree about what is visible. */
function diagLogVisibleText(): string {
  if (diagLogBusy && diagLogLines === null) return t("正在读取…");
  const lines = diagLogLines ?? [];
  const q = diagLogFilter.trim().toLowerCase();
  const shown = q ? lines.filter((l) => l.toLowerCase().includes(q)) : lines;
  return shown.length > 0 ? formatDiagLogLines(shown) : t("暂无日志");
}

function formatConversationMarkdown(title: string, messages: GroupChatMessage[]): string {
  const exportedAt = new Date().toLocaleString(getLanguage());
  const lines: string[] = [`# ${title}`, "", t("> 导出时间：{0}", exportedAt), ""];
  for (const m of messages) {
    const timeStr = new Date(m.createdAtMs).toLocaleString(getLanguage());
    const who = m.role === "user" ? t("我") : m.senderName || t("助手");
    lines.push(`### ${who}（${timeStr}）`, "");
    if (m.content.trim()) {
      lines.push(m.content.trim(), "");
    }
    if ((m.media ?? []).length > 0) {
      for (const att of m.media ?? []) {
        lines.push(t("- 附件：{0} ({1})", att.name || att.kind, att.url));
      }
      lines.push("");
    }
    if (m.error) {
      lines.push(t("> 状态说明：{0}", m.error), "");
    }
    lines.push("---", "");
  }
  return lines.join("\n");
}

async function exportConversationMarkdown(
  filename: string,
  title: string,
  messages: GroupChatMessage[],
  onStatus?: (msg: string) => void
): Promise<void> {
  if (messages.length === 0) return;
  const content = formatConversationMarkdown(title, messages);
  try {
    const res = await invoke<{
      filename: string;
      savedPath: string | null;
      downloadId: number | null;
    }>("export_chat_markdown", { filename, content });
    if (res.savedPath) {
      if (snapshot) {
        snapshot.notice = t("已导出至：{0}", res.savedPath);
        rerenderPreservingScroll();
      }
      return;
    }
    const blob = new Blob([content], { type: "text/markdown;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = res.filename || filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    await navigator.clipboard.writeText(content).catch(() => {});
    if (snapshot) {
      snapshot.notice = t("已导出 Markdown（并复制到剪贴板）");
      rerenderPreservingScroll();
    }
  } catch (err) {
    onStatus?.(String(err));
  }
}

let cueRoleComposerOpen = false;
let cueRoleNameDraft = "";
let cueRoleSessionDraft = "";
let cueRolePromptDraft = "";

function renderDirectChatShell(state: ManagerSnapshot, cfg: DirectShellConfig): string {
  const directChat: CueDirectChatRecord | undefined = (state.cueDirectChats ?? []).find(
    (c) => (c.providerId ?? "cue") === cfg.providerId && c.accountUuid === cfg.uuid
  );
  const allMessages = directChat?.messages ?? [];
  const q = directSearchQuery.trim().toLowerCase();
  const messages = q
    ? allMessages.filter(
        (m) =>
          m.content.toLowerCase().includes(q) ||
          (m.senderName ?? "").toLowerCase().includes(q)
      )
    : allMessages;
  const draftKey = `${cfg.providerId}:${cfg.uuid}`;
  const draftVal = cueDirectDrafts[draftKey] ?? "";
  const attached = directAttachedFiles[draftKey] ?? [];
  const supportsBinaryUpload = cfg.providerId === "hark" || cfg.providerId === "muse";
  const hasBusyMsg = allMessages.some(
    (m) =>
      m.status === "sending" ||
      m.status === "streaming" ||
      m.status === "queued" ||
      m.status === "conn_down"
  );

  const isMobile = isMobilePlatform(state.platform);
  let prevDirectMsgMs: number | null = null;
  const msgsHtml =
    allMessages.length === 0
      ? `
        <div class="group-empty-chat">
          <div class="group-empty-title">${escapeHtml(cfg.emptyTitle)}</div>
          <div class="group-empty-desc">${escapeHtml(cfg.emptyDesc)}</div>
        </div>
      `
      : messages.length === 0
        ? `
          <div class="group-empty-chat">
            <div class="group-empty-title">${tHtml("未找到匹配消息")}</div>
            <div class="group-empty-desc">${tHtml("关键词「{0}」无命中结果。", escapeHtml(directSearchQuery))}</div>
          </div>
        `
        : messages
            .map((msg) => {
              const showTimeDivider = shouldShowChatTimeDivider(prevDirectMsgMs, msg.createdAtMs);
              prevDirectMsgMs = msg.createdAtMs;
              const timeDividerHtml = showTimeDivider
                ? `<div class="chat-time-divider"><span>${escapeHtml(formatChatDividerTime(msg.createdAtMs))}</span></div>`
                : "";
              if (msg.role === "user") {
                const userMedia = msg.media ?? [];
                const userMediaHtml =
                  userMedia.length > 0
                    ? `<div class="direct-user-media">
                        ${userMedia
                          .map((m, mediaIndex) =>
                            m.kind === "image" && m.url
                              ? `<button class="group-media-img-btn" type="button" data-media-lightbox-url="${escapeHtml(m.url)}" data-media-lightbox-name="${escapeHtml(m.name || t("图片"))}" title="${escapeHtml(m.name || t("点击查看大图"))}" aria-label="${escapeHtml(m.name || t("点击查看大图"))}"${mediaImageButtonAttrs(m, msg.id, mediaIndex)}><img class="direct-user-img" src="${escapeHtml(m.url)}" alt="${escapeHtml(m.name || t("图片"))}" loading="lazy" /></button>`
                              : `<span class="direct-user-file-pill">${escapeHtml(m.name || t("附件"))}</span>`
                          )
                          .join("")}
                      </div>`
                    : "";
                return `
                  ${timeDividerHtml}
                  <div class="group-msg user" data-msg-id="${escapeHtml(msg.id)}">
                    <div class="group-msg-user-col">
                      <div class="group-bubble user">
                        ${userMediaHtml}
                        ${renderGroupReplyQuote(msg)}
                        ${msg.content.trim() ? `<div class="group-msg-text md-rendered">${renderMessageTextWithMentions(msg.content, [])}</div>` : ""}
                        ${bubbleTimeHtml(msg)}
                      </div>
                      ${msg.content.trim() ? `<div class="chat-msg-actions user"><button class="mini-link-btn" data-copy-direct-msg-id="${escapeHtml(msg.id)}" type="button">${tHtml("复制")}</button></div>` : ""}
                    </div>
                    ${renderUserAvatarHtml()}
                  </div>
                `;
              }
              const statusPill =
                msg.status === "sending"
                  ? `<span class="group-status-pill sending">${tHtml("思考中…")}</span>`
                  : msg.status === "streaming"
                    ? `<span class="group-status-pill streaming">${tHtml("输入中…")}</span>`
                    : msg.status === "conn_down"
                      ? `<span class="group-status-pill warn">${tHtml("koneksi putus, mencoba lagi…")}</span>`
                      : msg.status === "waiting_approval"
                      ? `<span class="group-status-pill warn">${tHtml("待授权确认")}</span>`
                      : msg.status === "needs_auth"
                        ? `<span class="group-status-pill warn">${tHtml("需重新授权")}</span>`
                        : msg.status === "error"
                          ? `<span class="group-status-pill err">${tHtml("发送失败")}</span>`
                          : "";
              const mediaHtml = renderGroupMessageMedia(msg.media ?? [], msg.id);
              const bodyContent =
                msg.content.trim() || mediaHtml
                  ? `${msg.content.trim() ? `<div class="group-msg-text md-rendered">${renderMessageTextWithMentions(msg.content, [])}</div>` : ""}${mediaHtml}`
                  : msg.status === "sending"
                    ? `<div class="group-msg-pending">${tHtml("已建立连接，正在思考…")}</div>`
                    : msg.status === "streaming"
                      ? `<div class="group-msg-pending">${escapeHtml(t("{0} 正在输入…", cfg.displayName))}</div>`
                      : msg.status === "conn_down"
                        ? `<div class="group-msg-pending">${tHtml("koneksi putus, mencoba lagi…")}</div>`
                        : "";
              const approvalHtml =
                msg.status === "waiting_approval" && msg.pendingApproval
                  ? `<div class="direct-approval-card">
                      <div class="direct-approval-title">${tHtml("需要授权确认")}</div>
                      <div class="direct-approval-summary">${escapeHtml(msg.pendingApproval.summary)}</div>
                      <div class="direct-approval-actions">
                        ${msg.pendingApproval.options
                          .map(
                            (opt) =>
                              `<button class="btn mini-test-btn direct-approve-action-btn ${opt.destructive ? "danger-outline" : "primary"}" data-approve-msg-id="${escapeHtml(msg.id)}" data-approve-decision="${escapeHtml(opt.decision)}" type="button" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(opt.label)}</button>`
                          )
                          .join("")}
                        ${cfg.canSwitchWebView ? `<button class="btn mini-test-btn direct-switch-webview-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("切回网页端处理")}</button>` : ""}
                      </div>
                    </div>`
                  : "";
              const errHtml =
                msg.status === "error" || msg.status === "needs_auth"
                  ? `<div class="group-error-box">
                      ${msg.error ? `<span>${escapeHtml(localizeGroupError(msg.error))}</span>` : ""}
                      <div class="direct-error-inline-actions">
                        <button class="btn mini-test-btn" data-direct-retry-msg-id="${escapeHtml(msg.id)}" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重试")}</button>
                        ${cfg.canSwitchWebView ? `<button class="btn mini-test-btn direct-switch-webview-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("切回网页端处理")}</button>` : ""}
                      </div>
                    </div>`
                  : "";
              const cancelBtnHtml =
                msg.status === "sending" ||
                msg.status === "streaming" ||
                msg.status === "queued" ||
                msg.status === "conn_down"
                  ? `<button class="mini-link-btn" data-direct-cancel-msg-id="${escapeHtml(msg.id)}" type="button">${tHtml("停止")}</button>`
                  : "";
              const copyBtnHtml = msg.content.trim()
                ? `<button class="mini-link-btn" data-copy-direct-msg-id="${escapeHtml(msg.id)}" type="button">${tHtml("复制")}</button>`
                : "";
              const replyBtnHtml = msg.content.trim()
                ? `<button class="mini-link-btn" data-reply-msg-id="${escapeHtml(msg.id)}" type="button">${tHtml("回复")}</button>`
                : "";
              const metaParts = [
                !isMobile ? `<span class="group-msg-name">${escapeHtml(cfg.displayName)}</span>` : "",
                statusPill,
                cancelBtnHtml,
              ]
                .filter(Boolean)
                .join("");
              return `
                ${timeDividerHtml}
                <div class="group-msg assistant" data-msg-id="${escapeHtml(msg.id)}">
                  <div class="group-msg-avatar">${cfg.avatarHtml}</div>
                  <div class="group-msg-main">
                    ${metaParts ? `<div class="group-msg-meta">${metaParts}</div>` : ""}
                    <div class="group-bubble assistant ${msg.status === "needs_auth" || msg.status === "waiting_approval" ? "needs-auth" : msg.status === "error" ? "has-error" : ""}">
                      ${bodyContent}
                      ${approvalHtml}
                      ${errHtml}
                      ${bubbleTimeHtml(msg)}
                    </div>
                    ${copyBtnHtml || replyBtnHtml ? `<div class="chat-msg-actions assistant">${replyBtnHtml}${copyBtnHtml}</div>` : ""}
                  </div>
                </div>
              `;
            })
            .join("");

  const canNewTopic = allMessages.length > 0 || Boolean(directChat?.threadUrl);
  const wrapTag = cfg.isModal ? "div" : "main";
  const wrapClass = cfg.isModal
    ? "modal-card cue-stage-modal cue-direct-modal"
    : "group-chat-stage cue-direct-stage";
  const attachRowHtml =
    attached.length > 0
      ? `<div class="direct-attach-row">${attached
          .map(
            (f, idx) =>
              `<span class="direct-attach-chip">${f.previewDataUrl ? `<img class="direct-attach-thumb" src="${escapeHtml(f.previewDataUrl)}" alt="" />` : ""}<span>${escapeHtml(f.name)}</span><button class="direct-attach-remove" data-remove-attach-idx="${idx}" type="button" aria-label="${tHtml("移除附件")}">×</button></span>`
          )
          .join("")}</div>`
      : "";
  const fileAcceptAttr = supportsBinaryUpload
    ? ""
    : ' accept=".txt,.md,.markdown,.json,.yaml,.yml,.toml,.xml,.csv,.log,.ts,.tsx,.js,.jsx,.rs,.py,.go,.java,.kt,.swift,.c,.cpp,.h,.css,.scss,.html,.sql,.sh,.zsh,.env,.conf,.ini"';
  const attachTitle = supportsBinaryUpload
    ? t("附加图片、文件或文本代码（最多 3 个，单文件 ≤ 8MB）")
    : t("附加文本或代码文件（最多 3 个，单文件 ≤ 60KB）");
  const inputPlaceholder = isMobile
    ? t("给 {0} 发消息…", cfg.displayName)
    : supportsBinaryUpload
      ? t("给 {0} 发消息（支持图片/文件拖入或粘贴截图，Enter 发送，Shift+Enter 换行）", cfg.displayName)
      : t("给 {0} 发消息（支持拖入代码/文本文件，Enter 发送，Shift+Enter 换行）", cfg.displayName);

  const archivedTopics: DirectChatTopic[] = directChat?.archivedTopics ?? [];
  const hasTopics = archivedTopics.length > 0;
  const activeTopicTitle = directChat?.activeTopicTitle?.trim() || t("当前对话");
  const topicsPopoverHtml =
    directTopicsOpen && (hasTopics || allMessages.length > 0)
      ? `
        <div class="direct-topics-popover" role="menu">
          <div class="direct-topics-head">
            <span>${tHtml("历史话题 ({0})", archivedTopics.length)}</span>
            <button id="direct-topics-close-btn" class="mini-link-btn" type="button">${tHtml("关闭")}</button>
          </div>
          <div class="direct-topic-item active">
            <div class="direct-topic-main">
              <div class="direct-topic-title">${escapeHtml(activeTopicTitle)}</div>
              <div class="direct-topic-meta">${tHtml("进行中 · {0} 条消息", allMessages.length)}</div>
            </div>
            ${allMessages.length > 0 ? `<button class="mini-link-btn danger" data-delete-topic-id="__current__" type="button" title="${tHtml("清空当前对话记录")}">${tHtml("清空")}</button>` : ""}
          </div>
          ${archivedTopics
            .map(
              (t) => `
              <div class="direct-topic-item">
                <button class="direct-topic-pick" data-switch-topic-id="${escapeHtml(t.id)}" type="button">
                  <div class="direct-topic-title">${escapeHtml(t.title)}</div>
                  <div class="direct-topic-meta">${tHtml("{0} · {1} 条消息", formatShortTime(t.updatedAtMs), t.messages.length)}</div>
                </button>
                <button class="mini-link-btn danger" data-delete-topic-id="${escapeHtml(t.id)}" type="button" title="${tHtml("删除话题")}">×</button>
              </div>
            `
            )
            .join("")}
        </div>
      `
      : "";

  const headerHtml =
    !isMobile && !cfg.isModal
      ? `
      <div class="group-chat-header cue-direct-header wx-direct-header" data-wx-drag="1">
        <div class="cue-direct-identity wx-direct-ident" data-wx-drag="1">
          ${renderDesktopPaneToggleGroup()}
          ${cfg.presenceDotHtml ?? ""}
          <span class="cue-direct-name">${escapeHtml(cfg.displayName)}</span>
          ${cfg.modeSegHtml ?? cfg.badgeHtml}
          ${cfg.quotaPillHtml ?? ""}
        </div>
        <div class="group-header-actions cue-direct-actions">
          <button id="direct-search-toggle-btn" class="btn ${directSearchOpen ? "primary" : ""}" type="button" title="${tHtml("搜索当前对话")}">${ICON_SEARCH}</button>
          <button id="direct-export-md-btn" class="btn" type="button" title="${tHtml("导出为 Markdown")}" ${allMessages.length === 0 ? "disabled" : ""}>${ICON_EXPORT}</button>
          ${hasTopics ? `<div class="direct-topics-wrap"><button id="direct-topics-toggle-btn" class="btn ${directTopicsOpen ? "primary" : ""}" type="button" title="${tHtml("切换历史话题")}">${ICON_HISTORY}<span>${tHtml("话题({0})", archivedTopics.length)}</span></button>${topicsPopoverHtml}</div>` : ""}
          <button id="cue-direct-new-topic-btn" class="btn" type="button" ${!canNewTopic || cueStageBusy ? "disabled" : ""}>${tHtml("新对话")}</button>
          ${cfg.extraHeaderActionsHtml}
          ${cfg.logoutBtnHtml ?? ""}
        </div>
      </div>
      ${cfg.limitBannerHtml ?? ""}
      `
      : `
      <div class="group-chat-header cue-direct-header wx-mob-chat-header">
        <div class="cue-direct-identity wx-mob-direct-ident">
          ${isMobile && cfg.isModal ? `<button id="modal-cancel-btn" class="ghost-icon-btn mobile-chat-back-btn" type="button" aria-label="${tHtml("返回")}">←</button>` : ""}
          ${cfg.presenceDotHtml ?? ""}
          <div class="cue-direct-title-col">
            <div class="cue-direct-title-row">
              <span class="cue-direct-name">${escapeHtml(cfg.displayName)}</span>
              ${cfg.modeSegHtml ?? cfg.badgeHtml}
            </div>
            ${cfg.quotaPillHtml ? `<div class="cue-direct-sub">${cfg.quotaPillHtml}</div>` : cfg.subHtml ? `<div class="cue-direct-sub">${cfg.subHtml}</div>` : ""}
          </div>
        </div>
        <div class="group-header-actions cue-direct-actions wx-mob-hdr-ops">
          <button id="direct-search-toggle-btn" class="wx-hdr-btn icon-only ${directSearchOpen ? "active" : ""}" type="button" title="${tHtml("搜索当前对话")}">${ICON_SEARCH}</button>
          ${hasTopics ? `<div class="direct-topics-wrap"><button id="direct-topics-toggle-btn" class="wx-hdr-btn ${directTopicsOpen ? "active" : ""}" type="button" title="${tHtml("历史话题")}">${tHtml("话题({0})", archivedTopics.length)}</button>${topicsPopoverHtml}</div>` : ""}
          <button id="cue-direct-new-topic-btn" class="wx-hdr-btn" type="button" ${!canNewTopic || cueStageBusy ? "disabled" : ""}>${tHtml("新对话")}</button>
          ${cfg.extraHeaderActionsHtml}
          ${cfg.logoutBtnHtml ?? ""}
          ${cfg.isModal && !isMobile ? `<button id="modal-cancel-btn" class="ghost-icon-btn" type="button" aria-label="${tHtml("关闭")}">✕</button>` : ""}
        </div>
      </div>
      ${cfg.limitBannerHtml ?? ""}
      `;

  return `
    <${wrapTag} class="${wrapClass}" data-direct-provider="${escapeHtml(cfg.providerId)}" data-cue-uuid="${escapeHtml(cfg.uuid)}">
      ${headerHtml}
      ${cfg.cueAgentBarHtml ?? ""}
      ${
        directSearchOpen
          ? `<div class="chat-search-bar">
              <input id="direct-search-input" class="chat-search-input" placeholder="${tHtml("搜索当前对话消息内容…")}" value="${escapeHtml(directSearchQuery)}" />
              ${q ? `<span class="chat-search-count">${tHtml("匹配 {0} / {1}", messages.length, allMessages.length)}</span>` : ""}
              <button id="direct-search-clear-btn" class="mini-link-btn" type="button">${tHtml("关闭")}</button>
            </div>`
          : ""
      }
      ${cfg.drawerHtml ?? ""}
      ${cueStageError ? `<div class="update-error-box cue-direct-err" role="alert">${escapeHtml(cueStageError)}</div>` : ""}
      <div class="group-messages" data-chat-scroll-key="direct:${escapeHtml(cfg.providerId)}:${escapeHtml(cfg.uuid)}">${msgsHtml}</div>
      <div class="group-composer cue-direct-composer">
        ${attachRowHtml}
        <input id="direct-file-input" type="file"${fileAcceptAttr} multiple hidden />
        <div id="direct-slash-menu" class="group-mention-menu slash-menu" hidden></div>
        <div class="group-input-row">
          <button id="direct-attach-btn" class="btn direct-attach-btn" type="button" title="${escapeHtml(attachTitle)}" ${cueDirectSending ? "disabled" : ""}>+</button>
          <button id="direct-template-btn" class="btn direct-attach-btn" type="button" title="${tHtml("管理 / 插入 Prompt 模板（输入 / 也可呼出）")}">${ICON_TEMPLATE}</button>
          <textarea
            id="cue-direct-input"
            class="group-chat-input"
            rows="${isMobile ? 1 : 2}"
            maxlength="20000"
            placeholder="${escapeHtml(inputPlaceholder)}"
          >${escapeHtml(draftVal)}</textarea>
          ${
            hasBusyMsg
              ? `<button id="cue-direct-stop-btn" class="btn danger-outline group-send-btn" type="button" data-stop-msg-id="${escapeHtml(allMessages.slice().reverse().find((m) => m.status === "sending" || m.status === "streaming" || m.status === "queued" || m.status === "conn_down")?.id ?? "")}">${tHtml("停止")}</button>`
              : `<button id="cue-direct-send-btn" class="btn primary group-send-btn" type="button" ${cueDirectSending ? "disabled" : ""}>${cueDirectSending ? t("发送中…") : t("发送")}</button>`
          }
        </div>
      </div>
    </${wrapTag}>
  `;
}

function renderExternalDirectStageCard(
  state: ManagerSnapshot,
  ext: ExternalAgentRecord,
  isModal: boolean
): string {
  const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
  const badgeHtml = `<span class="cue-proto-pill ok">${ext.kind === "openai_api" ? t("OpenAI API 直连") : t("本地 CLI 直连")}</span>`;
  const subLabel =
    ext.kind === "openai_api"
      ? `${ext.model} · ${ext.baseUrl}`
      : `${ext.command} ${ext.args.join(" ")}`.trim();
  const avatarHtml = renderMemberAvatarNode(state, undefined, ext.name, "mini", ext.kind);
  return renderDirectChatShell(state, {
    providerId: pid,
    uuid: ext.id,
    displayName: ext.name,
    avatarHtml,
    badgeHtml,
    subHtml: `<span>${escapeHtml(subLabel)}</span>`,
    extraHeaderActionsHtml: `<button id="ext-direct-edit-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("配置")}</button>`,
    emptyTitle: t("{0} 单聊已就绪", ext.name),
    emptyDesc:
      ext.kind === "openai_api"
        ? t("直接与该 OpenAI 兼容接口流式对话，支持多轮上下文、Markdown 渲染与文件附件。")
        : t("直接调用本地 CLI 成员对话（桌面端支持实时输出与停止中断）。"),
    isModal,
    canSwitchWebView: false,
  });
}

function renderNativeDirectStageCard(
  state: ManagerSnapshot,
  provider: ProviderInfo,
  acc: AccountRecord,
  isModal: boolean
): string {
  const isCue = acc.providerId === "cue";
  const isXiaodou = acc.providerId === "xiaodou";
  const isDot = acc.providerId === "dot";
  const isPureNative = isCue || isXiaodou || isDot;
  const supportsNativeSheet =
    state.platform === "macos" ||
    state.platform === "windows" ||
    state.platform === "ios" ||
    state.platform === "android";
  const isAuthed = acc.authState === "authenticated";
  const cookieInfo = formatCookieExpiry(acc);
  const boundPool = acc.proxyPoolId
    ? (state.proxyPools ?? []).find((p) => p.id === acc.proxyPoolId)
    : undefined;
  const effectiveProxy = boundPool
    ? t("代理池：{0}", boundPool.name)
    : acc.proxyUrl ?? "";
  const stageAvatarUrl = resolveAccountAvatarUrl(acc);
  const avatarHtml = stageAvatarUrl
    ? `<img src="${escapeHtml(stageAvatarUrl)}" alt="" class="cue-stage-avatar-img" />`
    : `<div class="stage-logo-tile">${renderProviderLogo(provider)}</div>`;

  const authBadge = isAuthed
    ? `<span class="cue-proto-pill ok">${isPureNative ? t("协议通道已连接") : t("轻量协议模式")}</span>`
    : `<span class="cue-proto-pill warn">${isXiaodou ? (xiaodou登录Tab === "qr" ? t("待扫码登录") : xiaodou登录Tab === "cookie" ? t("待导入 Cookie") : t("待验证登录")) : t("待授权登录")}</span>`;

  const pasteSection =
    isCue && (!isAuthed || cueShowTokenPaste)
      ? `
        <div class="cue-token-box">
          <div class="cue-token-head">
            <span>${tHtml("粘贴 Cue Token / 回调 URL / Cookie")}</span>
            ${isAuthed ? `<button id="cue-toggle-paste-btn" class="mini-link-btn" type="button">${tHtml("收起")}</button>` : ""}
          </div>
          <textarea id="cue-token-input" class="modal-textarea compact-cookie-textarea" rows="2" placeholder="${tHtml("粘贴 cue://...token=...、cue_session_id 或 Cookie JSON")}" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(cueTokenDraft)}</textarea>
          <div class="cue-token-actions">
            <button id="cue-import-token-btn" class="btn mini-test-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("验证中...") : t("验证并写入")}</button>
          </div>
        </div>
      `
      : "";

  const dotPasteSection =
    isDot && dotShowManualPaste
      ? `
        <div class="cue-token-box">
          <div class="cue-token-head">
            <span>${tHtml("粘贴回调 URL / OpenAI Token")}</span>
            <button id="dot-toggle-paste-btn" class="mini-link-btn" type="button">${tHtml("收起")}</button>
          </div>
          <textarea id="dot-callback-input" class="modal-textarea compact-cookie-textarea" rows="2" placeholder="${tHtml("粘贴 http://localhost:1455/auth/callback?code=... 或 Access Token")}" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(dotCallbackDraft)}</textarea>
          <div class="cue-token-actions">
            <button id="dot-complete-callback-btn" class="btn mini-test-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("验证中...") : t("验证并写入")}</button>
          </div>
        </div>
      `
      : "";

  if (isAuthed) {
    const headerAvatarUrl = resolveAccountAvatarUrl(acc);
    const headerAvatar = headerAvatarUrl
      ? `<img src="${escapeHtml(headerAvatarUrl)}" alt="" class="cue-direct-avatar" />`
      : `<div class="cue-direct-logo">${renderProviderLogo(provider)}</div>`;
    // Stack v0.5.9 (P0-7): quota fields go through translateQuotaText like the
    // quota card (was a raw join — any future raw value would leak here).
    const cueQuotaLabel = acc.quotaDetail
      ? [
          translateQuotaText(acc.quotaDetail.planLabel),
          translateQuotaText(acc.quotaDetail.planSubtext || acc.quotaDetail.planValue),
          acc.quotaDetail.extraValue ? t("额外 {0}", translateQuotaText(acc.quotaDetail.extraValue)) : "",
        ]
          .filter(Boolean)
          .join(" · ")
      : acc.quotaText && acc.quotaText !== "协议已连接" && acc.quotaText !== "Protocol connected"
        ? translateQuotaText(acc.quotaText)
        : "";
    const cueQuotaTitle = acc.quotaDetail?.extraSubtext || cueQuotaLabel;
    const subHtml = [
      cookieInfo
        ? `<span class="cue-sub-pill ${cookieInfo.tone}" title="${escapeHtml(cookieInfo.detailText)}">${escapeHtml(cookieInfo.shortText)}</span>`
        : "",
      cueQuotaLabel
        ? `<span class="cue-sub-pill" title="${escapeHtml(cueQuotaTitle)}">${escapeHtml(cueQuotaLabel)}</span>`
        : "",
      effectiveProxy ? `<span>${tHtml("代理：{0}", escapeHtml(effectiveProxy))}</span>` : "",
    ]
      .filter(Boolean)
      .join("");
    const isDesktopBar = !isMobilePlatform(state.platform) && !isModal;
    const desktopDesktopExtraActions = `
      <button id="cue-refresh-status-btn" class="btn" type="button" title="${cueStageBusy ? t("校验中...") : t("刷新额度与连接状态")}" ${cueStageBusy ? "disabled" : ""}>${ICON_REFRESH}</button>
    `;
    const extraActions = isDesktopBar
      ? desktopDesktopExtraActions
      : `
      <button id="cue-refresh-status-btn" class="wx-hdr-btn icon-only" type="button" title="${cueStageBusy ? t("校验中...") : t("刷新额度与连接状态")}" ${cueStageBusy ? "disabled" : ""}>${ICON_REFRESH}</button>
      ${
        isCue
          ? `
            <button id="cue-browser-login-btn" class="wx-hdr-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重授")}</button>
            <button id="cue-toggle-paste-btn" class="wx-hdr-btn" type="button">Token</button>
          `
          : ""
      }
    `;
    const presence = resolveAccountPresence(state, acc);
    const presenceDotHtml = `<span class="wx-hdr-presence ${presence.state}" title="${escapeHtml(presence.label)}"></span>`;
    const modeSegHtml = isPureNative
      ? `<span class="wx-stage-mode-pill proto" title="${tHtml("{0} 原生协议通道", isCue ? "Cue" : "Xiaodou")}">${tHtml("⚡ 原生协议")}</span>`
      : `
        <div class="wx-mode-seg" role="group" aria-label="${tHtml("对话模式切换")}">
          <span class="wx-mode-opt active">${tHtml("⚡ 协议")}</span>
          <button id="direct-switch-webview-btn" class="wx-mode-opt" type="button" title="${tHtml("切换为网页隔离模式")}" ${cueStageBusy ? "disabled" : ""}>${tHtml("网页")}</button>
        </div>
      `;
    const quotaPillHtml =
      presence.state === "limited"
        ? `<span class="wx-stage-quota-pill critical">${tHtml("已限额{0}", presence.resetText ? ` · ${escapeHtml(presence.resetText)}` : "")}</span>`
        : cueQuotaLabel
          ? `<span class="wx-stage-quota-pill ${presence.state === "low" ? "low" : ""}" title="${escapeHtml(cueQuotaTitle)}">${escapeHtml(cueQuotaLabel)}</span>`
          : "";
    const limitBannerHtml =
      presence.state === "limited"
        ? `
          <div class="wx-limit-banner">
            <span>${tHtml("当前账号额度已耗尽{0}，建议切换同平台有余量账号。", presence.resetText ? `（${escapeHtml(presence.resetText)}）` : "")}</span>
            <button class="wx-limit-switch-btn" data-smart-switch-provider="${escapeHtml(acc.providerId)}" type="button">${tHtml("一键智能切号")}</button>
          </div>
        `
        : "";

    const cueAgents = isCue ? (acc.cueAgents ?? []) : [];
    const activeCueUid =
      acc.activeCueAgentUid && cueAgents.some((p) => p.agentUid === acc.activeCueAgentUid)
        ? acc.activeCueAgentUid
        : cueAgents[0]?.agentUid ?? "";
    const cueAgentBarHtml = isCue
      ? `
        <div class="cue-agent-bar">
          <div class="cue-agent-pills">
            <span class="cue-agent-bar-label">${tHtml("角色")}</span>
            ${
              cueAgents.length === 0
                ? `<span class="cue-agent-empty">${tHtml("未拉取 Agent，点右侧同步或直接发送自动创建")}</span>`
                : cueAgents
                    .map((ag) => {
                      const active = ag.agentUid === activeCueUid;
                      const kindTag = ag.isCustom ? t("自定义") : ag.isManus ? "Manus" : "Agent";
                      return `
                        <div class="cue-agent-pill-wrap ${active ? "active" : ""}">
                          <button class="cue-agent-pill-btn ${active ? "active" : ""}" data-select-cue-agent="${escapeHtml(ag.agentUid)}" type="button" title="${escapeHtml(ag.rolePrompt || ag.description || ag.name)}" ${cueStageBusy ? "disabled" : ""}>
                            <span class="cue-agent-tag">${escapeHtml(kindTag)}</span>
                            <span>${escapeHtml(ag.name)}</span>
                          </button>
                          ${
                            ag.isCustom
                              ? `<button class="cue-agent-del-btn" data-delete-cue-role="${escapeHtml(ag.agentUid)}" type="button" title="${tHtml("删除自定义角色")}" ${cueStageBusy ? "disabled" : ""}>×</button>`
                              : ""
                          }
                        </div>
                      `;
                    })
                    .join("")
            }
          </div>
          <div class="cue-agent-bar-ops">
            <button id="cue-sync-agents-btn" class="mini-link-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("同步 Agent")}</button>
            <button id="cue-toggle-role-form-btn" class="mini-link-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${cueRoleComposerOpen ? t("收起") : t("+ 角色")}</button>
          </div>
        </div>
        ${
          cueRoleComposerOpen
            ? `
              <div class="cue-role-composer">
                <div class="cue-role-composer-row">
                  <input id="cue-role-name-input" class="modal-input" maxlength="48" placeholder="${tHtml("角色名称（如：产品经理 / 审计员）")}" value="${escapeHtml(cueRoleNameDraft)}" ${cueStageBusy ? "disabled" : ""} />
                  ${
                    cueAgents.filter((a) => !a.isCustom).length > 0
                      ? `
                        <select id="cue-role-session-select" class="modal-input modal-select" ${cueStageBusy ? "disabled" : ""}>
                          <option value="">${tHtml("复用当前 Agent 会话")}</option>
                          ${cueAgents
                            .filter((a) => !a.isCustom)
                            .map(
                              (a) =>
                                `<option value="${escapeHtml(a.sessionUid)}" ${cueRoleSessionDraft === a.sessionUid ? "selected" : ""}>${tHtml("绑定 Agent：{0}", escapeHtml(a.name))}</option>`
                            )
                            .join("")}
                        </select>
                      `
                      : ""
                  }
                </div>
                <textarea id="cue-role-prompt-input" class="modal-textarea" rows="2" maxlength="2000" placeholder="${tHtml("角色设定指令（选填，例如：请始终站在严谨代码审计角度指出边界隐患与性能瓶颈）")}" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(cueRolePromptDraft)}</textarea>
                <div class="cue-role-composer-actions">
                  <button id="cue-role-cancel-btn" class="mini-btn" type="button">${tHtml("取消")}</button>
                  <button id="cue-role-save-btn" class="btn mini-test-btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("创建并切换")}</button>
                </div>
              </div>
            `
            : ""
        }
      `
      : "";

    return renderDirectChatShell(state, {
      providerId: acc.providerId,
      uuid: acc.uuid,
      displayName: displayAccountAlias(acc.alias),
      avatarHtml: headerAvatar,
      badgeHtml: authBadge,
      subHtml,
      presenceDotHtml,
      modeSegHtml,
      quotaPillHtml,
      limitBannerHtml,
      cueAgentBarHtml,
      extraHeaderActionsHtml: extraActions,
      drawerHtml:
        isCue && cueShowTokenPaste
          ? `<div class="cue-direct-drawer">${pasteSection}</div>`
          : isDot && dotShowManualPaste
            ? `<div class="cue-direct-drawer">${dotPasteSection}</div>`
            : "",
      emptyTitle: isPureNative
        ? t("{0} 原生单聊已就绪", provider.shortName)
        : t("{0} 原生轻量单聊已就绪", provider.shortName),
      emptyDesc: isCue
        ? t("直接发送消息即可与当前账号一对一对话，支持流式协议回复；也可切到左侧「群聊」多模型协同。")
        : isXiaodou
          ? t("已直连小豆 App 原生协议，支持实时流式单聊与多 Agent 群聊协作；无需打开任何网页。")
          : isDot
            ? t("已通过 OpenAI 官方 OAuth 授权直连 ChatGPT Dot，支持实时流式单聊与多 AI 群聊协同；无需打开网页。")
            : t("当前已关闭右侧网页视图以节省内存并避免跳转遮挡；涉及授权确认或复杂网页操作时，可随时点击右上角「切回网页端」。"),
      isModal,
      canSwitchWebView: !isPureNative,
      logoutBtnHtml: isDesktopBar
        ? ""
        : isCue
          ? `<button id="cue-logout-btn" class="btn danger-outline" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出")}</button>`
          : isXiaodou
            ? `<button id="xiaodou-logout-btn" class="btn danger-outline" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出")}</button>`
            : isDot
              ? `<button id="dot-logout-btn" class="btn danger-outline" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("退出")}</button>`
              : "",
    });
  }

  if (isDot) {
    const isWaiting = state.dotBrowserWaitingUuid === acc.uuid;
    return `
      <div class="${isModal ? "modal-card cue-stage-modal" : "stage-card cue-stage-card"}" data-dot-uuid="${escapeHtml(acc.uuid)}">
        ${isModal ? `<div class="cue-modal-top"><span class="cue-modal-title">${tHtml("ChatGPT · Dot 协议账号")}</span><button id="modal-cancel-btn" class="ghost-icon-btn" type="button" aria-label="${tHtml("关闭")}">✕</button></div>` : ""}
        ${
          isWaiting
            ? `<div class="stage-logo-orbit"><span class="stage-orbit-ring"></span>${avatarHtml}</div>`
            : avatarHtml
        }
        <div class="cue-stage-heading">
          <div class="placeholder-title">${escapeHtml(displayAccountAlias(acc.alias))}</div>
          ${authBadge}
        </div>
        <div class="placeholder-desc">
          ${
            isWaiting
              ? t("请在打开的系统浏览器中完成 OpenAI / ChatGPT 登录授权；完成后将自动回调 localhost:1455 并接入 Dot 原生协议。")
              : t("OpenAI 已禁止内嵌 WebView 登录；点击下方按钮将在系统浏览器完成官方 OAuth 授权并自动回传凭据（支持多号无痕登录与代理线路）。")
          }
        </div>
        ${isWaiting ? `<div class="progress-track"><div class="progress-bar"></div></div>` : ""}
        <div class="cue-meta-rows">
          ${effectiveProxy ? `<div class="modal-hint">${tHtml("协议代理：")}<code>${escapeHtml(effectiveProxy)}</code></div>` : ""}
        </div>
        ${cueStageError ? `<div class="update-error-box" role="alert">${escapeHtml(cueStageError)}</div>` : ""}
        <div class="cue-stage-actions">
          ${
            isWaiting
              ? `<button id="dot-browser-login-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重新打开浏览器")}</button>
                 ${state.dotOauthAuthorizeUrl ? `<button id="dot-copy-oauth-url-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("复制授权链接（无痕多号）")}</button>` : ""}
                 <button id="dot-cancel-waiting-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("取消等待")}</button>`
              : `<button id="dot-browser-login-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("正在发起授权...") : t("打开系统浏览器授权登录")}</button>
                 <button id="dot-toggle-paste-btn" class="btn" type="button">${tHtml("手动粘贴回调 / Token")}</button>`
          }
        </div>
        ${isWaiting && !dotShowManualPaste ? `<div class="cue-stage-actions"><button id="dot-toggle-paste-btn" class="mini-link-btn" type="button">${tHtml("浏览器未自动跳回？手动粘贴回调链接 / Token")}</button></div>` : ""}
        ${dotPasteSection}
      </div>
    `;
  }

  if (isXiaodou) {
    const qr = xiaodouQrState?.uuid === acc.uuid ? xiaodouQrState : null;
    const qrStatus = qr?.status ?? "loading";
    const qrFailed = qrStatus === "expired" || qrStatus === "refused" || qrStatus === "error";
    const qrStatusLabel =
      qrStatus === "scanned"
        ? t("已扫码，请在手机端确认登录")
        : qrStatus === "confirmed"
          ? t("正在同步小豆账号信息…")
          : qr?.message || (qrStatus === "loading" ? t("正在获取小豆登录二维码…") : t("请使用手机抖音 / 豆包 / 小豆 App 扫码"));
    const smsTabHtml = `
      <div class="xiaodou-sms-form">
        <div class="cue-stage-desc" style="margin:0;">${tHtml("点击下方按钮打开小豆官方安全认证窗口，使用手机号 + 验证码登录；成功后自动关闭窗口并切入纯原生小豆对话。")}</div>
        ${xiaodouSmsHint ? `<div id="xiaodou-sms-hint" class="xiaodou-sms-hint">${escapeHtml(xiaodouSmsHint)}</div>` : ""}
        <div class="cue-stage-actions">
          <button id="xiaodou-sso-login-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("手机号 + 验证码登录")}</button>
          <button id="xiaodou-check-login-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("已完成登录，立即同步")}</button>
        </div>
      </div>
    `;
    const qrTabHtml = `
      <div class="xiaodou-qr-wrap">
        <div class="xiaodou-qr-box">
          ${
            qr?.qrDataUrl
              ? `<img src="${escapeHtml(qr.qrDataUrl)}" alt="${tHtml("小豆登录二维码")}" class="xiaodou-qr-img" draggable="false" />`
              : `<div class="xiaodou-qr-loading"><span class="avatar-spinner"></span><span>${tHtml("加载中…")}</span></div>`
          }
          ${
            qrStatus === "scanned"
              ? `<div class="xiaodou-qr-mask"><span>${tHtml("✓ 已扫码")}</span><span>${tHtml("请在手机确认")}</span></div>`
              : qrFailed
                ? `<div class="xiaodou-qr-mask"><span>${qrStatus === "expired" ? t("二维码已过期") : qrStatus === "refused" ? t("已取消登录") : t("获取失败")}</span></div>`
                : ""
          }
        </div>
        <div class="xiaodou-qr-status ${qrFailed ? "err" : ""}">${escapeHtml(qrStatusLabel)}</div>
      </div>
      <div class="cue-stage-actions">
        <button id="xiaodou-qr-refresh-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("刷新二维码")}</button>
      </div>
    `;
    const cookieTabHtml = `
      <div class="cue-token-box">
        <div class="cue-token-head">
          <span>${tHtml("导入 Cookie（支持 Netscape / JSON / Cookie Header）")}</span>
        </div>
        <textarea id="xiaodou-cookie-input" class="modal-textarea compact-cookie-textarea" rows="3" placeholder="${tHtml("粘贴包含 sessionid / sid_tt 的 Cookie...")}" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(xiaodouCookieDraft)}</textarea>
        <div class="cue-stage-actions">
          <button id="xiaodou-import-cookie-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("验证中...") : t("验证并登录")}</button>
        </div>
      </div>
    `;
    const tabBodyHtml =
      xiaodou登录Tab === "qr"
        ? qrTabHtml
        : xiaodou登录Tab === "cookie"
          ? cookieTabHtml
          : smsTabHtml;
    return `
      <div class="${isModal ? "modal-card cue-stage-modal" : "stage-card cue-stage-card"}" data-xiaodou-uuid="${escapeHtml(acc.uuid)}">
        ${isModal ? `<div class="cue-modal-top"><span class="cue-modal-title">${tHtml("小豆协议账号")}</span><button id="modal-cancel-btn" class="ghost-icon-btn" type="button" aria-label="${tHtml("关闭")}">✕</button></div>` : ""}
        ${avatarHtml}
        <div class="cue-stage-heading">
          <div class="placeholder-title">${escapeHtml(displayAccountAlias(acc.alias))}</div>
          ${authBadge}
        </div>
        <div class="placeholder-desc">
          ${tHtml("小豆为纯原生协议通道（无需打开豆包网页端）。请选择手机号验证码、手机扫码或导入 Cookie 完成登录。")}
        </div>
        <div class="xiaodou-login-tabs" role="tablist" aria-label="${tHtml("小豆登录方式")}">
          <button class="xiaodou-login-tab ${xiaodou登录Tab === "sms" ? "active" : ""}" data-xiaodou-tab="sms" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("手机验证码")}</button>
          <button class="xiaodou-login-tab ${xiaodou登录Tab === "qr" ? "active" : ""}" data-xiaodou-tab="qr" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("扫码登录")}</button>
          <button class="xiaodou-login-tab ${xiaodou登录Tab === "cookie" ? "active" : ""}" data-xiaodou-tab="cookie" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("Cookie 导入")}</button>
        </div>
        ${tabBodyHtml}
        <div class="cue-meta-rows">
          ${effectiveProxy ? `<div class="modal-hint">${tHtml("协议代理：")}<code>${escapeHtml(effectiveProxy)}</code></div>` : ""}
        </div>
        ${cueStageError ? `<div class="update-error-box" role="alert">${escapeHtml(cueStageError)}</div>` : ""}
      </div>
    `;
  }

  const primaryActions = supportsNativeSheet
    ? `
        <div class="cue-stage-actions">
          <button id="cue-browser-login-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("正在等待默认浏览器授权...") : t("打开默认浏览器登录")}</button>
          <button id="cue-open-ext-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("手动打开登录页")}</button>
        </div>
      `
    : `
        <div class="cue-stage-actions">
          <button id="cue-open-ext-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("打开系统浏览器登录")}</button>
        </div>
      `;

  return `
    <div class="${isModal ? "modal-card cue-stage-modal" : "stage-card cue-stage-card"}" data-cue-uuid="${escapeHtml(acc.uuid)}">
      ${isModal ? `<div class="cue-modal-top"><span class="cue-modal-title">${tHtml("Cue 协议账号")}</span><button id="modal-cancel-btn" class="ghost-icon-btn" type="button" aria-label="${tHtml("关闭")}">✕</button></div>` : ""}
      ${avatarHtml}
      <div class="cue-stage-heading">
        <div class="placeholder-title">${escapeHtml(displayAccountAlias(acc.alias))}</div>
        ${authBadge}
      </div>
      <div class="placeholder-desc">
        ${
          supportsNativeSheet
            ? state.platform === "ios"
              ? t("Cue 无网页端应用；点击下方按钮将拉起系统授权弹窗，完成后自动回传凭据。")
              : t("Cue 无网页端应用；点击下方按钮将在系统默认浏览器新建标签页授权（可复用 Chrome 已登录的 Google 账号），完成后自动回传凭据。")
            : t("Cue 无网页端应用；请先点击打开系统浏览器完成登录，再粘贴 cue_session_id 或回调链接接入协议通道。")
        }
      </div>
      <div class="cue-meta-rows">
        ${cookieInfo ? `<div class="cookie-detail-box ${cookieInfo.tone}" title="${escapeHtml(cookieInfo.tooltip)}"><span class="cookie-expiry-dot"></span><span>${escapeHtml(cookieInfo.detailText)}</span></div>` : ""}
        ${effectiveProxy ? `<div class="modal-hint">${tHtml("协议代理：")}<code>${escapeHtml(effectiveProxy)}</code></div>` : ""}
      </div>
      ${cueStageError ? `<div class="update-error-box" role="alert">${escapeHtml(cueStageError)}</div>` : ""}
      ${primaryActions}
      ${pasteSection}
    </div>
  `;
}

function renderRightStage(state: ManagerSnapshot, provider: ProviderInfo): string {
  const switchingKey = effectiveSwitchingKey(state);
  const switchingAcc = switchingKey
    ? state.accounts.find(
        (a) => a.providerId === switchingKey.providerId && a.uuid === switchingKey.uuid
      )
    : undefined;

  if (switchingKey) {
    const targetName = switchingAcc?.alias ?? provider.shortName;
    return `
      <main class="right-placeholder">
        <div class="stage-card">
          <div class="stage-logo-orbit">
            <span class="stage-orbit-ring"></span>
            <div class="stage-logo-tile">${renderProviderLogo(provider)}</div>
          </div>
          <div class="placeholder-title">${tHtml("正在加载「{0}」", escapeHtml(targetName))}</div>
          <div class="placeholder-desc">${tHtml("首次打开正在渲染 {0} 页面，加载完成后再次切换将瞬间直达…", escapeHtml(t(provider.shortName)))}</div>
          <div class="progress-track"><div class="progress-bar"></div></div>
        </div>
      </main>
    `;
  }

  if (state.activeAccount?.providerId === "api" || state.activeAccount?.providerId === "cli") {
    const activeExt = (state.externalAgents ?? []).find(
      (e) => e.id === state.activeAccount?.uuid
    );
    if (activeExt) {
      return renderExternalDirectStageCard(state, activeExt, false);
    }
  }

  if (provider.id === "cue" && state.activeAccount?.providerId === "cue") {
    const activeCue = state.accounts.find(
      (a) => a.providerId === "cue" && a.uuid === state.activeAccount?.uuid
    );
    if (activeCue) {
      if (activeCue.authState === "authenticated") {
        return renderNativeDirectStageCard(state, provider, activeCue, false);
      }
      if (state.cueBrowserWaitingUuid === activeCue.uuid) {
        return `
          <main class="right-placeholder">
            <div class="stage-card cue-stage-card" data-cue-uuid="${escapeHtml(activeCue.uuid)}">
              <div class="stage-logo-orbit">
                <span class="stage-orbit-ring"></span>
                <div class="stage-logo-tile">${renderProviderLogo(provider)}</div>
              </div>
              <div class="placeholder-title">${tHtml("正在等待系统浏览器完成 Google 授权…")}</div>
              <div class="placeholder-desc">${tHtml("请在默认浏览器中选择 Google 账号并确认返回「叠号」，授权完成后将自动接入原生协议单聊。")}</div>
              <div class="progress-track"><div class="progress-bar"></div></div>
              ${cueStageError ? `<div class="update-error-box" role="alert">${escapeHtml(cueStageError)}</div>` : ""}
              <div class="cue-stage-actions">
                <button id="cue-cancel-waiting-btn" class="btn primary" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("返回登录页")}</button>
                <button id="cue-browser-login-btn" class="btn" type="button" ${cueStageBusy ? "disabled" : ""}>${tHtml("重新打开默认浏览器")}</button>
                <button id="cue-toggle-paste-btn" class="btn" type="button">${tHtml("粘贴 Token")}</button>
              </div>
              ${
                cueShowTokenPaste
                  ? `
                    <div class="cue-token-box">
                      <div class="cue-token-head">
                        <span>${tHtml("粘贴 Cue Token / 回调 URL / Cookie")}</span>
                        <button id="cue-toggle-paste-btn-close" class="mini-link-btn" type="button">${tHtml("收起")}</button>
                      </div>
                      <textarea id="cue-token-input" class="modal-textarea compact-cookie-textarea" rows="2" placeholder="${tHtml("粘贴 cue://...token=...、cue_session_id 或 Cookie JSON")}" ${cueStageBusy ? "disabled" : ""}>${escapeHtml(cueTokenDraft)}</textarea>
                      <div class="cue-token-actions">
                        <button id="cue-import-token-btn" class="btn mini-test-btn" type="button" ${cueStageBusy ? "disabled" : ""}>${cueStageBusy ? t("验证中...") : t("验证并写入")}</button>
                      </div>
                    </div>
                  `
                  : ""
              }
            </div>
          </main>
        `;
      }
    }
  }

  if (state.selectedProviderId === "hark") {
    const activeHark = state.accounts.find(
      (a) => a.providerId === "hark" && a.uuid === state.activeAccount?.uuid
    );
    if (activeHark && state.harkBrowserWaitingUuid === activeHark.uuid) {
      return `
        <main class="right-placeholder">
          <div class="stage-card cue-stage-card" data-hark-uuid="${escapeHtml(activeHark.uuid)}">
            <div class="cue-stage-spinner">
              <div class="stage-logo-tile">${renderProviderLogo(provider)}</div>
            </div>
            <div class="placeholder-title">${tHtml("正在等待系统浏览器完成授权…")}</div>
            <div class="placeholder-desc">${tHtml("请在默认浏览器中选择登录账号，授权完成后将自动同步会话并返回「叠号」。")}</div>
            <div class="progress-track"><div class="progress-bar"></div></div>
            ${harkStageError ? `<div class="update-error-box" role="alert">${escapeHtml(harkStageError)}</div>` : ""}
            <div class="cue-stage-actions">
              <button id="hark-cancel-waiting-btn" class="btn primary" type="button" ${harkStageBusy ? "disabled" : ""}>${tHtml("返回登录页")}</button>
              <button id="hark-reopen-browser-btn" class="btn" type="button" ${harkStageBusy ? "disabled" : ""}>${tHtml("重新打开默认浏览器")}</button>
            </div>
          </div>
        </main>
      `;
    }
  }

  if (provider.id === "xiaodou" && state.activeAccount?.providerId === "xiaodou") {
    const activeXd = state.accounts.find(
      (a) => a.providerId === "xiaodou" && a.uuid === state.activeAccount?.uuid
    );
    if (activeXd) {
      if (activeXd.authState === "authenticated") {
        return renderNativeDirectStageCard(state, provider, activeXd, false);
      }
      return `
        <main class="right-placeholder">
          ${renderNativeDirectStageCard(state, provider, activeXd, false)}
        </main>
      `;
    }
  }

  if (provider.id === "dot" && state.activeAccount?.providerId === "dot") {
    const activeDot = state.accounts.find(
      (a) => a.providerId === "dot" && a.uuid === state.activeAccount?.uuid
    );
    if (activeDot) {
      if (activeDot.authState === "authenticated") {
        return renderNativeDirectStageCard(state, provider, activeDot, false);
      }
      return `
        <main class="right-placeholder">
          ${renderNativeDirectStageCard(state, provider, activeDot, false)}
        </main>
      `;
    }
  }

  if (
    (provider.id === "hark" || provider.id === "muse") &&
    state.activeAccount?.providerId === provider.id
  ) {
    const activeAcc = state.accounts.find(
      (a) => a.providerId === provider.id && a.uuid === state.activeAccount?.uuid
    );
    if (usesNativeDirectStage(activeAcc)) {
      return renderNativeDirectStageCard(state, provider, activeAcc!, false);
    }
  }

  if (!provider.enabled) {
    return `
      <main class="right-placeholder">
        <div class="stage-card">
          <div class="stage-logo-tile">${renderProviderLogo(provider)}</div>
          <div class="placeholder-title">${tHtml("{0} · 待接入", escapeHtml(provider.name))}</div>
          <div class="placeholder-desc">${tHtml("首版暂未启用应用内嵌会话。访问官网不会覆盖上次已打开的账号记录。")}</div>
          <button id="stage-open-site-btn" class="btn primary" type="button">${tHtml("打开 {0} 官网", escapeHtml(t(provider.shortName)))}</button>
        </div>
      </main>
    `;
  }

  return `
    <main class="right-placeholder">
      <div class="stage-card">
        <div class="stage-logo-tile">${renderProviderLogo(provider)}</div>
        <div class="placeholder-title">${escapeHtml(provider.name)}</div>
        <div class="placeholder-desc">${tHtml("从左侧选择一个账号进入对话，或新建账号开启独立隔离登录。")}</div>
        <button id="stage-add-btn" class="btn primary" type="button">${tHtml("+ 新增 {0} 账号", escapeHtml(t(provider.shortName)))}</button>
      </div>
    </main>
  `;
}

async function openCreateGroupModal(state: ManagerSnapshot): Promise<void> {
  groupMemberSearchQuery = "";
  await setModal({
    kind: "group",
    nameDraft: t("群聊 {0}", state.groupChats.length + 1),
    selectedMembers: [],
    leaderDraft: null,
    summarizersDraft: [],
    useSideChatDraft: true,
  });
}

/** Stack v0.5.7 (item 8): turn a picked image into a square 256x256 JPEG
 * data URL for the group photo. Crops in the browser with a canvas (cover
 * fit); the result is stored locally in the group record, never uploaded.
 * Returns null when the file can't be read or decoded. */
async function processGroupAvatarFile(file: File): Promise<string | null> {
  try {
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.onerror = () => reject(new Error("read"));
      reader.readAsDataURL(file);
    });
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const im = new Image();
      im.onload = () => resolve(im);
      im.onerror = () => reject(new Error("decode"));
      im.src = dataUrl;
    });
    const size = 256;
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    const scale = Math.max(size / img.naturalWidth, size / img.naturalHeight);
    const w = img.naturalWidth * scale;
    const h = img.naturalHeight * scale;
    ctx.drawImage(img, (size - w) / 2, (size - h) / 2, w, h);
    return canvas.toDataURL("image/jpeg", 0.85);
  } catch {
    return null;
  }
}

async function openEditGroupModal(group: GroupChatRecord): Promise<void> {
  groupMemberSearchQuery = "";
  await setModal({
    kind: "group",
    group,
    nameDraft: group.name,
    selectedMembers: group.members.map((m) => ({ providerId: m.providerId, uuid: m.uuid })),
    leaderDraft: group.leader ?? null,
    summarizersDraft: [...(group.summarizers ?? [])],
    useSideChatDraft: group.useSideChat !== false,
  });
}

/** Stack v0.5.9 (F-1/F-2): per-member role picks in the create/edit
 * group modal — one leader (crown) and any number of rotating summarizers
 * (checkboxes, order badges show the rotation order). Roles only apply to
 * selected members; deselecting a member drops its roles. */
function renderGroupRolesSection(
  gModal: Extract<ModalMode, { kind: "group" }>,
  state: ManagerSnapshot
): string {
  const selected = gModal.selectedMembers;
  // Stack v0.5.17 (a-3): don't hide the section before members are
  // picked — show the title + a hint instead.
  if (selected.length === 0) {
    return `
    <div id="group-roles-section" class="group-roles-section">
      <div class="group-roles-title">${tHtml("群角色")}</div>
      <div class="modal-hint">${tHtml("先选成员，再在这里设置角色。")}</div>
    </div>`;
  }
  const rows = selected
    .map((m) => {
      const meta = resolveMemberMeta(state, m);
      const alias = displayAccountAlias(meta.alias);
      const isLeader = Boolean(
        gModal.leaderDraft && sameAccountKey(gModal.leaderDraft, m)
      );
      const sumIdx = (gModal.summarizersDraft ?? []).findIndex((s) =>
        sameAccountKey(s, m)
      );
      return `
        <div class="group-role-row">
          ${renderMemberAvatarNode(state, meta.acc, alias, "mini", meta.ext?.kind)}
          <span class="group-role-name">${escapeHtml(shortMemberDisplayName(alias))}</span>
          <button class="group-role-btn ${isLeader ? "active" : ""}" data-set-leader-provider="${escapeHtml(m.providerId)}" data-set-leader-uuid="${escapeHtml(m.uuid)}" title="${escapeHtml(isLeader ? t("取消 leader") : t("设为 leader"))}" type="button">${ICON_CROWN}</button>
          <button class="group-role-btn ${sumIdx >= 0 ? "active" : ""}" data-toggle-summarizer-provider="${escapeHtml(m.providerId)}" data-toggle-summarizer-uuid="${escapeHtml(m.uuid)}" title="${escapeHtml(sumIdx >= 0 ? t("取消总结人") : t("设为总结人"))}" type="button">${sumIdx >= 0 ? `<span class="group-role-order">${sumIdx + 1}</span>` : ""}<span>${tHtml("总结人")}</span></button>
        </div>`;
    })
    .join("");
  return `
    <div id="group-roles-section" class="group-roles-section">
      <div class="group-roles-title">${tHtml("群角色")}</div>
      <!-- Stack v0.5.17 (a-3): what Leader / summarizer actually do. -->
      <div class="modal-hint">${tHtml("Leader 先拆分任务，总结人轮流汇总回答。")}</div>
      <div class="group-roles-list">${rows}</div>
      <!-- Stack v0.5.15 (§13a): one concise line instead of three —
           the third line described the deleted split-task flow. -->
      <div class="modal-hint">${tHtml("Leader 只能有一位：点其他成员可更换 leader。")} ${tHtml("总结人可以有多位，轮流汇总回答。")}</div>
    </div>`;
}

/** Re-render just the roles section after a role toggle / member
 * deselect, without a full modal re-render (which would drop the member
 * search input focus). */
function refreshGroupRolesSection(state: ManagerSnapshot): void {
  const el = document.querySelector("#group-roles-section");
  if (modal.kind !== "group") {
    el?.remove();
    return;
  }
  const html = renderGroupRolesSection(modal, state);
  if (!html) {
    el?.remove();
    return;
  }
  if (el) {
    el.outerHTML = html;
  } else {
    const picker = document.querySelector(".group-member-picker");
    picker?.insertAdjacentHTML("afterend", html);
  }
  bindGroupRoleButtons(state);
}

/** Stack v0.5.15 (§13b): the create/edit side-chat rows, extracted so
 * they can be refreshed in place like the roles section (below). */
function renderGroupCreateSideChatRow(
  gModal: Extract<ModalMode, { kind: "group" }>,
  saving: boolean
): string {
  if (gModal.group) return "";
  if (
    !gModal.selectedMembers.some(
      (m) => m.providerId === "muse" || m.providerId === "dot"
    )
  )
    return "";
  return `
    <div id="modal-group-create-side-chat-row" class="group-modal-side-chat-row">
      <button id="modal-group-create-side-chat-btn" class="btn ${(gModal.useSideChatDraft ?? true) ? "active" : ""}" type="button" ${saving ? "disabled" : ""}>${escapeHtml((gModal.useSideChatDraft ?? true) ? `✓ ${t("侧边对话")}` : t("侧边对话"))}</button>
      <button id="modal-group-create-main-chat-btn" class="btn ${!(gModal.useSideChatDraft ?? true) ? "active" : ""}" type="button" ${saving ? "disabled" : ""}>${escapeHtml(!(gModal.useSideChatDraft ?? true) ? `✓ ${t("主对话")}` : t("主对话"))}</button>
      <span class="modal-desc">${tHtml("Muse / Dot 成员在该群的专属对话里回答；关闭则在主对话里回答。小豆始终用侧边对话；Hark / Cue 始终用主对话。")}</span>
    </div>`;
}

function renderGroupEditSideChatRow(
  gModal: Extract<ModalMode, { kind: "group" }>,
  state: ManagerSnapshot,
  saving: boolean
): string {
  if (!gModal.group) return "";
  const avatarGroup =
    state.groupChats.find((x) => x.id === gModal.group!.id) ?? gModal.group;
  if (
    !gModal.selectedMembers.some(
      (m) => m.providerId === "muse" || m.providerId === "dot"
    )
  )
    return "";
  return `
    <div id="modal-group-edit-side-chat-row" class="group-modal-side-chat-row">
      <button id="modal-group-side-chat-btn" class="btn ${avatarGroup.useSideChat !== false ? "active" : ""}" type="button" data-group-id="${escapeHtml(avatarGroup.id)}" ${saving ? "disabled" : ""}>${escapeHtml(avatarGroup.useSideChat !== false ? `✓ ${t("侧边对话")}` : t("侧边对话"))}</button>
      <span class="modal-desc">${tHtml("Muse / Dot 成员在该群的专属对话里回答；关闭则在主对话里回答。小豆始终用侧边对话；Hark / Cue 始终用主对话。")}</span>
    </div>`;
}

/** Stack v0.5.15 (§13b): refresh the side/main chat rows in place after
 * a member is picked / unpicked. ROOT CAUSE of the v0.5.14 "missing
 * option": the member toggle handler updates the modal DOM in place
 * (no full re-render, to keep the search input focused), so the
 * conditionally-rendered rows never appeared after picking the first
 * Muse/Dot member. The roles section already had this treatment
 * (refreshGroupRolesSection); the side-chat rows did not. */
function refreshGroupSideChatRows(state: ManagerSnapshot): void {
  const drop = (id: string) => document.querySelector(id)?.remove();
  if (modal.kind !== "group") {
    drop("#modal-group-create-side-chat-row");
    drop("#modal-group-edit-side-chat-row");
    return;
  }
  const gModal = modal;
  const saving = Boolean(gModal.saving);
  const anchor = (): Element | null =>
    document.querySelector("#group-roles-section") ??
    document.querySelector(".group-member-picker");
  const place = (id: string, html: string) => {
    const el = document.querySelector(id);
    if (!html) {
      el?.remove();
      return;
    }
    if (el) el.outerHTML = html;
    else anchor()?.insertAdjacentHTML("afterend", html);
  };
  place(
    "#modal-group-create-side-chat-row",
    renderGroupCreateSideChatRow(gModal, saving)
  );
  place(
    "#modal-group-edit-side-chat-row",
    renderGroupEditSideChatRow(gModal, state, saving)
  );
  // Re-bind the fresh buttons (outerHTML replacement drops listeners).
  document
    .querySelector("#modal-group-create-side-chat-btn")
    ?.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      modal.useSideChatDraft = true;
      render();
    });
  document
    .querySelector("#modal-group-create-main-chat-btn")
    ?.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      modal.useSideChatDraft = false;
      render();
    });
  document
    .querySelector("#modal-group-side-chat-btn")
    ?.addEventListener("click", async () => {
      const el = document.querySelector(
        "#modal-group-side-chat-btn"
      ) as HTMLElement | null;
      const gid = el?.dataset.groupId || state.activeGroupId;
      const g = state.groupChats.find((x) => x.id === gid);
      if (!g) return;
      await callCommand("set_group_side_chat", {
        groupId: g.id,
        enabled: g.useSideChat === false,
      });
    });
}

function bindGroupRoleButtons(state: ManagerSnapshot): void {
  document.querySelectorAll<HTMLButtonElement>("[data-set-leader-provider]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      const pid = btn.dataset.setLeaderProvider;
      const uuid = btn.dataset.setLeaderUuid;
      if (!pid || !uuid) return;
      const key: AccountKey = { providerId: pid, uuid };
      if (modal.leaderDraft && sameAccountKey(modal.leaderDraft, key)) {
        modal.leaderDraft = null;
      } else if (modal.leaderDraft) {
        const alias = displayAccountAlias(resolveMemberMeta(state, key).alias);
        if (!window.confirm(t("确定把 leader 换成「{0}」吗？", alias))) return;
        modal.leaderDraft = key;
      } else {
        modal.leaderDraft = key;
      }
      refreshGroupRolesSection(state);
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-toggle-summarizer-provider]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      const pid = btn.dataset.toggleSummarizerProvider;
      const uuid = btn.dataset.toggleSummarizerUuid;
      if (!pid || !uuid) return;
      const list = modal.summarizersDraft ?? (modal.summarizersDraft = []);
      const idx = list.findIndex((s) => s.providerId === pid && s.uuid === uuid);
      if (idx >= 0) list.splice(idx, 1);
      else list.push({ providerId: pid, uuid });
      refreshGroupRolesSection(state);
    });
  });
}

/** Stack v0.5.9 (F-2): display alias of the next on-duty summarizer, or
 * null when the group has no summarizers. */
function nextSummarizerAlias(group: GroupChatRecord, state: ManagerSnapshot): string | null {
  const list = group.summarizers ?? [];
  if (list.length === 0) return null;
  const key = list[(group.summarizerIndex ?? 0) % list.length];
  return displayAccountAlias(resolveMemberMeta(state, key).alias);
}

function renderNextSummarizerLine(group: GroupChatRecord, state: ManagerSnapshot): string {
  const alias = nextSummarizerAlias(group, state);
  if (!alias) return "";
  return `<div class="wx-drawer-next-summarizer">${escapeHtml(t("下一个总结人：{0}", alias))}</div>`;
}

async function openGroupKnowledgeModal(
  group: GroupChatRecord,
  tab: "context" | "skills" | "roles" | "adapters" | "memory" = "context"
): Promise<void> {
  await setModal({
    kind: "group-knowledge",
    group,
    tab,
    contextDraft: group.sharedContext ?? "",
    memoryDraft: group.memory ?? "",
    autoMemory: group.autoMemory ?? true,
    skillsDraft: (group.sharedSkills ?? []).map((s) => ({ ...s })),
    rolesDraft: (group.memberRoles ?? []).map((r) => ({
      member: { ...r.member },
      role: r.role,
      cueAgentUid: r.cueAgentUid ?? null,
    })),
    skillNameDraft: "",
    skillDescDraft: "",
    skillContentDraft: "",
    editingSkillId: null,
    adaptersSnap: null,
    adaptersJsonDraft: "",
    adaptersLoaded: false,
  });
}

async function openExternalAgentsModal(editAgent?: ExternalAgentRecord): Promise<void> {
  await setModal({
    kind: "external-agents",
    editingId: editAgent?.id ?? null,
    formKind: editAgent?.kind ?? "openai_api",
    nameDraft: editAgent?.name ?? "",
    baseUrlDraft: editAgent?.baseUrl ?? "",
    apiKeyDraft: editAgent?.apiKey ?? "",
    modelDraft: editAgent?.model ?? "",
    commandDraft: editAgent?.command ?? "",
    argsDraft: editAgent ? editAgent.args.join(" ") : "",
    workdirDraft: editAgent?.workdir ?? "",
  });
}

function isAsciiWordChar(ch: string | undefined): boolean {
  return Boolean(ch && /^[A-Za-z0-9_]$/.test(ch));
}

const ALL_MENTION_KEYWORDS = ["全体成员", "所有人", "全体", "all"];

/** Stack v0.5.7 (item 4): is this member a DeepSeek WEB account (custom
 * site pointing at chat.deepseek.com)? Such members are inactive in groups
 * since v0.5.7 — the protocol path was removed after it got the user's
 * account suspended. 1-on-1 webview login is unaffected. */
function isDeepSeekWebMember(state: ManagerSnapshot, key: AccountKey): boolean {
  const prov = state.providers.find((p) => p.id === key.providerId);
  if (!prov?.entryUrl) return false;
  try {
    return new URL(prov.entryUrl).hostname.toLowerCase() === "chat.deepseek.com";
  } catch {
    return false;
  }
}

function memberProviderTag(providerId: string): string {
  if (providerId === "muse") return "Muse";
  if (providerId === "hark") return "Hark";
  if (providerId === "cue") return "Cue";
  if (providerId === "xiaodou") return "Xiaodou";
  if (providerId === "dot") return "Dot";
  if (providerId === "api") return "API";
  if (providerId === "cli") return "CLI";
  return providerId;
}

function scanTextMentions<T extends { alias: string; providerShort?: string; key?: AccountKey }>(
  text: string,
  members: T[]
): Array<{ start: number; end: number; isAll: boolean; member?: T }> {
  const tokenEntries: Array<{ token: string; member: T }> = [];
  for (const m of members) {
    const trimmed = m.alias.trim();
    if (!trimmed) continue;
    const tag = m.providerShort ?? (m.key ? memberProviderTag(m.key.providerId) : "");
    if (tag) {
      tokenEntries.push({ token: `${trimmed}(${tag})`, member: m });
      tokenEntries.push({ token: `${tag}:${trimmed}`, member: m });
    }
    tokenEntries.push({ token: trimmed, member: m });
  }
  tokenEntries.sort((a, b) => b.token.length - a.token.length);
  const hits: Array<{ start: number; end: number; isAll: boolean; member?: T }> = [];
  let i = 0;
  while (i < text.length) {
    if (text[i] !== "@" || (i > 0 && isAsciiWordChar(text[i - 1]))) {
      i += 1;
      continue;
    }
    const rest = text.slice(i + 1);
    const restLower = rest.toLowerCase();
    let matched = false;
    for (const kw of ALL_MENTION_KEYWORDS) {
      if (restLower.startsWith(kw)) {
        const after = rest[kw.length];
        if (!isAsciiWordChar(after)) {
          hits.push({ start: i, end: i + 1 + kw.length, isAll: true });
          i += 1 + kw.length;
          matched = true;
          break;
        }
      }
    }
    if (matched) continue;
    for (const item of tokenEntries) {
      const alias = item.token;
      if (restLower.startsWith(alias.toLowerCase())) {
        const after = rest[alias.length];
        const lastAliasChar = alias[alias.length - 1];
        if (!(isAsciiWordChar(lastAliasChar) && isAsciiWordChar(after))) {
          hits.push({ start: i, end: i + 1 + alias.length, isAll: false, member: item.member });
          i += 1 + alias.length;
          matched = true;
          break;
        }
      }
    }
    if (!matched) {
      i += 1;
    }
  }
  return hits;
}

function extractComposerAtMentions(
  text: string,
  members: Array<{ key: AccountKey; alias: string; providerShort?: string }>
): { hasMention: boolean; isAll: boolean; targets: AccountKey[]; labels: string[] } {
  const hits = scanTextMentions(text, members);
  if (hits.length === 0) {
    return { hasMention: false, isAll: false, targets: [], labels: [] };
  }
  if (hits.some((h) => h.isAll)) {
    return { hasMention: true, isAll: true, targets: [], labels: [t("全体成员")] };
  }
  const aliasCounts = new Map<string, number>();
  for (const m of members) {
    const k = m.alias.trim().toLowerCase();
    aliasCounts.set(k, (aliasCounts.get(k) ?? 0) + 1);
  }
  const targets: AccountKey[] = [];
  const labels: string[] = [];
  for (const h of hits) {
    if (h.member && !targets.some((t) => sameAccountKey(t, h.member!.key))) {
      targets.push(h.member.key);
      const dup = (aliasCounts.get(h.member.alias.trim().toLowerCase()) ?? 0) > 1;
      const tag = h.member.providerShort ?? memberProviderTag(h.member.key.providerId);
      labels.push(dup ? `${h.member.alias}(${tag})` : h.member.alias);
    }
  }
  return { hasMention: targets.length > 0, isAll: false, targets, labels };
}

function renderPlainTextWithMentions(content: string, memberAliases: string[]): string {
  const hits = scanTextMentions(
    content,
    memberAliases.map((alias) => ({ alias }))
  );
  if (hits.length === 0) {
    return escapeHtml(content);
  }
  let out = "";
  let cursor = 0;
  for (const hit of hits) {
    if (hit.start > cursor) {
      out += escapeHtml(content.slice(cursor, hit.start));
    }
    out += `<span class="group-mention-tag">${escapeHtml(content.slice(hit.start, hit.end))}</span>`;
    cursor = hit.end;
  }
  if (cursor < content.length) {
    out += escapeHtml(content.slice(cursor));
  }
  return out;
}

// Stack v0.5.22 (F3 bonus): bare-domain linkifier — same strict rule as
// the Rust scanner (muse_scan_bare_domain): 2+ labels, alphabetic TLD
// (2+ chars), TLD not a file extension (so "file.md" / "foto.png" are
// not links), optional :port and /path. The boundary lookbehind keeps
// e-mails and schemed URLs out (they are handled elsewhere).
const FILE_EXT_TLDS = new Set([
  "md", "txt", "pdf", "png", "jpg", "jpeg", "gif", "webp", "mp4", "mov",
  "zip", "doc", "docx", "xls", "xlsx", "json", "xml", "html", "css", "js",
  "ts", "bin", "exe", "apk", "mp3", "wav", "csv", "ppt", "pptx", "rar",
  "7z", "gz", "tar", "svg", "ico", "bmp", "tif", "tiff", "avi", "mkv",
  "webm", "opus", "flac", "epub", "mobi", "rtf", "odt", "ods", "odp",
  "sql", "db", "log", "sh", "py", "rs", "go", "java", "c", "cpp", "h",
  "yaml", "yml", "toml", "ini", "cfg", "lock",
]);
const BARE_DOMAIN_SPLIT =
  /(?<![A-Za-z0-9._\-@/:])((?:[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z]{2,}(?::\d{1,5})?(?:\/[^\s<>\]"']*)?)/g;
const BARE_DOMAIN_FULL =
  /^(?:[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z]{2,}(?::\d{1,5})?(?:\/[^\s<>\]"']*)?$/;
function bareDomainHref(token: string): { href: string; display: string; tail: string } | null {
  let clean = token;
  let tail = "";
  const punctMatch = /([.,;:!?。，；：！？】）》」』>]+)$/.exec(clean);
  if (punctMatch) {
    clean = clean.slice(0, -punctMatch[1].length);
    tail = punctMatch[1];
  }
  while (clean.endsWith(")")) {
    const opens = (clean.match(/\(/g) ?? []).length;
    const closes = (clean.match(/\)/g) ?? []).length;
    if (closes > opens) {
      clean = clean.slice(0, -1);
      tail = ")" + tail;
    } else {
      break;
    }
  }
  if (!BARE_DOMAIN_FULL.test(clean)) {
    return null;
  }
  const hostPart = clean.split(/[/:]/)[0];
  const labels = hostPart.split(".");
  const tld = (labels[labels.length - 1] ?? "").toLowerCase();
  if (tld.length < 2 || !/^[a-z]+$/.test(tld) || FILE_EXT_TLDS.has(tld)) {
    return null;
  }
  return { href: `https://${clean}`, display: clean, tail };
}

function renderInlineMarkdown(text: string, memberAliases: string[]): string {
  const codeSegments = text.split(/(`[^`\n]+`)/g);
  return codeSegments
    .map((seg) => {
      if (seg.startsWith("`") && seg.endsWith("`") && seg.length >= 2) {
        return `<code class="md-inline-code">${escapeHtml(seg.slice(1, -1))}</code>`;
      }
      const linkSegments = seg.split(/(\[[^\]\n]+\]\(https?:\/\/[^\s)]+\))/g);
      return linkSegments
        .map((part) => {
          const lm = /^\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)$/.exec(part);
          if (lm) {
            return `<a class="md-link" href="${escapeHtml(lm[2])}" target="_blank" rel="noopener noreferrer">${renderPlainTextWithMentions(lm[1], memberAliases)}</a>`;
          }
          const urlSegments = part.split(/(https?:\/\/[^\s<>\]"']+)/g);
          return urlSegments
            .map((uSeg) => {
              if (/^https?:\/\//i.test(uSeg)) {
                let cleanUrl = uSeg;
                let tail = "";
                const punctMatch = /([.,;:!?。，；：！？】）》」』>]+)$/.exec(cleanUrl);
                if (punctMatch) {
                  cleanUrl = cleanUrl.slice(0, -punctMatch[1].length);
                  tail = punctMatch[1];
                }
                while (cleanUrl.endsWith(")")) {
                  const opens = (cleanUrl.match(/\(/g) ?? []).length;
                  const closes = (cleanUrl.match(/\)/g) ?? []).length;
                  if (closes > opens) {
                    cleanUrl = cleanUrl.slice(0, -1);
                    tail = ")" + tail;
                  } else {
                    break;
                  }
                }
                if (/^https?:\/\/\S+$/i.test(cleanUrl)) {
                  return `<a class="md-link" href="${escapeHtml(cleanUrl)}" target="_blank" rel="noopener noreferrer">${escapeHtml(cleanUrl)}</a>${escapeHtml(tail)}`;
                }
              }
              // Stack v0.5.22 (F3 bonus): bare domains in the same
              // segment are linkified too (facebook.com -> https://...).
              const bareSegments = uSeg.split(BARE_DOMAIN_SPLIT);
              if (bareSegments.length > 1) {
                return bareSegments
                  .map((bSeg) => {
                    const bare = bareDomainHref(bSeg);
                    if (bare) {
                      return `<a class="md-link" href="${escapeHtml(bare.href)}" target="_blank" rel="noopener noreferrer">${escapeHtml(bare.display)}</a>${escapeHtml(bare.tail)}`;
                    }
                    let bHtml = renderPlainTextWithMentions(bSeg, memberAliases);
                    bHtml = bHtml.replace(/\*\*([^*\\n]+)\*\*/g, "<strong>$1</strong>");
                    bHtml = bHtml.replace(/~~([^~\\n]+)~~/g, "<del>$1</del>");
                    bHtml = bHtml.replace(/(^|[^*])\*([^*\\n]+)\*(?!\*)/g, "$1<em>$2</em>");
                    return bHtml;
                  })
                  .join("");
              }
              let html = renderPlainTextWithMentions(uSeg, memberAliases);
              html = html.replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>");
              html = html.replace(/~~([^~\n]+)~~/g, "<del>$1</del>");
              html = html.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, "$1<em>$2</em>");
              return html;
            })
            .join("");
        })
        .join("");
    })
    .join("");
}

function renderMarkdownBlocks(segment: string, memberAliases: string[]): string {
  const lines = segment.split("\n");
  const out: string[] = [];
  let i = 0;
  const isTableRow = (s: string) => /^\s*\|.+\|\s*$/.test(s);
  const isTableSep = (s: string) => /^\s*\|?[\s:|-]+\|\s*$/.test(s);

  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i++;
      continue;
    }
    if (/^\s*(?:-{3,}|_{3,}|\*{3,})\s*$/.test(line)) {
      out.push(`<hr class="md-hr" />`);
      i++;
      continue;
    }
    const hm = /^\s*(#{1,6})\s+(.+?)\s*$/.exec(line);
    if (hm) {
      const level = hm[1].length;
      out.push(`<h${level} class="md-h md-h${level}">${renderInlineMarkdown(hm[2], memberAliases)}</h${level}>`);
      i++;
      continue;
    }
    if (i + 1 < lines.length && isTableRow(line) && isTableSep(lines[i + 1])) {
      const parseRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim());
      const headers = parseRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && isTableRow(lines[i])) {
        rows.push(parseRow(lines[i]));
        i++;
      }
      out.push(
        `<div class="md-table-wrap"><table class="md-table"><thead><tr>${headers
          .map((h) => `<th>${renderInlineMarkdown(h, memberAliases)}</th>`)
          .join("")}</tr></thead><tbody>${rows
          .map(
            (r) =>
              `<tr>${headers
                .map((_, idx) => `<td>${renderInlineMarkdown(r[idx] ?? "", memberAliases)}</td>`)
                .join("")}</tr>`
          )
          .join("")}</tbody></table></div>`
      );
      continue;
    }
    if (/^\s*>\s?/.test(line)) {
      const qLines: string[] = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
        qLines.push(lines[i].replace(/^\s*>\s?/, ""));
        i++;
      }
      out.push(`<blockquote class="md-quote">${renderInlineMarkdown(qLines.join("\n"), memberAliases)}</blockquote>`);
      continue;
    }
    if (/^\s*[-*+]\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*+]\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*[-*+]\s+/, ""));
        i++;
      }
      out.push(
        `<ul class="md-list">${items
          .map((it) => `<li>${renderInlineMarkdown(it, memberAliases)}</li>`)
          .join("")}</ul>`
      );
      continue;
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*\d+\.\s+/, ""));
        i++;
      }
      out.push(
        `<ol class="md-list">${items
          .map((it) => `<li>${renderInlineMarkdown(it, memberAliases)}</li>`)
          .join("")}</ol>`
      );
      continue;
    }
    const pLines: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^\s*(?:#{1,6}\s+|>\s?|[-*+]\s+|\d+\.\s+|(?:-{3,}|_{3,}|\*{3,})\s*$)/.test(lines[i]) &&
      !(i + 1 < lines.length && isTableRow(lines[i]) && isTableSep(lines[i + 1]))
    ) {
      pLines.push(lines[i]);
      i++;
    }
    out.push(`<p class="md-p">${renderInlineMarkdown(pLines.join("\n"), memberAliases)}</p>`);
  }
  return out.join("");
}

function renderMessageTextWithMentions(content: string, memberAliases: string[]): string {
  const normalized = content.replace(/\r\n/g, "\n");
  const fenceRegex = /```([a-zA-Z0-9_.+-]*)[ \t]*\n([\s\S]*?)```/g;
  let out = "";
  let cursor = 0;
  let match: RegExpExecArray | null;
  while ((match = fenceRegex.exec(normalized)) !== null) {
    if (match.index > cursor) {
      out += renderMarkdownBlocks(normalized.slice(cursor, match.index), memberAliases);
    }
    const lang = match[1]?.trim() || "text";
    const code = match[2].replace(/\n$/, "");
    out += `<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">${escapeHtml(lang)}</span><button class="md-copy-code-btn" type="button">${tHtml("复制代码")}</button></div><pre class="md-pre"><code>${escapeHtml(code)}</code></pre></div>`;
    cursor = match.index + match[0].length;
  }
  const tail = normalized.slice(cursor);
  const openMatch = /```([a-zA-Z0-9_.+-]*)[ \t]*\n([\s\S]*)$/.exec(tail);
  if (openMatch) {
    const before = tail.slice(0, openMatch.index);
    if (before) {
      out += renderMarkdownBlocks(before, memberAliases);
    }
    const lang = openMatch[1]?.trim() || "text";
    const code = openMatch[2];
    out += `<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">${escapeHtml(lang)}</span><button class="md-copy-code-btn" type="button">${tHtml("复制代码")}</button></div><pre class="md-pre"><code>${escapeHtml(code)}</code></pre></div>`;
  } else if (tail) {
    out += renderMarkdownBlocks(tail, memberAliases);
  }
  return out || renderPlainTextWithMentions(content, memberAliases);
}

function formatReviewStageChain(labels: string[]): string {
  if (labels.length < 2) return "";
  return labels
    .map((label, idx) => {
      const stage =
        idx === 0
          ? t("初稿")
          : idx === labels.length - 1 && labels.length >= 3
            ? t("综合定稿")
            : t("交叉评审");
      return `${label}（${stage}）`;
    })
    .join(" → ");
}

function formatComposerHintText(
  draft: string,
  selectedTargets: AccountKey[],
  members: Array<{ key: AccountKey; alias: string; categoryId: string }>,
  workflowMode: GroupWorkflowMode = "parallel",
  maxRelayHops = 2,
  selectedAutoChannels: Array<{ id: string; label: string }> = [],
  // Stack v0.5.17 (b-3): precomputed @mention scan from the input
  // handler, so one keystroke costs one scan instead of three.
  precomputedInline?: ReturnType<typeof extractComposerAtMentions>
): string {
  const inline = precomputedInline ?? extractComposerAtMentions(draft, members);
  const modeSuffix =
    workflowMode === "review"
      ? t(" · 评审流（初稿 → 评审 → 定稿）")
      : workflowMode === "a2a_relay"
        ? t(" · A2A接力（最多 {0} 跳）", maxRelayHops)
        : "";
  if (inline.hasMention) {
    if (inline.isAll) {
      return t("检测到 @全体成员：将按排队限流向全员转发{0}", modeSuffix);
    }
    const inlineCats = new Set(
      inline.targets
        .map((tk) => members.find((m) => sameAccountKey(m.key, tk))?.categoryId)
        .filter((x): x is string => Boolean(x))
    );
    const extraAuto = selectedAutoChannels.filter((c) => !inlineCats.has(c.id));
    if (workflowMode === "review") {
      const reviewLabels = [
        ...inline.labels.map((l) => `@${l}`),
        ...extraAuto.map((c) => t("{0}(自动)", c.label)),
      ];
      if (reviewLabels.length >= 2) {
        return t("检测到正文 @，评审流顺序：{0}", formatReviewStageChain(reviewLabels));
      }
    }
    if (extraAuto.length > 0) {
      return t("检测到正文 @{0}：将同时转发给 {1}{2}", inline.labels.join("、@"), extraAuto
        .map((c) => t("{0}(自动选号)", c.label))
        .join("、"), modeSuffix);
    }
    return t("检测到正文 @{0}：将仅转发给被提及成员{1}", inline.labels.join("、@"), modeSuffix);
  }
  const hasExplicit = selectedTargets.length > 0;
  const hasAuto = selectedAutoChannels.length > 0;
  if (hasExplicit || hasAuto) {
    const parts: string[] = [];
    for (const t of selectedTargets) {
      parts.push(
        `@${members.find((m) => sameAccountKey(m.key, t))?.alias ?? t.uuid.slice(0, 6)}`
      );
    }
    for (const ac of selectedAutoChannels) {
      parts.push(t("{0}(自动按额度选号)", ac.label));
    }
    if (workflowMode === "review" && parts.length >= 2) {
      return t("评审流顺序：{0}", formatReviewStageChain(parts));
    }
    return t("仅向 {0} 发送{1}", parts.join("、"), modeSuffix);
  }
  if (workflowMode === "review") {
    return t("评审流模式：按成员顺序串行执行（初稿 → 交叉评审 → 综合定稿）；按顺序点选上方成员或在正文按顺序 @ 可自定义先后顺序");
  }
  if (workflowMode === "a2a_relay") {
    return t("A2A 接力模式：成员回复正文包含 @成员 将自动触发下一跳（上限 {0} 跳）", maxRelayHops);
  }
  return t("向全体成员发送（输入 @ 可点名，Enter 发送，Shift+Enter 换行）");
}

/** Stack v0.5.5: one-line explanation shown under the mode segmented control. */
function formatModeExplainer(workflowMode: GroupWorkflowMode): string {
  if (workflowMode === "review") {
    return t("评审流：初稿 → 依次评审 → 定稿；有 Leader 时先出任务计划再派发子任务");
  }
  if (workflowMode === "a2a_relay") {
    return t("A2A 接力：Leader 开场，回复含 @ 时自动触发下一跳；讨论卡住时 Leader 以主持人身份指定下一位");
  }
  return t("并行：所有成员同时作答");
}

/**
 * Stack v0.5.6: split a backend group-error into its stable sentinel code
 * and an optional raw diagnostic (`<code>||<HTTP status · body snippet>`,
 * attached by the Rust protocol layer). The diagnostic never contains a
 * token; it is shown when the user taps "Lihat" on the error bubble.
 */
function splitGroupErrorDiag(err: string): { code: string; diag: string } {
  const idx = err.indexOf("||");
  if (idx < 0) return { code: err, diag: "" };
  return { code: err.slice(0, idx), diag: err.slice(idx + 2) };
}

/**
 * Stack v0.5.5: translate backend group-error codes into the user's language.
 * The Rust side stores stable sentinel codes (and older builds stored the
 * raw Chinese strings); both map to localized messages here.
 * Stack v0.5.6: the error may carry a raw diagnostic after "||" — it is
 * stripped here (see splitGroupErrorDiag) and never shown as the message.
 */
function localizeGroupError(err: string): string {
  const { code, diag } = splitGroupErrorDiag(err);
  const e = code;
  // Stack v0.5.26 (W4/B6 + A4 frontend): token / VM errors get their own
  // branch (W2 maps them to NeedsAuth in Rust). The raw diagnosis after
  // `||` is appended for these two kinds only, so the user sees the
  // concrete cause (e.g. HTTP 401) instead of a bare "login expired".
  const lower = e.toLowerCase();
  const isTokenLike =
    e === "__STACK_ERR_MUSE_TOKEN_INVALID__" ||
    lower.includes("invalid muse token") ||
    lower.includes("token invalid") ||
    lower.includes("token expired") ||
    lower.includes("muse login expired") ||
    // Stack v0.5.26 (W5): the remaining `is_muse_token_error` shapes
    // from Rust (session_manager.rs:5124) — "Muse token request
    // failed", "Muse token server error", "Failed to get the Muse
    // token", "Muse is missing the gateway auth_token", "Missing Muse
    // login cookies". The status NeedsAuth path already shows the auth
    // card for all of these; without these keywords the card text
    // fell through to the raw English string instead of the localized
    // "login expired" message.
    lower.includes("muse token") ||
    lower.includes("auth_token") ||
    lower.includes("missing muse login") ||
    lower.includes("needsauth") ||
    lower.includes("needs_auth") ||
    lower.includes("登录已失效") ||
    lower.includes("会话已失效");
  const isVmLike =
    lower.includes("vm_not_ready") ||
    lower.includes("vm not ready") ||
    lower.includes("虚拟机未就绪");
  if (isTokenLike || isVmLike) {
    const msg = t(
      isVmLike
        ? "登录已过期或虚拟机未就绪，请重新登录该账号后重试"
        : "登录已过期，请重新登录该账号"
    );
    return diag ? `${msg} (${diag})` : msg;
  }
  // Stack v0.5.12 (P0-2): the Muse poller ran but could not pull the
  // reply from the side chat — the message WAS sent; tell the user to
  // retry or read it in the side chat, never the "anggota web" text.
  // Stack v0.5.13 (P0-7): the diagnosis after `||` says which kind of
  // poll failure it was — the history could not be fetched at all
  // ([fetch-gagal], e.g. HTTP 429 / rate limit) vs the history was
  // fetched but the reply was not found in it ([tidak-terdeteksi]).
  if (e === "__STACK_ERR_MUSE_SIDECHAT_POLL__") {
    const { diag } = splitGroupErrorDiag(err);
    if (diag.startsWith("[fetch-gagal]")) {
      return t("Muse 的回复拉取失败：侧边对话历史未能读取（可能是限流或网络问题），请稍后重试");
    }
    if (diag.startsWith("[tidak-terdeteksi]")) {
      return t("Muse 的回复未能在侧边对话历史中找到，请在 Muse 里打开该侧边对话查看，或点「同步回复」重试");
    }
    return t("Muse 的回复未能从侧边对话中拉取，请重试，或在 Muse 里打开该侧边对话查看回复");
  }
  if (
    e === "__STACK_ERR_MOBILE_PROTOCOL_UNSUPPORTED__" ||
    e === "移动端仅支持 Hark / Muse 协议直连或 OpenAI API 成员，请确认账号已登录并开启协议直连"
  ) {
    return t("移动端仅支持 Hark / Muse 协议直连或 OpenAI API 成员，请确认账号已登录并开启协议直连");
  }
  if (
    e === "__STACK_ERR_CUE_PROTOCOL_START__" ||
    e === "Cue 原生协议调用未能启动，请检查账号凭据后重试"
  ) {
    return t("Cue 原生协议调用未能启动，请检查账号凭据后重试");
  }
  if (
    e === "__STACK_ERR_XIAODOU_PROTOCOL_START__" ||
    e === "小豆原生协议调用未能启动，请检查账号 Cookie 后重试"
  ) {
    return t("小豆原生协议调用未能启动，请检查账号 Cookie 后重试");
  }
  if (e === "__STACK_ERR_DEEPSEEK_TOKEN_MISSING__") {
    return t("__STACK_ERR_DEEPSEEK_TOKEN_MISSING__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_SESSION_EXPIRED__") {
    return t("__STACK_ERR_DEEPSEEK_SESSION_EXPIRED__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_POW_FAILED__") {
    return t("__STACK_ERR_DEEPSEEK_POW_FAILED__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_COMPLETION_FAILED__") {
    return t("__STACK_ERR_DEEPSEEK_COMPLETION_FAILED__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_EMPTY_REPLY__") {
    return t("__STACK_ERR_DEEPSEEK_EMPTY_REPLY__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_WAF__") {
    return t("__STACK_ERR_DEEPSEEK_WAF__");
  }
  if (e === "__STACK_ERR_DEEPSEEK_WEB_DISABLED__") {
    return t("DeepSeek 网页版群聊已停用：自动访问有封号风险，请改用 API DeepSeek 成员。");
  }
  if (e === "__STACK_ERR_STAGE_TIMEOUT__") {
    return t("该阶段回复超时，已跳过");
  }
  // Stack v0.5.33 (R2): Queued-at-restart is "never dispatched", not a
  // cut-off generation — localized through the locale table.
  if (e === "__STACK_ERR_NOT_DISPATCHED__") {
    return t("尚未发送，应用在发送前已关闭 — 请重试");
  }
  // Stack v0.5.8: safety net for Chinese errors stored by older builds (or
  // from a path the Rust table missed) — exact-match only, then raw passthrough.
  if (KNOWN_CHINESE_GROUP_ERRORS.has(e)) {
    return t(e);
  }
  return e;
}

/** Stack v0.5.26 (W4/B6): same token/VM test as the localizeGroupError
 * branch above, for call sites that need a boolean (Sync classification)
 * instead of a localized string. */
function isTokenLikeGroupError(err: string): boolean {
  const { code } = splitGroupErrorDiag(err);
  const lower = code.toLowerCase();
  return (
    code === "__STACK_ERR_MUSE_TOKEN_INVALID__" ||
    lower.includes("invalid muse token") ||
    lower.includes("token invalid") ||
    lower.includes("token expired") ||
    lower.includes("muse login expired") ||
    // Stack v0.5.26 (W5): same extra shapes as localizeGroupError —
    // keep the two predicates in sync (see the comment there).
    lower.includes("muse token") ||
    lower.includes("auth_token") ||
    lower.includes("missing muse login") ||
    lower.includes("needsauth") ||
    lower.includes("needs_auth") ||
    lower.includes("登录已失效") ||
    lower.includes("会话已失效") ||
    lower.includes("vm_not_ready") ||
    lower.includes("vm not ready") ||
    lower.includes("虚拟机未就绪")
  );
}

/**
 * Stack v0.5.8: Chinese group errors that older builds stored verbatim in
 * group messages. The Rust side translates new errors before storing them;
 * this set covers the ones already sitting in the user's chat history.
 */
const KNOWN_CHINESE_GROUP_ERRORS = new Set([
  "该账号未登录或会话已失效，请前往原生页面重新登录",
  "账号已被移除",
  "未找到对应的群聊",
  "未找到可同步的回复消息",
  "该账号当前处于未登录状态，请先前往登录",
  "所选账号不存在或已被移除",
  "API/CLI 成员不存在或已被移除",
  "未找到对应的外部成员",
  "找不到该回复对应的用户消息",
  "未找到可重试的回复消息",
  "未找到对应的单聊会话记录",
  "未找到对应的 API / CLI 成员配置",
  "未找到对应的 ChatGPT Dot 账号",
  "未找到对应的 Hark 账号",
  "未找到对应的 Cue 账号",
  "未找到对应的小豆账号",
  "账号数量变化，请刷新后重试",
  "所选代理池不存在",
]);

/** Stack v0.5.6: message ids whose raw error diagnostic is expanded. */
const expandedErrorDetailMsgIds = new Set<string>();

/**
 * Stack v0.5.5: grow the group composer textarea to fit its content
 * (up to its CSS max-height, then it scrolls inside). The mobile input
 * used to be a fixed 1-row pill with no grow logic, so long prefilled
 * quick-task templates were clipped at the bottom.
 */
// Stack v0.5.17 (b-3): cache the composer's max-height — getComputedStyle
// forces a synchronous style recalc on every keystroke. Invalidated on
// rotate/resize (handleRotateOrResize), when the CSS max-height can change.
let cachedGroupComposerMaxHeight: number | null = null;

function autoGrowGroupComposerInput(el: HTMLTextAreaElement): void {
  if (cachedGroupComposerMaxHeight === null) {
    const max = Number.parseInt(getComputedStyle(el).maxHeight, 10);
    cachedGroupComposerMaxHeight = Number.isFinite(max) && max > 0 ? max : 132;
  }
  const limit = cachedGroupComposerMaxHeight;
  const prevHeight = el.style.height;
  el.style.height = "auto";
  const nextHeight = `${Math.min(el.scrollHeight, limit)}px`;
  // Only write the height back when it actually changes.
  el.style.height = nextHeight === prevHeight ? prevHeight : nextHeight;
}

function getLatestRoundCompletedReplies(
  state: ManagerSnapshot,
  group: GroupChatRecord
): { userText: string; replies: Array<{ speaker: string; text: string }> } | null {
  let lastUserIdx = -1;
  for (let i = group.messages.length - 1; i >= 0; i -= 1) {
    if (group.messages[i].role === "user") {
      lastUserIdx = i;
      break;
    }
  }
  if (lastUserIdx < 0) return null;
  const replies = group.messages
    .slice(lastUserIdx + 1)
    .filter((m) => m.role === "assistant" && m.status === "done" && m.content.trim().length > 0)
    .map((m) => ({
      speaker: resolveGroupMessageSenderName(state, m),
      text: m.content.trim(),
    }));
  if (replies.length === 0) return null;
  return { userText: group.messages[lastUserIdx].content.trim(), replies };
}

function renderGroupRightStage(state: ManagerSnapshot): string {
  const activeGroup = state.activeGroupId
    ? state.groupChats.find((g) => g.id === state.activeGroupId)
    : undefined;

  if (!activeGroup) {
    return `
      <main class="right-placeholder">
        <div class="stage-card">
          <div class="stage-logo-tile group-stage-icon">${ICON_GROUP}</div>
          <div class="placeholder-title">${tHtml("创建你的跨服务 AI 群聊")}</div>
          <div class="placeholder-desc">${tHtml("支持 Muse / Hark / Cue 网页账号与 OpenAI API / 本地 CLI 混编入群，内置并行、评审流、A2A 接力与独立会话绑定。")}</div>
          <div class="stage-card-actions">
            <button id="stage-create-group-btn" class="btn primary" type="button">${tHtml("+ 创建群聊")}</button>
          </div>
        </div>
      </main>
    `;
  }

  const workflowMode: GroupWorkflowMode = activeGroup.workflowMode ?? "parallel";
  const maxRelayHops = activeGroup.maxRelayHops ?? 2;
  // Stack v0.5.12 (P1-6): the side-chat toggle only applies when the
  // group has a Muse or Dot member. Xiaodou stays side-chat; Hark/Cue
  // always use the main chat — Hark/Cue-only groups get no toggle.
  const hasSideChatMembers = activeGroup.members.some(
    (m) => m.providerId === "muse" || m.providerId === "dot"
  );
  const sideChatOn = activeGroup.useSideChat !== false;
  const draftVal = groupDrafts[activeGroup.id] ?? "";
  // Stack v0.5.11 (item 11): staged file chips above the composer.
  const groupFiles = groupStagedFiles[activeGroup.id] ?? [];
  const groupAttachRowHtml =
    groupFiles.length > 0
      ? `<div class="direct-attach-row">${groupFiles
          .map(
            (f, idx) => `
        <span class="direct-attach-chip ${f.status === "staging" ? "staging" : ""} ${f.status === "error" ? "attach-error" : ""}"${f.status === "error" && f.errorDetail ? ` title="${escapeHtml(f.errorDetail)}"` : ""}>
          <span class="direct-attach-name">${escapeHtml(f.name)}</span>
          <span class="group-attach-meta">${
            f.status === "staging"
              ? `<span data-group-attach-progress="${escapeHtml(f.localId)}">${Math.round(f.progress * 100)}%</span>`
              : f.status === "error"
                ? `<span class="group-attach-error">${tHtml("上传失败")}${f.errorDetail ? `: ${escapeHtml(f.errorDetail.slice(0, 60))}` : ""}</span>`
                : escapeHtml(formatBytes(f.size))
          }</span>
          ${f.status === "error" ? `<button class="direct-attach-retry" data-retry-group-attach-idx="${idx}" type="button" aria-label="${tHtml("重新上传")}" title="${tHtml("重新上传")}">↻</button>` : ""}
          <button class="direct-attach-remove" data-remove-group-attach-idx="${idx}" type="button" aria-label="${tHtml("移除附件")}">×</button>
        </span>`
          )
          .join("")}</div>`
      : "";
  // Stack v0.5.6 (item 6): pending swipe-to-reply target for the composer.
  const replyTo = groupReplyTo[activeGroup.id];
  const selectedTargets = (groupTargets[activeGroup.id] ?? []).filter((t) =>
    activeGroup.members.some((m) => sameAccountKey(m, t))
  );
  const memberEntries = activeGroup.members.map((m) => {
    const meta = resolveMemberMeta(state, m);
    const isNeedsAuth = activeGroup.messages.some(
      (msg) =>
        msg.status === "needs_auth" && msg.sender && sameAccountKey(msg.sender, m)
    );
    const isBusy = activeGroup.messages.some(
      (msg) =>
        (msg.status === "queued" ||
          msg.status === "sending" ||
          msg.status === "streaming" ||
          msg.status === "conn_down") &&
        msg.sender &&
        sameAccountKey(msg.sender, m)
    );
    const hasBinding = !meta.isExternal && Boolean(
      (activeGroup.threadBindings ?? []).some((tb) => sameAccountKey(tb.member, m))
    );
    // Stack v0.5.8 (item E): per-member mute.
    const isMuted = (activeGroup.mutedMembers ?? []).some((mm) =>
      sameAccountKey(mm, m)
    );
    return {
      key: m,
      isExternal: meta.isExternal,
      acc: meta.acc,
      ext: meta.ext,
      providerShort: meta.providerShort,
      alias: meta.alias,
      loggedOut: meta.loggedOut,
      warm: meta.warm,
      isDeepSeekWeb: meta.isDeepSeekWeb,
      isNeedsAuth,
      isBusy,
      hasBinding,
      isMuted,
      isLeader: Boolean(activeGroup.leader && sameAccountKey(m, activeGroup.leader)),
    };
  });

  const targetCategories = groupByMemberCategory(
    state,
    memberEntries.filter((m) => !m.loggedOut)
  );
  const explicitTargetCats = new Set(
    selectedTargets.map((t) => resolveMemberCategory(state, t).id)
  );
  const selectedAutoIds = (groupAutoChannels[activeGroup.id] ?? []).filter(
    (catId) =>
      !explicitTargetCats.has(catId) &&
      targetCategories.some((c) => c.id === catId && c.items.length >= 2)
  );
  if ((groupAutoChannels[activeGroup.id] ?? []).length !== selectedAutoIds.length) {
    groupAutoChannels[activeGroup.id] = selectedAutoIds;
  }
  const selectedAutoChannels = selectedAutoIds
    .map((id) => {
      const cat = targetCategories.find((c) => c.id === id);
      return cat ? { id: cat.id, label: cat.label } : null;
    })
    .filter((x): x is { id: string; label: string } => Boolean(x));

  const groupAliasCounts = new Map<string, number>();
  for (const m of memberEntries) {
    const k = m.alias.trim().toLowerCase();
    groupAliasCounts.set(k, (groupAliasCounts.get(k) ?? 0) + 1);
  }
  const memberAliases = memberEntries.flatMap((m) => {
    const tag = memberProviderTag(m.key.providerId);
    return [`${m.alias}(${tag})`, `${tag}:${m.alias}`, m.alias];
  });
  const composerMembers = memberEntries.map((m) => ({
    key: m.key,
    alias: m.alias,
    providerShort: memberProviderTag(m.key.providerId),
    categoryId: resolveMemberCategory(state, m.key).id,
  }));
  const targetHint = formatComposerHintText(
    draftVal,
    selectedTargets,
    composerMembers,
    workflowMode,
    maxRelayHops,
    selectedAutoChannels
  );
  const knowledgeCount =
    (activeGroup.sharedContext?.trim() ? 1 : 0) +
    (activeGroup.memory?.trim() ? 1 : 0) +
    (activeGroup.sharedSkills ?? []).filter((s) => s.enabled).length;
  const canPinRound = Boolean(getLatestRoundCompletedReplies(state, activeGroup));

  const groupQ = groupSearchQuery.trim().toLowerCase();
  const visibleGroupMessages = groupQ
    ? activeGroup.messages.filter(
        (m) =>
          m.content.toLowerCase().includes(groupQ) ||
          (m.senderName ?? "").toLowerCase().includes(groupQ)
      )
    : activeGroup.messages;

  let prevGroupMsgMs: number | null = null;
  // Stack v0.5.25 (F10): first paint of a group seeds the seen set so
  // history does not animate; later renders animate only new ids.
  const groupMsgsSeeded = seenGroupMsgGroupId === activeGroup.id;
  if (!groupMsgsSeeded) {
    seenGroupMsgGroupId = activeGroup.id;
    activeGroup.messages.forEach((m) => seenGroupMsgIds.add(m.id));
  }
  /** Stack v0.5.5: compact empty state — greeting + members + tappable first prompts. */
  const emptyPromptChipsHtml = QUICK_TASKS.map(
    (q) => `<button class="group-empty-prompt-chip" data-empty-quick-task="${escapeHtml(q.id)}" type="button">${escapeHtml(t(q.label))}</button>`
  ).join("");
  // Stack v0.5.8: cap the empty-state member list (a 100-member group used
  // to render a wall of chips) — show 6 + a "+N more" chip that expands it.
  const EMPTY_MEMBERS_SHOWN = 6;
  const emptyMembersExpanded = expandedEmptyMembers.has(activeGroup.id);
  const emptyMembersVisible = emptyMembersExpanded
    ? memberEntries
    : memberEntries.slice(0, EMPTY_MEMBERS_SHOWN);
  const emptyMembersRemainder = memberEntries.length - emptyMembersVisible.length;
  const emptyMembersHtml =
    emptyMembersVisible
      .map(
        (m) => `<span class="group-empty-member">${renderMemberAvatarNode(state, m.acc, m.alias, "group-mini-avatar", m.ext?.kind)}<span>${escapeHtml(shortMemberDisplayName(m.alias))}</span>${m.isLeader ? `<span class="group-chip-crown" title="${tHtml("Leader")}">${ICON_CROWN}</span>` : ""}</span>`
      )
      .join("") +
    (emptyMembersRemainder > 0
      ? `<button class="group-empty-member group-empty-member-more" data-expand-empty-members="${escapeHtml(activeGroup.id)}" type="button">${escapeHtml(t("+{0} 位成员", emptyMembersRemainder))}</button>`
      : "");
  /** Stack v0.5.5: the old big "group ready" card is now a slim dismissible banner. */
  const readyBannerHtml =
    activeGroup.messages.length === 0 &&
    isMobilePlatform(state.platform) &&
    !dismissedGroupReadyBanner.has(activeGroup.id)
      ? `
        <div class="group-ready-banner">
          <span>${tHtml("点击顶部模式可切换「并行」「评审流」或「A2A 接力」协作模式；输入 @ 可模糊点名，网页成员将自动绑定独立专属会话。")}</span>
          <button class="group-ready-banner-close" data-dismiss-ready-banner="${escapeHtml(activeGroup.id)}" type="button" aria-label="${tHtml("关闭")}">×</button>
        </div>
      `
      : "";
  // Stack v0.5.7 (item 11a): stage progress for the current round, so the
  // typing indicator can say who is typing and which stage this is
  // ("Tahap 2/3"). Derived from the streaming message's stage label and
  // the total staged messages after the latest user message.
  const stageProgressByMsgId = new Map<string, { pos: number; total: number }>();
  {
    let lastUserIdx = -1;
    for (let i = visibleGroupMessages.length - 1; i >= 0; i -= 1) {
      if (visibleGroupMessages[i].role === "user") {
        lastUserIdx = i;
        break;
      }
    }
    const stageMsgs = visibleGroupMessages
      .slice(lastUserIdx + 1)
      .filter((m) => m.role === "assistant" && m.stageLabel);
    stageMsgs.forEach((m, i) => stageProgressByMsgId.set(m.id, { pos: i + 1, total: stageMsgs.length }));
  }
  // Stack v0.5.9 (F-3): stage labels in all three languages, used to
  // recognise draft/review/final/summary messages for collapsing (a
  // message keeps the label of the language active when it was sent, so
  // matching only the current language would miss older rounds).
  const DRAFT_STAGE_LABELS = ["方案初稿", "Draf awal", "Draft"];
  const REVIEW_STAGE_LABELS = ["交叉评审", "Review silang", "Cross-review"];
  const FINAL_STAGE_LABELS = ["综合定稿", "Draf final", "Final draft"];
  const SUMMARY_STAGE_LABELS = ["总结", "Ringkasan", "Summary"];
  const msgsHtml =
    activeGroup.messages.length === 0
      ? isMobilePlatform(state.platform)
        ? `
          <div class="group-empty-chat compact">
            <div class="group-empty-title">${tHtml("群聊已就绪")}</div>
            <div class="group-empty-members">
              <span class="group-empty-members-label">${tHtml("群成员")}</span>
              ${emptyMembersHtml}
            </div>
            <!-- Stack v0.5.17 (a-2): no-leader short-circuit warning. -->
            ${workflowMode === "review" && !activeGroup.leader ? `<div class="group-empty-note">${escapeHtml(t("尚未设置 Leader：短消息仅首位成员作答。点成员旁的 👑 可设为 Leader，或开启「短消息全体作答」。"))}</div>` : ""}
            <div class="group-empty-prompts-label">${tHtml("试试这样开场：")}</div>
            <div class="group-empty-prompts">${emptyPromptChipsHtml}</div>
          </div>
        `
        : `
          <div class="group-empty-chat">
            <div class="group-empty-title">${tHtml("群聊已就绪")}</div>
            <div class="group-empty-desc">${tHtml("可在下方切换「并行」「评审流」或「A2A 接力」协作模式；输入 @ 可模糊点名，网页成员将自动绑定独立专属会话。")}</div>
            <!-- Stack v0.5.17 (a-2): no-leader short-circuit warning. -->
            ${workflowMode === "review" && !activeGroup.leader ? `<div class="group-empty-note">${escapeHtml(t("尚未设置 Leader：短消息仅首位成员作答。点成员旁的 👑 可设为 Leader，或开启「短消息全体作答」。"))}</div>` : ""}
          </div>
        `
      : visibleGroupMessages.length === 0
        ? `
          <div class="group-empty-chat">
            <div class="group-empty-title">${tHtml("未找到匹配消息")}</div>
            <div class="group-empty-desc">${tHtml("关键词「{0}」无命中结果。", escapeHtml(groupSearchQuery))}</div>
          </div>
        `
        : visibleGroupMessages
            .map((msg: GroupChatMessage, msgIdx: number) => {
            const showTimeDivider = shouldShowChatTimeDivider(prevGroupMsgMs, msg.createdAtMs);
            prevGroupMsgMs = msg.createdAtMs;
            // Stack v0.5.25 (F10): only messages that arrived since the
            // last paint of this group get .is-new (see the seeding
            // above); the id is recorded now so the next render does not
            // re-animate it.
            const isNewMsg = groupMsgsSeeded && !seenGroupMsgIds.has(msg.id);
            seenGroupMsgIds.add(msg.id);
            const timeDividerHtml = showTimeDivider
              ? `<div class="chat-time-divider"><span>${escapeHtml(formatChatDividerTime(msg.createdAtMs))}</span></div>`
              : "";
            if (msg.role === "user") {
              const targetSummary =
                !msg.content.includes("@") &&
                msg.targets.length > 0 &&
                msg.targets.length < activeGroup.members.length
                  ? `<div class="group-msg-targets">@${msg.targets
                      .map((t) => {
                        const meta = resolveMemberMeta(state, t);
                        const isDup =
                          (groupAliasCounts.get(meta.alias.trim().toLowerCase()) ?? 0) > 1;
                        return isDup
                          ? `${meta.alias}(${memberProviderTag(t.providerId)})`
                          : meta.alias;
                      })
                      .map(escapeHtml)
                      .join(" · @")}</div>`
                  : "";
              return `
                ${timeDividerHtml}
                <div class="group-msg user${isNewMsg ? " is-new" : ""}" data-msg-id="${escapeHtml(msg.id)}">
                  <div class="group-msg-user-col">
                    <div class="group-bubble user">
                      ${targetSummary}
                      ${renderGroupReplyQuote(msg)}
                      <div class="group-msg-text md-rendered">${renderMessageTextWithMentions(msg.content, memberAliases)}</div>
                      ${bubbleTimeHtml(msg)}
                    </div>
                  </div>
                  ${renderUserAvatarHtml()}
                </div>
              `;
            }

            const senderKey = msg.sender;
            const meta = senderKey ? resolveMemberMeta(state, senderKey) : null;
            const senderDisplayName = resolveGroupMessageSenderName(state, msg);
            const jumpAttrs = senderKey
              ? meta?.isExternal
                ? `data-open-ext-agent-id="${escapeHtml(senderKey.uuid)}"`
                : `data-jump-provider="${escapeHtml(senderKey.providerId)}" data-jump-uuid="${escapeHtml(senderKey.uuid)}"`
              : "";
            // Stack v0.5.9 (F-3): collapse draft/review stages of a
            // finished round (a later message in the same round already
            // holds the final/summary). Live rounds, errors, and search
            // results stay fully visible.
            const isReviewStageMsg =
              msg.role === "assistant" &&
              msg.status === "done" &&
              (DRAFT_STAGE_LABELS.includes(msg.stageLabel ?? "") ||
                REVIEW_STAGE_LABELS.includes(msg.stageLabel ?? ""));
            let reviewRoundFinished = false;
            if (isReviewStageMsg) {
              for (let j = msgIdx + 1; j < visibleGroupMessages.length; j++) {
                const next = visibleGroupMessages[j];
                if (next.role === "user") break;
                if (
                  (FINAL_STAGE_LABELS.includes(next.stageLabel ?? "") ||
                    SUMMARY_STAGE_LABELS.includes(next.stageLabel ?? "")) &&
                  next.status === "done"
                ) {
                  reviewRoundFinished = true;
                  break;
                }
              }
            }
            const reviewStageCollapsed =
              isReviewStageMsg &&
              reviewRoundFinished &&
              !showReviewStages &&
              groupQ === "" &&
              !expandedReviewMsgIds.has(msg.id);
            if (reviewStageCollapsed) {
              return `
                ${timeDividerHtml}
                <div class="group-msg assistant group-msg-collapsed" data-msg-id="${escapeHtml(msg.id)}">
                  <button class="group-stage-collapsed-row" data-expand-review-msg="${escapeHtml(msg.id)}" type="button">
                    ${renderMemberAvatarNode(state, meta?.acc, senderDisplayName, "", meta?.ext?.kind)}
                    <span class="group-msg-name">${escapeHtml(senderDisplayName)}</span>
                    <span class="group-stage-pill">${escapeHtml(msg.stageLabel ?? "")}</span>
                    <span class="group-stage-collapsed-preview">${escapeHtml(msg.content.trim().slice(0, 60))}</span>
                    <span class="group-stage-collapsed-hint">${tHtml("点击展开")}</span>
                  </button>
                </div>
              `;
            }
            const collapseAgainBtnHtml =
              isReviewStageMsg &&
              reviewRoundFinished &&
              !showReviewStages &&
              groupQ === "" &&
              expandedReviewMsgIds.has(msg.id)
                ? `<button class="mini-btn" data-collapse-review-msg="${escapeHtml(msg.id)}" type="button">${tHtml("收起")}</button>`
                : "";
            const statusPill =
              msg.status === "queued"
                ? `<span class="group-status-pill queued">${tHtml("候场中")}</span>`
                : msg.status === "sending"
                  ? `<span class="group-status-pill sending">${tHtml("思考中…")}</span>`
                  : msg.status === "streaming"
                    ? `<span class="group-status-pill streaming">${tHtml("输入中…")}</span>`
                    : msg.status === "conn_down"
                      ? `<span class="group-status-pill warn">${tHtml("koneksi putus, mencoba lagi…")}</span>`
                      : msg.status === "needs_auth"
                      ? `<span class="group-status-pill warn">${tHtml("需重新登录")}</span>`
                      : msg.status === "waiting_approval"
                        ? `<span class="group-status-pill warn">${tHtml("需要授权确认")}</span>`
                        : msg.status === "error"
                          ? `<span class="group-status-pill err">${tHtml("发送受阻")}</span>`
                          : "";
            const stagePill = msg.stageLabel
              ? `<span class="group-stage-pill">${escapeHtml(msg.stageLabel)}</span>`
              : "";

            // Stack v0.5.36 (R17): video grouping (c) — the source video
            // in a Part-N run gets the "video sumber" label. Group view
            // only; the direct-chat call site does not pass the flag.
            const mediaHtml = renderGroupMessageMedia(
              msg.media ?? [],
              msg.id,
              groupVideoIsSourceBubble(visibleGroupMessages, msgIdx)
            );

            // Stack v0.5.7 (item 11a): per-member typing indicator with
            // stage progress, e.g. "Amelia sedang mengetik… · Tahap 2/3".
            const stageProg = stageProgressByMsgId.get(msg.id);
            const typingText =
              stageProg && stageProg.total > 1
                ? `${t("{0} 正在输入…", senderDisplayName)} · ${t("第 {0}/{1} 阶段", String(stageProg.pos), String(stageProg.total))}`
                : t("{0} 正在输入…", senderDisplayName);
            const bodyContent =
              msg.content.trim() || mediaHtml
                ? `${msg.content.trim() ? `<div class="group-msg-text md-rendered">${renderMessageTextWithMentions(msg.content, memberAliases)}</div>` : ""}${mediaHtml}`
                : msg.status === "queued"
                  ? `<div class="group-msg-pending">${tHtml("正在协调成员次序，稍后接入发言…")}</div>`
                  : msg.status === "sending"
                    ? `<div class="group-msg-pending">${tHtml("已收到问题，正在组织思路…")}</div>`
                    : msg.status === "streaming"
                      ? `<div class="group-msg-pending">${escapeHtml(typingText)}</div>`
                      : msg.status === "conn_down"
                        ? `<div class="group-msg-pending">${tHtml("koneksi putus, mencoba lagi…")}</div>`
                        : "";

            const canSyncReply = Boolean(
              senderKey &&
                !meta?.isExternal &&
                msg.status !== "queued" &&
                // Stack v0.5.13 (P0-6): a turn stuck in sending/streaming
                // for over 60 s may be re-polled — the live poller has a
                // 240 s deadline and the reply may already be in the
                // side chat. Younger turns still wait (the backend
                // enforces the same 60 s rule).
                ((msg.status !== "sending" && msg.status !== "streaming") ||
                  Date.now() - msg.createdAtMs >= 60_000) &&
                // Stack v0.5.12 (P1-4): on mobile the sync is a real
                // re-poll of the Muse side chat (chat.history +
                // session_id) — it only works for Muse members in a
                // side-chat group. Other members (and main-chat Muse
                // groups) get no button instead of a button that always
                // errors. Desktop keeps the webview scrape for all members.
                (isMobilePlatform(state.platform)
                  ? senderKey.providerId === "muse" && activeGroup.useSideChat !== false
                  : true)
            );
            // Stack v0.5.26 (W4/D1): the permanent 4-button toolbar inside
            // the bubble is gone (Telegram-style: actions live in the
            // long-press action sheet, never overlaying media). The
            // error/auth boxes below still carry Retry/Sync buttons.
            const isSyncing = syncingMsgIds.has(msg.id);
            // Stack v0.5.26 (W4/B6): retry in flight — button disables
            // and shows a spinner label so a double-tap cannot retry twice.
            const isRetrying = retryingMsgIds.has(msg.id);
            const authCard =
              msg.status === "needs_auth"
                ? `
                  <div class="group-auth-card">
                    <span>${escapeHtml(msg.error ? localizeGroupError(msg.error) : t("检测到安全授权弹窗，请切到该账号确认后重试"))}</span>
                    <div class="group-error-ops">
                      <button class="mini-btn primary-text" data-retry-msg-id="${escapeHtml(msg.id)}" type="button" ${isRetrying ? "disabled" : ""}>${isRetrying ? tHtml("重试中…") : tHtml("重试")}</button>
                      ${canSyncReply ? `<button class="mini-btn" data-sync-msg-id="${escapeHtml(msg.id)}" type="button" ${isSyncing ? "disabled" : ""}>${isSyncing ? t("同步中…") : t("同步回复")}</button>` : ""}
                      ${senderKey ? `<button class="mini-btn warn-btn" type="button" ${jumpAttrs}>${tHtml("前往该账号授权 →")}</button>` : ""}
                    </div>
                  </div>
                `
                : msg.status === "error" && msg.error
                  ? (() => {
                      // Stack v0.5.6: when the backend attached a raw
                      // diagnostic ("HTTP <status> · <body snippet>"), the
                      // "Lihat" button toggles it open instead of jumping
                      // to the account (the avatar still jumps there).
                      const { diag } = splitGroupErrorDiag(msg.error);
                      const showDetail = diag !== "" && expandedErrorDetailMsgIds.has(msg.id);
                      // Stack v0.5.26 (W4/B6): the raw diagnostic lives in
                      // the "Lihat detail" collapsible, not in the bubble
                      // text. For token/VM errors the auth card above
                      // already offers a re-login jump.
                      const lihatBtn = diag !== ""
                        ? `<button class="mini-btn" type="button" data-show-error-detail="${escapeHtml(msg.id)}">${tHtml("查看详情")}</button>`
                        : senderKey
                          ? `<button class="mini-btn" type="button" ${jumpAttrs}>${meta?.isExternal ? t("检查配置") : t("前往查看")}</button>`
                          : "";
                      return `
                    <div class="group-error-box">
                      <span>${escapeHtml(localizeGroupError(msg.error))}</span>
                      ${showDetail ? `<div class="group-error-detail">${escapeHtml(diag)}</div>` : ""}
                      <div class="group-error-ops">
                        <button class="mini-btn primary-text" data-retry-msg-id="${escapeHtml(msg.id)}" type="button" ${isRetrying ? "disabled" : ""}>${isRetrying ? tHtml("重试中…") : tHtml("重试")}</button>
                        ${canSyncReply ? `<button class="mini-btn" data-sync-msg-id="${escapeHtml(msg.id)}" type="button" ${isSyncing ? "disabled" : ""}>${isSyncing ? t("同步中…") : t("同步回复")}</button>` : ""}
                        ${lihatBtn}
                      </div>
                    </div>
                  `;
                    })()
                  : "";
            // Stack v0.5.37 (A20): group approval card — reuses the
            // direct-chat approval card markup; the buttons resolve
            // via resolve_group_approval (not the direct command).
            const approvalCard =
              msg.status === "waiting_approval" && msg.pendingApproval
                ? `
                  <div class="direct-approval-card">
                    <div class="direct-approval-title">${tHtml("需要授权确认")}</div>
                    <div class="direct-approval-summary">${escapeHtml(msg.pendingApproval.summary)}</div>
                    <div class="direct-approval-actions">
                      ${msg.pendingApproval.options
                        .map(
                          (opt) =>
                            `<button class="btn mini-test-btn direct-approve-action-btn ${opt.destructive ? "danger-outline" : "primary"}" data-group-approve-msg-id="${escapeHtml(msg.id)}" data-group-approve-decision="${escapeHtml(opt.decision)}" type="button">${escapeHtml(opt.label)}</button>`
                        )
                        .join("")}
                    </div>
                  </div>
                `
                : "";

            return `
              ${timeDividerHtml}
              <div class="group-msg assistant${isNewMsg ? " is-new" : ""}" data-msg-id="${escapeHtml(msg.id)}">
                <button class="group-msg-avatar-btn" type="button" title="${meta?.isExternal ? t("点击编辑「{0}」配置", escapeHtml(senderDisplayName)) : t("点击切换到「{0}」原生会话页", escapeHtml(senderDisplayName))}" ${jumpAttrs}>
                  ${renderMemberAvatarNode(state, meta?.acc, senderDisplayName, "", meta?.ext?.kind)}
                </button>
                <div class="group-msg-col">
                  <div class="group-msg-head">
                    <span class="group-msg-name">${escapeHtml(senderDisplayName)}</span>
                    ${meta ? `<span class="group-provider-tag">${escapeHtml(meta.providerShort)}</span>` : ""}
                    ${senderKey && activeGroup.leader && sameAccountKey(senderKey, activeGroup.leader) ? `<span class="group-chip-crown" title="${tHtml("Leader")}">${ICON_CROWN}</span>` : ""}
                    ${msg.autoRoutedChannel ? `<span class="group-auto-pill" title="${tHtml("由渠道按剩余额度自动选号")}">${tHtml("自动选号")}</span>` : ""}
                    ${stagePill}
                    ${collapseAgainBtnHtml}
                    ${statusPill}
                  </div>
                  <div class="group-bubble assistant ${msg.status === "needs_auth" || msg.status === "waiting_approval" ? "needs-auth" : msg.status === "error" ? "has-error" : ""}">
                    ${bodyContent}
                    ${relayEndNoticeHtml(msg)}
                    ${authCard}
                    ${approvalCard}
                    ${bubbleTimeHtml(msg)}
                  </div>
                </div>
              </div>
            `;
          })
          .join("");

  const isMobile = isMobilePlatform(state.platform);
  const selectedTargetLabel =
    selectedTargets.length === 0 && selectedAutoChannels.length === 0
      ? t("全体成员")
      : selectedTargets.length + selectedAutoChannels.length === 1
        ? selectedTargets[0]
          ? `@${shortMemberDisplayName(resolveMemberMeta(state, selectedTargets[0]).alias)}`
          : t("{0}(自动)", selectedAutoChannels[0].label)
        : t("已选 {0} 项", selectedTargets.length + selectedAutoChannels.length);
  const desktopTargetChipsHtml = targetCategories
    .map((cat) => {
      const allCatSelected =
        cat.items.length > 0 &&
        cat.items.every((m) => selectedTargets.some((t) => sameAccountKey(t, m.key)));
      const isAutoActive = selectedAutoIds.includes(cat.id);
      const autoBtnHtml =
        cat.items.length >= 2
          ? `<button class="group-target-chip target-auto-chip ${isAutoActive ? "active" : ""}" data-group-target-auto="${escapeHtml(cat.id)}" type="button">${tHtml("自动")}</button>`
          : "";
      return `
        <div class="target-category-group">
          <button class="target-category-badge ${allCatSelected || isAutoActive ? "active" : ""}" data-group-target-cat="${escapeHtml(cat.id)}" title="${escapeHtml(cat.label)}" type="button">${renderCategoryIcon(state, cat)}</button>
          <div class="target-category-items">
            ${autoBtnHtml}
            ${cat.items
              .map((m) => {
                const selectedIdx = selectedTargets.findIndex((t) => sameAccountKey(t, m.key));
                const activeTarget = selectedIdx >= 0;
                const orderPrefix = workflowMode === "review" && activeTarget ? `${selectedIdx + 1}·` : "";
                return `<button class="group-target-chip ${activeTarget ? "active" : ""}" data-group-target-provider="${escapeHtml(m.key.providerId)}" data-group-target-uuid="${escapeHtml(m.key.uuid)}" type="button">${orderPrefix}@${escapeHtml(shortMemberDisplayName(m.alias))}</button>`;
              })
              .join("")}
          </div>
        </div>
      `;
    })
    .join("");

  const desktopHeaderHtml = `
    <div class="group-chat-header wx-group-header" data-wx-drag="1">
      <div class="group-header-main" data-wx-drag="1">
        <div class="group-header-title-row" data-wx-drag="1">
          ${renderDesktopPaneToggleGroup()}
          ${activeGroup.avatar ? `<img class="wx-group-header-photo" src="${escapeHtml(activeGroup.avatar)}" alt="" />` : ""}
          <h2 class="group-chat-title">${escapeHtml(activeGroup.name)}</h2>
          ${activeGroup.muted ? `<span class="wx-mute-icon" title="${tHtml("已静音")}">${ICON_MUTE}</span>` : ""}
          <span class="wx-group-count-txt">(${activeGroup.members.length})</span>
        </div>
      </div>
      <div class="group-header-actions wx-group-hdr-ops">
        <button id="group-search-toggle-btn" class="wx-hdr-btn icon-only ${groupSearchOpen ? "active" : ""}" type="button" title="${tHtml("搜索群聊消息")}">${ICON_SEARCH}</button>
        <button id="group-knowledge-btn" class="wx-hdr-btn ${knowledgeCount > 0 ? "active" : ""}" type="button" title="${tHtml("共享上下文与技能")}">${tHtml("知识库{0}", knowledgeCount > 0 ? ` (${knowledgeCount})` : "")}</button>
        <button id="group-help-btn-desktop" class="wx-hdr-btn icon-only" type="button" data-open-group-help="1" title="${tHtml("群功能帮助")}">?</button>
      </div>
    </div>
  `;

  /** Stack v0.5.5: stacked member avatars + active-mode pill for the mobile header. */
  /** Stack v0.5.7 (item 8): a custom group photo replaces the stack. */
  const headerAvatarStackHtml = activeGroup.avatar
    ? `<img class="wx-mob-group-photo-img" src="${escapeHtml(activeGroup.avatar)}" alt="" />`
    : memberEntries
        .slice(0, 3)
        .map((m) => renderMemberAvatarNode(state, m.acc, m.alias, "group-mini-avatar", m.ext?.kind))
        .join("");
  const headerModeLabel =
    workflowMode === "review" ? t("评审流") : workflowMode === "a2a_relay" ? t("A2A接力") : t("并行");

  // Stack v0.5.18 (b): cap the drawer member list at 5 across categories,
  // expand via "Lihat semua".
  const memberCatsAll = groupByMemberCategory(state, memberEntries);
  const totalMemberCount = memberCatsAll.reduce((n, c) => n + c.items.length, 0);
  const memberCatsShown = (() => {
    if (mobileMembersExpanded || totalMemberCount <= 5) return memberCatsAll;
    let left = 5;
    const out: typeof memberCatsAll = [];
    for (const c of memberCatsAll) {
      if (left <= 0) break;
      const items = c.items.slice(0, left);
      left -= items.length;
      out.push({ ...c, items });
    }
    return out;
  })();

  // Stack v0.5.36 (R18): group-settings body — member list, Settings,
  // Actions — shared by the mobile full-screen settings view below.
  // (Was the inside of the fixed .wx-mob-group-tools-drawer; the drawer
  // itself is gone — see the R18 note on the full-screen branch.)
  const groupToolsBodyHtml = `
          <div class="group-settings-section-title">${tHtml("群成员 ({0})", activeGroup.members.length)}</div>
          <div class="group-settings-list">
            ${memberCatsShown
              .map(
                (cat) => `
                  <div class="group-settings-cat-group">
                    <div class="group-settings-cat-label"><span class="member-category-badge" title="${escapeHtml(cat.label)}" aria-label="${escapeHtml(cat.label)}">${renderCategoryIcon(state, cat)}</span><span>${escapeHtml(cat.label)}</span></div>
                    ${cat.items
                      .map((m) => {
                        const chipAttrs = m.isExternal
                          ? `data-open-ext-agent-id="${escapeHtml(m.key.uuid)}"`
                          : `data-jump-provider="${escapeHtml(m.key.providerId)}" data-jump-uuid="${escapeHtml(m.key.uuid)}"`;
                        const chipTitle = m.isExternal
                          ? t("点击编辑「{0}」直连配置", escapeHtml(m.alias))
                          : m.hasBinding
                            ? t("已绑定群专属会话 · 点击进入「{0}」({1}) 页面", escapeHtml(m.alias), escapeHtml(cat.label))
                            : t("点击进入「{0}」({1}) 原生会话页", escapeHtml(m.alias), escapeHtml(cat.label));
                        return `
                          <div class="group-settings-member-row">
                          <button
                            class="group-settings-member-main ${m.isDeepSeekWeb ? "ds-disabled" : m.isNeedsAuth ? "warn" : m.isBusy ? "busy" : m.loggedOut ? "offline" : m.warm ? "warm" : ""}"
                            ${chipAttrs}
                            title="${m.isDeepSeekWeb ? escapeHtml(t("DeepSeek 网页版群聊已停用：自动访问有封号风险，请改用 API DeepSeek 成员。")) : chipTitle}"
                            type="button"
                          >
                            ${renderMemberAvatarNode(state, m.acc, m.alias, "group-chip-avatar", m.ext?.kind)}
                            <span class="group-settings-member-name" title="${escapeHtml(m.alias)}">${escapeHtml(m.alias)}</span>
                            ${m.isMuted ? `<span class="group-chip-mute" title="${tHtml("已静音该成员")}">${ICON_MUTE}</span>` : ""}
                            ${m.isLeader ? `<span class="group-chip-crown" title="${tHtml("Leader")}">${ICON_CROWN}</span>` : ""}
                            ${m.isDeepSeekWeb ? `<span class="group-chip-provider ds-disabled-tag">${tHtml("已停用")}</span>` : ""}
                          </button>
                          <button class="wx-drawer-grid-mute-btn wx-mob-chip-mute-btn ${m.isMuted ? "muted" : ""}" data-mute-member-provider="${escapeHtml(m.key.providerId)}" data-mute-member-uuid="${escapeHtml(m.key.uuid)}" data-mute-member-muted="${m.isMuted ? "1" : "0"}" title="${escapeHtml(m.isMuted ? t("取消静音该成员") : t("静音该成员"))}" type="button">${ICON_MUTE}</button>
                          <button class="wx-drawer-grid-leader-btn wx-mob-chip-leader-btn ${m.isLeader ? "active" : ""}" data-set-leader-btn="1" data-leader-group-id="${escapeHtml(activeGroup.id)}" data-leader-provider="${escapeHtml(m.key.providerId)}" data-leader-uuid="${escapeHtml(m.key.uuid)}" data-leader-active="${m.isLeader ? "1" : "0"}" title="${escapeHtml(m.isLeader ? t("取消 leader") : t("设为 leader"))}" type="button">${ICON_CROWN}</button>
                          </div>
                        `;
                      })
                      .join("")}
                  </div>
                `
              )
              .join("")}
            ${totalMemberCount > 5 ? `
            <button id="wx-mob-members-show-all-btn" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${escapeHtml(mobileMembersExpanded ? t("收起") : t("查看全部成员 ({0})", totalMemberCount))}</span>
              <span class="group-settings-row-chev">›</span>
            </button>` : ""}
          </div>
          ${renderNextSummarizerLine(activeGroup, state)}
          <div class="group-settings-section-title">${tHtml("设置")}</div>
          <div class="group-settings-list">
            <button id="group-mode-row-btn" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${tHtml("对话模式")}</span>
              <span class="group-settings-row-value">${escapeHtml(headerModeLabel)}</span>
              <span class="group-settings-row-chev">›</span>
            </button>
            ${hasSideChatMembers ? `
            <button id="group-side-chat-btn-mob" class="group-settings-row" type="button" title="${tHtml("侧边对话：Muse / Dot 成员在该群的专属对话里回答；关闭则在主对话里回答")}">
              <span class="group-settings-row-label">${tHtml("对话位置")}</span>
              <span class="group-settings-row-value">${escapeHtml(sideChatOn ? t("侧边对话") : t("主对话"))}</span>
              <span class="group-settings-row-chev">›</span>
            </button>` : ""}
            ${workflowMode === "review" ? `
            <button id="group-review-short-all-btn-mob" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${tHtml("短消息全体作答")}</span>
              <span class="group-settings-row-value">${escapeHtml(activeGroup.reviewShortAll ? "✓" : "")}</span>
            </button>
            <!-- Stack v0.5.17 (a-2): short-circuit explained in place. -->
            <div class="group-settings-row-sub">${escapeHtml(t("短消息（≤160字）仅首位成员作答；开启后，每条短消息都由全体成员作答。"))}</div>` : ""}
            <button id="group-toggle-stages-btn-mob" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${tHtml("显示阶段")}</span>
              <span class="group-settings-row-value">${escapeHtml(showReviewStages ? "✓" : "")}</span>
            </button>
            <button id="mobile-group-mute-row-btn" class="group-settings-row" type="button">
              <span class="group-settings-row-label">${tHtml("静音")}</span>
              <span class="group-settings-row-value">${escapeHtml(activeGroup.muted ? t("已静音") : t("群组通知"))}</span>
              <span class="group-settings-row-chev">${ICON_MUTE}</span>
            </button>
          </div>
          <div class="group-settings-section-title">${tHtml("操作")}</div>
          <div class="group-settings-list">
            ${
              newTopicConfirmGroupId === activeGroup.id
                ? `
                  <div class="new-topic-confirm">
                    <span class="new-topic-confirm-label">${tHtml("开启新话题：")}</span>
                    <button id="group-new-topic-keep-btn" class="btn primary" type="button">${tHtml("保留共享上下文")}</button>
                    <button id="group-new-topic-clean-btn" class="btn" type="button">${tHtml("全部清空")}</button>
                    <button id="group-new-topic-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
                  </div>
                `
                : `
                  <button id="group-new-topic-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("新话题")}</span><span class="group-settings-row-chev">›</span></button>
                  ${canPinRound ? `<button id="group-pin-round-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${ICON_PIN} ${tHtml("沉淀结论")}</span><span class="group-settings-row-chev">›</span></button>` : ""}
                  <button id="group-knowledge-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("知识库")}</span>${knowledgeCount > 0 ? `<span class="count-badge">${knowledgeCount}</span>` : ""}<span class="group-settings-row-chev">›</span></button>
                  <button id="group-edit-members-btn" class="group-settings-row" type="button"><span class="group-settings-row-label">${tHtml("编辑成员")}</span><span class="group-settings-row-chev">›</span></button>
                  <button id="group-export-md-btn" class="group-settings-row" type="button" ${activeGroup.messages.length === 0 ? "disabled" : ""}><span class="group-settings-row-label">${tHtml("导出聊天记录 (MD)")}</span><span class="group-settings-row-chev">›</span></button>
                  <button id="group-clear-msgs-btn" class="group-settings-row danger" type="button" ${activeGroup.messages.length === 0 ? "disabled" : ""}><span class="group-settings-row-label">${tHtml("清空群聊记录")}</span><span class="group-settings-row-chev">›</span></button>
                  <button id="group-help-btn" class="group-settings-row" type="button" data-open-group-help="1" title="${tHtml("群功能帮助")}"><span class="group-settings-row-label">${tHtml("群功能帮助")}</span><span class="group-settings-row-chev">›</span></button>
                `
            }
          </div>
  `;

  const mobileHeaderHtml = `
    <div class="group-chat-header wx-mob-group-header">
      <div class="wx-mob-group-top-row">
        ${
          groupSearchOpen
            ? `
          <div class="wx-mob-group-search">
            <span class="wx-mob-group-search-icon">${ICON_SEARCH}</span>
            <input id="group-search-input" class="wx-mob-group-search-input" placeholder="${tHtml("搜索当前群聊消息内容或成员名称…")}" value="${escapeHtml(groupSearchQuery)}" />
            ${groupQ ? `<span class="chat-search-count">${tHtml("匹配 {0} / {1}", visibleGroupMessages.length, activeGroup.messages.length)}</span>` : ""}
            <button id="group-search-clear-btn" class="wx-mob-group-search-close" type="button" aria-label="${tHtml("关闭")}">×</button>
          </div>
        `
            : `
          <div class="wx-mob-group-left">
            <button id="mobile-group-back-btn" class="ghost-icon-btn mobile-chat-back-btn" type="button" title="${tHtml("返回消息列表")}">‹</button>
            <div class="wx-mob-group-avatars">${headerAvatarStackHtml}</div>
            <button id="wx-mob-group-title-btn" class="wx-mob-group-title-btn" type="button" title="${tHtml("编辑群成员与名称")}">
              <span class="wx-mob-group-title-line">
                <span class="group-chat-title wx-mob-group-title">${escapeHtml(activeGroup.name)}</span>
                ${activeGroup.muted ? `<span class="wx-mute-icon" title="${tHtml("已静音")}">${ICON_MUTE}</span>` : ""}
              </span>
              <span class="wx-group-count-txt">${escapeHtml(t("群聊 · {0} 位成员", activeGroup.members.length))}</span>
            </button>
          </div>
          <div class="wx-mob-group-right">
            <button id="group-search-toggle-btn" class="wx-hdr-btn icon-only ${groupSearchOpen ? "active" : ""}" type="button" title="${tHtml("搜索群聊消息")}">${ICON_SEARCH}</button>
            <button id="mobile-group-tools-toggle-btn" class="wx-hdr-btn icon-only ${mobileGroupHeaderMenuOpen ? "active" : ""}" type="button" title="${tHtml("群成员与工具")}">${ICON_MORE_DOTS}</button>
          </div>
        `
        }
      </div>
      <!-- Stack v0.5.18 (c): WA-style "..." menu — Mode opens the existing
           mode sheet (3 modes, active checked there); chat location flips
           the same side/main toggle as the drawer row; Pengaturan Grup
           opens the tools drawer below.
           Stack v0.5.30 (D10): always rendered — .is-closed hides it, so
           open/close needs no #app rebuild (see setMobileHeaderMenuOpen). -->
      <div class="wx-mob-header-menu ${mobileGroupHeaderMenuOpen ? "is-open" : "is-closed"}">
        <button id="wx-mob-menu-mode-btn" class="wx-mob-header-menu-item" type="button">
          <span class="wx-mob-header-menu-label">${tHtml("对话模式")}</span>
          <span class="wx-mob-header-menu-value">${escapeHtml(headerModeLabel)}</span>
          <span class="wx-mob-header-menu-chev">›</span>
        </button>
        ${hasSideChatMembers
          ? `<button id="wx-mob-menu-side-chat-btn" class="wx-mob-header-menu-item" type="button">
          <span class="wx-mob-header-menu-label">${tHtml("对话位置")}</span>
          <span class="wx-mob-header-menu-value">${escapeHtml(sideChatOn ? t("侧边对话") : t("主对话"))}</span>
          <span class="wx-mob-header-menu-chev">›</span>
        </button>`
          : ""}
        <button id="wx-mob-menu-settings-btn" class="wx-mob-header-menu-item" type="button">
          <span class="wx-mob-header-menu-label">${tHtml("群组设置")}</span>
          <span class="wx-mob-header-menu-chev">›</span>
        </button>
      </div>
    </div>
  `;

  // Stack v0.5.36 (R18): mobile group settings is a TRUE FULL-SCREEN view,
  // not a fixed drawer. R11 (0.5.35) removed max-height from the fixed
  // .wx-mob-group-tools-drawer, but the phone still showed the composer
  // below it — the fixed overlay never reliably covered the composer in
  // this WebView, so the settings no longer render as an overlay at all:
  // while open, the stage renders ONLY the settings (own header + a
  // scrollable body), with no messages and no composer in the DOM, so
  // nothing can show through or cover the bottom rows. Desktop is
  // untouched (the side panel .wx-detail-drawer still renders there).
  if (isMobile && mobileGroupToolsOpen) {
    return `
      <main class="group-chat-stage wx-mob-settings-full">
        <header class="wx-mob-settings-full-head">
          <button id="wx-mob-group-tools-close-btn" class="wx-mob-settings-full-back" type="button" aria-label="${tHtml("关闭")}">‹</button>
          <div class="wx-mob-group-avatars">${headerAvatarStackHtml}</div>
          <div class="group-settings-head-text">
            <span class="group-settings-head-name">${escapeHtml(activeGroup.name)}</span>
            <span class="group-settings-head-sub">${escapeHtml(t("群聊 · {0} 位成员", activeGroup.members.length))} · ${escapeHtml(headerModeLabel)}</span>
          </div>
        </header>
        <div class="wx-mob-settings-full-body">
          ${groupToolsBodyHtml}
        </div>
      </main>`;
  }

  return `
    <main class="group-chat-stage">
      ${isMobile ? mobileHeaderHtml : desktopHeaderHtml}
      ${/* Stack v0.5.7: the permanent mode panel above the chat is gone on
        mobile — the active mode lives as a pill in the header; tapping it
        opens the mode bottom sheet (modal "group-mode"). */ ""}
      ${
        groupSearchOpen && !isMobile
          ? `<div class="chat-search-bar">
              <input id="group-search-input" class="chat-search-input" placeholder="${tHtml("搜索当前群聊消息内容或成员名称…")}" value="${escapeHtml(groupSearchQuery)}" />
              ${groupQ ? `<span class="chat-search-count">${tHtml("匹配 {0} / {1}", visibleGroupMessages.length, activeGroup.messages.length)}</span>` : ""}
              <button id="group-search-clear-btn" class="mini-link-btn" type="button">${tHtml("关闭")}</button>
            </div>`
          : ""
      }
      <div class="group-messages" data-chat-scroll-key="group:${escapeHtml(activeGroup.id)}">${readyBannerHtml}${msgsHtml}</div>
      <div class="group-composer ${!isMobile ? "wx-group-composer" : ""}">
        ${
          !isMobile
            ? `
          <div class="wx-composer-toolbar">
            <div class="wx-toolbar-left">
              <div class="workflow-mode-group compact">
                <button class="workflow-mode-btn ${workflowMode === "parallel" ? "active" : ""}" data-workflow-mode="parallel" type="button">${tHtml("并行")}</button>
                <button class="workflow-mode-btn ${workflowMode === "review" ? "active" : ""}" data-workflow-mode="review" type="button">${tHtml("评审")}</button>
                <button class="workflow-mode-btn ${workflowMode === "a2a_relay" ? "active" : ""}" data-workflow-mode="a2a_relay" type="button">${tHtml("接力")}</button>
              </div>
              ${
                workflowMode === "a2a_relay"
                  ? `<div class="workflow-hops-group compact">
                      <button class="workflow-hop-btn ${maxRelayHops === 1 ? "active" : ""}" data-relay-hops="1" type="button">${tHtml("1跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 2 ? "active" : ""}" data-relay-hops="2" type="button">${tHtml("2跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 3 ? "active" : ""}" data-relay-hops="3" type="button">${tHtml("3跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 5 ? "active" : ""}" data-relay-hops="5" type="button">${tHtml("5跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 10 ? "active" : ""}" data-relay-hops="10" type="button">${tHtml("10跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 30 ? "active" : ""}" data-relay-hops="30" type="button">${tHtml("30跳")}</button>
                      <button class="workflow-hop-btn ${maxRelayHops === 100 ? "active" : ""}" data-relay-hops="100" type="button">${tHtml("100跳")}</button>
                    </div>`
                  : ""
              }
              <button id="wx-group-target-popover-btn" class="wx-toolbar-chip ${selectedTargets.length > 0 || selectedAutoChannels.length > 0 || groupTargetPopoverOpen ? "active" : ""}" type="button" title="${tHtml("指定接收成员（输入 @ 也可快捷点名）")}">@ ${escapeHtml(selectedTargetLabel)}</button>
            </div>
            <div class="wx-toolbar-right">
              ${
                newTopicConfirmGroupId === activeGroup.id
                  ? `<div class="new-topic-confirm compact">
                      <button id="group-new-topic-keep-btn" class="btn primary" type="button">${tHtml("保留上下文")}</button>
                      <button id="group-new-topic-clean-btn" class="btn" type="button">${tHtml("全清空")}</button>
                      <button id="group-new-topic-cancel-btn" class="btn" type="button">${tHtml("取消")}</button>
                    </div>`
                  : `<button id="group-new-topic-btn" class="wx-toolbar-chip" type="button" title="${tHtml("清空记录并让网页成员新开对话")}">${tHtml("新话题")}</button>
                     ${canPinRound ? `<button id="group-pin-round-btn" class="wx-toolbar-chip" type="button" title="${tHtml("沉淀最近一轮结论至共享上下文")}">${ICON_PIN}<span>${tHtml("沉淀结论")}</span></button>` : ""}
                     <button id="group-toggle-stages-btn" class="wx-toolbar-chip ${showReviewStages ? "active" : ""}" type="button" title="${tHtml(showReviewStages ? "隐藏阶段" : "显示阶段")}">${tHtml(showReviewStages ? "隐藏阶段" : "显示阶段")}</button>`
              }
            </div>
          </div>
          <!-- Stack v0.5.17 (a-1): mode explainer as a visible one-line hint
               under the desktop composer toolbar. -->
          <div class="wx-mode-explainer">${escapeHtml(formatModeExplainer(workflowMode))}</div>
          ${
            groupTargetPopoverOpen
              ? `<div class="wx-target-popover">
                  <div class="wx-target-popover-head">
                    <span>${escapeHtml(targetHint)}</span>
                    <button id="wx-target-popover-close" class="wx-drawer-close" type="button">×</button>
                  </div>
                  <div class="group-target-chips grouped">
                    <button class="group-target-chip ${selectedTargets.length === 0 && selectedAutoIds.length === 0 ? "active" : ""}" data-group-target="all" type="button">${tHtml("全体成员")}</button>
                    ${desktopTargetChipsHtml}
                  </div>
                </div>`
              : ""
          }
          `
            : `
        <div class="group-target-chips grouped">
          <button class="group-target-chip ${selectedTargets.length === 0 && selectedAutoIds.length === 0 ? "active" : ""}" data-group-target="all" type="button">${tHtml("全体成员")}</button>
          ${targetCategories
            .map((cat) => {
              const allCatSelected =
                cat.items.length > 0 &&
                cat.items.every((m) => selectedTargets.some((t) => sameAccountKey(t, m.key)));
              const isAutoActive = selectedAutoIds.includes(cat.id);
              const autoBtnHtml =
                cat.items.length >= 2
                  ? `<button
                      class="group-target-chip target-auto-chip ${isAutoActive ? "active" : ""}"
                      data-group-target-auto="${escapeHtml(cat.id)}"
                      title="${tHtml("{0} 按剩余额度自动轮换选号（与该类具体 @ 互斥）", escapeHtml(cat.label))}"
                      type="button"
                    >${tHtml("自动")}</button>`
                  : "";
              return `
                <div class="target-category-group">
                  <button
                    class="target-category-badge ${allCatSelected || isAutoActive ? "active" : ""}"
                    data-group-target-cat="${escapeHtml(cat.id)}"
                    title="${tHtml("{0} · 点击全选或取消该类全部成员", escapeHtml(cat.label))}"
                    aria-label="${escapeHtml(cat.label)}"
                    type="button"
                  >${renderCategoryIcon(state, cat)}</button>
                  <div class="target-category-items">
                    ${autoBtnHtml}
                    ${cat.items
                      .map((m) => {
                        const selectedIdx = selectedTargets.findIndex((t) =>
                          sameAccountKey(t, m.key)
                        );
                        const activeTarget = selectedIdx >= 0;
                        const orderPrefix =
                          workflowMode === "review" && activeTarget
                            ? `${selectedIdx + 1}·`
                            : "";
                        return `
                          <button
                            class="group-target-chip ${activeTarget ? "active" : ""}"
                            data-group-target-provider="${escapeHtml(m.key.providerId)}"
                            data-group-target-uuid="${escapeHtml(m.key.uuid)}"
                            type="button"
                          >${orderPrefix}@${escapeHtml(shortMemberDisplayName(m.alias))}</button>
                        `;
                      })
                      .join("")}
                  </div>
                </div>
              `;
            })
            .join("")}
        </div>
        <div id="group-target-hint" class="group-composer-hint">${escapeHtml(targetHint)}</div>
        `
        }
        ${replyTo
          ? `<div class="group-reply-preview">
              <span class="group-reply-preview-text">${escapeHtml(t("回复 {0}").replace("{0}", replyTo.senderName))}: ${escapeHtml(replyTo.snippet)}</span>
              <button id="group-reply-cancel-btn" class="group-reply-cancel-btn" type="button" aria-label="${tHtml("取消回复")}">✕</button>
            </div>`
          : ""}
        ${workflowMode === "review" && !activeGroup.reviewShortAll && !activeGroup.leader
          ? `<button id="group-review-short-hint" class="group-review-short-hint" type="button" hidden>${tHtml("短消息 · 仅首位成员作答（点按改为全体作答）")}</button>`
          : ""}
        <div class="group-input-wrap">
          ${groupAttachRowHtml}
          <input id="group-file-input" type="file" multiple hidden />
          <div id="group-mention-menu" class="group-mention-menu" hidden></div>
          <div id="group-slash-menu" class="group-mention-menu slash-menu" hidden></div>
          <div class="group-input-row">
            <button id="group-attach-btn" class="btn direct-attach-btn" type="button" title="${tHtml("附加文件（最多 3 个，单个文件 ≤ 50MB）")}" ${groupSending ? "disabled" : ""}>+</button>
            <button id="group-template-btn" class="btn direct-attach-btn" type="button" title="${tHtml("Prompt 快捷指令模板（输入 / 呼出）")}">${ICON_TEMPLATE}</button>
            <textarea
              id="group-chat-input"
              class="group-chat-input"
              rows="${isMobilePlatform(state.platform) ? 1 : 2}"
              maxlength="4000"
              placeholder="${isMobilePlatform(state.platform) ? t("输入消息，@ 点名，/ 调出模板…") : t("输入消息，输入 @ 可点名成员，输入 / 可调出提示词模板（Enter 发送，Shift+Enter 换行）")}"
            >${escapeHtml(draftVal)}</textarea>
            <button id="group-send-btn" class="btn primary group-send-btn ${isMobile ? "icon-only" : ""}" type="button" title="${tHtml("发送")}" aria-label="${tHtml("发送")}" ${groupSending || groupStagingInFlight(activeGroup.id) ? "disabled" : ""}>${isMobile ? ICON_SEND : groupSending ? t("发送中…") : t("发送")}</button>
          </div>
        </div>
      </div>
    </main>
  `;
}

/** Stack v0.5.17 (b-1/b-2): streaming fast path + render throttle.
 *
 * While members stream, Rust emits a snapshot every ~450 ms and the old
 * code ran render() for each one — render() rebuilds the whole DOM
 * including the composer <textarea>, which destroys the IME/Gboard state
 * mid-typing and drops keystrokes. Two mitigations:
 *  - streamingOnlyChanges(): when the ONLY differences between two
 *    snapshots are content updates on streaming messages of the active
 *    group, tryUpdateStreamingBubblesInPlace() patches those bubbles'
 *    text directly and render() is skipped entirely — the composer node
 *    (and its IME state) is never destroyed while members stream.
 *  - Otherwise, snapshots arriving while a member streams are coalesced
 *    to at most one render per 900 ms (see the bootstrap listener).
 * Any change the diff does not recognise falls back to a full render —
 * the fast path can only delay a render, never drop one. */

function snapshotHasStreamingMessage(snap: ManagerSnapshot): boolean {
  return snap.groupChats.some((g) => g.messages.some((m) => m.status === "streaming"));
}

interface StreamingContentChange {
  gid: string;
  msgId: string;
  content: string;
}

function streamingOnlyChanges(
  prev: ManagerSnapshot,
  next: ManagerSnapshot
): StreamingContentChange[] | null {
  if (prev.activeGroupId !== next.activeGroupId) return null;
  if (!next.activeGroupId) return null;
  if (prev.groupChats.length !== next.groupChats.length) return null;
  if (JSON.stringify(prev.accounts ?? []) !== JSON.stringify(next.accounts ?? [])) return null;
  if (JSON.stringify(prev.activeAccount ?? null) !== JSON.stringify(next.activeAccount ?? null)) return null;
  if (JSON.stringify(prev.switchingAccount ?? null) !== JSON.stringify(next.switchingAccount ?? null)) return null;
  if (JSON.stringify(prev.settings) !== JSON.stringify(next.settings)) return null;
  if (prev.notice !== next.notice) return null;
  if (prev.modalActive !== next.modalActive) return null;
  if (prev.providers.length !== next.providers.length) return null;
  if ((prev.externalAgents?.length ?? 0) !== (next.externalAgents?.length ?? 0)) return null;
  const changes: StreamingContentChange[] = [];
  for (let gi = 0; gi < next.groupChats.length; gi += 1) {
    const pg = prev.groupChats[gi];
    const ng = next.groupChats[gi];
    if (!pg || pg.id !== ng.id) return null;
    // Whole group record except messages must be identical.
    if (
      JSON.stringify({ ...pg, messages: undefined }) !==
      JSON.stringify({ ...ng, messages: undefined })
    ) {
      return null;
    }
    if (pg.messages.length !== ng.messages.length) return null;
    for (let mi = 0; mi < ng.messages.length; mi += 1) {
      const pm = pg.messages[mi];
      const nm = ng.messages[mi];
      if (!pm || pm.id !== nm.id) return null;
      if (pm.status !== nm.status) return null;
      if ((pm.stageLabel ?? null) !== (nm.stageLabel ?? null)) return null;
      if (pm.error !== nm.error) return null;
      if (JSON.stringify(pm.media ?? []) !== JSON.stringify(nm.media ?? [])) return null;
      if (pm.content !== nm.content) {
        if (nm.status !== "streaming" || ng.id !== next.activeGroupId) return null;
        changes.push({ gid: ng.id, msgId: nm.id, content: nm.content });
      }
    }
  }
  return changes;
}

function tryUpdateStreamingBubblesInPlace(
  snap: ManagerSnapshot,
  changes: StreamingContentChange[]
): boolean {
  if (changes.length === 0) return true;
  const activeGroup = snap.groupChats.find((g) => g.id === snap.activeGroupId);
  if (!activeGroup) return false;
  const listEl = document.querySelector<HTMLElement>(
    `.group-messages[data-chat-scroll-key="group:${CSS.escape(activeGroup.id)}"]`
  );
  if (!listEl) return false;
  // Mention aliases, same set renderGroupRightStage uses for highlighting.
  const memberAliases = activeGroup.members.flatMap((m) => {
    const meta = resolveMemberMeta(snap, m);
    const alias = displayAccountAlias(meta.alias);
    const tag = memberProviderTag(m.providerId);
    return [alias, `${alias}(${tag})`, `${tag}:${alias}`];
  });
  const wasAtBottom =
    listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight <= 64;
  const forceBottom = forceChatScrollBottomKeys.has(`group:${activeGroup.id}`);
  for (const ch of changes) {
    const textEl = listEl.querySelector<HTMLElement>(
      `.group-msg[data-msg-id="${CSS.escape(ch.msgId)}"] .group-msg-text`
    );
    // No text node yet (still showing the "typing…" pending state) or a
    // collapsed review bubble — fall back to a full render.
    if (!textEl) return false;
    textEl.innerHTML = renderMessageTextWithMentions(ch.content, memberAliases);
  }
  if (wasAtBottom || forceBottom) {
    listEl.scrollTop = listEl.scrollHeight;
  }
  return true;
}

function render(): void {
  const root = document.querySelector<HTMLElement>("#app");
  if (!root || !snapshot) return;
  // Stack v0.5.42 (S1): diagnostic — a timestamped line per render
  // while the sheet is open, so the phone log can tell whether a
  // render landed inside a tap window (D1) or not (D2/D3). Paired
  // with the touch/click probes in bindSheetActionProbesOnce. Do NOT
  // remove before the S1 root cause is proven.
  if (groupActionSheet) {
    logDiag(`[muse-sheet-action] render while sheet open msgId=${groupActionSheet.msgId} t=${Date.now()}`);
  }
  saveChatMessageScrollPositions();
  // Stack v0.5.25 (F10): was a drawer open before this render? render()
  // rebuilds #app wholesale, so a drawer entrance animation must only
  // play on the closed -> open transition, not on every snapshot update
  // while it stays open.
  const detailDrawerWasOpen = Boolean(document.querySelector(".wx-detail-drawer"));
  const cueDrawerWasOpen = Boolean(document.querySelector(".cue-direct-drawer"));

  const focusedInput = document.activeElement;
  const preservedInputIds = new Set([
    "modal-alias-input",
    "modal-proxy-input",
    "modal-timezone-input",
    "modal-shortcut-input",
    "modal-group-name-input",
    "modal-group-search-input",
    "modal-group-context-input",
    "modal-skill-name-input",
    "modal-skill-desc-input",
    "modal-skill-content-input",
    "modal-adapters-json-input",
    "ext-agent-name-input",
    "ext-agent-url-input",
    "ext-agent-key-input",
    "ext-agent-model-input",
    "ext-agent-cmd-input",
    "ext-agent-args-input",
    "ext-agent-workdir-input",
    "group-chat-input",
    "group-search-input",
    "cue-direct-input",
    "direct-search-input",
    "cue-token-input",
    "mobile-messages-search",
    "mobile-contact-search",
    "desktop-search-input",
    "custom-site-name",
    "custom-site-short",
    "custom-site-url",
    "custom-site-hosts",
    "tpl-shortcut-input",
    "tpl-title-input",
    "tpl-content-input",
    "pool-name-input",
    "pool-proxies-input",
    "pool-timezone-input",
    "pool-sub-url-input",
    "pool-sub-filter-input",
  ]);
  const accountInputSelection =
    (focusedInput instanceof HTMLInputElement || focusedInput instanceof HTMLTextAreaElement) &&
    preservedInputIds.has(focusedInput.id)
      ? {
          id: focusedInput.id,
          start: focusedInput.selectionStart,
          end: focusedInput.selectionEnd,
          direction: focusedInput.selectionDirection,
        }
      : null;

  const provider = currentProvider(snapshot);
  const isMobile = isMobilePlatform(snapshot.platform);
  const isGroupsView = viewMode === "groups";
  const anyGroupNeedsAuth = snapshot.groupChats.some(groupHasNeedsAuth);
  const unreadTotal = totalUnreadCount();
  const hasAppUpdate = Boolean(updateState.result?.hasUpdate);
  const showMobileGroupStage =
    isMobile &&
    isGroupsView &&
    !mobileGroupListOpen &&
    Boolean(snapshot.activeGroupId && snapshot.groupChats.some((g) => g.id === snapshot!.activeGroupId));

  if (isMobile) {
    syncDesktopNoticeAutoDismiss(snapshot);
    if (showMobileGroupStage) {
      root.innerHTML = `
        <div class="mobile-shell wx-mobile">
          ${renderGroupRightStage(snapshot)}
          ${renderDesktopNoticeToast(snapshot)}
          ${renderDownloadToast()}
          ${renderModal(snapshot, provider)}
          ${renderGroupActionSheet()}
          ${renderTextSelectBar()}
          ${renderMediaLightbox()}
          ${renderVideoFullscreenOverlay()}
        </div>
      `;
    } else {
      const mobileBodyHtml =
        mobileTab === "messages"
          ? renderMobileMessagesTab(snapshot)
          : mobileTab === "me"
            ? renderMobileMeTab(snapshot)
            : renderMobileContactsTab(snapshot);
      root.innerHTML = `
        <div class="mobile-shell mobile-im-shell wx-mobile">
          <div class="mobile-im-body">${mobileBodyHtml}</div>
          <nav class="mobile-bottom-nav" aria-label="${tHtml("主导航")}">
            <button class="mobile-nav-item ${mobileTab === "messages" ? "active" : ""}" data-mobile-tab="messages" type="button">
              <span class="mobile-nav-icon">${ICON_CHAT_BUBBLE}${unreadTotal > 0 ? renderUnreadBadgeHtml(unreadTotal, "wx-unread-badge mobile-nav-badge") : anyGroupNeedsAuth ? `<span class="warn-dot" aria-hidden="true"></span>` : ""}</span>
              <span class="mobile-nav-label">${tHtml("消息")}</span>
            </button>
            <button class="mobile-nav-item ${mobileTab === "contacts" ? "active" : ""}" data-mobile-tab="contacts" type="button">
              <span class="mobile-nav-icon">${ICON_CONTACTS}</span>
              <span class="mobile-nav-label">${tHtml("联系人")}</span>
            </button>
            <button class="mobile-nav-item ${mobileTab === "me" ? "active" : ""}" data-mobile-tab="me" type="button">
              <span class="mobile-nav-icon">${ICON_ME}${hasAppUpdate ? `<span class="update-dot" aria-hidden="true"></span>` : ""}</span>
              <span class="mobile-nav-label">${tHtml("我")}</span>
            </button>
          </nav>
          ${renderDesktopNoticeToast(snapshot)}
          ${renderDownloadToast()}
          ${renderModal(snapshot, provider)}
          ${renderGroupActionSheet()}
          ${renderTextSelectBar()}
          ${renderMediaLightbox()}
          ${renderVideoFullscreenOverlay()}
        </div>
      `;
    }
  } else {
    syncDesktopNoticeAutoDismiss(snapshot);
    root.innerHTML = `
      <div class="desktop-shell wx-desktop ${snapshot.platform === "windows" ? "is-windows" : snapshot.platform === "macos" ? "is-macos" : ""}">
        ${renderDesktopLeftRail(snapshot)}
        ${renderDesktopMiddleColumn(snapshot, provider)}
        ${renderDesktopStageArea(snapshot, provider, isGroupsView)}
        ${renderDesktopNoticeToast(snapshot)}
        ${renderDownloadToast()}
        ${renderModal(snapshot, provider)}
        ${renderGroupActionSheet()}
        ${renderTextSelectBar()}
        ${renderMediaLightbox()}
        ${renderVideoFullscreenOverlay()}
      </div>
    `;
    applyDesktopSidebarDom(false);
    syncDesktopLeftPaneWidthToBackend(false);
  }

  // Stack v0.5.25 (F10): drawer entrance — the class is added only when
  // the drawer newly appears (see the capture at the top of render());
  // adding it here, synchronously before the next paint, makes the
  // animation run from the drawer's first frame.
  const detailDrawerEl = document.querySelector(".wx-detail-drawer");
  if (detailDrawerEl && !detailDrawerWasOpen) detailDrawerEl.classList.add("animate-in");
  const cueDrawerEl = document.querySelector(".cue-direct-drawer");
  if (cueDrawerEl && !cueDrawerWasOpen) cueDrawerEl.classList.add("animate-in");

  bindEvents(snapshot, provider);
  if (accountInputSelection) {
    // Stack v0.5.35 (R12): on mobile, do NOT re-focus the group
    // composer when the soft keyboard is closed — render() rebuilds
    // #app wholesale on every snapshot, and re-focusing the composer
    // here pops the keyboard back up after the user dismissed it
    // (proven HP: the keyboard auto-opened whenever a message arrived
    // in a group). The keyboard opens only on a real tap. When the
    // keyboard IS open (user typing) the focus is restored as before
    // so typing is not interrupted. Keyboard visibility uses the same
    // visualViewport check as the bootstrap iOS-viewport sync
    // (height < innerHeight - 80).
    const keyboardClosed =
      isMobile &&
      accountInputSelection.id === "group-chat-input" &&
      window.visualViewport &&
      window.visualViewport.height >= window.innerHeight - 80;
    if (!keyboardClosed) {
      const input = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(
        `#${accountInputSelection.id}`
      );
      input?.focus({ preventScroll: true });
      input?.setSelectionRange(
        accountInputSelection.start,
        accountInputSelection.end,
        accountInputSelection.direction ?? undefined
      );
    }
  }
  restoreChatMessageScrollPositions();
  // Stack v0.5.37 (U4c): refresh the long-press spotlight clone from
  // the live row — the rebuild above replaced the node the sheet
  // captured, and new messages may have scrolled it away. Only the
  // clone/menu position is touched here.
  refreshHeldSpotlight();
  // Stack v0.5.38: the opening render just consumed the animate-in
  // flag (the menu/spotlight animated in) — clear it so later
  // re-renders do not replay the animation.
  heldMenuAnimateIn = false;
  shouldAnimateModal = false;
  if (
    activeQuotaHoverKey &&
    snapshot &&
    !isMobilePlatform(snapshot.platform) &&
    modal.kind === "none"
  ) {
    const colonIdx = activeQuotaHoverKey.indexOf(":");
    const hoverPid = colonIdx > 0 ? activeQuotaHoverKey.slice(0, colonIdx) : "";
    const hoverUuid = colonIdx > 0 ? activeQuotaHoverKey.slice(colonIdx + 1) : "";
    const hoveredStrip = Array.from(
      document.querySelectorAll<HTMLElement>("[data-quota-hover-provider][data-quota-hover-uuid]")
    ).find(
      (el) => el.dataset.quotaHoverProvider === hoverPid && el.dataset.quotaHoverUuid === hoverUuid
    );
    if (hoveredStrip) {
      showQuotaHoverPopover(hoveredStrip, true);
    } else {
      hideQuotaHoverPopover();
    }
  } else if (activeQuotaHoverKey) {
    hideQuotaHoverPopover();
  }
}

function bindEvents(state: ManagerSnapshot, provider: ProviderInfo): void {
  // Stack v0.5.41 (S1): tap-outside / Escape listener (once) + activate
  // or maintain text-select mode for this render.
  bindTextSelectOutsideOnce();
  // Stack v0.5.42 (S1): sheet-action probes + delegated click listener
  // (both once) — probes first, so a probe click line lands before
  // the handler closes the sheet.
  bindSheetActionProbesOnce();
  bindSheetActionClickOnce();
  if (syncTextSelectMode(state)) {
    // The mode just ended (group changed / bubble gone) — drop the bar
    // on the next tick instead of re-entering render() mid-render.
    window.setTimeout(() => {
      if (!textSelectMode) render();
    }, 0);
  }
  // Stack v0.5.27 (V1): the video retry budget resets when the open
  // group changes (one "view session" per group).
  if (state.activeGroupId !== lastVideoGroupId) {
    lastVideoGroupId = state.activeGroupId;
    videoRetryCounts.clear();
  }
  const openSyncModal = async () => {
    if (modal.kind !== "none") return;
    let savedRelay = "";
    try {
      savedRelay = localStorage.getItem("maam_sync_relay_url") || "";
    } catch {
    }
    await setModal({
      kind: "sync",
      tab: "lan",
      includeProxy: false,
      selectedAccountKeys: state.accounts.map((a) => `${a.providerId}:${a.uuid}`),
      accountPickerExpanded: false,
      relayEnabled: false,
      relayUrlDraft: savedRelay || snapshot?.officialRelayUrl || "",
      lanSharePassDraft: "",
      lanShareInfo: null,
      lanPullAddrDraft: "",
      lanPullPassDraft: "",
      webdavUrlDraft: state.settings.webdav?.url ?? "",
      webdavUserDraft: state.settings.webdav?.username ?? "",
      webdavPassDraft: state.settings.webdav?.password ?? "",
      webdavFilenameDraft: state.settings.webdav?.filename || "maam-sync.maam",
      webdavSyncPassDraft: state.settings.webdav?.syncPassphrase ?? "",
      webdavAutoEnabled: Boolean(state.settings.webdav?.autoSyncEnabled),
      webdavAutoPullStartup: state.settings.webdav?.autoPullOnStartup ?? true,
      webdavAutoIntervalMins: state.settings.webdav?.autoPushIntervalMins ?? 15,
      webdavAutoIncludeProxy: Boolean(state.settings.webdav?.autoIncludeProxy),
      webdavHint: undefined,
      fileExportPassDraft: "",
      fileExportResult: null,
      fileImportJsonDraft: "",
      fileImportPassDraft: "",
      importSummary: null,
    });
  };

  const openAddModalForProvider = async (targetPid: ProviderId) => {
    await setModal({
      kind: "add",
      providerId: targetPid,
      draft: "",
      proxyDraft: "",
      proxyViaRelayDraft: false,
      proxyPoolIdDraft: "",
      proxyPoolNodeIdDraft: "",
      timezoneDraft: "",
      cookieDraft: "",
    });
  };

  const openAccountSession = async (targetPid: ProviderId, uuid: string) => {
    if (modal.kind !== "none" || state.conflicts.length > 0) return;
    clearUnreadForTarget(unreadKeyForAccount(targetPid, uuid));
    directTopicsOpen = false;
    if (
      viewMode === "provider" &&
      !state.activeGroupId &&
      state.activeAccount?.providerId === targetPid &&
      state.activeAccount?.uuid === uuid &&
      !isMobilePlatform(state.platform)
    ) {
      rerenderPreservingScroll();
      return;
    }
    const targetAccount = state.accounts.find(
      (a) => a.providerId === targetPid && a.uuid === uuid
    );
    const alreadyWarm = state.warmAccounts.some(
      (k) => k.providerId === targetPid && k.uuid === uuid
    );
    if (usesNativeDirectStage(targetAccount)) {
      cueStageError = "";
    }
    const ok = await callCommand(
      "switch_account",
      { providerId: targetPid, uuid },
      alreadyWarm || usesNativeDirectStage(targetAccount)
        ? null
        : { providerId: targetPid, uuid }
    );
    if (ok && isMobilePlatform(state.platform)) {
      const refreshed = snapshot?.accounts.find(
        (a) => a.providerId === targetPid && a.uuid === uuid
      );
      if (usesNativeDirectStage(refreshed)) {
        await setModal({ kind: "cue-auth", providerId: targetPid, uuid });
      }
    }
  };

  const openExternalDirectSession = async (ext: ExternalAgentRecord) => {
    const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
    clearUnreadForTarget(unreadKeyForAccount(pid, ext.id));
    directTopicsOpen = false;
    cueStageError = "";
    viewMode = "provider";
    const ok = await callCommand("switch_account", { providerId: pid, uuid: ext.id }, null);
    if (ok) {
      await setModal({ kind: "cue-auth", providerId: pid, uuid: ext.id });
    }
  };

  document.querySelectorAll<HTMLElement>("[data-mobile-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.mobileTab as MobileTab | undefined;
      if (!next || mobileTab === next) return;
      mobileTab = next;
      mobileQuickMenuOpen = false;
      mobileGroupToolsOpen = false;
      mobileGroupHeaderMenuOpen = false;
      mobileMembersExpanded = false;
      mobileGroupListOpen = true;
      render();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-toggle-qq-group]").forEach((head) => {
    head.addEventListener("click", () => {
      const groupKey = head.dataset.toggleQqGroup;
      if (!groupKey) return;
      if (mobileCollapsedGroups.has(groupKey)) {
        mobileCollapsedGroups.delete(groupKey);
      } else {
        mobileCollapsedGroups.add(groupKey);
      }
      saveCollapsedMobileGroups();
      rerenderPreservingScroll();
    });
  });

  document.querySelector("#mobile-quick-menu-btn")?.addEventListener("click", (ev) => {
    ev.stopPropagation();
    mobileQuickMenuOpen = !mobileQuickMenuOpen;
    rerenderPreservingScroll();
  });

  document.querySelector("#mobile-quick-backdrop")?.addEventListener("click", () => {
    mobileQuickMenuOpen = false;
    rerenderPreservingScroll();
  });

  document.querySelectorAll<HTMLElement>("[data-quick-add-provider]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const targetPid = btn.dataset.quickAddProvider as ProviderId | undefined;
      mobileQuickMenuOpen = false;
      if (!targetPid) return;
      await openAddModalForProvider(targetPid);
    });
  });

  document.querySelectorAll<HTMLElement>("[data-quick-task]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const task = QUICK_TASKS.find((q) => q.id === btn.dataset.quickTask);
      if (!task) return;
      pendingQuickTask = { template: task.template, mode: task.mode };
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      if (activeGroup) {
        viewMode = "groups";
        mobileGroupListOpen = false;
        await applyPendingQuickTask(activeGroup.id, activeGroup.maxRelayHops ?? 2);
        render();
      } else {
        viewMode = "groups";
        mobileGroupListOpen = true;
        render();
      }
    });
  });

  // Stack v0.5.6 (item 8): pull down on the Messages list to refresh
  // quotas live. Only fires from the very top of the list; the indicator
  // grows with the pull, and releasing past the threshold calls
  // trigger_quota_sync (real sync for all accounts — never a webview).
  const ptrScrollEl = document.querySelector<HTMLElement>(".mobile-im-scroll");
  const ptrIndicatorEl = document.querySelector<HTMLElement>(".ptr-indicator");
  if (ptrScrollEl && ptrIndicatorEl && !ptrRefreshing) {
    let ptrStartY = 0;
    let ptrPulling = false;
    let ptrDist = 0;
    // Stack v0.5.7 (item 6): the old handler wrote style.height +
    // replaceChildren on EVERY touchmove (layout thrash = the "ngadat"
    // pull). Now moves only record the latest pull; one rAF per frame
    // applies it, and only when the height/label actually changed.
    let ptrRafId = 0;
    let ptrPendingDy = 0;
    let ptrLastHeight = -1;
    let ptrLastReady: boolean | null = null;
    const ptrReset = () => {
      ptrPulling = false;
      ptrDist = 0;
      ptrPendingDy = 0;
      ptrLastHeight = -1;
      ptrLastReady = null;
      if (ptrRafId) {
        cancelAnimationFrame(ptrRafId);
        ptrRafId = 0;
      }
      ptrIndicatorEl.style.height = "";
      ptrIndicatorEl.classList.remove("ready");
      ptrIndicatorEl.querySelector("span:last-child")?.replaceChildren(t("继续下拉刷新"));
    };
    const ptrApplyFrame = () => {
      ptrRafId = 0;
      if (!ptrPulling) return;
      ptrDist = Math.min(Math.max(ptrPendingDy, 0) * 0.6, 72);
      const heightPx = Math.round(ptrDist);
      if (heightPx !== ptrLastHeight) {
        ptrLastHeight = heightPx;
        ptrIndicatorEl.style.height = heightPx > 0 ? `${heightPx}px` : "";
      }
      const ready = ptrDist >= 56;
      if (ready !== ptrLastReady) {
        ptrLastReady = ready;
        ptrIndicatorEl.classList.toggle("ready", ready);
        ptrIndicatorEl
          .querySelector("span:last-child")
          ?.replaceChildren(t(ready ? "松开立即刷新" : "继续下拉刷新"));
      }
    };
    ptrScrollEl.addEventListener(
      "touchstart",
      (e) => {
        if (ptrScrollEl.scrollTop <= 0 && !ptrRefreshing) {
          ptrStartY = e.changedTouches[0].clientY;
          ptrPulling = true;
          ptrDist = 0;
        }
      },
      { passive: true }
    );
    ptrScrollEl.addEventListener(
      "touchmove",
      (e) => {
        if (!ptrPulling) return;
        const dy = e.changedTouches[0].clientY - ptrStartY;
        if (dy > 0 && ptrScrollEl.scrollTop <= 0) {
          e.preventDefault();
          ptrPendingDy = dy;
          if (!ptrRafId) ptrRafId = requestAnimationFrame(ptrApplyFrame);
        } else {
          ptrReset();
        }
      },
      { passive: false }
    );
    ptrScrollEl.addEventListener(
      "touchend",
      async () => {
        if (!ptrPulling) return;
        const shouldRefresh = ptrDist >= 56;
        ptrReset();
        if (!shouldRefresh) return;
        ptrRefreshing = true;
        render();
        try {
          // Stack v0.5.7 (item 6): don't block the UI on the full sync —
          // the backend already returns after spawning per-account
          // refreshes, and the spinner stops on done OR on timeout.
          await Promise.race([
            callCommand("trigger_quota_sync"),
            new Promise((resolve) => window.setTimeout(resolve, 25000)),
          ]);
        } finally {
          ptrRefreshing = false;
          render();
        }
      },
      { passive: true }
    );
    ptrScrollEl.addEventListener("touchcancel", ptrReset, { passive: true });
  }

  document.querySelectorAll<HTMLElement>("[data-quick-action]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const action = btn.dataset.quickAction;
      mobileQuickMenuOpen = false;
      if (action === "create-group") {
        await openCreateGroupModal(state);
      } else if (action === "wizard") {
        await setModal({
          kind: "wizard",
          step: 1,
          choice: null,
          aliasDraft: "",
          busy: false,
          addedProviderId: null,
          addedUuid: null,
        });
      } else if (action === "external") {
        await openExternalAgentsModal();
      } else if (action === "sync") {
        await openSyncModal();
      }
    });
  });

  const mobileMsgSearchInput = document.querySelector<HTMLInputElement>("#mobile-messages-search");
  mobileMsgSearchInput?.addEventListener("input", () => {
    mobileMessagesQuery = mobileMsgSearchInput.value;
    rerenderPreservingScroll();
  });

  document.querySelector("#mobile-messages-search-clear")?.addEventListener("click", () => {
    mobileMessagesQuery = "";
    rerenderPreservingScroll();
  });

  const mobileSearchInput = document.querySelector<HTMLInputElement>("#mobile-contact-search");
  mobileSearchInput?.addEventListener("input", () => {
    mobileContactQuery = mobileSearchInput.value;
    rerenderPreservingScroll();
  });

  document.querySelector("#mobile-contact-search-clear")?.addEventListener("click", () => {
    mobileContactQuery = "";
    rerenderPreservingScroll();
  });

  // Stack v0.5.14 (Kontak refresh): live quota sync for all accounts
  // from the Contacts tab — the bars currently show the last cached
  // probe. Same trigger_quota_sync as the Messages pull-to-refresh
  // (real sync, never a webview); the spinner stops on done OR on a
  // 25 s timeout, same as PTR.
  document.querySelector("#mobile-contacts-refresh-btn")?.addEventListener("click", async () => {
    if (contactsRefreshing) return;
    contactsRefreshing = true;
    render();
    try {
      await Promise.race([
        callCommand("trigger_quota_sync"),
        new Promise((resolve) => window.setTimeout(resolve, 25000)),
      ]);
    } finally {
      contactsRefreshing = false;
      render();
    }
  });

  document.querySelector("#mobile-goto-contacts-btn")?.addEventListener("click", () => {
    mobileTab = "contacts";
    render();
  });

  document.querySelector("#mobile-mark-all-read-btn")?.addEventListener("click", () => {
    clearAllUnread();
    rerenderPreservingScroll();
  });

  document.querySelector("#update-remind-later-btn")?.addEventListener("click", async () => {
    await setModal({ kind: "none" });
  });

  document.querySelector("#update-disable-auto-btn")?.addEventListener("click", async () => {
    setAutoUpdateCheckEnabled(false);
    await setModal({ kind: "none" });
  });

  document.querySelector("#toggle-auto-update-btn")?.addEventListener("click", () => {
    setAutoUpdateCheckEnabled(!isAutoUpdateCheckEnabled());
    rerenderPreservingScroll();
  });

  document.querySelectorAll<HTMLElement>("[data-mobile-ext-chat-id]").forEach((row) => {
    row.addEventListener("click", async () => {
      if (modal.kind !== "none") return;
      const eid = row.dataset.mobileExtChatId;
      const ext = (state.externalAgents ?? []).find((e) => e.id === eid);
      if (ext) {
        await openExternalDirectSession(ext);
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.desktopTab as DesktopTab | undefined;
      if (!next || desktopTab === next) return;
      desktopTab = next;
      desktopQuickMenuOpen = false;
      rerenderPreservingScroll();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-chat-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const next = btn.dataset.chatFilter;
      if (!next || chatPlatformFilter === next) return;
      saveScrollPosition();
      const bar = btn.closest<HTMLElement>(".wx-chat-filter-bar");
      if (bar) lastChatFilterBarScrollLeft = bar.scrollLeft;
      setChatPlatformFilter(next);
      scrollOffsets["desktop:chats"] = 0;
      scrollOffsets["mobile:messages"] = 0;
      render();
      restoreScrollPosition();
    });
  });

  const desktopSearchInput = document.querySelector<HTMLInputElement>("#desktop-search-input");
  desktopSearchInput?.addEventListener("input", () => {
    desktopSearchQuery = desktopSearchInput.value;
    rerenderPreservingScroll();
  });

  document.querySelector("#desktop-search-clear")?.addEventListener("click", () => {
    desktopSearchQuery = "";
    rerenderPreservingScroll();
  });

  document.querySelector("#desktop-quick-plus-btn")?.addEventListener("click", (ev) => {
    ev.stopPropagation();
    desktopQuickMenuOpen = !desktopQuickMenuOpen;
    rerenderPreservingScroll();
  });

  document.querySelector("#desktop-quick-backdrop")?.addEventListener("click", () => {
    desktopQuickMenuOpen = false;
    rerenderPreservingScroll();
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-quick-add]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const targetPid = btn.dataset.desktopQuickAdd as ProviderId | undefined;
      desktopQuickMenuOpen = false;
      if (!targetPid) return;
      await openAddModalForProvider(targetPid);
    });
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-add-provider]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const targetPid = btn.dataset.desktopAddProvider as ProviderId | undefined;
      if (!targetPid) return;
      await openAddModalForProvider(targetPid);
    });
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-quick-action]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const action = btn.dataset.desktopQuickAction;
      desktopQuickMenuOpen = false;
      if (action === "create-group") {
        await openCreateGroupModal(state);
      } else if (action === "custom-provider") {
        await setModal({
          kind: "custom-provider",
          nameDraft: "",
          shortNameDraft: "",
          entryUrlDraft: "",
          allowedHostsDraft: "",
        });
      } else if (action === "external") {
        await openExternalAgentsModal();
      } else if (action === "proxy-pool") {
        await openProxyPoolModal();
      } else if (action === "sync") {
        await openSyncModal();
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-toggle-desktop-group]").forEach((head) => {
    head.addEventListener("click", () => {
      const groupKey = head.dataset.toggleDesktopGroup;
      if (!groupKey) return;
      toggleDesktopCollapsedGroup(groupKey);
      rerenderPreservingScroll();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-pin-id]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const itemId = btn.dataset.desktopPinId;
      if (!itemId) return;
      toggleDesktopPin(itemId);
      rerenderPreservingScroll();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-desktop-ext-id]").forEach((row) => {
    row.addEventListener("click", async () => {
      if (modal.kind !== "none") return;
      const eid = row.dataset.desktopExtId;
      const ext = (state.externalAgents ?? []).find((e) => e.id === eid);
      if (!ext) return;
      const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
      clearUnreadForTarget(unreadKeyForAccount(pid, ext.id));
      directTopicsOpen = false;
      cueStageError = "";
      viewMode = "provider";
      await callCommand("switch_account", { providerId: pid, uuid: ext.id }, null);
    });
  });

  document.querySelector("#desktop-drawer-toggle-btn")?.addEventListener("click", () => {
    void setDesktopDrawerOpen(!desktopDrawerOpen);
  });

  document.querySelector("#desktop-drawer-close-btn")?.addEventListener("click", () => {
    void setDesktopDrawerOpen(false);
  });

  const syncDrawerIfNeeded = () => {
    if (!desktopDrawerOpen) return;
    const hasDrawerEl = Boolean(document.querySelector(".wx-detail-drawer"));
    if (canShowDesktopDrawer() !== hasDrawerEl) {
      rerenderPreservingScroll();
    }
  };

  document.querySelectorAll<HTMLButtonElement>("[data-toggle-desktop-pane]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const pane = btn.dataset.toggleDesktopPane;
      if (pane === "rail") {
        desktopSidebarLayout.railVisible = !desktopSidebarLayout.railVisible;
      } else if (pane === "list") {
        desktopSidebarLayout.listVisible = !desktopSidebarLayout.listVisible;
      } else {
        return;
      }
      saveDesktopSidebarLayout();
      applyDesktopSidebarDom(true);
      syncDesktopLeftPaneWidthToBackend(true);
      syncDrawerIfNeeded();
    });
  });

  const attachColResizer = (
    el: HTMLElement | null,
    onMove: (dx: number, startRail: number, startList: number) => void,
    onReset: () => void
  ) => {
    if (!el) return;
    el.addEventListener("dblclick", (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      onReset();
      saveDesktopSidebarLayout();
      applyDesktopSidebarDom(true);
      syncDesktopLeftPaneWidthToBackend(true);
      syncDrawerIfNeeded();
    });
    el.addEventListener("pointerdown", (ev) => {
      if (ev.button !== 0 || modal.kind !== "none") return;
      ev.preventDefault();
      ev.stopPropagation();
      el.setPointerCapture(ev.pointerId);
      el.classList.add("dragging");
      document.body.classList.add("wx-col-resizing");
      const startX = ev.clientX;
      const startRail = desktopSidebarLayout.railWidth;
      const startList = desktopSidebarLayout.listWidth;
      const handleMove = (mv: PointerEvent) => {
        onMove(mv.clientX - startX, startRail, startList);
        applyDesktopSidebarDom(false);
        syncDesktopLeftPaneWidthToBackend(false);
      };
      const handleUp = () => {
        el.classList.remove("dragging");
        document.body.classList.remove("wx-col-resizing");
        el.removeEventListener("pointermove", handleMove);
        el.removeEventListener("pointerup", handleUp);
        el.removeEventListener("pointercancel", handleUp);
        saveDesktopSidebarLayout();
        applyDesktopSidebarDom(false);
        syncDesktopLeftPaneWidthToBackend(true);
        syncDrawerIfNeeded();
      };
      el.addEventListener("pointermove", handleMove);
      el.addEventListener("pointerup", handleUp);
      el.addEventListener("pointercancel", handleUp);
    });
  };

  attachColResizer(
    document.querySelector<HTMLElement>("#wx-rail-resizer"),
    (dx, startRail) => {
      const raw = startRail + dx;
      if (raw < DESKTOP_RAIL_COLLAPSE_THRESHOLD) {
        desktopSidebarLayout.railVisible = false;
      } else {
        desktopSidebarLayout.railVisible = true;
        desktopSidebarLayout.railWidth = Math.max(
          DESKTOP_RAIL_MIN_W,
          Math.min(DESKTOP_RAIL_MAX_W, Math.round(raw))
        );
      }
    },
    () => {
      desktopSidebarLayout.railVisible = true;
      desktopSidebarLayout.railWidth = DESKTOP_RAIL_DEFAULT_W;
    }
  );

  attachColResizer(
    document.querySelector<HTMLElement>("#wx-list-resizer"),
    (dx, _startRail, startList) => {
      const raw = startList + dx;
      if (raw < DESKTOP_LIST_COLLAPSE_THRESHOLD) {
        desktopSidebarLayout.listVisible = false;
      } else {
        desktopSidebarLayout.listVisible = true;
        desktopSidebarLayout.listWidth = Math.max(
          DESKTOP_LIST_MIN_W,
          Math.min(DESKTOP_LIST_MAX_W, Math.round(raw))
        );
      }
    },
    () => {
      desktopSidebarLayout.listVisible = true;
      desktopSidebarLayout.listWidth = DESKTOP_LIST_DEFAULT_W;
    }
  );

  document.querySelector("#drawer-group-edit-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await openEditGroupModal(g);
  });

  // Stack v0.5.18 (b): expand / collapse the capped desktop member list.
  document.querySelector("#drawer-group-members-show-all-btn")?.addEventListener("click", () => {
    desktopMembersExpanded = !desktopMembersExpanded;
    rerenderPreservingScroll();
  });

  document.querySelector("#drawer-group-edit-add-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await openEditGroupModal(g);
  });

  document.querySelector("#drawer-group-knowledge-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await openGroupKnowledgeModal(g);
  });

  document.querySelector("#drawer-group-export-btn")?.addEventListener("click", () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g && g.messages.length > 0) {
      void exportConversationMarkdown(`${g.name}.md`, t("群聊：{0}", g.name), g.messages);
    }
  });

  document.querySelector("#drawer-group-clear-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await callCommand("clear_group_messages", { groupId: g.id });
  });

  document.querySelector("#drawer-group-mute-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await callCommand("set_group_muted", { groupId: g.id, muted: !g.muted });
  });

  // Stack v0.5.9 (F-1): set/clear the group leader from either drawer.
  // Replacing a leader asks first; tapping the current leader clears it.
  document.querySelectorAll("[data-set-leader-btn]").forEach((el) => {
    el.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const gid = (el as HTMLElement).dataset.leaderGroupId;
      const pid = (el as HTMLElement).dataset.leaderProvider;
      const uuid = (el as HTMLElement).dataset.leaderUuid;
      const isActive = (el as HTMLElement).dataset.leaderActive === "1";
      if (!gid || !pid || !uuid) return;
      const g = state.groupChats.find((x) => x.id === gid);
      if (!g) return;
      if (isActive) {
        await callCommand("set_group_leader", { groupId: gid, member: null });
        return;
      }
      if (g.leader) {
        const alias = displayAccountAlias(
          resolveMemberMeta(state, { providerId: pid, uuid }).alias
        );
        if (!window.confirm(t("确定把 leader 换成「{0}」吗？", alias))) return;
      }
      await callCommand("set_group_leader", {
        groupId: gid,
        member: { providerId: pid, uuid },
      });
    });
  });

  // Stack v0.5.8 (item E): mute/unmute one member from the group info drawer.
  document.querySelectorAll("[data-mute-member-btn], .wx-drawer-grid-mute-btn").forEach((el) => {
    el.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const btn = ev.currentTarget as HTMLElement;
      const g =
        state.groupChats.find((x) => x.id === state.activeGroupId) ??
        state.groupChats[0];
      const providerId = btn.dataset.muteMemberProvider;
      const uuid = btn.dataset.muteMemberUuid;
      if (!g || !providerId || !uuid) return;
      const muted = btn.dataset.muteMemberMuted !== "1";
      await callCommand("set_group_member_muted", {
        groupId: g.id,
        member: { providerId, uuid },
        muted,
      });
    });
  });

  document.querySelector("#drawer-group-delete-btn")?.addEventListener("click", async () => {
    const g =
      state.groupChats.find((x) => x.id === state.activeGroupId) ??
      state.groupChats[0];
    if (g) await setModal({ kind: "delete-group", group: g });
  });

  document.querySelector("#drawer-ext-edit-btn")?.addEventListener("click", async () => {
    const ext = findExternalAgent(state, state.activeAccount);
    if (ext) await openExternalAgentsModal(ext);
  });

  document.querySelector("#wx-group-target-popover-btn")?.addEventListener("click", (ev) => {
    ev.stopPropagation();
    groupTargetPopoverOpen = !groupTargetPopoverOpen;
    rerenderPreservingScroll();
  });

  document.querySelector("#wx-target-popover-close")?.addEventListener("click", () => {
    groupTargetPopoverOpen = false;
    rerenderPreservingScroll();
  });

  document.querySelector("#community-btn")?.addEventListener("click", () => {
    if (modal.kind !== "none") return;
    void openCommunityModal(false);
  });

  document.querySelector("#update-community-btn")?.addEventListener("click", () => {
    void openCommunityModal(false);
  });

  document.querySelector("#community-refresh-btn")?.addEventListener("click", () => {
    if (modal.kind === "community" && !modal.loading) {
      void openCommunityModal(true);
    }
  });

  document.querySelector("#community-copy-wechat-btn")?.addEventListener("click", (ev) => {
    const btn = ev.currentTarget as HTMLButtonElement;
    const wechatId = btn.dataset.copyWechat ?? "";
    void copyTextWithFlash(wechatId, btn, t("已复制群号"));
  });

  document.querySelector("#community-copy-telegram-btn")?.addEventListener("click", (ev) => {
    const btn = ev.currentTarget as HTMLButtonElement;
    const telegramUrl = btn.dataset.copyTelegram ?? "";
    void copyTextWithFlash(telegramUrl, btn, t("已复制链接"));
  });

  document.querySelector("#community-open-telegram-btn")?.addEventListener("click", async (ev) => {
    const url = (ev.currentTarget as HTMLButtonElement).dataset.telegramUrl;
    if (!url) return;
    await invoke("open_external_url", { url }).catch(() => {});
  });

  document.querySelector("#community-open-github-btn")?.addEventListener("click", async (ev) => {
    const url = (ev.currentTarget as HTMLButtonElement).dataset.githubUrl;
    if (!url) return;
    await invoke("open_external_url", { url }).catch(() => {});
  });

  document.querySelectorAll<HTMLElement>("[data-wx-drag]").forEach((el) => {
    el.addEventListener("mousedown", (ev) => {
      if (isMobilePlatform(state.platform) || ev.button !== 0 || modal.kind !== "none") return;
      const target = ev.target as HTMLElement | null;
      if (
        target?.closest(
          "button, a, input, textarea, select, [role='button'], [role='menu'], .wx-search-box, .wx-mode-seg, .wx-pane-toggle-group, .wx-col-resizer"
        )
      ) {
        return;
      }
      if (ev.detail === 2) {
        void invoke("window_control", { action: "toggle_maximize" }).catch(() => {});
      } else {
        void invoke("window_control", { action: "start_dragging" }).catch(() => {});
      }
    });
  });

  document.querySelector("#win-minimize-btn")?.addEventListener("click", () => {
    void invoke("window_control", { action: "minimize" }).catch(() => {});
  });
  document.querySelector("#win-maximize-btn")?.addEventListener("click", () => {
    void invoke("window_control", { action: "toggle_maximize" }).catch(() => {});
  });
  document.querySelector("#win-close-btn")?.addEventListener("click", () => {
    void invoke("window_control", { action: "close" }).catch(() => {});
  });

  document.querySelector("#group-chat-rail-btn")?.addEventListener("click", async () => {
    if (viewMode === "groups") {
      if (isMobilePlatform(state.platform) && !mobileGroupListOpen) {
        mobileGroupListOpen = true;
        render();
      }
      return;
    }
    if (modal.kind !== "none") {
      await setModal({ kind: "none" });
    }
    viewMode = "groups";
    mobileGroupListOpen = isMobilePlatform(state.platform) && !state.activeGroupId;
    const targetId = state.activeGroupId ?? state.groupChats[0]?.id ?? null;
    await callCommand("select_group_chat", { groupId: targetId });
    if (targetId) {
      const targetGroup = state.groupChats.find((g) => g.id === targetId);
      await applyPendingQuickTask(targetId, targetGroup?.maxRelayHops ?? 2);
      render();
    }
  });

  document.querySelector("#mobile-group-back-btn")?.addEventListener("click", () => {
    mobileGroupToolsOpen = false;
    mobileGroupHeaderMenuOpen = false;
    mobileMembersExpanded = false;
    mobileGroupListOpen = true;
    render();
  });

  /** Stack v0.5.15 (§11): the Mode row in the group settings drawer
   * opens the same mode sheet as the header "..." menu item. */
  document.querySelector("#group-mode-row-btn")?.addEventListener("click", async () => {
    if (!state.activeGroupId) return;
    await setModal({ kind: "group-mode", groupId: state.activeGroupId });
  });

  /** Stack v0.5.11 (item 5): "?" opens the group-features help popup —
   * one button in the mobile tools drawer ops row, one in the desktop
   * group header. */
  document.querySelectorAll("[data-open-group-help]").forEach((el) => {
    el.addEventListener("click", async () => {
      if (modal.kind !== "none" || !state.activeGroupId) return;
      await setModal({ kind: "group-help", groupId: state.activeGroupId });
    });
  });

  /** Stack v0.5.5: tapping the group header opens group info (edit members & name). */
  document.querySelector("#wx-mob-group-title-btn")?.addEventListener("click", () => {
    const g = state.activeGroupId
      ? state.groupChats.find((x) => x.id === state.activeGroupId)
      : undefined;
    if (g) void openEditGroupModal(g);
  });

  /** Stack v0.5.5: dismiss the slim "group ready" banner for this group. */
  document.querySelector("[data-dismiss-ready-banner]")?.addEventListener("click", (ev) => {
    const id = (ev.currentTarget as HTMLElement).dataset.dismissReadyBanner;
    if (id) dismissedGroupReadyBanner.add(id);
    rerenderPreservingScroll();
  });

  /** Stack v0.5.8: expand the capped empty-state member list for this group. */
  document.querySelector("[data-expand-empty-members]")?.addEventListener("click", (ev) => {
    const id = (ev.currentTarget as HTMLElement).dataset.expandEmptyMembers;
    if (id) expandedEmptyMembers.add(id);
    rerenderPreservingScroll();
  });

  /** Stack v0.5.5: empty-state first-prompt examples prefill the composer like quick tasks. */
  document.querySelectorAll<HTMLElement>("[data-empty-quick-task]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const task = QUICK_TASKS.find((q) => q.id === btn.dataset.emptyQuickTask);
      if (!task || !state.activeGroupId) return;
      pendingQuickTask = { template: task.template, mode: task.mode };
      const g = state.groupChats.find((x) => x.id === state.activeGroupId);
      await applyPendingQuickTask(state.activeGroupId, g?.maxRelayHops ?? 2);
      render();
      const input = document.querySelector<HTMLTextAreaElement>("#group-chat-input");
      if (input) {
        input.focus();
        autoGrowGroupComposerInput(input);
      }
    });
  });

  /** Stack v0.5.28 (S8): close button inside the full drawer — the
   * drawer covers the header toggle while open, so this (plus the
   * scrim edge tap in the document click handler) is how it closes. */
  document.querySelector("#wx-mob-group-tools-close-btn")?.addEventListener("click", () => {
    mobileGroupToolsOpen = false;
    rerenderPreservingScroll();
  });

  /** Stack v0.5.18 (c): "..." opens the WA-style header menu (Mode /
   * chat location / Pengaturan Grup), not the big tools drawer. Opening
   * the menu closes the drawer so the two never stack. */
  document.querySelector("#mobile-group-tools-toggle-btn")?.addEventListener("click", () => {
    // Stack v0.5.30 (D10): toggle without rebuilding #app. The drawer
    // covers the header toggle while open (0.5.28 S8), so it is
    // effectively never open here — but if it is, fall back to the full
    // rerender so the drawer really closes.
    if (!mobileGroupHeaderMenuOpen && mobileGroupToolsOpen) {
      mobileGroupToolsOpen = false;
      mobileGroupHeaderMenuOpen = true;
      rerenderPreservingScroll();
      document.querySelector(".wx-mob-header-menu")?.classList.add("animate-in");
      return;
    }
    setMobileHeaderMenuOpen(!mobileGroupHeaderMenuOpen);
  });

  /** Stack v0.5.18 (c): header menu items. Mode reuses the existing
   * group-mode sheet (3 modes, active checked there); chat location
   * reuses the same side/main toggle as the drawer rows; Pengaturan Grup
   * opens the tools drawer (member list starts capped at 5). */
  document.querySelector("#wx-mob-menu-mode-btn")?.addEventListener("click", async () => {
    mobileGroupHeaderMenuOpen = false;
    if (!state.activeGroupId) return;
    await setModal({ kind: "group-mode", groupId: state.activeGroupId });
  });

  document.querySelector("#wx-mob-menu-side-chat-btn")?.addEventListener("click", async () => {
    mobileGroupHeaderMenuOpen = false;
    await toggleGroupSideChat();
    rerenderPreservingScroll();
  });

  document.querySelector("#wx-mob-menu-settings-btn")?.addEventListener("click", () => {
    mobileGroupHeaderMenuOpen = false;
    mobileMembersExpanded = false;
    mobileGroupToolsOpen = true;
    rerenderPreservingScroll();
  });

  /** Stack v0.5.18 (b): expand / collapse the capped mobile member list. */
  document.querySelector("#wx-mob-members-show-all-btn")?.addEventListener("click", () => {
    mobileMembersExpanded = !mobileMembersExpanded;
    rerenderPreservingScroll();
  });

  document.querySelectorAll<HTMLElement>("[data-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const nextId = btn.dataset.provider as ProviderId;
      if (!nextId || (viewMode === "provider" && nextId === state.selectedProviderId)) return;
      if (modal.kind !== "none") {
        await setModal({ kind: "none" });
      }
      viewMode = "provider";
      await callCommand("select_provider", { providerId: nextId });
    });
  });

  const handleOpenCreateGroup = async (ev: Event) => {
    ev.stopPropagation();
    await openCreateGroupModal(state);
  };
  document.querySelector("#create-group-btn")?.addEventListener("click", handleOpenCreateGroup);
  document.querySelector("#stage-create-group-btn")?.addEventListener("click", handleOpenCreateGroup);

  const handleOpenExternalAgents = async (ev: Event) => {
    ev.stopPropagation();
    await openExternalAgentsModal();
  };
  document
    .querySelector("#manage-external-agents-btn")
    ?.addEventListener("click", handleOpenExternalAgents);
  document
    .querySelector("#open-external-agents-from-group-btn")
    ?.addEventListener("click", handleOpenExternalAgents);

  document.querySelectorAll<HTMLElement>("[data-open-ext-agent-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "none") return;
      const eid = btn.dataset.openExtAgentId;
      const ext = (state.externalAgents ?? []).find((a) => a.id === eid);
      if (ext) {
        await openExternalAgentsModal(ext);
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-edit-group-id]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const gid = btn.dataset.editGroupId;
      const g = state.groupChats.find((x) => x.id === gid);
      if (g) {
        await openEditGroupModal(g);
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-delete-group-id]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const gid = btn.dataset.deleteGroupId;
      const g = state.groupChats.find((x) => x.id === gid);
      if (g) {
        await setModal({ kind: "delete-group", group: g });
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-select-group-id]").forEach((row) => {
    row.addEventListener("click", async () => {
      if (modal.kind !== "none") return;
      const gid = row.dataset.selectGroupId;
      if (!gid) return;
      clearUnreadForTarget(unreadKeyForGroup(gid));
      if (isMobilePlatform(state.platform)) {
        viewMode = "groups";
        mobileQuickMenuOpen = false;
      }
      mobileGroupListOpen = false;
      if (gid === state.activeGroupId) {
        render();
        return;
      }
      forceChatScrollBottomKeys.add(`group:${gid}`);
      await callCommand("select_group_chat", { groupId: gid });
      const openedGroup = state.groupChats.find((g) => g.id === gid);
      await applyPendingQuickTask(gid, openedGroup?.maxRelayHops ?? 2);
      render();
    });
  });

  document.querySelector("#group-knowledge-btn")?.addEventListener("click", async () => {
    const activeGroup = state.activeGroupId
      ? state.groupChats.find((g) => g.id === state.activeGroupId)
      : undefined;
    if (activeGroup) {
      await openGroupKnowledgeModal(activeGroup);
    }
  });

  document.querySelectorAll<HTMLButtonElement>("[data-pin-msg-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "none" || !state.activeGroupId) return;
      const msgId = btn.dataset.pinMsgId;
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      const msg = activeGroup?.messages.find((m) => m.id === msgId);
      if (!msg || !msg.content.trim()) return;
      const prefix =
        msg.role === "user"
          ? t("[用户]")
          : `[${resolveGroupMessageSenderName(state, msg)}]`;
      await callCommand("append_group_shared_context", {
        groupId: state.activeGroupId,
        snippet: `${prefix}: ${msg.content.trim()}`,
      });
    });
  });

  // Stack v0.5.26 (W4/B6): Retry with in-flight state + a notice when it
  // fails again — never silent. callCommand already sets snapshot.notice
  // from the backend error (or the busy notice); the fallback below only
  // covers the case where it came back false with no notice attached.
  // Note: the backend retry spawns a background turn and returns Ok, so
  // a later background failure still surfaces as the message's Error
  // state in the bubble itself.
  document.querySelectorAll<HTMLButtonElement>("[data-retry-msg-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "none" || !state.activeGroupId) return;
      const msgId = btn.dataset.retryMsgId;
      if (!msgId || retryingMsgIds.has(msgId)) return;
      retryingMsgIds.add(msgId);
      rerenderPreservingScroll();
      try {
        const ok = await callCommand("retry_group_message", {
          groupId: state.activeGroupId,
          msgId,
        });
        if (!ok && snapshot && !snapshot.notice) {
          snapshot = { ...snapshot, notice: t("重试失败，请稍后重试") };
          rerenderPreservingScroll();
        }
      } finally {
        retryingMsgIds.delete(msgId);
        rerenderPreservingScroll();
      }
    });
  });

  // Stack v0.5.37 (A20): approve/deny buttons on a group message's
  // WaitingApproval card — resolve via the group command (the
  // direct-chat buttons use resolve_direct_approval instead).
  document.querySelectorAll<HTMLButtonElement>("[data-group-approve-msg-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "none" || !state.activeGroupId) return;
      const msgId = btn.dataset.groupApproveMsgId;
      const decision = btn.dataset.groupApproveDecision;
      if (!msgId || !decision) return;
      await callCommand("resolve_group_approval", {
        groupId: state.activeGroupId,
        msgId,
        decision,
      });
    });
  });

  // Stack v0.5.6: "Lihat" on an error bubble toggles the raw diagnostic
  // (HTTP status + response snippet) stored with the error.
  document.querySelectorAll<HTMLButtonElement>("[data-show-error-detail]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const msgId = btn.dataset.showErrorDetail;
      if (!msgId) return;
      if (expandedErrorDetailMsgIds.has(msgId)) {
        expandedErrorDetailMsgIds.delete(msgId);
      } else {
        expandedErrorDetailMsgIds.add(msgId);
      }
      render();
    });
  });

  // Stack v0.5.6 (item 6): "Balas" button on a member's bubble — arms the
  // composer to reply to that message (only that member answers).
  document.querySelectorAll<HTMLButtonElement>("[data-reply-msg-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "none" || !state.activeGroupId) return;
      const msgId = btn.dataset.replyMsgId;
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      const msg = activeGroup?.messages.find((m) => m.id === msgId);
      if (msg) startGroupReply(state, msg);
    });
  });

  // Stack v0.5.7 (item 10): swipe right on a member's bubble to reply.
  // The bubble follows the finger (translateX with damping, max ~80px)
  // and a reply icon fades in behind it; releasing past the threshold
  // arms the reply, otherwise the bubble springs back smoothly. Only
  // engages once horizontal intent is clear (|dx| > |dy|) so vertical
  // scrolling never fights the swipe. transform only — no layout thrash.
  document.querySelectorAll<HTMLElement>(".group-msg.assistant").forEach((el) => {
    const col = el.querySelector<HTMLElement>(".group-msg-col");
    if (!col) return;
    let startX = 0;
    let startY = 0;
    let startT = 0;
    let swiping = false;
    let lastDx = 0;
    let hintEl: HTMLElement | null = null;
    const ensureHint = (): HTMLElement => {
      if (!hintEl) {
        hintEl = document.createElement("span");
        hintEl.className = "swipe-reply-hint";
        hintEl.setAttribute("aria-hidden", "true");
        hintEl.innerHTML = ICON_REPLY;
        el.appendChild(hintEl);
      }
      return hintEl;
    };
    const setSlide = (px: number) => {
      col.style.transform = px ? `translateX(${px}px)` : "";
      if (hintEl) hintEl.style.opacity = px > 4 ? String(Math.min(1, px / 56)) : "0";
    };
    const resetSlide = (animate: boolean) => {
      col.classList.remove("swiping");
      if (animate) {
        col.style.transition = "transform 0.2s ease-out";
        setSlide(0);
        window.setTimeout(() => {
          col.style.transition = "";
        }, 220);
      } else {
        col.style.transition = "";
        setSlide(0);
      }
      if (hintEl) hintEl.style.opacity = "0";
      swiping = false;
      lastDx = 0;
    };
    el.addEventListener(
      "touchstart",
      (e) => {
        const t0 = e.changedTouches[0];
        startX = t0.clientX;
        startY = t0.clientY;
        startT = Date.now();
        swiping = false;
        lastDx = 0;
        col.style.transition = "";
        ensureHint();
      },
      { passive: true }
    );
    el.addEventListener(
      "touchmove",
      (e) => {
        const t0 = e.changedTouches[0];
        const dx = t0.clientX - startX;
        const dy = t0.clientY - startY;
        if (!swiping) {
          if (dx > 10 && Math.abs(dx) > Math.abs(dy)) {
            swiping = true;
            col.classList.add("swiping");
          } else {
            return;
          }
        }
        if (dx <= 0) {
          setSlide(0);
          lastDx = 0;
          return;
        }
        e.preventDefault();
        lastDx = dx;
        setSlide(Math.min(dx * 0.45, 80));
      },
      { passive: false }
    );
    const finishSwipe = () => {
      if (!swiping) return;
      const fired = lastDx > 60 && Date.now() - startT < 800;
      resetSlide(true);
      if (fired) {
        const msgId = el.dataset.msgId;
        const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
        const msg = activeGroup?.messages.find((m) => m.id === msgId);
        if (msg) startGroupReply(state, msg);
      }
    };
    el.addEventListener("touchend", finishSwipe, { passive: true });
    el.addEventListener("touchcancel", () => resetSlide(false), { passive: true });
  });

  // Stack v0.5.6 (item 6): cancel the pending reply in the composer.
  document.querySelector("#group-reply-cancel-btn")?.addEventListener("click", () => {
    if (state.activeGroupId) delete groupReplyTo[state.activeGroupId];
    render();
    document.querySelector<HTMLTextAreaElement>("#group-chat-input")?.focus();
  });

  // Stack v0.5.6 (item 2): dismiss a verification banner on the Messages
  // list (stops the tap from also opening the account).
  document.querySelectorAll<HTMLButtonElement>("[data-dismiss-verify-uuid]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const uuid = btn.dataset.dismissVerifyUuid;
      if (uuid) dismissedVerifyBannerUuids.add(uuid);
      render();
    });
  });

  // Stack v0.5.26 (W4/B6): manual Sync, shared by the error-box button
  // and the long-press action sheet. The old `|| busy` guard silently
  // swallowed the tap — callCommand now owns the busy case and shows a
  // notice for it (A1), so this handler only guards its own in-flight
  // set. Notices are specific, in the user's language, never the generic
  // "超时": server-busy timeout vs no reply found vs the prompt never
  // reaching the account (token / needs_auth → re-login).
  const syncGroupMessageById = async (msgId: string): Promise<void> => {
    if (modal.kind !== "none" || !state.activeGroupId) return;
    if (syncingMsgIds.has(msgId)) return;
    syncingMsgIds.add(msgId);
    // Stack v0.5.25 (F7): everything from the add onward sits inside
    // the try/finally — previously the add + rerender ran BEFORE the
    // try, so a throw in rerenderPreservingScroll() leaked the id and
    // left the button stuck on "Syncing…" forever. The race below
    // bounds the wait at SYNC_MSG_TIMEOUT_MS: if the invoke never
    // settles, the spinner still clears (the invoke itself keeps
    // running and its late result still lands via callCommand).
    let syncTimer: ReturnType<typeof setTimeout> | null = null;
    try {
      rerenderPreservingScroll();
      let syncTimedOut = false;
      const syncTimeout = new Promise<false>((resolve) => {
        syncTimer = window.setTimeout(() => {
          syncTimedOut = true;
          resolve(false);
        }, SYNC_MSG_TIMEOUT_MS);
      });
      const ok = await Promise.race([
        callCommand("sync_group_message_reply", {
          groupId: state.activeGroupId,
          msgId,
        }),
        syncTimeout,
      ]);
      if (!snapshot) return;
      if (syncTimedOut) {
        snapshot = { ...snapshot, notice: t("同步超时，服务器繁忙，请稍后重试") };
        return;
      }
      if (!ok) {
        // callCommand already attached the backend / busy error as the
        // notice; only fill in a fallback when it came back bare.
        if (!snapshot.notice) {
          snapshot = { ...snapshot, notice: t("未找到可同步的回复，请稍后重试") };
        }
        return;
      }
      // Sync settled: classify what the message looks like now.
      const msg = snapshot.groupChats
        .find((g) => g.id === state.activeGroupId)
        ?.messages.find((m) => m.id === msgId);
      if (!msg) return;
      if (msg.status === "needs_auth" || isTokenLikeGroupError(msg.error ?? "")) {
        snapshot = { ...snapshot, notice: t("该消息的请求从未送达，请重新登录该账号后重试") };
      } else if (msg.status === "error") {
        snapshot = { ...snapshot, notice: t("未找到可同步的回复，请稍后重试") };
      }
    } finally {
      if (syncTimer !== null) window.clearTimeout(syncTimer);
      syncingMsgIds.delete(msgId);
      rerenderPreservingScroll();
    }
  };
  // Stack v0.5.42 (S1): expose the fresh closure to the once-bound
  // delegated sheet-action handler (see sheetActionSyncById).
  sheetActionSyncById = syncGroupMessageById;

  document.querySelectorAll<HTMLButtonElement>("[data-sync-msg-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const msgId = btn.dataset.syncMsgId;
      if (msgId) await syncGroupMessageById(msgId);
    });
  });

  // Stack v0.5.26 (W4/D1): long-press (touch hold ~500 ms, or right-click
  // / contextmenu on desktop) opens the Telegram-style action sheet for
  // that bubble. A long-press that fires suppresses the synthetic click
  // on touchend, so a media link underneath never opens by accident.
  // Never relies on :hover — phones have none.
  document.querySelectorAll<HTMLElement>(".group-msg").forEach((row) => {
    const bubble = row.querySelector<HTMLElement>(".group-bubble");
    if (!bubble) return;
    const msgId = row.dataset.msgId;
    if (!msgId) return;
    let lpTimer: ReturnType<typeof setTimeout> | null = null;
    let lpFired = false;
    const openSheet = () => {
      // Stack v0.5.42 (L1b-clone): re-entry guard — one long-press
      // fires openSheet TWICE on Android (the 500 ms timer AND the
      // contextmenu event), and the second open re-cloned the row
      // after refreshHeldSpotlight had hidden it (0.5.41: invisible
      // clone) and replayed the enter animation. A sheet already open
      // for this msgId returns early: no re-clone, no re-render, no
      // animation replay. This closes every re-entry path, not just
      // contextmenu (the lpFired check there is only a shortcut).
      if (groupActionSheet && groupActionSheet.msgId === msgId) return;
      if (modal.kind !== "none" || !state.activeGroupId) return;
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      const msg = activeGroup?.messages.find((m) => m.id === msgId);
      if (!msg) return;
      const senderKey = msg.sender;
      const meta = senderKey ? resolveMemberMeta(state, senderKey) : null;
      const hasText = msg.content.trim().length > 0;
      // Stack v0.5.27 (V4): first image of the message, if any — the
      // sheet's Unduh/Bagikan gambar actions use it.
      const imgIdx = (msg.media ?? []).findIndex((m) => m.kind === "image");
      const imgMedia = imgIdx >= 0 ? (msg.media ?? [])[imgIdx] : undefined;
      groupActionSheet = {
        msgId,
        senderName:
          msg.role === "user" ? t("我") : resolveGroupMessageSenderName(state, msg),
        hasText,
        // Only a member's message can be replied to (startGroupReply
        // needs a sender); the user's own message gets copy/pin only.
        canReply: msg.role !== "user" && hasText,
        // Stack v0.5.37 (U4d): no Sync on a still-streaming reply.
        canSync: Boolean(
          msg.status !== "streaming" &&
            msg.role !== "user" &&
            senderKey &&
            !meta?.isExternal &&
            (isMobilePlatform(state.platform)
              ? senderKey.providerId === "muse" && activeGroup?.useSideChat !== false
              : true)
        ),
        imageRef: imgMedia
          ? {
              cacheFile: mediaCacheFile(imgMedia),
              mimeType: imgMedia.mimeType ?? null,
              name: imgMedia.name || t("生成图片"),
              groupId: state.activeGroupId,
              msgId,
              mediaIndex: imgIdx,
              url: imgMedia.url,
            }
          : null,
      };
      // Stack v0.5.38: capture the held ROW for the spotlight clone —
      // the whole .group-msg (avatar + name + bubble), not just the
      // bubble. Re-query the LIVE node by msgId first: the closure's
      // `bubble` may already be detached (a wholesale re-render lands
      // ~every 450 ms while streaming, the long-press timer fires at
      // 500 ms), and a detached node's rect is 0 or stale — that is
      // what squeezed the clone into the 41 px-wide full-height strip
      // in screenshot 09:30. The rect is validated before it is
      // trusted; a bad rect renders the sheet WITHOUT the spotlight
      // (blur + menu only, still fully working). The clone is
      // pointer-events:none, so it cannot intercept taps. The rect is
      // re-captured from the freshly rendered node below.
      const liveRow =
        liveHeldRow(msgId) ?? (bubble.closest(".group-msg") as HTMLElement | null);
      if (liveRow && liveRow.isConnected) {
        const heldRect = liveRow.getBoundingClientRect();
        const candidate: HeldSpotlightRect = {
          left: heldRect.left,
          top: heldRect.top,
          width: heldRect.width,
          height: heldRect.height,
        };
        heldSpotlightHtml = spotlightHtmlForRow(liveRow);
        // Stack v0.5.42 (L1b-clone): prove the clone fix in the phone
        // log — the visibility of the live row at clone time (visible
        // on a first open; hidden only if a re-entry slipped past the
        // guard above).
        logDiag(`[muse-longpress] clone row visibility=${liveRow.style.visibility === "hidden" ? "hidden" : "visible"}`);
        // Stack v0.5.39 (B2): clamp instead of dropping — a row
        // clipped by the viewport keeps its visible part as the clone
        // (SS1: the old null here hid the clone AND stranded the menu
        // at the 8,8 fallback). The refresh after the rebuild
        // re-measures from the live row anyway.
        const valid = isValidSpotlightRect(candidate);
        heldSpotlightRect = valid
          ? candidate
          : clampSpotlightRectToViewport(candidate, window.innerWidth, window.innerHeight);
        logDiag(
          `[muse-longpress] open capture rect=${Math.round(candidate.left)},${Math.round(candidate.top)},${Math.round(candidate.width)}x${Math.round(candidate.height)} outcome=${valid ? "valid" : heldSpotlightRect ? "clamped" : "null"}`
        );
        // Stack v0.5.41 (L1b): compute the FINAL layout BEFORE the first
        // render — grow + center + menu placement in one call — so the
        // opening HTML already carries the final inline styles for the
        // clone AND the menu. The 0.5.40 opening painted three
        // intermediate layouts (clone at the raw rect, then grown, then
        // centered; menu at the CSS 8,8 fallback until positionHeldMenu
        // ran) — the double row + misplaced menu + flicker in the
        // video. The live row's full height is its content height (the
        // clone's scrollHeight measures the same value after mount);
        // the menu size is estimated pre-render and corrected
        // post-render by refreshHeldSpotlight / positionHeldMenu when
        // it can be measured.
        if (heldSpotlightRect && groupActionSheet) {
          const openLayout = computeFinalSpotlightLayout(
            heldSpotlightRect,
            candidate.height,
            estimateHeldMenuSize(heldMenuItemCount(groupActionSheet)),
            window.innerWidth,
            window.innerHeight
          );
          if (openLayout) {
            heldSpotlightRect = openLayout.spotRect;
            heldMenuFinalPlacement = { top: openLayout.menuTop, left: openLayout.menuLeft };
          }
        }
      } else {
        heldSpotlightRect = null;
        heldSpotlightHtml = null;
        logDiag("[muse-longpress] open capture: no live row");
        // Stack v0.5.41 (L1b): no row rect — the menu still gets a
        // precomputed placement near the press point (never the 8,8
        // CSS fallback), with the estimated menu size.
        if (groupActionSheet) {
          const estMenu = estimateHeldMenuSize(heldMenuItemCount(groupActionSheet));
          heldMenuFinalPlacement = computeHeldMenuFallbackPlacement(
            estMenu.width,
            estMenu.height,
            window.innerWidth,
            window.innerHeight,
            heldMenuFallbackPoint
          );
        }
      }
      // Stack v0.5.38: this rebuild is the opening render — the menu
      // + spotlight animate in here, and render() clears the flag so
      // later re-renders do not replay the animation.
      heldMenuAnimateIn = true;
      rerenderPreservingScroll();
      // Stack v0.5.37 (U4a): re-capture the rect from the node the
      // rebuild just created — the pre-render rect is only as good as
      // the scroll restore. refreshHeldSpotlight() also runs at the
      // end of render(); this call makes the re-capture explicit here.
      refreshHeldSpotlight();
    };
    bubble.addEventListener(
      "touchstart",
      (e) => {
        // Stack v0.5.39 (B2): remember the press point — if the row
        // rect is gone when the sheet opens, the menu goes here.
        const touch = e.touches[0];
        if (touch) heldMenuFallbackPoint = { x: touch.clientX, y: touch.clientY };
        lpFired = false;
        // Stack v0.5.41 (S1): no long-press sheet on the bubble being
        // text-selected — the user is dragging the native handles.
        if (textSelectMode?.msgId === msgId) return;
        if (lpTimer !== null) window.clearTimeout(lpTimer);
        lpTimer = window.setTimeout(() => {
          lpFired = true;
          openSheet();
        }, 500);
      },
      { passive: true }
    );
    const cancelLp = () => {
      if (lpTimer !== null) {
        window.clearTimeout(lpTimer);
        lpTimer = null;
      }
    };
    bubble.addEventListener("touchmove", cancelLp, { passive: true });
    bubble.addEventListener("touchcancel", cancelLp);
    bubble.addEventListener("touchend", (e) => {
      cancelLp();
      if (lpFired) {
        lpFired = false;
        e.preventDefault();
      }
    });
    bubble.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      // Stack v0.5.42 (L1b-clone): skip when the long-press timer
      // already fired for this press — the openSheet re-entry guard
      // is the real protection; this just avoids the duplicate call.
      if (lpFired) return;
      // Stack v0.5.41 (S1): no sheet on the bubble being text-selected.
      if (textSelectMode?.msgId === msgId) return;
      // Stack v0.5.39 (B2): press point for the menu fallback (desktop).
      heldMenuFallbackPoint = { x: e.clientX, y: e.clientY };
      openSheet();
    });
  });

  // Stack v0.5.26 (W4/D1): action-sheet actions. The sheet is closed
  // first; each action then runs the same path as the old toolbar button
  // (reply arms the composer, copy copies, sync reuses
  // syncGroupMessageById above, pin appends to shared context).
  document.querySelector("#group-action-sheet-overlay")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "group-action-sheet-overlay") {
      // Stack v0.5.38: tap-outside dismisses with the exit animation.
      dismissGroupActionSheetAnimated();
    }
  });
  document.querySelector("#group-action-sheet-cancel-btn")?.addEventListener("click", () => {
    // Stack v0.5.38: Cancel dismisses with the exit animation.
    dismissGroupActionSheetAnimated();
  });
  // Stack v0.5.42 (S1): the per-button [data-sheet-action] binding
  // used to live here — replaced by the single document-level
  // listener in bindSheetActionClickOnce (bound at the top of
  // bindEvents), so buttons created by a later re-render stay
  // clickable. The tap-outside overlay listener and the Cancel
  // button below are unchanged.

  // Stack v0.5.41 (S1): floating bar actions. Copy copies the current
  // selection (or the whole bubble when the user did not narrow it),
  // then exits; Done just exits. Both clear the native selection.
  document.querySelector("#text-select-copy-btn")?.addEventListener("click", async () => {
    const mode = textSelectMode;
    if (!mode) return;
    const selected = window.getSelection()?.toString() ?? "";
    let text = selected;
    if (!text.trim()) {
      const g = state.groupChats.find((gg) => gg.id === mode.groupId);
      text = g?.messages.find((m) => m.id === mode.msgId)?.content ?? "";
    }
    exitTextSelectMode();
    if (text) await copyTextWithFlash(text, null);
    render();
  });
  document.querySelector("#text-select-done-btn")?.addEventListener("click", () => {
    exitTextSelectMode();
    render();
  });

  // Stack v0.5.30 (D4): video fullscreen is a frontend overlay (same
  // pattern as the image lightbox) — the native requestFullscreen path
  // is dead in this WebView (generated RustWebChromeClient.onShowCustomView
  // immediately calls onCustomViewHidden), so the old requestVideoFullscreen
  // silently fell back to play(). Close via × / overlay tap / back button.
  const closeVideoFullscreen = (): void => {
    if (!videoFullscreen) return;
    videoFullscreen = null;
    render();
  };
  document.querySelector("#media-video-fullscreen-close-btn")?.addEventListener("click", closeVideoFullscreen);
  document.querySelector("#media-video-fullscreen-overlay")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "media-video-fullscreen-overlay") {
      closeVideoFullscreen();
    }
  });
  // Stack v0.5.30 (D4): keep the overlay's position across re-renders —
  // render() rebuilds #app, so a fresh <video> resumes where the old one
  // was instead of restarting from 0.
  const overlayVideo = document.querySelector<HTMLVideoElement>(".media-video-fullscreen-video");
  if (overlayVideo && videoFullscreen) {
    const vf = videoFullscreen;
    overlayVideo.addEventListener("loadedmetadata", () => {
      if (vf.startAt > 0 && overlayVideo.currentTime < vf.startAt - 0.5) {
        overlayVideo.currentTime = vf.startAt;
      }
    });
    overlayVideo.addEventListener("timeupdate", () => {
      vf.startAt = overlayVideo.currentTime;
    });
    overlayVideo.addEventListener("pause", () => {
      vf.paused = true;
    });
    overlayVideo.addEventListener("play", () => {
      vf.paused = false;
    });
  }
  document.querySelectorAll<HTMLButtonElement>("[data-media-lightbox-url]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      // Stack v0.5.31 (D5b): a CACHED image's button has
      // data-media-lightbox-url="" — Rust clears att.url once the bytes
      // are cached (migrate_attachment_to_cache) — so the old
      // `if (!rawUrl) return;` made every tap on a downloaded image a
      // silent no-op. A button's identity is its cache file (or
      // msg id + index), never its URL; the URL is only a fallback.
      const rawUrl = btn.dataset.mediaLightboxUrl ?? "";
      const clickedCache = btn.dataset.mediaCacheFile ?? null;
      if (!rawUrl && !clickedCache) {
        logFeatureFailure("lightbox", "tap ignored: button has neither url nor cache file");
        return;
      }
      try {
        // Stack v0.5.30 (D5): build the items synchronously from the
        // buttons' datasets (never from img.currentSrc — a cached image
        // may still sit on the 1px placeholder) and open on the CLICKED
        // image first. Only the tapped image is awaited before opening;
        // the others resolve in the background afterwards.
        const buttons = [
          ...document.querySelectorAll<HTMLButtonElement>("[data-media-lightbox-url]"),
        ];
        const probeFor = (b: HTMLButtonElement): GroupMediaAttachment => {
          const probe: GroupMediaAttachment = {
            kind: "image",
            url: b.dataset.mediaLightboxUrl ?? "",
            mimeType: b.dataset.mediaMime ?? null,
            name: b.dataset.mediaLightboxName ?? undefined,
          };
          (probe as MediaWithCache).cache_file = b.dataset.mediaCacheFile ?? null;
          return probe;
        };
        const items: NonNullable<typeof mediaLightbox>["items"] = [];
        // itemButtons[i] is the button that produced items[i] — no
        // URL-based lookups later (URLs are empty for cached media).
        const itemButtons: HTMLButtonElement[] = [];
        for (const b of buttons) {
          const bUrl = b.dataset.mediaLightboxUrl ?? "";
          const cacheFile = b.dataset.mediaCacheFile ?? null;
          if (!bUrl && !cacheFile) continue;
          const mimeType = b.dataset.mediaMime ?? null;
          const msgId = b.dataset.mediaMsgId ?? null;
          const mediaIndex =
            b.dataset.mediaIndex !== undefined && b.dataset.mediaIndex !== ""
              ? Number(b.dataset.mediaIndex)
              : null;
          // Dedup by raw URL / cache identity, DOM order. An empty URL
          // never counts as a match.
          if (
            items.some(
              (it) =>
                (bUrl !== "" && it.url === bUrl) ||
                (cacheFile !== null && it.cacheFile === cacheFile)
            )
          )
            continue;
          items.push({
            url: bUrl,
            name: b.dataset.mediaLightboxName || t("生成图片"),
            cacheFile,
            mimeType,
            msgId,
            mediaIndex: Number.isFinite(mediaIndex) ? mediaIndex : null,
            groupId: state.activeGroupId,
          });
          itemButtons.push(b);
        }
        if (items.length === 0) {
          logFeatureFailure("lightbox", "tap ignored: no usable items");
          return;
        }
        let index = itemButtons.indexOf(btn);
        if (index < 0) {
          index = items.findIndex(
            (it) =>
              (rawUrl !== "" && it.url === rawUrl) ||
              (clickedCache !== null && it.cacheFile === clickedCache)
          );
        }
        index = Math.max(0, index);
        // Resolve ONLY the tapped image, then open immediately.
        const clicked = items[index];
        const resolvedClicked = await resolveMediaAssetUrl(probeFor(itemButtons[index]));
        if (!resolvedClicked && !clicked.url) {
          // Never a silent no-op: say why nothing opened.
          logFeatureFailure(
            "lightbox",
            `tap: no asset url (cache=${clicked.cacheFile ?? "-"} msg=${clicked.msgId ?? "-"} index=${clicked.mediaIndex ?? "-"})`
          );
          setSnapshotNotice(t("图片尚未就绪"));
          return;
        }
        clicked.url = resolvedClicked ?? clicked.url;
        mediaLightbox = { items, index, zoomed: false };
        render();
        // Resolve the rest in the background so ‹ › / swipe show the
        // real asset URL (not a daemon/sandbox URL the webview cannot
        // load). Skipped when the lightbox was already closed.
        void (async () => {
          try {
            let changed = false;
            for (let i = 0; i < items.length; i++) {
              if (i === index) continue;
              const resolved =
                (await resolveMediaAssetUrl(probeFor(itemButtons[i]))) ?? items[i].url;
              if (resolved !== items[i].url) {
                items[i].url = resolved;
                changed = true;
              }
            }
            if (changed && mediaLightbox) {
              mediaLightbox = { ...mediaLightbox, items };
              render();
            }
          } catch (err) {
            logFeatureFailure("lightbox", `background resolve threw: ${String(err)}`);
          }
        })();
      } catch (err) {
        logFeatureFailure("lightbox", `open threw: ${String(err)}`);
      }
    });
  });
  document.querySelector("#media-lightbox-close-btn")?.addEventListener("click", () => {
    mediaLightbox = null;
    render();
  });
  document.querySelector("#media-lightbox-overlay")?.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).id === "media-lightbox-overlay") {
      mediaLightbox = null;
      render();
    }
  });
  const stepLightbox = (d: number): void => {
    if (!mediaLightbox || mediaLightbox.items.length <= 1) return;
    const n = mediaLightbox.items.length;
    mediaLightbox = {
      ...mediaLightbox,
      index: (mediaLightbox.index + d + n) % n,
      zoomed: false,
    };
    render();
  };
  document.querySelector("#media-lightbox-prev-btn")?.addEventListener("click", (e) => {
    e.stopPropagation();
    stepLightbox(-1);
  });
  document.querySelector("#media-lightbox-next-btn")?.addEventListener("click", (e) => {
    e.stopPropagation();
    stepLightbox(1);
  });
  // Stack v0.5.27 (V4): lightbox Unduh/Bagikan — native save/share;
  // an unusable image (no cache file, nothing materializable) gets a
  // notice from saveOrShareImage instead of failing silently.
  const lightboxImageRef = (): MediaRef | null => {
    if (!mediaLightbox) return null;
    const cur = mediaLightbox.items[mediaLightbox.index];
    if (!cur) return null;
    return {
      cacheFile: cur.cacheFile,
      mimeType: cur.mimeType,
      name: cur.name,
      groupId: cur.groupId,
      msgId: cur.msgId,
      mediaIndex: cur.mediaIndex,
      url: cur.url,
    };
  };
  document.querySelector("#media-lightbox-download-btn")?.addEventListener("click", async () => {
    const ref = lightboxImageRef();
    if (ref) await saveOrShareImage(ref, "save");
  });
  document.querySelector("#media-lightbox-share-btn")?.addEventListener("click", async () => {
    const ref = lightboxImageRef();
    if (ref) await saveOrShareImage(ref, "share");
  });
  const lbStage = document.querySelector<HTMLElement>("#media-lightbox-stage");
  if (lbStage) {
    let lbStartX = 0;
    let lbStartY = 0;
    let lbSwiped = false;
    lbStage.addEventListener(
      "touchstart",
      (e) => {
        const t0 = e.changedTouches[0];
        lbStartX = t0.clientX;
        lbStartY = t0.clientY;
        lbSwiped = false;
      },
      { passive: true }
    );
    lbStage.addEventListener(
      "touchmove",
      (e) => {
        const t0 = e.changedTouches[0];
        if (Math.abs(t0.clientX - lbStartX) > 10 || Math.abs(t0.clientY - lbStartY) > 10) {
          lbSwiped = true;
        }
      },
      { passive: true }
    );
    lbStage.addEventListener(
      "touchend",
      (e) => {
        const t0 = e.changedTouches[0];
        const dx = t0.clientX - lbStartX;
        const dy = t0.clientY - lbStartY;
        if (Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy)) {
          stepLightbox(dx < 0 ? 1 : -1);
        }
      },
      { passive: true }
    );
    // Tap toggles zoom; a swipe never toggles it (see lbSwiped above).
    lbStage.addEventListener("click", () => {
      if (!mediaLightbox || lbSwiped) return;
      mediaLightbox = { ...mediaLightbox, zoomed: !mediaLightbox.zoomed };
      render();
    });
  }
  const armMediaImg = (img: HTMLImageElement): void => {
    if (img.dataset.mediaArmed) return;
    img.dataset.mediaArmed = "1";
    const showFailed = () => {
      if (img.dataset.mediaFailed) return;
      img.dataset.mediaFailed = "1";
      // Stack v0.5.28 (S6): a failed image render is a feature failure —
      // log it once per src (re-renders rebuild the DOM, so the per-element
      // guard alone would log the same broken image on every render).
      const failKey = `img:${img.currentSrc || img.src}`;
      if (!loggedRenderFailures.has(failKey)) {
        loggedRenderFailures.add(failKey);
        logFeatureFailure("render-media", `image failed to load: ${img.currentSrc || img.src}`);
        // Stack v0.5.29 (D1): probe the same URL — 404 vs 403 vs 200.
        void probeRenderFailureUrl(img.currentSrc || img.src, "image");
      }
      const failed = document.createElement("button");
      failed.type = "button";
      failed.className = "group-media-failed";
      failed.textContent = t("图片加载失败，点击重试");
      const holder = img.closest<HTMLButtonElement>(".group-media-img-btn");
      const failedSrc = img.currentSrc || img.src;
      failed.addEventListener("click", async () => {
        // Stack v0.5.31: the old retry only reloaded the same dead
        // asset URL. Ask Rust to rebuild the cache file first; when it
        // cannot, say so honestly instead of failing again.
        const msgId = holder?.dataset.mediaMsgId;
        const mediaIndex = Number(holder?.dataset.mediaIndex ?? "");
        let src = failedSrc;
        if (msgId && Number.isFinite(mediaIndex)) {
          failed.disabled = true;
          const rep = await repairCachedMedia(state.activeGroupId, msgId, mediaIndex);
          failed.disabled = false;
          if (rep.status === "gone") {
            const key = videoKey(msgId, mediaIndex);
            lostMediaKeys.add(key);
            logFeatureFailure("render-media", `image ${key}: cache file gone, cannot be rebuilt`);
            const tpl = document.createElement("template");
            tpl.innerHTML = renderLostMediaPlaceholder(key);
            const lost = tpl.content.firstElementChild;
            if (lost) failed.replaceWith(lost);
            return;
          }
          if (rep.status === "failed") {
            logFeatureFailure("render-media", `image ${videoKey(msgId, mediaIndex)}: rebuild failed, retry later`);
            return;
          }
          if (rep.cacheFile) {
            const dir = await getMediaCacheDir();
            if (dir) src = convertFileSrc(`${dir}/${rep.cacheFile}`);
          }
          // New URL query so the webview does not reuse the failed load.
          src = `${src}${src.includes("?") ? "&" : "?"}r=${Date.now()}`;
        }
        const fresh = document.createElement("img");
        fresh.className = "group-media-img";
        fresh.alt = img.alt;
        fresh.loading = "lazy";
        fresh.src = src;
        armMediaImg(fresh);
        if (holder) {
          // Put the original lightbox button back (its click handler
          // is still bound) around the fresh <img>.
          holder.querySelector("img")?.replaceWith(fresh);
          failed.replaceWith(holder);
        } else {
          failed.replaceWith(fresh);
        }
      });
      if (holder) holder.replaceWith(failed);
      else img.replaceWith(failed);
    };
    img.addEventListener("error", showFailed);
    if (img.complete && img.naturalWidth === 0 && img.src) showFailed();
  };
  document.querySelectorAll<HTMLImageElement>(".group-media-img").forEach(armMediaImg);
  // Stack v0.5.27 (V1): hydrate cached images still on the 1px
  // placeholder — swap in the asset URL once the cache dir is known.
  // If the cache-dir command is unavailable, fall back to the button's
  // raw URL so the image still has a chance to show.
  void getMediaCacheDir().then((dir) => {
    document
      .querySelectorAll<HTMLImageElement>(".group-media-img[data-media-cache-file]")
      .forEach((img) => {
        const file = img.dataset.mediaCacheFile;
        if (!file) return;
        if (dir) {
          img.src = convertFileSrc(`${dir}/${file}`);
        } else {
          const raw = img
            .closest<HTMLButtonElement>("[data-media-lightbox-url]")
            ?.dataset.mediaLightboxUrl;
          if (raw) img.src = raw;
        }
      });
  });
  // Stack v0.5.27 (V1): lazy video. No <video> is rendered on open;
  // the poster creates exactly one <video> from the cached asset URL,
  // and a failed video is remembered (failedVideoKeys) so a re-render
  // never decodes it again. Retries are capped at MAX_VIDEO_RETRIES
  // per group view; with no cache file there is no decode attempt at
  // all — just a notice.
  const showVideoFailedInWrap = (
    wrap: HTMLElement,
    key: string,
    msgId: string,
    mediaIndex: number
  ): void => {
    const failed = document.createElement("button");
    failed.type = "button";
    failed.className = "group-media-failed";
    failed.textContent = t("视频加载失败，点击重试");
    failed.dataset.mediaVideoFailed = key;
    failed.dataset.mediaVideoMsgId = msgId;
    failed.dataset.mediaVideoIndex = String(mediaIndex);
    failed.addEventListener("click", () => void retryFailedVideo(failed));
    wrap.replaceChildren(failed);
  };
  const createVideoInWrap = (
    wrap: HTMLElement,
    assetUrl: string,
    key: string,
    msgId: string,
    mediaIndex: number,
    name: string
  ): void => {
    const video = document.createElement("video");
    video.className = "group-media-video";
    video.src = assetUrl;
    video.controls = true;
    video.preload = "metadata";
    video.autoplay = true;
    const fsBtn = document.createElement("button");
    fsBtn.type = "button";
    fsBtn.className = "mini-btn group-media-fullscreen-btn";
    fsBtn.dataset.mediaFullscreen = "1";
    fsBtn.textContent = t("全屏");
    // Stack v0.5.30 (D4): opens the frontend fullscreen overlay (see
    // bindEvents above) — the native requestFullscreen path is dead.
    fsBtn.addEventListener("click", () => {
      videoFullscreen = {
        url: video.currentSrc || video.src,
        name,
        startAt: video.currentTime || 0,
        paused: video.paused,
      };
      render();
    });
    video.addEventListener("error", () => {
      failedVideoKeys.add(key);
      // Stack v0.5.28 (S6): log once per key + retry attempt.
      const failKey = `video:${key}:${videoRetryCounts.get(key) ?? 0}`;
      if (!loggedRenderFailures.has(failKey)) {
        loggedRenderFailures.add(failKey);
        logFeatureFailure("render-media", `video failed to play: ${key} src=${assetUrl}`);
        // Stack v0.5.29 (D1): probe the same URL — 404 vs 403 vs 200.
        void probeRenderFailureUrl(assetUrl, "video");
      }
      showVideoFailedInWrap(wrap, key, msgId, mediaIndex);
    });
    wrap.replaceChildren(video, fsBtn);
  };
  const playVideoPoster = async (btn: HTMLButtonElement): Promise<void> => {
    const msgId = btn.dataset.mediaVideoMsgId;
    const mediaIndex = Number(btn.dataset.mediaVideoIndex ?? "");
    if (!msgId || !Number.isFinite(mediaIndex)) return;
    const key = videoKey(msgId, mediaIndex);
    const found = findMediaAttachment(state, msgId, mediaIndex);
    if (!found) {
      // Stack v0.5.28 (S6): the video's message is gone — a render failure.
      logFeatureFailure("render-media", `video ${key}: message not found`);
      setSnapshotNotice(t("视频无法在此设备上播放"));
      return;
    }
    const assetUrl = await resolveMediaAssetUrl(found.m);
    const wrap = btn.closest(".group-media-video-wrap") as HTMLElement | null;
    if (!assetUrl) {
      failedVideoKeys.add(key);
      logFeatureFailure("render-media", `video ${key}: no asset url (not cached, no remote url)`);
      setSnapshotNotice(t("视频文件尚未就绪"));
      if (wrap) showVideoFailedInWrap(wrap, key, msgId, mediaIndex);
      return;
    }
    if (!wrap) return;
    createVideoInWrap(wrap, assetUrl, key, msgId, mediaIndex, found.m.name || t("视频"));
  };
  const retryFailedVideo = async (btn: HTMLButtonElement): Promise<void> => {
    const msgId = btn.dataset.mediaVideoMsgId;
    const mediaIndex = Number(btn.dataset.mediaVideoIndex ?? "");
    if (!msgId || !Number.isFinite(mediaIndex)) return;
    const key = videoKey(msgId, mediaIndex);
    const found = findMediaAttachment(state, msgId, mediaIndex);
    if (!found) {
      logFeatureFailure("render-media", `video retry ${key}: message not found`);
      setSnapshotNotice(t("视频无法在此设备上播放"));
      return;
    }
    if (!mediaCacheFile(found.m)) {
      // The download itself failed — never attempt a decode.
      logFeatureFailure("render-media", `video retry ${key}: no cache file, download failed`);
      setSnapshotNotice(t("视频文件尚未就绪"));
      return;
    }
    // Stack v0.5.31: the cache file may have been wiped (system Clear
    // cache) — ask Rust to rebuild it before playing; "gone" gets the
    // honest placeholder instead of a retry that can only fail again.
    {
      const rep = await repairCachedMedia(
        found.groupId ?? state.activeGroupId,
        msgId,
        mediaIndex
      );
      if (rep.status === "gone") {
        lostMediaKeys.add(key);
        failedVideoKeys.delete(key);
        logFeatureFailure("render-media", `video ${key}: cache file gone, cannot be rebuilt`);
        rerenderPreservingScroll();
        return;
      }
      if (rep.status === "failed") {
        setSnapshotNotice(t("视频文件尚未就绪"));
        return;
      }
    }
    const attempts = videoRetryCounts.get(key) ?? 0;
    if (attempts >= MAX_VIDEO_RETRIES) {
      logFeatureFailure("render-media", `video ${key}: retry cap reached (${MAX_VIDEO_RETRIES})`);
      setSnapshotNotice(t("视频无法在此设备上播放"));
      return;
    }
    videoRetryCounts.set(key, attempts + 1);
    const assetUrl = await resolveMediaAssetUrl(found.m);
    const wrap = btn.closest(".group-media-video-wrap") as HTMLElement | null;
    if (!assetUrl || !wrap) {
      logFeatureFailure("render-media", `video retry ${key}: no asset url on attempt ${attempts + 1}`);
      setSnapshotNotice(t("视频文件尚未就绪"));
      return;
    }
    failedVideoKeys.delete(key);
    createVideoInWrap(wrap, assetUrl, key, msgId, mediaIndex, found.m.name || t("视频"));
  };
  document.querySelectorAll<HTMLButtonElement>("[data-media-video-poster]").forEach((btn) => {
    btn.addEventListener("click", () => void playVideoPoster(btn));
  });
  document.querySelectorAll<HTMLButtonElement>("[data-media-video-failed]").forEach((btn) => {
    btn.addEventListener("click", () => void retryFailedVideo(btn));
  });

  document.querySelector("#group-edit-members-btn")?.addEventListener("click", async () => {
    const activeGroup = state.activeGroupId
      ? state.groupChats.find((g) => g.id === state.activeGroupId)
      : undefined;
    if (activeGroup) {
      await openEditGroupModal(activeGroup);
    }
  });

  document.querySelector("#group-clear-msgs-btn")?.addEventListener("click", async () => {
    if (!state.activeGroupId) return;
    await callCommand("clear_group_messages", { groupId: state.activeGroupId });
  });

  document.querySelector("#group-mute-btn")?.addEventListener("click", async () => {
    if (!state.activeGroupId) return;
    const g = state.groupChats.find((x) => x.id === state.activeGroupId);
    if (g) await callCommand("set_group_muted", { groupId: g.id, muted: !g.muted });
  });

  // Stack v0.5.9 (F-3): expand/collapse one Review stage message, and
  // the global show/hide-stages switch (persisted in localStorage).
  document.querySelectorAll("[data-expand-review-msg]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = (btn as HTMLElement).dataset.expandReviewMsg;
      if (id) {
        expandedReviewMsgIds.add(id);
        rerenderPreservingScroll();
      }
    });
  });
  document.querySelectorAll("[data-collapse-review-msg]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = (btn as HTMLElement).dataset.collapseReviewMsg;
      if (id) {
        expandedReviewMsgIds.delete(id);
        rerenderPreservingScroll();
      }
    });
  });
  // Stack v0.5.30 (D3/D6): expand/collapse a folded media group
  // ("N referensi web" / "N file" row) — same pattern as the review
  // expand/collapse above.
  document.querySelectorAll<HTMLElement>("[data-media-collapse]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.dataset.mediaCollapse;
      if (!key) return;
      if (expandedMediaGroups.has(key)) expandedMediaGroups.delete(key);
      else expandedMediaGroups.add(key);
      rerenderPreservingScroll();
    });
  });
  // Stack v0.5.31 (E4): expand/collapse an image grid with 5+ images
  // ("+N" tile) — same pattern as the media-collapse toggle above.
  document.querySelectorAll<HTMLElement>("[data-media-grid-expand]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.dataset.mediaGridExpand;
      if (!key) return;
      if (expandedImageGrids.has(key)) expandedImageGrids.delete(key);
      else expandedImageGrids.add(key);
      rerenderPreservingScroll();
    });
  });
  const toggleReviewStages = () => {
    showReviewStages = !showReviewStages;
    try {
      localStorage.setItem(REVIEW_STAGES_KEY, showReviewStages ? "1" : "0");
    } catch {
      // ignore storage errors
    }
    rerenderPreservingScroll();
  };
  document.querySelector("#group-toggle-stages-btn")?.addEventListener("click", toggleReviewStages);
  document.querySelector("#group-toggle-stages-btn-mob")?.addEventListener("click", toggleReviewStages);

  // Stack v0.5.9 (C-5/P1-1): the toolbar mute button sits off-screen at the end
  // of a scroll strip — the same toggle as a row at the top of the tools drawer.
  document.querySelector("#mobile-group-mute-row-btn")?.addEventListener("click", async () => {
    if (!state.activeGroupId) return;
    const g = state.groupChats.find((x) => x.id === state.activeGroupId);
    if (g) await callCommand("set_group_muted", { groupId: g.id, muted: !g.muted });
  });

  document.querySelector("#group-search-toggle-btn")?.addEventListener("click", () => {
    groupSearchOpen = !groupSearchOpen;
    if (!groupSearchOpen) {
      groupSearchQuery = "";
    }
    rerenderPreservingScroll();
    if (groupSearchOpen) {
      document.querySelector<HTMLInputElement>("#group-search-input")?.focus();
    }
  });

  document.querySelector<HTMLInputElement>("#group-search-input")?.addEventListener("input", (ev) => {
    // Stack v0.5.9 (C-1): debounce the full re-render and restore focus +
    // caret afterwards — the render recreates the <input>, so without this
    // fast typing loses focus on every keystroke.
    const input = ev.currentTarget as HTMLInputElement;
    groupSearchQuery = input.value;
    const caret = input.selectionStart ?? input.value.length;
    if (groupSearchDebounce) clearTimeout(groupSearchDebounce);
    groupSearchDebounce = setTimeout(() => {
      rerenderPreservingScroll();
      const next = document.querySelector<HTMLInputElement>("#group-search-input");
      if (next) {
        next.focus();
        const pos = Math.min(caret, next.value.length);
        try {
          next.setSelectionRange(pos, pos);
        } catch {
          /* input type does not support selection */
        }
      }
    }, 180);
  });

  document.querySelector("#group-search-clear-btn")?.addEventListener("click", () => {
    groupSearchOpen = false;
    groupSearchQuery = "";
    rerenderPreservingScroll();
  });

  document.querySelector("#group-export-md-btn")?.addEventListener("click", () => {
    const activeGroup = state.activeGroupId
      ? state.groupChats.find((g) => g.id === state.activeGroupId)
      : undefined;
    if (!activeGroup) return;
    void exportConversationMarkdown(
      `${activeGroup.name}.md`,
      t("群聊：{0}", activeGroup.name),
      activeGroup.messages
    );
  });

  document.querySelectorAll<HTMLButtonElement>("[data-copy-group-msg-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mid = btn.dataset.copyGroupMsgId;
      const activeGroup = state.activeGroupId
        ? state.groupChats.find((g) => g.id === state.activeGroupId)
        : undefined;
      const msg = activeGroup?.messages.find((m) => m.id === mid);
      if (msg?.content) {
        void copyTextWithFlash(msg.content, null);
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>(".md-copy-code-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const codeEl = btn.closest(".md-code-block")?.querySelector("code");
      if (codeEl?.textContent) {
        void copyTextWithFlash(codeEl.textContent, btn);
      }
    });
  });

  document.querySelector("#group-new-topic-btn")?.addEventListener("click", () => {
    if (modal.kind !== "none" || !state.activeGroupId) return;
    newTopicConfirmGroupId = state.activeGroupId;
    rerenderPreservingScroll();
  });

  document.querySelector("#group-new-topic-cancel-btn")?.addEventListener("click", () => {
    newTopicConfirmGroupId = null;
    rerenderPreservingScroll();
  });

  const startNewTopic = async (keepSharedContext: boolean) => {
    const gid = state.activeGroupId;
    newTopicConfirmGroupId = null;
    if (!gid) return;
    groupDrafts[gid] = "";
    groupTargets[gid] = [];
    groupAutoChannels[gid] = [];
    await callCommand("start_group_new_topic", { groupId: gid, keepSharedContext });
  };

  document.querySelector("#group-new-topic-keep-btn")?.addEventListener("click", () => {
    void startNewTopic(true);
  });

  document.querySelector("#group-new-topic-clean-btn")?.addEventListener("click", () => {
    void startNewTopic(false);
  });

  document.querySelector("#group-pin-round-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "none" || !state.activeGroupId) return;
    const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
    if (!activeGroup) return;
    const round = getLatestRoundCompletedReplies(state, activeGroup);
    if (!round) return;
    const head = round.userText
      ? t("已有结论（议题：{0}）", round.userText.replace(/\s+/g, " ").slice(0, 80))
      : t("已有结论");
    const lines = round.replies.map(
      (r, i) => `- ${t("观点{0}", i + 1)}: ${r.text.replace(/\s+/g, " ").slice(0, 280)}`
    );
    const snippet = `${head}\n${lines.join("\n")}`.slice(0, 1800);
    await callCommand("append_group_shared_context", {
      groupId: state.activeGroupId,
      snippet,
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-workflow-mode]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      // Stack v0.5.7: mode buttons also live in the "group-mode" sheet.
      if ((modal.kind !== "none" && modal.kind !== "group-mode") || !state.activeGroupId) return;
      const mode = btn.dataset.workflowMode as GroupWorkflowMode | undefined;
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      if (!mode || !activeGroup || (activeGroup.workflowMode ?? "parallel") === mode) return;
      // Stack v0.5.37 (U2): instant local feedback — mark the tapped
      // mode active in the DOM only. No state change, no optimistic
      // update; the snapshot re-render remains authoritative.
      document
        .querySelectorAll<HTMLButtonElement>("[data-workflow-mode]")
        .forEach((b) => b.classList.toggle("active", b === btn));
      // Stack v0.5.36 (R19): tapping a mode selects it but does NOT close
      // the sheet — the user must still be able to pick Relay hops in the
      // same open popup (especially when switching to A2A Relay). The
      // sheet re-renders from the refreshed snapshot (new mode active,
      // hops row shown for A2A Relay) and closes only manually (Cancel /
      // tap outside / swipe-down). Same as the hops buttons, which never
      // closed the sheet.
      await callCommand("update_group_workflow", {
        groupId: activeGroup.id,
        workflowMode: mode,
        maxRelayHops: activeGroup.maxRelayHops ?? 2,
      });
    });
  });

  // Stack v0.5.26 (W4/D6): swipe the mode sheet down to dismiss — drag
  // from the grabber only, so scrolling the sheet content still works;
  // past 80 px down it closes, otherwise it springs back. Transform
  // only, no layout.
  const modeSheet = document.querySelector<HTMLElement>(".group-mode-sheet");
  if (modeSheet) {
    let msStartY = 0;
    let msDy = 0;
    let msDragging = false;
    modeSheet.addEventListener(
      "touchstart",
      (e) => {
        // Only a drag that starts on the grabber dismisses the sheet —
        // a drag starting on an option / the hops row is a scroll.
        if (!(e.target as HTMLElement).closest(".group-mode-sheet-grabber")) {
          msDragging = false;
          return;
        }
        const t0 = e.changedTouches[0];
        msStartY = t0.clientY;
        msDy = 0;
        msDragging = true;
        modeSheet.style.transition = "";
      },
      { passive: true }
    );
    modeSheet.addEventListener(
      "touchmove",
      (e) => {
        if (!msDragging) return;
        const t0 = e.changedTouches[0];
        msDy = Math.max(0, t0.clientY - msStartY);
        if (msDy > 0) modeSheet.style.transform = `translateY(${msDy}px)`;
      },
      { passive: true }
    );
    const msEnd = async () => {
      if (!msDragging) return;
      msDragging = false;
      modeSheet.style.transition = "transform 0.18s ease-out";
      modeSheet.style.transform = "";
      if (msDy > 80 && modal.kind === "group-mode") {
        await setModal({ kind: "none" });
      }
      window.setTimeout(() => {
        modeSheet.style.transition = "";
      }, 200);
    };
    modeSheet.addEventListener("touchend", () => void msEnd());
    modeSheet.addEventListener("touchcancel", () => void msEnd());
  }

  document.querySelectorAll<HTMLButtonElement>("[data-relay-hops]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      // Stack v0.5.7: hop buttons also live in the "group-mode" sheet.
      if ((modal.kind !== "none" && modal.kind !== "group-mode") || !state.activeGroupId) return;
      const hops = Number(btn.dataset.relayHops ?? "2");
      const activeGroup = state.groupChats.find((g) => g.id === state.activeGroupId);
      if (!activeGroup || !Number.isFinite(hops) || (activeGroup.maxRelayHops ?? 2) === hops) {
        return;
      }
      await callCommand("update_group_workflow", {
        groupId: activeGroup.id,
        workflowMode: activeGroup.workflowMode ?? "a2a_relay",
        maxRelayHops: hops,
      });
    });
  });

  // Stack v0.5.10 (R-1): Review short-circuit toggle — one command, three
  // homes: the mode sheet (data-review-short-all), the mobile tools drawer
  // and the desktop group drawer (both toggle the active group). The live
  // composer hint only ever turns the feature ON.
  document.querySelectorAll<HTMLButtonElement>("[data-review-short-all]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if ((modal.kind !== "none" && modal.kind !== "group-mode") || !state.activeGroupId) return;
      const gid = btn.dataset.groupId || state.activeGroupId;
      const g = state.groupChats.find((x) => x.id === gid);
      if (!g) return;
      await callCommand("set_group_review_short_all", { groupId: g.id, enabled: !g.reviewShortAll });
    });
  });
  document.querySelector("#group-review-short-hint")?.addEventListener("click", async () => {
    const g = state.groupChats.find((x) => x.id === state.activeGroupId);
    if (!g) return;
    await callCommand("set_group_review_short_all", { groupId: g.id, enabled: true });
  });
  const bindReviewShortAllToggle = (selector: string) => {
    document.querySelector(selector)?.addEventListener("click", async () => {
      const g = state.groupChats.find((x) => x.id === state.activeGroupId);
      if (!g) return;
      await callCommand("set_group_review_short_all", { groupId: g.id, enabled: !g.reviewShortAll });
    });
  };
  bindReviewShortAllToggle("#group-review-short-all-btn-mob");
  bindReviewShortAllToggle("#drawer-group-review-short-all-btn");
  // Stack v0.5.12 (P1-6): per-group main/side chat toggle — the mobile
  // tools drawer button and the desktop group drawer button both flip
  // the active group's use_side_chat. Stack v0.5.18 (c): the header
  // "..." menu item reuses the same toggle.
  const toggleGroupSideChat = async (gid?: string | null) => {
    const g = state.groupChats.find((x) => x.id === (gid || state.activeGroupId));
    if (!g) return;
    await callCommand("set_group_side_chat", { groupId: g.id, enabled: g.useSideChat === false });
  };
  const bindSideChatToggle = (selector: string) => {
    document.querySelector(selector)?.addEventListener("click", async () => {
      const el = document.querySelector(selector) as HTMLElement | null;
      await toggleGroupSideChat(el?.dataset.groupId);
    });
  };
  bindSideChatToggle("#group-side-chat-btn-mob");
  bindSideChatToggle("#drawer-group-side-chat-btn");
  bindSideChatToggle("#modal-group-side-chat-btn");
  // Stack v0.5.14: the CREATE modal's side/main choice — flips the
  // draft (default side chat) and re-renders; the value is sent with
  // create_group_chat on confirm.
  const bindCreateSideChatChoice = (selector: string, useSide: boolean) => {
    document.querySelector(selector)?.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      modal.useSideChatDraft = useSide;
      render();
    });
  };
  bindCreateSideChatChoice("#modal-group-create-side-chat-btn", true);
  bindCreateSideChatChoice("#modal-group-create-main-chat-btn", false);

  document.querySelectorAll<HTMLElement>("[data-jump-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "none") return;
      const pid = btn.dataset.jumpProvider;
      const uuid = btn.dataset.jumpUuid;
      if (!pid || !uuid) return;
      viewMode = "provider";
      const alreadyWarm = state.warmAccounts.some(
        (k) => k.providerId === pid && k.uuid === uuid
      );
      const ok = await callCommand(
        "switch_account",
        { providerId: pid, uuid },
        alreadyWarm ? null : { providerId: pid, uuid }
      );
      if (ok && isMobilePlatform(state.platform)) {
        const refreshed = snapshot?.accounts.find(
          (a) => a.providerId === pid && a.uuid === uuid
        );
        if (usesNativeDirectStage(refreshed)) {
          await setModal({ kind: "cue-auth", providerId: pid as ProviderId, uuid });
        }
      }
    });
  });

  document.querySelector('[data-group-target="all"]')?.addEventListener("click", () => {
    if (!state.activeGroupId) return;
    groupTargets[state.activeGroupId] = [];
    groupAutoChannels[state.activeGroupId] = [];
    rerenderPreservingScroll();
  });

  document.querySelectorAll<HTMLElement>("[data-group-target-auto]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const gid = state.activeGroupId;
      const catId = btn.dataset.groupTargetAuto;
      if (!gid || !catId) return;
      const currentAuto = [...(groupAutoChannels[gid] ?? [])];
      const idx = currentAuto.indexOf(catId);
      if (idx >= 0) {
        currentAuto.splice(idx, 1);
      } else {
        currentAuto.push(catId);
        // Same-channel mutual exclusion: enabling channel auto clears any @account in that channel
        groupTargets[gid] = (groupTargets[gid] ?? []).filter(
          (t) => resolveMemberCategory(state, t).id !== catId
        );
      }
      groupAutoChannels[gid] = currentAuto;
      rerenderPreservingScroll();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-group-target-cat]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const gid = state.activeGroupId;
      const catId = btn.dataset.groupTargetCat;
      if (!gid || !catId) return;
      const activeGroup = state.groupChats.find((g) => g.id === gid);
      if (!activeGroup) return;
      const catMembers = activeGroup.members.filter((m) => {
        const meta = resolveMemberMeta(state, m);
        return !meta.loggedOut && resolveMemberCategory(state, m).id === catId;
      });
      if (catMembers.length === 0) return;
      const current = [...(groupTargets[gid] ?? [])];
      const allSelected = catMembers.every((cm) =>
        current.some((cur) => sameAccountKey(cur, cm))
      );
      if (allSelected) {
        groupTargets[gid] = current.filter(
          (cur) => !catMembers.some((cm) => sameAccountKey(cur, cm))
        );
      } else {
        for (const cm of catMembers) {
          if (!current.some((cur) => sameAccountKey(cur, cm))) {
            current.push({ providerId: cm.providerId, uuid: cm.uuid });
          }
        }
        groupTargets[gid] = current;
        groupAutoChannels[gid] = (groupAutoChannels[gid] ?? []).filter((c) => c !== catId);
      }
      rerenderPreservingScroll();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-group-target-provider]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const gid = state.activeGroupId;
      const pid = btn.dataset.groupTargetProvider;
      const uuid = btn.dataset.groupTargetUuid;
      if (!gid || !pid || !uuid) return;
      const current = [...(groupTargets[gid] ?? [])];
      const idx = current.findIndex((k) => k.providerId === pid && k.uuid === uuid);
      if (idx >= 0) {
        current.splice(idx, 1);
      } else {
        current.push({ providerId: pid, uuid });
        const catId = resolveMemberCategory(state, { providerId: pid, uuid }).id;
        groupAutoChannels[gid] = (groupAutoChannels[gid] ?? []).filter((c) => c !== catId);
      }
      groupTargets[gid] = current;
      rerenderPreservingScroll();
    });
  });

  const submitGroupMessage = async () => {
    const gid = state.activeGroupId;
    if (!gid || groupSending) return;
    // Stack v0.5.26 (W4/E13): the staging gate must live here, not only
    // on the send button's `disabled` attribute — Ctrl+Enter bypasses
    // the attribute, so a send while files are still staging would
    // otherwise slip through.
    if (groupStagingInFlight(gid)) return;
    const raw = (groupDrafts[gid] ?? "").trim();
    // Stack v0.5.11 (item 11): staged files ride along; a file-only send
    // (empty text + ready attachments) is allowed.
    const attachments = groupReadyAttachments(gid);
    if (!raw && attachments.length === 0) return;
    // Stack v0.5.12 (P0-3): hold-send gate — a failed file must never
    // be silently dropped; the user chooses to send without it or cancel.
    if (!confirmSendWithoutFailedGroupFiles(gid)) return;
    const group = state.groupChats.find((g) => g.id === gid);
    const chosen = (groupTargets[gid] ?? []).filter((t) =>
      group?.members.some((m) => sameAccountKey(m, t))
    );
    const membersForMention = (group?.members ?? []).map((m) => ({
      key: m,
      alias: resolveMemberMeta(state, m).alias,
      providerShort: memberProviderTag(m.providerId),
    }));
    const inline = extractComposerAtMentions(raw, membersForMention);
    let chosenAutoChannels: string[] = [];
    if (!inline.isAll) {
      const explicitForConflict = inline.hasMention ? inline.targets : chosen;
      const conflictCats = new Set(
        explicitForConflict.map((t) => resolveMemberCategory(state, t).id)
      );
      chosenAutoChannels = (groupAutoChannels[gid] ?? []).filter(
        (catId) =>
          !conflictCats.has(catId) &&
          (group?.members ?? []).some((m) => {
            const meta = resolveMemberMeta(state, m);
            return !meta.loggedOut && resolveMemberCategory(state, m).id === catId;
          })
      );
      groupAutoChannels[gid] = chosenAutoChannels;
    }
    groupSending = true;
    forceChatScrollBottomKeys.add(`group:${gid}`);
    groupDrafts[gid] = "";
    render();
    restoreScrollPosition();
    let ok = false;
    try {
      ok = await callCommand("send_group_message", {
        groupId: gid,
        content: raw,
        targetMembers: chosen.length > 0 ? chosen : null,
        autoChannels: chosenAutoChannels.length > 0 ? chosenAutoChannels : null,
        // Stack v0.5.6 (item 6): swipe-to-reply target; the backend
        // answers with only the replied-to member.
        replyToMsgId: groupReplyTo[gid]?.msgId ?? null,
        // Stack v0.5.11 (item 11): finish_upload descriptors (null when
        // nothing is staged).
        attachments: attachments.length > 0 ? attachments : null,
      });
      if (ok) {
        delete groupReplyTo[gid];
        // Stack v0.5.11 (item 11): staged files are consumed by the send.
        groupStagedFiles[gid] = [];
        forceChatScrollBottomKeys.add(`group:${gid}`);
      }
    } finally {
      groupSending = false;
      if (!ok && !groupDrafts[gid]) {
        groupDrafts[gid] = raw;
      }
      // Stack v0.5.11 (amendment): the send succeeded but binary files
      // never reach Cue / Dot / Xiaodou members — say so now.
      if (ok) {
        maybeWarnGroupBinaryLimit(
          gid,
          attachments.map((a) => ({ name: a.name, mime_type: a.mimeType }))
        );
      }
      render();
      restoreScrollPosition();
    }
  };

  const bindSlashTemplateMenu = (
    inputEl: HTMLTextAreaElement | null,
    menuEl: HTMLElement | null,
    onDraftChange: (nextVal: string) => void
  ): { isOpen: () => boolean; flush: () => void; handleKeyDown: (ev: KeyboardEvent) => boolean } => {
    const templates = state.promptTemplates ?? [];
    let activeStart = -1;
    let activeIdx = 0;
    let filtered: PromptTemplate[] = [];
    // Stack v0.5.17 (b-3): same debounce / skip-if-identical treatment as
    // the @mention menu (see renderMentionMenu below).
    let lastSlashMenuKey = "";
    let lastSlashActiveIdx = -1;
    let slashRenderTimer: number | null = null;

    const hide = () => {
      activeStart = -1;
      activeIdx = 0;
      filtered = [];
      lastSlashMenuKey = "";
      lastSlashActiveIdx = -1;
      if (slashRenderTimer !== null) {
        window.clearTimeout(slashRenderTimer);
        slashRenderTimer = null;
      }
      if (menuEl) {
        menuEl.hidden = true;
        menuEl.innerHTML = "";
      }
    };

    const applyCandidate = (idx: number) => {
      const picked = filtered[idx];
      if (!picked || !inputEl || activeStart < 0) return;
      const cursor = inputEl.selectionStart ?? inputEl.value.length;
      const val = inputEl.value;
      const nextVal = val.slice(0, activeStart) + picked.content + val.slice(cursor);
      inputEl.value = nextVal;
      onDraftChange(nextVal);
      const nextCursor = activeStart + picked.content.length;
      inputEl.setSelectionRange(nextCursor, nextCursor);
      hide();
    };

    const renderMenu = () => {
      if (!menuEl || filtered.length === 0) {
        hide();
        return;
      }
      if (activeIdx >= filtered.length) activeIdx = 0;
      if (activeIdx < 0) activeIdx = filtered.length - 1;
      const menuKey = filtered.map((t) => t.shortcut).join("\n");
      if (
        menuKey === lastSlashMenuKey &&
        menuEl.querySelectorAll("[data-slash-idx]").length === filtered.length
      ) {
        // Same list — just move the active class, no innerHTML rebuild.
        menuEl.querySelectorAll(".group-mention-item").forEach((btn, i) => {
          btn.classList.toggle("active", i === activeIdx);
        });
        if (activeIdx !== lastSlashActiveIdx) {
          menuEl
            .querySelector<HTMLElement>(".group-mention-item.active")
            ?.scrollIntoView({ block: "nearest" });
          lastSlashActiveIdx = activeIdx;
        }
        return;
      }
      menuEl.innerHTML =
        `<div class="group-mention-group-title">${tHtml("快捷指令模板（↑↓选择 · Enter插入）")}</div>` +
        filtered
          .map(
            (t, i) => `
          <button class="group-mention-item ${i === activeIdx ? "active" : ""}" data-slash-idx="${i}" type="button">
            <span class="group-mention-item-label">/${escapeHtml(t.shortcut)} · ${escapeHtml(t.title)}</span>
            <span class="group-mention-item-sub">${escapeHtml(t.content.slice(0, 48))}</span>
          </button>
        `
          )
          .join("");
      menuEl.hidden = false;
      menuEl.querySelectorAll<HTMLButtonElement>("[data-slash-idx]").forEach((btn) => {
        btn.addEventListener("mousedown", (ev) => {
          ev.preventDefault();
          const idx = Number(btn.dataset.slashIdx ?? "-1");
          if (idx >= 0) applyCandidate(idx);
        });
      });
      menuEl
        .querySelector<HTMLElement>(".group-mention-item.active")
        ?.scrollIntoView({ block: "nearest" });
      lastSlashMenuKey = menuKey;
      lastSlashActiveIdx = activeIdx;
    };

    const scheduleSlashRender = () => {
      if (slashRenderTimer !== null) window.clearTimeout(slashRenderTimer);
      slashRenderTimer = window.setTimeout(() => {
        slashRenderTimer = null;
        renderMenu();
      }, 100);
    };

    const flushSlashRender = () => {
      if (slashRenderTimer !== null) {
        window.clearTimeout(slashRenderTimer);
        slashRenderTimer = null;
      }
      renderMenu();
    };

    const sync = () => {
      if (!inputEl || !menuEl || templates.length === 0) {
        hide();
        return;
      }
      const cursor = inputEl.selectionStart ?? inputEl.value.length;
      const before = inputEl.value.slice(0, cursor);
      const m = /(?:^|\s)\/([^\s]*)$/.exec(before);
      if (!m) {
        hide();
        return;
      }
      const queryLower = m[1].toLowerCase();
      const slashStart = m.index + (m[0].startsWith("/") ? 0 : 1);
      const matched = templates.filter(
        (t) =>
          !queryLower ||
          t.shortcut.toLowerCase().includes(queryLower) ||
          t.title.toLowerCase().includes(queryLower) ||
          t.content.toLowerCase().includes(queryLower)
      );
      if (matched.length === 0) {
        hide();
        return;
      }
      activeStart = slashStart;
      filtered = matched.slice(0, 12);
      activeIdx = 0;
      scheduleSlashRender();
    };

    inputEl?.addEventListener("input", sync);
    inputEl?.addEventListener("click", sync);
    inputEl?.addEventListener("blur", () => {
      window.setTimeout(hide, 120);
    });

    return {
      isOpen: () => Boolean(menuEl && !menuEl.hidden && filtered.length > 0),
      // Stack v0.5.17 (b-3): render a pending debounced menu immediately
      // (keyboard navigation in the composer keydown handler calls this
      // before reading menu state).
      flush: flushSlashRender,
      handleKeyDown: (ev: KeyboardEvent) => {
        if (!menuEl || menuEl.hidden || filtered.length === 0) return false;
        if (ev.key === "ArrowDown") {
          ev.preventDefault();
          activeIdx = (activeIdx + 1) % filtered.length;
          renderMenu();
          return true;
        }
        if (ev.key === "ArrowUp") {
          ev.preventDefault();
          activeIdx = (activeIdx - 1 + filtered.length) % filtered.length;
          renderMenu();
          return true;
        }
        if ((ev.key === "Enter" && !ev.isComposing) || ev.key === "Tab") {
          ev.preventDefault();
          applyCandidate(activeIdx);
          return true;
        }
        if (ev.key === "Escape") {
          ev.preventDefault();
          ev.stopPropagation();
          hide();
          return true;
        }
        return false;
      },
    };
  };

  const groupInputEl = document.querySelector<HTMLTextAreaElement>("#group-chat-input");
  if (groupInputEl && state.activeGroupId) {
    const activeGid = state.activeGroupId;
    const activeGroup = state.groupChats.find((g) => g.id === activeGid);
    const mentionMenuEl = document.querySelector<HTMLElement>("#group-mention-menu");
    const targetHintEl = document.querySelector<HTMLElement>("#group-target-hint");

    type MentionCandidate = { label: string; sub: string; insert: string; groupLabel?: string };
    const composerAliasCounts = new Map<string, number>();
    for (const m of activeGroup?.members ?? []) {
      const a = resolveMemberMeta(state, m).alias.trim().toLowerCase();
      composerAliasCounts.set(a, (composerAliasCounts.get(a) ?? 0) + 1);
    }
    const composerMembers = (activeGroup?.members ?? []).map((m) => ({
      key: m,
      alias: resolveMemberMeta(state, m).alias,
      providerShort: memberProviderTag(m.providerId),
      categoryId: resolveMemberCategory(state, m).id,
    }));
    const activeWorkflowMode: GroupWorkflowMode = activeGroup?.workflowMode ?? "parallel";
    const activeRelayHops = activeGroup?.maxRelayHops ?? 2;
    const composerCategories = activeGroup
      ? groupByMemberCategory(
          state,
          activeGroup.members
            .filter((m) => !resolveMemberMeta(state, m).loggedOut)
            .map((m) => ({ key: m }))
        )
      : [];
    const mentionCandidates: MentionCandidate[] = activeGroup
      ? [
          {
            label: t("全体成员"),
            sub: t("向全部有效成员转发"),
            insert: getLanguage() === "en" ? "all" : "全体成员",
          },
          ...groupByMemberCategory(
            state,
            activeGroup.members.map((m) => ({ key: m }))
          ).flatMap((cat) =>
            cat.items.map(({ key: m }) => {
              const meta = resolveMemberMeta(state, m);
              const tag = memberProviderTag(m.providerId);
              const isDupAlias =
                (composerAliasCounts.get(meta.alias.trim().toLowerCase()) ?? 0) > 1;
              const roleText = (activeGroup.memberRoles ?? []).find((r) =>
                sameAccountKey(r.member, m)
              )?.role;
              return {
                label: isDupAlias ? `${meta.alias}(${tag})` : meta.alias,
                sub: meta.loggedOut
                  ? t("{0} · 未登录", cat.label)
                  : meta.pageError
                    ? t("{0} · 状态异常", cat.label)
                    : roleText
                      ? `${cat.label} · ${roleText}`
                      : cat.label,
                insert: isDupAlias ? `${meta.alias}(${tag})` : meta.alias,
                groupLabel: cat.label,
              };
            })
          ),
        ]
      : [];

    let filteredMentions: MentionCandidate[] = [];
    let activeMentionStart = -1;
    let activeMentionIdx = 0;

    const findActiveAtQuery = (
      val: string,
      cursor: number
    ): { start: number; query: string } | null => {
      const before = val.slice(0, cursor);
      for (let i = before.length - 1; i >= 0; i -= 1) {
        const ch = before[i];
        if (/\s/.test(ch)) return null;
        if (ch === "@") {
          if (i > 0 && isAsciiWordChar(before[i - 1])) return null;
          return { start: i, query: before.slice(i + 1) };
        }
      }
      return null;
    };

    const syncInlineMentionAutoExclusion = (
      precomputed?: ReturnType<typeof extractComposerAtMentions>
    ) => {
      if (!activeGroup) return;
      const inline =
        precomputed ?? extractComposerAtMentions(groupInputEl.value, composerMembers);
      if (!inline.hasMention) return;
      const prevAuto = groupAutoChannels[activeGid] ?? [];
      if (prevAuto.length === 0) return;

      let nextAuto = prevAuto;
      if (inline.isAll) {
        nextAuto = [];
      } else {
        const conflictCats = new Set(
          inline.targets.map((t) => resolveMemberCategory(state, t).id)
        );
        nextAuto = prevAuto.filter((catId) => !conflictCats.has(catId));
      }

      if (nextAuto.length !== prevAuto.length) {
        groupAutoChannels[activeGid] = nextAuto;
        const removed = prevAuto.filter((c) => !nextAuto.includes(c));
        for (const catId of removed) {
          document
            .querySelector(`[data-group-target-auto="${CSS.escape(catId)}"]`)
            ?.classList.remove("active");
          const catInfo = composerCategories.find((c) => c.id === catId);
          const allSelected = Boolean(
            catInfo &&
              catInfo.items.length > 0 &&
              catInfo.items.every((m) =>
                (groupTargets[activeGid] ?? []).some((t) => sameAccountKey(t, m.key))
              )
          );
          if (!allSelected) {
            document
              .querySelector(`[data-group-target-cat="${CSS.escape(catId)}"]`)
              ?.classList.remove("active");
          }
        }
        const validSelected = (groupTargets[activeGid] ?? []).filter((t) =>
          activeGroup.members.some((m) => sameAccountKey(m, t))
        );
        if (validSelected.length === 0 && nextAuto.length === 0) {
          document.querySelector('[data-group-target="all"]')?.classList.add("active");
        }
      }
    };

    const updateComposerHint = (
      precomputed?: ReturnType<typeof extractComposerAtMentions>
    ) => {
      if (!targetHintEl || !activeGroup) return;
      const validSelected = (groupTargets[activeGid] ?? []).filter((t) =>
        activeGroup.members.some((m) => sameAccountKey(m, t))
      );
      const validAutoLabels = (groupAutoChannels[activeGid] ?? [])
        .map((id) => {
          const cat = composerCategories.find((c) => c.id === id);
          return cat ? { id: cat.id, label: cat.label } : null;
        })
        .filter((x): x is { id: string; label: string } => Boolean(x));
      targetHintEl.textContent = formatComposerHintText(
        groupInputEl.value,
        validSelected,
        composerMembers,
        activeWorkflowMode,
        activeRelayHops,
        validAutoLabels,
        precomputed
      );
    };

    // Stack v0.5.10 (R-1): live Review short-circuit notice above the
    // composer. Shows only while the typed text is a short message that
    // would get just the first member's answer. Direct DOM update (no
    // re-render) so typing never loses focus. Tapping it (bound below)
    // enables "short messages get all members" for the group.
    const updateReviewShortHint = (
      precomputed?: ReturnType<typeof extractComposerAtMentions>
    ) => {
      const el = document.querySelector<HTMLElement>("#group-review-short-hint");
      if (!el || !activeGroup) return;
      const text = groupInputEl.value.trim();
      const inline =
        precomputed ?? extractComposerAtMentions(groupInputEl.value, composerMembers);
      const explicitCount = (groupTargets[activeGid] ?? []).filter((t) =>
        activeGroup.members.some((m) => sameAccountKey(m, t))
      ).length;
      const effectiveTargets =
        explicitCount > 0
          ? explicitCount
          : inline.hasMention
            ? inline.isAll
              ? activeGroup.members.length
              : inline.targets.length
            : activeGroup.members.length;
      // Stack v0.5.17 (a-2): show whenever the short-circuit condition
      // holds, not only while typing — an empty draft still means the
      // next short message would get just the first member's answer.
      const show =
        activeWorkflowMode === "review" &&
        !activeGroup.reviewShortAll &&
        !activeGroup.leader &&
        effectiveTargets >= 2 &&
        [...text].length <= 160;
      el.hidden = !show;
    };

    // Stack v0.5.17 (b-3): skip the mention-menu innerHTML rebuild when
    // the candidate list is identical; only move the active highlight.
    // Menu renders from typing are debounced (scheduleMentionMenuRender);
    // keyboard navigation flushes them (flushMentionMenuRender).
    let lastMentionMenuKey = "";
    let lastMentionMenuActiveIdx = -1;
    let mentionMenuRenderTimer: number | null = null;

    const hideMentionMenu = () => {
      filteredMentions = [];
      activeMentionStart = -1;
      activeMentionIdx = 0;
      lastMentionMenuKey = "";
      lastMentionMenuActiveIdx = -1;
      if (mentionMenuRenderTimer !== null) {
        window.clearTimeout(mentionMenuRenderTimer);
        mentionMenuRenderTimer = null;
      }
      if (mentionMenuEl) {
        mentionMenuEl.hidden = true;
        mentionMenuEl.innerHTML = "";
      }
    };

    const applyMentionCandidate = (idx: number) => {
      const picked = filteredMentions[idx];
      if (!picked || activeMentionStart < 0) return;
      const cursor = groupInputEl.selectionStart ?? groupInputEl.value.length;
      const val = groupInputEl.value;
      const inserted = `@${picked.insert} `;
      const nextVal = val.slice(0, activeMentionStart) + inserted + val.slice(cursor);
      groupInputEl.value = nextVal;
      groupDrafts[activeGid] = nextVal;
      const nextCursor = activeMentionStart + inserted.length;
      groupInputEl.setSelectionRange(nextCursor, nextCursor);
      hideMentionMenu();
      syncInlineMentionAutoExclusion();
      updateComposerHint();
      updateReviewShortHint();
    };

    const renderMentionMenu = () => {
      if (!mentionMenuEl || filteredMentions.length === 0) {
        hideMentionMenu();
        return;
      }
      if (activeMentionIdx >= filteredMentions.length) activeMentionIdx = 0;
      if (activeMentionIdx < 0) activeMentionIdx = filteredMentions.length - 1;
      const menuKey = filteredMentions.map((c) => c.label).join("\n");
      if (
        menuKey === lastMentionMenuKey &&
        mentionMenuEl.querySelectorAll("[data-mention-idx]").length === filteredMentions.length
      ) {
        // Same list — just move the active class, no innerHTML rebuild.
        mentionMenuEl.querySelectorAll(".group-mention-item").forEach((btn, i) => {
          btn.classList.toggle("active", i === activeMentionIdx);
        });
        if (activeMentionIdx !== lastMentionMenuActiveIdx) {
          mentionMenuEl
            .querySelector<HTMLElement>(".group-mention-item.active")
            ?.scrollIntoView({ block: "nearest" });
          lastMentionMenuActiveIdx = activeMentionIdx;
        }
        return;
      }
      let prevGroup = "";
      mentionMenuEl.innerHTML = filteredMentions
        .map((c, i) => {
          let headerHtml = "";
          if (c.groupLabel && c.groupLabel !== prevGroup) {
            prevGroup = c.groupLabel;
            headerHtml = `<div class="group-mention-group-title">${escapeHtml(c.groupLabel)}</div>`;
          }
          return `
            ${headerHtml}
            <button
              class="group-mention-item ${i === activeMentionIdx ? "active" : ""}"
              data-mention-idx="${i}"
              type="button"
            >
              <span class="group-mention-item-label">@${escapeHtml(c.label)}</span>
              <span class="group-mention-item-sub">${escapeHtml(c.sub)}</span>
            </button>
          `;
        })
        .join("");
      mentionMenuEl.hidden = false;
      mentionMenuEl.querySelectorAll<HTMLButtonElement>("[data-mention-idx]").forEach((btn) => {
        btn.addEventListener("mousedown", (ev) => {
          ev.preventDefault();
          const idx = Number(btn.dataset.mentionIdx ?? "-1");
          if (idx >= 0) applyMentionCandidate(idx);
        });
      });
      mentionMenuEl
        .querySelector<HTMLElement>(".group-mention-item.active")
        ?.scrollIntoView({ block: "nearest" });
      lastMentionMenuKey = menuKey;
      lastMentionMenuActiveIdx = activeMentionIdx;
    };

    const scheduleMentionMenuRender = () => {
      if (mentionMenuRenderTimer !== null) window.clearTimeout(mentionMenuRenderTimer);
      mentionMenuRenderTimer = window.setTimeout(() => {
        mentionMenuRenderTimer = null;
        renderMentionMenu();
      }, 100);
    };

    const flushMentionMenuRender = () => {
      if (mentionMenuRenderTimer !== null) {
        window.clearTimeout(mentionMenuRenderTimer);
        mentionMenuRenderTimer = null;
      }
      renderMentionMenu();
    };

    const syncMentionMenu = () => {
      if (!mentionMenuEl || mentionCandidates.length === 0) {
        hideMentionMenu();
        return;
      }
      const cursor = groupInputEl.selectionStart ?? groupInputEl.value.length;
      const activeAt = findActiveAtQuery(groupInputEl.value, cursor);
      if (!activeAt) {
        hideMentionMenu();
        return;
      }
      const q = activeAt.query.trim().toLowerCase();
      const matched = mentionCandidates.filter(
        (c) =>
          !q ||
          c.label.toLowerCase().includes(q) ||
          c.sub.toLowerCase().includes(q)
      );
      if (matched.length === 0) {
        hideMentionMenu();
        return;
      }
      activeMentionStart = activeAt.start;
      filteredMentions = matched;
      activeMentionIdx = 0;
      scheduleMentionMenuRender();
    };

    const groupSlashMenuCtrl = bindSlashTemplateMenu(
      groupInputEl,
      document.querySelector<HTMLElement>("#group-slash-menu"),
      (nextVal) => {
        groupDrafts[activeGid] = nextVal;
      }
    );

    // Stack v0.5.17 (b-4): respect IME composition (Gboard etc.) — while
    // a composition is in flight, only save the draft + grow; menu/hint
    // work runs once on compositionend with the final text.
    let composerIsComposing = false;
    groupInputEl.addEventListener("compositionstart", () => {
      composerIsComposing = true;
    });
    groupInputEl.addEventListener("compositionend", () => {
      composerIsComposing = false;
      const inline = extractComposerAtMentions(groupInputEl.value, composerMembers);
      syncInlineMentionAutoExclusion(inline);
      updateComposerHint(inline);
      updateReviewShortHint(inline);
      syncMentionMenu();
    });

    groupInputEl.addEventListener("input", () => {
      groupDrafts[activeGid] = groupInputEl.value;
      autoGrowGroupComposerInput(groupInputEl);
      if (composerIsComposing) return;
      // Stack v0.5.17 (b-3): one @mention scan per keystroke, shared by
      // the three consumers below (was 3x scanTextMentions per keystroke).
      const inline = extractComposerAtMentions(groupInputEl.value, composerMembers);
      syncInlineMentionAutoExclusion(inline);
      updateComposerHint(inline);
      updateReviewShortHint(inline);
      syncMentionMenu();
    });
    groupInputEl.addEventListener("click", () => {
      syncMentionMenu();
    });
    groupInputEl.addEventListener("blur", () => {
      window.setTimeout(hideMentionMenu, 120);
    });
    groupInputEl.addEventListener("keydown", (ev) => {
      // Stack v0.5.17 (b-3): menu renders are debounced on input — flush
      // them before keyboard navigation so Enter/Tab/arrows always see
      // the current candidate list.
      if (
        ev.key === "ArrowDown" ||
        ev.key === "ArrowUp" ||
        ev.key === "Enter" ||
        ev.key === "Tab" ||
        ev.key === "Escape"
      ) {
        flushMentionMenuRender();
        groupSlashMenuCtrl.flush();
      }
      if (mentionMenuEl && !mentionMenuEl.hidden && filteredMentions.length > 0) {
        if (ev.key === "ArrowDown") {
          ev.preventDefault();
          activeMentionIdx = (activeMentionIdx + 1) % filteredMentions.length;
          renderMentionMenu();
          return;
        }
        if (ev.key === "ArrowUp") {
          ev.preventDefault();
          activeMentionIdx =
            (activeMentionIdx - 1 + filteredMentions.length) % filteredMentions.length;
          renderMentionMenu();
          return;
        }
        if ((ev.key === "Enter" && !ev.isComposing) || ev.key === "Tab") {
          ev.preventDefault();
          applyMentionCandidate(activeMentionIdx);
          return;
        }
        if (ev.key === "Escape") {
          ev.preventDefault();
          ev.stopPropagation();
          hideMentionMenu();
          return;
        }
      }
      if (groupSlashMenuCtrl.handleKeyDown(ev)) {
        return;
      }
      // Stack v0.5.17 (c): plain Enter (and Shift+Enter) = newline — do
      // NOT preventDefault, let the textarea insert the line break.
      // Only Ctrl/Cmd+Enter sends. Mention/slash menus above still claim
      // Enter while they are open.
      if (ev.key === "Enter" && !ev.isComposing && (ev.metaKey || ev.ctrlKey)) {
        ev.preventDefault();
        void submitGroupMessage();
      }
    });
    // Stack v0.5.5: size the textarea to any prefilled draft (quick-task templates).
    autoGrowGroupComposerInput(groupInputEl);
    // Stack v0.5.10 (R-1): initial state of the Review short-circuit hint
    // for a prefilled draft.
    updateReviewShortHint();
  }

  document.querySelector("#group-send-btn")?.addEventListener("click", () => {
    void submitGroupMessage();
  });

  /** Stack v0.5.11 (item 11): group file attach — same pattern as the
   * direct-chat #direct-attach-btn / #direct-file-input, but staged
   * through the chunked upload commands instead of readAsDataURL. */
  document.querySelector("#group-attach-btn")?.addEventListener("click", () => {
    document.querySelector<HTMLInputElement>("#group-file-input")?.click();
  });
  document.querySelector<HTMLInputElement>("#group-file-input")?.addEventListener("change", (ev) => {
    const input = ev.currentTarget as HTMLInputElement;
    const gid = state.activeGroupId;
    if (gid) void appendGroupFiles(gid, input.files);
    input.value = "";
  });
  document.querySelectorAll<HTMLButtonElement>("[data-remove-group-attach-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const gid = state.activeGroupId;
      if (!gid) return;
      removeGroupStagedFile(gid, Number(btn.dataset.removeGroupAttachIdx ?? "-1"));
    });
  });
  // Stack v0.5.12 (P0-3): retry a failed upload from the chip.
  document.querySelectorAll<HTMLButtonElement>("[data-retry-group-attach-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const gid = state.activeGroupId;
      if (!gid) return;
      const entry = (groupStagedFiles[gid] ?? [])[Number(btn.dataset.retryGroupAttachIdx ?? "-1")];
      if (entry) void retryGroupStagedFile(gid, entry);
    });
  });

  document.querySelector("#theme-toggle-btn")?.addEventListener("click", () => {
    cycleThemeMode();
  });

  document.querySelector("#settings-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "none") return;
    await setModal({
      kind: "settings",
      minimizeToTray: state.settings.minimizeToTray,
      globalShortcut: state.settings.globalShortcut,
      autoApprove: Boolean(state.settings.autoApprove),
      isolateSameProxyKeepAlive: state.settings.isolateSameProxyKeepAlive ?? true,
      silentSyncIntervalMins: state.settings.silentSyncIntervalMins ?? 15,
      enableProtocolTransport: state.settings.enableProtocolTransport ?? true,
      uiZoomPercent: clampUiZoomPercent(state.settings.uiZoomPercent),
      replyNotificationEnabled: state.settings.replyNotificationEnabled ?? true,
      replySoundEnabled: state.settings.replySoundEnabled ?? true,
      replySoundPreset: resolveReplySoundPreset(state.settings.replySoundPreset).id,
      replySoundVolume: Math.max(10, Math.min(100, state.settings.replySoundVolume ?? 85)),
      replySoundCustomName: state.settings.replySoundCustomName ?? null,
      replySoundCustomDataUrl: state.settings.replySoundCustomDataUrl ?? null,
      clearReplySoundCustom: false,
      notifyOnlyWhenBackground: Boolean(state.settings.notifyOnlyWhenBackground),
    });
    void refreshStorageInfo();
  });

  async function refreshStorageInfo(): Promise<void> {
    if (modal.kind !== "settings") return;
    const cur = modal;
    if (cur.storageBusy) return;
    cur.storageBusy = true;
    render();
    try {
      const info = await invoke<StorageInfo>("get_storage_info");
      if (modal === cur && modal.kind === "settings") {
        modal.storageInfo = info;
      }
    } catch {
      // keep the previous (or empty) display — storage is best-effort
    } finally {
      if (modal === cur && modal.kind === "settings") {
        modal.storageBusy = false;
        render();
      }
    }
  }

  document.querySelector("#modal-clear-cache-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "settings" || modal.storageBusy) return;
    const cur = modal;
    const before = cur.storageInfo?.totalBytes ?? 0;
    cur.storageBusy = true;
    cur.storageMsg = undefined;
    render();
    try {
      const info = await invoke<StorageInfo>("clear_app_cache");
      if (modal === cur && modal.kind === "settings") {
        modal.storageInfo = info;
        const freed = before > info.totalBytes ? before - info.totalBytes : 0;
        modal.storageMsg = t("缓存已清理，释放 {0}。账号仍保持登录。", formatBytes(freed));
      }
    } catch (err) {
      if (modal === cur && modal.kind === "settings") {
        modal.storageMsg = t("清理失败：{0}", String(err));
      }
    } finally {
      if (modal === cur && modal.kind === "settings") {
        modal.storageBusy = false;
        render();
      }
    }
  });

  // Stack v0.5.31 (M4): explicit "delete media" — removes every file
  // in the persistent media dir. Media deleted this way shows the
  // honest M3 placeholder afterwards (ask the member to resend).
  document.querySelector("#modal-clear-media-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "settings" || modal.storageBusy) return;
    const cur = modal;
    cur.storageBusy = true;
    cur.storageMsg = undefined;
    render();
    try {
      const res = await invoke<MediaClearResult>("clear_media_files");
      if (modal === cur && modal.kind === "settings") {
        modal.storageMsg = t("媒体已删除 {0} 个文件，释放 {1}。", String(res.removed), formatBytes(res.freedBytes));
        // Refresh the numbers directly (refreshStorageInfo early-returns
        // while storageBusy is true, and we are still busy here).
        try {
          modal.storageInfo = await invoke<StorageInfo>("get_storage_info");
        } catch {
          // keep the previous display — storage is best-effort
        }
      }
    } catch (err) {
      if (modal === cur && modal.kind === "settings") {
        modal.storageMsg = t("删除失败：{0}", String(err));
      }
    } finally {
      if (modal === cur && modal.kind === "settings") {
        modal.storageBusy = false;
        render();
      }
    }
  });

  document.querySelector<HTMLSelectElement>("#modal-language-select")?.addEventListener("change", (event) => {
    const value = (event.currentTarget as HTMLSelectElement).value;
    if (value !== "zh-CN" && value !== "en" && value !== "id") return;
    setLanguage(value);
    void syncNativeLanguage();
    rerenderPreservingScroll();
    document.querySelector<HTMLSelectElement>("#modal-language-select")?.focus({ preventScroll: true });
  });

  const syncZoomControlsDom = (zoomVal: number) => {
    const slider = document.querySelector<HTMLInputElement>("#modal-ui-zoom-slider");
    if (slider) slider.value = String(zoomVal);
    const pctEl = document.querySelector("#modal-ui-zoom-pct");
    if (pctEl) pctEl.textContent = `${zoomVal}%`;
    document.querySelectorAll<HTMLButtonElement>("[data-ui-zoom-preset]").forEach((btn) => {
      btn.classList.toggle("active", Number(btn.dataset.uiZoomPreset) === zoomVal);
    });
  };
  document.querySelector<HTMLInputElement>("#modal-ui-zoom-slider")?.addEventListener("input", (ev) => {
    if (modal.kind !== "settings") return;
    const val = clampUiZoomPercent(Number((ev.currentTarget as HTMLInputElement).value));
    modal.uiZoomPercent = val;
    syncZoomControlsDom(val);
    void applyFrontendUiZoom(val, false);
  });
  document.querySelectorAll<HTMLButtonElement>("[data-ui-zoom-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "settings" || modal.saving) return;
      const val = clampUiZoomPercent(Number(btn.dataset.uiZoomPreset));
      modal.uiZoomPercent = val;
      syncZoomControlsDom(val);
      void applyFrontendUiZoom(val, false);
    });
  });
  document.querySelector("#modal-ui-zoom-reset-btn")?.addEventListener("click", () => {
    if (modal.kind !== "settings" || modal.saving) return;
    modal.uiZoomPercent = 100;
    syncZoomControlsDom(100);
    void applyFrontendUiZoom(100, false);
  });

  document.querySelector("#sync-btn")?.addEventListener("click", () => {
    void openSyncModal();
  });

  document.querySelector("#sync-account-picker-toggle")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.accountPickerExpanded = !modal.accountPickerExpanded;
    render();
  });

  document.querySelector("#sync-account-select-all")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.selectedAccountKeys = state.accounts.map((a) => `${a.providerId}:${a.uuid}`);
    modal.error = undefined;
    render();
  });

  document.querySelector("#sync-account-select-none")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.selectedAccountKeys = [];
    modal.error = undefined;
    render();
  });

  document.querySelectorAll<HTMLInputElement>(".sync-account-pick-cb").forEach((cb) => {
    cb.addEventListener("change", (ev) => {
      if (modal.kind !== "sync") return;
      const el = ev.currentTarget as HTMLInputElement;
      const key = (el.dataset.accountKey || "").trim();
      if (!key) return;
      const lower = key.toLowerCase();
      const next = modal.selectedAccountKeys.filter((k) => k.toLowerCase() !== lower);
      if (el.checked) {
        next.push(key);
      }
      modal.selectedAccountKeys = next;
      modal.error = undefined;
      const countEl = document.querySelector("#sync-account-picker-count");
      if (countEl) {
        const set = new Set(next.map((k) => k.toLowerCase()));
        const total = state.accounts.length;
        const selected = state.accounts.filter((a) =>
          set.has(`${a.providerId}:${a.uuid}`.toLowerCase())
        ).length;
        countEl.textContent =
          selected === total ? t("同步 / 导出账号：全部 {0} 个", total) : t("同步 / 导出账号：已选 {0} / {1} 个", selected, total);
      }
    });
  });

  document.querySelector<HTMLInputElement>("#sync-include-proxy-toggle")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.includeProxy = Boolean((ev.currentTarget as HTMLInputElement).checked);
    modal.error = undefined;
    modal.copyHint = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-relay-toggle")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.relayEnabled = Boolean((ev.currentTarget as HTMLInputElement).checked);
    modal.error = undefined;
    modal.copyHint = undefined;
    render();
  });

  document.querySelector<HTMLInputElement>("#sync-relay-url")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    const val = (ev.currentTarget as HTMLInputElement).value;
    modal.relayUrlDraft = val;
    try {
      const trimmed = val.trim();
      if (trimmed) {
        localStorage.setItem("maam_sync_relay_url", trimmed);
      } else {
        localStorage.removeItem("maam_sync_relay_url");
      }
    } catch {
    }
    modal.error = undefined;
  });

  document.querySelector("#sync-tab-lan")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.tab = "lan";
    modal.error = undefined;
    modal.copyHint = undefined;
    modal.webdavHint = undefined;
    render();
  });

  document.querySelector("#sync-tab-webdav")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.tab = "webdav";
    modal.error = undefined;
    modal.copyHint = undefined;
    modal.webdavHint = undefined;
    render();
  });

  document.querySelector("#sync-tab-file")?.addEventListener("click", () => {
    if (modal.kind !== "sync") return;
    modal.tab = "file";
    modal.error = undefined;
    modal.copyHint = undefined;
    modal.webdavHint = undefined;
    render();
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-url")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavUrlDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
    modal.webdavHint = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-user")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavUserDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavPassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-filename")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavFilenameDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-sync-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavSyncPassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector("#sync-webdav-test-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.webdavTestBusy) return;
    cur.webdavTestBusy = true;
    cur.error = undefined;
    cur.webdavHint = undefined;
    render();
    try {
      const res = await invoke<WebDavTestResult>("test_webdav_sync", {
        url: cur.webdavUrlDraft.trim(),
        username: cur.webdavUserDraft.trim(),
        password: cur.webdavPassDraft,
        filename: cur.webdavFilenameDraft.trim() || null,
      });
      if (modal === cur) {
        cur.webdavHint = res.message;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.webdavTestBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-webdav-push-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.webdavPushBusy || cur.webdavPullBusy) return;
    if ((snapshot?.accounts.length ?? 0) > 0 && cur.selectedAccountKeys.length === 0) {
      cur.error = t("请至少选择一个要同步的账号");
      render();
      return;
    }
    cur.webdavPushBusy = true;
    cur.error = undefined;
    cur.webdavHint = undefined;
    cur.importSummary = null;
    render();
    try {
      const res = await invoke<WebDavPushResult>("push_webdav_sync", {
        url: cur.webdavUrlDraft.trim(),
        username: cur.webdavUserDraft.trim(),
        password: cur.webdavPassDraft,
        filename: cur.webdavFilenameDraft.trim() || null,
        passphrase: cur.webdavSyncPassDraft,
        includeProxy: cur.includeProxy,
        accountKeys: cur.selectedAccountKeys,
      });
      if (modal === cur) {
        const kb = Math.max(1, Math.round(res.sizeBytes / 1024));
        cur.webdavHint = t("已加密上传 {0} 个账号（含 {1} 个登录态，约 {2} KB）至 WebDAV", res.accountCount, res.cookieAccountCount, kb);
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.webdavPushBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-webdav-pull-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.webdavPullBusy || cur.webdavPushBusy) return;
    cur.webdavPullBusy = true;
    cur.error = undefined;
    cur.webdavHint = undefined;
    cur.importSummary = null;
    render();
    try {
      const res = await invoke<ImportSyncBundleResponse>("pull_webdav_sync", {
        url: cur.webdavUrlDraft.trim(),
        username: cur.webdavUserDraft.trim(),
        password: cur.webdavPassDraft,
        filename: cur.webdavFilenameDraft.trim() || null,
        passphrase: cur.webdavSyncPassDraft,
        includeProxy: cur.includeProxy,
      });
      snapshot = res.snapshot;
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.importSummary = res.summary;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.webdavPullBusy = false;
        render();
      }
    }
  });

  document.querySelector<HTMLInputElement>("#sync-webdav-auto-enabled")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavAutoEnabled = (ev.currentTarget as HTMLInputElement).checked;
  });
  document.querySelector<HTMLInputElement>("#sync-webdav-auto-pull")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavAutoPullStartup = (ev.currentTarget as HTMLInputElement).checked;
  });
  document.querySelector<HTMLInputElement>("#sync-webdav-auto-proxy")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavAutoIncludeProxy = (ev.currentTarget as HTMLInputElement).checked;
  });
  document.querySelector<HTMLSelectElement>("#sync-webdav-auto-interval")?.addEventListener("change", (ev) => {
    if (modal.kind !== "sync") return;
    modal.webdavAutoIntervalMins = Number((ev.currentTarget as HTMLSelectElement).value) || 15;
  });
  document.querySelector("#sync-webdav-auto-save-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.webdavAutoSaving) return;
    cur.webdavAutoSaving = true;
    cur.error = undefined;
    cur.webdavHint = undefined;
    render();
    try {
      snapshot = await invoke<ManagerSnapshot>("update_webdav_auto_sync", {
        url: cur.webdavUrlDraft.trim(),
        username: cur.webdavUserDraft.trim(),
        password: cur.webdavPassDraft,
        filename: cur.webdavFilenameDraft.trim() || null,
        syncPassphrase: cur.webdavSyncPassDraft,
        autoSyncEnabled: cur.webdavAutoEnabled,
        autoPullOnStartup: cur.webdavAutoPullStartup,
        autoPushIntervalMins: cur.webdavAutoIntervalMins,
        autoIncludeProxy: cur.webdavAutoIncludeProxy,
      });
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.webdavHint = t("自动同步设置已保存");
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.webdavAutoSaving = false;
        render();
      }
    }
  });

  document.querySelector<HTMLInputElement>("#sync-lan-share-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.lanSharePassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-lan-pull-addr")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    const val = (ev.currentTarget as HTMLInputElement).value;
    modal.lanPullAddrDraft = val;
    const hashIdx = val.indexOf("#");
    if (val.trim().startsWith("maam-sync://") && hashIdx > 0) {
      const addrPart = val.slice(0, hashIdx).trim();
      const frag = val.slice(hashIdx + 1).trim();
      if (frag) {
        try {
          modal.lanPullAddrDraft = addrPart;
          modal.lanPullPassDraft = decodeURIComponent(frag);
          (ev.currentTarget as HTMLInputElement).value = modal.lanPullAddrDraft;
          const passEl = document.querySelector<HTMLInputElement>("#sync-lan-pull-pass");
          if (passEl) passEl.value = modal.lanPullPassDraft;
        } catch {
        }
      }
    }
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-lan-pull-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.lanPullPassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-file-export-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.fileExportPassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-file-import-pass")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.fileImportPassDraft = (ev.currentTarget as HTMLInputElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLTextAreaElement>("#sync-file-import-json")?.addEventListener("input", (ev) => {
    if (modal.kind !== "sync") return;
    modal.fileImportJsonDraft = (ev.currentTarget as HTMLTextAreaElement).value;
    modal.error = undefined;
  });

  document.querySelector<HTMLInputElement>("#sync-file-picker")?.addEventListener("change", async (ev) => {
    const cur = modal;
    if (cur.kind !== "sync") return;
    const inputEl = ev.currentTarget as HTMLInputElement;
    const file = inputEl.files?.[0];
    if (!file) return;
    try {
      const text = await file.text();
      if (modal !== cur) return;
      cur.fileImportFileName = file.name;
      cur.fileImportJsonDraft = text;
      cur.error = undefined;
      render();
    } catch (err) {
      if (modal !== cur) return;
      cur.error = t("读取备份文件失败: {0}", String(err));
      render();
    }
  });

  document.querySelector("#sync-lan-start-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.lanShareBusy) return;
    if ((snapshot?.accounts.length ?? 0) > 0 && cur.selectedAccountKeys.length === 0) {
      cur.error = t("请至少选择一个要同步的账号");
      render();
      return;
    }
    cur.lanShareBusy = true;
    cur.error = undefined;
    cur.copyHint = undefined;
    render();
    try {
      const info = cur.relayEnabled
        ? await invoke<LanSyncShareInfo>("start_relay_sync_share", {
            relayUrl: cur.relayUrlDraft.trim() || null,
            includeProxy: cur.includeProxy,
            accountKeys: cur.selectedAccountKeys,
          })
        : await invoke<LanSyncShareInfo>("start_lan_sync_share", {
            passphrase: cur.lanSharePassDraft.trim() || null,
            includeProxy: cur.includeProxy,
            accountKeys: cur.selectedAccountKeys,
          });
      if (modal === cur) {
        cur.lanShareInfo = info;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.lanShareBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-lan-stop-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync") return;
    await invoke("stop_lan_sync_share").catch(() => {});
    if (modal === cur) {
      cur.lanShareInfo = null;
      cur.copyHint = undefined;
      render();
    }
  });

  document.querySelector("#sync-lan-copy-uri-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || !cur.lanShareInfo) return;
    try {
      await navigator.clipboard.writeText(cur.lanShareInfo.syncUri);
      cur.copyHint = t("已复制同步串（可在另一台设备地址栏直接粘贴）");
    } catch {
      cur.copyHint = t("复制失败，请手动抄录地址与口令");
    }
    render();
  });

  document.querySelector("#sync-lan-scan-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.lanScanBusy || cur.lanPullBusy) return;
    cur.lanScanBusy = true;
    cur.error = undefined;
    cur.copyHint = undefined;
    cur.importSummary = null;
    render();
    try {
      const scanned = await invoke<ScanQrResult>("scan_sync_qr_code");
      if (modal !== cur || scanned.cancelled) return;
      const raw = (scanned.content || "").trim();
      if (!raw) {
        cur.error = t("未识别到有效的同步二维码内容");
        return;
      }
      let parsedAddr = raw;
      let parsedPass = cur.lanPullPassDraft.trim();
      const hashIdx = raw.indexOf("#");
      if (hashIdx > 0) {
        parsedAddr = raw.slice(0, hashIdx).trim();
        const frag = raw.slice(hashIdx + 1).trim();
        if (frag) {
          try {
            parsedPass = decodeURIComponent(frag);
          } catch {
            parsedPass = frag;
          }
        }
      }
      cur.lanPullAddrDraft = parsedAddr;
      if (parsedPass) {
        cur.lanPullPassDraft = parsedPass;
      }
      if (!parsedPass) {
        cur.copyHint = t("已识别同步地址，请补充输入口令后点击「拉取并合并」");
        return;
      }
      cur.lanPullBusy = true;
      render();
      const res = await invoke<ImportSyncBundleResponse>("pull_lan_sync_share", {
        address: parsedAddr,
        passphrase: parsedPass,
        includeProxy: cur.includeProxy,
      });
      snapshot = res.snapshot;
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.importSummary = res.summary;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.lanScanBusy = false;
        cur.lanPullBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-lan-pull-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.lanPullBusy) return;
    cur.lanPullBusy = true;
    cur.error = undefined;
    cur.importSummary = null;
    render();
    try {
      const res = await invoke<ImportSyncBundleResponse>("pull_lan_sync_share", {
        address: cur.lanPullAddrDraft.trim(),
        passphrase: cur.lanPullPassDraft.trim(),
        includeProxy: cur.includeProxy,
      });
      snapshot = res.snapshot;
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.importSummary = res.summary;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.lanPullBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-file-export-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.fileExportBusy) return;
    if ((snapshot?.accounts.length ?? 0) > 0 && cur.selectedAccountKeys.length === 0) {
      cur.error = t("请至少选择一个要同步的账号");
      render();
      return;
    }
    cur.fileExportBusy = true;
    cur.error = undefined;
    cur.copyHint = undefined;
    render();
    try {
      const res = await invoke<ExportSyncBundleResponse>("export_sync_bundle", {
        passphrase: cur.fileExportPassDraft,
        includeProxy: cur.includeProxy,
        accountKeys: cur.selectedAccountKeys,
      });
      if (modal === cur) {
        cur.fileExportResult = res;
        markBackupDone();
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.fileExportBusy = false;
        render();
      }
    }
  });

  document.querySelector("#sync-file-reveal-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "sync" || modal.fileExportResult?.downloadId == null) return;
    await invoke("reveal_downloaded_file", {
      downloadId: modal.fileExportResult.downloadId,
    }).catch(() => {});
  });

  document.querySelector("#sync-file-download-btn")?.addEventListener("click", () => {
    if (modal.kind !== "sync" || !modal.fileExportResult) return;
    const res = modal.fileExportResult;
    const blob = new Blob([res.bundleJson], { type: "application/json;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = res.filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  });

  document.querySelector("#sync-file-copy-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || !cur.fileExportResult) return;
    try {
      await navigator.clipboard.writeText(cur.fileExportResult.bundleJson);
      cur.copyHint = t("已复制密文备份内容");
    } catch {
      cur.copyHint = t("复制失败，请点击保存 .maam 文件");
    }
    render();
  });

  document.querySelector("#sync-file-import-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "sync" || cur.fileImportBusy) return;
    cur.fileImportBusy = true;
    cur.error = undefined;
    cur.importSummary = null;
    render();
    try {
      const res = await invoke<ImportSyncBundleResponse>("import_sync_bundle", {
        bundleJson: cur.fileImportJsonDraft,
        passphrase: cur.fileImportPassDraft,
        includeProxy: cur.includeProxy,
      });
      snapshot = res.snapshot;
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.importSummary = res.summary;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.fileImportBusy = false;
        render();
      }
    }
  });

  const defaultProxyPoolSourceTab = (pool?: ProxyPool): "sub" | "manual" => {
    if (isMobilePlatform(state.platform)) return "manual";
    if (!pool) return "sub";
    const hasSub =
      (pool.subscriptionNodes?.length ?? 0) > 0 || Boolean(pool.subscriptionUrl?.trim());
    if (hasSub || pool.proxies.length === 0) return "sub";
    return "manual";
  };

  const openProxyPoolModal = async () => {
    const pools = state.proxyPools ?? [];
    const firstPool: ProxyPool | undefined = pools[0];
    const selectedAccounts = firstPool
      ? state.accounts
          .filter((a) => a.proxyPoolId === firstPool.id)
          .map((a) => ({ providerId: a.providerId, uuid: a.uuid }))
      : [];
    const relayCfg = state.settings.relayProxy;
    await setModal({
      kind: "proxy-pool",
      poolId: firstPool ? firstPool.id : null,
      nameDraft: firstPool ? firstPool.name : t("默认代理池"),
      proxiesDraft: firstPool ? firstPool.proxies.join("\n") : "",
      timezoneDraft: firstPool?.timezone ?? "",
      bypassTunDraft: firstPool?.bypassTun ?? true,
      selectedAccounts,
      sourceTab: defaultProxyPoolSourceTab(firstPool),
      subUrlDraft: firstPool?.subscriptionUrl ?? "",
      subFilterDraft: firstPool?.nodeFilter ?? "",
      subNodes: (firstPool?.subscriptionNodes ?? []).map((n) => ({ ...n })),
      relayEnabledDraft: Boolean(relayCfg?.enabled),
      relayPoolIdDraft: relayCfg?.poolId ?? "",
      relayNodeIdDraft: relayCfg?.nodeId ?? "",
      relayManualUrlDraft: relayCfg?.manualUrl ?? "",
      relayBypassTunDraft: relayCfg?.bypassTun ?? true,
    });
  };

  document.querySelector("#proxy-pool-btn")?.addEventListener("click", openProxyPoolModal);
  document.querySelector("#settings-open-proxy-pool-btn")?.addEventListener("click", openProxyPoolModal);

  if (modal.kind === "proxy-pool") {
    document.querySelector<HTMLInputElement>("#relay-enabled-checkbox")?.addEventListener("change", (ev) => {
      if (modal.kind !== "proxy-pool" || modal.relaySaving) return;
      modal.relayEnabledDraft = (ev.currentTarget as HTMLInputElement).checked;
      modal.relayError = undefined;
      modal.relaySavedMsg = undefined;
      render();
    });
    document.querySelector<HTMLSelectElement>("#relay-pool-select")?.addEventListener("change", (ev) => {
      if (modal.kind !== "proxy-pool" || modal.relaySaving) return;
      modal.relayPoolIdDraft = (ev.currentTarget as HTMLSelectElement).value;
      modal.relayNodeIdDraft = "";
      modal.relayError = undefined;
      modal.relaySavedMsg = undefined;
      render();
    });
    document.querySelector<HTMLSelectElement>("#relay-node-select")?.addEventListener("change", (ev) => {
      if (modal.kind !== "proxy-pool" || modal.relaySaving) return;
      modal.relayNodeIdDraft = (ev.currentTarget as HTMLSelectElement).value;
      modal.relayError = undefined;
      modal.relaySavedMsg = undefined;
    });
    document.querySelector<HTMLInputElement>("#relay-manual-url-input")?.addEventListener("input", (ev) => {
      if (modal.kind !== "proxy-pool" || modal.relaySaving) return;
      modal.relayManualUrlDraft = (ev.currentTarget as HTMLInputElement).value;
      modal.relayError = undefined;
      modal.relaySavedMsg = undefined;
    });
    document.querySelector<HTMLInputElement>("#relay-bypass-tun-checkbox")?.addEventListener("change", (ev) => {
      if (modal.kind !== "proxy-pool" || modal.relaySaving) return;
      modal.relayBypassTunDraft = (ev.currentTarget as HTMLInputElement).checked;
      modal.relayError = undefined;
      modal.relaySavedMsg = undefined;
    });
    document.querySelector("#relay-save-btn")?.addEventListener("click", async () => {
      const cur = modal;
      if (cur.kind !== "proxy-pool" || cur.relaySaving) return;
      cur.relaySaving = true;
      cur.relayError = undefined;
      cur.relaySavedMsg = undefined;
      render();
      try {
        const nextState = await invoke<ManagerSnapshot>("update_relay_proxy_settings", {
          enabled: cur.relayEnabledDraft,
          poolId: cur.relayPoolIdDraft.trim() || null,
          nodeId: cur.relayPoolIdDraft.trim() ? (cur.relayNodeIdDraft.trim() || null) : null,
          manualUrl: cur.relayPoolIdDraft.trim() ? null : (cur.relayManualUrlDraft.trim() || null),
          bypassTun: cur.relayBypassTunDraft,
        });
        snapshot = nextState;
        if (modal === cur) {
          cur.relaySavedMsg = t("全局前置线路已保存");
        }
      } catch (err) {
        if (modal === cur) {
          cur.relayError = String(err);
        }
      } finally {
        cur.relaySaving = false;
        if (modal === cur) {
          render();
        }
      }
    });

    document.querySelectorAll<HTMLButtonElement>("[data-select-pool]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (modal.kind !== "proxy-pool" || modal.saving || modal.subFetching) return;
        const pid = btn.dataset.selectPool;
        const found = (state.proxyPools ?? []).find((p) => p.id === pid);
        if (!found) return;
        modal = {
          kind: "proxy-pool",
          poolId: found.id,
          nameDraft: found.name,
          proxiesDraft: found.proxies.join("\n"),
          timezoneDraft: found.timezone ?? "",
          bypassTunDraft: found.bypassTun ?? true,
          selectedAccounts: state.accounts
            .filter((a) => a.proxyPoolId === found.id)
            .map((a) => ({ providerId: a.providerId, uuid: a.uuid })),
          sourceTab: defaultProxyPoolSourceTab(found),
          subUrlDraft: found.subscriptionUrl ?? "",
          subFilterDraft: found.nodeFilter ?? "",
          subNodes: (found.subscriptionNodes ?? []).map((n) => ({ ...n })),
          relayEnabledDraft: modal.relayEnabledDraft,
          relayPoolIdDraft: modal.relayPoolIdDraft,
          relayNodeIdDraft: modal.relayNodeIdDraft,
          relayManualUrlDraft: modal.relayManualUrlDraft,
          relayBypassTunDraft: modal.relayBypassTunDraft,
          relaySavedMsg: modal.relaySavedMsg,
        };
        render();
      });
    });

    document.querySelector("#pool-new-tab-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool" || modal.saving || modal.subFetching) return;
      modal = {
        kind: "proxy-pool",
        poolId: null,
        nameDraft: t("代理池 {0}", (state.proxyPools ?? []).length + 1),
        proxiesDraft: "",
        timezoneDraft: "",
        bypassTunDraft: true,
        selectedAccounts: [],
        sourceTab: defaultProxyPoolSourceTab(),
        subUrlDraft: "",
        subFilterDraft: "",
        subNodes: [],
        relayEnabledDraft: modal.relayEnabledDraft,
        relayPoolIdDraft: modal.relayPoolIdDraft,
        relayNodeIdDraft: modal.relayNodeIdDraft,
        relayManualUrlDraft: modal.relayManualUrlDraft,
        relayBypassTunDraft: modal.relayBypassTunDraft,
        relaySavedMsg: modal.relaySavedMsg,
      };
      render();
    });

    document.querySelectorAll<HTMLButtonElement>("[data-pool-source-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (modal.kind !== "proxy-pool" || modal.saving || modal.testing || modal.subFetching) {
          return;
        }
        const tab = btn.dataset.poolSourceTab === "manual" ? "manual" : "sub";
        if (modal.sourceTab === tab) return;
        modal.sourceTab = tab;
        modal.error = undefined;
        render();
      });
    });

    document.querySelector<HTMLInputElement>("#pool-sub-url-input")?.addEventListener("input", (ev) => {
      if (modal.kind === "proxy-pool") {
        modal.subUrlDraft = (ev.currentTarget as HTMLInputElement).value;
        modal.subError = undefined;
        modal.error = undefined;
      }
    });
    document.querySelector<HTMLInputElement>("#pool-sub-filter-input")?.addEventListener("input", (ev) => {
      if (modal.kind !== "proxy-pool") return;
      modal.subFilterDraft = (ev.currentTarget as HTMLInputElement).value;
      render();
    });
    document.querySelector("#pool-sub-fetch-btn")?.addEventListener("click", async () => {
      const cur = modal;
      if (cur.kind !== "proxy-pool" || cur.subFetching || cur.saving || cur.testing) return;
      const source = cur.subUrlDraft.trim();
      if (!source) {
        cur.subError = t("请先输入订阅链接或分享节点内容");
        render();
        return;
      }
      cur.subFetching = true;
      cur.subError = undefined;
      cur.error = undefined;
      render();
      try {
        const fetched = await invoke<SubscriptionNode[]>("fetch_subscription_nodes", { source });
        const terms = cur.subFilterDraft
          .split(/[|,，\s]+/)
          .map((s) => s.trim().toLowerCase())
          .filter(Boolean);
        const mapped = fetched.map((n, idx) => ({
          ...n,
          enabled:
            terms.length > 0
              ? terms.some((t) => n.name.toLowerCase().includes(t))
              : idx < 40,
        }));
        if (modal === cur) {
          cur.subNodes = mapped;
          cur.subTestMap = undefined;
        }
      } catch (err) {
        if (modal === cur) cur.subError = String(err);
      } finally {
        if (modal === cur) {
          cur.subFetching = false;
          render();
        }
      }
    });
    document.querySelector("#pool-sub-select-matched-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      const terms = modal.subFilterDraft
        .split(/[|,，\s]+/)
        .map((s) => s.trim().toLowerCase())
        .filter(Boolean);
      modal.subNodes = modal.subNodes.map((n) => ({
        ...n,
        enabled:
          terms.length === 0 || terms.some((t) => n.name.toLowerCase().includes(t)),
      }));
      render();
    });
    document.querySelector("#pool-sub-select-all-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      modal.subNodes = modal.subNodes.map((n) => ({ ...n, enabled: true }));
      render();
    });
    document.querySelector("#pool-sub-clear-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      modal.subNodes = modal.subNodes.map((n) => ({ ...n, enabled: false }));
      render();
    });
    document.querySelector("#pool-sub-keep-ok-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      const map = modal.subTestMap ?? {};
      modal.subNodes = modal.subNodes.map((n) => ({
        ...n,
        enabled: Boolean(map[n.id]?.ok),
      }));
      render();
    });
    document.querySelector("#pool-sub-sort-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      const map = modal.subTestMap ?? {};
      const rank = (n: SubscriptionNode) => {
        const r = map[n.id];
        if (!r) return Number.MAX_SAFE_INTEGER;
        if (!r.ok) return Number.MAX_SAFE_INTEGER - 1;
        return r.latencyMs;
      };
      modal.subNodes = [...modal.subNodes].sort((a, b) => rank(a) - rank(b));
      render();
    });
    document.querySelectorAll<HTMLInputElement>("[data-sub-node-id]").forEach((cb) => {
      cb.addEventListener("change", () => {
        if (modal.kind !== "proxy-pool") return;
        const nid = cb.dataset.subNodeId;
        const node = modal.subNodes.find((n) => n.id === nid);
        if (node) {
          node.enabled = cb.checked;
        }
        render();
      });
    });

    document.querySelector<HTMLInputElement>("#pool-name-input")?.addEventListener("input", (e) => {
      if (modal.kind === "proxy-pool") {
        modal.nameDraft = (e.currentTarget as HTMLInputElement).value;
      }
    });
    document.querySelector<HTMLTextAreaElement>("#pool-proxies-input")?.addEventListener("input", (e) => {
      if (modal.kind === "proxy-pool") {
        modal.proxiesDraft = (e.currentTarget as HTMLTextAreaElement).value;
        modal.testResults = undefined;
        const cntEl = document.querySelector("#pool-manual-count");
        if (cntEl) {
          const cnt = modal.proxiesDraft
            .split(/\r?\n/)
            .map((s) => s.trim())
            .filter((s) => s && !s.startsWith("#")).length;
          cntEl.textContent = `(${cnt})`;
        }
      }
    });
    document.querySelector<HTMLInputElement>("#pool-timezone-input")?.addEventListener("input", (e) => {
      if (modal.kind === "proxy-pool") {
        modal.timezoneDraft = (e.currentTarget as HTMLInputElement).value;
      }
    });
    document
      .querySelector<HTMLInputElement>("#pool-bypass-tun-checkbox")
      ?.addEventListener("change", (e) => {
        if (modal.kind === "proxy-pool") {
          modal.bypassTunDraft = (e.currentTarget as HTMLInputElement).checked;
        }
      });
    document.querySelectorAll<HTMLButtonElement>("[data-pool-timezone-preset]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (modal.kind !== "proxy-pool") return;
        modal.timezoneDraft = btn.dataset.poolTimezonePreset ?? "";
        render();
      });
    });

    document.querySelector("#pool-select-all-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      modal.selectedAccounts = state.accounts.map((a) => ({
        providerId: a.providerId,
        uuid: a.uuid,
      }));
      render();
    });
    document.querySelector("#pool-select-unassigned-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      modal.selectedAccounts = state.accounts
        .filter((a) => !a.proxyPoolId && !a.proxyUrl)
        .map((a) => ({ providerId: a.providerId, uuid: a.uuid }));
      render();
    });
    document.querySelector("#pool-clear-select-btn")?.addEventListener("click", () => {
      if (modal.kind !== "proxy-pool") return;
      modal.selectedAccounts = [];
      render();
    });

    document.querySelectorAll<HTMLInputElement>("[data-pool-account-uuid]").forEach((cb) => {
      cb.addEventListener("change", () => {
        if (modal.kind !== "proxy-pool") return;
        const uuid = cb.dataset.poolAccountUuid ?? "";
        const pid = (cb.dataset.poolAccountProvider as ProviderId) || provider.id;
        const key: AccountKey = { providerId: pid, uuid };
        if (cb.checked) {
          if (!modal.selectedAccounts.some((k) => k.providerId === key.providerId && k.uuid === key.uuid)) {
            modal.selectedAccounts = [...modal.selectedAccounts, key];
          }
        } else {
          modal.selectedAccounts = modal.selectedAccounts.filter(
            (k) => !(k.providerId === key.providerId && k.uuid === key.uuid)
          );
        }
        render();
      });
    });

    document.querySelector("#pool-test-btn")?.addEventListener("click", async () => {
      const cur = modal;
      if (cur.kind !== "proxy-pool" || cur.testing || cur.subFetching) return;
      const targetTab: "sub" | "manual" = isMobilePlatform(state.platform) ? "manual" : cur.sourceTab;
      if (targetTab === "sub") {
        if (!cur.subNodes.some((n) => n.enabled)) {
          cur.subError = t("请先勾选至少 1 个订阅节点");
          render();
          return;
        }
      } else {
        const lines = cur.proxiesDraft
          .split(/\r?\n/)
          .map((s) => s.trim())
          .filter((s) => s && !s.startsWith("#"));
        if (lines.length === 0) {
          cur.error = t("请先输入至少一条代理地址");
          render();
          return;
        }
      }
      const targetProviderId = resolveProxyPoolTestProviderId(
        cur.selectedAccounts,
        provider.id,
        targetTab === "sub",
        state.providers
      );
      cur.testing = true;
      cur.error = undefined;
      if (targetTab === "sub") {
        cur.subError = undefined;
      }
      render();
      try {
        if (targetTab === "sub") {
          const res = await invoke<ProxyPoolNodeTestResult[]>("test_proxy_pool", {
            providerId: targetProviderId,
            rawProxies: [],
            subscriptionNodes: cur.subNodes,
            bypassTun: cur.bypassTunDraft,
          });
          if (modal === cur) {
            const nextMap: Record<string, ProxyPoolSubLatency> = {};
            for (const r of res) {
              if (r.nodeId) {
                nextMap[r.nodeId] = {
                  ok: r.ok,
                  latencyMs: r.latencyMs,
                  message: r.message,
                };
              }
            }
            cur.subTestMap = nextMap;
          }
        } else {
          const lines = cur.proxiesDraft.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
          const res = await invoke<ProxyPoolNodeTestResult[]>("test_proxy_pool", {
            providerId: targetProviderId,
            rawProxies: lines,
            subscriptionNodes: null,
            bypassTun: cur.bypassTunDraft,
          });
          if (modal === cur) {
            cur.testResults = res;
          }
        }
      } catch (err) {
        if (modal === cur) {
          if (targetTab === "sub") {
            cur.subError = String(err);
          } else {
            cur.error = String(err);
          }
        }
      } finally {
        if (modal === cur) {
          cur.testing = false;
          render();
        }
      }
    });

    document.querySelector("#pool-delete-btn")?.addEventListener("click", async () => {
      if (modal.kind !== "proxy-pool" || !modal.poolId || modal.saving) return;
      modal.saving = true;
      render();
      const ok = await callCommand("delete_proxy_pool", { poolId: modal.poolId });
      if (ok) {
        await setModal({ kind: "none" });
      } else if (modal.kind === "proxy-pool") {
        modal.saving = false;
        render();
      }
    });
  }

  const handleSmartSwitchProvider = async (targetPid: ProviderId) => {
    if (modal.kind !== "none" || state.conflicts.length > 0) return;
    const candidates = state.accounts.filter((a) => a.providerId === targetPid);
    if (candidates.length === 0) return;
    const ranked = [...candidates]
      .filter((a) => scoreAccountAvailability(a, findAccountPageError(state, a)).available)
      .sort((a, b) => compareAccountAvailability(a, b, state));
    const best = ranked[0];
    if (!best) {
      if (snapshot) {
        snapshot = { ...snapshot, notice: t("暂无可用在线账号，请先登录或等待同步") };
        rerenderPreservingScroll();
      }
      return;
    }
    if (isSameKey(state.activeAccount, best)) {
      if (snapshot) {
        snapshot = {
          ...snapshot,
          notice: t("当前账号已是可用余量最多的账号"),
        };
        rerenderPreservingScroll();
      }
      return;
    }
    const alreadyWarm = state.warmAccounts.some(
      (k) => k.providerId === best.providerId && k.uuid === best.uuid
    );
    await callCommand(
      "switch_account",
      { providerId: best.providerId, uuid: best.uuid },
      alreadyWarm ? null : { providerId: best.providerId, uuid: best.uuid }
    );
  };

  document.querySelector("#smart-switch-btn")?.addEventListener("click", async () => {
    await handleSmartSwitchProvider(provider.id);
  });

  document.querySelectorAll<HTMLElement>("[data-smart-switch-provider]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const targetPid = (btn.dataset.smartSwitchProvider as ProviderId) || provider.id;
      await handleSmartSwitchProvider(targetPid);
    });
  });

  document.querySelector("#sort-quota-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "none" || state.conflicts.length > 0) return;
    const candidates = state.accounts.filter((a) => a.providerId === provider.id);
    if (candidates.length <= 1) return;
    const sorted = [...candidates].sort((a, b) => compareAccountAvailability(a, b, state));
    const orderedUuids = sorted.map((a) => a.uuid);
    const changed = orderedUuids.some((u, idx) => u !== candidates[idx].uuid);
    if (!changed) {
      if (snapshot) {
        snapshot = {
          ...snapshot,
          notice: t("当前已是按可用余量降序排列"),
        };
        rerenderPreservingScroll();
      }
      return;
    }
    await callCommand("reorder_accounts", {
      providerId: provider.id,
      orderedUuids,
    });
  });

  const openOfficial = async () => {
    await callCommand("open_official_site", { providerId: provider.id });
  };
  document.querySelector("#open-site-btn")?.addEventListener("click", openOfficial);
  document.querySelector("#stage-open-site-btn")?.addEventListener("click", openOfficial);

  document.querySelector("#sync-all-btn")?.addEventListener("click", async () => {
    const btn = document.querySelector("#sync-all-btn");
    btn?.classList.add("spinning");
    try {
      await callCommand("trigger_quota_sync");
    } finally {
      setTimeout(() => btn?.classList.remove("spinning"), 650);
    }
  });

  const openAddModal = async () => {
    await setModal({ kind: "add", providerId: provider.id, draft: "", proxyDraft: "", proxyViaRelayDraft: false, proxyPoolIdDraft: "", proxyPoolNodeIdDraft: "", timezoneDraft: "", cookieDraft: "" });
  };
  document.querySelector("#add-account-btn")?.addEventListener("click", openAddModal);
  document.querySelector("#stage-add-btn")?.addEventListener("click", openAddModal);

  const cueAuthModal = modal.kind === "cue-auth" ? modal : null;
  const activeDirectTarget = (() => {
    if (cueAuthModal) {
      const pid = cueAuthModal.providerId ?? "cue";
      if (pid === "api" || pid === "cli") {
        const ext = (state.externalAgents ?? []).find((e) => e.id === cueAuthModal.uuid);
        return ext
          ? {
              providerId: pid as ProviderId,
              uuid: ext.id,
              displayName: ext.name,
              isExternal: true,
              externalAgent: ext,
            }
          : null;
      }
      const acc = state.accounts.find((a) => a.providerId === pid && a.uuid === cueAuthModal.uuid);
      return acc
        ? {
            providerId: acc.providerId,
            uuid: acc.uuid,
            displayName: displayAccountAlias(acc.alias),
            isExternal: false,
            account: acc,
          }
        : null;
    }
    if (!state.activeAccount) return null;
    if (state.activeAccount.providerId === "api" || state.activeAccount.providerId === "cli") {
      const ext = (state.externalAgents ?? []).find((e) => e.id === state.activeAccount?.uuid);
      return ext
        ? {
            providerId: state.activeAccount.providerId,
            uuid: ext.id,
            displayName: ext.name,
            isExternal: true,
            externalAgent: ext,
          }
        : null;
    }
    const candidate = state.accounts.find(
      (a) =>
        a.providerId === state.activeAccount?.providerId &&
        a.uuid === state.activeAccount?.uuid
    );
    if (!candidate) return null;
    if (candidate.providerId === "cue" || candidate.providerId === "xiaodou" || usesNativeDirectStage(candidate)) {
      return {
        providerId: candidate.providerId,
        uuid: candidate.uuid,
        displayName: candidate.alias,
        isExternal: false,
        account: candidate,
      };
    }
    return null;
  })();

  if (activeDirectTarget) {
    const activeCueUuid = activeDirectTarget.uuid;
    const activeDirectPid = activeDirectTarget.providerId;
    const activeDraftKey = `${activeDirectPid}:${activeCueUuid}`;
    const runCueStageAction = async (fn: () => Promise<void>) => {
      if (cueStageBusy) return;
      cueStageBusy = true;
      cueStageError = "";
      rerenderPreservingScroll();
      try {
        await fn();
      } catch (err) {
        cueStageError = String(err);
      } finally {
        cueStageBusy = false;
        rerenderPreservingScroll();
      }
    };

    document.querySelector("#direct-search-toggle-btn")?.addEventListener("click", () => {
      directSearchOpen = !directSearchOpen;
      if (!directSearchOpen) {
        directSearchQuery = "";
      }
      rerenderPreservingScroll();
      if (directSearchOpen) {
        document.querySelector<HTMLInputElement>("#direct-search-input")?.focus();
      }
    });
    document.querySelector<HTMLInputElement>("#direct-search-input")?.addEventListener("input", (ev) => {
      directSearchQuery = (ev.currentTarget as HTMLInputElement).value;
      rerenderPreservingScroll();
    });
    document.querySelector("#direct-search-clear-btn")?.addEventListener("click", () => {
      directSearchOpen = false;
      directSearchQuery = "";
      rerenderPreservingScroll();
    });
    document.querySelector("#direct-export-md-btn")?.addEventListener("click", () => {
      const chat = (state.cueDirectChats ?? []).find(
        (c) => (c.providerId ?? "cue") === activeDirectPid && c.accountUuid === activeCueUuid
      );
      if (!chat || chat.messages.length === 0) return;
      void exportConversationMarkdown(
        t("{0}-对话记录.md", activeDirectTarget.displayName),
        t("{0} 单聊记录", activeDirectTarget.displayName),
        chat.messages,
        (err) => {
          cueStageError = err;
          rerenderPreservingScroll();
        }
      );
    });
    document.querySelectorAll<HTMLButtonElement>("[data-copy-direct-msg-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const mid = btn.dataset.copyDirectMsgId;
        const chat = (state.cueDirectChats ?? []).find(
          (c) => (c.providerId ?? "cue") === activeDirectPid && c.accountUuid === activeCueUuid
        );
        const msg = chat?.messages.find((m) => m.id === mid);
        if (msg?.content) {
          void copyTextWithFlash(msg.content, btn);
        }
      });
    });
    document.querySelector("#ext-direct-edit-btn")?.addEventListener("click", async () => {
      if (activeDirectTarget.externalAgent) {
        await openExternalAgentsModal(activeDirectTarget.externalAgent);
      }
    });

    const readFileBase64 = (file: File): Promise<{ dataUrl: string; base64: string }> =>
      new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => {
          const dataUrl = typeof reader.result === "string" ? reader.result : "";
          const comma = dataUrl.indexOf(",");
          resolve({
            dataUrl,
            base64: comma >= 0 ? dataUrl.slice(comma + 1) : "",
          });
        };
        reader.onerror = () => reject(reader.error ?? new Error("read_failed"));
        reader.readAsDataURL(file);
      });

    const appendDirectFiles = async (files: FileList | File[] | null) => {
      if (!files || files.length === 0) return;
      const canBinary = activeDirectPid === "hark" || activeDirectPid === "muse";
      const maxSize = canBinary ? 8 * 1024 * 1024 : 60 * 1024;
      const current = directAttachedFiles[activeDraftKey] ?? [];
      for (const file of Array.from(files)) {
        if (current.length >= 3) {
          cueStageError = t("单次最多附加 3 个文件");
          break;
        }
        if (file.size > maxSize) {
          cueStageError = t("文件「{0}」超过 {1} 限制", file.name, canBinary ? "8MB" : "60KB");
          continue;
        }
        const mime = (file.type || "application/octet-stream").trim();
        const isImg = mime.startsWith("image/");
        try {
          if (isImg && canBinary) {
            const { dataUrl, base64 } = await readFileBase64(file);
            current.push({
              name: file.name || `image-${Date.now()}.png`,
              mimeType: mime,
              size: file.size,
              isBinary: true,
              dataBase64: base64,
              previewDataUrl: file.size <= 4 * 1024 * 1024 ? dataUrl : undefined,
            });
            continue;
          }
          if (file.size <= 60 * 1024 && !isImg) {
            const text = await file.text();
            if (!text.includes("\u0000")) {
              current.push({
                name: file.name,
                mimeType: mime,
                size: file.size,
                isBinary: false,
                textContent: text,
              });
              continue;
            }
          }
          if (!canBinary) {
            cueStageError = t("「{0}」为二进制文件，当前仅支持代码/文本附件", file.name);
            continue;
          }
          const { base64 } = await readFileBase64(file);
          current.push({
            name: file.name || `file-${Date.now()}.bin`,
            mimeType: mime,
            size: file.size,
            isBinary: true,
            dataBase64: base64,
          });
        } catch {
          cueStageError = t("读取文件「{0}」失败", file.name);
        }
      }
      directAttachedFiles[activeDraftKey] = current;
      rerenderPreservingScroll();
    };
    document.querySelector("#direct-attach-btn")?.addEventListener("click", () => {
      document.querySelector<HTMLInputElement>("#direct-file-input")?.click();
    });
    document.querySelector<HTMLInputElement>("#direct-file-input")?.addEventListener("change", (ev) => {
      const input = ev.currentTarget as HTMLInputElement;
      void appendDirectFiles(input.files);
      input.value = "";
    });
    document.querySelectorAll<HTMLButtonElement>("[data-remove-attach-idx]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const idx = Number(btn.dataset.removeAttachIdx ?? "-1");
        const arr = directAttachedFiles[activeDraftKey] ?? [];
        if (idx >= 0 && idx < arr.length) {
          arr.splice(idx, 1);
          directAttachedFiles[activeDraftKey] = arr;
          rerenderPreservingScroll();
        }
      });
    });

    document.querySelector("#cue-browser-login-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("start_cue_browser_login", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#cue-open-ext-btn")?.addEventListener("click", async () => {
      try {
        await invoke<void>("open_external_url", {
          url: "https://cue.im/login",
        });
      } catch (err) {
        cueStageError = String(err);
        rerenderPreservingScroll();
      }
    });

    const cueTokenInput = document.querySelector<HTMLTextAreaElement>("#cue-token-input");
    cueTokenInput?.addEventListener("input", () => {
      cueTokenDraft = cueTokenInput.value;
      cueStageError = "";
    });

    document.querySelector("#cue-import-token-btn")?.addEventListener("click", () => {
      const raw = cueTokenDraft.trim();
      if (!raw) {
        cueStageError = t("请先粘贴 Cue Token、回调链接或 Cookie");
        rerenderPreservingScroll();
        return;
      }
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("import_cue_token_or_cookies", {
          uuid: activeCueUuid,
          rawInput: raw,
        });
        cueTokenDraft = "";
        cueShowTokenPaste = false;
      });
    });

    document.querySelector("#cue-toggle-paste-btn")?.addEventListener("click", () => {
      cueShowTokenPaste = !cueShowTokenPaste;
      cueStageError = "";
      rerenderPreservingScroll();
    });

    document.querySelector("#cue-refresh-status-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        if (activeDirectPid === "cue") {
          snapshot = await invoke<ManagerSnapshot>("refresh_cue_account_status", {
            uuid: activeCueUuid,
          });
        } else {
          snapshot = await invoke<ManagerSnapshot>("reload_account", {
            providerId: activeDirectPid,
            uuid: activeCueUuid,
          });
        }
      });
    });

    const switchBackToWebView = async () => {
      if (modal.kind === "cue-auth") {
        await setModal({ kind: "none" });
      }
      await runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("set_account_lightweight_chat", {
          providerId: activeDirectPid,
          uuid: activeCueUuid,
          enabled: false,
        });
      });
    };

    document.querySelector("#direct-switch-webview-btn")?.addEventListener("click", () => {
      void switchBackToWebView();
    });
    document.querySelectorAll<HTMLButtonElement>(".direct-switch-webview-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        void switchBackToWebView();
      });
    });

    const cancelDirectMsg = (msgId: string) => {
      if (!msgId) return;
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("cancel_direct_message", {
          providerId: activeDirectPid,
          uuid: activeCueUuid,
          msgId,
        });
      });
    };
    document.querySelector("#cue-direct-stop-btn")?.addEventListener("click", (ev) => {
      const msgId = (ev.currentTarget as HTMLButtonElement).dataset.stopMsgId ?? "";
      cancelDirectMsg(msgId);
    });
    document.querySelectorAll<HTMLButtonElement>("[data-direct-cancel-msg-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        cancelDirectMsg(btn.dataset.directCancelMsgId ?? "");
      });
    });
    document.querySelectorAll<HTMLButtonElement>("[data-direct-retry-msg-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const msgId = btn.dataset.directRetryMsgId ?? "";
        if (!msgId) return;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("retry_direct_message", {
            providerId: activeDirectPid,
            uuid: activeCueUuid,
            msgId,
          });
        });
      });
    });
    document.querySelectorAll<HTMLButtonElement>("[data-approve-msg-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const msgId = btn.dataset.approveMsgId ?? "";
        const decision = btn.dataset.approveDecision ?? "";
        if (!msgId || !decision) return;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("resolve_direct_approval", {
            providerId: activeDirectPid,
            uuid: activeCueUuid,
            msgId,
            decision,
          });
        });
      });
    });

    document.querySelector("#cue-goto-group-btn")?.addEventListener("click", async () => {
      if (modal.kind === "cue-auth") {
        await setModal({ kind: "none" });
      }
      if (isMobilePlatform(state.platform)) {
        mobileTab = "messages";
        mobileGroupListOpen = true;
      }
      viewMode = "groups";
      rerenderPreservingScroll();
    });

    document.querySelector("#cue-cancel-waiting-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("cancel_cue_browser_waiting", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#cue-toggle-paste-btn-close")?.addEventListener("click", () => {
      cueShowTokenPaste = false;
      cueStageError = "";
      rerenderPreservingScroll();
    });

    document.querySelector("#cue-logout-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("logout_cue_account", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#cue-sync-agents-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("sync_cue_agents", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#cue-toggle-role-form-btn")?.addEventListener("click", () => {
      cueRoleComposerOpen = !cueRoleComposerOpen;
      cueStageError = "";
      rerenderPreservingScroll();
    });

    document.querySelector("#cue-role-cancel-btn")?.addEventListener("click", () => {
      cueRoleComposerOpen = false;
      cueRoleNameDraft = "";
      cueRoleSessionDraft = "";
      cueRolePromptDraft = "";
      rerenderPreservingScroll();
    });

    document.querySelector<HTMLInputElement>("#cue-role-name-input")?.addEventListener("input", (ev) => {
      cueRoleNameDraft = (ev.currentTarget as HTMLInputElement).value;
    });
    document.querySelector<HTMLSelectElement>("#cue-role-session-select")?.addEventListener("change", (ev) => {
      cueRoleSessionDraft = (ev.currentTarget as HTMLSelectElement).value;
    });
    document.querySelector<HTMLTextAreaElement>("#cue-role-prompt-input")?.addEventListener("input", (ev) => {
      cueRolePromptDraft = (ev.currentTarget as HTMLTextAreaElement).value;
    });

    document.querySelector("#cue-role-save-btn")?.addEventListener("click", () => {
      const roleName = cueRoleNameDraft.trim();
      if (!roleName) {
        cueStageError = t("角色名称不能为空");
        rerenderPreservingScroll();
        return;
      }
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("save_cue_custom_role", {
          uuid: activeCueUuid,
          roleId: null,
          name: roleName,
          sessionUid: cueRoleSessionDraft.trim() || null,
          rolePrompt: cueRolePromptDraft.trim() || null,
        });
        cueRoleComposerOpen = false;
        cueRoleNameDraft = "";
        cueRoleSessionDraft = "";
        cueRolePromptDraft = "";
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-select-cue-agent]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const agentUid = btn.dataset.selectCueAgent;
        if (!agentUid) return;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("select_cue_agent", {
            uuid: activeCueUuid,
            agentUid,
          });
        });
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-delete-cue-role]").forEach((btn) => {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        const roleId = btn.dataset.deleteCueRole;
        if (!roleId) return;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("delete_cue_custom_role", {
            uuid: activeCueUuid,
            roleId,
          });
        });
      });
    });

    document.querySelector("#xiaodou-logout-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        clearXiaodouAuthDrafts();
        snapshot = await invoke<ManagerSnapshot>("logout_xiaodou_account", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelectorAll<HTMLButtonElement>("[data-xiaodou-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const tab = btn.dataset.xiaodouTab as "sms" | "qr" | "cookie" | undefined;
        if (!tab || xiaodou登录Tab === tab) return;
        xiaodou登录Tab = tab;
        cueStageError = "";
        rerenderPreservingScroll();
      });
    });

    document.querySelector("#xiaodou-sso-login-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("open_xiaodou_sso_login", {
          uuid: activeCueUuid,
        });
        xiaodouSmsHint = t("已打开小豆官方认证窗口，完成手机号验证码登录后将自动同步");
      });
    });

    document.querySelector("#xiaodou-check-login-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("check_xiaodou_login_status", {
          uuid: activeCueUuid,
        });
        const synced = snapshot.accounts.find(
          (a) => a.providerId === "xiaodou" && a.uuid === activeCueUuid
        );
        if (synced?.authState === "authenticated") {
          clearXiaodouAuthDrafts();
        }
      });
    });

    document.querySelector("#xiaodou-qr-refresh-btn")?.addEventListener("click", () => {
      void loadXiaodouQrCode(activeCueUuid);
    });

    const xdCookieInput = document.querySelector<HTMLTextAreaElement>("#xiaodou-cookie-input");
    xdCookieInput?.addEventListener("input", () => {
      xiaodouCookieDraft = xdCookieInput.value;
      cueStageError = "";
    });

    document.querySelector("#xiaodou-import-cookie-btn")?.addEventListener("click", () => {
      const raw = xiaodouCookieDraft.trim();
      if (!raw) {
        cueStageError = t("请先粘贴包含 sessionid / sid_tt 的 Cookie");
        rerenderPreservingScroll();
        return;
      }
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("import_account_cookies", {
          providerId: "xiaodou",
          uuid: activeCueUuid,
          rawCookies: raw,
        });
        clearXiaodouAuthDrafts();
      });
    });

    document.querySelector("#dot-browser-login-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("start_dot_browser_login", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#dot-cancel-waiting-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("cancel_dot_browser_login", {
          uuid: activeCueUuid,
        });
      });
    });

    document.querySelector("#dot-copy-oauth-url-btn")?.addEventListener("click", async () => {
      const url = snapshot?.dotOauthAuthorizeUrl;
      if (!url) return;
      try {
        await navigator.clipboard.writeText(url);
        if (snapshot) {
          snapshot = { ...snapshot, notice: t("已复制 OpenAI 授权链接，可粘贴到无痕窗口登录") };
          rerenderPreservingScroll();
        }
      } catch (err) {
        cueStageError = String(err);
        rerenderPreservingScroll();
      }
    });

    document.querySelector("#dot-toggle-paste-btn")?.addEventListener("click", () => {
      dotShowManualPaste = !dotShowManualPaste;
      cueStageError = "";
      rerenderPreservingScroll();
    });

    const dotCallbackInput = document.querySelector<HTMLTextAreaElement>("#dot-callback-input");
    dotCallbackInput?.addEventListener("input", () => {
      dotCallbackDraft = dotCallbackInput.value;
      cueStageError = "";
    });

    document.querySelector("#dot-complete-callback-btn")?.addEventListener("click", () => {
      const raw = dotCallbackDraft.trim();
      if (!raw) {
        cueStageError = t("请先粘贴回调 URL 或 OpenAI Access Token");
        rerenderPreservingScroll();
        return;
      }
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("complete_dot_oauth_callback", {
          uuid: activeCueUuid,
          input: raw,
        });
        dotCallbackDraft = "";
        dotShowManualPaste = false;
      });
    });

    document.querySelector("#dot-logout-btn")?.addEventListener("click", () => {
      void runCueStageAction(async () => {
        dotCallbackDraft = "";
        dotShowManualPaste = false;
        snapshot = await invoke<ManagerSnapshot>("logout_dot_account", {
          uuid: activeCueUuid,
        });
      });
    });

    const cueDirectInput = document.querySelector<HTMLTextAreaElement>("#cue-direct-input");
    const submitCueDirect = async () => {
      if (cueDirectSending || document.querySelector("#cue-direct-stop-btn")) return;
      const baseText = (cueDirectDrafts[activeDraftKey] ?? cueDirectInput?.value ?? "").trim();
      const files = directAttachedFiles[activeDraftKey] ?? [];
      if (!baseText && files.length === 0) return;
      const textFiles = files.filter((f) => !f.isBinary && f.textContent != null);
      const binFiles = files.filter((f) => f.isBinary && f.dataBase64);
      const attachBlock = textFiles
        .map((f) => {
          const ext = f.name.includes(".") ? f.name.split(".").pop()?.toLowerCase() ?? "text" : "text";
          return `${t("[附件: {0}]", f.name)}\n\`\`\`${ext}\n${(f.textContent ?? "").trimEnd()}\n\`\`\``;
        })
        .join("\n\n");
      const text = [baseText, attachBlock].filter(Boolean).join("\n\n");
      const uploadAttachments: DirectUploadAttachment[] = binFiles.map((f) => ({
        name: f.name,
        mimeType: f.mimeType,
        dataBase64: f.dataBase64!,
        size: f.size,
      }));
      const directScrollKey = `direct:${activeDirectPid}:${activeCueUuid}`;
      cueDirectSending = true;
      cueStageError = "";
      forceChatScrollBottomKeys.add(directScrollKey);
      rerenderPreservingScroll();
      try {
        snapshot = await invoke<ManagerSnapshot>("send_direct_message", {
          providerId: activeDirectPid,
          uuid: activeCueUuid,
          content: text,
          attachments: uploadAttachments.length > 0 ? uploadAttachments : undefined,
        });
        forceChatScrollBottomKeys.add(directScrollKey);
        cueDirectDrafts[activeDraftKey] = "";
        directAttachedFiles[activeDraftKey] = [];
      } catch (err) {
        cueStageError = String(err);
      } finally {
        cueDirectSending = false;
        rerenderPreservingScroll();
      }
    };

    cueDirectInput?.addEventListener("input", () => {
      cueDirectDrafts[activeDraftKey] = cueDirectInput.value;
    });
    cueDirectInput?.addEventListener("dragover", (e) => {
      e.preventDefault();
    });
    cueDirectInput?.addEventListener("drop", (e) => {
      if (e.dataTransfer?.files?.length) {
        e.preventDefault();
        void appendDirectFiles(e.dataTransfer.files);
      }
    });
    cueDirectInput?.addEventListener("paste", (e) => {
      const cd = e.clipboardData;
      if (!cd) return;
      const pasted: File[] = [];
      if (cd.files?.length) {
        pasted.push(...Array.from(cd.files));
      } else if (cd.items?.length) {
        for (const item of Array.from(cd.items)) {
          if (item.kind === "file") {
            const f = item.getAsFile();
            if (f) pasted.push(f);
          }
        }
      }
      if (pasted.length > 0 && (activeDirectPid === "hark" || activeDirectPid === "muse")) {
        e.preventDefault();
        void appendDirectFiles(pasted);
      }
    });
    const cueSlashCtrl = bindSlashTemplateMenu(
      cueDirectInput,
      document.querySelector<HTMLElement>("#direct-slash-menu"),
      (nextVal) => {
        cueDirectDrafts[activeDraftKey] = nextVal;
      }
    );
    cueDirectInput?.addEventListener("keydown", (e) => {
      if (cueSlashCtrl.handleKeyDown(e)) {
        return;
      }
      // Stack v0.5.17 (c): plain Enter = newline; only Ctrl/Cmd+Enter
      // sends (slash menu above still claims Enter while open).
      if (e.key === "Enter" && !e.isComposing && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        void submitCueDirect();
      }
    });
    document.querySelector("#cue-direct-send-btn")?.addEventListener("click", () => {
      void submitCueDirect();
    });
    document.querySelector("#direct-topics-toggle-btn")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      directTopicsOpen = !directTopicsOpen;
      rerenderPreservingScroll();
    });
    document.querySelector("#direct-topics-close-btn")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      directTopicsOpen = false;
      rerenderPreservingScroll();
    });
    document.querySelectorAll<HTMLElement>("[data-switch-topic-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const topicId = btn.dataset.switchTopicId;
        if (!topicId) return;
        directTopicsOpen = false;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("switch_direct_chat_topic", {
            providerId: activeDirectPid,
            uuid: activeCueUuid,
            topicId,
          });
        });
      });
    });
    document.querySelectorAll<HTMLElement>("[data-delete-topic-id]").forEach((btn) => {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        const topicId = btn.dataset.deleteTopicId;
        if (!topicId) return;
        void runCueStageAction(async () => {
          snapshot = await invoke<ManagerSnapshot>("delete_direct_chat_topic", {
            providerId: activeDirectPid,
            uuid: activeCueUuid,
            topicId,
          });
          if (topicId === "__current__") {
            directTopicsOpen = false;
          }
        });
      });
    });
    document.querySelector("#cue-direct-new-topic-btn")?.addEventListener("click", () => {
      directTopicsOpen = false;
      void runCueStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("clear_direct_chat", {
          providerId: activeDirectPid,
          uuid: activeCueUuid,
        });
      });
    });
  }

  ensureXiaodouQrLifecycle(activeDirectTarget);

  const activeHarkUuid =
    provider.id === "hark" && state.activeAccount?.providerId === "hark"
      ? state.activeAccount.uuid
      : null;

  if (activeHarkUuid) {
    const runHarkStageAction = async (fn: () => Promise<void>) => {
      if (harkStageBusy) return;
      harkStageBusy = true;
      harkStageError = "";
      rerenderPreservingScroll();
      try {
        await fn();
      } catch (err) {
        harkStageError = String(err);
      } finally {
        harkStageBusy = false;
        rerenderPreservingScroll();
      }
    };

    document.querySelector("#hark-reopen-browser-btn")?.addEventListener("click", () => {
      void runHarkStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("reopen_hark_browser_login", {
          uuid: activeHarkUuid,
        });
      });
    });

    document.querySelector("#hark-cancel-waiting-btn")?.addEventListener("click", () => {
      void runHarkStageAction(async () => {
        snapshot = await invoke<ManagerSnapshot>("cancel_hark_browser_waiting", {
          uuid: activeHarkUuid,
        });
      });
    });
  }

  document.querySelector("#dismiss-notice-btn")?.addEventListener("click", () => {
    dismissDesktopNoticeNow();
  });

  const topToastEl = document.querySelector("#wx-top-toast");
  if (topToastEl) {
    topToastEl.addEventListener("mouseenter", () => {
      desktopNoticeHovering = true;
      clearDesktopNoticeTimer();
    });
    topToastEl.addEventListener("mouseleave", () => {
      desktopNoticeHovering = false;
      const cur = snapshot?.notice?.trim();
      if (cur) {
        scheduleDesktopNoticeDismiss(cur);
      }
    });
  }

  const toastEl = document.querySelector("#download-toast");
  if (toastEl) {
    toastEl.addEventListener("mouseenter", () => {
      clearDownloadToastTimer();
    });
    toastEl.addEventListener("mouseleave", () => {
      scheduleDownloadToastDismiss();
    });
  }
  document.querySelector<HTMLButtonElement>("#download-reveal-btn")?.addEventListener("click", async (ev) => {
    const rawId = (ev.currentTarget as HTMLButtonElement).dataset.downloadId;
    const downloadId = rawId ? Number(rawId) : NaN;
    if (!Number.isFinite(downloadId)) return;
    try {
      await invoke<void>("reveal_downloaded_file", { downloadId });
    } catch (err) {
      if (snapshot) {
        snapshot = { ...snapshot, notice: String(err) };
        rerenderPreservingScroll();
      }
    }
  });
  document.querySelector("#download-close-btn")?.addEventListener("click", () => {
    clearDownloadToastTimer();
    downloadToast = null;
    rerenderPreservingScroll();
  });

  document.querySelector("#check-update-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "none") return;
    await setModal({ kind: "update" });
    const stale =
      !updateState.result ||
      (!updateState.result.hasUpdate && Date.now() - updateState.lastCheckedAt > 5 * 60 * 1000);
    if (stale && !updateState.checking && !updateState.installing) {
      await runCheckForUpdates(false);
    }
  });

  document.querySelector("#update-recheck-btn")?.addEventListener("click", async () => {
    await runCheckForUpdates(false);
  });

  // Stack v0.5.13 (P0-2): in-app diagnostic log viewer (Me tab). The
  // lines come from the Rust ring buffer — the [muse-sidechat]
  // history-shape log is invisible on release Android otherwise, so the
  // user can read it here and copy it back to the developer.
  document.querySelector("#diag-log-toggle-btn")?.addEventListener("click", async () => {
    diagLogOpen = !diagLogOpen;
    if (diagLogOpen && diagLogLines === null) {
      diagLogBusy = true;
      rerenderPreservingScroll();
      try {
        diagLogLines = await invoke<string[]>("get_diag_log");
      } catch {
        diagLogLines = [];
      } finally {
        diagLogBusy = false;
        rerenderPreservingScroll();
      }
    } else {
      rerenderPreservingScroll();
    }
  });
  document.querySelector("#diag-log-refresh-btn")?.addEventListener("click", async () => {
    if (diagLogBusy) return;
    diagLogBusy = true;
    rerenderPreservingScroll();
    try {
      diagLogLines = await invoke<string[]>("get_diag_log");
    } catch {
      diagLogLines = [];
    }
    diagLogBusy = false;
    rerenderPreservingScroll();
  });
  document.querySelector("#diag-log-copy-btn")?.addEventListener("click", async (event) => {
    const btn = event.currentTarget as HTMLElement;
    await copyTextWithFlash(diagLogLines ? formatDiagLogLines(diagLogLines) : "", btn);
  });
  // Stack v0.5.27 (V2): download the full log as a .txt file through
  // the native `share_text_file` command (R3) — write to Download,
  // then open the Android share sheet. Success is reported ONLY when
  // the command returns ok; a missing/failed command reports failure
  // with the reason. The old blob + anchor pattern is gone: it never
  // produced a file in the Android webview.
  document.querySelector("#diag-log-download-btn")?.addEventListener("click", async () => {
    if (!diagLogLines?.length) return;
    const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-");
    const fileName = `stack-diag-log-${stamp}.txt`;
    const content = formatDiagLogLines(diagLogLines);
    try {
      const res = await invoke<{ ok: boolean; path?: string | null; message?: string | null }>(
        "share_text_file",
        // Stack v0.5.28 (S4): Tauri 2.12 expects camelCase keys from JS.
        { fileName, content }
      );
      if (snapshot) {
        // Stack v0.5.28 (S6): a failed share must leave a tagged trace.
        if (!res?.ok) {
          logFeatureFailure(
            "share-log",
            `share_text_file ${fileName} ok=false${res?.message ? `: ${res.message}` : ""}`
          );
        }
        snapshot = {
          ...snapshot,
          notice: res?.ok
            ? t("日志已分享")
            : res?.message
              ? `${t("日志分享失败")}：${res.message}`
              : t("日志分享失败"),
        };
        rerenderPreservingScroll();
      }
    } catch (err) {
      // Stack v0.5.28 (S6): InvalidArgs (wrong key casing) used to die
      // here with only a notice — now it also lands in the Diagnosis log.
      logFeatureFailure("share-log", `share_text_file ${fileName} threw: ${String(err)}`);
      if (snapshot) {
        snapshot = { ...snapshot, notice: `${t("日志分享失败")}：${String(err)}` };
        rerenderPreservingScroll();
      }
    }
  });
  // Stack v0.5.26 (W4/B8): text filter — updates the <pre> in place
  // (no re-render, so the input keeps focus); the same filter is
  // applied by diagLogVisibleText() on the next full render.
  document.querySelector("#diag-log-filter-input")?.addEventListener("input", (event) => {
    diagLogFilter = (event.currentTarget as HTMLInputElement).value;
    const pre = document.querySelector(".diag-log-pre");
    if (pre) pre.textContent = diagLogVisibleText();
  });
  document.querySelector("#diag-log-expand-btn")?.addEventListener("click", () => {
    diagLogExpanded = !diagLogExpanded;
    rerenderPreservingScroll();
  });
  document.querySelector("#diag-log-clear-btn")?.addEventListener("click", async () => {
    try {
      await invoke("clear_diag_log");
    } catch {
      // best-effort: the viewer is a diagnostic aid, not a core flow
    }
    diagLogLines = [];
    rerenderPreservingScroll();
  });

  // Stack v0.5.27 (V9): A3 recover/discard choices in the Me tab.
  // Each choice clears the load-failed guard (see resolveStoreLoadFailed).
  document.querySelector("#store-recover-btn")?.addEventListener("click", async () => {
    await resolveStoreLoadFailed("recover");
  });
  document.querySelector("#store-discard-btn")?.addEventListener("click", async () => {
    await resolveStoreLoadFailed("discard");
  });

  document.querySelector("#update-install-btn")?.addEventListener("click", async () => {
    await runDownloadAndInstall();
  });

  document.querySelector("#update-open-page-btn")?.addEventListener("click", async () => {
    const pageUrl = updateState.result?.releasePageUrl;
    if (!pageUrl) return;
    try {
      await invoke("open_external_url", { url: pageUrl });
    } catch (err) {
      updateState.error = String(err);
      rerenderPreservingScroll();
    }
  });

  // --- Add-account wizard (Stack v0.5.4) ---
  document.querySelector("#share-pick-cancel-btn")?.addEventListener("click", async () => {
    await setModal({ kind: "none" });
  });
  document.querySelectorAll<HTMLElement>("[data-share-group-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "share-pick" || modal.busy) return;
      const gid = btn.dataset.shareGroupId;
      if (!gid) return;
      const text = modal.text;
      groupDrafts[gid] = groupDrafts[gid] ? `${groupDrafts[gid]}\n${text}` : text;
      await setModal({ kind: "none" });
      viewMode = "groups";
      mobileGroupListOpen = false;
      await callCommand("select_group_chat", { groupId: gid });
    });
  });
  document.querySelectorAll<HTMLElement>("[data-share-account-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "share-pick" || modal.busy) return;
      const pid = btn.dataset.shareAccountProvider;
      const uuid = btn.dataset.shareAccountUuid;
      if (!pid || !uuid) return;
      const text = modal.text;
      modal.busy = true;
      render();
      let copied = false;
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        copied = false;
      }
      if (!copied) {
        if (modal.kind === "share-pick") {
          modal.busy = false;
          modal.error = t("复制失败，请长按上方文本手动复制。");
          render();
        }
        return;
      }
      await setModal({ kind: "none" });
      await openAccountSession(pid as ProviderId, uuid);
    });
  });

  // --- Me reminders (Stack v0.5.4): session / token / backup ---
  document.querySelectorAll<HTMLElement>("[data-reminder-action]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const action = btn.dataset.reminderAction;
      const uuid = btn.dataset.reminderUuid;
      if (action === "session") {
        const pid = btn.dataset.reminderProvider;
        if (!pid || !uuid) return;
        markReminderShown(`stack_reminder_session_${uuid}`, reminderTodayKey());
        await openAccountSession(pid as ProviderId, uuid);
      } else if (action === "token") {
        if (!uuid) return;
        markReminderShown(`stack_reminder_token_${uuid}`, reminderWeekKey());
        await openDashboardModal();
      } else if (action === "backup") {
        await openSyncModal();
      }
    });
  });
  document.querySelectorAll<HTMLElement>("[data-reminder-dismiss]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const kind = btn.dataset.reminderDismiss;
      const uuid = btn.dataset.reminderUuid;
      if (kind === "session" && uuid) {
        markReminderShown(`stack_reminder_session_${uuid}`, reminderTodayKey());
      } else if (kind === "token" && uuid) {
        markReminderShown(`stack_reminder_token_${uuid}`, reminderWeekKey());
      } else if (kind === "backup") {
        markReminderShown("stack_reminder_backup", reminderTodayKey());
      }
      render();
    });
  });

  document.querySelectorAll<HTMLElement>("[data-wizard-choice]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "wizard" || modal.busy) return;
      modal.choice = btn.dataset.wizardChoice ?? null;
      render();
    });
  });
  document.querySelector<HTMLInputElement>("#wizard-alias")?.addEventListener("input", (ev) => {
    if (modal.kind !== "wizard") return;
    modal.aliasDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector("#wizard-back-btn")?.addEventListener("click", () => {
    if (modal.kind !== "wizard" || modal.busy) return;
    modal.step = 1;
    modal.error = undefined;
    render();
  });
  document.querySelector("#wizard-cancel-btn")?.addEventListener("click", async () => {
    await setModal({ kind: "none" });
  });
  document.querySelector("#wizard-done-btn")?.addEventListener("click", async () => {
    await setModal({ kind: "none" });
  });
  document.querySelector("#wizard-open-login-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "wizard") return;
    const pid = modal.addedProviderId;
    const uuid = modal.addedUuid;
    await setModal({ kind: "none" });
    if (pid && uuid) {
      await openAccountSession(pid as ProviderId, uuid);
    }
  });
  document.querySelector("#wizard-next-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "wizard" || modal.busy) return;
    if (modal.step === 1) {
      if (!modal.choice) return;
      modal.step = 2;
      modal.error = undefined;
      render();
      return;
    }
    const choice = wizardChoiceById(state, modal.choice);
    if (!choice) return;
    if (choice.kind === "api") {
      await openExternalAgentsModal();
      return;
    }
    if (choice.kind === "custom") {
      await setModal({
        kind: "custom-provider",
        nameDraft: "",
        shortNameDraft: "",
        entryUrlDraft: "",
        allowedHostsDraft: "",
      });
      return;
    }
    modal.busy = true;
    modal.error = undefined;
    render();
    try {
      const before = new Set(state.accounts.map((a) => a.uuid));
      const snap = await invoke<ManagerSnapshot>("add_account", {
        providerId: choice.id,
        alias: modal.aliasDraft.trim(),
        proxyUrl: "",
        timezone: "",
      });
      syncViewModeFromSnapshot(snap);
      const added = snap.accounts.find((a) => a.providerId === choice.id && !before.has(a.uuid));
      if (modal.kind === "wizard") {
        modal.step = 3;
        modal.addedProviderId = added?.providerId ?? choice.id;
        modal.addedUuid = added?.uuid ?? null;
      }
    } catch (err) {
      if (modal.kind === "wizard") modal.error = String(err);
    } finally {
      if (modal.kind === "wizard") {
        modal.busy = false;
        render();
      }
    }
  });

  document.querySelectorAll<HTMLElement>("[data-resolve-uuid]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const uuid = btn.dataset.resolveUuid;
      const keepProviderId = btn.dataset.resolveProvider;
      if (uuid && keepProviderId) {
        await callCommand("resolve_uuid_conflict", { keepProviderId, uuid });
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-copy-cookie-uuid]").forEach((button) => {
    let feedbackTimer: number | undefined;
    button.addEventListener("click", async (event) => {
      event.stopPropagation();
      const uuid = button.dataset.copyCookieUuid;
      if (!uuid) return;
      const targetPid = resolveElementProviderId(button, provider.id);
      const copyKey = `${targetPid}:${uuid}`;
      if (copyingCookies.has(copyKey)) return;
      copyingCookies.add(copyKey);
      window.clearTimeout(feedbackTimer);
      const isIconBtn = button.classList.contains("copy-cookie-btn");
      const defaultText = button.dataset.origLabel ?? (button.textContent?.trim() || t("复制 Cookie"));
      if (!isIconBtn && !button.dataset.origLabel) {
        button.dataset.origLabel = defaultText;
      }
      button.classList.remove("copied");
      button.dataset.copyLabel = t("复制中…");
      if (!isIconBtn) button.textContent = t("复制中…");
      try {
        await invoke<void>("copy_account_cookie", { providerId: targetPid, uuid });
        button.dataset.copyLabel = t("已复制 Cookie");
        if (!isIconBtn) button.textContent = t("已复制 Cookie");
        button.classList.add("copied");
        feedbackTimer = window.setTimeout(() => {
          button.classList.remove("copied");
          button.dataset.copyLabel = t("复制 Cookie");
          if (!isIconBtn) button.textContent = defaultText;
        }, 1800);
      } catch (err) {
        button.dataset.copyLabel = t("复制 Cookie");
        if (!isIconBtn) button.textContent = defaultText;
        if (snapshot) {
          snapshot = { ...snapshot, notice: String(err) };
          rerenderPreservingScroll();
        }
      } finally {
        copyingCookies.delete(copyKey);
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-reload-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const uuid = btn.dataset.reloadUuid;
      if (!uuid) return;
      const targetPid = resolveElementProviderId(btn, provider.id);
      const isActive =
        snapshot?.activeAccount?.providerId === targetPid &&
        snapshot?.activeAccount?.uuid === uuid;
      const optimistic = isActive ? { providerId: targetPid, uuid } : null;
      await callCommand("reload_account", { providerId: targetPid, uuid }, optimistic);
    });
  });

  document.querySelectorAll<HTMLElement>("[data-relogin-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const uuid = btn.dataset.reloginUuid;
      if (!uuid) return;
      const targetPid = resolveElementProviderId(btn, provider.id);
      await callCommand(
        "clear_account_data",
        { providerId: targetPid, uuid },
        { providerId: targetPid, uuid }
      );
    });
  });

  document.querySelectorAll<HTMLElement>("[data-rename-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const uuid = btn.dataset.renameUuid;
      const targetPid = resolveElementProviderId(btn, provider.id);
      const acc = state.accounts.find((a) => a.providerId === targetPid && a.uuid === uuid);
      if (acc) {
        await setModal({
          kind: "rename",
          account: acc,
          draft: acc.autoAlias ? "" : acc.alias,
          proxyDraft: acc.proxyUrl ?? "",
          proxyViaRelayDraft: Boolean(acc.proxyViaRelay),
          proxyPoolIdDraft: acc.proxyPoolId ?? "",
          proxyPoolNodeIdDraft: acc.proxyPoolNodeId ?? "",
          timezoneDraft: acc.timezone ?? "",
          cookieDraft: "",
          lightweightChat: Boolean(acc.lightweightChat),
        });
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-toggle-lightweight-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const uuid = btn.dataset.toggleLightweightUuid;
      if (!uuid) return;
      const targetPid = resolveElementProviderId(btn, provider.id);
      const enabled = btn.dataset.lightweightEnabled !== "1";
      cueStageError = "";
      await callCommand("set_account_lightweight_chat", {
        providerId: targetPid,
        uuid,
        enabled,
      });
    });
  });

  document.querySelectorAll<HTMLElement>("[data-remove-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const uuid = btn.dataset.removeUuid;
      const targetPid = resolveElementProviderId(btn, provider.id);
      const acc = state.accounts.find((a) => a.providerId === targetPid && a.uuid === uuid);
      if (acc) {
        await setModal({ kind: "remove", account: acc });
      }
    });
  });

  document.querySelectorAll<HTMLElement>(".row-ops").forEach((ops) => {
    ops.addEventListener("click", (ev) => {
      ev.stopPropagation();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-move-uuid]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      if (modal.kind !== "none" || state.conflicts.length > 0) return;
      const uuid = btn.dataset.moveUuid;
      const dir = btn.dataset.moveDir;
      if (!uuid || (dir !== "up" && dir !== "down")) return;
      const ordered = state.accounts
        .filter((a) => a.providerId === provider.id)
        .map((a) => a.uuid);
      const idx = ordered.indexOf(uuid);
      if (idx === -1) return;
      const targetIdx = dir === "up" ? idx - 1 : idx + 1;
      if (targetIdx < 0 || targetIdx >= ordered.length) return;
      [ordered[idx], ordered[targetIdx]] = [ordered[targetIdx], ordered[idx]];
      await callCommand("reorder_accounts", {
        providerId: provider.id,
        orderedUuids: ordered,
      });
    });
  });

  document.querySelectorAll<HTMLElement>("[data-switch-uuid]").forEach((row) => {
    row.addEventListener("dragstart", (ev) => {
      if (
        row.getAttribute("draggable") !== "true" ||
        isMobilePlatform(state.platform) ||
        modal.kind !== "none" ||
        state.conflicts.length > 0 ||
        busy
      ) {
        ev.preventDefault();
        return;
      }
      const uuid = row.dataset.switchUuid;
      if (!uuid) {
        ev.preventDefault();
        return;
      }
      draggingAccountUuid = uuid;
      if (ev.dataTransfer) {
        ev.dataTransfer.effectAllowed = "move";
        ev.dataTransfer.setData("text/plain", uuid);
      }
      requestAnimationFrame(() => row.classList.add("dragging"));
    });

    row.addEventListener("dragover", (ev) => {
      if (!draggingAccountUuid) return;
      const targetUuid = row.dataset.switchUuid;
      if (!targetUuid || targetUuid === draggingAccountUuid) return;
      ev.preventDefault();
      if (ev.dataTransfer) {
        ev.dataTransfer.dropEffect = "move";
      }
      const rect = row.getBoundingClientRect();
      const insertBefore = ev.clientY < rect.top + rect.height / 2;
      row.classList.toggle("drag-over-top", insertBefore);
      row.classList.toggle("drag-over-bottom", !insertBefore);
    });

    row.addEventListener("dragleave", (ev) => {
      if (row.contains(ev.relatedTarget as Node | null)) return;
      row.classList.remove("drag-over-top", "drag-over-bottom");
    });

    row.addEventListener("drop", async (ev) => {
      if (!draggingAccountUuid) return;
      ev.preventDefault();
      ev.stopPropagation();
      const srcUuid = draggingAccountUuid;
      const targetUuid = row.dataset.switchUuid;
      const insertBefore = row.classList.contains("drag-over-top");
      row.classList.remove("drag-over-top", "drag-over-bottom");
      if (!targetUuid || targetUuid === srcUuid) return;
      const ordered = state.accounts
        .filter((a) => a.providerId === provider.id)
        .map((a) => a.uuid);
      const fromIdx = ordered.indexOf(srcUuid);
      if (fromIdx === -1) return;
      ordered.splice(fromIdx, 1);
      const toIdx = ordered.indexOf(targetUuid);
      if (toIdx === -1) return;
      ordered.splice(insertBefore ? toIdx : toIdx + 1, 0, srcUuid);
      draggingAccountUuid = null;
      await callCommand("reorder_accounts", {
        providerId: provider.id,
        orderedUuids: ordered,
      });
    });

    row.addEventListener("dragend", () => {
      draggingAccountUuid = null;
      document
        .querySelectorAll<HTMLElement>(".account-row.dragging, .account-row.drag-over-top, .account-row.drag-over-bottom")
        .forEach((el) => {
          el.classList.remove("dragging", "drag-over-top", "drag-over-bottom");
        });
    });

    row.addEventListener("click", async () => {
      const uuid = row.dataset.switchUuid;
      if (!uuid) return;
      const targetPid = resolveElementProviderId(row, provider.id);
      await openAccountSession(targetPid, uuid);
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-shortcut-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "settings" || modal.saving) return;
      modal.globalShortcut = btn.dataset.shortcutPreset ?? "";
      modal.error = undefined;
      render();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-timezone-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if ((modal.kind !== "add" && modal.kind !== "rename") || modal.saving) return;
      modal.timezoneDraft = btn.dataset.timezonePreset ?? "";
      modal.error = undefined;
      render();
    });
  });

  document.querySelector<HTMLSelectElement>("#modal-proxy-pool-select")?.addEventListener("change", (ev) => {
    if (modal.kind !== "add" && modal.kind !== "rename") return;
    modal.proxyPoolIdDraft = (ev.currentTarget as HTMLSelectElement).value;
    modal.proxyPoolNodeIdDraft = "";
    modal.proxyTestResult = null;
    modal.error = undefined;
    render();
  });

  document.querySelector<HTMLSelectElement>("#modal-proxy-pool-node-select")?.addEventListener("change", (ev) => {
    if (modal.kind !== "add" && modal.kind !== "rename") return;
    modal.proxyPoolNodeIdDraft = (ev.currentTarget as HTMLSelectElement).value;
    modal.proxyTestResult = null;
    modal.error = undefined;
    render();
  });

  document.querySelector<HTMLInputElement>("#modal-proxy-via-relay-toggle")?.addEventListener("change", (ev) => {
    if (modal.kind !== "add" && modal.kind !== "rename") return;
    modal.proxyViaRelayDraft = (ev.currentTarget as HTMLInputElement).checked;
    modal.proxyTestResult = null;
    modal.error = undefined;
    render();
  });

  document.querySelector("#proxy-test-btn")?.addEventListener("click", async () => {
    const currentModal = modal;
    if (currentModal.kind !== "add" && currentModal.kind !== "rename") return;
    if (currentModal.saving || currentModal.proxyTesting) return;
    const pid =
      currentModal.kind === "add" ? currentModal.providerId : currentModal.account.providerId;
    currentModal.proxyTesting = true;
    currentModal.proxyTestResult = null;
    currentModal.error = undefined;
    render();
    try {
      const res = await invoke<ProxyTestResult>("test_account_proxy", {
        providerId: pid,
        proxyUrl: currentModal.proxyDraft.trim(),
        accountUuid: currentModal.kind === "rename" ? currentModal.account.uuid : null,
        proxyPoolId: currentModal.proxyPoolIdDraft.trim() || null,
        proxyPoolNodeId: currentModal.proxyPoolNodeIdDraft.trim() || null,
        proxyViaRelay: Boolean(currentModal.proxyViaRelayDraft),
      });
      if (modal === currentModal) {
        currentModal.proxyTestResult = res;
      }
    } catch (err) {
      if (modal === currentModal) {
        currentModal.error = String(err);
      }
    } finally {
      currentModal.proxyTesting = false;
      if (modal === currentModal) {
        render();
      }
    }
  });

  document.querySelector("#modal-clear-data-btn")?.addEventListener("click", async () => {
    const currentModal = modal;
    if (currentModal.kind !== "rename" || currentModal.saving) return;
    if (!currentModal.confirmClear) {
      currentModal.confirmClear = true;
      render();
      return;
    }
    currentModal.error = undefined;
    currentModal.saving = true;
    render();
    let cleared = false;
    try {
      cleared = await callCommand("clear_account_data", {
        providerId: currentModal.account.providerId,
        uuid: currentModal.account.uuid,
      });
    } finally {
      currentModal.saving = false;
      if (modal === currentModal && !cleared) {
        currentModal.confirmClear = false;
        render();
      }
    }
    if (cleared && modal === currentModal) {
      await setModal({ kind: "none" });
    }
  });

  document.querySelector<HTMLInputElement>("#modal-tray-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.minimizeToTray = (ev.currentTarget as HTMLInputElement).checked;
    }
  });

  document.querySelector<HTMLInputElement>("#modal-auto-approve-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.autoApprove = (ev.currentTarget as HTMLInputElement).checked;
    }
  });

  document.querySelector<HTMLInputElement>("#modal-isolate-proxy-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.isolateSameProxyKeepAlive = (ev.currentTarget as HTMLInputElement).checked;
    }
  });
  document.querySelector<HTMLInputElement>("#modal-protocol-transport-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.enableProtocolTransport = (ev.currentTarget as HTMLInputElement).checked;
    }
  });
  document.querySelector<HTMLInputElement>("#modal-reply-notification-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.replyNotificationEnabled = (ev.currentTarget as HTMLInputElement).checked;
    }
  });
  document.querySelector<HTMLInputElement>("#modal-reply-sound-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.replySoundEnabled = (ev.currentTarget as HTMLInputElement).checked;
      if (modal.replySoundEnabled) ensureNotifyAudioContext();
    }
  });
  document.querySelector<HTMLInputElement>("#modal-reply-sound-volume")?.addEventListener("input", (ev) => {
    if (modal.kind !== "settings") return;
    const val = Math.max(10, Math.min(100, Number((ev.currentTarget as HTMLInputElement).value) || 85));
    modal.replySoundVolume = val;
    const pctEl = document.querySelector("#modal-reply-sound-volume-pct");
    if (pctEl) pctEl.textContent = `${val}%`;
  });
  document.querySelectorAll<HTMLButtonElement>("[data-reply-sound-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "settings" || modal.saving) return;
      const presetId = resolveReplySoundPreset(btn.dataset.replySoundPreset).id;
      modal.replySoundPreset = presetId;
      modal.replySoundCustomName = null;
      modal.replySoundCustomDataUrl = null;
      modal.clearReplySoundCustom = true;
      modal.replySoundEnabled = true;
      modal.error = undefined;
      ensureNotifyAudioContext();
      render();
      playReplyNotificationSound(true, {
        volume: modal.replySoundVolume,
        preset: presetId,
        customDataUrl: null,
      });
    });
  });
  document.querySelector("#modal-preview-sound-btn")?.addEventListener("click", () => {
    if (modal.kind !== "settings") return;
    ensureNotifyAudioContext();
    playReplyNotificationSound(true, {
      volume: modal.replySoundVolume,
      preset: modal.replySoundPreset,
      customDataUrl: modal.replySoundCustomDataUrl,
    });
  });
  document.querySelector("#modal-pick-sound-btn")?.addEventListener("click", () => {
    if (modal.kind !== "settings" || modal.saving) return;
    document.querySelector<HTMLInputElement>("#modal-reply-sound-file")?.click();
  });
  document.querySelector<HTMLInputElement>("#modal-reply-sound-file")?.addEventListener("change", (ev) => {
    const input = ev.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    const currentModal = modal;
    if (!file || currentModal.kind !== "settings") return;
    const isAudioMime = file.type.toLowerCase().startsWith("audio/");
    const hasAudioExt = /\.(mp3|wav|ogg|m4a|aac|flac|webm|opus)$/i.test(file.name);
    if (!isAudioMime && !hasAudioExt) {
      currentModal.error = t("请选择 MP3 / WAV / OGG / M4A 等常见音频文件");
      render();
      return;
    }
    if (file.size > 2 * 1024 * 1024) {
      currentModal.error = t("自定义通知音文件过大，请选择 2MB 以内的音频");
      render();
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (modal !== currentModal) return;
      const result = typeof reader.result === "string" ? reader.result : "";
      const b64Idx = result.indexOf(",");
      if (!result.startsWith("data:") || b64Idx === -1) {
        currentModal.error = t("读取音频文件失败，请重试");
        render();
        return;
      }
      let normalized = result;
      if (!result.startsWith("data:audio/")) {
        const ext = file.name.split(".").pop()?.toLowerCase();
        const mime =
          ext === "wav"
            ? "audio/wav"
            : ext === "ogg" || ext === "opus"
              ? "audio/ogg"
              : ext === "m4a"
                ? "audio/mp4"
                : ext === "flac"
                  ? "audio/flac"
                  : ext === "webm"
                    ? "audio/webm"
                    : "audio/mpeg";
        normalized = `data:${mime};base64,${result.slice(b64Idx + 1)}`;
      }
      currentModal.error = undefined;
      currentModal.replySoundCustomName = file.name;
      currentModal.replySoundCustomDataUrl = normalized;
      currentModal.clearReplySoundCustom = false;
      currentModal.replySoundEnabled = true;
      render();
      playReplyNotificationSound(true, {
        volume: currentModal.replySoundVolume,
        customDataUrl: normalized,
      });
    };
    reader.onerror = () => {
      if (modal !== currentModal) return;
      currentModal.error = t("读取音频文件失败，请重试");
      render();
    };
    reader.readAsDataURL(file);
  });
  document.querySelector("#modal-clear-sound-btn")?.addEventListener("click", () => {
    if (modal.kind !== "settings" || modal.saving) return;
    modal.replySoundCustomName = null;
    modal.replySoundCustomDataUrl = null;
    modal.clearReplySoundCustom = true;
    modal.error = undefined;
    render();
  });
  document.querySelector<HTMLInputElement>("#modal-notify-background-only-checkbox")?.addEventListener("change", (ev) => {
    if (modal.kind === "settings") {
      modal.notifyOnlyWhenBackground = (ev.currentTarget as HTMLInputElement).checked;
    }
  });
  document.querySelector("#modal-test-notify-btn")?.addEventListener("click", async () => {
    const currentModal = modal;
    if (currentModal.kind !== "settings" || currentModal.saving) return;
    currentModal.error = undefined;
    if (currentModal.replySoundEnabled) {
      ensureNotifyAudioContext();
      playReplyNotificationSound(true, {
        volume: currentModal.replySoundVolume,
        preset: currentModal.replySoundPreset,
        customDataUrl: currentModal.replySoundCustomDataUrl,
      });
    }
    try {
      await invoke("test_reply_notification", {
        enablePopup: currentModal.replyNotificationEnabled,
        enableSound: false,
      });
    } catch (err) {
      if (modal === currentModal) {
        currentModal.error = String(err);
        render();
      }
    }
  });
  document.querySelector<HTMLInputElement>("#modal-proto-capture-checkbox")?.addEventListener("change", async (ev) => {
    const enabled = (ev.currentTarget as HTMLInputElement).checked;
    await callCommand("set_protocol_capture_enabled", { enabled });
  });
  document.querySelector("#modal-export-proto-capture-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "settings" || modal.saving) return;
    modal.saving = true;
    modal.error = undefined;
    render();
    try {
      const res = await invoke<{
        filename: string;
        savedPath: string | null;
        appDataPath: string;
        entryCount: number;
        scriptHintCount: number;
      }>("export_protocol_capture");
      if (snapshot) {
        snapshot.notice = t("已导出抓包（{0} 条请求/帧，{1} 条脚本线索）：{2}", res.entryCount, res.scriptHintCount, res.savedPath || res.appDataPath);
      }
      await setModal({ kind: "none" });
    } catch (err) {
      if (modal.kind === "settings") {
        modal.error = String(err);
      }
    } finally {
      if (modal.kind === "settings") {
        modal.saving = false;
        render();
      }
    }
  });

  document.querySelector<HTMLInputElement>("#modal-sync-interval-input")?.addEventListener("input", (ev) => {
    if (modal.kind === "settings") {
      const parsed = Number.parseInt((ev.currentTarget as HTMLInputElement).value, 10);
      modal.silentSyncIntervalMins = Number.isFinite(parsed)
        ? Math.min(120, Math.max(0, parsed))
        : 0;
    }
  });

  document.querySelectorAll<HTMLElement>("[data-sync-interval-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "settings" || modal.saving) return;
      const parsed = Number.parseInt(btn.dataset.syncIntervalPreset ?? "15", 10);
      modal.silentSyncIntervalMins = Number.isFinite(parsed)
        ? Math.min(120, Math.max(0, parsed))
        : 15;
      const input = document.querySelector<HTMLInputElement>("#modal-sync-interval-input");
      if (input) input.value = String(modal.silentSyncIntervalMins);
    });
  });

  document.querySelector<HTMLTextAreaElement>("#modal-cookie-import-input")?.addEventListener("input", (ev) => {
    if (modal.kind === "add" || modal.kind === "rename") {
      modal.cookieDraft = (ev.currentTarget as HTMLTextAreaElement).value;
      if (modal.error) {
        modal.error = undefined;
        document.querySelector("#modal-error-box")?.remove();
      }
    }
  });

  document.querySelector("#modal-import-cookie-btn")?.addEventListener("click", async () => {
    const currentModal = modal;
    if (currentModal.kind !== "rename" || currentModal.saving || currentModal.cookieImporting) return;
    const raw = (currentModal.cookieDraft ?? "").trim();
    if (!raw) {
      currentModal.error = t("请先粘贴要导入的 Cookie 内容");
      render();
      return;
    }
    currentModal.error = undefined;
    currentModal.saving = true;
    currentModal.cookieImporting = true;
    render();
    let imported = false;
    try {
      imported = await callCommand("import_account_cookies", {
        providerId: currentModal.account.providerId,
        uuid: currentModal.account.uuid,
        rawCookies: raw,
      });
    } finally {
      currentModal.saving = false;
      currentModal.cookieImporting = false;
      if (modal === currentModal && !imported) {
        render();
      }
    }
    if (imported && modal === currentModal) {
      await setModal({ kind: "none" });
    }
  });

  document.querySelectorAll<HTMLButtonElement>("[data-toggle-group-member]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group" || modal.saving) return;
      const pid = btn.dataset.memberProvider;
      const uuid = btn.dataset.memberUuid;
      if (!pid || !uuid) return;
      const idx = modal.selectedMembers.findIndex(
        (m) => m.providerId === pid && m.uuid === uuid
      );
      let nowChecked = false;
      if (idx >= 0) {
        modal.selectedMembers.splice(idx, 1);
        nowChecked = false;
      } else {
        if (modal.selectedMembers.length >= 30) {
          modal.error = t("单个群聊最多支持 30 个成员");
          rerenderPreservingScroll();
          return;
        }
        modal.selectedMembers.push({ providerId: pid, uuid });
        nowChecked = true;
      }
      modal.error = undefined;
      btn.classList.toggle("selected", nowChecked);
      const checkBoxEl = btn.querySelector<HTMLElement>(".group-check-box");
      if (checkBoxEl) {
        checkBoxEl.textContent = nowChecked ? "✓" : "";
      }
      const hintEl = document.querySelector<HTMLElement>("#modal-group-hint");
      if (hintEl) {
        const extCount = (state.externalAgents ?? []).length;
        const eligibleCount =
          state.accounts.filter((a) => isAccountGroupEligible(state, a)).length + extCount;
        const ineligibleCount = state.accounts.length + extCount - eligibleCount;
        hintEl.textContent = formatGroupPickerHint(
          eligibleCount,
          ineligibleCount,
          modal.selectedMembers.length,
          true
        );
      }
      const confirmBtn = document.querySelector<HTMLButtonElement>("#modal-confirm-btn");
      if (confirmBtn) {
        confirmBtn.disabled = modal.selectedMembers.length === 0;
      }
      document.querySelector("#modal-error-box")?.remove();
      // Stack v0.5.9 (F-1/F-2): a deselected member loses its roles.
      if (idx >= 0) {
        if (modal.leaderDraft && modal.leaderDraft.providerId === pid && modal.leaderDraft.uuid === uuid) {
          modal.leaderDraft = null;
        }
        modal.summarizersDraft = (modal.summarizersDraft ?? []).filter(
          (s) => !(s.providerId === pid && s.uuid === uuid)
        );
      }
      refreshGroupRolesSection(state);
      // Stack v0.5.15 (§13b): the side/main chat rows are conditional
      // on the selection too — refresh them in place as well, or the
      // option never appears after picking a Muse/Dot member.
      refreshGroupSideChatRows(state);
    });
  });
  bindGroupRoleButtons(state);

  const commitKnowledgeSkillDraft = (
    kModal: Extract<ModalMode, { kind: "group-knowledge" }>
  ): boolean => {
    const name = kModal.skillNameDraft.trim();
    const desc = kModal.skillDescDraft.trim();
    const content = kModal.skillContentDraft.trim();
    if (!name || !content) {
      kModal.error = !name ? t("请填写技能名称") : t("请填写技能指令内容");
      return false;
    }
    if (kModal.editingSkillId) {
      const idx = kModal.skillsDraft.findIndex((s) => s.id === kModal.editingSkillId);
      if (idx >= 0) {
        kModal.skillsDraft[idx] = {
          ...kModal.skillsDraft[idx],
          name,
          description: desc,
          content,
        };
      }
    } else {
      if (kModal.skillsDraft.length >= 30) {
        kModal.error = t("单个群聊最多支持 30 个共享技能");
        return false;
      }
      kModal.skillsDraft.push({
        id: `skill_${Date.now()}_${kModal.skillsDraft.length}`,
        name,
        description: desc,
        content,
        enabled: true,
      });
    }
    kModal.skillNameDraft = "";
    kModal.skillDescDraft = "";
    kModal.skillContentDraft = "";
    kModal.editingSkillId = null;
    kModal.error = undefined;
    return true;
  };

  document.querySelectorAll<HTMLButtonElement>("[data-knowledge-tab]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const nextTab = btn.dataset.knowledgeTab as
        | "context"
        | "skills"
        | "roles"
        | "adapters"
        | "memory"
        | undefined;
      if (nextTab && modal.tab !== nextTab) {
        modal.tab = nextTab;
        modal.error = undefined;
        render();
        if (nextTab === "adapters" && !modal.adaptersLoaded) {
          const currentModal = modal;
          try {
            const snap = await invoke<SiteAdaptersSnapshot>("get_site_adapters");
            if (modal === currentModal) {
              currentModal.adaptersSnap = snap;
              currentModal.adaptersJsonDraft = snap.overrideJson ?? "";
              currentModal.adaptersLoaded = true;
              render();
            }
          } catch (err) {
            if (modal === currentModal) {
              currentModal.error = String(err);
              currentModal.adaptersLoaded = true;
              render();
            }
          }
        }
      }
    });
  });

  const contextInputEl = document.querySelector<HTMLTextAreaElement>("#modal-group-context-input");
  contextInputEl?.addEventListener("input", () => {
    if (modal.kind !== "group-knowledge") return;
    modal.contextDraft = contextInputEl.value;
    const countEl = document.querySelector<HTMLElement>("#modal-group-context-count");
    if (countEl) {
      countEl.textContent = String(contextInputEl.value.length);
    }
    if (modal.error) {
      modal.error = undefined;
      document.querySelector("#modal-error-box")?.remove();
    }
  });

  const memoryInputEl = document.querySelector<HTMLTextAreaElement>("#modal-group-memory-input");
  memoryInputEl?.addEventListener("input", () => {
    if (modal.kind !== "group-knowledge") return;
    modal.memoryDraft = memoryInputEl.value;
    const countEl = document.querySelector<HTMLElement>("#modal-group-memory-count");
    if (countEl) {
      countEl.textContent = String(memoryInputEl.value.length);
    }
    if (modal.error) {
      modal.error = undefined;
      document.querySelector("#modal-error-box")?.remove();
    }
  });

  document.querySelector<HTMLInputElement>("#modal-group-auto-memory-checkbox")?.addEventListener("change", (event) => {
    if (modal.kind !== "group-knowledge") return;
    modal.autoMemory = (event.currentTarget as HTMLInputElement).checked;
  });

  document.querySelector("#modal-group-memory-clear-btn")?.addEventListener("click", () => {
    if (modal.kind !== "group-knowledge" || modal.saving) return;
    modal.memoryDraft = "";
    render();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-add-skill-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const idx = Number(btn.dataset.addSkillPreset ?? "-1");
      const preset = GROUP_SKILL_PRESETS[idx];
      if (!preset) return;
      if (modal.skillsDraft.some((s) => s.name === preset.name)) return;
      if (modal.skillsDraft.length >= 30) {
        modal.error = t("单个群聊最多支持 30 个共享技能");
        render();
        return;
      }
      modal.skillsDraft.push({
        id: `skill_${Date.now()}_${idx}`,
        name: preset.name,
        description: preset.description,
        content: preset.content,
        enabled: true,
      });
      modal.error = undefined;
      render();
    });
  });

  document.querySelectorAll<HTMLInputElement>("[data-toggle-skill-id]").forEach((cb) => {
    cb.addEventListener("change", () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const sid = cb.dataset.toggleSkillId;
      const target = modal.skillsDraft.find((s) => s.id === sid);
      if (target) {
        target.enabled = cb.checked;
        modal.error = undefined;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-edit-skill-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const sid = btn.dataset.editSkillId;
      const target = modal.skillsDraft.find((s) => s.id === sid);
      if (!target) return;
      modal.editingSkillId = target.id;
      modal.skillNameDraft = target.name;
      modal.skillDescDraft = target.description;
      modal.skillContentDraft = target.content;
      modal.error = undefined;
      render();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-delete-skill-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const sid = btn.dataset.deleteSkillId;
      modal.skillsDraft = modal.skillsDraft.filter((s) => s.id !== sid);
      if (modal.editingSkillId === sid) {
        modal.editingSkillId = null;
        modal.skillNameDraft = "";
        modal.skillDescDraft = "";
        modal.skillContentDraft = "";
      }
      modal.error = undefined;
      render();
    });
  });

  document
    .querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(
      "#modal-skill-name-input, #modal-skill-desc-input, #modal-skill-content-input"
    )
    .forEach((el) => {
      el.addEventListener("input", () => {
        if (modal.kind !== "group-knowledge") return;
        if (el.id === "modal-skill-name-input") modal.skillNameDraft = el.value;
        else if (el.id === "modal-skill-desc-input") modal.skillDescDraft = el.value;
        else modal.skillContentDraft = el.value;
        if (modal.error) {
          modal.error = undefined;
          document.querySelector("#modal-error-box")?.remove();
        }
      });
    });

  document.querySelector("#modal-skill-save-btn")?.addEventListener("click", () => {
    if (modal.kind !== "group-knowledge" || modal.saving) return;
    commitKnowledgeSkillDraft(modal);
    render();
  });

  document.querySelector("#modal-skill-cancel-edit-btn")?.addEventListener("click", () => {
    if (modal.kind !== "group-knowledge" || modal.saving) return;
    modal.editingSkillId = null;
    modal.skillNameDraft = "";
    modal.skillDescDraft = "";
    modal.skillContentDraft = "";
    modal.error = undefined;
    render();
  });

  document.querySelectorAll<HTMLInputElement>("[data-role-provider]").forEach((input) => {
    input.addEventListener("input", () => {
      if (modal.kind !== "group-knowledge") return;
      const pid = input.dataset.roleProvider;
      const uuid = input.dataset.roleUuid;
      if (!pid || !uuid) return;
      const key: AccountKey = { providerId: pid, uuid };
      const existing = modal.rolesDraft.find((r) => sameAccountKey(r.member, key));
      if (existing) {
        existing.role = input.value;
      } else {
        modal.rolesDraft.push({ member: key, role: input.value, cueAgentUid: null });
      }
      if (modal.error) {
        modal.error = undefined;
        document.querySelector("#modal-error-box")?.remove();
      }
    });
  });

  document.querySelectorAll<HTMLSelectElement>("[data-role-cue-agent-provider]").forEach((sel) => {
    sel.addEventListener("change", () => {
      if (modal.kind !== "group-knowledge") return;
      const pid = sel.dataset.roleCueAgentProvider;
      const uuid = sel.dataset.roleCueAgentUuid;
      if (!pid || !uuid) return;
      const key: AccountKey = { providerId: pid, uuid };
      const nextUid = sel.value.trim() || null;
      const existing = modal.rolesDraft.find((r) => sameAccountKey(r.member, key));
      if (existing) {
        existing.cueAgentUid = nextUid;
      } else {
        modal.rolesDraft.push({ member: key, role: "", cueAgentUid: nextUid });
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-reset-thread-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "group-knowledge" || modal.saving) return;
      const providerId = btn.dataset.resetThreadProvider;
      const uuid = btn.dataset.resetThreadUuid;
      if (!providerId || !uuid) return;
      const currentModal = modal;
      currentModal.saving = true;
      currentModal.error = undefined;
      render();
      try {
        await callCommand("reset_group_thread_binding", {
          groupId: currentModal.group.id,
          member: { providerId, uuid },
        });
      } finally {
        currentModal.saving = false;
        render();
      }
    });
  });

  const adaptersJsonEl = document.querySelector<HTMLTextAreaElement>("#modal-adapters-json-input");
  adaptersJsonEl?.addEventListener("input", () => {
    if (modal.kind !== "group-knowledge") return;
    modal.adaptersJsonDraft = adaptersJsonEl.value;
    if (modal.error) {
      modal.error = undefined;
      document.querySelector("#modal-error-box")?.remove();
    }
  });

  document.querySelector("#modal-adapters-reset-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "group-knowledge" || modal.saving) return;
    const currentModal = modal;
    currentModal.saving = true;
    currentModal.error = undefined;
    render();
    try {
      const snap = await invoke<SiteAdaptersSnapshot>("reset_site_adapter_overrides");
      if (modal === currentModal) {
        currentModal.adaptersSnap = snap;
        currentModal.adaptersJsonDraft = snap.overrideJson ?? "";
      }
    } catch (err) {
      if (modal === currentModal) {
        currentModal.error = String(err);
      }
    } finally {
      currentModal.saving = false;
      render();
    }
  });

  document.querySelectorAll<HTMLButtonElement>("[data-ext-kind]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "external-agents" || modal.saving) return;
      const nextKind = btn.dataset.extKind as ExternalAgentKind | undefined;
      if (nextKind && modal.formKind !== nextKind) {
        modal.formKind = nextKind;
        modal.error = undefined;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-ext-preset-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "external-agents" || modal.saving) return;
      const idx = Number(btn.dataset.extPresetIdx ?? "-1");
      const preset = EXTERNAL_AGENT_PRESETS[idx];
      if (!preset) return;
      modal.formKind = preset.kind;
      modal.nameDraft = preset.name;
      modal.baseUrlDraft = preset.baseUrl ?? "";
      modal.modelDraft = preset.model ?? "";
      modal.commandDraft = preset.command ?? "";
      modal.argsDraft = preset.args ?? "";
      modal.error = undefined;
      render();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-ext-direct-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "external-agents" || modal.saving) return;
      const eid = btn.dataset.extDirectId;
      const ext = (state.externalAgents ?? []).find((a) => a.id === eid);
      if (!ext) return;
      const pid: ProviderId = ext.kind === "openai_api" ? "api" : "cli";
      cueStageError = "";
      viewMode = "provider";
      await setModal({ kind: "none" });
      const ok = await callCommand("switch_account", { providerId: pid, uuid: ext.id }, null);
      if (ok && isMobilePlatform(state.platform)) {
        await setModal({ kind: "cue-auth", providerId: pid, uuid: ext.id });
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-edit-ext-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "external-agents" || modal.saving) return;
      const eid = btn.dataset.editExtId;
      const ext = (state.externalAgents ?? []).find((a) => a.id === eid);
      if (!ext) return;
      modal.editingId = ext.id;
      modal.formKind = ext.kind;
      modal.nameDraft = ext.name;
      modal.baseUrlDraft = ext.baseUrl;
      modal.apiKeyDraft = ext.apiKey;
      modal.modelDraft = ext.model;
      modal.commandDraft = ext.command;
      modal.argsDraft = ext.args.join(" ");
      modal.workdirDraft = ext.workdir ?? "";
      modal.error = undefined;
      render();
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-delete-ext-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (modal.kind !== "external-agents" || modal.saving) return;
      const eid = btn.dataset.deleteExtId;
      if (!eid) return;
      const currentModal = modal;
      currentModal.saving = true;
      currentModal.error = undefined;
      render();
      try {
        const deleted = await callCommand("delete_external_agent", { id: eid });
        if (deleted && modal === currentModal && currentModal.editingId === eid) {
          currentModal.editingId = null;
          currentModal.nameDraft = "";
          currentModal.baseUrlDraft = "";
          currentModal.apiKeyDraft = "";
          currentModal.modelDraft = "";
          currentModal.commandDraft = "";
          currentModal.argsDraft = "";
          currentModal.workdirDraft = "";
        }
      } finally {
        currentModal.saving = false;
        render();
      }
    });
  });

  document.querySelector("#ext-agent-cancel-edit-btn")?.addEventListener("click", () => {
    if (modal.kind !== "external-agents" || modal.saving) return;
    modal.editingId = null;
    modal.nameDraft = "";
    modal.baseUrlDraft = "";
    modal.apiKeyDraft = "";
    modal.modelDraft = "";
    modal.commandDraft = "";
    modal.argsDraft = "";
    modal.workdirDraft = "";
    modal.error = undefined;
    render();
  });

  document
    .querySelector<HTMLInputElement>("#modal-lightweight-toggle")
    ?.addEventListener("change", (ev) => {
      if (modal.kind !== "rename") return;
      modal.lightweightChat = (ev.target as HTMLInputElement).checked;
    });

  document
    .querySelectorAll<HTMLInputElement>(
      "#ext-agent-name-input, #ext-agent-url-input, #ext-agent-key-input, #ext-agent-model-input, #ext-agent-cmd-input, #ext-agent-args-input, #ext-agent-workdir-input"
    )
    .forEach((input) => {
      input.addEventListener("input", () => {
        if (modal.kind !== "external-agents") return;
        if (input.id === "ext-agent-name-input") modal.nameDraft = input.value;
        else if (input.id === "ext-agent-url-input") modal.baseUrlDraft = input.value;
        else if (input.id === "ext-agent-key-input") modal.apiKeyDraft = input.value;
        else if (input.id === "ext-agent-model-input") modal.modelDraft = input.value;
        else if (input.id === "ext-agent-cmd-input") modal.commandDraft = input.value;
        else if (input.id === "ext-agent-args-input") modal.argsDraft = input.value;
        else if (input.id === "ext-agent-workdir-input") modal.workdirDraft = input.value;
        if (modal.error) {
          modal.error = undefined;
          document.querySelector("#modal-error-box")?.remove();
        }
      });
    });

  document.querySelector("#ext-agent-save-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "external-agents" || modal.saving) return;
    const currentModal = modal;
    currentModal.saving = true;
    currentModal.error = undefined;
    render();
    try {
      const args = currentModal.argsDraft.trim()
        ? currentModal.argsDraft.trim().split(/\s+/)
        : [];
      const saved = await callCommand("upsert_external_agent", {
        id: currentModal.editingId,
        kind: currentModal.formKind,
        name: currentModal.nameDraft.trim(),
        baseUrl: currentModal.baseUrlDraft.trim(),
        apiKey: currentModal.apiKeyDraft.trim(),
        model: currentModal.modelDraft.trim(),
        command: currentModal.commandDraft.trim(),
        args,
        workdir: currentModal.workdirDraft.trim() || null,
      });
      if (saved && modal === currentModal) {
        currentModal.editingId = null;
        currentModal.nameDraft = "";
        currentModal.baseUrlDraft = "";
        currentModal.apiKeyDraft = "";
        currentModal.modelDraft = "";
        currentModal.commandDraft = "";
        currentModal.argsDraft = "";
        currentModal.workdirDraft = "";
      }
    } finally {
      currentModal.saving = false;
      render();
    }
  });

  document
    .querySelectorAll<HTMLInputElement>(
      "#modal-alias-input, #modal-proxy-input, #modal-timezone-input, #modal-shortcut-input, #modal-group-name-input"
    )
    .forEach((input) => {
      input.addEventListener("input", () => {
        if (modal.kind === "add" || modal.kind === "rename") {
          if (input.id === "modal-proxy-input") {
            modal.proxyDraft = input.value;
            modal.proxyTestResult = null;
            document.querySelector("#proxy-test-result")?.remove();
          } else if (input.id === "modal-timezone-input") {
            modal.timezoneDraft = input.value;
          } else {
            modal.draft = input.value;
          }
          if (modal.error) {
            modal.error = undefined;
            document.querySelector("#modal-error-box")?.remove();
          }
        } else if (modal.kind === "group") {
          modal.nameDraft = input.value;
          if (modal.error) {
            modal.error = undefined;
            document.querySelector("#modal-error-box")?.remove();
          }
        } else if (modal.kind === "settings") {
          modal.globalShortcut = input.value;
          if (modal.error) {
            modal.error = undefined;
            document.querySelector("#modal-error-box")?.remove();
          }
        }
      });
      input.addEventListener("keydown", async (ev) => {
        if (ev.key === "Enter" && !ev.isComposing) {
          ev.preventDefault();
          document.querySelector<HTMLButtonElement>("#modal-confirm-btn")?.click();
        } else if (ev.key === "Escape") {
          if (
            (modal.kind === "add" ||
              modal.kind === "rename" ||
              modal.kind === "group" ||
              modal.kind === "settings") &&
            modal.saving
          ) {
            return;
          }
          ev.preventDefault();
          ev.stopPropagation();
          await setModal({ kind: "none" });
        }
      });
    });

  /** Stack v0.5.5: live member filter inside the create/edit group modal. */
  document.querySelector<HTMLInputElement>("#modal-group-search-input")?.addEventListener("input", (ev) => {
    // Stack v0.5.9 (C-1): same debounce + focus restore as the group search.
    const input = ev.currentTarget as HTMLInputElement;
    groupMemberSearchQuery = input.value;
    const caret = input.selectionStart ?? input.value.length;
    if (groupMemberSearchDebounce) clearTimeout(groupMemberSearchDebounce);
    groupMemberSearchDebounce = setTimeout(() => {
      rerenderPreservingScroll();
      const next = document.querySelector<HTMLInputElement>("#modal-group-search-input");
      if (next) {
        next.focus();
        const pos = Math.min(caret, next.value.length);
        try {
          next.setSelectionRange(pos, pos);
        } catch {
          /* input type does not support selection */
        }
      }
    }, 180);
  });

  /** Stack v0.5.7 (item 8): pick a group photo from the gallery. The
   * image is cropped to a square in JS and stored locally on the phone. */
  document.querySelector<HTMLInputElement>("#group-avatar-file-input")?.addEventListener("change", async (ev) => {
    if (modal.kind !== "group" || !modal.group) return;
    const input = ev.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    if (!file.type.startsWith("image/")) return;
    if (file.size > 8 * 1024 * 1024) {
      modal.error = t("图片过大，请选择更小的图片");
      render();
      return;
    }
    const dataUrl = await processGroupAvatarFile(file);
    if (!dataUrl) {
      modal.error = t("无法读取图片");
      render();
      return;
    }
    await callCommand("set_group_avatar", { groupId: modal.group.id, avatar: dataUrl });
  });

  document.querySelector("#group-avatar-remove-btn")?.addEventListener("click", async () => {
    if (modal.kind !== "group" || !modal.group) return;
    await callCommand("set_group_avatar", { groupId: modal.group.id, avatar: null });
  });

  document.querySelector("#modal-cancel-btn")?.addEventListener("click", async () => {
    if (modal.kind === "update" && updateState.installing) return;
    if (
      modal.kind === "sync" &&
      (modal.lanShareBusy ||
        modal.lanPullBusy ||
        modal.lanScanBusy ||
        modal.fileExportBusy ||
        modal.fileImportBusy)
    ) {
      return;
    }
    if (
      (modal.kind === "add" ||
        modal.kind === "rename" ||
        modal.kind === "group" ||
        modal.kind === "group-knowledge" ||
        modal.kind === "external-agents" ||
        modal.kind === "settings") &&
      modal.saving
    ) {
      return;
    }
    await setModal({ kind: "none" });
  });

  document.querySelector("#modal-confirm-btn")?.addEventListener("click", async () => {
    const currentModal = modal;
    if (currentModal.kind === "add" || currentModal.kind === "rename") {
      if (currentModal.saving) return;
      const supportsProxy = supportsAccountProxy(state.platform);
      const alias = currentModal.draft.trim();
      const proxyPoolId = supportsProxy ? currentModal.proxyPoolIdDraft.trim() : undefined;
      const proxyPoolNodeId =
        supportsProxy && proxyPoolId ? currentModal.proxyPoolNodeIdDraft.trim() : undefined;
      const proxyUrl =
        supportsProxy && !proxyPoolId ? currentModal.proxyDraft.trim() : undefined;
      const timezone = currentModal.timezoneDraft.trim();
      currentModal.error = undefined;
      currentModal.saving = true;
      render();
      let saved = false;
      try {
        const rawCookies = (currentModal.cookieDraft ?? "").trim();
        const proxyViaRelay = supportsProxy && !proxyPoolId ? Boolean(currentModal.proxyViaRelayDraft) : undefined;
        saved = currentModal.kind === "add"
          ? await callCommand("add_account", {
            providerId: currentModal.providerId,
            alias,
            proxyUrl: proxyUrl ?? "",
            timezone,
            rawCookies: rawCookies || undefined,
            proxyPoolId: proxyPoolId || undefined,
            proxyPoolNodeId: proxyPoolNodeId || undefined,
            proxyViaRelay,
          })
          : await callCommand("rename_account", {
            providerId: currentModal.account.providerId,
            uuid: currentModal.account.uuid,
            alias,
            proxyUrl: proxyUrl ?? "",
            timezone,
            proxyPoolId: supportsProxy ? proxyPoolId ?? "" : undefined,
            proxyPoolNodeId: supportsProxy ? proxyPoolNodeId ?? "" : undefined,
            proxyViaRelay,
          });
        if (
          saved &&
          currentModal.kind === "rename" &&
          (currentModal.account.providerId === "hark" ||
            currentModal.account.providerId === "muse" ||
            currentModal.account.providerId === "dot") &&
          Boolean(currentModal.lightweightChat) !== Boolean(currentModal.account.lightweightChat)
        ) {
          saved = await callCommand("set_account_lightweight_chat", {
            providerId: currentModal.account.providerId,
            uuid: currentModal.account.uuid,
            enabled: Boolean(currentModal.lightweightChat),
          });
        }
      } finally {
        currentModal.saving = false;
        if (modal === currentModal && !saved) {
          render();
        }
      }
      if (saved && modal === currentModal) {
        await setModal({ kind: "none" });
      }
    } else if (currentModal.kind === "settings") {
      if (currentModal.saving) return;
      currentModal.error = undefined;
      currentModal.saving = true;
      render();
      let saved = false;
      try {
        saved = await callCommand("update_app_settings", {
          minimizeToTray: currentModal.minimizeToTray,
          globalShortcut: currentModal.globalShortcut.trim(),
          autoApprove: currentModal.autoApprove,
          isolateSameProxyKeepAlive: currentModal.isolateSameProxyKeepAlive,
          silentSyncIntervalMins: currentModal.silentSyncIntervalMins,
          enableProtocolTransport: currentModal.enableProtocolTransport,
          uiZoomPercent: currentModal.uiZoomPercent,
          replyNotificationEnabled: currentModal.replyNotificationEnabled,
          replySoundEnabled: currentModal.replySoundEnabled,
          replySoundPreset: currentModal.replySoundPreset,
          replySoundVolume: currentModal.replySoundVolume,
          replySoundCustomName: currentModal.clearReplySoundCustom
            ? null
            : currentModal.replySoundCustomName,
          replySoundCustomDataUrl: currentModal.clearReplySoundCustom
            ? null
            : currentModal.replySoundCustomDataUrl,
          clearReplySoundCustom: currentModal.clearReplySoundCustom,
          notifyOnlyWhenBackground: currentModal.notifyOnlyWhenBackground,
        });
      } finally {
        currentModal.saving = false;
        if (modal === currentModal && !saved) {
          render();
        }
      }
      if (saved && modal === currentModal) {
        await setModal({ kind: "none" });
      }
    } else if (currentModal.kind === "group") {
      if (currentModal.saving) return;
      currentModal.error = undefined;
      currentModal.saving = true;
      render();
      const beforeIds = new Set(state.groupChats.map((g) => g.id));
      let saved = false;
      try {
        if (currentModal.group) {
          saved = await callCommand("update_group_chat", {
            groupId: currentModal.group.id,
            name: currentModal.nameDraft.trim(),
            members: currentModal.selectedMembers,
          });
        } else {
          viewMode = "groups";
          saved = await callCommand("create_group_chat", {
            name: currentModal.nameDraft.trim(),
            members: currentModal.selectedMembers,
            // Stack v0.5.14: side/main choice from the create modal
            // (default side chat when the draft was never touched).
            useSideChat: currentModal.useSideChatDraft ?? true,
          });
        }
      } finally {
        currentModal.saving = false;
        if (modal === currentModal && !saved) {
          render();
        }
      }
      if (saved && modal === currentModal) {
        // Stack v0.5.9 (F-1/F-2): persist the leader + summarizers picked
        // in the modal (the role commands need the group to exist first).
        const gid = currentModal.group
          ? currentModal.group.id
          : state.groupChats.find((g) => !beforeIds.has(g.id))?.id;
        if (gid) {
          await callCommand("set_group_leader", {
            groupId: gid,
            member: currentModal.leaderDraft ?? null,
          });
          await callCommand("set_group_summarizers", {
            groupId: gid,
            members: currentModal.summarizersDraft ?? [],
          });
        }
        await setModal({ kind: "none" });
      }
    } else if (currentModal.kind === "group-knowledge") {
      if (currentModal.saving) return;
      if (currentModal.tab === "adapters") {
        currentModal.saving = true;
        currentModal.error = undefined;
        render();
        let saved = false;
        try {
          const snap = await invoke<SiteAdaptersSnapshot>("save_site_adapter_overrides", {
            rawJson: currentModal.adaptersJsonDraft,
          });
          if (modal === currentModal) {
            currentModal.adaptersSnap = snap;
            currentModal.adaptersJsonDraft = snap.overrideJson ?? "";
            saved = true;
          }
        } catch (err) {
          if (modal === currentModal) {
            currentModal.error = String(err);
          }
        } finally {
          currentModal.saving = false;
          if (modal === currentModal && !saved) {
            render();
          }
        }
        if (saved && modal === currentModal) {
          await setModal({ kind: "none" });
        }
        return;
      }
      if (currentModal.skillNameDraft.trim() || currentModal.skillContentDraft.trim()) {
        if (!commitKnowledgeSkillDraft(currentModal)) {
          render();
          return;
        }
      }
      currentModal.saving = true;
      currentModal.error = undefined;
      render();
      let saved = false;
      try {
        saved = await callCommand("update_group_knowledge", {
          groupId: currentModal.group.id,
          sharedContext: currentModal.contextDraft.trim(),
          sharedSkills: currentModal.skillsDraft,
          memory: currentModal.memoryDraft.trim(),
          autoMemory: currentModal.autoMemory,
          memberRoles: currentModal.rolesDraft
            .map((r) => ({
              member: r.member,
              role: r.role.trim(),
              cueAgentUid: r.cueAgentUid || null,
            }))
            .filter((r) => r.role.length > 0 || Boolean(r.cueAgentUid)),
        });
      } finally {
        currentModal.saving = false;
        if (modal === currentModal && !saved) {
          render();
        }
      }
      if (saved && modal === currentModal) {
        await setModal({ kind: "none" });
      }
    } else if (currentModal.kind === "delete-group") {
      await setModal({ kind: "none" });
      await callCommand("delete_group_chat", { groupId: currentModal.group.id });
    } else if (currentModal.kind === "proxy-pool") {
      if (currentModal.saving) return;
      const lines = currentModal.proxiesDraft
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);
      currentModal.error = undefined;
      currentModal.saving = true;
      render();
      let saved = false;
      try {
        saved = await callCommand("save_proxy_pool", {
          id: currentModal.poolId,
          name: currentModal.nameDraft.trim(),
          rawProxies: lines,
          timezone: currentModal.timezoneDraft.trim() || null,
          accountKeys: currentModal.selectedAccounts,
          subscriptionUrl: currentModal.subUrlDraft.trim() || null,
          nodeFilter: currentModal.subFilterDraft.trim() || null,
          subscriptionNodes:
            currentModal.subNodes.length > 0 ? currentModal.subNodes : null,
          bypassTun: currentModal.bypassTunDraft,
        });
      } finally {
        currentModal.saving = false;
        if (modal === currentModal && !saved) {
          render();
        }
      }
      if (saved && modal === currentModal) {
        await setModal({ kind: "none" });
        void refreshProxyHealth(provider.id);
      }
    } else if (currentModal.kind === "remove") {
      await setModal({ kind: "none" });
      await callCommand("remove_account", {
        providerId: currentModal.account.providerId,
        uuid: currentModal.account.uuid,
      });
    }
  });

  const openDashboardModal = async () => {
    if (modal.kind !== "none") return;
    await setModal({
      kind: "dashboard",
      providerFilter: dashboardProviderFilter,
      statusFilter: dashboardStatusFilter,
      refreshingAll: dashboardRefreshingAll,
    });
  };

  const openCustomProviderModal = async () => {
    if (modal.kind !== "none") return;
    await setModal({
      kind: "custom-provider",
      nameDraft: "",
      shortNameDraft: "",
      entryUrlDraft: "",
      allowedHostsDraft: "",
    });
  };

  const openPromptTemplatesModal = async () => {
    if (modal.kind !== "none") return;
    await setModal({
      kind: "prompt-templates",
      editingId: null,
      shortcutDraft: "",
      titleDraft: "",
      contentDraft: "",
    });
  };

  document.querySelector("#open-wizard-btn")?.addEventListener("click", async () => {
    await setModal({
      kind: "wizard",
      step: 1,
      choice: null,
      aliasDraft: "",
      busy: false,
      addedProviderId: null,
      addedUuid: null,
    });
  });
  document.querySelector("#open-dashboard-btn")?.addEventListener("click", () => {
    void openDashboardModal();
  });
  document.querySelector("#open-custom-provider-btn")?.addEventListener("click", () => {
    void openCustomProviderModal();
  });
  document.querySelector("#open-prompt-templates-btn")?.addEventListener("click", () => {
    void openPromptTemplatesModal();
  });
  document.querySelector("#direct-template-btn")?.addEventListener("click", () => {
    void openPromptTemplatesModal();
  });
  document.querySelector("#group-template-btn")?.addEventListener("click", () => {
    void openPromptTemplatesModal();
  });

  document.querySelectorAll<HTMLElement>("[data-delete-custom-provider]").forEach((btn) => {
    btn.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      const providerId = btn.dataset.deleteCustomProvider;
      if (!providerId) return;
      if (modal.kind === "custom-provider") {
        if (modal.saving) return;
        modal.saving = true;
        modal.error = undefined;
        render();
        try {
          snapshot = await invoke<ManagerSnapshot>("delete_custom_provider", { providerId });
          syncViewModeFromSnapshot(snapshot);
        } catch (err) {
          if (modal.kind === "custom-provider") modal.error = String(err);
        } finally {
          if (modal.kind === "custom-provider") {
            modal.saving = false;
            render();
          }
        }
      } else {
        await callCommand("delete_custom_provider", { providerId });
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-custom-site-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "custom-provider" || modal.saving) return;
      const idx = Number(btn.dataset.customSitePreset ?? "-1");
      const preset = CUSTOM_SITE_PRESETS[idx];
      if (!preset) return;
      modal.nameDraft = preset.name;
      modal.shortNameDraft = preset.shortName;
      modal.entryUrlDraft = preset.entryUrl;
      modal.allowedHostsDraft = preset.allowedHosts;
      modal.error = undefined;
      render();
    });
  });
  document.querySelector<HTMLInputElement>("#custom-site-name")?.addEventListener("input", (ev) => {
    if (modal.kind === "custom-provider") modal.nameDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLInputElement>("#custom-site-short")?.addEventListener("input", (ev) => {
    if (modal.kind === "custom-provider") modal.shortNameDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLInputElement>("#custom-site-url")?.addEventListener("input", (ev) => {
    if (modal.kind === "custom-provider") modal.entryUrlDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLInputElement>("#custom-site-hosts")?.addEventListener("input", (ev) => {
    if (modal.kind === "custom-provider") modal.allowedHostsDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLInputElement>("#custom-site-risk-ack")?.addEventListener("change", (ev) => {
    if (modal.kind !== "custom-provider") return;
    modal.riskAck = (ev.currentTarget as HTMLInputElement).checked;
    const saveBtn = document.querySelector<HTMLButtonElement>("#custom-site-save-btn");
    if (saveBtn) saveBtn.disabled = Boolean(modal.saving) || !modal.riskAck;
  });
  document.querySelector("#custom-site-save-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "custom-provider" || cur.saving || !cur.riskAck) return;
    cur.saving = true;
    cur.error = undefined;
    render();
    try {
      const hosts = cur.allowedHostsDraft
        .split(/[\s,，]+/)
        .map((s) => s.trim())
        .filter(Boolean);
      snapshot = await invoke<ManagerSnapshot>("add_custom_provider", {
        name: cur.nameDraft.trim(),
        shortName: cur.shortNameDraft.trim(),
        entryUrl: cur.entryUrlDraft.trim(),
        allowedHosts: hosts,
      });
      syncViewModeFromSnapshot(snapshot);
      if (modal === cur) {
        cur.nameDraft = "";
        cur.shortNameDraft = "";
        cur.entryUrlDraft = "";
        cur.allowedHostsDraft = "";
        cur.riskAck = false;
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.saving = false;
        render();
      }
    }
  });

  document.querySelector<HTMLInputElement>("#tpl-shortcut-input")?.addEventListener("input", (ev) => {
    if (modal.kind === "prompt-templates") modal.shortcutDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLInputElement>("#tpl-title-input")?.addEventListener("input", (ev) => {
    if (modal.kind === "prompt-templates") modal.titleDraft = (ev.currentTarget as HTMLInputElement).value;
  });
  document.querySelector<HTMLTextAreaElement>("#tpl-content-input")?.addEventListener("input", (ev) => {
    if (modal.kind === "prompt-templates") modal.contentDraft = (ev.currentTarget as HTMLTextAreaElement).value;
  });
  document.querySelector("#tpl-cancel-edit-btn")?.addEventListener("click", () => {
    if (modal.kind !== "prompt-templates" || modal.saving) return;
    modal.editingId = null;
    modal.shortcutDraft = "";
    modal.titleDraft = "";
    modal.contentDraft = "";
    modal.error = undefined;
    render();
  });
  document.querySelectorAll<HTMLButtonElement>("[data-edit-tpl-id]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "prompt-templates" || modal.saving) return;
      const tpl = (state.promptTemplates ?? []).find((t) => t.id === btn.dataset.editTplId);
      if (!tpl) return;
      modal.editingId = tpl.id;
      modal.shortcutDraft = tpl.shortcut;
      modal.titleDraft = tpl.title;
      modal.contentDraft = tpl.content;
      modal.error = undefined;
      render();
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-delete-tpl-id]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const cur = modal;
      if (cur.kind !== "prompt-templates" || cur.saving) return;
      const id = btn.dataset.deleteTplId;
      if (!id) return;
      cur.saving = true;
      cur.error = undefined;
      render();
      try {
        snapshot = await invoke<ManagerSnapshot>("delete_prompt_template", { id });
        if (cur.editingId === id) {
          cur.editingId = null;
          cur.shortcutDraft = "";
          cur.titleDraft = "";
          cur.contentDraft = "";
        }
      } catch (err) {
        if (modal === cur) cur.error = String(err);
      } finally {
        if (modal === cur) {
          cur.saving = false;
          render();
        }
      }
    });
  });
  document.querySelector("#tpl-save-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "prompt-templates" || cur.saving) return;
    cur.saving = true;
    cur.error = undefined;
    render();
    try {
      snapshot = await invoke<ManagerSnapshot>("save_prompt_template", {
        id: cur.editingId,
        shortcut: cur.shortcutDraft.trim(),
        title: cur.titleDraft.trim(),
        content: cur.contentDraft.trim(),
      });
      if (modal === cur) {
        cur.editingId = null;
        cur.shortcutDraft = "";
        cur.titleDraft = "";
        cur.contentDraft = "";
      }
    } catch (err) {
      if (modal === cur) cur.error = String(err);
    } finally {
      if (modal === cur) {
        cur.saving = false;
        render();
      }
    }
  });

  document.querySelectorAll<HTMLButtonElement>("[data-dash-status]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "dashboard") return;
      const next = btn.dataset.dashStatus as "all" | "alerts" | "available" | undefined;
      if (!next) return;
      dashboardStatusFilter = next;
      modal.statusFilter = next;
      render();
    });
  });
  document.querySelectorAll<HTMLButtonElement>("[data-dash-provider]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (modal.kind !== "dashboard") return;
      const next = btn.dataset.dashProvider ?? "all";
      dashboardProviderFilter = next;
      modal.providerFilter = next;
      render();
    });
  });
  document.querySelector("#dash-refresh-all-btn")?.addEventListener("click", async () => {
    const cur = modal;
    if (cur.kind !== "dashboard" || cur.refreshingAll) return;
    dashboardRefreshingAll = true;
    cur.refreshingAll = true;
    render();
    try {
      snapshot = await invoke<ManagerSnapshot>("trigger_quota_sync");
    } catch {
    } finally {
      dashboardRefreshingAll = false;
      if (modal === cur) {
        cur.refreshingAll = false;
        render();
      }
    }
  });
  document.querySelectorAll<HTMLElement>("[data-dash-switch-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const pid = btn.dataset.dashSwitchProvider as ProviderId | undefined;
      const uuid = btn.dataset.dashSwitchUuid;
      if (!pid || !uuid) return;
      await setModal({ kind: "none" });
      viewMode = "provider";
      clearUnreadForTarget(unreadKeyForAccount(pid, uuid));
      const ok = await callCommand("switch_account", { providerId: pid, uuid });
      if (ok && isMobilePlatform(state.platform)) {
        const refreshed = snapshot?.accounts.find((a) => a.providerId === pid && a.uuid === uuid);
        if (usesNativeDirectStage(refreshed)) {
          await setModal({ kind: "cue-auth", providerId: pid, uuid });
        }
      }
    });
  });

  document.querySelectorAll<HTMLElement>("[data-jump-hit-group]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const gid = btn.dataset.jumpHitGroup;
      const msgId = btn.dataset.jumpMsgId;
      if (!gid || !msgId) return;
      pendingScrollMessageId = msgId;
      desktopSearchQuery = "";
      mobileMessagesQuery = "";
      clearUnreadForTarget(unreadKeyForGroup(gid));
      if (isMobilePlatform(state.platform)) {
        viewMode = "groups";
        mobileGroupListOpen = false;
      }
      await callCommand("select_group_chat", { groupId: gid });
    });
  });
  document.querySelectorAll<HTMLElement>("[data-jump-hit-provider]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const pid = btn.dataset.jumpHitProvider as ProviderId | undefined;
      const uuid = btn.dataset.jumpHitUuid;
      const topicId = btn.dataset.jumpHitTopic;
      const msgId = btn.dataset.jumpMsgId;
      if (!pid || !uuid || !msgId) return;
      pendingScrollMessageId = msgId;
      desktopSearchQuery = "";
      mobileMessagesQuery = "";
      clearUnreadForTarget(unreadKeyForAccount(pid, uuid));
      directTopicsOpen = false;
      if (topicId) {
        try {
          snapshot = await invoke<ManagerSnapshot>("switch_direct_chat_topic", {
            providerId: pid,
            uuid,
            topicId,
          });
        } catch {
        }
      }
      await callCommand("switch_account", { providerId: pid, uuid });
      if (isMobilePlatform(state.platform)) {
        const refreshed = snapshot?.accounts.find((a) => a.providerId === pid && a.uuid === uuid);
        const ext = (snapshot?.externalAgents ?? []).find((e) => e.id === uuid);
        if (usesNativeDirectStage(refreshed) || ext) {
          await setModal({ kind: "cue-auth", providerId: pid, uuid });
        }
      }
    });
  });
}

function groupModalVisualSignature(s: ManagerSnapshot): string {
  return JSON.stringify({
    selectedProviderId: s.selectedProviderId,
    activeGroupId: s.activeGroupId,
    notice: s.notice,
    conflicts: s.conflicts,
    providers: s.providers.map((p) => [p.id, p.enabled, p.shortName]),
    accounts: s.accounts.map((a) => [
      a.providerId,
      a.uuid,
      a.alias,
      a.authState,
      a.avatarUrl,
      a.cookieExpiresAtMs,
      a.cookieSessionOnly,
    ]),
    accountErrors: s.accountErrors,
    externalAgents: (s.externalAgents ?? []).map((e) => [
      e.id,
      e.kind,
      e.name,
      e.model,
      e.command,
    ]),
    groupChats: s.groupChats.map((g) => {
      const lastMsg = g.messages[g.messages.length - 1];
      return [
        g.id,
        g.name,
        g.members.length,
        g.messages.length,
        lastMsg ? [lastMsg.id, lastMsg.status, lastMsg.content.length] : null,
      ];
    }),
  });
}

/**
 * Stack v0.5.7 (item 7): Android system back button, driven from
 * MainActivity.kt via `window.__stackHandleAndroidBack()`. Must stay
 * synchronous (Kotlin reads the return value): it pops one layer and
 * returns "handled", or returns "exit" when the app should finish.
 * Pop order: open modal/sheet -> group tools drawer / search / popover ->
 * group chat (clears the active group, back to the Messages list) ->
 * 1-on-1 account chat -> Messages list (root) -> double-tap to exit.
 * The in-app <- arrow keeps working exactly as before.
 */
function handleAndroidBackPress(): "handled" | "exit" {
  const s = snapshot;
  if (!s || !isMobilePlatform(s.platform)) return "exit";
  if (modal.kind !== "none") {
    void setModal({ kind: "none" });
    return "handled";
  }
  // Stack v0.5.26 (W4/D1+D4): back closes the long-press sheet / the
  // media lightbox before anything else below them.
  if (groupActionSheet) {
    // Stack v0.5.38: back dismisses with the exit animation.
    dismissGroupActionSheetAnimated();
    return "handled";
  }
  if (mediaLightbox) {
    mediaLightbox = null;
    render();
    return "handled";
  }
  // Stack v0.5.30 (D4): back closes the video fullscreen overlay.
  if (videoFullscreen) {
    videoFullscreen = null;
    render();
    return "handled";
  }
  if (mobileGroupHeaderMenuOpen) {
    // Stack v0.5.30 (D10): close without rebuilding #app.
    setMobileHeaderMenuOpen(false);
    return "handled";
  }
  if (mobileGroupToolsOpen) {
    mobileGroupToolsOpen = false;
    render();
    return "handled";
  }
  if (groupSearchOpen) {
    groupSearchOpen = false;
    render();
    return "handled";
  }
  if (groupTargetPopoverOpen) {
    groupTargetPopoverOpen = false;
    render();
    return "handled";
  }
  if (mobileQuickMenuOpen) {
    mobileQuickMenuOpen = false;
    render();
    return "handled";
  }
  const inGroupStage =
    viewMode === "groups" &&
    !mobileGroupListOpen &&
    Boolean(s.activeGroupId && s.groupChats.some((g) => g.id === s.activeGroupId));
  if (inGroupStage) {
    mobileGroupToolsOpen = false;
    mobileGroupHeaderMenuOpen = false;
    mobileMembersExpanded = false;
    mobileGroupListOpen = true;
    void callCommand("exit_group_chat").catch(() => {});
    render();
    return "handled";
  }
  if (viewMode === "provider" && s.activeAccount) {
    mobileTab = "messages";
    mobileGroupListOpen = true;
    viewMode = "groups";
    render();
    return "handled";
  }
  const now = Date.now();
  if (now < androidBackConfirmUntil) return "exit";
  androidBackConfirmUntil = now + 2000;
  if (snapshot) snapshot = { ...snapshot, notice: t("再按一次退出") };
  render();
  return "handled";
}

// Exposed for MainActivity.kt — see handleAndroidBackPress above.
(window as unknown as { __stackHandleAndroidBack?: () => string }).__stackHandleAndroidBack =
  () => handleAndroidBackPress();

async function bootstrap(): Promise<void> {
  // Stack v0.5.17 (b-1): coalesced render timer — at most one render per
  // 900 ms while a member is streaming (see the listener below).
  let streamingRenderTimer: number | null = null;
  // Stack v0.5.35 (R13): full-render rate limit — at most one wholesale
  // render per 150 ms from snapshot bursts (see the listener below).
  let lastFullRenderAt = 0;
  let pendingFullRenderTimer: number | null = null;

  await listen<ManagerSnapshot>("manager-state-changed", (event) => {
    const prevSnapshot = snapshot;
    const nextSnapshot = event.payload;
    // Stack v0.5.7 (item 6): during a pull-to-refresh every account's
    // quota sync emits its own snapshot; re-rendering the whole Messages
    // list per snapshot is what made the pull feel stuck. While a refresh
    // is in flight, just take the newest state and render once at the end.
    if (ptrRefreshing) {
      snapshot = nextSnapshot;
      syncViewModeFromSnapshot(snapshot);
      if (snapshot.activeAccount || !snapshot.switchingAccount) {
        optimisticSwitching = null;
      }
      return;
    }
    if (
      modal.kind === "group" &&
      !modal.saving &&
      prevSnapshot &&
      groupModalVisualSignature(prevSnapshot) === groupModalVisualSignature(nextSnapshot)
    ) {
      snapshot = nextSnapshot;
      syncViewModeFromSnapshot(snapshot);
      if (snapshot.activeAccount || !snapshot.switchingAccount) {
        optimisticSwitching = null;
      }
      return;
    }
    // Stack v0.5.17 (b-1/b-2): streaming-only updates patch the streaming
    // bubbles in place instead of rebuilding the whole DOM — the rebuild
    // destroys the composer textarea mid-typing and drops keystrokes.
    // Anything else arriving while a member streams is coalesced to one
    // render per 900 ms.
    const streamingChanges =
      prevSnapshot && modal.kind === "none"
        ? streamingOnlyChanges(prevSnapshot, nextSnapshot)
        : null;
    if (streamingChanges !== null) {
      if (tryUpdateStreamingBubblesInPlace(nextSnapshot, streamingChanges)) {
        snapshot = nextSnapshot;
        syncAndroidDocumentZoom(clampUiZoomPercent(snapshot.settings.uiZoomPercent));
        syncViewModeFromSnapshot(snapshot);
        if (snapshot.activeAccount || !snapshot.switchingAccount) {
          optimisticSwitching = null;
        }
        return;
      }
    }
    saveScrollPosition();
    snapshot = nextSnapshot;
    syncAndroidDocumentZoom(clampUiZoomPercent(snapshot.settings.uiZoomPercent));
    syncViewModeFromSnapshot(snapshot);
    if (snapshot.activeAccount || !snapshot.switchingAccount) {
      optimisticSwitching = null;
    }
    if (snapshotHasStreamingMessage(nextSnapshot)) {
      if (streamingRenderTimer !== null) return;
      streamingRenderTimer = window.setTimeout(() => {
        streamingRenderTimer = null;
        // Stack v0.5.37 (U5): save scroll fresh before the delayed
        // render, like the 150 ms path below — a scroll made during
        // the 900 ms wait must not snap back. atBottom/forceBottom
        // logic is untouched.
        saveScrollPosition();
        render();
        restoreScrollPosition();
      }, 900);
      return;
    }
    if (streamingRenderTimer !== null) {
      window.clearTimeout(streamingRenderTimer);
      streamingRenderTimer = null;
    }
    // Stack v0.5.35 (R13): rate-limit wholesale renders from snapshot
    // bursts — a turn finishing or a Sync emits several snapshots in
    // quick succession, and rebuilding #app per snapshot is what made
    // the refresh flicker/jump on the phone. Isolated snapshots still
    // render immediately; only bursts coalesce (at most one render per
    // 150 ms), and a pending render is never dropped — it always runs
    // with the latest snapshot.
    const nowMs = Date.now();
    if (nowMs - lastFullRenderAt >= 150) {
      lastFullRenderAt = nowMs;
      render();
      restoreScrollPosition();
    } else if (pendingFullRenderTimer === null) {
      pendingFullRenderTimer = window.setTimeout(() => {
        pendingFullRenderTimer = null;
        lastFullRenderAt = Date.now();
        // Scroll positions are saved fresh here, right before the
        // rebuild — not at snapshot-arrival time — so a scroll the
        // user made while waiting is not snapped back.
        saveScrollPosition();
        render();
        restoreScrollPosition();
      }, 150 - (nowMs - lastFullRenderAt));
    }
  });

  await listen<DownloadNoticeEvent>("download-event", (event) => {
    downloadToast = event.payload;
    clearDownloadToastTimer();
    rerenderPreservingScroll();
    scheduleDownloadToastDismiss();
  });

  const navigateNotificationTarget = async (target: NotificationClickTarget) => {
    if (!target) return;
    if (modal.kind !== "none") {
      await setModal({ kind: "none" });
    }
    if (target.kind === "group" && target.groupId) {
      clearUnreadForTarget(unreadKeyForGroup(target.groupId));
      viewMode = "groups";
      if (snapshot && isMobilePlatform(snapshot.platform)) {
        mobileTab = "messages";
        mobileGroupListOpen = false;
      } else {
        desktopTab = "chats";
      }
      forceChatScrollBottomKeys.add(`group:${target.groupId}`);
      await callCommand("select_group_chat", { groupId: target.groupId });
      return;
    }
    if (target.kind === "direct" && target.providerId && target.accountUuid) {
      const pid = target.providerId as ProviderId;
      clearUnreadForTarget(unreadKeyForAccount(pid, target.accountUuid));
      viewMode = "provider";
      directTopicsOpen = false;
      if (snapshot && !isMobilePlatform(snapshot.platform)) {
        desktopTab = "chats";
      }
      const ok = await callCommand("switch_account", {
        providerId: pid,
        uuid: target.accountUuid,
      });
      if (ok && snapshot && isMobilePlatform(snapshot.platform)) {
        const refreshed = snapshot.accounts.find(
          (a) => a.providerId === pid && a.uuid === target.accountUuid
        );
        const ext = (snapshot.externalAgents ?? []).find((e) => e.id === target.accountUuid);
        if (usesNativeDirectStage(refreshed) || ext) {
          await setModal({ kind: "cue-auth", providerId: pid, uuid: target.accountUuid });
        }
      }
    }
  };

  await listen<NotificationClickTarget>("notification-open-target", (event) => {
    void navigateNotificationTarget(event.payload);
  });

  await listen<AiReplyNotificationPayload>("ai-reply-notify", (event) => {
    const p = event.payload;
    const isFocused = document.hasFocus();
    const viewingSameGroup = Boolean(
      snapshot &&
        p.kind === "group" &&
        p.groupId &&
        viewMode === "groups" &&
        snapshot.activeGroupId === p.groupId &&
        (!isMobilePlatform(snapshot.platform) || !mobileGroupListOpen)
    );
    const viewingSameDirect = Boolean(
      snapshot &&
        p.kind === "direct" &&
        p.providerId &&
        p.accountUuid &&
        viewMode === "provider" &&
        snapshot.activeAccount?.providerId === p.providerId &&
        snapshot.activeAccount?.uuid === p.accountUuid &&
        (!isMobilePlatform(snapshot.platform) || modal.kind === "cue-auth")
    );
    if (p.kind !== "test") {
      const shouldAddUnread =
        p.kind === "group"
          ? !(isFocused && viewingSameGroup)
          : p.kind === "direct"
            ? !(isFocused && viewingSameDirect)
            : false;
      if (shouldAddUnread) {
        if (p.kind === "group" && p.groupId) {
          incrementUnreadForTarget(unreadKeyForGroup(p.groupId));
          rerenderPreservingScroll();
        } else if (p.kind === "direct" && p.providerId && p.accountUuid) {
          incrementUnreadForTarget(unreadKeyForAccount(p.providerId, p.accountUuid));
          rerenderPreservingScroll();
        }
      }
    }
    if (p.kind !== "test" && p.onlyWhenBackground && isFocused && (viewingSameGroup || viewingSameDirect)) {
      return;
    }
    if (p.playSound) {
      playReplyNotificationSound(p.kind === "test");
    }
  });

  await listen<UpdateProgressEvent>("update-progress", (event) => {
    const evt = event.payload;
    updateState.progress = evt;
    if (evt.stage === "error") {
      updateState.error = evt.message;
    }
    if (modal.kind !== "update") {
      return;
    }
    const barEl = document.querySelector<HTMLElement>("#update-progress-bar");
    const textEl = document.querySelector<HTMLElement>("#update-progress-text");
    const pctEl = document.querySelector<HTMLElement>("#update-progress-pct");
    if (barEl && textEl && pctEl && lastRenderedUpdateStage === evt.stage && evt.stage !== "error") {
      textEl.textContent = evt.message;
      pctEl.textContent = formatProgressSummary(evt);
      if (evt.percent === null) {
        barEl.classList.add("indeterminate");
        barEl.style.width = "";
      } else {
        barEl.classList.remove("indeterminate");
        barEl.style.width = `${Math.max(0, Math.min(100, evt.percent))}%`;
      }
      return;
    }
    lastRenderedUpdateStage = evt.stage;
    rerenderPreservingScroll();
  });

  document.addEventListener("click", (ev) => {
    const target = ev.target as HTMLElement | null;
    const anchor = target?.closest<HTMLAnchorElement>("a.md-link[href], a.group-media-file[href]");
    if (!anchor) return;
    const href = anchor.getAttribute("href") ?? "";
    // Stack v0.5.27 (V3): a file card never goes to the webview default
    // (data: URLs open nothing there). Route it to the native open /
    // materialize path; http(s) file links keep the old external open.
    if (anchor.classList.contains("group-media-file")) {
      ev.preventDefault();
      const msgId = anchor.dataset.mediaMsgId;
      const idx = anchor.dataset.mediaIndex ? Number(anchor.dataset.mediaIndex) : NaN;
      if (msgId && Number.isFinite(idx)) {
        void openGroupMediaFile(msgId, idx);
      } else if (/^https?:\/\//i.test(href)) {
        void invoke("open_external_url", { url: href });
      } else {
        setSnapshotNotice(t("文件无法打开"));
      }
      return;
    }
    if (/^https?:\/\//i.test(href)) {
      ev.preventDefault();
      void invoke("open_external_url", { url: href });
    }
  });

  // Stack v0.5.15 (§13d): backdrop-tap-to-close for EVERY modal/popup —
  // a tap whose target IS the overlay itself (not the card inside it)
  // dismisses as CANCEL, never confirm. Registered once here, NOT in
  // bindEvents (which re-runs on every render). While a save is in
  // progress the tap is ignored — "jangan tutup saat simpan berjalan"
  // (the Cancel button is disabled then, too). The full-screen direct
  // chat overlay is excluded: it fills the screen, so an empty-area
  // tap inside the chat must not close it. The mobile group tools
  // drawer closes on a tap outside the drawer (and not on its toggle).
  // Stack v0.5.19 (F5): pure predicate for the group-tools drawer
  // closer. A tap that starts inside the "..." header menu must never
  // close the drawer: the menu item's click handler opens the drawer
  // first, and the document listener (bubble phase) runs after it —
  // without this exception it closed the drawer the item had just
  // opened, so "Pengaturan Grup" looked dead.
  function groupToolsDrawerShouldClose(target: HTMLElement, drawerOpen: boolean): boolean {
    return (
      drawerOpen &&
      !target.closest(".wx-mob-group-tools-drawer") &&
      // Stack v0.5.36 (R18): the settings are a full-screen view now — a
      // tap inside it must never close it (it fills the screen, so there
      // is no "outside" to tap; it closes only via its back button).
      !target.closest(".wx-mob-settings-full") &&
      !target.closest("#mobile-group-tools-toggle-btn") &&
      !target.closest(".wx-mob-header-menu")
    );
  }

  document.addEventListener("click", (ev) => {
    const target = ev.target as HTMLElement | null;
    if (!target) return;
    if (modal.kind !== "none") {
      if (
        target.classList.contains("inline-modal") &&
        !target.classList.contains("direct-fullscreen-overlay")
      ) {
        const busy =
          (modal as { saving?: boolean }).saving === true ||
          (modal as { cookieImporting?: boolean }).cookieImporting ===
            true ||
          (modal.kind === "update" &&
            (updateState.checking || updateState.installing));
        if (!busy) void setModal({ kind: "none" });
      }
      return;
    }
    if (groupToolsDrawerShouldClose(target, mobileGroupToolsOpen)) {
      mobileGroupToolsOpen = false;
      rerenderPreservingScroll();
    }
    // Stack v0.5.18 (c): tapping outside the "..." menu closes it.
    // Stack v0.5.30 (D10): close without rebuilding #app.
    if (
      mobileGroupHeaderMenuOpen &&
      !target.closest(".wx-mob-header-menu") &&
      !target.closest("#mobile-group-tools-toggle-btn")
    ) {
      setMobileHeaderMenuOpen(false);
    }
  });

  window.addEventListener("keydown", async (ev) => {
    if (
      snapshot &&
      !isMobilePlatform(snapshot.platform) &&
      (ev.metaKey || ev.ctrlKey) &&
      !ev.altKey
    ) {
      const isZoomIn =
        ev.key === "=" || ev.key === "+" || ev.code === "Equal" || ev.code === "NumpadAdd";
      const isZoomOut =
        ev.key === "-" || ev.key === "_" || ev.code === "Minus" || ev.code === "NumpadSubtract";
      const isZoomReset = ev.key === "0" || ev.code === "Digit0" || ev.code === "Numpad0";
      if ((isZoomIn || isZoomOut || isZoomReset) && (!ev.shiftKey || isZoomIn)) {
        ev.preventDefault();
        const baseZoom =
          modal.kind === "settings"
            ? modal.uiZoomPercent
            : clampUiZoomPercent(snapshot.settings.uiZoomPercent);
        const nextZoom = isZoomReset
          ? 100
          : clampUiZoomPercent(baseZoom + (isZoomIn ? UI_ZOOM_STEP : -UI_ZOOM_STEP));
        if (modal.kind === "settings") {
          modal.uiZoomPercent = nextZoom;
          const slider = document.querySelector<HTMLInputElement>("#modal-ui-zoom-slider");
          if (slider) slider.value = String(nextZoom);
          const pctEl = document.querySelector("#modal-ui-zoom-pct");
          if (pctEl) pctEl.textContent = `${nextZoom}%`;
          document.querySelectorAll<HTMLButtonElement>("[data-ui-zoom-preset]").forEach((btn) => {
            btn.classList.toggle("active", Number(btn.dataset.uiZoomPreset) === nextZoom);
          });
        }
        void applyFrontendUiZoom(nextZoom, true);
        return;
      }
    }
    if (modal.kind !== "none") {
      if (
        ev.key === "Escape" &&
        !(modal.kind === "add" && modal.saving) &&
        !(modal.kind === "rename" && modal.saving) &&
        !(modal.kind === "group" && modal.saving) &&
        !(modal.kind === "group-knowledge" && modal.saving) &&
        !(modal.kind === "external-agents" && modal.saving) &&
        !(modal.kind === "custom-provider" && modal.saving) &&
        !(modal.kind === "prompt-templates" && modal.saving) &&
        !(modal.kind === "settings" && modal.saving) &&
        !(
          modal.kind === "sync" &&
          (modal.lanShareBusy ||
            modal.lanPullBusy ||
            modal.lanScanBusy ||
            modal.webdavAutoSaving ||
            modal.fileExportBusy ||
            modal.fileImportBusy)
        ) &&
        !(modal.kind === "update" && updateState.installing)
      ) {
        ev.preventDefault();
        await setModal({ kind: "none" });
      }
      return;
    }
    const target = ev.target as HTMLElement | null;
    if (
      target &&
      (target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable)
    ) {
      return;
    }
    if ((ev.metaKey || ev.ctrlKey) && !ev.shiftKey && !ev.altKey) {
      const digit = parseInt(ev.key, 10);
      if (!isNaN(digit) && digit >= 1 && digit <= 9) {
        ev.preventDefault();
        if (!snapshot) return;
        const providerAccounts = snapshot.accounts.filter(
          (a) => a.providerId === snapshot!.selectedProviderId
        );
        const targetAcc = providerAccounts[digit - 1];
        if (targetAcc && !isSameKey(snapshot.activeAccount, targetAcc)) {
          const alreadyWarm = snapshot.warmAccounts.some(
            (k) =>
              k.providerId === targetAcc.providerId && k.uuid === targetAcc.uuid
          );
          await callCommand(
            "switch_account",
            { providerId: targetAcc.providerId, uuid: targetAcc.uuid },
            alreadyWarm ? null : { providerId: targetAcc.providerId, uuid: targetAcc.uuid }
          );
        }
        return;
      }
      if (
        ev.key === "ArrowUp" ||
        ev.key === "ArrowDown" ||
        ev.key === "[" ||
        ev.key === "]"
      ) {
        ev.preventDefault();
        if (!snapshot) return;
        const providerAccounts = snapshot.accounts.filter(
          (a) => a.providerId === snapshot!.selectedProviderId
        );
        if (providerAccounts.length <= 1) return;
        const curIdx = providerAccounts.findIndex((a) =>
          isSameKey(snapshot!.activeAccount, a)
        );
        const delta = ev.key === "ArrowUp" || ev.key === "[" ? -1 : 1;
        const nextIdx =
          (curIdx + delta + providerAccounts.length) % providerAccounts.length;
        const targetAcc = providerAccounts[nextIdx];
        if (targetAcc && !isSameKey(snapshot.activeAccount, targetAcc)) {
          const alreadyWarm = snapshot.warmAccounts.some(
            (k) =>
              k.providerId === targetAcc.providerId && k.uuid === targetAcc.uuid
          );
          await callCommand(
            "switch_account",
            { providerId: targetAcc.providerId, uuid: targetAcc.uuid },
            alreadyWarm ? null : { providerId: targetAcc.providerId, uuid: targetAcc.uuid }
          );
        }
      }
    }
  });

  snapshot = await invoke<ManagerSnapshot>("get_manager_state");
  document.documentElement.dataset.platform = snapshot.platform;
  syncAndroidDocumentZoom(clampUiZoomPercent(snapshot.settings.uiZoomPercent));
  applyTheme();
  await syncNativeLanguage();
  // Stack v0.5.27 (V1/V9): warm the media-cache dir once so group
  // renders can use asset URLs immediately, and check the A3
  // store-load-failed flag for the Me recover/discard banner. Both
  // are fire-and-forget safe when their commands are not yet exposed.
  void getMediaCacheDir();
  void checkStoreLoadFailed();
  syncViewModeFromSnapshot(snapshot);
  if (isMobilePlatform(snapshot.platform)) {
    const syncIosViewport = () => {
      const vv = window.visualViewport;
      if (!vv) return;
      const keyboardVisible = vv.height < window.innerHeight - 80;
      if (keyboardVisible) {
        document.documentElement.style.setProperty("--ios-vv-height", `${Math.round(vv.height)}px`);
        document.documentElement.style.setProperty(
          "--ios-vv-top",
          `${Math.max(0, Math.round(vv.offsetTop))}px`
        );
      } else {
        document.documentElement.style.removeProperty("--ios-vv-height");
        document.documentElement.style.removeProperty("--ios-vv-top");
      }
    };
    const handleRotateOrResize = () => {
      // Stack v0.5.17 (b-3): the CSS max-height can change on rotate/resize.
      cachedGroupComposerMaxHeight = null;
      window.scrollTo(0, 0);
      syncIosViewport();
    };
    syncIosViewport();
    window.visualViewport?.addEventListener("resize", syncIosViewport);
    window.visualViewport?.addEventListener("scroll", syncIosViewport);
    window.addEventListener("resize", handleRotateOrResize);
    window.addEventListener("orientationchange", () => {
      handleRotateOrResize();
      window.setTimeout(handleRotateOrResize, 120);
      window.setTimeout(handleRotateOrResize, 350);
    });
    document.addEventListener("focusout", () => {
      window.setTimeout(handleRotateOrResize, 60);
    });
  }
  render();
  syncDesktopLeftPaneWidthToBackend(true);
  scheduleDesktopLayoutSyncAfterZoom();
  let lastDesktopDrawerEligible = canShowDesktopDrawer();
  const handleDesktopLayoutChange = () => {
    if (!snapshot || isMobilePlatform(snapshot.platform)) return;
    const nextEligible = canShowDesktopDrawer();
    if (nextEligible !== lastDesktopDrawerEligible) {
      lastDesktopDrawerEligible = nextEligible;
      rerenderPreservingScroll();
    } else {
      applyDesktopSidebarDom(false);
    }
    syncDesktopLeftPaneWidthToBackend(false);
  };
  window.addEventListener("resize", handleDesktopLayoutChange);
  window.visualViewport?.addEventListener("resize", handleDesktopLayoutChange);
  void refreshProxyHealth(snapshot.selectedProviderId);
  setTimeout(() => {
    if (isAutoUpdateCheckEnabled()) void runCheckForUpdates(true);
    void checkPendingSharedText();
  }, 3000);
  window.setInterval(() => {
    void maybeAutoCheckForUpdates();
  }, 30 * 60 * 1000);
  window.addEventListener("focus", () => {
    if (clearUnreadForActiveSelection(snapshot)) {
      rerenderPreservingScroll();
    }
    void maybeAutoCheckForUpdates();
    void checkPendingSharedText();
  });
  window.addEventListener("blur", () => {
    hideQuotaHoverPopover();
  });
  document.addEventListener("mousedown", () => {
    hideQuotaHoverPopover();
  });
  document.addEventListener(
    "scroll",
    (ev) => {
      if (!activeQuotaHoverKey || Date.now() < suppressQuotaScrollHideUntil) return;
      const target = ev.target as HTMLElement | null;
      if (target && target.closest?.(".wx-list-scroll, .account-list")) {
        hideQuotaHoverPopover();
      }
    },
    true
  );
  document.addEventListener("mouseover", (ev) => {
    if (!snapshot || isMobilePlatform(snapshot.platform)) return;
    const strip = (ev.target as HTMLElement | null)?.closest<HTMLElement>(
      "[data-quota-hover-provider][data-quota-hover-uuid]"
    );
    if (!strip) return;
    showQuotaHoverPopover(strip);
  });
  document.addEventListener("mouseout", (ev) => {
    if (!activeQuotaHoverKey) return;
    const strip = (ev.target as HTMLElement | null)?.closest<HTMLElement>(
      "[data-quota-hover-provider][data-quota-hover-uuid]"
    );
    if (!strip || !strip.isConnected) return;
    const rel = ev.relatedTarget as HTMLElement | null;
    if (rel && strip.contains(rel)) return;
    hideQuotaHoverPopover();
  });

  window.addEventListener("online", () => {
    void maybeAutoCheckForUpdates();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      if (clearUnreadForActiveSelection(snapshot)) {
        rerenderPreservingScroll();
      }
      void maybeAutoCheckForUpdates();
      void checkPendingSharedText();
    }
  });
}

void bootstrap();
