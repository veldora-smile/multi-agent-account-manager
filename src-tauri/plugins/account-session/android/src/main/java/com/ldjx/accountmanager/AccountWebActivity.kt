package com.ldjx.accountmanager

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.content.MutableContextWrapper
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.provider.MediaStore
import android.text.Editable
import android.text.TextUtils
import android.text.TextWatcher
import android.util.Base64
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.DownloadListener
import android.webkit.JavascriptInterface
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.HorizontalScrollView
import android.widget.PopupWindow
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Toast
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.URL
import java.net.URLDecoder
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong

internal class BrowserTab(
    var spec: AndroidAccountSessionSpec,
    var view: WebView? = null,
    var pinned: Boolean = false,
    var cold: Boolean = false,
    var lastUrl: String? = null,
    var title: String = "",
    var committedAuthority: String? = null,
    var inputEnabled: Boolean = false,
    var lastTouched: Long = System.currentTimeMillis(),
    var renderGoneCount: Int = 0,
)

class AccountWebActivity : AppCompatActivity() {

    private lateinit var backBtn: Button
    private lateinit var addTabBtn: Button
    private lateinit var menuBtn: Button
    private lateinit var devToolsPanel: AccountDevToolsPanel
    private lateinit var closePopupBtn: Button
    private lateinit var mainWebContainer: FrameLayout
    private lateinit var loadingView: ProgressBar
    private lateinit var popupOverlayRoot: LinearLayout
    private lateinit var popupDomainLabel: TextView
    private lateinit var popupWebContainer: FrameLayout
    private lateinit var downloadBannerRoot: LinearLayout
    private lateinit var downloadBannerText: TextView
    private lateinit var downloadOpenBtn: Button
    private lateinit var downloadDirBtn: Button
    private lateinit var fullscreenContainer: FrameLayout
    private var customView: View? = null
    private var customViewCallback: WebChromeClient.CustomViewCallback? = null

    private var currentSpec: AndroidAccountSessionSpec? = null
    private var mainWebView: WebView? = null
    private var committedAuthority: String? = null
    private var popupWebView: WebView? = null
    private var mainInputEnabled: Boolean = false
    private var popupInputEnabled: Boolean = false
    private var closingFromManager: Boolean = false
    private var capturedIdentityHint: String? = null
    private var pendingFilePathCallback: ValueCallback<Array<Uri>>? = null
    private var pendingWebPermissionRequest: PermissionRequest? = null
    private var pendingWebPermissionAllowedResources: Array<String>? = null
    private val uiHandler = Handler(Looper.getMainLooper())
    private var identityProbeRunnable: Runnable? = null
    private var probeAwaitingConfirm: Boolean = false
    private var consecutiveLoggedOut: Int = 0
    private var loggedOutReported: Boolean = false
    private val downloadExecutor = Executors.newSingleThreadExecutor()
    private val activeSessionGeneration = AtomicLong(1L)
    private val blobLock = Any()
    private val pendingBlobTokens = HashMap<String, BlobInitMeta>()
    private val activeBlobSessions = HashMap<String, BlobTransferSession>()
    private val blobBridge = AndroidBlobDownloadBridge()
    private var downloadBannerHideRunnable: Runnable? = null
    private var lastDownloadedUri: Uri? = null
    private var lastDownloadedMime: String = "*/*"
    private var lastDownloadedFallbackDir: File? = null
    private var proxyOverrideApplied: Boolean = false
    private var ipCheckInFlight: Boolean = false

    // ---- Tahap 1 tab hidup (v0.5.83) ----
    // Satu akun satu tab, maks 4, 1 tampil. currentSpec/mainWebView/
    // committedAuthority/mainInputEnabled adalah cermin tab fokus;
    // tab latar di-freeze (onPause + renderer waived + dilepas dari
    // container) karena ProxyController global per proses: proxy
    // mengikuti tab fokus dan dipasang sebelum tab tujuan di-resume.
    private val tabs = mutableListOf<BrowserTab>()
    private var focusedTab: BrowserTab? = null
    private lateinit var tabBarScroll: HorizontalScrollView
    private lateinit var tabBarRow: LinearLayout
    private var localRevealUuid: String? = null
    private var pendingLoadUrl: String? = null

    private data class BlobInitMeta(
        val generation: Long,
        val defaultName: String,
        val fallbackMime: String,
    )

    private data class BlobTransferSession(
        val token: String,
        val generation: Long,
        val defaultName: String,
        val tempFile: File,
        val stream: FileOutputStream,
        var mimeType: String,
        var hintName: String,
        var totalBytes: Long = 0L,
    )

    private data class SavedDownloadResult(
        val filename: String,
        val mimeType: String,
        val openUri: Uri?,
        val publicDownloads: Boolean,
        val fallbackDir: File?,
    )

    private val fileChooserLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        val callback = pendingFilePathCallback ?: return@registerForActivityResult
        pendingFilePathCallback = null
        if (result.resultCode != RESULT_OK) {
            callback.onReceiveValue(null)
            return@registerForActivityResult
        }
        val data = result.data
        val clip = data?.clipData
        val uris = if (clip != null && clip.itemCount > 0) {
            Array(clip.itemCount) { i -> clip.getItemAt(i).uri }
        } else {
            WebChromeClient.FileChooserParams.parseResult(result.resultCode, data)
        }
        callback.onReceiveValue(uris)
    }

    private val mediaPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { _ ->
        val req = pendingWebPermissionRequest ?: return@registerForActivityResult
        val targetResources = pendingWebPermissionAllowedResources ?: emptyArray()
        pendingWebPermissionRequest = null
        pendingWebPermissionAllowedResources = null
        val granted = targetResources.filter { res ->
            when (res) {
                PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID -> true
                PermissionRequest.RESOURCE_AUDIO_CAPTURE ->
                    ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                PermissionRequest.RESOURCE_VIDEO_CAPTURE ->
                    ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
                else -> false
            }
        }.toTypedArray()
        if (granted.isNotEmpty()) {
            runCatching { req.grant(granted) }.onFailure { runCatching { req.deny() } }
        } else {
            runCatching { req.deny() }
        }
    }

    companion object {
        private const val BROWSER_PREFS = "account_browser_prefs"
        private const val IP_CHECK_TOKEN = "stack-ip-check"
        private const val DESKTOP_USER_AGENT =
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 " +
                "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
        private const val QUOTA_HOOK_INIT_SCRIPT = """
            (() => {
              try {
                if (location.protocol !== 'https:') return;
                if (window !== window.top) return;
                if (window.__maamNetHooked) return;
                window.__maamNetHooked = true;
                const initHost = (location.hostname || '').toLowerCase();
                const isPrimaryHost = initHost === 'muse.ai' || initHost.endsWith('.muse.ai') || initHost === 'app.hark.com' || initHost.endsWith('.hark.com') || initHost === 'cue.im' || initHost.endsWith('.cue.im') || initHost === 'manus.im' || initHost.endsWith('.manus.im') || initHost === 'doubao.com' || initHost.endsWith('.doubao.com');
                const setQuota = (text, pct) => {
                  if (!text) return;
                  const cleanPct = typeof pct === 'number' && Number.isFinite(pct)
                    ? Math.max(0, Math.min(100, Math.round(pct)))
                    : null;
                  const obj = { text: String(text).slice(0, 48), pct: cleanPct };
                  window.__maamQuota = obj;
                  try { localStorage.setItem('__maam_cached_quota__', JSON.stringify(obj)); } catch (_) {}
                };
                const saveDetail = (detail) => {
                  if (!detail || !detail.planLabel) return;
                  window.__maamQuotaDetail = detail;
                  try { localStorage.setItem('__maam_cached_quota_detail_v2__', JSON.stringify(detail)); } catch (_) {}
                  const rem = typeof detail.planUsedPercent === 'number'
                    ? Math.max(0, Math.min(100, 100 - detail.planUsedPercent))
                    : null;
                  setQuota(detail.planValue || detail.planLabel, rem);
                };
                const formatHarkReset = (iso) => {
                  if (!iso || typeof iso !== 'string') return null;
                  const d = new Date(iso);
                  if (Number.isNaN(d.getTime())) return null;
                  const pad = (n) => String(n).padStart(2, '0');
                  const hhmm = pad(d.getHours()) + ':' + pad(d.getMinutes());
                  const now = new Date();
                  const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
                  const targetStart = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
                  const diffDays = Math.round((targetStart - todayStart) / 86400000);
                  if (diffDays === 0) return '今天 ' + hhmm + ' 重置';
                  if (diffDays === 1) return '明天 ' + hhmm + ' 重置';
                  if (d.getFullYear() === now.getFullYear()) {
                    return (d.getMonth() + 1) + '月' + d.getDate() + '日 ' + hhmm + ' 重置';
                  }
                  return d.getFullYear() + '年' + (d.getMonth() + 1) + '月' + d.getDate() + '日 ' + hhmm + ' 重置';
                };
                const mapHarkSub = (node) => {
                  if (!(location.hostname || '').toLowerCase().endsWith('hark.com')) return null;
                  if (!node || typeof node !== 'object') return null;
                  const meters = (node.meters && typeof node.meters === 'object' ? (node.meters.harkTokens || node.meters) : null)
                    || (node.harkTokens && typeof node.harkTokens === 'object' ? node.harkTokens : null)
                    || (('dailyLimit' in node || 'poolLimit' in node) ? node : null);
                  if (meters && typeof meters === 'object' && (typeof meters.dailyLimit === 'number' || typeof meters.poolLimit === 'number')) {
                    const rawPlan = (node.plan && typeof node.plan === 'object' && typeof node.plan.name === 'string' && node.plan.name.trim())
                      || (typeof node.planName === 'string' && node.planName.trim())
                      || (typeof node.plan === 'string' && node.plan.trim())
                      || '';
                    const shortPlan = rawPlan.replace(/^hark\s+/i, '').trim();
                    const hasDaily = typeof meters.dailyLimit === 'number' && meters.dailyLimit > 0 && typeof meters.dailyUsed === 'number';
                    const hasMonthly = typeof meters.poolLimit === 'number' && meters.poolLimit > 0 && typeof meters.poolUsed === 'number';
                    if (hasDaily || hasMonthly) {
                      const dailyPct = hasDaily ? Math.max(0, Math.min(100, Math.round((meters.dailyUsed / meters.dailyLimit) * 100))) : null;
                      const monthlyPct = hasMonthly ? Math.max(0, Math.min(100, Math.round((meters.poolUsed / meters.poolLimit) * 100))) : null;
                      if (hasDaily) {
                        return {
                          planLabel: shortPlan ? (shortPlan + ' · 每日') : '每日上限',
                          planValue: '已使用 ' + dailyPct + '%',
                          planSubtext: formatHarkReset(meters.dailyResetsAt),
                          planUsedPercent: dailyPct,
                          extraLabel: hasMonthly ? '每月上限' : null,
                          extraValue: hasMonthly ? ('已使用 ' + monthlyPct + '%') : null,
                          extraSubtext: hasMonthly ? formatHarkReset(meters.poolResetsAt) : null,
                          extraUsedPercent: monthlyPct
                        };
                      }
                      return {
                        planLabel: shortPlan ? (shortPlan + ' · 每月') : '每月上限',
                        planValue: '已使用 ' + monthlyPct + '%',
                        planSubtext: formatHarkReset(meters.poolResetsAt),
                        planUsedPercent: monthlyPct,
                        extraLabel: null,
                        extraValue: null,
                        extraSubtext: null,
                        extraUsedPercent: null
                      };
                    }
                  }
                  const u = node.usage || node.billing || node.credits || node.subscription || node;
                  if (!u || typeof u !== 'object' || 'page' in u || 'items' in u || 'messages' in u) return null;
                  const rem = u.remaining ?? u.remaining_credits ?? u.remainingCredits ?? u.credits_remaining ?? u.creditsRemaining ?? u.balance ?? u.creditBalance ?? u.left;
                  const tot = u.total ?? u.limit ?? u.total_credits ?? u.totalCredits ?? u.max ?? u.allowance;
                  const used = u.used ?? u.used_credits ?? u.usedCredits ?? u.consumed;
                  const planName = u.plan_name || u.planName || u.plan || node.plan_name || node.planName || node.plan || (typeof node.tier === 'string' ? node.tier : null) || (typeof u.name === 'string' ? u.name : null) || 'Hark 额度';
                  if (typeof rem === 'number' || typeof used === 'number') {
                    let usedPct = null;
                    let planVal = '';
                    if (typeof tot === 'number' && tot > 0) {
                      const actualUsed = typeof used === 'number' ? used : (tot - (typeof rem === 'number' ? rem : 0));
                      usedPct = Math.max(0, Math.min(100, Math.round((actualUsed / tot) * 100)));
                      planVal = '已使用 ' + usedPct + '%';
                    } else if (typeof rem === 'number') {
                      planVal = '剩余 ' + rem;
                    }
                    const resetsAt = u.resets_at ?? u.resetsAt;
                    return {
                      planLabel: String(planName),
                      planValue: planVal,
                      planSubtext: resetsAt ? ('将在 ' + new Date(resetsAt).toLocaleDateString() + ' 重置') : (u.period ? ('周期: ' + u.period) : null),
                      planUsedPercent: usedPct,
                      extraLabel: null,
                      extraValue: null,
                      extraSubtext: null,
                      extraUsedPercent: null
                    };
                  }
                  return null;
                };
                const mapSub = (node) => {
                  if (!node || typeof node !== 'object') return null;
                  const harkRes = mapHarkSub(node);
                  if (harkRes) return harkRes;
                  const s = (node.subscription && typeof node.subscription === 'object' && node.subscription.usage)
                    ? node.subscription
                    : node;
                  const u = s.usage;
                  if (!u || typeof u !== 'object') return null;
                  if (!('state' in u) && !('percentUsed' in u) && !('percent_used' in u) && !('quotaStatus' in u) && !('quota_status' in u)) {
                    return null;
                  }
                  const subType = s.subscriptionType || s.subscription_type || '';
                  const tierName = (s.tier && typeof s.tier.name === 'string' && s.tier.name.trim()) || '';
                  const planLabel = (typeof s.usageRowLabel === 'string' && s.usageRowLabel.trim())
                    || (typeof s.usage_row_label === 'string' && s.usage_row_label.trim())
                    || tierName
                    || (subType === 'PAID' ? '订阅版' : subType === 'COMPLIMENTARY' ? '赠送版' : subType === 'FREE' ? '免费版' : '基础额度');
                  const rawPct = typeof u.percentUsed === 'number' ? u.percentUsed : u.percent_used;
                  const qStatus = u.quotaStatus || u.quota_status || '';
                  let planUsedPercent = null;
                  if (u.state !== 'UNLIMITED' && typeof rawPct === 'number' && Number.isFinite(rawPct)) {
                    planUsedPercent = Math.max(0, Math.min(100, Math.round(rawPct)));
                  } else if (qStatus === 'DEPLETED') {
                    planUsedPercent = 100;
                  }
                  const rawVal = (typeof s.usageRowValueLabel === 'string' && s.usageRowValueLabel.trim())
                    || (typeof s.usage_row_value_label === 'string' && s.usage_row_value_label.trim())
                    || '';
                  const planValue = rawVal
                    || (u.state === 'UNLIMITED' ? '无限额度'
                      : planUsedPercent !== null ? ('已使用 ' + planUsedPercent + '%')
                      : qStatus === 'DEPLETED' ? '已用尽'
                      : qStatus === 'LOW' ? '额度偏低'
                      : '额度充足');
                  let planSubtext = (typeof s.statusSubtitle === 'string' && s.statusSubtitle.trim())
                    || (typeof s.status_subtitle === 'string' && s.status_subtitle.trim())
                    || (typeof s.usageRowFooter === 'string' && s.usageRowFooter.trim())
                    || (typeof s.usage_row_footer === 'string' && s.usage_row_footer.trim())
                    || null;
                  if (!planSubtext) {
                    const rawReset = u.resetsAt ?? u.resets_at;
                    if (typeof rawReset === 'number' && rawReset > 1000000000) {
                      const ms = rawReset > 100000000000 ? rawReset : rawReset * 1000;
                      const d = new Date(ms);
                      if (!Number.isNaN(d.getTime())) {
                        planSubtext = '将在 ' + (d.getMonth() + 1) + '月' + d.getDate() + '日重置';
                      }
                    }
                  }
                  const topupVal = (typeof s.topupRowValueLabel === 'string' && s.topupRowValueLabel.trim())
                    || (typeof s.topup_row_value_label === 'string' && s.topup_row_value_label.trim())
                    || '';
                  const topupBal = typeof s.topupBalance === 'number' ? s.topupBalance : s.topup_balance;
                  const topupTot = typeof s.topupTotal === 'number' ? s.topupTotal : s.topup_total;
                  let extraLabel = null;
                  let extraValue = null;
                  let extraSubtext = null;
                  let extraUsedPercent = null;
                  if (topupVal || (typeof topupTot === 'number' && topupTot > 0)) {
                    extraLabel = (typeof s.topupRowLabel === 'string' && s.topupRowLabel.trim())
                      || (typeof s.topup_row_label === 'string' && s.topup_row_label.trim())
                      || '额外的使用额度';
                    if (typeof topupTot === 'number' && topupTot > 0 && typeof topupBal === 'number') {
                      extraUsedPercent = Math.max(0, Math.min(100, Math.round(((topupTot - topupBal) / topupTot) * 100)));
                    }
                    extraValue = topupVal || (extraUsedPercent !== null ? ('已使用 ' + extraUsedPercent + '%') : null);
                    extraSubtext = '从不过期';
                  }
                  return {
                    planLabel,
                    planValue,
                    planSubtext,
                    planUsedPercent,
                    extraLabel,
                    extraValue,
                    extraSubtext,
                    extraUsedPercent
                  };
                };
                window.__maamMapSub = mapSub;
                window.__maamSaveDetail = saveDetail;
                window.__maamRefreshHarkQuota = async (force) => {
                  if (window.__maamQuotaInflight) return;
                  const now = Date.now();
                  if (!force && window.__maamQuotaFetchedAt && now - window.__maamQuotaFetchedAt < 90000) return;
                  const curHost = (location.hostname || '').toLowerCase();
                  if (curHost !== 'app.hark.com' && !curHost.endsWith('.hark.com')) return;
                  window.__maamQuotaInflight = true;
                  try {
                    const fetchFn = window.__maamOrigFetch || window.fetch;
                    const res = await fetchFn.call(window, '/api/billing/summary', {
                      credentials: 'include',
                      headers: { Accept: 'application/json' }
                    });
                    if (res && res.ok) {
                      const data = await res.json();
                      const mapped = mapHarkSub(data);
                      if (mapped) {
                        window.__maamQuotaFetchedAt = Date.now();
                        saveDetail(mapped);
                      }
                    }
                    if (!window.__maamApiEmail) {
                      try {
                        const profRes = await fetchFn.call(window, '/api/profile', {
                          credentials: 'include',
                          headers: { Accept: 'application/json' }
                        });
                        if (profRes && profRes.ok) {
                          const prof = await profRes.json();
                          if (prof && typeof prof.email === 'string' && prof.email.includes('@')) {
                            window.__maamApiEmail = prof.email.trim().toLowerCase();
                          }
                        }
                      } catch (_) {}
                    }
                  } catch (_) {
                  } finally {
                    window.__maamQuotaInflight = false;
                  }
                };
                const inspectNode = (node, depth, skipSub) => {
                  if (!node || typeof node !== 'object' || depth > 6) return;
                  if (Array.isArray(node)) {
                    for (let i = 0; i < node.length && i < 15; i++) inspectNode(node[i], depth + 1, skipSub);
                    return;
                  }
                  if (typeof node.email === 'string' && /^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$/.test(node.email.trim())) {
                    window.__maamApiEmail = node.email.trim().toLowerCase();
                  }
                  let nextSkipSub = Boolean(skipSub);
                  if (!nextSkipSub) {
                    const mapped = mapSub(node);
                    if (mapped) {
                      saveDetail(mapped);
                      nextSkipSub = true;
                    }
                  }
                  const remCredits = node.remaining_credits ?? node.credits_remaining ?? node.credit_balance ?? node.quota_remaining;
                  if (typeof remCredits === 'number' && Number.isFinite(remCredits)) {
                    const total = node.total_credits ?? node.monthly_limit ?? node.quota_limit;
                    if (typeof total === 'number' && total > 0) {
                      const pct = Math.max(0, Math.min(100, Math.round((remCredits / total) * 100)));
                      setQuota('剩余 ' + remCredits + '/' + total, pct);
                    } else {
                      setQuota('剩余额度 ' + remCredits, null);
                    }
                  }
                  if (node.code === 'out_of_credits' || node.error === 'rate_limit_exceeded') {
                    setQuota('额度已用尽', 0);
                  }
                  const keys = Object.keys(node);
                  for (let i = 0; i < keys.length && i < 24; i++) {
                    const v = node[keys[i]];
                    if (v && typeof v === 'object') inspectNode(v, depth + 1, nextSkipSub);
                  }
                };
                const inspectText = (txt) => {
                  if (typeof txt !== 'string' || txt.length < 2 || txt.length > 600000) return;
                  if (!/percent_used|percentUsed|quota_status|quotaStatus|usage_row_value_label|usageRowValueLabel|topup_balance|topupBalance|remaining_credits|credit_balance|out_of_credits|UNLIMITED|email|credits|allowance|balance|usage|tokens|billing|subscription|harkTokens|dailyLimit|dailyUsed|poolLimit|poolUsed|dailyResetsAt|poolResetsAt|meters/i.test(txt)) return;
                  try {
                    inspectNode(JSON.parse(txt), 0, false);
                    return;
                  } catch (_) {}
                  const lines = txt.split('\n');
                  for (let i = 0; i < lines.length && i < 80; i++) {
                    const idx = lines[i].indexOf(':');
                    if (idx > 0 && idx < 12) {
                      const rest = lines[i].slice(idx + 1).trim();
                      if (rest.startsWith('{') || rest.startsWith('[')) {
                        try { inspectNode(JSON.parse(rest), 0, false); } catch (_) {}
                      }
                    }
                  }
                };
                if (isPrimaryHost) {
                  const origFetch = window.fetch;
                  if (typeof origFetch === 'function') {
                    window.__maamOrigFetch = origFetch;
                    window.fetch = function(...args) {
                      const reqUrl = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
                      const p = origFetch.apply(this, args);
                      p.then((res) => {
                        try {
                          const ct = (res.headers && res.headers.get('content-type')) || '';
                          if (!ct.includes('event-stream') && !ct.includes('ndjson') && !ct.includes('stream') && (ct.includes('json') || ct.includes('text'))) {
                            res.clone().text().then(inspectText).catch(() => {});
                          }
                          if (reqUrl.includes('/api/messages') && initHost.endsWith('hark.com')) {
                            clearTimeout(window.__maamPostHarkChatTimer);
                            window.__maamPostHarkChatTimer = setTimeout(() => {
                              if (typeof window.__maamRefreshHarkQuota === 'function') {
                                window.__maamRefreshHarkQuota(true);
                              }
                            }, 6000);
                          }
                        } catch (_) {}
                      }).catch(() => {});
                      return p;
                    };
                  }
                  const OrigWS = window.WebSocket;
                  const skipWsHook = initHost === 'muse.ai' || initHost.endsWith('.muse.ai');
                  if (!skipWsHook && typeof OrigWS === 'function') {
                    window.WebSocket = new Proxy(OrigWS, {
                      construct(target, args, newTarget) {
                        const ws = Reflect.construct(target, args, newTarget);
                        ws.addEventListener('message', (ev) => {
                          if (typeof ev.data === 'string') inspectText(ev.data);
                        });
                        return ws;
                      }
                    });
                  }
                }
                if (!window.__maamDownloadNameHooked) {
                  window.__maamDownloadNameHooked = true;
                  document.addEventListener('click', (ev) => {
                    try {
                      const a = ev.target && ev.target.closest ? ev.target.closest('a[href]') : null;
                      if (!a) return;
                      const dl = a.getAttribute('download');
                      const href = a.href || a.getAttribute('href') || '';
                      if (dl !== null || href.startsWith('blob:') || href.startsWith('data:')) {
                        window.__maamLastDownload = { url: href, name: (dl || '').trim(), ts: Date.now() };
                      }
                    } catch (_) {}
                  }, true);
                }
              } catch (_) {}
            })();
        """

        private const val ANDROID_DOWNLOAD_BRIDGE_NAME = "__maamAndroidDownload"
        private const val MAX_BLOB_DOWNLOAD_BYTES = 256L * 1024L * 1024L

        private val DOWNLOAD_HINT_EXTENSIONS = setOf(
            "pdf", "zip", "rar", "7z", "tar", "gz", "tgz",
            "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico",
            "mp4", "mov", "webm", "mkv", "avi", "mp3", "wav", "m4a", "ogg", "flac",
            "csv", "tsv", "json", "txt", "md", "xml", "yaml", "yml",
            "doc", "docx", "xls", "xlsx", "ppt", "pptx", "apk",
        )

        private fun sanitizeAndroidUserAgent(raw: String): String {
            return raw
                .replace("; wv)", ")")
                .replace(Regex("""Version/\d+(?:\.\d+)*\s+"""), "")
        }

        private fun parseContentDispositionFilename(header: String?): String? {
            if (header.isNullOrBlank()) return null
            val extMatch = Regex("""filename\*\s*=\s*(?:UTF-8|utf-8)''([^;\r\n]+)""").find(header)
            if (extMatch != null) {
                val decoded = runCatching {
                    URLDecoder.decode(extMatch.groupValues[1].trim().trim('"', '\''), "UTF-8")
                }.getOrNull()?.trim()
                if (!decoded.isNullOrEmpty()) return decoded
            }
            val plainMatch = Regex("""filename\s*=\s*(?:"([^"\r\n]+)"|([^;\r\n]+))""", RegexOption.IGNORE_CASE).find(header)
            val raw = plainMatch?.groupValues?.get(1)?.ifEmpty { plainMatch.groupValues[2] }?.trim()
            return raw?.trim('"', '\'')?.takeIf { it.isNotEmpty() }
        }

        private fun sanitizeDownloadFilename(rawName: String?, mimeType: String?): String {
            val cleaned = (rawName ?: "")
                .substringAfterLast('/')
                .substringAfterLast('\\')
                .replace(Regex("""[\r\n\t\u0000-\u001F]"""), "")
                .replace(Regex("""[:*?"<>|]"""), "_")
                .trim()
                .trimStart('.')
            val base = if (cleaned.isEmpty()) "download_${System.currentTimeMillis()}" else cleaned
            val cleanMime = mimeType?.substringBefore(';')?.trim()?.lowercase().orEmpty()
            val hasExt = base.contains('.') && base.substringAfterLast('.').length in 1..8
            if (!hasExt && cleanMime.isNotEmpty() && cleanMime != "application/octet-stream") {
                val ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(cleanMime)
                if (!ext.isNullOrEmpty()) {
                    return "$base.$ext"
                }
            }
            return base
        }

        private fun resolveMimeType(filename: String, declaredMime: String?): String {
            val trimmed = declaredMime?.substringBefore(';')?.trim()?.lowercase().orEmpty()
            if (trimmed.isNotEmpty() && trimmed != "application/octet-stream") {
                return trimmed
            }
            val ext = filename.substringAfterLast('.', "").lowercase()
            if (ext.isNotEmpty()) {
                MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)?.let { return it }
            }
            return trimmed.ifEmpty { "application/octet-stream" }
        }

        private fun shouldInterceptUrlAsDownload(uri: Uri?, isRedirect: Boolean): Boolean {
            if (uri == null) return false
            val scheme = uri.scheme?.lowercase().orEmpty()
            if (scheme == "data") return true
            if (scheme != "https" && scheme != "http") return false
            val queryNames = runCatching { uri.queryParameterNames }.getOrDefault(emptySet())
            if (queryNames.any {
                    it.equals("response-content-disposition", ignoreCase = true) ||
                        it.equals("rscd", ignoreCase = true) ||
                        it.equals("download", ignoreCase = true)
                }
            ) {
                return true
            }
            val disp = runCatching { uri.getQueryParameter("response-content-disposition") }.getOrNull().orEmpty()
            if (disp.contains("attachment", ignoreCase = true)) {
                return true
            }
            if (isRedirect) {
                val lastSeg = uri.lastPathSegment.orEmpty().lowercase()
                val ext = lastSeg.substringAfterLast('.', "")
                if (ext in DOWNLOAD_HINT_EXTENSIONS) {
                    return true
                }
            }
            return false
        }

        private fun isSameSiteOrAllowedHost(initialHost: String?, targetHost: String?, allowedHosts: List<String>): Boolean {
            if (initialHost.isNullOrBlank() || targetHost.isNullOrBlank()) return false
            val a = initialHost.lowercase()
            val b = targetHost.lowercase()
            if (a == b) return true
            for (allowed in allowedHosts) {
                if (allowed == "*") continue
                val clean = allowed.lowercase()
                val aMatch = a == clean || a.endsWith(".$clean")
                val bMatch = b == clean || b.endsWith(".$clean")
                if (aMatch && bMatch) return true
            }
            return false
        }

        private const val IDENTITY_PROBE_SCRIPT = QUOTA_HOOK_INIT_SCRIPT + """
            (() => {
              try {
                if (!window.__maamHooked) {
                  window.__maamHooked = true;
                  const saveVal = (el) => {
                    if (!el || typeof el.value !== 'string') return;
                    const v = el.value.trim();
                    if (/^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$/.test(v)) {
                      window.__maamTyped = v.toLowerCase();
                      try { sessionStorage.setItem('__maam_typed_identity__', window.__maamTyped); } catch (_) {}
                    }
                  };
                  document.addEventListener('input', (e) => saveVal(e.target), true);
                  document.addEventListener('change', (e) => saveVal(e.target), true);
                }
                document.querySelectorAll('input').forEach((el) => {
                  const v = (el.value || '').trim();
                  if (/^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}$/.test(v)) {
                    window.__maamTyped = v.toLowerCase();
                    try { sessionStorage.setItem('__maam_typed_identity__', window.__maamTyped); } catch (_) {}
                  }
                });
                let typed = window.__maamTyped || '';
                try { typed = typed || sessionStorage.getItem('__maam_typed_identity__') || ''; } catch (_) {}
                const host = (location.hostname || '').toLowerCase();
                const path = (location.pathname || '').toLowerCase();
                const isCustom = Boolean(window.__maamIsCustom);
                const customHost = (window.__maamCustomHost || '').toLowerCase();
                const matchesDomain = (h, d) => Boolean(d) && (h === d || h.endsWith('.' + d));
                const baseDomain = (h) => {
                  const parts = (h || '').split('.').filter(Boolean);
                  return parts.length >= 2 ? parts.slice(-2).join('.') : h;
                };
                const customBase = isCustom ? baseDomain(customHost) : '';
                const isPrimary = isCustom
                  ? (matchesDomain(host, customHost) || matchesDomain(host, customBase))
                  : (host === 'muse.ai' || host.endsWith('.muse.ai') || host === 'app.hark.com' || host.endsWith('.hark.com') || host === 'cue.im' || host.endsWith('.cue.im') || host === 'manus.im' || host.endsWith('.manus.im') || host === 'doubao.com' || host.endsWith('.doubao.com'));
                const isExternalLoginHost =
                  host === 'meta.com' || host.endsWith('.meta.com') ||
                  host === 'facebook.com' || host.endsWith('.facebook.com') ||
                  host === 'appleid.apple.com' ||
                  (isCustom && (
                    matchesDomain(host, 'auth.openai.com') ||
                    matchesDomain(host, 'auth0.openai.com') ||
                    matchesDomain(host, 'accounts.anthropic.com') ||
                    matchesDomain(host, 'accounts.x.ai') ||
                    matchesDomain(host, 'login.microsoftonline.com') ||
                    matchesDomain(host, 'login.live.com') ||
                    matchesDomain(host, 'accounts.google.com')
                  ));
                const makeLoggedOut = () => {
                  window.__maamQuota = null;
                  window.__maamQuotaDetail = null;
                  try {
                    localStorage.removeItem('__maam_cached_quota__');
                    localStorage.removeItem('__maam_cached_quota_detail_v2__');
                  } catch (_) {}
                  return JSON.stringify({ auth: false, loggedOut: true, typed, email: '' });
                };
                const makeLoading = () => JSON.stringify({ auth: false, loggedOut: false, typed, email: '' });
                if (document.readyState === 'loading') {
                  return makeLoading();
                }
                const loginInputs = document.querySelectorAll('input[type="email"], input[type="password"], input[autocomplete="one-time-code"], input[placeholder*="邮箱"], input[placeholder*="手机"], input[placeholder*="email" i], input[placeholder*="phone" i]');
                const hasVisibleLoginInput = () => {
                  for (const inp of loginInputs) {
                    if (inp.disabled || inp.readOnly) continue;
                    const r = inp.getBoundingClientRect();
                    if (r.width > 20 && r.height > 15) return true;
                  }
                  return false;
                };
                const hasChatComposer = Array.from(document.querySelectorAll('textarea, [contenteditable="true"]')).some((el) => {
                  if (el.disabled || el.readOnly) return false;
                  const r = el.getBoundingClientRect();
                  return r.width > 120 && r.height > 20;
                });
                if (isExternalLoginHost) {
                  if (/^\/(login|signin|signup|auth)\b/.test(path) || hasVisibleLoginInput()) {
                    return makeLoggedOut();
                  }
                  return makeLoading();
                }
                if (!isPrimary) {
                  return makeLoading();
                }
                if (host === 'cue.im' || host.endsWith('.cue.im')) {
                  const hasCueTok = /(?:^|;\s*)(?:cue_session_id|session_id)=[^;]+/.test(document.cookie || '');
                  if (path === '/' || path === '') {
                    if (!hasCueTok) {
                      location.replace('/login?from=desktop&type=signIn&desktopAgents=1&redirectUrl=' + encodeURIComponent('https://cue.im/login-success?desktopAgents=1&agentsScheme=cue'));
                      return makeLoggedOut();
                    }
                    location.replace('/login-success?desktopAgents=1&agentsScheme=cue');
                    return makeLoading();
                  }
                }
                if (/^\/(login|signin|signup|auth|sso|verify-phone)(?:\/|$)/.test(path)) {
                  return makeLoggedOut();
                }
                const bodyText = (document.body && document.body.innerText) || '';
                const isDomLoginSuspected =
                  (!hasChatComposer && !/^\/(settings|profile|account)\b/.test(path) && hasVisibleLoginInput()) ||
                  (!hasChatComposer && /登录或创建账户|Log in or sign up|Sign in to|登录以继续|通过 Google 继续|Continue with Google|通过 Apple 继续|Continue with Apple/i.test(bodyText));
                if (isDomLoginSuspected) {
                  if (host.endsWith('muse.ai')) {
                    const mState = window.__maamMuseAuth || (window.__maamMuseAuth = { status: 'unknown', checkedAt: 0, inflight: false });
                    const nowMuseTs = Date.now();
                    if (!mState.inflight && (!mState.checkedAt || nowMuseTs - mState.checkedAt > 8000)) {
                      mState.inflight = true;
                      const fetchFn = window.__maamOrigFetch || window.fetch;
                      fetchFn.call(window, '/api/auth/check', {
                        method: 'POST',
                        credentials: 'include',
                        cache: 'no-store'
                      }).then(r => {
                        mState.checkedAt = Date.now();
                        if (r && (r.status === 401 || r.status === 403)) {
                          mState.status = 'invalid';
                        } else if (r && r.ok) {
                          mState.status = 'ok';
                        }
                      }).catch(() => {
                        mState.checkedAt = Date.now();
                      }).finally(() => {
                        mState.inflight = false;
                      });
                    }
                    if (mState.status === 'invalid') {
                      return makeLoggedOut();
                    }
                    if (mState.status !== 'ok') {
                      return makeLoading();
                    }
                  } else {
                    return makeLoggedOut();
                  }
                }
                if (document.readyState !== 'complete') {
                  return makeLoading();
                }
                if (host === 'doubao.com' || host.endsWith('.doubao.com')) {
                  const dbState = window.__maamDoubaoAuth || (window.__maamDoubaoAuth = { status: 'unknown', checkedAt: 0, inflight: false, name: '', avatar: '' });
                  const nowTs = Date.now();
                  if (!dbState.inflight && (!dbState.checkedAt || nowTs - dbState.checkedAt > 8000)) {
                    dbState.inflight = true;
                    const fetchFn = window.__maamOrigFetch || window.fetch;
                    fetchFn.call(window, 'https://www.doubao.com/passport/account/info/v2/?aid=1068172', {
                      credentials: 'include',
                      cache: 'no-store'
                    }).then(r => (r && r.ok ? r.json() : null)).then(j => {
                      dbState.checkedAt = Date.now();
                      const uid = j && j.data && j.data.user_id_str ? String(j.data.user_id_str).trim() : '';
                      if (j && j.message === 'success' && uid) {
                        dbState.status = 'ok';
                        dbState.name = String(j.data.screen_name || j.data.name || j.data.mobile || '').trim();
                        dbState.avatar = String(j.data.avatar_url || '').trim();
                      } else {
                        dbState.status = 'invalid';
                      }
                    }).catch(() => {
                      dbState.checkedAt = Date.now();
                    }).finally(() => {
                      dbState.inflight = false;
                    });
                  }
                  if (dbState.status === 'invalid') {
                    return makeLoggedOut();
                  }
                  if (dbState.status !== 'ok') {
                    return makeLoading();
                  }
                  return JSON.stringify({ auth: true, loggedOut: false, typed: dbState.name || typed, email: '', avatar: dbState.avatar || '', quotaText: '', quotaPct: null, quotaDetail: '' });
                }
                const bad = /^(support|privacy|help|legal|press|noreply|no-reply|info|security|contact|abuse|feedback|sales|terms)@/i;
                const re = /[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/g;
                const candidates = [];
                if (window.__maamApiEmail) candidates.push(window.__maamApiEmail);
                document.querySelectorAll('[data-email],[aria-label*="@"],[title*="@"],a[href^="mailto:"]').forEach((el) => {
                  const raw = (el.getAttribute('data-email') || el.getAttribute('aria-label') || el.getAttribute('title') || el.getAttribute('href') || '').replace(/^mailto:/i, '');
                  const m = raw.match(re);
                  if (m) candidates.push(...m);
                });
                try {
                  for (let i = 0; i < localStorage.length; i++) {
                    const k = localStorage.key(i);
                    const val = k ? localStorage.getItem(k) : '';
                    if (val && val.includes('@') && val.length < 4000) {
                      const m = val.match(re);
                      if (m) candidates.push(...m);
                    }
                  }
                } catch (_) {}
                const textMatches = bodyText.match(re);
                if (textMatches) candidates.push(...textMatches);
                const extractAvatar = () => {
                  const list = document.querySelectorAll('[data-hatch-media-owner="avatar-layer"], [data-hatch-avatar-host] img, [data-hatch-avatar-host] video, [class*="hatch-avatar"] img, [class*="avatar" i] img');
                  for (const el of list) {
                    if (el.closest && el.closest('.landing-rebus-avatar-slot')) continue;
                    const r = el.getBoundingClientRect();
                    if (r.width < 16 || r.height < 16 || r.width > 520) continue;
                    try {
                      const sw = el.tagName === 'VIDEO' ? el.videoWidth : el.naturalWidth;
                      const sh = el.tagName === 'VIDEO' ? el.videoHeight : el.naturalHeight;
                      if (!sw || !sh) continue;
                      const c = document.createElement('canvas');
                      c.width = 72; c.height = 72;
                      const ctx = c.getContext('2d');
                      if (!ctx) continue;
                      const side = Math.min(sw, sh);
                      ctx.drawImage(el, (sw - side) / 2, (sh - side) / 2, side, side, 0, 0, 72, 72);
                      const px = ctx.getImageData(0, 0, 72, 72).data;
                      let vis = 0;
                      for (let i = 3; i < px.length; i += 64) { if (px[i] > 12 && ++vis >= 4) break; }
                      if (vis < 4) continue;
                      const d = c.toDataURL('image/webp', 0.85);
                      if (d && d.startsWith('data:image/')) return d;
                    } catch (_) {}
                  }
                  return '';
                };
                if ((host === 'cue.im' || host.endsWith('.cue.im') || host === 'manus.im' || host.endsWith('.manus.im')) && !window.__maamApiEmail && !window.__maamCueIdInflight) {
                  window.__maamCueIdInflight = true;
                  const fetchFn = window.__maamOrigFetch || window.fetch;
                  const mTok = (document.cookie || '').match(/(?:^|;\s*)(?:cue_session_id|session_id)=([^;]+)/);
                  const tok = mTok ? decodeURIComponent(mTok[1]).trim() : '';
                  Promise.resolve(tok ? fetchFn.call(window, 'https://api.manus.im/user.v1.UserService/UserInfo', {
                    method: 'POST',
                    credentials: 'include',
                    cache: 'no-store',
                    headers: {
                      'Content-Type': 'application/json',
                      'Connect-Protocol-Version': '1',
                      'x-product-name': 'manus-agents',
                      'x-client-type': 'web',
                      authorization: 'Bearer ' + tok
                    },
                    body: '{}'
                  }) : null).then(r => (r && r.ok ? r.json() : null)).then(j => {
                    if (j && typeof j.email === 'string' && j.email.includes('@')) {
                      window.__maamApiEmail = j.email.trim().toLowerCase();
                    }
                  }).catch(() => {}).finally(() => {
                    window.__maamCueIdInflight = false;
                  });
                }
                if ((host === 'muse.ai' || host.endsWith('.muse.ai')) && !window.__maamQuotaInflight && (!window.__maamQuotaFetchedAt || Date.now() - window.__maamQuotaFetchedAt > 90000)) {
                  const tpGlobal = globalThis.TURBOPACK;
                  if (tpGlobal && !Array.isArray(tpGlobal) && typeof tpGlobal.push === 'function') {
                    window.__maamQuotaInflight = true;
                    (async () => {
                      try {
                        if (!window.__maamTp) {
                          tpGlobal.push(['__maam_init__', 999999991, (ctx) => { window.__maamTp = ctx; }]);
                          tpGlobal.push(['__maam_run__', { otherChunks: [], runtimeModuleIds: [999999991] }]);
                        }
                        const tp = window.__maamTp;
                        if (!tp) return;
                        if (!window.__maamSubActionId && !window.__maamScriptsScanned) {
                          window.__maamScriptsScanned = true;
                          const fetchFn = window.__maamOrigFetch || window.fetch;
                          for (const sc of document.querySelectorAll('script[src*="/_next/static/"]')) {
                            if (!sc.src) continue;
                            try {
                              const txt = await fetchFn.call(window, sc.src, { cache: 'force-cache' }).then((r) => r.text());
                              const mPre = txt.match(/\.A\((\d+)\)\.then\(\(\{preloadHatchSettingsData\b/);
                              if (mPre) window.__maamPreloadModId = parseInt(mPre[1], 10);
                              const mAct = txt.match(/createServerReference\)\("([0-9a-f]{32,64})"[^)]*"fetchSubscriptionAction"\)/);
                              if (mAct) window.__maamSubActionId = mAct[1];
                            } catch (_) {}
                          }
                        }
                        if (window.__maamPreloadModId && !window.__maamSubActionId && typeof tp.A === 'function') {
                          const origPush = tpGlobal.push.bind(tpGlobal);
                          tpGlobal.push = (...items) => {
                            for (const ch of items) {
                              if (!Array.isArray(ch)) continue;
                              for (let i = 0; i < ch.length; i++) {
                                if (typeof ch[i] === 'function') {
                                  const src = String(ch[i]);
                                  const m = src.match(/createServerReference\)\("([0-9a-f]{32,64})"[^)]*"fetchSubscriptionAction"\)/);
                                  if (m) window.__maamSubActionId = m[1];
                                }
                              }
                            }
                            return origPush(...items);
                          };
                          await tp.A(window.__maamPreloadModId).catch(() => {});
                        }
                        let callServerFn = null;
                        if (tp.c && typeof tp.c.values === 'function') {
                          for (const m of tp.c.values()) {
                            if (m && m.exports && typeof m.exports.callServer === 'function') {
                              callServerFn = m.exports.callServer;
                              break;
                            }
                          }
                        }
                        const aid = window.__maamSubActionId || '40e0249eeae158685b6a8d0c3b203f53dd4f2c7d63';
                        if (callServerFn && aid && typeof window.__maamMapSub === 'function') {
                          const res = await callServerFn(aid, [{ includeAgreement: true }]);
                          const mapped = window.__maamMapSub(res);
                          if (mapped) {
                            window.__maamQuotaFetchedAt = Date.now();
                            if (typeof window.__maamSaveDetail === 'function') {
                              window.__maamSaveDetail(mapped);
                            } else {
                              window.__maamQuotaDetail = mapped;
                              try { localStorage.setItem('__maam_cached_quota_detail_v2__', JSON.stringify(mapped)); } catch (_) {}
                            }
                          }
                        }
                      } catch (_) {
                      } finally {
                        window.__maamQuotaInflight = false;
                      }
                    })();
                  }
                }
                if ((host === 'app.hark.com' || host.endsWith('.hark.com')) && typeof window.__maamRefreshHarkQuota === 'function') {
                  window.__maamRefreshHarkQuota(false);
                }
                let qText = isCustom ? '' : '正在同步额度…';
                let qPct = -1;
                let qDetailStr = '';
                let dObj = isCustom ? null : (window.__maamQuotaDetail || null);
                if (!isCustom && !dObj) {
                  try {
                    const cached = localStorage.getItem('__maam_cached_quota_detail_v2__');
                    if (cached) dObj = JSON.parse(cached);
                  } catch (_) {}
                }
                if ((!dObj || !dObj.planLabel) && host.endsWith('hark.com')) {
                  const mDaily = bodyText.match(/(?:已使用每日上限的\s*(\d+(?:\.\d+)?)\s*%|(\d+(?:\.\d+)?)\s*%\s*of\s*daily\s*limit\s*used)/i);
                  const mMonthly = bodyText.match(/(?:已使用每月上限的\s*(\d+(?:\.\d+)?)\s*%|(\d+(?:\.\d+)?)\s*%\s*of\s*monthly\s*limit\s*used)/i);
                  if (mDaily || mMonthly) {
                    const dPct = mDaily ? Math.max(0, Math.min(100, Math.round(parseFloat(mDaily[1] || mDaily[2])))) : null;
                    const mPct = mMonthly ? Math.max(0, Math.min(100, Math.round(parseFloat(mMonthly[1] || mMonthly[2])))) : null;
                    const mDailyReset = bodyText.match(/(?:每日重置|Daily reset)[\s:：·]*([^\n\r]{2,28})/i);
                    const mMonthlyReset = bodyText.match(/(?:每月重置|Monthly reset)[\s:：·]*([^\n\r]{2,28})/i);
                    const fmtDomReset = (m) => {
                      if (!m || !m[1]) return null;
                      const s = m[1].trim();
                      return s ? (s.endsWith('重置') ? s : (s + ' 重置')) : null;
                    };
                    dObj = dPct !== null
                      ? {
                          planLabel: '每日上限',
                          planValue: '已使用 ' + dPct + '%',
                          planSubtext: fmtDomReset(mDailyReset),
                          planUsedPercent: dPct,
                          extraLabel: mPct !== null ? '每月上限' : null,
                          extraValue: mPct !== null ? ('已使用 ' + mPct + '%') : null,
                          extraSubtext: mPct !== null ? fmtDomReset(mMonthlyReset) : null,
                          extraUsedPercent: mPct
                        }
                      : {
                          planLabel: '每月上限',
                          planValue: '已使用 ' + mPct + '%',
                          planSubtext: fmtDomReset(mMonthlyReset),
                          planUsedPercent: mPct,
                          extraLabel: null,
                          extraValue: null,
                          extraSubtext: null,
                          extraUsedPercent: null
                        };
                    if (typeof window.__maamSaveDetail === 'function') window.__maamSaveDetail(dObj);
                  }
                }
                if ((!dObj || !dObj.planLabel) && host.endsWith('hark.com')) {
                  const creditEls = document.querySelectorAll('[class*="credit" i], [class*="usage" i], [data-testid*="credit"], [data-testid*="usage"]');
                  for (const el of creditEls) {
                    const txt = (el.innerText || '').trim();
                    const m = txt.match(/(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)/);
                    if (m) {
                      const cur = parseFloat(m[1]);
                      const max = parseFloat(m[2]);
                      if (max > 0) {
                        const pct = Math.max(0, Math.min(100, Math.round((cur / max) * 100)));
                        dObj = {
                          planLabel: 'Hark 用量',
                          planValue: '已使用 ' + pct + '%',
                          planSubtext: '当前 ' + cur + ' / ' + max,
                          planUsedPercent: pct,
                          extraLabel: null,
                          extraValue: null,
                          extraSubtext: null,
                          extraUsedPercent: null
                        };
                        if (typeof window.__maamSaveDetail === 'function') window.__maamSaveDetail(dObj);
                        break;
                      }
                    }
                  }
                }
                if (!isCustom && dObj && dObj.planLabel) {
                  window.__maamQuotaDetail = dObj;
                  qText = dObj.planValue || dObj.planLabel;
                  if (typeof dObj.planUsedPercent === 'number') qPct = Math.max(0, 100 - dObj.planUsedPercent);
                  qDetailStr = JSON.stringify(dObj);
                } else if (!isCustom) {
                  let qObj = window.__maamQuota || null;
                  if (!qObj) {
                    try {
                      const cachedQ = localStorage.getItem('__maam_cached_quota__');
                      if (cachedQ) qObj = JSON.parse(cachedQ);
                    } catch (_) {}
                  }
                  if (qObj && qObj.text) {
                    window.__maamQuota = qObj;
                    qText = qObj.text;
                    if (typeof qObj.pct === 'number') qPct = qObj.pct;
                  }
                }
                const av = extractAvatar();
                for (const c of candidates) {
                  const clean = c.toLowerCase();
                  if (!bad.test(clean) && !clean.endsWith('@example.com') && !clean.endsWith('@sentry.io')) {
                    return JSON.stringify({ auth: true, loggedOut: false, typed, email: clean, avatar: av, quotaText: qText, quotaPct: qPct, quotaDetail: qDetailStr });
                  }
                }
                return JSON.stringify({ auth: true, loggedOut: false, typed, email: '', avatar: av, quotaText: qText, quotaPct: qPct, quotaDetail: qDetailStr });
              } catch (_) {
                return JSON.stringify({ auth: false, loggedOut: false, typed: '', email: '' });
              }
            })()
        """
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        AccountSessionCoordinator.attachActivity(this)
        buildNativeHierarchy()
        // Stack v0.5.73 tahap 4: bar icons follow the app theme
        // (mirrored by setAppTheme), not a forced light appearance —
        // in dark mode the old `= true` painted dark icons on the
        // dark shell. Before the first sync this falls back to the
        // system night mode.
        AccountSessionTheme.applyTo(this, AccountSessionTheme.resolveDark(this))

        onBackPressedDispatcher.addCallback(
            this,
            object : OnBackPressedCallback(true) {
                override fun handleOnBackPressed() {
                    if (customView != null) {
                        hideFullscreenCustomView()
                        return
                    }
                    if (::devToolsPanel.isInitialized && devToolsPanel.isOpen) {
                        devToolsPanel.close()
                        return
                    }
                    if (popupWebView != null) {
                        destroyPopupWebView()
                        return
                    }
                    val wv = mainWebView
                    if (wv != null && mainInputEnabled && wv.canGoBack()) {
                        wv.goBack()
                        return
                    }
                    returnToAccountList()
                }
            },
        )

        val resolvedSpec = if (savedInstanceState != null) {
            AccountSessionCoordinator.recoverSpecOnActivityRecreate()
        } else {
            AccountSessionCoordinator.currentActiveSpec()
        }

        if (resolvedSpec == null) {
            closingFromManager = true
            finish()
            return
        }

        bindSessionSpec(resolvedSpec)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(Bundle())
    }

    override fun onResume() {
        super.onResume()
        // Proxy mengikuti tab fokus; pasang dulu sebelum resume view
        // supaya request pertama tidak keluar lewat IP yang salah.
        val spec = currentSpec
        if (spec != null) {
            applyAndroidProxyIfNeeded(spec.proxyUrl) {
                if (isDestroyed || isFinishing || currentSpec !== spec) return@applyAndroidProxyIfNeeded
                mainWebView?.onResume()
                popupWebView?.onResume()
                if (mainInputEnabled) startIdentityProbeLoop(spec)
            }
        } else {
            mainWebView?.onResume()
            popupWebView?.onResume()
        }
        renderTabBar()
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= TRIM_MEMORY_RUNNING_LOW) {
            // Tab latar tidak-pin jadi dingin; fokus + pin dipertahankan.
            tabs.filter { it !== focusedTab && !it.pinned && it.view != null }
                .forEach { makeTabCold(it) }
            renderTabBar()
        }
    }

    override fun onPause() {
        stopIdentityProbeLoop()
        mainWebView?.onPause()
        popupWebView?.onPause()
        // Selama browser akun tidak di depan, jangan tinggalkan proxy
        // override global terpasang untuk WebView lain di app.
        clearAndroidProxyOverride()
        super.onPause()
    }

    override fun onDestroy() {
        val spec = currentSpec
        cancelDownloadBannerTimer()
        cancelPendingWebPermissionRequest()
        releaseSessionViews()
        destroyAllTabs()
        clearAndroidProxyOverride()
        downloadExecutor.shutdownNow()
        AccountSessionCoordinator.detachActivity(this)
        if (!closingFromManager && isFinishing && spec != null) {
            AccountSessionCoordinator.emitActivityClosed(spec.switchSeq, spec.viewInstanceId)
        }
        super.onDestroy()
    }

    private fun dp(value: Int): Int {
        return TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics,
        ).toInt()
    }

    private fun browserTheme(): StackBrowserTheme = StackBrowserTheme(this)

    private fun buildNativeHierarchy() {
        val theme = browserTheme()
        val root = FrameLayout(this).apply {
            setBackgroundColor(theme.bg)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        // v0.5.87: bar browser SATU baris sesimpel preview yang
        // disetujui user: kembali, chip tab (scroll horizontal),
        // +, titik tiga. Refresh/Desktop/DevTools/Cek IP di menu
        // titik tiga; tidak ada tombol teks Accounts/Desktop/
        // DevTools dan tidak ada baris judul terpisah.
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(theme.bar)
            setPadding(dp(8), dp(6), dp(8), dp(6))
            minimumHeight = dp(52)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }

        backBtn = Button(this).apply {
            text = "‹"
            contentDescription =
                AccountSessionLanguage.text3("返回账号列表", "Back to accounts", "Kembali ke daftar akun")
            setOnClickListener {
                if (popupWebView != null) {
                    destroyPopupWebView()
                } else {
                    returnToAccountList()
                }
            }
        }
        theme.styleIconButton(backBtn, textSizeSp = 20f)

        tabBarRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        tabBarScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                0,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                1f,
            )
            addView(tabBarRow)
        }

        addTabBtn = Button(this).apply {
            text = "+"
            contentDescription =
                AccountSessionLanguage.text3("打开新标签", "Open new tab", "Buka tab baru")
            setOnClickListener { showTabPicker() }
        }
        theme.styleIconButton(addTabBtn, selected = true, textSizeSp = 17f)

        menuBtn = Button(this).apply {
            text = "⋮"
            contentDescription =
                AccountSessionLanguage.text3("更多", "More", "Lainnya")
            setOnClickListener { showBrowserMenu(this) }
        }
        theme.styleIconButton(menuBtn, textSizeSp = 17f)

        topBar.addView(backBtn)
        topBar.addView(tabBarScroll)
        topBar.addView(addTabBtn)
        topBar.addView(menuBtn)

        val contentFrame = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f,
            )
        }

        loadingView = ProgressBar(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                dp(36),
                dp(36),
                Gravity.CENTER,
            )
        }

        mainWebContainer = FrameLayout(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        contentFrame.addView(loadingView)
        contentFrame.addView(mainWebContainer)
        column.addView(topBar)
        column.addView(contentFrame)

        popupOverlayRoot = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            setBackgroundColor(theme.bg)
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        val popupHeader = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(theme.bar)
            setPadding(dp(12), dp(6), dp(10), dp(6))
            minimumHeight = dp(48)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }

        popupDomainLabel = TextView(this).apply {
            text = ""
            setTextColor(theme.text)
            textSize = 13f
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(
                0,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                1f,
            )
        }

        closePopupBtn = Button(this).apply {
            textSize = 12f
            isAllCaps = false
            setOnClickListener {
                destroyPopupWebView()
            }
        }

        popupHeader.addView(popupDomainLabel)
        popupHeader.addView(closePopupBtn)

        popupWebContainer = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f,
            )
        }

        popupOverlayRoot.addView(popupHeader)
        popupOverlayRoot.addView(popupWebContainer)

        downloadBannerRoot = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(12), dp(8), dp(8), dp(8))
            elevation = dp(6).toFloat()
            background = theme.shape(this@AccountWebActivity, theme.surface, radiusDp = 16)
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM,
            ).apply {
                setMargins(dp(10), 0, dp(10), dp(10))
            }
        }

        downloadBannerText = TextView(this).apply {
            text = ""
            setTextColor(theme.text)
            textSize = 12.5f
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(
                0,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                1f,
            )
        }

        downloadOpenBtn = Button(this).apply {
            textSize = 12f
            isAllCaps = false
            visibility = View.GONE
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener { openLastDownloadedFile() }
        }

        downloadDirBtn = Button(this).apply {
            textSize = 12f
            isAllCaps = false
            visibility = View.GONE
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(8), dp(4), dp(8), dp(4))
            setOnClickListener { openDownloadsFolder() }
        }

        val closeBannerBtn = Button(this).apply {
            text = "✕"
            textSize = 12f
            isAllCaps = false
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(6), dp(4), dp(6), dp(4))
            setOnClickListener { hideDownloadBanner() }
        }

        downloadBannerRoot.addView(downloadBannerText)
        downloadBannerRoot.addView(downloadOpenBtn)
        downloadBannerRoot.addView(downloadDirBtn)
        downloadBannerRoot.addView(closeBannerBtn)

        fullscreenContainer = FrameLayout(this).apply {
            visibility = View.GONE
            setBackgroundColor(Color.BLACK)
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        devToolsPanel = AccountDevToolsPanel(this, object : AccountDevToolsPanel.Host {
            override fun currentUrl(): String? {
                val target = popupWebView ?: mainWebView
                return target?.url ?: currentSpec?.entryUrl
            }

            override fun cookieHeaderFor(url: String): String? {
                val target = popupWebView ?: mainWebView ?: return null
                return try {
                    WebViewCompat.getProfile(target).cookieManager.getCookie(url)
                } catch (_: Exception) {
                    null
                }
            }

            override fun evaluateJs(script: String, callback: (String?) -> Unit) {
                val target = popupWebView ?: mainWebView
                if (target == null) {
                    callback(null)
                    return
                }
                target.evaluateJavascript(script) { result -> callback(result) }
            }

            override fun profileName(): String? {
                val target = popupWebView ?: mainWebView ?: return currentSpec?.uuid
                return try {
                    WebViewCompat.getProfile(target).name
                } catch (_: Exception) {
                    currentSpec?.uuid
                }
            }

            override fun setCookie(url: String, header: String, callback: (Boolean) -> Unit) {
                val target = popupWebView ?: mainWebView
                if (target == null) {
                    callback(false)
                    return
                }
                try {
                    WebViewCompat.getProfile(target).cookieManager.setCookie(url, header) { ok ->
                        uiHandler.post { callback(ok) }
                    }
                } catch (_: Exception) {
                    callback(false)
                }
            }

            override fun flushCookies() {
                val target = popupWebView ?: mainWebView ?: return
                try {
                    WebViewCompat.getProfile(target).cookieManager.flush()
                } catch (_: Exception) {
                }
            }

            override fun reloadPage() {
                (popupWebView ?: mainWebView)?.reload()
            }

            override fun proxyActive(): Boolean =
                proxyOverrideApplied && !currentSpec?.proxyUrl.isNullOrBlank()

            override fun checkExitIp(callback: (String?) -> Unit) {
                checkExitIpThroughProfile(callback)
            }
        })

        theme.stylePillButton(closePopupBtn)
        closePopupBtn.setPadding(dp(12), dp(6), dp(12), dp(6))
        theme.stylePillButton(downloadOpenBtn, primary = true)
        downloadOpenBtn.setPadding(dp(12), dp(6), dp(12), dp(6))
        theme.stylePillButton(downloadDirBtn)
        downloadDirBtn.setPadding(dp(12), dp(6), dp(12), dp(6))
        theme.styleIconButton(closeBannerBtn, textSizeSp = 13f)
        root.addView(column)
        root.addView(popupOverlayRoot)
        root.addView(downloadBannerRoot)
        root.addView(devToolsPanel.root)
        root.addView(fullscreenContainer)
        ViewCompat.setOnApplyWindowInsetsListener(root) { _, insets ->
            val sysBars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            val bottomInset = maxOf(sysBars.bottom, ime.bottom)
            topBar.minimumHeight = dp(52) + sysBars.top
            topBar.setPadding(
                dp(10) + sysBars.left,
                dp(6) + sysBars.top,
                dp(12) + sysBars.right,
                dp(6),
            )
            popupHeader.minimumHeight = dp(48) + sysBars.top
            popupHeader.setPadding(
                dp(12) + sysBars.left,
                dp(6) + sysBars.top,
                dp(10) + sysBars.right,
                dp(6),
            )
            devToolsPanel.root.setPadding(sysBars.left, sysBars.top, sysBars.right, bottomInset)
            contentFrame.setPadding(sysBars.left, 0, sysBars.right, bottomInset)
            popupWebContainer.setPadding(sysBars.left, 0, sysBars.right, bottomInset)
            val lp = downloadBannerRoot.layoutParams as FrameLayout.LayoutParams
            lp.setMargins(sysBars.left + dp(10), 0, sysBars.right + dp(10), bottomInset + dp(10))
            downloadBannerRoot.layoutParams = lp
            WindowInsetsCompat.CONSUMED
        }
        setContentView(root)
        ViewCompat.requestApplyInsets(root)
    }


    // ---------- tab hidup helpers (v0.5.83 Tahap 1) ----------

    private fun syncTabRegistry() {
        AccountSessionCoordinator.setOpenTabUuids(tabs.map { it.spec.uuid }.toSet())
    }

    private fun togglePin(tab: BrowserTab) {
        tab.pinned = !tab.pinned
        Toast.makeText(
            this,
            if (tab.pinned) AccountSessionLanguage.text3("已固定标签", "Tab pinned", "Tab di-pin")
            else AccountSessionLanguage.text3("已取消固定", "Tab unpinned", "Pin tab dilepas"),
            Toast.LENGTH_SHORT,
        ).show()
        renderTabBar()
    }

    /**
     * Chip tab v0.5.87 persis preview: avatar inisial + nama pendek
     * (bukan email penuh). Pin + × hanya di chip aktif; chip lain
     * kecil, dingin ditandai ↻, pin latar ◆. Long-press chip =
     * toggle pin (perilaku lama dipertahankan).
     */
    private fun renderTabBar() {
        if (!::tabBarRow.isInitialized) return
        val theme = browserTheme()
        tabBarRow.removeAllViews()
        for (tab in tabs) {
            val focused = tab === focusedTab
            val chip = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                background = theme.ripple(
                    this@AccountWebActivity,
                    if (focused) theme.accentSoft else theme.surface,
                    stroke = if (focused) theme.accent else theme.divider,
                )
                setPadding(dp(5), dp(4), dp(10), dp(4))
                alpha = if (tab.cold) 0.55f else 1f
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { setMargins(dp(2), 0, dp(2), 0) }
                isClickable = true
                isFocusable = true
                setOnClickListener { focusTab(tab) }
                setOnLongClickListener { togglePin(tab); true }
            }
            chip.addView(TextView(this).apply {
                text = BrowserBarLogic.initial(tab.spec.alias, tab.spec.providerName)
                textSize = 12f
                gravity = Gravity.CENTER
                setTextColor(if (focused) theme.onAccent else theme.accentDeep)
                setTypeface(typeface, android.graphics.Typeface.BOLD)
                background = theme.shape(
                    this@AccountWebActivity,
                    if (focused) theme.accent else theme.accentSoft,
                    stroke = if (focused) theme.accent else theme.accentSoft,
                )
                layoutParams = LinearLayout.LayoutParams(dp(26), dp(26))
            })
            chip.addView(TextView(this).apply {
                text = buildString {
                    append(BrowserBarLogic.shortName(tab.spec.alias, tab.spec.providerName))
                    if (!focused && tab.pinned) append(" ◆")
                    if (tab.cold) append(" ↻")
                }
                textSize = 12.5f
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
                setTextColor(if (focused) theme.accentDeep else theme.text)
                if (focused) setTypeface(typeface, android.graphics.Typeface.BOLD)
                setPadding(dp(7), 0, 0, 0)
            })
            if (focused) {
                chip.addView(TextView(this).apply {
                    text = if (tab.pinned) "◆" else "◇"
                    textSize = 12f
                    gravity = Gravity.CENTER
                    setTextColor(theme.accentDeep)
                    setPadding(dp(8), dp(4), dp(2), dp(4))
                    contentDescription =
                        AccountSessionLanguage.text3("固定标签", "Pin tab", "Pin tab")
                    setOnClickListener { togglePin(tab) }
                })
                chip.addView(TextView(this).apply {
                    text = "×"
                    textSize = 15f
                    gravity = Gravity.CENTER
                    setTextColor(theme.accentDeep)
                    setPadding(dp(4), dp(2), dp(2), dp(2))
                    contentDescription =
                        AccountSessionLanguage.text3("关闭标签", "Close tab", "Tutup tab")
                    setOnClickListener { closeTab(tab) }
                })
            }
            tabBarRow.addView(chip)
        }
        tabBarScroll.visibility = View.VISIBLE
    }

    /**
     * Menu titik tiga v0.5.87: Refresh, Desktop (tanda ✓ bila
     * aktif untuk akun fokus), DevTools, Cek IP. Semua fungsi lama
     * tetap jalan dari sini; bar tinggal satu baris.
     */
    private fun showBrowserMenu(anchor: View) {
        val theme = browserTheme()
        val spec = currentSpec
        val desktopOn = spec?.let { desktopModeEnabled(it) } ?: false
        lateinit var popup: PopupWindow
        fun row(label: String, action: () -> Unit): TextView = TextView(this).apply {
            text = label
            textSize = 14f
            setTextColor(theme.text)
            setPadding(dp(18), dp(13), dp(22), dp(13))
            background = theme.ripple(this@AccountWebActivity, theme.surface, radiusDp = 0, stroke = theme.surface)
            setOnClickListener { popup.dismiss(); action() }
        }
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = theme.shape(this@AccountWebActivity, theme.surface, radiusDp = 20)
            setPadding(0, dp(6), 0, dp(6))
            elevation = dp(8).toFloat()
        }
        card.addView(row(AccountSessionLanguage.text3("刷新", "Refresh", "Muat ulang")) {
            val target = popupWebView ?: mainWebView
            if (target != null) {
                if (target.url.isNullOrBlank()) {
                    currentSpec?.let { target.loadUrl(it.entryUrl) }
                } else {
                    target.reload()
                }
            }
        })
        card.addView(row(
            if (desktopOn) "Desktop  ✓" else "Desktop",
        ) { toggleDesktopMode() })
        card.addView(row("DevTools") { devToolsPanel.open() })
        card.addView(row(
            AccountSessionLanguage.text3("检查出口 IP", "Check exit IP", "Cek IP"),
        ) { showExitIpDialog() })
        popup = PopupWindow(
            card,
            ViewGroup.LayoutParams.WRAP_CONTENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
            true,
        ).apply {
            isOutsideTouchable = true
            setBackgroundDrawable(android.graphics.drawable.ColorDrawable(Color.TRANSPARENT))
        }
        popup.showAsDropDown(anchor, -dp(150), dp(4), Gravity.END)
    }

    /** Cek IP dari menu: jalur profil+proxy yang sama seperti DevTools. */
    private fun showExitIpDialog() {
        val theme = browserTheme()
        val body = TextView(this).apply {
            text = AccountSessionLanguage.text3(
                "正在通过本账号的浏览器配置检查出口 IP…",
                "Checking exit IP through this account's browser profile…",
                "Memeriksa IP keluar lewat profil browser akun ini…",
            )
            setTextColor(theme.text)
            textSize = 13.5f
            setPadding(dp(20), dp(16), dp(20), dp(16))
        }
        val dialog = AlertDialog.Builder(this)
            .setView(body)
            .setPositiveButton(
                AccountSessionLanguage.text3("关闭", "Close", "Tutup"),
            ) { d, _ -> d.dismiss() }
            .create()
        dialog.show()
        dialog.window?.setBackgroundDrawable(theme.shape(this, theme.bg, radiusDp = 24))
        checkExitIpThroughProfile { raw ->
            if (!dialog.isShowing) return@checkExitIpThroughProfile
            val info = DevToolsExpiry.parseIpEcho(raw)
            val proxyLine = if (proxyOverrideApplied && !currentSpec?.proxyUrl.isNullOrBlank()) {
                AccountSessionLanguage.text3(
                    "账号代理：已启用（请求经同一 WebView 配置与代理发出）",
                    "Account proxy: active (request sent through the same WebView profile and proxy)",
                    "Proxy akun: aktif (request lewat profil WebView dan proxy yang sama)",
                )
            } else {
                AccountSessionLanguage.text3(
                    "账号代理：未启用，这是直连 IP",
                    "Account proxy: off, this is the direct IP",
                    "Proxy akun: tidak aktif, ini IP langsung",
                )
            }
            body.text = if (info == null) {
                AccountSessionLanguage.text3(
                    "出口 IP 检查失败（服务无响应）。$proxyLine",
                    "Exit IP check failed (service did not respond). $proxyLine",
                    "Cek IP keluar gagal (layanan tidak merespons). $proxyLine",
                )
            } else {
                val place = listOf(info.city, info.region, info.country)
                    .filter { it.isNotBlank() }.distinct().joinToString(", ")
                val isp = if (info.isp.isBlank()) "" else " · ${info.isp}"
                AccountSessionLanguage.text3(
                    "出口 IP：${info.ip}${if (place.isBlank()) "" else " · $place"}$isp\n$proxyLine\n未向该服务发送 Cookie/Token；仅凭此结果无法断定是否泄漏。",
                    "Exit IP: ${info.ip}${if (place.isBlank()) "" else " · $place"}$isp\n$proxyLine\nNo cookies/tokens were sent to that service; this alone cannot prove or rule out a leak.",
                    "IP keluar: ${info.ip}${if (place.isBlank()) "" else " · $place"}$isp\n$proxyLine\nTidak ada cookie/token dikirim ke layanan itu; hasil ini saja tidak membuktikan bocor atau tidak.",
                )
            }
        }
    }

    private fun categoryLabel(category: String): String = when (category) {
        "all" -> AccountSessionLanguage.text3("全部", "All", "Semua")
        "social" -> AccountSessionLanguage.text3("社交", "Social", "Sosmed")
        "mail" -> "Mail"
        "other" -> AccountSessionLanguage.text3("其他", "Other", "Lainnya")
        else -> "Agent"
    }

    /**
     * Pemilih akun di dalam browser (v0.5.84, dirapikan v0.5.87
     * persis preview): cari + chip kategori Semua/Agent/Sosmed/
     * Mail/Lainnya + section kategori·provider, baris avatar
     * inisial + nama + provider, akun yang sudah jadi tab
     * bertanda ✓ dan tap = fokus. Kategori sudah dibawa payload
     * picker Rust→plugin→Kotlin sejak v0.5.84, tanpa ACL baru.
     * Memilih akun meminta Rust membuka tab langsung (event
     * tabOpenRequested), melewati direct stage.
     */
    private fun showTabPicker() {
        val accounts = AccountSessionCoordinator.tabPickerAccounts()
        if (accounts.isEmpty()) {
            Toast.makeText(
                this,
                AccountSessionLanguage.text3("账号列表尚未同步", "Account list not synced yet", "Daftar akun belum tersinkron"),
                Toast.LENGTH_SHORT,
            ).show()
            return
        }
        val theme = browserTheme()
        val entries = accounts.map {
            BrowserBarLogic.PickerEntry(it.providerId, it.providerName, it.uuid, it.alias, it.category)
        }
        var categoryFilter = "all"
        var query = ""
        lateinit var dialog: AlertDialog

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(theme.bg)
            setPadding(dp(16), dp(14), dp(16), dp(10))
        }
        root.addView(TextView(this).apply {
            text = AccountSessionLanguage.text3(
                "在新标签中打开账号", "Open account in a tab", "Buka akun sebagai tab",
            )
            setTextColor(theme.text)
            textSize = 17f
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setPadding(dp(2), 0, dp(2), dp(12))
        })
        val search = EditText(this).apply {
            hint = AccountSessionLanguage.text3("搜索账号…", "Search accounts…", "Cari akun…")
            textSize = 14f
            maxLines = 1
            setTextColor(theme.text)
            setHintTextColor(theme.muted)
            background = theme.shape(this@AccountWebActivity, theme.surface)
            setPadding(dp(18), dp(11), dp(18), dp(11))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }
        root.addView(search)

        val chipRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, dp(4))
        }
        root.addView(HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            addView(chipRow)
        })

        val listBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val listScroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f,
            )
            addView(listBox)
        }
        root.addView(listScroll)

        fun renderList() {
            // Chip kategori
            chipRow.removeAllViews()
            for (cat in BrowserBarLogic.CATEGORIES) {
                val selected = cat == categoryFilter
                chipRow.addView(Button(this).apply {
                    text = categoryLabel(cat)
                    setPadding(dp(16), dp(7), dp(16), dp(7))
                    theme.stylePillButton(this, selected = selected, textSizeSp = 13f)
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                    ).apply { setMargins(0, 0, dp(8), 0) }
                    setOnClickListener {
                        categoryFilter = cat
                        renderList()
                    }
                })
            }
            // Section + baris
            listBox.removeAllViews()
            val openUuids = tabs.map { it.spec.uuid }.toSet()
            val sections = BrowserBarLogic.sections(entries, categoryFilter, query)
            if (sections.isEmpty()) {
                listBox.addView(TextView(this).apply {
                    text = AccountSessionLanguage.text3(
                        "此分类中没有账号",
                        "No accounts in this category",
                        "Tidak ada akun di kategori ini",
                    )
                    setTextColor(theme.muted)
                    textSize = 13.5f
                    gravity = Gravity.CENTER
                    setPadding(dp(8), dp(28), dp(8), dp(28))
                })
                return
            }
            for (section in sections) {
                listBox.addView(TextView(this).apply {
                    text = "${categoryLabel(section.category).uppercase()} · ${section.providerName.uppercase()}"
                    setTextColor(theme.accentDeep)
                    textSize = 11f
                    setTypeface(typeface, android.graphics.Typeface.BOLD)
                    letterSpacing = 0.08f
                    setPadding(dp(4), dp(14), dp(4), dp(6))
                })
                for (acc in section.entries) {
                    val isOpen = acc.uuid in openUuids
                    val row = LinearLayout(this).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                        background = theme.ripple(
                            this@AccountWebActivity,
                            if (isOpen) theme.accentSoft else theme.surface,
                            radiusDp = 20,
                            stroke = if (isOpen) theme.accent else theme.divider,
                        )
                        setPadding(dp(12), dp(10), dp(14), dp(10))
                        layoutParams = LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT,
                        ).apply { setMargins(0, dp(3), 0, dp(3)) }
                        isClickable = true
                        isFocusable = true
                        setOnClickListener {
                            dialog.dismiss()
                            val existing = tabs.firstOrNull { it.spec.uuid == acc.uuid }
                            when {
                                existing != null -> focusTab(existing)
                                !TabLogic.canOpenTab(tabs.map { it.spec.uuid }, acc.uuid) ->
                                    Toast.makeText(
                                        this@AccountWebActivity,
                                        AccountSessionLanguage.text3(
                                            "最多 4 个标签，请先关闭一个",
                                            "Max 4 tabs — close one first",
                                            "Maksimal 4 tab — tutup satu dulu",
                                        ),
                                        Toast.LENGTH_LONG,
                                    ).show()
                                else -> AccountSessionCoordinator.emitTabOpenRequested(
                                    acc.providerId,
                                    acc.uuid,
                                )
                            }
                        }
                    }
                    row.addView(TextView(this).apply {
                        text = BrowserBarLogic.initial(acc.alias, acc.providerName)
                        textSize = 14f
                        gravity = Gravity.CENTER
                        setTextColor(if (isOpen) theme.onAccent else theme.accentDeep)
                        setTypeface(typeface, android.graphics.Typeface.BOLD)
                        background = theme.shape(
                            this@AccountWebActivity,
                            if (isOpen) theme.accent else theme.accentSoft,
                            stroke = if (isOpen) theme.accent else theme.accentSoft,
                        )
                        layoutParams = LinearLayout.LayoutParams(dp(40), dp(40))
                    })
                    row.addView(LinearLayout(this).apply {
                        orientation = LinearLayout.VERTICAL
                        setPadding(dp(12), 0, 0, 0)
                        layoutParams = LinearLayout.LayoutParams(
                            0,
                            ViewGroup.LayoutParams.WRAP_CONTENT,
                            1f,
                        )
                        addView(TextView(this@AccountWebActivity).apply {
                            text = BrowserBarLogic.shortName(acc.alias, acc.providerName)
                            textSize = 14.5f
                            maxLines = 1
                            ellipsize = TextUtils.TruncateAt.END
                            setTextColor(theme.text)
                            setTypeface(typeface, android.graphics.Typeface.BOLD)
                        })
                        addView(TextView(this@AccountWebActivity).apply {
                            text = acc.providerName
                            textSize = 12f
                            maxLines = 1
                            ellipsize = TextUtils.TruncateAt.END
                            setTextColor(theme.sub)
                        })
                    })
                    if (isOpen) {
                        row.addView(TextView(this).apply {
                            text = "✓ " + AccountSessionLanguage.text3("已打开", "open", "terbuka")
                            textSize = 12.5f
                            setTextColor(theme.accentDeep)
                            setTypeface(typeface, android.graphics.Typeface.BOLD)
                        })
                    }
                    listBox.addView(row)
                }
            }
        }
        search.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {
                query = s?.toString() ?: ""
                renderList()
            }
            override fun afterTextChanged(s: Editable?) {}
        })
        renderList()
        root.addView(Button(this).apply {
            text = AccountSessionLanguage.text3("取消", "Cancel", "Batal")
            setPadding(dp(16), dp(10), dp(16), dp(10))
            theme.stylePillButton(this, textSizeSp = 13.5f)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(0, dp(8), 0, 0) }
            setOnClickListener { dialog.dismiss() }
        })
        dialog = AlertDialog.Builder(this).setView(root).create()
        dialog.show()
        dialog.window?.setBackgroundDrawable(theme.shape(this, theme.bg, radiusDp = 24))
        // Daftar akun bisa panjang: dialog hampir setinggi layar,
        // search + chip tetap terlihat, hanya daftar yang scroll.
        dialog.window?.setLayout(
            (resources.displayMetrics.widthPixels * 0.94).toInt(),
            (resources.displayMetrics.heightPixels * 0.88).toInt(),
        )
    }

    /**
     * Satu tab gagal (commit host/profile): tutup tab itu saja,
     * activity dan tab lain tetap hidup (v0.5.84). Dulu jalur ini
     * closeAndFinishFromManager = semua tab hilang.
     */
    private fun failTab(tab: BrowserTab, reason: String) {
        AccountSessionCoordinator.emitSessionFailed(
            tab.spec.switchSeq,
            tab.spec.viewInstanceId,
            reason,
        )
        Toast.makeText(this, reason, Toast.LENGTH_LONG).show()
        if (tabs.size <= 1) {
            closingFromManager = true
            clearAndroidProxyOverride()
            releaseSessionViews()
            destroyAllTabs()
            finish()
        } else {
            closeTab(tab)
        }
    }

    /** Simpan state tab fokus lalu freeze view-nya. */
    private fun freezeFocusedTab() {
        val tab = focusedTab ?: return
        if (devToolsPanel.isOpen) devToolsPanel.close()
        stopIdentityProbeLoop()
        cancelPendingFileChooser()
        cancelPendingWebPermissionRequest()
        hideFullscreenCustomView()
        destroyPopupWebView()
        tab.committedAuthority = committedAuthority
        tab.inputEnabled = mainInputEnabled
        tab.lastUrl = mainWebView?.url ?: tab.lastUrl
        tab.lastTouched = System.currentTimeMillis()
        val view = mainWebView
        if (view != null && tab.view === view) {
            view.clearFocus()
            view.visibility = View.INVISIBLE
            view.onPause()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                view.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_WAIVED, true)
            }
            mainWebContainer.removeView(view)
        }
        mainWebView = null
        currentSpec = null
        committedAuthority = null
        mainInputEnabled = false
        focusedTab = null
        enforceLiveTabBudget()
    }

    /** Maks 2 tab latar tidak-pin hidup; sisanya dingin. Pin tidak dingin. */
    private fun enforceLiveTabBudget() {
        val coldUuids = TabLogic.tabsToMakeCold(
            tabs.map {
                TabLogic.TabInfo(it.spec.uuid, it.pinned, it.view != null, it.lastTouched)
            },
            focusedTab?.spec?.uuid,
        ).toSet()
        tabs.filter { it.spec.uuid in coldUuids }.forEach { makeTabCold(it) }
    }

    private fun makeTabCold(tab: BrowserTab) {
        val view = tab.view ?: return
        tab.lastUrl = view.url ?: tab.lastUrl
        tab.view = null
        tab.cold = true
        tab.inputEnabled = false
        view.setDownloadListener(null)
        view.removeJavascriptInterface(ANDROID_DOWNLOAD_BRIDGE_NAME)
        (view.parent as? ViewGroup)?.removeView(view)
        view.destroy()
    }

    private fun destroyAllTabs() {
        for (tab in tabs) {
            tab.view?.let { v ->
                v.setDownloadListener(null)
                v.removeJavascriptInterface(ANDROID_DOWNLOAD_BRIDGE_NAME)
                (v.parent as? ViewGroup)?.removeView(v)
                v.destroy()
            }
            tab.view = null
        }
        tabs.clear()
        focusedTab = null
        syncTabRegistry()
    }

    private fun closeTab(tab: BrowserTab) {
        val wasFocused = tab === focusedTab
        if (wasFocused) {
            // Lepas cermin fokus tanpa memarkir view tab ini.
            if (devToolsPanel.isOpen) devToolsPanel.close()
            stopIdentityProbeLoop()
            destroyPopupWebView()
            mainWebContainer.removeAllViews()
            mainWebView = null
            currentSpec = null
            committedAuthority = null
            mainInputEnabled = false
            focusedTab = null
        }
        tab.view?.let { v ->
            v.setDownloadListener(null)
            v.removeJavascriptInterface(ANDROID_DOWNLOAD_BRIDGE_NAME)
            (v.parent as? ViewGroup)?.removeView(v)
            v.destroy()
        }
        tab.view = null
        tabs.remove(tab)
        syncTabRegistry()
        AccountSessionCoordinator.emitTabClosed(tab.spec)
        if (wasFocused) {
            val next = tabs.maxByOrNull { it.lastTouched }
            if (next != null) {
                focusTab(next)
            } else {
                // Tab terakhir ditutup: beri tahu Rust slot selesai,
                // currentSpec sudah null jadi returnToAccountList
                // tidak bisa emit sendiri.
                AccountSessionCoordinator.emitActivityClosed(
                    tab.spec.switchSeq,
                    tab.spec.viewInstanceId,
                )
                returnToAccountList()
            }
        }
        renderTabBar()
    }

    /**
     * Fokus tab dari chip. Spec tab dipertahankan apa adanya supaya
     * closure client/listener tetap valid; Coordinator diarahkan ke
     * spec itu (event Rust lama diabaikan Rust, identitas tidak
     * diperbarui sampai akun dibuka lagi dari daftar — jujur di laporan).
     */
    private fun focusTab(tab: BrowserTab) {
        if (tab === focusedTab) return
        freezeFocusedTab()
        if (tab.view != null && !tab.cold) {
            focusedTab = tab
            tab.lastTouched = System.currentTimeMillis()
            currentSpec = tab.spec
            mainWebView = tab.view
            committedAuthority = tab.committedAuthority
            mainInputEnabled = tab.inputEnabled
            AccountSessionCoordinator.restoreActiveSpec(tab.spec)
            AccountSessionCoordinator.emitTabFocusChanged(tab.spec)
            updateDesktopButtonLabel(tab.spec)
            loadingView.visibility = View.GONE
            val view = tab.view!!
            (view.context as? MutableContextWrapper)?.baseContext = this
            view.setOnTouchListener { _, _ -> !mainInputEnabled }
            mainWebContainer.addView(
                view,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            // Proxy tab tujuan dulu, baru resume.
            applyAndroidProxyIfNeeded(tab.spec.proxyUrl) {
                if (isDestroyed || isFinishing || focusedTab !== tab) return@applyAndroidProxyIfNeeded
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    view.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
                }
                view.onResume()
                view.visibility = View.VISIBLE
                view.isFocusable = true
                view.isFocusableInTouchMode = true
                if (mainInputEnabled) startIdentityProbeLoop(tab.spec)
            }
            renderTabBar()
        } else {
            // Tab dingin: buat ulang view, muat URL terakhir, reveal lokal.
            tab.cold = false
            localRevealUuid = tab.spec.uuid
            pendingLoadUrl = tab.lastUrl
            AccountSessionCoordinator.restoreActiveSpec(tab.spec)
            bindSessionSpec(tab.spec, existingTab = tab)
            AccountSessionCoordinator.emitTabFocusChanged(tab.spec)
        }
    }

    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility")
    internal fun bindSessionSpec(spec: AndroidAccountSessionSpec, existingTab: BrowserTab? = null) {
        // Satu akun satu tab: akun yang sudah jadi tab = fokus tab itu.
        val sameTab = existingTab ?: tabs.firstOrNull { it.spec.uuid == spec.uuid }
        if (!TabLogic.canOpenTab(tabs.map { it.spec.uuid }, spec.uuid)) {
            Toast.makeText(
                this,
                AccountSessionLanguage.text3("最多 4 个标签，请先关闭一个", "Max 4 tabs — close one first", "Maksimal 4 tab — tutup satu dulu"),
                Toast.LENGTH_LONG,
            ).show()
            // Jangan emitSessionFailed: itu membersihkan slot Rust
            // padahal tab fokus lama masih hidup. Kembalikan sinkron
            // fokus ke tab yang sedang tampil.
            focusedTab?.let {
                AccountSessionCoordinator.restoreActiveSpec(it.spec)
                AccountSessionCoordinator.emitTabFocusChanged(it.spec)
            }
            return
        }
        if (sameTab != null && sameTab.view != null && !sameTab.cold && existingTab == null) {
            // Akun sudah jadi tab hidup: fokus saja, jangan reload
            // (form OTP utuh). Seq/view/proxy baru dari Rust ditulis ke
            // objek spec lama supaya closure client tetap valid.
            val oldSpec = sameTab.spec
            oldSpec.switchSeq = spec.switchSeq
            oldSpec.viewInstanceId = spec.viewInstanceId
            oldSpec.proxyUrl = spec.proxyUrl
            oldSpec.alias = spec.alias
            sameTab.lastTouched = System.currentTimeMillis()
            if (focusedTab !== sameTab) {
                focusTab(sameTab)
            } else {
                AccountSessionCoordinator.restoreActiveSpec(oldSpec)
                AccountSessionCoordinator.emitTabFocusChanged(oldSpec)
                updateDesktopButtonLabel(oldSpec)
                renderTabBar()
            }
            val currentUrl = sameTab.view?.url ?: sameTab.lastUrl
            val entryHost = runCatching { Uri.parse(spec.entryUrl).host }.getOrNull()
            val currentHost = currentUrl?.let {
                runCatching { Uri.parse(it).host }.getOrNull()
            }
            if (entryHost != null && currentHost != null && entryHost != currentHost) {
                // Tujuan beda host (mis. halaman verifikasi): muat di
                // tab yang sama, commit lewat jalur biasa.
                mainInputEnabled = false
                sameTab.inputEnabled = false
                loadingView.visibility = View.VISIBLE
                applyAndroidProxyIfNeeded(oldSpec.proxyUrl) {
                    if (!isDestroyed && !isFinishing && focusedTab === sameTab) {
                        sameTab.view?.loadUrl(spec.entryUrl)
                    }
                }
            } else if (currentUrl != null) {
                val uri = Uri.parse(currentUrl)
                if (AccountSessionCoordinator.hostMatchesAllowed(uri, oldSpec.allowedHosts)) {
                    AccountSessionCoordinator.emitPageCommitVisible(oldSpec, currentUrl)
                    if (!mainInputEnabled && sameTab.inputEnabled) {
                        revealCommittedSession(
                            oldSpec.switchSeq,
                            oldSpec.viewInstanceId,
                            sameTab.title.ifBlank {
                                oldSpec.alias.ifBlank { oldSpec.providerName }
                            },
                        )
                    }
                }
            }
            return
        }
        if (focusedTab != null && focusedTab !== sameTab) {
            freezeFocusedTab()
        } else if (focusedTab === sameTab && mainWebView != null && existingTab == null) {
            // Sudah fokus dan hidup: cukup segarkan spec di bawah.
            if (devToolsPanel.isOpen) devToolsPanel.close()
            stopIdentityProbeLoop()
            destroyPopupWebView()
            mainWebContainer.removeAllViews()
            mainWebView = null
            currentSpec = null
            mainInputEnabled = false
            focusedTab = null
        }
        val tab = sameTab ?: BrowserTab(spec).also { tabs.add(it) }
        tab.spec = spec
        tab.cold = false
        tab.lastTouched = System.currentTimeMillis()
        focusedTab = tab
        syncTabRegistry()
        activeSessionGeneration.incrementAndGet()
        cancelAllBlobTransfers()

        currentSpec = spec
        mainInputEnabled = false
        updateDesktopButtonLabel(spec)
        backBtn.contentDescription =
            AccountSessionLanguage.text3("返回账号列表", "Back to accounts", "Kembali ke daftar akun")
        closePopupBtn.text = AccountSessionLanguage.text3("关闭认证", "Close", "Tutup")
        downloadOpenBtn.text = AccountSessionLanguage.text3("打开", "Open", "Buka")
        downloadDirBtn.text = AccountSessionLanguage.text3("下载目录", "Downloads", "Unduhan")
        loadingView.visibility = View.VISIBLE

        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            AccountSessionCoordinator.emitSessionFailed(
                spec.switchSeq,
                spec.viewInstanceId,
                AccountSessionLanguage.text3("设备系统 WebView 不支持 MULTI_PROFILE", "Device system WebView does not support MULTI_PROFILE", "WebView sistem perangkat tidak mendukung MULTI_PROFILE"),
            )
            closingFromManager = true
            finish()
            return
        }

        val cached = tab.view ?: RecentAccountPages.take(this, spec)
        tab.view = null
        var wv: WebView? = cached
        try {
            val created = wv ?: WebView(MutableContextWrapper(applicationContext))
            wv = created
            if (cached == null) WebViewCompat.setProfile(created, spec.uuid)
            val actualProfile = WebViewCompat.getProfile(created).name
            if (actualProfile != spec.uuid) {
                created.destroy()
                tab.view = null
                failTab(
                    tab,
                    AccountSessionLanguage.text3("Android WebView Profile 核对不匹配，已阻止加载", "Android WebView profile mismatch, loading blocked", "Profile Android WebView tidak cocok, pemuatan diblokir"),
                )
                return
            }

            (created.context as MutableContextWrapper).baseContext = this
            created.visibility = View.INVISIBLE
            created.isFocusable = false
            created.isFocusableInTouchMode = false
            created.setOnTouchListener { _, _ -> !mainInputEnabled }

            configureAccountWebView(
                wv = created,
                spec = spec,
                supportMultipleWindows = true,
                applyInitialSettings = cached == null,
                isPopup = false,
            )
            // Cached views keep their settings; re-apply this account's
            // desktop/mobile choice so it never leaks across accounts.
            applyDesktopMode(created, spec)

            var mainLoadFailed = false
            created.webViewClient = object : WebViewClient() {
                override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                    if (view !== mainWebView || currentSpec !== spec) return
                    mainLoadFailed = false
                    committedAuthority = null
                    spec.timezoneInitScript?.takeIf { it.isNotBlank() }?.let { tzScript ->
                        view.evaluateJavascript(tzScript, null)
                    }
                }

                override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                    if (view === mainWebView && currentSpec === spec && request.isForMainFrame) {
                        mainLoadFailed = true
                        committedAuthority = null
                    }
                }

                override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, errorResponse: WebResourceResponse) {
                    if (view === mainWebView && currentSpec === spec && request.isForMainFrame) {
                        mainLoadFailed = true
                        committedAuthority = null
                    }
                }

                override fun shouldOverrideUrlLoading(
                    view: WebView,
                    request: WebResourceRequest,
                ): Boolean {
                    val scheme = request.url?.scheme?.lowercase() ?: ""
                    if (scheme !in setOf("http", "https", "about", "blob", "data")) {
                        return true
                    }
                    if (!request.isForMainFrame) {
                        return false
                    }
                    if (!ownsMainView(view, spec)) return true
                    val isRedirect = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) request.isRedirect else false
                    return decideMainFrameOverride(view, spec, request.url, isRedirect, isPopup = false)
                }

                override fun onPageCommitVisible(view: WebView, url: String) {
                    if (!ownsMainView(view, spec)) return
                    val boundName = try {
                        WebViewCompat.getProfile(view).name
                    } catch (ignored: Throwable) {
                        ""
                    }
                    val uri = Uri.parse(url)
                    if (boundName != spec.uuid ||
                        !AccountSessionCoordinator.hostMatchesAllowed(uri, spec.allowedHosts)
                    ) {
                        val failTabRef = tabs.firstOrNull { it.view === view }
                        val reason = AccountSessionLanguage.text3(
                            "顶层页面来源或资料归属核验未通过，该标签已关闭",
                            "Top-level page origin or profile check failed, this tab was closed",
                            "Verifikasi asal halaman atau profile gagal, tab ini ditutup",
                        )
                        if (failTabRef != null) {
                            failTab(failTabRef, reason)
                        } else {
                            AccountSessionCoordinator.emitSessionFailed(
                                spec.switchSeq,
                                spec.viewInstanceId,
                                reason,
                            )
                            closeAndFinishFromManager()
                        }
                        return
                    }

                    committedAuthority = if (mainLoadFailed) null else uri.encodedAuthority
                    focusedTab?.let { it.lastUrl = url; it.committedAuthority = committedAuthority }
                    AccountSessionCoordinator.emitPageCommitVisible(spec, url)
                    if (localRevealUuid == spec.uuid) {
                        localRevealUuid = null
                        revealCommittedSession(
                            spec.switchSeq,
                            spec.viewInstanceId,
                            focusedTab?.title?.ifBlank { null }
                                ?: spec.alias.ifBlank { spec.providerName },
                        )
                    }
                }

                override fun onPageFinished(view: WebView, url: String?) {
                    if (!ownsMainView(view, spec)) return
                    injectDesktopViewport(view, spec)
                    val runnable = identityProbeRunnable
                    if (runnable != null && mainInputEnabled &&
                        lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) &&
                        !probeAwaitingConfirm
                    ) {
                        uiHandler.removeCallbacks(runnable)
                        uiHandler.post(runnable)
                    }
                }

                override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                    val tab = tabs.firstOrNull { it.view === view }
                    if (tab != null && tab !== focusedTab) {
                        makeTabCold(tab)
                        renderTabBar()
                        return true
                    }
                    if (view === mainWebView && currentSpec === spec && tab != null) {
                        tab.renderGoneCount++
                        if (tab.renderGoneCount <= 2) {
                            // Tab dimuat ulang, bukan keluar app.
                            tab.lastUrl = view.url ?: tab.lastUrl
                            mainWebContainer.removeAllViews()
                            mainWebView = null
                            currentSpec = null
                            mainInputEnabled = false
                            focusedTab = null
                            tab.view = null
                            tab.cold = true
                            view.destroy()
                            Toast.makeText(
                                this@AccountWebActivity,
                                AccountSessionLanguage.text3("页面被系统回收，正在重新加载", "Page reclaimed by system, reloading", "Halaman diambil alih sistem, memuat ulang"),
                                Toast.LENGTH_SHORT,
                            ).show()
                            focusTab(tab)
                        } else {
                            tab.view = null
                            failTab(tab, AccountSessionLanguage.text3("账号页面已被系统回收，请重新打开", "The account page was reclaimed by the system, please reopen it", "Halaman akun telah diambil alih sistem, silakan buka lagi"))
                        }
                    }
                    return true
                }
            }

            created.webChromeClient = object : WebChromeClient() {
                override fun onCreateWindow(
                    view: WebView,
                    isDialog: Boolean,
                    isUserGesture: Boolean,
                    resultMsg: Message?,
                ): Boolean {
                    if (!isUserGesture || resultMsg == null || popupWebView != null) {
                        return false
                    }
                    if (!ownsMainView(view, spec)) return false
                    return createBoundAuthPopup(spec, resultMsg)
                }

                override fun onPermissionRequest(request: PermissionRequest) {
                    uiHandler.post { handleWebPermissionRequest(request) }
                }

                override fun onPermissionRequestCanceled(request: PermissionRequest) {
                    if (pendingWebPermissionRequest === request) {
                        pendingWebPermissionRequest = null
                        pendingWebPermissionAllowedResources = null
                    }
                }

                override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
                    if (view == null) {
                        callback?.onCustomViewHidden()
                        return
                    }
                    hideFullscreenCustomView()
                    customView = view
                    customViewCallback = callback
                    fullscreenContainer.removeAllViews()
                    fullscreenContainer.addView(
                        view,
                        FrameLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.MATCH_PARENT,
                        ),
                    )
                    fullscreenContainer.visibility = View.VISIBLE
                }

                override fun onHideCustomView() {
                    hideFullscreenCustomView()
                }

                override fun onShowFileChooser(
                    webView: WebView,
                    filePathCallback: ValueCallback<Array<Uri>>,
                    fileChooserParams: FileChooserParams?,
                ): Boolean {
                    if (!ownsMainView(webView, spec)) {
                        filePathCallback.onReceiveValue(null)
                        return true
                    }
                    cancelPendingFileChooser()
                    pendingFilePathCallback = filePathCallback
                    val allowMultiple = fileChooserParams?.mode == FileChooserParams.MODE_OPEN_MULTIPLE
                    val primaryIntent = runCatching {
                        fileChooserParams?.createIntent()?.apply {
                            if (allowMultiple) putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                        }
                    }.getOrNull()
                    if (primaryIntent != null && runCatching { fileChooserLauncher.launch(primaryIntent) }.isSuccess) {
                        return true
                    }
                    val fallbackIntent = Intent(Intent.ACTION_GET_CONTENT).apply {
                        addCategory(Intent.CATEGORY_OPENABLE)
                        type = "*/*"
                        if (allowMultiple) putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                    }
                    if (runCatching { fileChooserLauncher.launch(fallbackIntent) }.isSuccess) {
                        return true
                    }
                    cancelPendingFileChooser()
                    return false
                }
            }

            mainWebView = created
            tab.view = created
            renderTabBar()
            mainWebContainer.addView(
                created,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            val restoredUrl = cached?.url
            applyAndroidProxyIfNeeded(spec.proxyUrl) {
                if (isDestroyed || isFinishing || currentSpec !== spec) return@applyAndroidProxyIfNeeded
                if (restoredUrl == null) {
                    created.loadUrl(pendingLoadUrl ?: spec.entryUrl)
                    pendingLoadUrl = null
                } else {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        created.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
                    }
                    created.onResume()
                    committedAuthority = Uri.parse(restoredUrl).encodedAuthority
                    AccountSessionCoordinator.emitPageCommitVisible(spec, restoredUrl)
                }
            }
        } catch (t: Throwable) {
            mainWebView = null
            mainWebContainer.removeAllViews()
            runCatching { wv?.destroy() }
            tab.view = null
            failTab(
                tab,
                AccountSessionLanguage.text3("打开 Android WebView 会话失败: ${t.message ?: t.javaClass.simpleName}", "Failed to open the Android WebView session: ${t.message ?: t.javaClass.simpleName}", "Gagal membuka sesi Android WebView: ${t.message ?: t.javaClass.simpleName}"),
            )
            return
        }
    }

    private fun isSupportedAndroidProxyRule(rule: String): Boolean {
        if (rule.isEmpty() || rule.any { it.isWhitespace() } || rule.contains('@')) {
            return false
        }
        val lower = rule.lowercase()
        return lower.startsWith("http://") ||
            lower.startsWith("https://") ||
            lower.startsWith("socks://") ||
            lower.startsWith("socks4://") ||
            lower.startsWith("socks5://")
    }


    // ---------- desktop mode per account (v0.5.82) ----------

    private fun desktopModeEnabled(spec: AndroidAccountSessionSpec): Boolean =
        getSharedPreferences(BROWSER_PREFS, MODE_PRIVATE)
            .getBoolean("desktop_${spec.uuid}", false)

    /**
     * v0.5.87: tidak ada tombol Desktop di bar lagi; tanda aktif
     * Desktop dibaca saat menu titik tiga dibuka (showBrowserMenu).
     * Fungsi dipertahankan sebagai titik sinkron pemanggil lama.
     */
    private fun updateDesktopButtonLabel(spec: AndroidAccountSessionSpec? = currentSpec) {
        // Sengaja kosong: state Desktop per akun dibaca dari prefs.
        spec?.uuid
    }

    /**
     * Desktop beneran (v0.5.84): UA desktop SAJA tidak cukup — situs
     * responsif layout dari lebar CSS viewport. Paksa meta viewport
     * width=1280 (DesktopViewport) + pinch zoom; Mobile memulihkan
     * meta asal + zoom default. Injeksi diulang tiap halaman selesai
     * dimuat (injectDesktopViewport) karena navigasi mengganti DOM.
     */
    private fun applyDesktopMode(wv: WebView, spec: AndroidAccountSessionSpec) {
        try {
            if (desktopModeEnabled(spec)) {
                wv.settings.userAgentString = DESKTOP_USER_AGENT
                wv.settings.useWideViewPort = true
                wv.settings.loadWithOverviewMode = true
                wv.settings.setSupportZoom(true)
                wv.settings.builtInZoomControls = true
                wv.settings.displayZoomControls = false
            } else {
                if (wv.settings.userAgentString == DESKTOP_USER_AGENT) {
                    wv.settings.userAgentString = sanitizeAndroidUserAgent(
                        WebSettings.getDefaultUserAgent(applicationContext),
                    )
                }
                wv.settings.builtInZoomControls = false
                wv.settings.displayZoomControls = false
            }
        } catch (_: Exception) {
        }
    }

    private fun injectDesktopViewport(wv: WebView, spec: AndroidAccountSessionSpec) {
        val script = if (desktopModeEnabled(spec)) {
            val widthDp = (resources.displayMetrics.widthPixels /
                resources.displayMetrics.density).toInt()
            DesktopViewport.applyScript(widthDp)
        } else {
            DesktopViewport.restoreScript()
        }
        runCatching { wv.evaluateJavascript(script, null) }
    }

    private fun toggleDesktopMode() {
        val spec = currentSpec ?: return
        val enabled = !desktopModeEnabled(spec)
        getSharedPreferences(BROWSER_PREFS, MODE_PRIVATE)
            .edit()
            .putBoolean("desktop_${spec.uuid}", enabled)
            .apply()
        updateDesktopButtonLabel(spec)
        // Kena halaman utama tab fokus DAN popup bila ada (dulu popup
        // saja, halaman utama tidak berubah). Reload halaman saat ini;
        // meta viewport dipasang lagi di onPageFinished.
        val main = mainWebView
        val popup = popupWebView
        if (main != null) {
            applyDesktopMode(main, spec)
            main.reload()
        }
        if (popup != null) {
            applyDesktopMode(popup, spec)
            popup.reload()
        }
    }

    // ---------- exit IP through this account's profile (v0.5.82) ----------

    /**
     * Loads an IP-echo service in a throwaway WebView bound to this
     * account's profile, so the request goes through the same proxy
     * override currently active for the account. No cookies for the
     * echo domain exist in the profile and none are sent anywhere else;
     * the view is destroyed afterwards and nothing is persisted.
     */
    @SuppressLint("SetJavaScriptEnabled")
    private fun checkExitIpThroughProfile(callback: (String?) -> Unit) {
        val spec = currentSpec
        if (spec == null || ipCheckInFlight) {
            callback(null)
            return
        }
        ipCheckInFlight = true
        val urls = listOf("https://ipwho.is/", "https://ipapi.co/json/")
        var index = 0
        var finished = false
        lateinit var probe: WebView
        fun finish(result: String?) {
            if (finished) return
            finished = true
            ipCheckInFlight = false
            uiHandler.removeCallbacksAndMessages(IP_CHECK_TOKEN)
            try {
                probe.stopLoading()
                probe.destroy()
            } catch (_: Exception) {
            }
            callback(result)
        }
        try {
            probe = WebView(MutableContextWrapper(applicationContext))
            WebViewCompat.setProfile(probe, spec.uuid)
            if (WebViewCompat.getProfile(probe).name != spec.uuid) {
                probe.destroy()
                ipCheckInFlight = false
                callback(null)
                return
            }
            (probe.context as MutableContextWrapper).baseContext = this
            probe.settings.javaScriptEnabled = true
            probe.settings.domStorageEnabled = false
            probe.settings.databaseEnabled = false
            probe.webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView, url: String?) {
                    view.evaluateJavascript(
                        "(document.body && document.body.innerText) || ''",
                    ) { result ->
                        val text = try {
                            org.json.JSONTokener(result ?: "null").nextValue() as? String
                        } catch (_: Exception) {
                            null
                        }
                        if (!text.isNullOrBlank() && text.contains("\"ip\"")) {
                            finish(text)
                        } else if (index + 1 < urls.size) {
                            index++
                            view.loadUrl(urls[index])
                        } else {
                            finish(null)
                        }
                    }
                }

                override fun onReceivedError(
                    view: WebView,
                    request: WebResourceRequest,
                    error: WebResourceError,
                ) {
                    if (!request.isForMainFrame) return
                    if (index + 1 < urls.size) {
                        index++
                        view.loadUrl(urls[index])
                    } else {
                        finish(null)
                    }
                }
            }
            uiHandler.postDelayed({ finish(null) }, IP_CHECK_TOKEN, 20000)
            probe.loadUrl(urls[index])
        } catch (_: Exception) {
            ipCheckInFlight = false
            callback(null)
        }
    }

    private fun applyAndroidProxyIfNeeded(proxyUrl: String?, onReady: () -> Unit) {
        val cleaned = proxyUrl?.trim()?.trimEnd('/').orEmpty()
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) {
            onReady()
            return
        }
        // Stack v0.5.89: ProxyController callbacks had no timeout —
        // a callback that never arrives left the tab hanging
        // silently (never resumed/loaded). Fire onReady exactly
        // once: whichever of callback / 3s timeout wins. Callers
        // still guard focusedTab/currentSpec, so a late timeout
        // cannot resume the wrong tab.
        val fired = java.util.concurrent.atomic.AtomicBoolean(false)
        lateinit var timeoutRunnable: Runnable
        val fireOnce = {
            if (fired.compareAndSet(false, true)) {
                uiHandler.removeCallbacks(timeoutRunnable)
                onReady()
            }
        }
        timeoutRunnable = Runnable { fireOnce() }
        val executor = java.util.concurrent.Executor { r -> uiHandler.post(r) }
        try {
            if (isSupportedAndroidProxyRule(cleaned)) {
                val cfg = ProxyConfig.Builder()
                    .addProxyRule(cleaned)
                    .addBypassRule("localhost")
                    .addBypassRule("127.0.0.1")
                    .addBypassRule("[::1]")
                    .addBypassRule("tauri.localhost")
                    .addBypassRule("*.localhost")
                    .build()
                proxyOverrideApplied = true
                uiHandler.postDelayed(timeoutRunnable, 3000)
                ProxyController.getInstance().setProxyOverride(cfg, executor) { fireOnce() }
            } else if (proxyOverrideApplied) {
                proxyOverrideApplied = false
                uiHandler.postDelayed(timeoutRunnable, 3000)
                ProxyController.getInstance().clearProxyOverride(executor) { fireOnce() }
            } else {
                onReady()
            }
        } catch (_: Throwable) {
            proxyOverrideApplied = false
            fireOnce()
        }
    }

    private fun clearAndroidProxyOverride() {
        if (!proxyOverrideApplied || !WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) {
            return
        }
        proxyOverrideApplied = false
        try {
            ProxyController.getInstance().clearProxyOverride({ it.run() }, {})
        } catch (_: Throwable) {
        }
    }

    private fun ownsMainView(view: WebView, spec: AndroidAccountSessionSpec) =
        view === mainWebView && currentSpec === spec &&
            AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)

    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility")
    private fun createBoundAuthPopup(
        spec: AndroidAccountSessionSpec,
        resultMsg: Message,
    ): Boolean {
        val popup = WebView(this)
        try {
            WebViewCompat.setProfile(popup, spec.uuid)
            if (WebViewCompat.getProfile(popup).name != spec.uuid) {
                popup.destroy()
                return false
            }
        } catch (ignored: Throwable) {
            popup.destroy()
            return false
        }

        popupInputEnabled = false
        popup.visibility = View.INVISIBLE
        popup.isFocusable = false
        popup.isFocusableInTouchMode = false
        popup.setOnTouchListener { _, _ -> !popupInputEnabled }

        configureAccountWebView(
            wv = popup,
            spec = spec,
            supportMultipleWindows = false,
            applyInitialSettings = true,
            isPopup = true,
        )

        popup.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(
                view: WebView,
                request: WebResourceRequest,
            ): Boolean {
                val scheme = request.url?.scheme?.lowercase() ?: ""
                if (scheme !in setOf("http", "https", "about", "blob", "data")) {
                    return true
                }
                if (!request.isForMainFrame) {
                    return false
                }
                if (view !== popupWebView || !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) {
                    return true
                }
                val isRedirect = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) request.isRedirect else false
                return decideMainFrameOverride(view, spec, request.url, isRedirect, isPopup = true)
            }

            override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                if (view !== popupWebView || !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) {
                    return
                }
                spec.timezoneInitScript?.takeIf { it.isNotBlank() }?.let { tzScript ->
                    view.evaluateJavascript(tzScript, null)
                }
            }

            override fun onPageCommitVisible(view: WebView, url: String) {
                if (view !== popupWebView || !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) {
                    return
                }
                if (url == "about:blank") {
                    return
                }
                val boundName = try {
                    WebViewCompat.getProfile(view).name
                } catch (ignored: Throwable) {
                    ""
                }
                val uri = Uri.parse(url)
                if (boundName != spec.uuid ||
                    !AccountSessionCoordinator.hostMatchesAllowed(uri, spec.allowedHosts)
                ) {
                    destroyPopupWebView()
                    return
                }
                val host = uri.host ?: ""
                popupDomainLabel.text = AccountSessionLanguage.text3("认证域名 · $host", "Sign-in domain · $host", "Domain login · $host")
                popupOverlayRoot.visibility = View.VISIBLE
                view.visibility = View.VISIBLE
                view.isFocusable = true
                view.isFocusableInTouchMode = true
                popupInputEnabled = true
            }

            override fun onPageFinished(view: WebView, url: String?) {
                if (view === popupWebView) injectDesktopViewport(view, spec)
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (view === popupWebView) destroyPopupWebView()
                return true
            }
        }

        popup.webChromeClient = object : WebChromeClient() {
            override fun onCloseWindow(window: WebView?) {
                if (window === popupWebView) destroyPopupWebView()
            }

            override fun onPermissionRequest(request: PermissionRequest) {
                uiHandler.post { handleWebPermissionRequest(request) }
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest) {
                if (pendingWebPermissionRequest === request) {
                    pendingWebPermissionRequest = null
                    pendingWebPermissionAllowedResources = null
                }
            }
        }

        popupWebView = popup
        popupDomainLabel.text = ""
        popupOverlayRoot.visibility = View.GONE
        popupWebContainer.removeAllViews()
        popupWebContainer.addView(
            popup,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            ),
        )

        val transport = resultMsg.obj as? WebView.WebViewTransport ?: run {
            destroyPopupWebView()
            return false
        }
        transport.webView = popup
        resultMsg.sendToTarget()
        return true
    }

    fun revealCommittedSession(switchSeq: Long, viewInstanceId: Long, title: String) {
        val spec = currentSpec ?: return
        if (spec.switchSeq != switchSeq || spec.viewInstanceId != viewInstanceId) {
            return
        }
        val wv = mainWebView ?: return
        focusedTab?.let { it.title = title; it.inputEnabled = true }
        renderTabBar()
        loadingView.visibility = View.GONE
        wv.visibility = View.VISIBLE
        wv.isFocusable = true
        wv.isFocusableInTouchMode = true
        mainInputEnabled = true
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) startIdentityProbeLoop(spec)
    }

    private fun stopIdentityProbeLoop() {
        identityProbeRunnable?.let { uiHandler.removeCallbacks(it) }
        identityProbeRunnable = null
        probeAwaitingConfirm = false
        consecutiveLoggedOut = 0
        loggedOutReported = false
    }

    private data class ProbeData(
        val auth: Boolean,
        val loggedOut: Boolean,
        val typed: String,
        val email: String,
        val avatar: String,
        val quotaText: String,
        val quotaPct: Int?,
        val quotaDetailJson: String,
    )

    private fun buildProbeScript(spec: AndroidAccountSessionSpec): String {
        val isCustom = spec.providerId != "muse" && spec.providerId != "hark"
        if (!isCustom) return IDENTITY_PROBE_SCRIPT
        val customHost = runCatching { Uri.parse(spec.entryUrl).host?.lowercase().orEmpty() }.getOrDefault("")
        return "window.__maamIsCustom = true; window.__maamCustomHost = ${JSONObject.quote(customHost)};\n$IDENTITY_PROBE_SCRIPT"
    }

    private fun startIdentityProbeLoop(spec: AndroidAccountSessionSpec) {
        stopIdentityProbeLoop()
        // Stack v0.5.73 (kategori akun): non-agent accounts (Sosmed/
        // Mail/Lainnya) are never probed — no identity/quota script
        // runs in their WebView at all.
        if (spec.category != "agent") return
        val probeScript = buildProbeScript(spec)
        // Stack v0.5.7 (item 3): the DeepSeek userToken probe was removed.
        // Reading localStorage userToken fed automated requests that got
        // the user's DeepSeek account suspended for a year. The identity
        // probe below only reads login state/quota — never tokens.
        val task = object : Runnable {
            override fun run() {
                val popup = popupWebView
                popup?.evaluateJavascript(probeScript) { raw ->
                    if (identityProbeRunnable !== this || popup !== popupWebView ||
                        !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) return@evaluateJavascript
                    parseProbeOutput(raw)?.let { parsed ->
                        if (parsed.typed.isNotEmpty()) {
                            capturedIdentityHint = parsed.typed
                        }
                    }
                }
                mainWebView?.evaluateJavascript(probeScript) { raw ->
                    if (identityProbeRunnable !== this ||
                        !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) return@evaluateJavascript
                    val parsed = parseProbeOutput(raw)
                    if (parsed != null) {
                        if (parsed.typed.isNotEmpty()) {
                            capturedIdentityHint = parsed.typed
                        }
                        if (parsed.auth) {
                            consecutiveLoggedOut = 0
                            probeAwaitingConfirm = false
                            loggedOutReported = false
                            val resolved = parsed.email.ifEmpty { capturedIdentityHint.orEmpty() }
                            AccountSessionCoordinator.emitIdentityDetected(
                                spec,
                                resolved,
                                parsed.avatar.ifEmpty { null },
                                parsed.quotaText.ifEmpty { null },
                                parsed.quotaPct,
                                parsed.quotaDetailJson.ifEmpty { null },
                            )
                        } else if (parsed.loggedOut) {
                            consecutiveLoggedOut += 1
                            if (consecutiveLoggedOut == 1) {
                                probeAwaitingConfirm = true
                                uiHandler.removeCallbacks(this)
                                uiHandler.postDelayed(this, 350L)
                            } else if (consecutiveLoggedOut >= 2 && !loggedOutReported) {
                                probeAwaitingConfirm = false
                                loggedOutReported = true
                                AccountSessionCoordinator.emitSessionLoggedOut(spec)
                            } else {
                                probeAwaitingConfirm = false
                            }
                        } else {
                            consecutiveLoggedOut = 0
                            probeAwaitingConfirm = false
                        }
                    }
                }
                uiHandler.postDelayed(this, 4500L)
            }
        }
        identityProbeRunnable = task
        uiHandler.postDelayed(task, 250L)
    }

    private fun parseProbeOutput(raw: String?): ProbeData? {
        if (raw.isNullOrBlank() || raw == "null") return null
        return try {
            val decoded = org.json.JSONTokener(raw).nextValue() as? String ?: return null
            val obj = JSONObject(decoded)
            val pctRaw = obj.optInt("quotaPct", -1)
            ProbeData(
                auth = obj.optBoolean("auth", false),
                loggedOut = obj.optBoolean("loggedOut", false),
                typed = obj.optString("typed", ""),
                email = obj.optString("email", ""),
                avatar = obj.optString("avatar", ""),
                quotaText = obj.optString("quotaText", ""),
                quotaPct = if (pctRaw in 0..100) pctRaw else null,
                quotaDetailJson = obj.optString("quotaDetail", ""),
            )
        } catch (ignored: Throwable) {
            null
        }
    }

    fun closeAndFinishFromManager(keepPage: Boolean = false) {
        closingFromManager = true
        clearAndroidProxyOverride()
        releaseSessionViews(keepPage)
        if (!isFinishing) {
            finish()
        }
    }

    private fun returnToAccountList() {
        val spec = currentSpec
        if (tabs.isEmpty()) {
            closingFromManager = true
            clearAndroidProxyOverride()
            releaseSessionViews(keepPage = true)
            if (spec != null) {
                AccountSessionCoordinator.emitActivityClosed(spec.switchSeq, spec.viewInstanceId)
            }
            finish()
            return
        }
        // Tab tetap hidup di activity ini; daftar akun dibawa ke depan
        // tanpa menghancurkan tab. Proxy dibersihkan selama di daftar,
        // dipasang lagi mengikuti tab fokus saat kembali (onResume).
        if (devToolsPanel.isOpen) devToolsPanel.close()
        stopIdentityProbeLoop()
        clearAndroidProxyOverride()
        if (spec != null) {
            AccountSessionCoordinator.emitActivityClosed(spec.switchSeq, spec.viewInstanceId)
        }
        val intent = Intent().apply {
            setClassName(packageName, "com.ldjx.accountmanager.MainActivity")
            addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
        }
        runCatching { startActivity(intent) }.onFailure {
            // Fallback lama bila MainActivity tidak bisa dibawa ke depan.
            closingFromManager = true
            releaseSessionViews(keepPage = true)
            destroyAllTabs()
            finish()
        }
    }

    private fun cancelPendingFileChooser() {
        pendingFilePathCallback?.onReceiveValue(null)
        pendingFilePathCallback = null
    }

    private fun cancelPendingWebPermissionRequest() {
        pendingWebPermissionRequest?.let { req ->
            runCatching { req.deny() }
        }
        pendingWebPermissionRequest = null
        pendingWebPermissionAllowedResources = null
    }

    private fun hideFullscreenCustomView() {
        val view = customView ?: return
        val cb = customViewCallback
        customView = null
        customViewCallback = null
        fullscreenContainer.removeView(view)
        fullscreenContainer.visibility = View.GONE
        runCatching { cb?.onCustomViewHidden() }
    }

    private fun destroyPopupWebView() {
        val popup = popupWebView
        popupWebView = null
        popupInputEnabled = false
        popupOverlayRoot.visibility = View.GONE
        popupDomainLabel.text = ""
        popupWebContainer.removeAllViews()
        popup?.setDownloadListener(null)
        popup?.removeJavascriptInterface(ANDROID_DOWNLOAD_BRIDGE_NAME)
        popup?.destroy()
    }

    private fun releaseSessionViews(keepPage: Boolean = false) {
        if (::devToolsPanel.isInitialized) devToolsPanel.close()
        val spec = currentSpec
        val view = mainWebView
        val retain = keepPage && mainInputEnabled && popupWebView == null && committedAuthority != null &&
            view?.url?.let(Uri::parse)?.encodedAuthority == committedAuthority
        activeSessionGeneration.incrementAndGet()
        cancelAllBlobTransfers()
        mainWebView = null
        currentSpec = null
        committedAuthority = null
        stopIdentityProbeLoop()
        cancelPendingFileChooser()
        cancelPendingWebPermissionRequest()
        hideFullscreenCustomView()
        capturedIdentityHint = null
        mainInputEnabled = false
        destroyPopupWebView()
        mainWebContainer.removeAllViews()
        if (view == null) return
        view.setDownloadListener(null)
        view.removeJavascriptInterface(ANDROID_DOWNLOAD_BRIDGE_NAME)
        if (focusedTab?.view === view) focusedTab?.view = null
        if (retain && spec != null) {
            view.visibility = View.INVISIBLE
            view.clearFocus()
            view.setOnTouchListener(null)
            view.webChromeClient = null
            RecentAccountPages.park(view, spec)
        } else {
            view.destroy()
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureAccountWebView(
        wv: WebView,
        spec: AndroidAccountSessionSpec,
        supportMultipleWindows: Boolean,
        applyInitialSettings: Boolean,
        isPopup: Boolean,
    ) {
        runCatching {
            val cm = WebViewCompat.getProfile(wv).cookieManager
            cm.setAcceptCookie(true)
            cm.setAcceptThirdPartyCookies(wv, true)
        }
        if (applyInitialSettings) {
            wv.settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                setSupportMultipleWindows(supportMultipleWindows)
                javaScriptCanOpenWindowsAutomatically = false
                allowFileAccess = false
                allowContentAccess = false
                mediaPlaybackRequiresUserGesture = false
                useWideViewPort = true
                loadWithOverviewMode = true
                mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                val cleanUa = sanitizeAndroidUserAgent(userAgentString)
                if (cleanUa != userAgentString) {
                    userAgentString = cleanUa
                }
            }
            applyDesktopMode(wv, spec)
            if (!isPopup && WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
                runCatching {
                    WebViewCompat.addDocumentStartJavaScript(
                        wv,
                        QUOTA_HOOK_INIT_SCRIPT,
                        setOf(
                            "https://muse.ai",
                            "https://*.muse.ai",
                            "https://app.hark.com",
                            "https://*.hark.com",
                            "https://cue.im",
                            "https://*.cue.im",
                            "https://manus.im",
                            "https://*.manus.im",
                        ),
                    )
                }
            }
            spec.timezoneInitScript?.takeIf { it.isNotBlank() }?.let { tzScript ->
                if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
                    runCatching {
                        WebViewCompat.addDocumentStartJavaScript(
                            wv,
                            tzScript,
                            setOf("*"),
                        )
                    }
                }
            }
        }
        wv.addJavascriptInterface(blobBridge, ANDROID_DOWNLOAD_BRIDGE_NAME)
        wv.setDownloadListener(DownloadListener { url, userAgent, contentDisposition, mimeType, _ ->
            handleDownloadRequest(wv, spec, url, userAgent, contentDisposition, mimeType, isPopup)
        })
    }

    private fun handleWebPermissionRequest(request: PermissionRequest) {
        val spec = currentSpec
        if (spec == null || isFinishing || isDestroyed) {
            runCatching { request.deny() }
            return
        }
        val originTrusted = AccountSessionCoordinator.hostMatchesAllowed(request.origin, spec.allowedHosts)
        val requested = request.resources ?: emptyArray()
        val targetResources = ArrayList<String>()
        for (res in requested) {
            when (res) {
                PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID -> targetResources.add(res)
                PermissionRequest.RESOURCE_AUDIO_CAPTURE,
                PermissionRequest.RESOURCE_VIDEO_CAPTURE -> {
                    if (originTrusted) targetResources.add(res)
                }
            }
        }
        if (targetResources.isEmpty()) {
            runCatching { request.deny() }
            return
        }
        val missingPerms = ArrayList<String>()
        if (PermissionRequest.RESOURCE_AUDIO_CAPTURE in targetResources &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED
        ) {
            missingPerms.add(Manifest.permission.RECORD_AUDIO)
        }
        if (PermissionRequest.RESOURCE_VIDEO_CAPTURE in targetResources &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED
        ) {
            missingPerms.add(Manifest.permission.CAMERA)
        }
        if (missingPerms.isEmpty()) {
            runCatching { request.grant(targetResources.toTypedArray()) }
                .onFailure { runCatching { request.deny() } }
            return
        }
        cancelPendingWebPermissionRequest()
        pendingWebPermissionRequest = request
        pendingWebPermissionAllowedResources = targetResources.toTypedArray()
        mediaPermissionLauncher.launch(missingPerms.toTypedArray())
    }

    private fun decideMainFrameOverride(
        view: WebView,
        spec: AndroidAccountSessionSpec,
        uri: Uri,
        isRedirect: Boolean,
        isPopup: Boolean,
    ): Boolean {
        val raw = uri.toString()
        if (isPopup && raw == "about:blank") {
            return false
        }
        if (raw == "about:srcdoc") {
            return false
        }
        if (raw.startsWith("blob:https://", ignoreCase = true)) {
            val innerUri = runCatching { Uri.parse(raw.substring(5)) }.getOrNull()
            val allowed = AccountSessionCoordinator.hostMatchesAllowed(innerUri, spec.allowedHosts)
            if (!allowed && isPopup) destroyPopupWebView()
            return !allowed
        }
        if (AccountSessionCoordinator.isGoogleOAuthHost(uri) && !spec.allowedHosts.any { it == "*" }) {
            if (isPopup) destroyPopupWebView()
            AccountSessionCoordinator.emitExternalAuthUnavailable(
                spec.switchSeq,
                spec.viewInstanceId,
                AccountSessionLanguage.text3("Google OAuth 按政策需使用系统浏览器，请使用邮箱/手机号登录，或在账号设置中通过「导入 Cookie」载入登录态", "Google OAuth requires the system browser by policy. Sign in with email/phone, or load your login state via “Import Cookies” in account settings", "Google OAuth menurut kebijakan harus memakai browser sistem. Masuk dengan email/nomor HP, atau muat status login lewat “Impor Cookie” di pengaturan akun"),
                raw,
            )
            return true
        }
        if (shouldInterceptUrlAsDownload(uri, isRedirect)) {
            handleDownloadRequest(
                view = view,
                spec = spec,
                url = raw,
                userAgent = view.settings.userAgentString,
                contentDisposition = null,
                mimeType = null,
                isPopup = isPopup,
            )
            return true
        }
        val allowed = AccountSessionCoordinator.hostMatchesAllowed(uri, spec.allowedHosts)
        if (!allowed && isPopup) {
            destroyPopupWebView()
        }
        return !allowed
    }

    private fun handleDownloadRequest(
        view: WebView,
        spec: AndroidAccountSessionSpec,
        url: String?,
        userAgent: String?,
        contentDisposition: String?,
        mimeType: String?,
        isPopup: Boolean,
    ) {
        if (url.isNullOrBlank()) return
        if (currentSpec !== spec || !AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) {
            return
        }
        val gen = activeSessionGeneration.get()
        if (isPopup && popupOverlayRoot.visibility != View.VISIBLE && !url.startsWith("blob:", ignoreCase = true)) {
            destroyPopupWebView()
        }
        when {
            url.startsWith("blob:", ignoreCase = true) -> {
                val defaultName = sanitizeDownloadFilename(
                    parseContentDispositionFilename(contentDisposition),
                    mimeType,
                )
                startBlobDownload(view, gen, url, defaultName, mimeType, isPopup)
            }
            url.startsWith("data:", ignoreCase = true) -> {
                startDataDownload(gen, url, contentDisposition, mimeType)
            }
            url.startsWith("https://", ignoreCase = true) || url.startsWith("http://", ignoreCase = true) -> {
                val guessed = parseContentDispositionFilename(contentDisposition)
                    ?: runCatching { URLUtil.guessFileName(url, contentDisposition, mimeType) }.getOrNull()
                val initialName = sanitizeDownloadFilename(guessed, mimeType)
                val profileCookies = runCatching {
                    WebViewCompat.getProfile(view).cookieManager
                }.getOrNull()
                val refererUrl = view.url
                val effectiveUa = userAgent?.takeIf { it.isNotBlank() } ?: view.settings.userAgentString
                startHttpDownload(
                    sessionGen = gen,
                    spec = spec,
                    rawUrl = url,
                    initialName = initialName,
                    declaredMime = mimeType,
                    userAgent = effectiveUa,
                    refererUrl = refererUrl,
                    profileCookieManager = profileCookies,
                )
            }
            else -> {
                showDownloadStatus(
                    AccountSessionLanguage.text3("暂不支持此下载链接协议", "Unsupported download link protocol", "Protokol tautan unduhan ini belum didukung"),
                    canOpen = false, showDir = false, isError = true, autoHide = true,
                )
            }
        }
    }

    private fun resolveJavaNetProxy(proxyUrl: String?): Proxy? {
        val cleaned = proxyUrl?.trim().orEmpty()
        if (cleaned.isEmpty()) return null
        return runCatching {
            val u = Uri.parse(cleaned)
            val scheme = u.scheme?.lowercase().orEmpty()
            val host = u.host?.takeIf { it.isNotBlank() } ?: return@runCatching null
            val port = if (u.port > 0) u.port else return@runCatching null
            when (scheme) {
                "http", "https" -> Proxy(Proxy.Type.HTTP, InetSocketAddress(host, port))
                "socks", "socks4", "socks5" -> Proxy(Proxy.Type.SOCKS, InetSocketAddress(host, port))
                else -> null
            }
        }.getOrNull()
    }

    private fun startHttpDownload(
        sessionGen: Long,
        spec: AndroidAccountSessionSpec,
        rawUrl: String,
        initialName: String,
        declaredMime: String?,
        userAgent: String,
        refererUrl: String?,
        profileCookieManager: android.webkit.CookieManager?,
    ) {
        val downloadProxy = resolveJavaNetProxy(spec.proxyUrl)
        showDownloadStatus(
            AccountSessionLanguage.text3("正在下载：$initialName…", "Downloading $initialName…", "Mengunduh: $initialName…"),
            canOpen = false, showDir = false, isError = false, autoHide = false,
        )
        downloadExecutor.execute {
            var conn: HttpURLConnection? = null
            try {
                val initialParsed = URL(rawUrl)
                var currentUrl = initialParsed
                var activeConn: HttpURLConnection? = null
                for (hop in 0 until 10) {
                    val scheme = currentUrl.protocol.lowercase()
                    if (scheme != "https" && scheme != "http") {
                        throw IllegalArgumentException(AccountSessionLanguage.text3("不支持的下载地址协议", "Unsupported download URL protocol", "Protokol alamat unduhan tidak didukung"))
                    }
                    val rawConn = if (downloadProxy != null) {
                        currentUrl.openConnection(downloadProxy)
                    } else {
                        currentUrl.openConnection()
                    }
                    val c = (rawConn as HttpURLConnection).apply {
                        connectTimeout = 20_000
                        readTimeout = 60_000
                        instanceFollowRedirects = false
                        if (userAgent.isNotEmpty()) setRequestProperty("User-Agent", userAgent)
                        if (isSameSiteOrAllowedHost(initialParsed.host, currentUrl.host, spec.allowedHosts)) {
                            profileCookieManager?.getCookie(currentUrl.toString())
                                ?.takeIf { it.isNotEmpty() }
                                ?.let { setRequestProperty("Cookie", it) }
                            if (!refererUrl.isNullOrBlank() &&
                                isSameSiteOrAllowedHost(initialParsed.host, Uri.parse(refererUrl).host, spec.allowedHosts)
                            ) {
                                setRequestProperty("Referer", refererUrl)
                            }
                        }
                    }
                    val code = c.responseCode
                    if (code == HttpURLConnection.HTTP_MOVED_PERM ||
                        code == HttpURLConnection.HTTP_MOVED_TEMP ||
                        code == HttpURLConnection.HTTP_SEE_OTHER ||
                        code == 307 ||
                        code == 308
                    ) {
                        val loc = c.getHeaderField("Location")
                        c.disconnect()
                        if (loc.isNullOrBlank()) throw IllegalStateException(AccountSessionLanguage.text3("下载重定向缺少目标地址", "Download redirect is missing a target address", "Pengalihan unduhan tidak memiliki alamat tujuan"))
                        currentUrl = URL(currentUrl, loc)
                        continue
                    }
                    activeConn = c
                    break
                }
                conn = activeConn ?: throw IllegalStateException(AccountSessionLanguage.text3("下载重定向次数过多", "Too many download redirects", "Terlalu banyak pengalihan unduhan"))
                val status = conn.responseCode
                if (status !in 200..299) {
                    throw IllegalStateException(AccountSessionLanguage.text3("服务器返回错误状态（HTTP $status）", "Server returned an error status (HTTP $status)", "Server mengembalikan status error (HTTP $status)"))
                }
                val contentDisp = conn.getHeaderField("Content-Disposition")
                val serverMime = conn.contentType ?: declaredMime
                val rawName = parseContentDispositionFilename(contentDisp)
                    ?: runCatching { URLUtil.guessFileName(currentUrl.toString(), contentDisp, serverMime) }.getOrNull()
                    ?: initialName
                val finalName = sanitizeDownloadFilename(rawName, serverMime)
                val finalMime = resolveMimeType(finalName, serverMime)
                val saved = conn.inputStream.use { input ->
                    saveStreamToPublicDownloads(finalName, finalMime) { out ->
                        copyStreamWithCheck(input, out, sessionGen)
                    }
                }
                onDownloadCompleted(sessionGen, saved)
            } catch (t: Throwable) {
                onDownloadFailed(sessionGen, t.message ?: AccountSessionLanguage.text3("网络下载失败", "Network download failed", "Unduhan jaringan gagal"))
            } finally {
                conn?.disconnect()
            }
        }
    }

    private fun startDataDownload(
        sessionGen: Long,
        dataUrl: String,
        contentDisposition: String?,
        declaredMime: String?,
    ) {
        val commaIdx = dataUrl.indexOf(',')
        if (commaIdx <= 5) {
            showDownloadStatus(
                AccountSessionLanguage.text3("无效的数据下载链接", "Invalid data download link", "Tautan unduhan data tidak valid"),
                canOpen = false, showDir = false, isError = true, autoHide = true,
            )
            return
        }
        val meta = dataUrl.substring(5, commaIdx)
        val payload = dataUrl.substring(commaIdx + 1)
        val isBase64 = meta.split(';').any { it.trim().equals("base64", ignoreCase = true) }
        val dataMime = meta.substringBefore(';').trim().ifEmpty { declaredMime ?: "application/octet-stream" }
        val fileName = sanitizeDownloadFilename(parseContentDispositionFilename(contentDisposition), dataMime)
        showDownloadStatus(
            AccountSessionLanguage.text3("正在保存：$fileName…", "Saving $fileName…", "Menyimpan: $fileName…"),
            canOpen = false, showDir = false, isError = false, autoHide = false,
        )
        downloadExecutor.execute {
            try {
                val bytes = if (isBase64) {
                    Base64.decode(payload, Base64.DEFAULT)
                } else {
                    URLDecoder.decode(payload, "UTF-8").toByteArray(Charsets.UTF_8)
                }
                val finalMime = resolveMimeType(fileName, dataMime)
                val saved = saveStreamToPublicDownloads(fileName, finalMime) { out ->
                    out.write(bytes)
                }
                onDownloadCompleted(sessionGen, saved)
            } catch (t: Throwable) {
                onDownloadFailed(sessionGen, t.message ?: AccountSessionLanguage.text3("保存数据失败", "Failed to save data", "Gagal menyimpan data"))
            }
        }
    }

    private fun startBlobDownload(
        view: WebView,
        sessionGen: Long,
        blobUrl: String,
        defaultName: String,
        mimeType: String?,
        isPopup: Boolean,
    ) {
        val token = UUID.randomUUID().toString()
        synchronized(blobLock) {
            pendingBlobTokens[token] = BlobInitMeta(
                generation = sessionGen,
                defaultName = defaultName,
                fallbackMime = mimeType?.trim().orEmpty(),
            )
        }
        showDownloadStatus(
            AccountSessionLanguage.text3("正在下载：$defaultName…", "Downloading $defaultName…", "Mengunduh: $defaultName…"),
            canOpen = false, showDir = false, isError = false, autoHide = false,
        )
        val quotedToken = JSONObject.quote(token)
        val quotedUrl = JSONObject.quote(blobUrl)
        val js = """
            (() => {
              const token = $quotedToken;
              const blobUrl = $quotedUrl;
              const bridge = window.$ANDROID_DOWNLOAD_BRIDGE_NAME;
              if (!bridge) return;
              (async () => {
                try {
                  const last = window.__maamLastDownload;
                  const hintName = (last && Date.now() - last.ts < 15000 && (!last.url || last.url === blobUrl))
                    ? (last.name || '')
                    : '';
                  const res = await fetch(blobUrl);
                  if (!res.ok) throw new Error('HTTP ' + res.status);
                  const blob = await res.blob();
                  const mime = blob.type || '';
                  bridge.beginBlobDownload(token, hintName, mime);
                  const chunkSize = 384 * 1024;
                  let offset = 0;
                  while (offset < blob.size) {
                    const slice = blob.slice(offset, offset + chunkSize);
                    const buf = await slice.arrayBuffer();
                    const bytes = new Uint8Array(buf);
                    let binary = '';
                    const step = 0x8000;
                    for (let i = 0; i < bytes.length; i += step) {
                      binary += String.fromCharCode.apply(null, bytes.subarray(i, i + step));
                    }
                    bridge.appendBlobChunk(token, btoa(binary));
                    offset += chunkSize;
                  }
                  bridge.finishBlobDownload(token, ${if (isPopup) "true" else "false"});
                } catch (e) {
                  try {
                    bridge.failBlobDownload(token, (e && e.message) ? String(e.message) : '读取 Blob 文件失败', ${if (isPopup) "true" else "false"});
                  } catch (_) {}
                }
              })();
            })();
        """.trimIndent()
        view.evaluateJavascript(js, null)
    }

    private inner class AndroidBlobDownloadBridge {
        @JavascriptInterface
        fun beginBlobDownload(token: String, hintName: String, mimeType: String) {
            val meta = synchronized(blobLock) {
                val m = pendingBlobTokens.remove(token) ?: return
                if (m.generation != activeSessionGeneration.get()) return
                m
            }
            val effectiveMime = mimeType.trim().ifEmpty { meta.fallbackMime }
            val resolvedName = sanitizeDownloadFilename(
                hintName.trim().ifEmpty { meta.defaultName },
                effectiveMime,
            )
            val tmpDir = File(applicationContext.cacheDir, "dl_tmp").apply { mkdirs() }
            val tempFile = File(tmpDir, "blob_${UUID.randomUUID()}.part")
            try {
                val fos = FileOutputStream(tempFile)
                val session = BlobTransferSession(
                    token = token,
                    generation = meta.generation,
                    defaultName = resolvedName,
                    tempFile = tempFile,
                    stream = fos,
                    mimeType = effectiveMime,
                    hintName = hintName.trim(),
                )
                synchronized(blobLock) {
                    if (meta.generation != activeSessionGeneration.get()) {
                        runCatching { fos.close() }
                        tempFile.delete()
                        return
                    }
                    activeBlobSessions[token] = session
                }
                uiHandler.post {
                    if (activeSessionGeneration.get() == meta.generation) {
                        showDownloadStatus(
                            AccountSessionLanguage.text3("正在下载：$resolvedName…", "Downloading $resolvedName…", "Mengunduh: $resolvedName…"),
                            canOpen = false, showDir = false, isError = false, autoHide = false,
                        )
                    }
                }
            } catch (t: Throwable) {
                tempFile.delete()
                onDownloadFailed(meta.generation, t.message ?: AccountSessionLanguage.text3("无法创建临时下载文件", "Could not create a temporary download file", "Tidak dapat membuat file unduhan sementara"))
            }
        }

        @JavascriptInterface
        fun appendBlobChunk(token: String, base64Chunk: String) {
            val session = synchronized(blobLock) { activeBlobSessions[token] } ?: return
            if (session.generation != activeSessionGeneration.get()) {
                abortBlobSession(token)
                return
            }
            try {
                val bytes = Base64.decode(base64Chunk, Base64.DEFAULT)
                synchronized(blobLock) {
                    val active = activeBlobSessions[token] ?: return
                    if (active.generation != activeSessionGeneration.get()) {
                        activeBlobSessions.remove(token)
                        runCatching { active.stream.close() }
                        active.tempFile.delete()
                        return
                    }
                    if (active.totalBytes + bytes.size > MAX_BLOB_DOWNLOAD_BYTES) {
                        activeBlobSessions.remove(token)
                        runCatching { active.stream.close() }
                        active.tempFile.delete()
                        onDownloadFailed(active.generation, AccountSessionLanguage.text3("文件超过 256MB 大小限制", "File exceeds the 256 MB size limit", "File melebihi batas ukuran 256 MB"))
                        return
                    }
                    active.stream.write(bytes)
                    active.totalBytes += bytes.size
                }
            } catch (t: Throwable) {
                abortBlobSession(token)
                onDownloadFailed(session.generation, t.message ?: AccountSessionLanguage.text3("写入下载分片失败", "Failed to write a download chunk", "Gagal menulis bagian unduhan"))
            }
        }

        @JavascriptInterface
        fun finishBlobDownload(token: String, closeHiddenPopup: Boolean) {
            val session = synchronized(blobLock) { activeBlobSessions.remove(token) } ?: return
            runCatching {
                session.stream.flush()
                session.stream.close()
            }
            if (closeHiddenPopup) {
                uiHandler.post {
                    if (popupOverlayRoot.visibility != View.VISIBLE) {
                        destroyPopupWebView()
                    }
                }
            }
            if (session.generation != activeSessionGeneration.get()) {
                session.tempFile.delete()
                return
            }
            val finalName = sanitizeDownloadFilename(
                session.hintName.ifEmpty { session.defaultName },
                session.mimeType,
            )
            val finalMime = resolveMimeType(finalName, session.mimeType)
            downloadExecutor.execute {
                try {
                    val saved = FileInputStream(session.tempFile).use { input ->
                        saveStreamToPublicDownloads(finalName, finalMime) { out ->
                            copyStreamWithCheck(input, out, session.generation)
                        }
                    }
                    onDownloadCompleted(session.generation, saved)
                } catch (t: Throwable) {
                    onDownloadFailed(session.generation, t.message ?: AccountSessionLanguage.text3("导出文件失败", "Failed to export the file", "Gagal mengekspor file"))
                } finally {
                    session.tempFile.delete()
                }
            }
        }

        @JavascriptInterface
        fun failBlobDownload(token: String, reason: String, closeHiddenPopup: Boolean) {
            val gen = abortBlobSession(token) ?: synchronized(blobLock) {
                pendingBlobTokens.remove(token)?.generation
            }
            if (closeHiddenPopup) {
                uiHandler.post {
                    if (popupOverlayRoot.visibility != View.VISIBLE) {
                        destroyPopupWebView()
                    }
                }
            }
            if (gen != null) {
                // The reason comes from the injected blob-download JS; translate its
                // known Chinese fallback here (the JS blob itself is left untouched).
                val displayReason = if (reason == "读取 Blob 文件失败") {
                    AccountSessionLanguage.text3("读取 Blob 文件失败", "Failed to read the Blob file", "Gagal membaca file Blob")
                } else {
                    reason
                }
                onDownloadFailed(gen, displayReason.ifBlank { AccountSessionLanguage.text3("下载失败", "Download failed", "Unduhan gagal") })
            }
        }
    }

    private fun abortBlobSession(token: String): Long? {
        val session = synchronized(blobLock) { activeBlobSessions.remove(token) } ?: return null
        runCatching { session.stream.close() }
        session.tempFile.delete()
        return session.generation
    }

    private fun cancelAllBlobTransfers() {
        val sessions = synchronized(blobLock) {
            pendingBlobTokens.clear()
            activeBlobSessions.values.toList().also { activeBlobSessions.clear() }
        }
        for (s in sessions) {
            runCatching { s.stream.close() }
            s.tempFile.delete()
        }
    }

    private fun copyStreamWithCheck(input: InputStream, output: OutputStream, sessionGen: Long) {
        val buf = ByteArray(16 * 1024)
        while (true) {
            if (Thread.currentThread().isInterrupted || sessionGen != activeSessionGeneration.get()) {
                throw InterruptedException(AccountSessionLanguage.text3("会话已切换", "Session has switched", "Sesi telah beralih"))
            }
            val n = input.read(buf)
            if (n <= 0) break
            output.write(buf, 0, n)
        }
        output.flush()
    }

    private fun saveStreamToPublicDownloads(
        filename: String,
        mimeType: String,
        writer: (OutputStream) -> Unit,
    ): SavedDownloadResult {
        val ctx = applicationContext
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val resolver = ctx.contentResolver
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, filename)
                put(MediaStore.Downloads.MIME_TYPE, mimeType)
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val itemUri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException(AccountSessionLanguage.text3("无法创建系统下载目录文件", "Could not create a file in the system Downloads folder", "Tidak dapat membuat file di folder Unduhan sistem"))
            try {
                resolver.openOutputStream(itemUri, "w")?.use { out ->
                    writer(out)
                } ?: throw IllegalStateException(AccountSessionLanguage.text3("无法写入系统下载文件", "Could not write to the system download file", "Tidak dapat menulis ke file unduhan sistem"))
                val doneValues = ContentValues().apply {
                    put(MediaStore.Downloads.IS_PENDING, 0)
                }
                runCatching { resolver.update(itemUri, doneValues, null, null) }
                val actualName = runCatching {
                    resolver.query(itemUri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { cursor ->
                            if (cursor.moveToFirst()) cursor.getString(0) else null
                        }
                }.getOrNull()?.takeIf { it.isNotBlank() } ?: filename
                return SavedDownloadResult(
                    filename = actualName,
                    mimeType = mimeType,
                    openUri = itemUri,
                    publicDownloads = true,
                    fallbackDir = null,
                )
            } catch (t: Throwable) {
                runCatching { resolver.delete(itemUri, null, null) }
                throw t
            }
        }

        val publicDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val tryPublic = runCatching {
            if (!publicDir.exists()) publicDir.mkdirs()
            val outFile = createUniqueFile(publicDir, filename)
            try {
                FileOutputStream(outFile).use { out -> writer(out) }
            } catch (t: Throwable) {
                outFile.delete()
                throw t
            }
            MediaScannerConnection.scanFile(ctx, arrayOf(outFile.absolutePath), arrayOf(mimeType), null)
            val uri = runCatching {
                FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", outFile)
            }.getOrNull()
            SavedDownloadResult(
                filename = outFile.name,
                mimeType = mimeType,
                openUri = uri,
                publicDownloads = true,
                fallbackDir = publicDir,
            )
        }.getOrNull()
        if (tryPublic != null) return tryPublic

        val fallbackDir = ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
            ?: File(ctx.filesDir, "Download")
        if (!fallbackDir.exists()) fallbackDir.mkdirs()
        val fallbackFile = createUniqueFile(fallbackDir, filename)
        try {
            FileOutputStream(fallbackFile).use { out -> writer(out) }
        } catch (t: Throwable) {
            fallbackFile.delete()
            throw t
        }
        return SavedDownloadResult(
            filename = fallbackFile.name,
            mimeType = mimeType,
            openUri = null,
            publicDownloads = false,
            fallbackDir = fallbackDir,
        )
    }

    private fun createUniqueFile(dir: File, filename: String): File {
        var candidate = File(dir, filename)
        if (!candidate.exists()) return candidate
        val dot = filename.lastIndexOf('.')
        val stem = if (dot > 0) filename.substring(0, dot) else filename
        val ext = if (dot > 0) filename.substring(dot) else ""
        var counter = 1
        while (candidate.exists() && counter < 1000) {
            candidate = File(dir, "$stem ($counter)$ext")
            counter += 1
        }
        return candidate
    }

    private fun onDownloadCompleted(sessionGen: Long, saved: SavedDownloadResult) {
        uiHandler.post {
            if (isFinishing || isDestroyed || sessionGen != activeSessionGeneration.get()) return@post
            lastDownloadedUri = saved.openUri
            lastDownloadedMime = saved.mimeType
            lastDownloadedFallbackDir = saved.fallbackDir
            val prefix = if (saved.publicDownloads) {
                AccountSessionLanguage.text3("已保存到「下载」：", "Saved to Downloads: ", "Disimpan ke Unduhan: ")
            } else {
                AccountSessionLanguage.text3("已保存（应用下载目录）：", "Saved to app downloads: ", "Disimpan (folder unduhan aplikasi): ")
            }
            showDownloadStatus(
                text = "$prefix${saved.filename}",
                canOpen = saved.openUri != null,
                showDir = saved.publicDownloads,
                isError = false,
                autoHide = true,
            )
        }
    }

    private fun onDownloadFailed(sessionGen: Long, reason: String) {
        uiHandler.post {
            if (isFinishing || isDestroyed || sessionGen != activeSessionGeneration.get()) return@post
            lastDownloadedUri = null
            showDownloadStatus(
                text = AccountSessionLanguage.text3("下载失败：$reason", "Download failed: $reason", "Unduhan gagal: $reason"),
                canOpen = false,
                showDir = false,
                isError = true,
                autoHide = true,
            )
        }
    }

    private fun showDownloadStatus(
        text: String,
        canOpen: Boolean,
        showDir: Boolean,
        isError: Boolean,
        autoHide: Boolean,
    ) {
        cancelDownloadBannerTimer()
        downloadBannerText.text = text
        downloadBannerText.setTextColor(
            if (isError) browserTheme().danger else browserTheme().text
        )
        downloadOpenBtn.visibility = if (canOpen) View.VISIBLE else View.GONE
        downloadDirBtn.visibility = if (showDir) View.VISIBLE else View.GONE
        downloadBannerRoot.visibility = View.VISIBLE
        if (autoHide) {
            val task = Runnable { hideDownloadBanner() }
            downloadBannerHideRunnable = task
            uiHandler.postDelayed(task, 10_000L)
        }
    }

    private fun cancelDownloadBannerTimer() {
        downloadBannerHideRunnable?.let { uiHandler.removeCallbacks(it) }
        downloadBannerHideRunnable = null
    }

    private fun hideDownloadBanner() {
        cancelDownloadBannerTimer()
        downloadBannerRoot.visibility = View.GONE
    }

    private fun openLastDownloadedFile() {
        val uri = lastDownloadedUri ?: return
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, lastDownloadedMime)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        try {
            startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            val generic = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "*/*")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            if (runCatching { startActivity(generic) }.isFailure) {
                showDownloadStatus(
                    text = AccountSessionLanguage.text3(
                        "暂无可直接打开此格式的应用，请点「下载目录」查看",
                        "No app can open this file type. Find it in Downloads.",
                        "Tidak ada aplikasi yang bisa membuka format ini, lihat di Unduhan.",
                    ),
                    canOpen = false,
                    showDir = true,
                    isError = false,
                    autoHide = true,
                )
            }
        } catch (_: Throwable) {
            openDownloadsFolder()
        }
    }

    private fun openDownloadsFolder() {
        val openedDownloads = runCatching {
            startActivity(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS))
        }.isSuccess
        if (openedDownloads) return

        val openedDoc = runCatching {
            val docIntent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
            }
            startActivity(docIntent)
        }.isSuccess
        if (!openedDoc) {
            val hint = lastDownloadedFallbackDir?.absolutePath
                ?: AccountSessionLanguage.text3("系统「文件管理 -> 下载」", "Files → Downloads", "File Manager → Unduhan")
            showDownloadStatus(
                text = AccountSessionLanguage.text3("请前往 $hint 查看已下载文件", "Find downloaded files in $hint", "Lihat file yang diunduh di $hint"),
                canOpen = lastDownloadedUri != null,
                showDir = false,
                isError = false,
                autoHide = true,
            )
        }
    }
}
