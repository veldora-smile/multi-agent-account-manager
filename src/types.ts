export type ProviderId = string;
// Stack v0.5.73 (kategori akun): fixed site categories.
export type ProviderCategory = "agent" | "social" | "mail" | "other";
export type AuthState = "unknown" | "authenticated" | "logged_out";
export type ThemeMode = "system" | "light" | "dark";

export interface AccountKey {
  providerId: ProviderId;
  uuid: string;
}

export interface ProviderInfo {
  id: ProviderId;
  name: string;
  shortName: string;
  enabled: boolean;
  statusText: string;
  entryUrl: string;
  homepageUrl: string;
  callbackOrigins: string[];
  verifiedMethods: string[];
  isCustom?: boolean;
  category?: ProviderCategory;
}

export interface WebDavConfig {
  url: string;
  username: string;
  password: string;
  filename: string;
  autoSyncEnabled?: boolean;
  autoPullOnStartup?: boolean;
  autoPushIntervalMins?: number;
  autoIncludeProxy?: boolean;
  syncPassphrase?: string;
  lastSyncAtMs?: number;
  lastRemoteExportedAtMs?: number;
  lastSyncStatus?: string;
}

export interface DirectChatTopic {
  id: string;
  title: string;
  threadUrl?: string | null;
  lastRemoteEventId?: string | null;
  updatedAtMs: number;
  messages: GroupChatMessage[];
}

export interface PromptTemplate {
  id: string;
  shortcut: string;
  title: string;
  content: string;
}

export interface CustomProviderRecord {
  id: string;
  name: string;
  shortName: string;
  entryUrl: string;
  allowedHosts: string[];
  createdAtMs: number;
  category?: ProviderCategory;
}

export interface NotificationClickTarget {
  kind: "direct" | "group" | "test" | string;
  providerId: string | null;
  accountUuid: string | null;
  groupId: string | null;
}

export interface RelayProxyConfig {
  enabled: boolean;
  poolId?: string | null;
  nodeId?: string | null;
  manualUrl?: string | null;
  bypassTun?: boolean;
}

export interface AppSettings {
  minimizeToTray: boolean;
  globalShortcut: string;
  autoApprove: boolean;
  autoApproveSocialPost?: boolean;
  autoApproveEmailSend?: boolean;
  autoApproveCheckout?: boolean;
  // Stack v0.5.70 (tahap 5): absent in old snapshots = on.
  runInBackground?: boolean;
  isolateSameProxyKeepAlive: boolean;
  silentSyncIntervalMins: number;
  enableProtocolTransport?: boolean;
  uiZoomPercent?: number;
  replyNotificationEnabled?: boolean;
  replySoundEnabled?: boolean;
  replySoundPreset?: string;
  replySoundVolume?: number;
  replySoundCustomName?: string | null;
  replySoundCustomDataUrl?: string | null;
  notifyOnlyWhenBackground?: boolean;
  relayProxy?: RelayProxyConfig;
  webdav?: WebDavConfig;
  // Stack v0.5.44 (A4): user provider-section order.
  providerOrder?: string[];
  // Stack v0.5.61: global proxy-pool switch (default off) + one-time
  // risk warning acknowledgement.
  proxyPoolEnabled?: boolean;
  proxyPoolRiskAck?: boolean;
}

export interface AiReplyNotificationPayload {
  kind: "direct" | "group" | "test";
  title: string;
  body: string;
  providerId: string | null;
  accountUuid: string | null;
  groupId: string | null;
  playSound: boolean;
  showPopup: boolean;
  onlyWhenBackground: boolean;
}

export interface ProxyTestResult {
  ok: boolean;
  latencyMs: number;
  statusCode: number | null;
  targetHost: string;
  usedProxy: boolean;
  message: string;
  exitIp?: string;
  exitLocation?: string;
  routeLabel?: string;
}

export interface QuotaDetail {
  planLabel: string;
  planValue: string;
  planSubtext: string | null;
  planUsedPercent: number | null;
  extraLabel: string | null;
  extraValue: string | null;
  extraSubtext: string | null;
  extraUsedPercent: number | null;
  // Stack v0.5.9 (P0-4): structured window kind ("5h" | "day" | "week" |
  // "month") from the backend; null when unknown (fall back to label regexes).
  planWindowKind?: string | null;
  extraWindowKind?: string | null;
}

export interface SubscriptionNode {
  id: string;
  name: string;
  protocol: string;
  server: string;
  port: number;
  outbound: unknown;
  enabled: boolean;
}

export interface ProxyPool {
  id: string;
  name: string;
  proxies: string[];
  timezone: string | null;
  subscriptionUrl?: string | null;
  nodeFilter?: string | null;
  subscriptionNodes?: SubscriptionNode[];
  subscriptionUpdatedAtMs?: number | null;
  bypassTun?: boolean;
}

export interface CueAgentProfile {
  agentUid: string;
  sessionUid: string;
  name: string;
  description?: string | null;
  avatarUrl?: string | null;
  isManus: boolean;
  isCustom?: boolean;
  rolePrompt?: string | null;
}

export interface AccountRecord {
  providerId: ProviderId;
  uuid: string;
  alias: string;
  createdAtMs: number;
  autoAlias: boolean;
  proxyUrl: string | null;
  proxyViaRelay?: boolean;
  proxyPoolId?: string | null;
  proxyPoolNodeId?: string | null;
  timezone: string | null;
  avatarUrl: string | null;
  quotaText: string | null;
  quotaPercent: number | null;
  quotaDetail: QuotaDetail | null;
  authState: AuthState;
  cookieExpiresAtMs: number | null;
  cookieSessionOnly: boolean;
  lightweightChat?: boolean;
  cueAgents?: CueAgentProfile[];
  activeCueAgentUid?: string | null;
  // Stack v0.5.73: per-account endpoint (Mail/Lainnya only). May
  // carry a secret key in the query — mask it, never log/render raw.
  endpointUrl?: string | null;
}

export interface ConflictItem {
  uuid: string;
  providers: ProviderId[];
}

export type GroupReplyStatus =
  | "queued"
  | "sending"
  | "streaming"
  | "conn_down"
  | "waiting_approval"
  | "done"
  | "needs_auth"
  | "error";

export interface GroupSharedSkill {
  id: string;
  name: string;
  description: string;
  content: string;
  enabled: boolean;
}

export interface GroupMemberRole {
  member: AccountKey;
  role: string;
  cueAgentUid?: string | null;
}

export type GroupWorkflowMode = "parallel" | "review" | "a2a_relay" | "ngobrol";

export interface GroupThreadBinding {
  member: AccountKey;
  threadUrl: string;
  updatedAtMs: number;
}

export type ExternalAgentKind = "openai_api" | "local_cli";

export interface ExternalAgentRecord {
  id: string;
  kind: ExternalAgentKind;
  name: string;
  baseUrl: string;
  apiKey: string;
  model: string;
  command: string;
  args: string[];
  workdir: string | null;
  createdAtMs: number;
  // Stack v0.5.43 (B2/B5): per-member image capability toggle (default
  // off — models differ, never guessed) + last known health from a test
  // connection or a real turn. healthStatus: "ok" | "auth_failed" |
  // "failed" (absent/null = never checked).
  supportsImages: boolean;
  healthStatus?: string | null;
  healthCheckedAtMs?: number;
  healthDetail?: string;
  // Stack v0.5.44 (A2/B8): profile photo data URL (<=128KB).
  avatar?: string | null;
  // Stack v0.5.45 (B3): per-member group context budget in chars;
  // absent/null = backend default (48000). Upsert accepts
  // contextBudgetChars (absent keeps stored, 0 clears to default).
  contextBudgetChars?: number | null;
  // Stack v0.5.44 (A3/B9): snapshot carries key presence + last-4
  // hint only; apiKey itself is always empty in snapshots.
  hasApiKey?: boolean;
  apiKeyHint?: string;
}

/** Stack v0.5.43 (B7): upsert_external_agent returns the saved id so
 * callers (wizard "Open chat") never guess by diffing snapshots. */
export interface UpsertExternalAgentResult {
  snapshot: ManagerSnapshot;
  id: string;
}

/** Stack v0.5.43 (B5): test_external_agent result. status mirrors the
 * healthStatus vocabulary ("ok" | "auth_failed" | "failed"). */
export interface TestExternalAgentResult {
  ok: boolean;
  status: string;
  detail: string;
  checkedAtMs: number;
}

export interface SiteAdapterConfig {
  id: string;
  name: string;
  hostPatterns: string[];
  composerSelectors: string[];
  sendButtonSelectors: string[];
  stopButtonSelectors: string[];
  messageListSelectors: string[];
  assistantMessageSelectors: string[];
  newChatSelectors: string[];
  newChatUrl: string | null;
  threadUrlPatterns: string[];
  transientStatusWords: string[];
  chatApiPatterns: string[];
  preferEnterSubmit: boolean;
  asyncAgent?: boolean;
}

export interface SiteAdaptersSnapshot {
  adapters: SiteAdapterConfig[];
  overridePath: string;
  hasOverrides: boolean;
  overrideJson: string;
}

export interface GroupMediaAttachment {
  kind: "image" | "video" | "file" | string;
  url: string;
  mimeType?: string | null;
  name?: string | null;
}

export interface DirectApprovalOption {
  label: string;
  decision: string;
  destructive: boolean;
}

export interface DirectApprovalRequest {
  provider: string;
  approvalId: string;
  conversationId?: string | null;
  dispatchId?: string | null;
  displayHint?: string | null;
  messageRevision?: number | null;
  summary: string;
  options: DirectApprovalOption[];
}

export interface DirectUploadAttachment {
  name: string;
  mimeType: string;
  dataBase64: string;
  size: number;
}

export interface GroupChatMessage {
  id: string;
  role: "user" | "assistant" | string;
  sender: AccountKey | null;
  senderName: string;
  content: string;
  createdAtMs: number;
  status: GroupReplyStatus;
  targets: AccountKey[];
  error: string | null;
  stageLabel?: string | null;
  hopDepth?: number;
  autoRoutedChannel?: string | null;
  media?: GroupMediaAttachment[];
  // Stack v0.5.44 (A1/B11): direct text-file display metadata
  // (name+size); the file body stays inline in content.
  attachments?: Array<{
    uploadId: string;
    name: string;
    mimeType: string;
    size: number;
  }>;
  pendingApproval?: DirectApprovalRequest | null;
  activityLabel?: string | null;
  // Stack v0.5.92: persistent terminal browser result,
  // "completed:{site}" / "failed:{site}".
  activityResult?: string | null;
  // Stack v0.5.6 (item 6): swipe-to-reply quote stored on the user's message.
  replyToMsgId?: string | null;
  replyToSenderName?: string;
  replyToSnippet?: string;
}

export interface GroupChatRecord {
  id: string;
  name: string;
  members: AccountKey[];
  createdAtMs: number;
  messages: GroupChatMessage[];
  sharedContext: string;
  // Stack v0.5.50 (A4): short group rules, always inline each turn (600 chars).
  rules?: string;
  memory: string;
  autoMemory: boolean;
  sharedSkills: GroupSharedSkill[];
  memberRoles: GroupMemberRole[];
  workflowMode?: GroupWorkflowMode;
  maxRelayHops?: number;
  // Stack v0.5.54 (Ngobrol Tahap 1): total replies per Ngobrol round.
  maxChatReplies?: number;
  muted?: boolean;
  // Stack v0.5.8 (item E): members whose replies stay silent.
  mutedMembers?: AccountKey[];
  // Stack v0.5.9 (F-1/F-2): group leader (splits tasks first) + rotating
  // summarizers (take turns posting the round summary).
  leader?: AccountKey | null;
  summarizers?: AccountKey[];
  summarizerIndex?: number;
  // Stack v0.5.10 (R-1): short messages in Review mode get answers from
  // all members (the <=160-char short-circuit is off for this group).
  reviewShortAll?: boolean;
  // Stack v0.5.12 (P1-6): per-group main/side chat. True (default) =
  // Muse + Dot answer from their per-group side chat; false = main chat.
  // Xiaodou stays side-chat; Hark/Cue always main chat.
  useSideChat?: boolean;
  avatar?: string | null;
  threadBindings?: GroupThreadBinding[];
}

export interface CueDirectChatRecord {
  providerId?: ProviderId | null;
  accountUuid: string;
  threadUrl?: string | null;
  activeTopicId?: string | null;
  activeTopicTitle?: string | null;
  archivedTopics?: DirectChatTopic[];
  messages: GroupChatMessage[];
}

export interface AccountPageError {
  providerId: ProviderId;
  uuid: string;
  message: string;
}

export interface ManagerSnapshot {
  /** Stack v0.5.73 tahap 8: backend construction sequence; a snapshot
   * with a lower seq than the applied one is stale and dropped. */
  seq?: number;
  /** Stack v0.5.73 tahap 8: last finished quota refresh (ms, 0/absent
   * = never this session). */
  quotaLastCheckedMs?: number;
  platform: string;
  providers: ProviderInfo[];
  accounts: AccountRecord[];
  selectedProviderId: ProviderId;
  activeAccount: AccountKey | null;
  switchingAccount: AccountKey | null;
  warmAccounts: AccountKey[];
  lastCommitted: AccountKey | null;
  pendingCleanup: AccountKey[];
  conflicts: ConflictItem[];
  notice: string | null;
  modalActive: boolean;
  settings: AppSettings;
  globalShortcutActive: boolean;
  globalShortcutError: string | null;
  groupChats: GroupChatRecord[];
  activeGroupId: string | null;
  externalAgents: ExternalAgentRecord[];
  cueDirectChats?: CueDirectChatRecord[];
  proxyPools?: ProxyPool[];
  accountErrors?: AccountPageError[];
  cueBrowserWaitingUuid?: string | null;
  harkBrowserWaitingUuid?: string | null;
  dotBrowserWaitingUuid?: string | null;
  dotOauthAuthorizeUrl?: string | null;
  officialRelayUrl?: string | null;
  protocolCaptureEnabled?: boolean;
  customProviders?: CustomProviderRecord[];
  promptTemplates?: PromptTemplate[];
  // Stack v0.5.55 (Ngobrol Tahap 2): live Ngobrol rounds (progress
  // k/N + Berhenti button). Empty/absent when no round is running.
  ngobrolRounds?: NgobrolRoundInfo[];
  syncServer?: SyncServerPublicState;
}

export interface NgobrolRoundInfo {
  groupId: string;
  userMsgId: string;
  step: number;
  limit: number;
  closing: boolean;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseNotes: string;
  pubDate: string | null;
  downloadUrl: string | null;
  sha256: string | null;
  filename: string | null;
  size: number | null;
  releasePageUrl: string;
  /** True when the Stack feed could not be reached/parsed: "no update info". */
  feedUnreachable?: boolean;
}

export interface UpdateProgressEvent {
  stage: string;
  downloaded: number;
  total: number | null;
  percent: number | null;
  message: string;
}

export interface DownloadNoticeEvent {
  id: number;
  filename: string;
  status: "started" | "completed" | "failed";
  error?: string | null;
}

export interface ExportSyncBundleResponse {
  filename: string;
  savedPath: string | null;
  downloadId: number | null;
  bundleJson: string;
  accountCount: number;
  cookieAccountCount: number;
}

export interface SyncImportSummary {
  addedAccounts: number;
  updatedAccounts: number;
  importedCookieAccounts: number;
  skippedCookieAccounts: number;
  mergedGroups: number;
  mergedExternalAgents: number;
}

export interface ImportSyncBundleResponse {
  snapshot: ManagerSnapshot;
  summary: SyncImportSummary;
}

export interface LanSyncShareInfo {
  mode?: "lan" | "relay";
  relayUrl?: string | null;
  address: string;
  passphrase: string;
  syncUri: string;
  qrSvg: string;
  expiresAtMs: number;
  maxDownloads: number;
  accountCount: number;
  cookieAccountCount: number;
}

export interface ScanQrResult {
  content: string;
  cancelled: boolean;
}

export interface WebDavTestResult {
  ok: boolean;
  remoteUrl: string;
  fileExists: boolean;
  message: string;
}

export interface WebDavPushResult {
  remoteUrl: string;
  accountCount: number;
  cookieAccountCount: number;
  sizeBytes: number;
}

export interface CommunityQrInfo {
  title: string;
  subtitle: string;
  qrDataUrl: string | null;
  wechatQrDataUrl: string | null;
  wechatId: string;
  telegramUrl: string;
  groupTip: string;
  githubUrl: string;
  updatedAt: string | null;
  source: string;
}

/** Stack v0.5.45 (B10): read_media_preview result. kind/mime are
 * sniffed from content, not the extension. text is the decoded
 * head (256 KB cap) for kind "text"; bytesBase64 carries PDF bytes
 * only at or under the 20 MB cap (tooLargeForBytes above it). */
export interface MediaPreviewResult {
  ok: boolean;
  message: string;
  fileName: string;
  sizeBytes: number;
  mimeType: string;
  kind: "empty" | "text" | "pdf" | "image" | "binary";
  isText: boolean;
  encoding: string;
  text: string | null;
  truncated: boolean;
  bytesBase64: string | null;
  tooLargeForBytes: boolean;
}

export interface SyncServerPublicState {
  serverUrl: string;
  paired: boolean;
  hasKey: boolean;
  lastVersion: number;
  lastSyncAtMs: number;
  lastStatus: string;
}

export interface SyncDiffSummary {
  newAccounts: number;
  changedAccounts: number;
  deletedAccounts: number;
  newGroups: number;
  changedGroups: number;
  deletedGroups: number;
  newMessages: number;
  cookieUpdates: number;
  otherChanges: number;
  remoteVersion: number;
  remoteExportedAtMs: number;
}

export interface SyncServerActionResult {
  snapshot: ManagerSnapshot;
  message: string;
  version: number;
}

export interface SyncPullPreviewResult {
  snapshot: ManagerSnapshot;
  diff: SyncDiffSummary;
}
