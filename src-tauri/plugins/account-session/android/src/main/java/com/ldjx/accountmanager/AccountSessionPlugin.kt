package com.ldjx.accountmanager

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.res.Configuration
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.PersistableBundle
import android.provider.MediaStore
import android.provider.Settings
import android.util.Log
import android.webkit.WebView
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewFeature
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

internal object AccountSessionLanguage {
    @Volatile
    var english = Locale.getDefault().language != "zh"

    // Exact app language when synced from the frontend (e.g. "id", "en", "zh-CN").
    // Null until the sync carries it; text3() then falls back to the device locale.
    @Volatile
    var language: String? = null

    fun text(chinese: String, english: String): String = if (this.english) english else chinese

    fun text3(chinese: String, english: String, indonesian: String): String {
        if (!this.english) return chinese
        val lang = language?.trim()?.lowercase()
            ?: Locale.getDefault().language.lowercase()
        // Android/Java report Indonesian as "in" on some devices, "id" on others.
        return if (lang == "id" || lang == "in") indonesian else english
    }
}

// Stack v0.5.73 tahap 4: effective app theme for the native shells.
// The frontend owns the theme choice; setAppTheme mirrors the
// resolved dark/light here and persists it, so MainActivity (cold
// start, before JS) and AccountWebActivity paint status/navigation
// bar icons that match the app instead of a forced light appearance.
// MainActivity reads the same SharedPreferences keys directly (it
// lives in the app module, this object in the plugin module) —
// keep PREFS_NAME / KEY_EFFECTIVE_DARK in sync with it.
internal object AccountSessionTheme {
    const val PREFS_NAME = "stack_theme"
    const val KEY_EFFECTIVE_DARK = "effective_dark"

    @Volatile
    var effectiveDark: Boolean? = null

    fun store(context: Context, dark: Boolean) {
        effectiveDark = dark
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(KEY_EFFECTIVE_DARK, dark)
            .apply()
    }

    /** Stored choice, or the system night mode before the first sync. */
    fun resolveDark(context: Context): Boolean {
        effectiveDark?.let { return it }
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        if (prefs.contains(KEY_EFFECTIVE_DARK)) {
            return prefs.getBoolean(KEY_EFFECTIVE_DARK, false)
        }
        val night = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return night == Configuration.UI_MODE_NIGHT_YES
    }

    fun applyTo(activity: Activity, dark: Boolean) {
        WindowCompat.getInsetsController(activity.window, activity.window.decorView).apply {
            isAppearanceLightStatusBars = !dark
            isAppearanceLightNavigationBars = !dark
        }
    }
}

@InvokeArg
class AppThemeArgs {
    var effectiveDark: Boolean = false
}

@InvokeArg
class UiLanguageArgs {
    var english: Boolean = false
    var language: String? = null
}

@InvokeArg
class SubscribeEventsArgs {
    lateinit var channel: Channel
}

@InvokeArg
class OpenSessionArgs {
    var providerId: String = ""
    var providerName: String = ""
    var uuid: String = ""
    var alias: String = ""
    var autoAlias: Boolean = false
    var entryUrl: String = ""
    var category: String? = null
    var allowedHosts: Array<String> = emptyArray()
    var proxyUrl: String? = null
    var timezone: String? = null
    var timezoneInitScript: String? = null
    var switchSeq: Long = 0L
    var viewInstanceId: Long = 0L
    var isColdStart: Boolean = false
}

@InvokeArg
class TabPickerAccountArg {
    var providerId: String = ""
    var providerName: String = ""
    var uuid: String = ""
    var alias: String = ""
    var category: String = "agent"
}

@InvokeArg
class SetTabPickerAccountsArgs {
    var accounts: Array<TabPickerAccountArg> = emptyArray()
}

@InvokeArg
class UpdateTitleArgs {
    var switchSeq: Long = 0L
    var title: String = ""
}

@InvokeArg
class CloseSessionArgs {
    var switchSeq: Long = 0L
}

@InvokeArg
class DeleteProfileArgs {
    var uuid: String = ""
}

@InvokeArg
class CopyProfileCookieArgs {
    var uuid: String = ""
    var url: String = ""
    var text: String? = null
}

@InvokeArg
class MobileCookieSpecArg {
    var name: String = ""
    var value: String = ""
    var domain: String = ""
    var path: String = "/"
    var secure: Boolean = true
    var httpOnly: Boolean = false
    var sameSite: String? = null
    var maxAgeSecs: Long? = null
}

@InvokeArg
class ImportProfileCookiesArgs {
    var uuid: String = ""
    var url: String = ""
    var cookies: Array<String> = emptyArray()
    var cookieSpecs: Array<MobileCookieSpecArg> = emptyArray()
}

@InvokeArg
class ExportProfileCookiesArgs {
    var uuid: String = ""
    var allowedHosts: Array<String> = emptyArray()
    var urls: Array<String> = emptyArray()
}

@InvokeArg
class OpenExternalUrlArgs {
    var url: String = ""
}

@InvokeArg
class FetchTextArgs {
    var url: String = ""
    var userAgent: String = ""
    var accept: String? = null
}

@InvokeArg
class HttpRequestArgs {
    var method: String = "GET"
    var url: String = ""
    var headers: Map<String, String>? = null
    var body: String? = null
}

@InvokeArg
class DownloadApkArgs {
    var url: String = ""
    var sha256: String? = null
    var filename: String = ""
    var userAgent: String = ""
}

// Stack v0.5.27 (V1/V2/V3/V4): native media file actions. The frontend
// only ever passes a bare file name; the Kotlin side resolves it inside
// <cacheDir>/stack-media and never accepts an absolute path.
@InvokeArg
class MediaFileArgs {
    var fileName: String = ""
    var mimeType: String = ""
    var displayName: String? = null
    // Stack v0.5.45 (B10): openMediaFile only; true shows the
    // Android "Open with..." app chooser.
    var chooser: Boolean = false
}

@InvokeArg
class ShareTextFileArgs {
    var fileName: String = ""
    var content: String = ""
}

@TauriPlugin
class AccountSessionPlugin(private val activity: Activity) : Plugin(activity) {
    @Volatile
    private var lastDownloadedUrl: String? = null

    @Volatile
    private var lastDownloadedPath: String? = null

    // Text received via Android ACTION_SEND ("Share to Stack"). The value is
    // consumed (cleared) the first time the frontend reads it, so a shared
    // text is never delivered twice.
    @Volatile
    private var pendingSharedText: String? = null

    private fun captureSharedText(intent: Intent?) {
        if (intent?.action != Intent.ACTION_SEND) return
        if (intent.type?.startsWith("text/") != true) return
        val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)?.trim().orEmpty()
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim().orEmpty()
        if (text.isEmpty()) return
        val combined = if (subject.isNotEmpty() && !text.contains(subject)) "$subject\n$text" else text
        pendingSharedText = combined.take(20000)
    }

    override fun load(webView: WebView) {
        super.load(webView)
        // Cold start: the launch intent is already on the activity.
        captureSharedText(activity.intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        captureSharedText(intent)
    }

    @Command
    fun getPendingSharedText(invoke: Invoke) {
        // Also check the current activity intent, in case the intent arrived
        // before the plugin finished loading.
        captureSharedText(activity.intent)
        val ret = JSObject()
        val text = pendingSharedText
        pendingSharedText = null
        ret.put("text", text ?: "")
        invoke.resolve(ret)
    }

    @Command
    fun setUiLanguage(invoke: Invoke) {
        val args = invoke.parseArgs(UiLanguageArgs::class.java)
        AccountSessionLanguage.english = args.english
        args.language?.takeIf { it.isNotBlank() }?.let { AccountSessionLanguage.language = it }
        invoke.resolve(JSObject())
    }

    // Stack v0.5.73 tahap 4: mirror the resolved app theme natively
    // (status/navigation bar icon appearance on the main activity,
    // persisted for AccountWebActivity and cold starts).
    @Command
    fun setAppTheme(invoke: Invoke) {
        val args = invoke.parseArgs(AppThemeArgs::class.java)
        AccountSessionTheme.store(activity, args.effectiveDark)
        activity.runOnUiThread {
            AccountSessionTheme.applyTo(activity, args.effectiveDark)
        }
        invoke.resolve(JSObject())
    }

    @Command
    fun subscribeEvents(invoke: Invoke) {
        val args = invoke.parseArgs(SubscribeEventsArgs::class.java)
        AccountSessionCoordinator.setEventChannel(args.channel)
        invoke.resolve(JSObject())
    }

    @Command
    fun checkCapabilities(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                val supported = WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)
                val profiles = JSArray()
                if (supported) {
                    for (name in ProfileStore.getInstance().allProfileNames) {
                        profiles.put(name)
                    }
                }
                val ret = JSObject().apply {
                    put("multiProfileSupported", supported)
                    put("profileNames", profiles)
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("检测 Android WebView 能力异常", "Failed to check Android WebView capabilities", "Gagal memeriksa kemampuan Android WebView"))
            }
        }
    }

    @Command
    fun openAccountSession(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(OpenSessionArgs::class.java)
            activity.runOnUiThread {
                try {
                    if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                        invoke.reject(AccountSessionLanguage.text3("系统 WebView 不支持 MULTI_PROFILE", "System WebView does not support MULTI_PROFILE", "WebView sistem tidak mendukung MULTI_PROFILE"))
                        return@runOnUiThread
                    }
                    if (args.isColdStart) {
                        val allNames = ProfileStore.getInstance().allProfileNames
                        if (!allNames.contains(args.uuid)) {
                            invoke.reject(AccountSessionLanguage.text3("已提交账号的 Profile 不存在", "The submitted account's profile does not exist", "Profile akun yang dikirim tidak ada"))
                            return@runOnUiThread
                        }
                    }

                    val spec = AndroidAccountSessionSpec(
                        providerId = args.providerId,
                        providerName = args.providerName,
                        uuid = args.uuid,
                        alias = args.alias,
                        autoAlias = args.autoAlias,
                        entryUrl = args.entryUrl,
                        category = args.category ?: "agent",
                        allowedHosts = args.allowedHosts.toList(),
                        timezone = args.timezone,
                        timezoneInitScript = args.timezoneInitScript,
                        proxyUrl = args.proxyUrl,
                        switchSeq = args.switchSeq,
                        viewInstanceId = args.viewInstanceId,
                        isColdStart = args.isColdStart,
                    )

                    val existing = AccountSessionCoordinator.beginSession(spec)
                    if (!AccountSessionCoordinator.isCurrent(spec.switchSeq, spec.viewInstanceId)) {
                        invoke.reject(AccountSessionLanguage.text3("切换请求已过期", "Switch request has expired", "Permintaan beralih sudah kedaluwarsa"))
                        return@runOnUiThread
                    }
                    if (existing != null && !existing.isFinishing && !existing.isDestroyed) {
                        existing.bindSessionSpec(spec)
                        // Activity tab mungkin di belakang daftar akun:
                        // bawa ke depan tanpa membuat instance baru.
                        val front = Intent(activity, AccountWebActivity::class.java).apply {
                            addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                        }
                        runCatching { activity.startActivity(front) }
                    } else {
                        val intent = Intent(activity, AccountWebActivity::class.java).apply {
                            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
                        }
                        activity.startActivity(intent)
                    }
                    invoke.resolve(JSObject())
                } catch (t: Throwable) {
                    invoke.reject(AccountSessionLanguage.text3("打开账号会话失败: ${t.message ?: t.javaClass.simpleName}", "Failed to open account session: ${t.message ?: t.javaClass.simpleName}", "Gagal membuka sesi akun: ${t.message ?: t.javaClass.simpleName}"))
                }
            }
        } catch (t: Throwable) {
            invoke.reject(AccountSessionLanguage.text3("打开账号会话失败: ${t.message ?: t.javaClass.simpleName}", "Failed to open account session: ${t.message ?: t.javaClass.simpleName}", "Gagal membuka sesi akun: ${t.message ?: t.javaClass.simpleName}"))
        }
    }

    // v0.5.84: Rust mendorong daftar akun yang bisa dibuka sebagai tab
    // ke picker di dalam browser akun. Dipanggil Rust saja, bukan
    // frontend, jadi tidak ada ACL command baru.
    @Command
    fun setTabPickerAccounts(invoke: Invoke) {
        val args = invoke.parseArgs(SetTabPickerAccountsArgs::class.java)
        AccountSessionCoordinator.setTabPickerAccounts(
            args.accounts.map {
                TabPickerAccount(it.providerId, it.providerName, it.uuid, it.alias, it.category)
            },
        )
        invoke.resolve(JSObject())
    }

    @Command
    fun updateAccountTitle(invoke: Invoke) {
        val args = invoke.parseArgs(UpdateTitleArgs::class.java)
        activity.runOnUiThread {
            AccountSessionCoordinator.markCommittedAndReveal(args.switchSeq, args.title)
            invoke.resolve(JSObject())
        }
    }

    @Command
    fun closeActiveSession(invoke: Invoke) {
        val args = invoke.parseArgs(CloseSessionArgs::class.java)
        activity.runOnUiThread {
            val previous = AccountSessionCoordinator.currentActiveSpec()
            val act = AccountSessionCoordinator.invalidateAndClose(args.switchSeq)
            act?.closeAndFinishFromManager(keepPage = previous != null && args.switchSeq > previous.switchSeq)
            invoke.resolve(JSObject())
        }
    }

    @Command
    fun deleteProfile(invoke: Invoke) {
        val args = invoke.parseArgs(DeleteProfileArgs::class.java)
        activity.runOnUiThread {
            try {
                if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                    invoke.resolve(JSObject())
                    return@runOnUiThread
                }
                if (AccountSessionCoordinator.isUuidActive(args.uuid)) {
                    invoke.reject(AccountSessionLanguage.text3("目标 Profile 视图尚未销毁", "Target profile view has not been destroyed yet", "Tampilan profile target belum dihancurkan"))
                    return@runOnUiThread
                }
                RecentAccountPages.discardProfile(args.uuid)
                val store = ProfileStore.getInstance()
                if (store.allProfileNames.contains(args.uuid)) {
                    val deleted = store.deleteProfile(args.uuid)
                    if (!deleted) {
                        invoke.reject(AccountSessionLanguage.text3("系统 Profile 正在被占用，待下次启动重试", "System profile is in use, please retry on next launch", "Profile sistem sedang dipakai, coba lagi saat peluncuran berikutnya"))
                        return@runOnUiThread
                    }
                }
                invoke.resolve(JSObject())
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("删除 Android Profile 失败", "Failed to delete Android profile", "Gagal menghapus profile Android"))
            }
        }
    }

    @Command
    fun copyProfileCookie(invoke: Invoke) {
        val args = invoke.parseArgs(CopyProfileCookieArgs::class.java)
        activity.runOnUiThread {
            try {
                val cookies = if (!args.text.isNullOrEmpty()) {
                    args.text!!
                } else {
                    if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                        invoke.reject(AccountSessionLanguage.text3("系统 WebView 不支持 MULTI_PROFILE", "System WebView does not support MULTI_PROFILE", "WebView sistem tidak mendukung MULTI_PROFILE"))
                        return@runOnUiThread
                    }
                    ProfileStore.getInstance().getProfile(args.uuid)
                        ?.cookieManager?.getCookie(args.url)
                }
                if (cookies.isNullOrEmpty()) {
                    invoke.reject(AccountSessionLanguage.text3("该账号暂无可复制的 Cookie，请先登录", "This account has no cookies to copy yet, please sign in first", "Akun ini belum memiliki cookie yang bisa disalin, silakan masuk dulu"))
                    return@runOnUiThread
                }
                val clipboard = activity.getSystemService(ClipboardManager::class.java)
                if (clipboard == null) {
                    invoke.reject(AccountSessionLanguage.text3("无法写入系统剪贴板，请重试", "Could not write to the system clipboard, please try again", "Tidak dapat menulis ke papan klip sistem, coba lagi"))
                    return@runOnUiThread
                }
                val clip = ClipData.newPlainText("Cookie", cookies)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    clip.description.extras = PersistableBundle().apply {
                        putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                    }
                }
                clipboard.setPrimaryClip(clip)
                invoke.resolve(JSObject())
            } catch (error: Exception) {
                invoke.reject(AccountSessionLanguage.text3("复制 Cookie 失败，请稍后重试", "Failed to copy cookies, please try again later", "Gagal menyalin cookie, coba lagi nanti"))
            }
        }
    }

    @Command
    fun importProfileCookies(invoke: Invoke) {
        val args = invoke.parseArgs(ImportProfileCookiesArgs::class.java)
        activity.runOnUiThread {
            try {
                if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                    invoke.reject(AccountSessionLanguage.text3("系统 WebView 不支持 MULTI_PROFILE", "System WebView does not support MULTI_PROFILE", "WebView sistem tidak mendukung MULTI_PROFILE"))
                    return@runOnUiThread
                }
                val cookieManager = ProfileStore.getInstance().getOrCreateProfile(args.uuid).cookieManager
                cookieManager.setAcceptCookie(true)
                val pairs = ArrayList<Pair<String, String>>()
                if (args.cookieSpecs.isNotEmpty()) {
                    for (spec in args.cookieSpecs) {
                        val name = spec.name.trim()
                        if (name.isEmpty()) continue
                        val rawDom = spec.domain.trim().lowercase()
                        val bareHost = rawDom.trimStart('.')
                        val targetUrl = if (bareHost.isNotEmpty() && !bareHost.contains('/') && !bareHost.contains(' ')) {
                            "https://$bareHost/"
                        } else {
                            args.url
                        }
                        val path = spec.path.ifBlank { "/" }
                        val maxAge = (spec.maxAgeSecs ?: 604800L).coerceIn(60L, 365L * 86400L)
                        val sb = StringBuilder()
                        sb.append(name).append('=').append(spec.value)
                        if (!name.startsWith("__Host-") && rawDom.startsWith(".")) {
                            sb.append("; Domain=").append(rawDom)
                        }
                        sb.append("; Path=").append(path)
                        sb.append("; Max-Age=").append(maxAge)
                        if (spec.secure) sb.append("; Secure")
                        if (spec.httpOnly) sb.append("; HttpOnly")
                        when (spec.sameSite?.trim()?.lowercase()) {
                            "lax" -> sb.append("; SameSite=Lax")
                            "strict" -> sb.append("; SameSite=Strict")
                            "none", "no_restriction" -> sb.append("; SameSite=None")
                        }
                        pairs.add(Pair(targetUrl, sb.toString()))
                    }
                } else {
                    for (header in args.cookies) {
                        if (header.isNotBlank()) {
                            val targetUrl = resolveCookieTargetUrl(header, args.url)
                            pairs.add(Pair(targetUrl, header))
                        }
                    }
                }
                if (pairs.isEmpty()) {
                    invoke.reject(AccountSessionLanguage.text3("未生成可写入 Android 容器的 Cookie，请检查格式", "No cookies were generated for the Android container, please check the format", "Tidak ada cookie yang dibuat untuk wadah Android, periksa formatnya"))
                    return@runOnUiThread
                }
                RecentAccountPages.discardProfile(args.uuid)
                val remaining = AtomicInteger(pairs.size)
                for ((targetUrl, header) in pairs) {
                    cookieManager.setCookie(targetUrl, header) {
                        if (remaining.decrementAndGet() == 0) {
                            cookieManager.flush()
                            invoke.resolve(JSObject())
                        }
                    }
                }
            } catch (error: Exception) {
                invoke.reject(AccountSessionLanguage.text3("导入 Cookie 失败，请检查格式后重试", "Failed to import cookies, please check the format and try again", "Gagal mengimpor cookie, periksa formatnya lalu coba lagi"))
            }
        }
    }

    private fun resolveCookieTargetUrl(header: String, fallbackUrl: String): String {
        val parts = header.split(';')
        for (i in 1 until parts.size) {
            val kv = parts[i].trim()
            if (kv.startsWith("domain=", ignoreCase = true)) {
                val rawDomain = kv.substring(7).trim().trim('.', ' ', '"')
                if (rawDomain.isNotEmpty() && !rawDomain.contains('/') && !rawDomain.contains(' ')) {
                    return "https://$rawDomain/"
                }
            }
        }
        return fallbackUrl
    }

    @Command
    fun exportProfileCookies(invoke: Invoke) {
        val args = invoke.parseArgs(ExportProfileCookiesArgs::class.java)
        activity.runOnUiThread {
            try {
                if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                    invoke.reject(AccountSessionLanguage.text3("系统 WebView 不支持 MULTI_PROFILE", "System WebView does not support MULTI_PROFILE", "WebView sistem tidak mendukung MULTI_PROFILE"))
                    return@runOnUiThread
                }
                val cookieManager = ProfileStore.getInstance().getProfile(args.uuid)?.cookieManager
                val arr = JSArray()
                val allowedSet = args.allowedHosts
                    .map { it.trim().trimStart('.').lowercase() }
                    .filter { it.isNotEmpty() }
                    .toSet()
                if (cookieManager != null) {
                    val seen = HashSet<String>()
                    for (rawUrl in args.urls) {
                        val u = rawUrl.trim()
                        if (u.isEmpty()) continue
                        val host = try {
                            Uri.parse(u).host?.lowercase()?.trimStart('.') ?: ""
                        } catch (_: Exception) {
                            ""
                        }
                        if (host.isEmpty()) continue
                        val rawCookie = cookieManager.getCookie(u) ?: continue
                        for (pair in rawCookie.split(';')) {
                            val trimmed = pair.trim()
                            val eqIdx = trimmed.indexOf('=')
                            if (eqIdx <= 0) continue
                            val name = trimmed.substring(0, eqIdx).trim()
                            val value = trimmed.substring(eqIdx + 1).trim()
                            if (name.isEmpty()) continue
                            val dedupKey = "$host|$name"
                            if (!seen.add(dedupKey)) continue
                            val exportedDomain = if (!name.startsWith("__Host-") && allowedSet.contains(host)) {
                                ".$host"
                            } else {
                                host
                            }
                            val item = JSObject().apply {
                                put("name", name)
                                put("value", value)
                                put("domain", exportedDomain)
                                put("path", "/")
                                put("secure", u.startsWith("https://", ignoreCase = true))
                                put("httpOnly", false)
                                put("maxAgeSecs", 604800L)
                            }
                            arr.put(item)
                        }
                    }
                }
                val ret = JSObject().apply {
                    put("cookies", arr)
                }
                invoke.resolve(ret)
            } catch (error: Exception) {
                invoke.reject(AccountSessionLanguage.text3("导出 Cookie 失败，请稍后重试", "Failed to export cookies, please try again later", "Gagal mengekspor cookie, coba lagi nanti"))
            }
        }
    }

    @Command
    fun openExternalUrl(invoke: Invoke) {
        val args = invoke.parseArgs(OpenExternalUrlArgs::class.java)
        activity.runOnUiThread {
            try {
                val uri = Uri.parse(args.url)
                val scheme = uri.scheme?.lowercase() ?: ""
                if (scheme != "http" && scheme != "https") {
                    invoke.reject(AccountSessionLanguage.text3("仅允许打开 http/https 外部链接", "Only http/https external links can be opened", "Hanya tautan eksternal http/https yang dapat dibuka"))
                    return@runOnUiThread
                }
                val intent = Intent(Intent.ACTION_VIEW, uri).apply {
                    addCategory(Intent.CATEGORY_BROWSABLE)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(intent)
                invoke.resolve(JSObject())
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("无法调用系统浏览器打开链接", "Could not open the link in the system browser", "Tidak dapat membuka tautan di browser sistem"))
            }
        }
    }

    @Command
    fun openAuthTab(invoke: Invoke) {
        val args = invoke.parseArgs(OpenExternalUrlArgs::class.java)
        activity.runOnUiThread {
            try {
                val uri = Uri.parse(args.url)
                val scheme = uri.scheme?.lowercase() ?: ""
                if (scheme != "http" && scheme != "https") {
                    invoke.reject(AccountSessionLanguage.text3("仅允许打开 http/https 授权链接", "Only http/https authorization links can be opened", "Hanya tautan otorisasi http/https yang dapat dibuka"))
                    return@runOnUiThread
                }
                val customTabPkg = runCatching {
                    CustomTabsClient.getPackageName(activity, null)
                }.getOrNull()
                val customTabsIntent = CustomTabsIntent.Builder()
                    .setShowTitle(true)
                    .setShareState(CustomTabsIntent.SHARE_STATE_OFF)
                    .setInstantAppsEnabled(false)
                    .build()
                if (!customTabPkg.isNullOrBlank()) {
                    customTabsIntent.intent.`package` = customTabPkg
                }
                try {
                    customTabsIntent.launchUrl(activity, uri)
                } catch (_: Throwable) {
                    val fallback = Intent(Intent.ACTION_VIEW, uri).apply {
                        addCategory(Intent.CATEGORY_BROWSABLE)
                    }
                    activity.startActivity(fallback)
                }
                invoke.resolve(JSObject())
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("无法打开授权弹窗", "Could not open the authorization popup", "Tidak dapat membuka popup otorisasi"))
            }
        }
    }

    @Command
    fun fetchText(invoke: Invoke) {
        val args = invoke.parseArgs(FetchTextArgs::class.java)
        thread(name = "maam-update-fetch") {
            var conn: HttpURLConnection? = null
            try {
                conn = openHttpConnection(args.url, args.userAgent, args.accept, 20_000)
                val status = conn.responseCode
                val stream = if (status in 200..299) conn.inputStream else conn.errorStream
                val body = if (stream != null) {
                    stream.use { input ->
                        val out = ByteArrayOutputStream()
                        val buf = ByteArray(8192)
                        var totalRead = 0
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            totalRead += n
                            if (totalRead > 2 * 1024 * 1024) {
                                throw IllegalStateException(AccountSessionLanguage.text3("响应内容过大", "Response is too large", "Respons terlalu besar"))
                            }
                            out.write(buf, 0, n)
                        }
                        out.toString(Charsets.UTF_8.name())
                    }
                } else {
                    ""
                }
                val ret = JSObject().apply {
                    put("status", status)
                    put("body", body)
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("网络请求失败", "Network request failed", "Permintaan jaringan gagal"))
            } finally {
                conn?.disconnect()
            }
        }
    }

    @Command
    fun httpRequest(invoke: Invoke) {
        val args = invoke.parseArgs(HttpRequestArgs::class.java)
        thread(name = "maam-relay-http") {
            var conn: HttpURLConnection? = null
            try {
                val method = args.method.uppercase()
                if (method !in setOf("GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS")) {
                    throw IllegalArgumentException(AccountSessionLanguage.text3("不支持的 HTTP 方法", "Unsupported HTTP method", "Metode HTTP tidak didukung"))
                }
                val parsed = URL(args.url)
                val allowLocalHttp =
                    parsed.protocol.equals("http", ignoreCase = true) && isPrivateOrLocalHost(parsed.host ?: "")
                if (!parsed.protocol.equals("https", ignoreCase = true) && !allowLocalHttp) {
                    throw IllegalArgumentException(AccountSessionLanguage.text3("仅允许 HTTPS 或局域网内网 WebDAV 地址", "Only HTTPS or local-network WebDAV addresses are allowed", "Hanya alamat HTTPS atau WebDAV jaringan lokal yang diizinkan"))
                }
                conn = (parsed.openConnection() as HttpURLConnection).apply {
                    instanceFollowRedirects = false
                    connectTimeout = 15_000
                    readTimeout = 30_000
                    requestMethod = method
                    useCaches = false
                    args.headers?.forEach { (k, v) ->
                        setRequestProperty(k, v)
                    }
                    if (args.body != null && (method == "POST" || method == "PUT")) {
                        doOutput = true
                        val bytes = args.body!!.toByteArray(Charsets.UTF_8)
                        setFixedLengthStreamingMode(bytes.size)
                        outputStream.use { it.write(bytes) }
                    }
                }
                val status = conn.responseCode
                val stream = if (status in 200..299) conn.inputStream else conn.errorStream
                val body = if (stream != null) {
                    stream.use { input ->
                        val out = ByteArrayOutputStream()
                        val buf = ByteArray(8192)
                        var totalRead = 0
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            totalRead += n
                            if (totalRead > 16 * 1024 * 1024) {
                                throw IllegalStateException(AccountSessionLanguage.text3("响应内容过大", "Response is too large", "Respons terlalu besar"))
                            }
                            out.write(buf, 0, n)
                        }
                        out.toString(Charsets.UTF_8.name())
                    }
                } else {
                    ""
                }
                val ret = JSObject().apply {
                    put("status", status)
                    put("body", body)
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("网络请求失败", "Network request failed", "Permintaan jaringan gagal"))
            } finally {
                conn?.disconnect()
            }
        }
    }

    private fun isPrivateOrLocalHost(host: String): Boolean {
        val lower = host.trim().lowercase()
        if (lower == "localhost" || lower.endsWith(".local") || lower == "127.0.0.1" || lower == "::1" || lower == "[::1]") {
            return true
        }
        val parts = lower.split(".").mapNotNull { it.toIntOrNull() }
        if (parts.size != 4 || parts.any { it !in 0..255 }) {
            return false
        }
        if (parts[0] == 10 || parts[0] == 127) return true
        if (parts[0] == 192 && parts[1] == 168) return true
        if (parts[0] == 172 && parts[1] in 16..31) return true
        if (parts[0] == 169 && parts[1] == 254) return true
        return false
    }

    @Command
    fun downloadAndInstallApk(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadApkArgs::class.java)
        thread(name = "maam-update-apk") {
            var conn: HttpURLConnection? = null
            val rawName = args.filename.substringAfterLast('/').substringAfterLast('\\').trim()
            val safeName = rawName
                .replace(Regex("""[^A-Za-z0-9._-]"""), "_")
                .trimStart('.')
                .ifEmpty { "update.apk" }
                .let { if (it.endsWith(".apk", ignoreCase = true)) it else "$it.apk" }
            val updatesDir = File(activity.cacheDir, "updates").apply { mkdirs() }
            val targetFile = File(updatesDir, safeName)
            val partFile = File(updatesDir, "$safeName.part")
            val expectedSha = args.sha256?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }

            try {
                val canReuse = targetFile.exists() && targetFile.length() > 0L && (
                    (expectedSha != null && computeSha256Hex(targetFile) == expectedSha) ||
                        (expectedSha == null && lastDownloadedUrl == args.url && lastDownloadedPath == targetFile.absolutePath)
                )

                if (!canReuse) {
                    AccountSessionCoordinator.emitUpdateProgress(
                        stage = "downloading",
                        downloaded = 0L,
                        total = null,
                        percent = 0,
                        message = AccountSessionLanguage.text3("正在连接下载服务器...", "Connecting to the download server…", "Menghubungkan ke server unduhan…"),
                    )
                    conn = openHttpConnection(args.url, args.userAgent, null, 60_000)
                    val status = conn.responseCode
                    if (status !in 200..299) {
                        throw IllegalStateException(AccountSessionLanguage.text3("下载更新包失败（HTTP $status）", "Failed to download the update package (HTTP $status)", "Gagal mengunduh paket pembaruan (HTTP $status)"))
                    }
                    val totalBytes = conn.contentLengthLong.takeIf { it > 0L }
                    val digest = MessageDigest.getInstance("SHA-256")
                    var downloaded = 0L
                    var lastEmitTime = 0L
                    var lastEmitPercent = -1

                    if (partFile.exists()) {
                        partFile.delete()
                    }
                    conn.inputStream.use { input ->
                        FileOutputStream(partFile).use { output ->
                            val buf = ByteArray(16 * 1024)
                            while (true) {
                                val n = input.read(buf)
                                if (n <= 0) break
                                output.write(buf, 0, n)
                                digest.update(buf, 0, n)
                                downloaded += n
                                val pct = totalBytes?.let { ((downloaded * 100L) / it).toInt().coerceIn(0, 100) }
                                val now = System.currentTimeMillis()
                                if (now - lastEmitTime >= 150L || (pct != null && pct != lastEmitPercent)) {
                                    lastEmitTime = now
                                    if (pct != null) lastEmitPercent = pct
                                    AccountSessionCoordinator.emitUpdateProgress(
                                        stage = "downloading",
                                        downloaded = downloaded,
                                        total = totalBytes,
                                        percent = pct,
                                        message = AccountSessionLanguage.text3("正在下载安装包...", "Downloading installer…", "Mengunduh paket instalasi…"),
                                    )
                                }
                            }
                            output.fd.sync()
                        }
                    }

                    AccountSessionCoordinator.emitUpdateProgress(
                        stage = "verifying",
                        downloaded = downloaded,
                        total = totalBytes,
                        percent = 100,
                        message = AccountSessionLanguage.text3("正在校验安装包完整性...", "Verifying installer integrity…", "Memverifikasi integritas paket instalasi…"),
                    )
                    val actualSha = digest.digest().joinToString("") { "%02x".format(it) }
                    if (expectedSha != null && actualSha != expectedSha) {
                        partFile.delete()
                        throw IllegalStateException(AccountSessionLanguage.text3("安装包 SHA-256 校验失败，请重试", "Installer SHA-256 verification failed, please try again", "Verifikasi SHA-256 paket instalasi gagal, coba lagi"))
                    }

                    if (targetFile.exists()) {
                        targetFile.delete()
                    }
                    if (!partFile.renameTo(targetFile)) {
                        FileInputStream(partFile).use { input ->
                            FileOutputStream(targetFile).use { output ->
                                input.copyTo(output)
                                output.fd.sync()
                            }
                        }
                        partFile.delete()
                    }

                    updatesDir.listFiles()?.forEach { f ->
                        if (f.name != targetFile.name) {
                            f.delete()
                        }
                    }
                    lastDownloadedUrl = args.url
                    lastDownloadedPath = targetFile.absolutePath
                }

                activity.runOnUiThread {
                    try {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !activity.packageManager.canRequestPackageInstalls()) {
                            val permIntent = Intent(
                                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                Uri.parse("package:${activity.packageName}"),
                            ).apply {
                                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            }
                            activity.startActivity(permIntent)
                            val msg = AccountSessionLanguage.text3("请先开启“允许安装未知来源应用”，开启后返回再次点击安装", "Please enable “Allow installation from unknown sources” first, then return and tap Install again", "Aktifkan dulu “Izinkan instalasi dari sumber tak dikenal”, lalu kembali dan ketuk Instal lagi")
                            AccountSessionCoordinator.emitUpdateProgress(
                                stage = "needs_permission",
                                downloaded = targetFile.length(),
                                total = targetFile.length(),
                                percent = 100,
                                message = msg,
                            )
                            val ret = JSObject().apply {
                                put("status", "needs_permission")
                                put("message", msg)
                            }
                            invoke.resolve(ret)
                            return@runOnUiThread
                        }

                        val apkUri = FileProvider.getUriForFile(
                            activity,
                            "${activity.packageName}.fileprovider",
                            targetFile,
                        )
                        val installIntent = Intent(Intent.ACTION_VIEW).apply {
                            setDataAndType(apkUri, "application/vnd.android.package-archive")
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        }
                        activity.startActivity(installIntent)
                        val msg = AccountSessionLanguage.text3("已调起系统安装器，请按提示完成覆盖更新", "System installer launched, follow the prompts to complete the update", "Penginstal sistem sudah dibuka, ikuti petunjuk untuk menyelesaikan pembaruan")
                        AccountSessionCoordinator.emitUpdateProgress(
                            stage = "ready",
                            downloaded = targetFile.length(),
                            total = targetFile.length(),
                            percent = 100,
                            message = msg,
                        )
                        val ret = JSObject().apply {
                            put("status", "installer_launched")
                            put("message", msg)
                        }
                        invoke.resolve(ret)
                    } catch (t: Throwable) {
                        val err = t.message ?: AccountSessionLanguage.text3("调起系统安装器失败", "Failed to launch the system installer", "Gagal membuka penginstal sistem")
                        AccountSessionCoordinator.emitUpdateProgress("error", 0L, null, null, err)
                        invoke.reject(err)
                    }
                }
            } catch (t: Throwable) {
                if (partFile.exists()) {
                    partFile.delete()
                }
                val err = t.message ?: AccountSessionLanguage.text3("下载更新包失败", "Failed to download the update package", "Gagal mengunduh paket pembaruan")
                AccountSessionCoordinator.emitUpdateProgress("error", 0L, null, null, err)
                invoke.reject(err)
            } finally {
                conn?.disconnect()
            }
        }
    }

    // Stack v0.5.32 (F2): native media file actions. Media files live
    // in the PERSISTENT <app_data_dir>/media, written by the Rust
    // side (storage::media_dir) — the app data dir, not the
    // evictable cache dir. filesDir is <app_data_dir>/files, so the
    // v0.5.31 M4 File(filesDir, "media") pointed at a DIFFERENT dir
    // (.../files/media) and native open/save/share could never find
    // Rust-written files ("File not found"). The frontend only ever
    // passes a bare file name, never an absolute path.
    // The legacy <cacheDir>/stack-media dir is tried as a read-only
    // fallback for files the startup migration could not move
    // (transition aid; logged when used).
    private fun mediaCacheDir(): File = File(activity.applicationInfo.dataDir, "media")

    private fun legacyMediaCacheDir(): File = File(activity.cacheDir, "stack-media")

    private fun safeCacheFileName(raw: String): String? {
        val name = raw.substringAfterLast('/').substringAfterLast('\\').trim()
        if (name.isEmpty() || name == "." || name == "..") return null
        if (name.contains('/') || name.contains('\\')) return null
        return name
    }

    private fun resolveMediaCacheFile(rawName: String): File? {
        val name = safeCacheFileName(rawName) ?: run {
            Log.e("StackMedia", "D1 resolveMediaCacheFile: rejected unsafe name rawName=$rawName")
            return null
        }
        // Stack v0.5.31 (M4): try the persistent dir first, then the
        // legacy cache dir (files the startup migration could not move).
        val dirs = listOf(mediaCacheDir(), legacyMediaCacheDir())
        for ((index, dir) in dirs.withIndex()) {
            val file = File(dir, name)
            val resolved = try {
                val canonicalDir = dir.canonicalPath
                val canonicalFile = file.canonicalPath
                if (!canonicalFile.startsWith("$canonicalDir${File.separator}")) null
                else if (!file.isFile) null
                else file
            } catch (_: Exception) {
                null
            }
            if (resolved != null) {
                if (index > 0) {
                    Log.i("StackMedia", "M4 resolveMediaCacheFile: found in LEGACY dir ${file.absolutePath}")
                }
                return resolved
            }
        }
        // Not found in either dir: log the exact paths tried plus the
        // dir listings, so a Rust/Kotlin path mismatch shows up in
        // logcat next to the Rust D1 lines. Logcat only: no
        // Kotlin-to-Diagnosis bridge exists in this plugin.
        val dir = mediaCacheDir()
        val file = File(dir, name)
        val listing = try {
            dir.list()?.joinToString(",") ?: "<null>"
        } catch (_: Exception) {
            "<list failed>"
        }
        val legacyListing = try {
            legacyMediaCacheDir().list()?.joinToString(",") ?: "<null>"
        } catch (_: Exception) {
            "<list failed>"
        }
        Log.e("StackMedia", "D1 resolveMediaCacheFile: lookup failed tried=${file.absolutePath} dir=${dir.absolutePath} exists=${dir.exists()} isDir=${dir.isDirectory} list=[$listing] legacyList=[$legacyListing] rawName=$rawName")
        return null
    }

    private fun sanitizeDownloadName(raw: String, fallback: String): String {
        val base = raw.substringAfterLast('/').substringAfterLast('\\').trim()
            .replace(Regex("[^A-Za-z0-9._\\- ]"), "_")
            .trim().trimStart('.')
        return base.ifEmpty { fallback }
    }

    private fun fileProviderUri(file: File): Uri =
        FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file)

    // Writes bytes to the public Download folder and returns the display
    // path for the UI plus the content Uri for ACTION_SEND. Android 10+
    // goes through MediaStore; older versions write the file directly
    // (WRITE_EXTERNAL_STORAGE is declared with maxSdkVersion 28) and the
    // Uri comes from the FileProvider (file_paths.xml has an external-path
    // entry covering public external storage).
    private fun writeToDownloads(
        displayName: String,
        mimeType: String,
        write: (java.io.OutputStream) -> Unit,
    ): Pair<String, Uri> {
        val safeName = sanitizeDownloadName(displayName, "stack-file")
        val mime = mimeType.trim().ifEmpty { "application/octet-stream" }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, safeName)
                put(MediaStore.MediaColumns.MIME_TYPE, mime)
                put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val resolver = activity.contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException(AccountSessionLanguage.text3("无法写入下载文件夹", "Could not write to the Download folder", "Tidak dapat menulis ke folder Download"))
            try {
                resolver.openOutputStream(uri)?.use { out -> write(out) }
                    ?: throw IllegalStateException(AccountSessionLanguage.text3("无法写入下载文件夹", "Could not write to the Download folder", "Tidak dapat menulis ke folder Download"))
                val done = ContentValues().apply {
                    put(MediaStore.MediaColumns.IS_PENDING, 0)
                }
                resolver.update(uri, done, null, null)
            } catch (t: Throwable) {
                runCatching { resolver.delete(uri, null, null) }
                throw t
            }
            return "${Environment.DIRECTORY_DOWNLOADS}/$safeName" to uri
        } else {
            @Suppress("DEPRECATION")
            val downloadsDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            downloadsDir.mkdirs()
            val dot = safeName.lastIndexOf('.')
            val stem = if (dot > 0) safeName.substring(0, dot) else safeName
            val ext = if (dot > 0) safeName.substring(dot) else ""
            var target = File(downloadsDir, safeName)
            var n = 1
            while (target.exists()) {
                target = File(downloadsDir, "$stem ($n)$ext")
                n++
            }
            FileOutputStream(target).use { out -> write(out) }
            return "${Environment.DIRECTORY_DOWNLOADS}/${target.name}" to fileProviderUri(target)
        }
    }

    private fun launchShareSheet(uri: Uri, mimeType: String, displayName: String): Boolean {
        val mime = mimeType.trim().ifEmpty { "application/octet-stream" }
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = mime
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, displayName)
            clipData = ClipData.newUri(activity.contentResolver, displayName, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        // Stack v0.5.46: no resolveActivity pre-check — package
        // visibility (Android 11+) makes it return null even when
        // share targets exist. Launch directly; only a real
        // ActivityNotFoundException means no app can take it.
        // (<queries> in the plugin manifest also declares the
        // ACTION_SEND/ACTION_VIEW visibility this relies on.)
        val chooser = Intent.createChooser(
            intent,
            AccountSessionLanguage.text3("分享文件", "Share file", "Bagikan file"),
        )
        return try {
            activity.startActivity(chooser)
            true
        } catch (e: ActivityNotFoundException) {
            false
        }
    }

    @Command
    fun shareMediaFile(invoke: Invoke) {
        val args = invoke.parseArgs(MediaFileArgs::class.java)
        activity.runOnUiThread {
            val file = resolveMediaCacheFile(args.fileName)
            if (file == null) {
                val ret = JSObject().apply {
                    put("ok", false)
                    put("message", AccountSessionLanguage.text3("文件不存在或已被清除", "File not found or already cleared", "File tidak ditemukan atau sudah dihapus"))
                }
                invoke.resolve(ret)
                return@runOnUiThread
            }
            try {
                val uri = fileProviderUri(file)
                val displayName = args.displayName?.trim()?.takeIf { it.isNotEmpty() } ?: file.name
                val shared = launchShareSheet(uri, args.mimeType, displayName)
                val ret = JSObject().apply {
                    put("ok", shared)
                    put("message", if (shared) "" else AccountSessionLanguage.text3("没有可用的分享应用", "No app available to share with", "Tidak ada aplikasi berbagi yang tersedia"))
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("分享文件失败", "Failed to share the file", "Gagal membagikan file"))
            }
        }
    }

    @Command
    fun saveMediaFile(invoke: Invoke) {
        val args = invoke.parseArgs(MediaFileArgs::class.java)
        thread(name = "maam-save-media") {
            try {
                val file = resolveMediaCacheFile(args.fileName)
                    ?: throw IllegalStateException(AccountSessionLanguage.text3("文件不存在或已被清除", "File not found or already cleared", "File tidak ditemukan atau sudah dihapus"))
                val displayName = args.displayName?.trim()?.takeIf { it.isNotEmpty() } ?: file.name
                val (displayPath, _) = writeToDownloads(displayName, args.mimeType) { out ->
                    FileInputStream(file).use { input -> input.copyTo(out) }
                }
                val ret = JSObject().apply {
                    put("ok", true)
                    put("path", displayPath)
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("保存文件失败", "Failed to save the file", "Gagal menyimpan file"))
            }
        }
    }

    @Command
    fun openMediaFile(invoke: Invoke) {
        val args = invoke.parseArgs(MediaFileArgs::class.java)
        activity.runOnUiThread {
            val file = resolveMediaCacheFile(args.fileName)
            if (file == null) {
                val ret = JSObject().apply {
                    put("ok", false)
                    put("message", AccountSessionLanguage.text3("文件不存在或已被清除", "File not found or already cleared", "File tidak ditemukan atau sudah dihapus"))
                }
                invoke.resolve(ret)
                return@runOnUiThread
            }
            try {
                val mime = args.mimeType.trim().ifEmpty { "application/octet-stream" }
                val uri = fileProviderUri(file)
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, mime)
                    clipData = ClipData.newUri(activity.contentResolver, file.name, uri)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                // Stack v0.5.46: no resolveActivity pre-check — package
                // visibility (Android 11+) made it return null on the
                // user's phone even with many viewer apps installed,
                // so "Open with" always claimed no app could open the
                // file. Launch directly (chooser or plain); only a
                // real ActivityNotFoundException earns the no-app
                // message. <queries> in the plugin manifest declares
                // the ACTION_VIEW content visibility so the chooser
                // can list the handlers.
                try {
                    if (args.chooser) {
                        // Stack v0.5.45 (B10): "Open with..." — the same
                        // view intent inside createChooser, so the user
                        // picks the app even when a default exists. The
                        // grant flag rides the chooser too.
                        val chooser = Intent.createChooser(
                            intent,
                            AccountSessionLanguage.text3("打开方式", "Open with", "Buka dengan"),
                        ).apply {
                            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        }
                        activity.startActivity(chooser)
                    } else {
                        activity.startActivity(intent)
                    }
                } catch (e: ActivityNotFoundException) {
                    val ret = JSObject().apply {
                        put("ok", false)
                        put("message", AccountSessionLanguage.text3("没有可打开此文件的应用", "No app can open this file", "Tidak ada aplikasi yang bisa membuka file ini"))
                    }
                    invoke.resolve(ret)
                    return@runOnUiThread
                }
                val ret = JSObject().apply {
                    put("ok", true)
                    put("message", "")
                }
                invoke.resolve(ret)
            } catch (t: Throwable) {
                val ret = JSObject().apply {
                    put("ok", false)
                    put("message", t.message ?: AccountSessionLanguage.text3("无法打开文件", "Could not open the file", "Tidak dapat membuka file"))
                }
                invoke.resolve(ret)
            }
        }
    }

    @Command
    fun shareTextFile(invoke: Invoke) {
        val args = invoke.parseArgs(ShareTextFileArgs::class.java)
        thread(name = "maam-share-text") {
            try {
                val fileName = sanitizeDownloadName(args.fileName, "stack-diag-log.txt")
                val bytes = args.content.toByteArray(Charsets.UTF_8)
                val (displayPath, uri) = writeToDownloads(fileName, "text/plain") { out ->
                    out.write(bytes)
                }
                activity.runOnUiThread {
                    // If no app can share, the file is still saved — the
                    // frontend falls back to the "saved in Download/…" notice.
                    runCatching { launchShareSheet(uri, "text/plain", fileName) }
                    val ret = JSObject().apply {
                        put("ok", true)
                        put("path", displayPath)
                    }
                    invoke.resolve(ret)
                }
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("保存日志文件失败", "Failed to save the log file", "Gagal menyimpan file log"))
            }
        }
    }

    private fun openHttpConnection(
        rawUrl: String,
        userAgent: String,
        accept: String?,
        readTimeoutMs: Int,
    ): HttpURLConnection {
        var currentUrl = URL(rawUrl)
        if (!currentUrl.protocol.equals("https", ignoreCase = true)) {
            throw IllegalArgumentException(AccountSessionLanguage.text3("仅允许 HTTPS 更新地址", "Only HTTPS update URLs are allowed", "Hanya alamat pembaruan HTTPS yang diizinkan"))
        }
        for (hop in 0 until 10) {
            val conn = (currentUrl.openConnection() as HttpURLConnection).apply {
                connectTimeout = 15_000
                readTimeout = readTimeoutMs
                instanceFollowRedirects = false
                if (userAgent.isNotEmpty()) {
                    setRequestProperty("User-Agent", userAgent)
                }
                if (!accept.isNullOrEmpty()) {
                    setRequestProperty("Accept", accept)
                }
            }
            val code = conn.responseCode
            if (code == HttpURLConnection.HTTP_MOVED_PERM ||
                code == HttpURLConnection.HTTP_MOVED_TEMP ||
                code == HttpURLConnection.HTTP_SEE_OTHER ||
                code == 307 ||
                code == 308
            ) {
                val location = conn.getHeaderField("Location")
                conn.disconnect()
                if (location.isNullOrEmpty()) {
                    throw IllegalStateException(AccountSessionLanguage.text3("重定向缺少 Location 头", "Redirect is missing the Location header", "Pengalihan tidak memiliki header Location"))
                }
                val nextUrl = URL(currentUrl, location)
                if (!nextUrl.protocol.equals("https", ignoreCase = true)) {
                    throw IllegalStateException(AccountSessionLanguage.text3("重定向到非 HTTPS 地址已被拒绝", "Redirect to a non-HTTPS address was refused", "Pengalihan ke alamat non-HTTPS ditolak"))
                }
                currentUrl = nextUrl
                continue
            }
            return conn
        }
        throw IllegalStateException(AccountSessionLanguage.text3("网络重定向次数过多", "Too many network redirects", "Terlalu banyak pengalihan jaringan"))
    }

    @Command
    fun scanQrCode(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                QrScannerBridge.setCallback { content, cancelled, error ->
                    if (error != null) {
                        invoke.reject(error)
                    } else {
                        val ret = JSObject().apply {
                            put("content", content ?: "")
                            put("cancelled", cancelled)
                        }
                        invoke.resolve(ret)
                    }
                }
                val intent = Intent(activity, QrScannerActivity::class.java)
                activity.startActivity(intent)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: AccountSessionLanguage.text3("无法打开扫码界面", "Could not open the QR scanner", "Tidak dapat membuka pemindai QR"))
            }
        }
    }

    private fun computeSha256Hex(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buf = ByteArray(16 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                digest.update(buf, 0, n)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }
}
