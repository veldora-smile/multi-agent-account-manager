package com.ldjx.accountmanager

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.app.AlertDialog
import android.database.sqlite.SQLiteDatabase
import android.net.Uri
import android.text.Editable
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import java.text.SimpleDateFormat
import java.util.Date
import java.io.File
import java.security.MessageDigest
import java.util.Locale

/**
 * DevTools panel for the account browser (Stack v0.5.81): Cookies,
 * Storage and Token/JWT for the page currently open in this account's
 * own WebView profile. Values are the user's own login secrets: they
 * live only in this panel's memory, are masked by default, reach the
 * clipboard only on an explicit tap, and are cleared on close. Nothing
 * here is logged, persisted or synced.
 */
internal class AccountDevToolsPanel(
    private val activity: Activity,
    private val host: Host,
) {
    interface Host {
        fun currentUrl(): String?
        fun cookieHeaderFor(url: String): String?
        fun evaluateJs(script: String, callback: (String?) -> Unit)
        /** WebView profile name of the current account (its UUID). */
        fun profileName(): String?
        fun setCookie(url: String, header: String, callback: (Boolean) -> Unit)
        fun flushCookies()
        fun reloadPage()
        fun proxyActive(): Boolean
        /** Raw IP-echo JSON fetched through this account's WebView profile. */
        fun checkExitIp(callback: (String?) -> Unit)
    }

    private enum class Tab { COOKIES, STORAGE, INDEXEDDB, TOKEN }

    private val theme = StackBrowserTheme(activity)

    val root: LinearLayout

    private val titleView: TextView
    private val noteView: TextView
    private val searchInput: EditText
    private val listContainer: LinearLayout
    private val tabButtons = HashMap<Tab, Button>()
    private val copyAllBtn: Button
    private val exportBtn: Button
    private val importBtn: Button
    private val ipBtn: Button
    private val clearBtn: Button
    private val ipView: TextView

    private var tab = Tab.COOKIES
    private var pageUrl: String = ""
    private var cookies: List<DevToolsParse.NameValue> = emptyList()
    private var localStorage: List<DevToolsParse.NameValue> = emptyList()
    private var sessionStorage: List<DevToolsParse.NameValue> = emptyList()
    private var storageError: String? = null
    private var storageLoaded = false
    private var cookieMetas: List<DevToolsExpiry.CookieMeta> = emptyList()
    private var seenByName: Map<String, DevToolsExpiry.SeenRecord> = emptyMap()
    private var indexedDb: List<DevToolsParse.NameValue> = emptyList()
    private var indexedDbError: String? = null
    private var indexedDbLoaded = false
    private var ipResultText: String? = null
    private var ipChecking = false
    private val revealed = HashSet<String>()

    val isOpen: Boolean get() = root.visibility == View.VISIBLE

    init {
        root = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            setBackgroundColor(theme.bg)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        val header = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(theme.bar)
            setPadding(dp(12), dp(6), dp(10), dp(6))
            minimumHeight = dp(52)
        }
        titleView = TextView(activity).apply {
            text = "DevTools"
            setTextColor(theme.text)
            textSize = 15f
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        val refreshBtn = smallButton("↻") { refresh() }
        val closeBtn = smallButton("✕") { close() }
        theme.styleIconButton(refreshBtn, textSizeSp = 16f)
        theme.styleIconButton(closeBtn, textSizeSp = 14f)
        header.addView(titleView)
        header.addView(refreshBtn)
        header.addView(closeBtn)
        root.addView(header)

        noteView = TextView(activity).apply {
            setTextColor(theme.warnText)
            textSize = 12f
            background = theme.shape(activity, theme.warnBg, radiusDp = 14, stroke = theme.warnBorder)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(dp(12), dp(8), dp(12), dp(4)) }
        }
        root.addView(noteView)

        val tabRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), dp(4), dp(12), dp(4))
        }
        for ((t, label) in listOf(
            Tab.COOKIES to "Cookies",
            Tab.STORAGE to "Storage",
            Tab.INDEXEDDB to "IndexedDB",
            Tab.TOKEN to "Token / JWT",
        )) {
            val btn = Button(activity).apply {
                text = label
                textSize = 13f
                isAllCaps = false
                layoutParams = LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f,
                ).apply { setMargins(dp(2), 0, dp(2), 0) }
                setOnClickListener {
                    tab = t
                    render()
                }
            }
            tabButtons[t] = btn
            tabRow.addView(btn)
        }
        root.addView(tabRow)

        searchInput = EditText(activity).apply {
            textSize = 14f
            maxLines = 1
            setTextColor(theme.text)
            setHintTextColor(theme.muted)
            background = theme.shape(activity, theme.surface)
            setPadding(dp(16), dp(10), dp(16), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(dp(12), dp(2), dp(12), dp(2)) }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
                override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    if (isOpen) render()
                }
            })
        }
        root.addView(searchInput)

        val actionRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), dp(2), dp(12), dp(6))
        }
        copyAllBtn = Button(activity).apply {
            textSize = 13f
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { copyAll() }
        }
        exportBtn = Button(activity).apply {
            textSize = 13f
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { exportJson() }
        }
        actionRow.addView(copyAllBtn)
        actionRow.addView(exportBtn)
        root.addView(actionRow)

        val toolRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), 0, dp(12), dp(6))
        }
        importBtn = Button(activity).apply {
            textSize = 13f
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { showImportDialog() }
        }
        ipBtn = Button(activity).apply {
            textSize = 13f
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { checkIp() }
        }
        clearBtn = Button(activity).apply {
            textSize = 13f
            isAllCaps = false
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                .apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { confirmClearSiteData() }
        }
        toolRow.addView(importBtn)
        toolRow.addView(ipBtn)
        toolRow.addView(clearBtn)
        root.addView(toolRow)

        ipView = TextView(activity).apply {
            setTextColor(theme.accentDeep)
            textSize = 12.5f
            background = theme.shape(activity, theme.accentSoft, radiusDp = 14)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(dp(12), 0, dp(12), dp(6)) }
            visibility = View.GONE
        }
        root.addView(ipView)

        val scroll = ScrollView(activity).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f,
            )
        }
        listContainer = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(12), dp(4), dp(12), dp(24))
        }
        scroll.addView(listContainer)
        root.addView(scroll)
    }

    fun open() {
        root.visibility = View.VISIBLE
        refresh()
    }

    fun close() {
        root.visibility = View.GONE
        // Drop every secret from UI memory.
        cookies = emptyList()
        cookieMetas = emptyList()
        seenByName = emptyMap()
        localStorage = emptyList()
        sessionStorage = emptyList()
        indexedDb = emptyList()
        indexedDbError = null
        indexedDbLoaded = false
        ipResultText = null
        ipChecking = false
        storageError = null
        storageLoaded = false
        revealed.clear()
        searchInput.setText("")
        listContainer.removeAllViews()
    }

    private fun refresh() {
        pageUrl = host.currentUrl().orEmpty()
        val hostName = try {
            Uri.parse(pageUrl).host ?: pageUrl
        } catch (_: Exception) {
            pageUrl
        }
        titleView.text = "DevTools · $hostName"
        noteView.text = AccountSessionLanguage.text3(
            "这些值是登录钥匙，拿到的人可直接登录。默认隐藏，点按才显示/复制；关闭面板即清除，不写入日志或同步。Cookie 过期时间在可用时从本账号配置存储只读读取；否则显示未知并附首次/最近可见监测。",
            "These values are login keys — anyone holding them can sign in. Masked by default, tap to reveal/copy; cleared when the panel closes, never logged or synced. Cookie expiry is read read-only from this account profile store when available; otherwise it is shown as unknown with first/last seen monitoring.",
            "Nilai ini kunci login — yang memegangnya bisa langsung masuk. Tersamar secara default, ketuk untuk menampilkan/menyalin; dibersihkan saat panel ditutup, tidak masuk log atau sync. Masa berlaku cookie dibaca read-only dari penyimpanan profil akun ini bila tersedia; bila tidak, ditampilkan tidak diketahui plus pantauan pertama/terakhir terlihat.",
        )
        searchInput.hint = AccountSessionLanguage.text3("搜索名称", "Search name", "Cari nama")
        host.flushCookies()
        cookies = if (pageUrl.isBlank()) {
            emptyList()
        } else {
            DevToolsParse.parseCookieHeader(host.cookieHeaderFor(pageUrl))
        }
        cookieMetas = emptyList()
        seenByName = updateSeenMonitoring()
        storageLoaded = false
        storageError = null
        localStorage = emptyList()
        sessionStorage = emptyList()
        indexedDb = emptyList()
        indexedDbError = null
        indexedDbLoaded = false
        render()
        loadCookieMetasAsync()
        loadIndexedDb()
        host.evaluateJs(STORAGE_SCRIPT) { result ->
            if (!isOpen) return@evaluateJs
            val dump = DevToolsParse.parseStoragePayload(result)
            localStorage = dump.local
            sessionStorage = dump.session
            storageError = dump.error
            storageLoaded = true
            render()
        }
    }

    private fun filtered(items: List<DevToolsParse.NameValue>): List<DevToolsParse.NameValue> {
        val q = searchInput.text?.toString()?.trim()?.lowercase().orEmpty()
        if (q.isEmpty()) return items
        return items.filter { it.name.lowercase().contains(q) }
    }

    private fun render() {
        if (!isOpen) return
        for ((t, btn) in tabButtons) {
            theme.stylePillButton(btn, selected = t == tab, textSizeSp = 12.5f)
            btn.setPadding(dp(6), dp(8), dp(6), dp(8))
        }
        theme.stylePillButton(copyAllBtn, primary = true)
        copyAllBtn.setPadding(dp(8), dp(9), dp(8), dp(9))
        theme.stylePillButton(exportBtn)
        exportBtn.setPadding(dp(8), dp(9), dp(8), dp(9))
        theme.stylePillButton(importBtn, selected = true)
        importBtn.setPadding(dp(8), dp(9), dp(8), dp(9))
        theme.stylePillButton(ipBtn)
        ipBtn.setPadding(dp(8), dp(9), dp(8), dp(9))
        theme.stylePillButton(clearBtn, danger = true)
        clearBtn.setPadding(dp(8), dp(9), dp(8), dp(9))
        copyAllBtn.text = when (tab) {
            Tab.COOKIES -> AccountSessionLanguage.text3(
                "复制全部 (Cookie 头)", "Copy all (Cookie header)", "Salin semua (header Cookie)",
            )
            Tab.STORAGE, Tab.INDEXEDDB -> AccountSessionLanguage.text3(
                "复制全部 JSON", "Copy all JSON", "Salin semua JSON",
            )
            Tab.TOKEN -> AccountSessionLanguage.text3(
                "复制全部 Token", "Copy all tokens", "Salin semua Token",
            )
        }
        exportBtn.text = AccountSessionLanguage.text3(
            "导出 JSON", "Export JSON", "Ekspor JSON",
        )
        exportBtn.visibility = if (tab == Tab.TOKEN) View.GONE else View.VISIBLE
        importBtn.text = AccountSessionLanguage.text3(
            "导入 Cookie", "Import cookies", "Impor cookie",
        )
        importBtn.visibility = if (tab == Tab.COOKIES) View.VISIBLE else View.GONE
        ipBtn.text = if (ipChecking) {
            AccountSessionLanguage.text3("检查中…", "Checking…", "Memeriksa…")
        } else {
            AccountSessionLanguage.text3("出口 IP", "Exit IP", "IP keluar")
        }
        clearBtn.text = AccountSessionLanguage.text3(
            "清除本站数据", "Clear site data", "Bersihkan data situs",
        )
        if (ipResultText == null) {
            ipView.visibility = View.GONE
        } else {
            ipView.visibility = View.VISIBLE
            ipView.text = ipResultText
        }

        listContainer.removeAllViews()
        when (tab) {
            Tab.COOKIES -> {
                val items = filtered(cookies)
                if (items.isEmpty()) {
                    listContainer.addView(emptyText(
                        AccountSessionLanguage.text3(
                            "此页面没有 Cookie", "No cookies for this page", "Tidak ada cookie untuk halaman ini",
                        ),
                    ))
                }
                for (item in items) {
                    listContainer.addView(itemRow(
                        item,
                        badge = null,
                        metaLine = cookieExpiryLine(item.name),
                        onDelete = { confirmDeleteCookie(item.name) },
                    ))
                }
            }
            Tab.INDEXEDDB -> {
                if (!indexedDbLoaded) {
                    listContainer.addView(emptyText(
                        AccountSessionLanguage.text3("读取中…", "Loading…", "Memuat…"),
                    ))
                    return
                }
                val items = filtered(indexedDb)
                if (items.isEmpty()) {
                    listContainer.addView(emptyText(
                        if (indexedDbError != null) {
                            AccountSessionLanguage.text3(
                                "此页面无法读取 IndexedDB",
                                "IndexedDB is not readable on this page",
                                "IndexedDB tidak bisa dibaca di halaman ini",
                            )
                        } else {
                            AccountSessionLanguage.text3(
                                "IndexedDB 为空", "IndexedDB is empty", "IndexedDB kosong",
                            )
                        },
                    ))
                }
                var lastSource = ""
                for (item in items) {
                    if (item.source != lastSource) {
                        lastSource = item.source
                        listContainer.addView(sectionTitle(item.source))
                    }
                    listContainer.addView(itemRow(
                        item,
                        badge = if (DevToolsParse.isTokenLikeKey(item.name)) "Token" else null,
                    ))
                }
            }
            Tab.STORAGE -> {
                if (!storageLoaded) {
                    listContainer.addView(emptyText(
                        AccountSessionLanguage.text3("读取中…", "Loading…", "Memuat…"),
                    ))
                    return
                }
                if (storageError != null && localStorage.isEmpty() && sessionStorage.isEmpty()) {
                    listContainer.addView(emptyText(
                        AccountSessionLanguage.text3(
                            "此页面无法读取 Storage（可能无存储权限）",
                            "Storage is not readable on this page",
                            "Storage tidak bisa dibaca di halaman ini",
                        ),
                    ))
                }
                val local = filtered(localStorage)
                val session = filtered(sessionStorage)
                if (local.isNotEmpty()) {
                    listContainer.addView(sectionTitle("localStorage (${local.size})"))
                    for (item in local) {
                        listContainer.addView(itemRow(
                            item,
                            badge = if (DevToolsParse.isTokenLikeKey(item.name)) "Token" else null,
                        ))
                    }
                }
                if (session.isNotEmpty()) {
                    listContainer.addView(sectionTitle("sessionStorage (${session.size})"))
                    for (item in session) {
                        listContainer.addView(itemRow(
                            item,
                            badge = if (DevToolsParse.isTokenLikeKey(item.name)) "Token" else null,
                        ))
                    }
                }
                if (local.isEmpty() && session.isEmpty() && storageError == null) {
                    listContainer.addView(emptyText(
                        AccountSessionLanguage.text3(
                            "Storage 为空", "Storage is empty", "Storage kosong",
                        ),
                    ))
                }
            }
            Tab.TOKEN -> renderTokens()
        }
    }

    private fun renderTokens() {
        if (!storageLoaded || !indexedDbLoaded) {
            listContainer.addView(emptyText(
                AccountSessionLanguage.text3("读取中…", "Loading…", "Memuat…"),
            ))
            return
        }
        val all = cookies + localStorage + sessionStorage + indexedDb
        val jwts = DevToolsParse.findJwts(all)
        val q = searchInput.text?.toString()?.trim()?.lowercase().orEmpty()
        val shown = if (q.isEmpty()) jwts else jwts.filter { it.source.lowercase().contains(q) }
        if (shown.isEmpty()) {
            listContainer.addView(emptyText(
                AccountSessionLanguage.text3(
                    "未发现 JWT", "No JWT found", "Tidak ada JWT ditemukan",
                ),
            ))
        }
        for (jwt in shown) listContainer.addView(jwtCard(jwt))

        val tokenLike = filtered(localStorage + sessionStorage + indexedDb)
            .filter { DevToolsParse.isTokenLikeKey(it.name) }
        if (tokenLike.isNotEmpty()) {
            listContainer.addView(sectionTitle(
                AccountSessionLanguage.text3(
                    "疑似 Token 的 Storage 项", "Token-like storage items", "Item storage mirip Token",
                ),
            ))
            for (item in tokenLike) {
                listContainer.addView(itemRow(item, badge = item.source))
            }
        }
    }

    private fun itemRow(
        item: DevToolsParse.NameValue,
        badge: String?,
        metaLine: String? = null,
        onDelete: (() -> Unit)? = null,
    ): View {
        val key = "${item.source}:${item.name}"
        val isRevealed = revealed.contains(key)
        val card = cardLayout()

        val nameRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val nameView = TextView(activity).apply {
            text = item.name
            setTextColor(theme.text)
            textSize = 13.5f
            setTypeface(Typeface.MONOSPACE, Typeface.BOLD)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        nameRow.addView(nameView)
        if (badge != null) {
            nameRow.addView(TextView(activity).apply {
                text = badge
                setTextColor(theme.accentDeep)
                textSize = 10.5f
                setTypeface(typeface, Typeface.BOLD)
                background = theme.shape(activity, theme.accentSoft)
                setPadding(dp(8), dp(3), dp(8), dp(3))
            })
        }
        card.addView(nameRow)

        val valueView = TextView(activity).apply {
            text = if (isRevealed) item.value else DevToolsParse.mask(item.value)
            setTextColor(theme.sub)
            textSize = 12.5f
            typeface = Typeface.MONOSPACE
            setTextIsSelectable(isRevealed)
            setPadding(0, dp(4), 0, dp(4))
        }
        card.addView(valueView)
        if (metaLine != null) {
            card.addView(TextView(activity).apply {
                text = metaLine
                setTextColor(theme.muted)
                textSize = 11.5f
                setPadding(0, 0, 0, dp(4))
            })
        }

        val btnRow = LinearLayout(activity).apply { orientation = LinearLayout.HORIZONTAL }
        btnRow.addView(smallButton(
            if (isRevealed) {
                AccountSessionLanguage.text3("隐藏", "Hide", "Sembunyikan")
            } else {
                AccountSessionLanguage.text3("显示", "Reveal", "Tampilkan")
            },
        ) {
            if (isRevealed) revealed.remove(key) else revealed.add(key)
            render()
        })
        btnRow.addView(smallButton(
            AccountSessionLanguage.text3("复制值", "Copy value", "Salin nilai"),
        ) { copyToClipboard(item.name, item.value) })
        if (onDelete != null) {
            btnRow.addView(smallButton(
                AccountSessionLanguage.text3("删除", "Delete", "Hapus"),
                danger = true,
            ) { onDelete() })
        }
        card.addView(btnRow)
        return card
    }

    private fun jwtCard(jwt: DevToolsParse.JwtInfo): View {
        val card = cardLayout()
        val nowSec = System.currentTimeMillis() / 1000
        val expText = jwt.expSeconds?.let { exp ->
            val date = SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.getDefault())
                .format(Date(exp * 1000))
            val status = if (exp <= nowSec) {
                AccountSessionLanguage.text3("已过期", "expired", "kedaluwarsa")
            } else {
                AccountSessionLanguage.text3("有效", "valid", "berlaku")
            }
            "exp: $date ($status)"
        } ?: "exp: -"
        val iatText = jwt.iatSeconds?.let { iat ->
            "iat: " + SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.getDefault())
                .format(Date(iat * 1000))
        } ?: "iat: -"

        card.addView(TextView(activity).apply {
            text = "JWT · ${jwt.alg} · ${jwt.source}"
            setTextColor(theme.text)
            textSize = 13.5f
            setTypeface(Typeface.MONOSPACE, Typeface.BOLD)
        })
        card.addView(TextView(activity).apply {
            text = "$iatText\n$expText"
            setTextColor(theme.sub)
            textSize = 12.5f
            setPadding(0, dp(4), 0, dp(4))
        })
        val key = "jwt:${jwt.source}:${jwt.token.hashCode()}"
        val isRevealed = revealed.contains(key)
        card.addView(TextView(activity).apply {
            text = if (isRevealed) {
                "Header:\n${jwt.headerPretty}\nPayload:\n${jwt.payloadPretty}"
            } else {
                DevToolsParse.mask(jwt.token)
            }
            setTextColor(theme.sub)
            textSize = 12f
            typeface = Typeface.MONOSPACE
            setTextIsSelectable(isRevealed)
            setPadding(0, dp(2), 0, dp(4))
        })
        val btnRow = LinearLayout(activity).apply { orientation = LinearLayout.HORIZONTAL }
        btnRow.addView(smallButton(
            if (isRevealed) {
                AccountSessionLanguage.text3("隐藏", "Hide", "Sembunyikan")
            } else {
                AccountSessionLanguage.text3("解码", "Decode", "Decode")
            },
        ) {
            if (isRevealed) revealed.remove(key) else revealed.add(key)
            render()
        })
        btnRow.addView(smallButton(
            AccountSessionLanguage.text3("复制 Token", "Copy token", "Salin Token"),
        ) { copyToClipboard("token", jwt.token) })
        card.addView(btnRow)
        return card
    }

    // ---------- cookie expiry (read-only profile store + monitoring) ----------

    private fun formatDateTime(millis: Long): String =
        SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.getDefault()).format(Date(millis))

    private fun remainingText(expiryMillis: Long): String {
        val delta = expiryMillis - System.currentTimeMillis()
        val absDays = kotlin.math.abs(delta) / 86400000L
        val absHours = kotlin.math.abs(delta) / 3600000L
        val amount = when {
            absDays >= 1 -> AccountSessionLanguage.text3(
                "$absDays 天", "$absDays d", "$absDays hari",
            )
            absHours >= 1 -> AccountSessionLanguage.text3(
                "$absHours 小时", "$absHours h", "$absHours jam",
            )
            else -> AccountSessionLanguage.text3("不到 1 小时", "under 1 h", "kurang dari 1 jam")
        }
        return if (delta >= 0) {
            AccountSessionLanguage.text3("还剩 $amount", "$amount left", "sisa $amount")
        } else {
            AccountSessionLanguage.text3("$amount 前已过期", "expired $amount ago", "kedaluwarsa $amount lalu")
        }
    }

    private fun cookieExpiryLine(cookieName: String): String {
        val uri = try {
            Uri.parse(pageUrl)
        } catch (_: Exception) {
            null
        }
        val pageHost = uri?.host.orEmpty()
        val pagePath = uri?.path?.takeIf { it.isNotBlank() } ?: "/"
        val meta = DevToolsExpiry.matchCookieMeta(cookieName, pageHost, pagePath, cookieMetas)
        if (meta != null) {
            val flags = buildList {
                if (meta.isSecure) add("Secure")
                if (meta.isHttpOnly) add("HttpOnly")
                add("${meta.hostKey}${meta.path}")
            }.joinToString(" · ")
            val expiry = meta.expiryMillis()
            return if (meta.isSession || expiry == null) {
                AccountSessionLanguage.text3(
                    "会话 Cookie（无过期日期）· $flags",
                    "Session cookie (no expiry date) · $flags",
                    "Cookie sesi (tanpa tanggal kedaluwarsa) · $flags",
                )
            } else {
                val status = if (expiry <= System.currentTimeMillis()) {
                    AccountSessionLanguage.text3("已过期", "expired", "kedaluwarsa")
                } else {
                    AccountSessionLanguage.text3("有效", "valid", "berlaku")
                }
                AccountSessionLanguage.text3(
                    "过期：${formatDateTime(expiry)}（$status，${remainingText(expiry)}）· $flags",
                    "Expires: ${formatDateTime(expiry)} ($status, ${remainingText(expiry)}) · $flags",
                    "Kedaluwarsa: ${formatDateTime(expiry)} ($status, ${remainingText(expiry)}) · $flags",
                )
            }
        }
        val seen = seenByName[cookieName]
        val seenText = if (seen == null) {
            ""
        } else {
            AccountSessionLanguage.text3(
                " · 首次监测 ${formatDateTime(seen.firstSeenMillis)}，最近可见 ${formatDateTime(seen.lastSeenMillis)}（监测记录，不是过期日期）",
                " · first seen ${formatDateTime(seen.firstSeenMillis)}, last seen ${formatDateTime(seen.lastSeenMillis)} (monitoring, not an expiry date)",
                " · pertama terpantau ${formatDateTime(seen.firstSeenMillis)}, terakhir terlihat ${formatDateTime(seen.lastSeenMillis)} (pantauan, bukan tanggal kedaluwarsa)",
            )
        }
        return AccountSessionLanguage.text3(
            "过期时间未知（Android 未提供）$seenText",
            "Expiry unknown (not exposed by Android)$seenText",
            "Masa berlaku tidak diketahui dari Android$seenText",
        )
    }

    private fun loadCookieMetasAsync() {
        val names = cookies.map { it.name }.toSet()
        if (names.isEmpty()) return
        Thread {
            val metas = readCookieMetas(names)
            activity.runOnUiThread {
                if (!isOpen) return@runOnUiThread
                cookieMetas = metas
                render()
            }
        }.start()
    }

    /**
     * Best-effort, read-only read of expiry metadata from this account
     * profile's Chromium cookie store. Only metadata columns are
     * selected (never value/encrypted_value), the database is opened
     * OPEN_READONLY and never written, and every failure falls back to
     * "expiry unknown". Profile directory names are "Profile N", mapped
     * from the profile name in the Chromium Local State file.
     */
    private fun readCookieMetas(names: Set<String>): List<DevToolsExpiry.CookieMeta> {
        return try {
            val profileName = host.profileName()?.takeIf { it.isNotBlank() } ?: return emptyList()
            val webViewDir = File(activity.applicationInfo.dataDir, "app_webview")
            val localState = File(webViewDir, "Local State")
            if (!localState.isFile || localState.length() > 2_000_000L) return emptyList()
            val relPath = DevToolsExpiry.profilePathFromLocalState(
                localState.readText(), profileName,
            ) ?: return emptyList()
            val dbFile = listOf(
                File(webViewDir, "$relPath/Cookies"),
                File(webViewDir, "$relPath/Network/Cookies"),
            ).firstOrNull { it.isFile } ?: return emptyList()

            val db = SQLiteDatabase.openDatabase(
                dbFile.path, null, SQLiteDatabase.OPEN_READONLY,
            )
            try {
                val columns = HashSet<String>()
                db.rawQuery("PRAGMA table_info(cookies)", null).use { cursor ->
                    val nameIdx = cursor.getColumnIndex("name")
                    while (cursor.moveToNext()) {
                        if (nameIdx >= 0) cursor.getString(nameIdx)?.let { columns.add(it) }
                    }
                }
                val hostCol = when {
                    "host_key" in columns -> "host_key"
                    "domain" in columns -> "domain"
                    else -> return emptyList()
                }
                val expiryCol = when {
                    "expires_utc" in columns -> "expires_utc"
                    "expires" in columns -> "expires"
                    else -> return emptyList()
                }
                if ("name" !in columns) return emptyList()
                val pathCol = if ("path" in columns) "path" else "''"
                val secureCol = when {
                    "is_secure" in columns -> "is_secure"
                    "secure" in columns -> "secure"
                    else -> "0"
                }
                val httpOnlyCol = when {
                    "is_httponly" in columns -> "is_httponly"
                    "httponly" in columns -> "httponly"
                    else -> "0"
                }
                val placeholders = names.joinToString(",") { "?" }
                val out = ArrayList<DevToolsExpiry.CookieMeta>()
                db.rawQuery(
                    "SELECT $hostCol, name, $pathCol, $expiryCol, $secureCol, $httpOnlyCol " +
                        "FROM cookies WHERE name IN ($placeholders) LIMIT 1000",
                    names.toTypedArray(),
                ).use { cursor ->
                    while (cursor.moveToNext()) {
                        val rawExpiry = cursor.getLong(3)
                        // Legacy schema stored unix seconds; Chromium
                        // schema stores microseconds since 1601.
                        val chromiumUtc = when {
                            rawExpiry <= 0L -> 0L
                            expiryCol == "expires" ->
                                (rawExpiry * 1000L + 11644473600000L) * 1000L
                            else -> rawExpiry
                        }
                        out.add(
                            DevToolsExpiry.CookieMeta(
                                hostKey = cursor.getString(0).orEmpty(),
                                name = cursor.getString(1).orEmpty(),
                                path = cursor.getString(2)?.takeIf { it.isNotBlank() } ?: "/",
                                expiresChromiumUtc = chromiumUtc,
                                isSecure = cursor.getInt(4) != 0,
                                isHttpOnly = cursor.getInt(5) != 0,
                            ),
                        )
                    }
                }
                out
            } finally {
                db.close()
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    /**
     * First/last-seen monitoring fallback: stores only a hash of
     * profile|host|cookie-name plus timestamps in local preferences.
     * No cookie values, never synced.
     */
    private fun updateSeenMonitoring(): Map<String, DevToolsExpiry.SeenRecord> {
        return try {
            val profileName = host.profileName().orEmpty()
            val pageHost = try {
                Uri.parse(pageUrl).host.orEmpty()
            } catch (_: Exception) {
                ""
            }
            if (profileName.isBlank() || pageHost.isBlank() || cookies.isEmpty()) {
                return emptyMap()
            }
            val prefs = activity.getSharedPreferences(SEEN_PREFS, Context.MODE_PRIVATE)
            val now = System.currentTimeMillis()
            val all = HashMap<String, DevToolsExpiry.SeenRecord>()
            for ((key, value) in prefs.all) {
                DevToolsExpiry.decodeSeen(value as? String)?.let { all[key] = it }
            }
            val result = HashMap<String, DevToolsExpiry.SeenRecord>()
            val editor = prefs.edit()
            for (cookie in cookies) {
                val key = sha256Hex("$profileName|$pageHost|${cookie.name}")
                val merged = DevToolsExpiry.mergeSeen(all[key], now)
                all[key] = merged
                result[cookie.name] = merged
                editor.putString(key, DevToolsExpiry.encodeSeen(merged))
            }
            val pruned = DevToolsExpiry.pruneSeen(all, 2000)
            for (key in all.keys) {
                if (key !in pruned) editor.remove(key)
            }
            editor.apply()
            result
        } catch (_: Exception) {
            emptyMap()
        }
    }

    private fun sha256Hex(text: String): String =
        MessageDigest.getInstance("SHA-256")
            .digest(text.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }

    // ---------- IndexedDB ----------

    private fun loadIndexedDb() {
        host.evaluateJs(INDEXEDDB_SCRIPT) {
            pollIndexedDb(attempt = 0)
        }
    }

    private fun pollIndexedDb(attempt: Int) {
        if (!isOpen) return
        host.evaluateJs("window.__stackDevToolsIdb || ''") { result ->
            if (!isOpen) return@evaluateJs
            val dump = DevToolsExpiry.parseIndexedDbPayload(result)
            if (dump.error == "pending" || dump.error == "empty") {
                if (attempt < 20) {
                    root.postDelayed({ pollIndexedDb(attempt + 1) }, 400)
                } else {
                    indexedDbError = "timeout"
                    indexedDbLoaded = true
                    render()
                }
                return@evaluateJs
            }
            indexedDb = dump.local
            indexedDbError = dump.error
            indexedDbLoaded = true
            render()
        }
    }

    // ---------- import / delete / clear ----------

    private fun showImportDialog() {
        val pageHost = try {
            Uri.parse(pageUrl).host.orEmpty()
        } catch (_: Exception) {
            ""
        }
        if (pageHost.isBlank()) return
        val input = EditText(activity).apply {
            hint = AccountSessionLanguage.text3(
                "粘贴 Cookie 头 / JSON / Netscape",
                "Paste Cookie header / JSON / Netscape",
                "Tempel header Cookie / JSON / Netscape",
            )
            minLines = 4
            maxLines = 10
            textSize = 13f
            setTextColor(theme.text)
            setHintTextColor(theme.muted)
            background = theme.shape(activity, theme.surface, radiusDp = 14)
            setPadding(dp(14), dp(12), dp(14), dp(12))
        }
        AlertDialog.Builder(activity)
            .setTitle(AccountSessionLanguage.text3(
                "导入 Cookie 到 $pageHost",
                "Import cookies for $pageHost",
                "Impor cookie untuk $pageHost",
            ))
            .setMessage(AccountSessionLanguage.text3(
                "仅导入属于当前域名的 Cookie，其他域名会被跳过。",
                "Only cookies belonging to the current domain are imported; others are skipped.",
                "Hanya cookie milik domain saat ini yang diimpor; domain lain dilewati.",
            ))
            .setView(input)
            .setNegativeButton(AccountSessionLanguage.text3("取消", "Cancel", "Batal"), null)
            .setPositiveButton(AccountSessionLanguage.text3("导入", "Import", "Impor")) { _, _ ->
                importCookies(input.text?.toString().orEmpty(), pageHost)
            }
            .create().themed()
    }

    private fun importCookies(text: String, pageHost: String) {
        val parsed = DevToolsExpiry.parseCookieImport(text)
        val pageIsHttps = pageUrl.startsWith("https://", ignoreCase = true)
        val headers = parsed.items.mapNotNull {
            DevToolsExpiry.buildSetCookieHeader(it, pageHost, pageIsHttps)
        }
        val skipped = parsed.skipped + (parsed.items.size - headers.size)
        if (headers.isEmpty()) {
            Toast.makeText(
                activity,
                AccountSessionLanguage.text3(
                    "没有可导入的 Cookie（跳过 $skipped）",
                    "No cookies to import ($skipped skipped)",
                    "Tidak ada cookie yang bisa diimpor ($skipped dilewati)",
                ),
                Toast.LENGTH_LONG,
            ).show()
            return
        }
        var remaining = headers.size
        var succeeded = 0
        for (header in headers) {
            host.setCookie(pageUrl, header) { ok ->
                if (ok) succeeded++
                remaining--
                if (remaining == 0) {
                    host.flushCookies()
                    Toast.makeText(
                        activity,
                        AccountSessionLanguage.text3(
                            "已导入 $succeeded 个 Cookie（跳过 $skipped）",
                            "Imported $succeeded cookies ($skipped skipped)",
                            "Berhasil impor $succeeded cookie ($skipped dilewati)",
                        ),
                        Toast.LENGTH_LONG,
                    ).show()
                    if (isOpen) refresh()
                }
            }
        }
    }

    private fun confirmDeleteCookie(cookieName: String) {
        AlertDialog.Builder(activity)
            .setTitle(AccountSessionLanguage.text3(
                "删除 Cookie？", "Delete cookie?", "Hapus cookie?",
            ))
            .setMessage(AccountSessionLanguage.text3(
                "删除 $cookieName 后可能需要重新登录。",
                "Deleting $cookieName may require signing in again.",
                "Menghapus $cookieName bisa membuatmu harus login lagi.",
            ))
            .setNegativeButton(AccountSessionLanguage.text3("取消", "Cancel", "Batal"), null)
            .setPositiveButton(AccountSessionLanguage.text3("删除", "Delete", "Hapus")) { _, _ ->
                val pagePath = try {
                    Uri.parse(pageUrl).path?.takeIf { it.isNotBlank() } ?: "/"
                } catch (_: Exception) {
                    "/"
                }
                val paths = listOf("/", pagePath).distinct()
                var remaining = paths.size
                for (path in paths) {
                    host.setCookie(pageUrl, DevToolsExpiry.expiredCookieHeader(cookieName, path)) {
                        remaining--
                        if (remaining == 0) {
                            host.flushCookies()
                            if (isOpen) refresh()
                        }
                    }
                }
            }
            .create().themed()
    }

    private fun confirmClearSiteData() {
        val pageHost = try {
            Uri.parse(pageUrl).host.orEmpty()
        } catch (_: Exception) {
            ""
        }
        if (pageHost.isBlank()) return
        AlertDialog.Builder(activity)
            .setTitle(AccountSessionLanguage.text3(
                "清除本站数据？", "Clear site data?", "Bersihkan data situs?",
            ))
            .setMessage(AccountSessionLanguage.text3(
                "将删除 $pageHost 的 Cookie、local/session Storage 和 IndexedDB，并重新加载页面。其他账号和域名不受影响。可能需要重新登录。",
                "Deletes cookies, local/session storage and IndexedDB for $pageHost, then reloads. Other accounts and domains are untouched. You may need to sign in again.",
                "Menghapus cookie, local/session storage, dan IndexedDB untuk $pageHost, lalu memuat ulang halaman. Akun dan domain lain tidak disentuh. Kamu mungkin harus login lagi.",
            ))
            .setNegativeButton(AccountSessionLanguage.text3("取消", "Cancel", "Batal"), null)
            .setPositiveButton(AccountSessionLanguage.text3("清除", "Clear", "Bersihkan")) { _, _ ->
                clearSiteData()
            }
            .create().themed()
    }

    private fun clearSiteData() {
        val names = cookies.map { it.name }.distinct()
        if (names.isEmpty()) {
            finishClearSiteData()
            return
        }
        var remaining = names.size
        for (name in names) {
            host.setCookie(pageUrl, DevToolsExpiry.expiredCookieHeader(name)) {
                remaining--
                if (remaining == 0) finishClearSiteData()
            }
        }
    }

    private fun finishClearSiteData() {
        host.flushCookies()
        host.evaluateJs(CLEAR_SITE_SCRIPT) {
            root.postDelayed({
                host.reloadPage()
                if (isOpen) refresh()
            }, 700)
        }
    }

    // ---------- exit IP ----------

    private fun checkIp() {
        if (ipChecking) return
        ipChecking = true
        ipResultText = AccountSessionLanguage.text3(
            "正在通过本账号的浏览器配置检查出口 IP…",
            "Checking exit IP through this account's browser profile…",
            "Memeriksa IP keluar lewat profil browser akun ini…",
        )
        render()
        host.checkExitIp { raw ->
            ipChecking = false
            val info = DevToolsExpiry.parseIpEcho(raw)
            val proxyLine = if (host.proxyActive()) {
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
            ipResultText = if (info == null) {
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
            if (isOpen) render()
        }
    }

    private fun copyAll() {
        when (tab) {
            Tab.COOKIES -> copyToClipboard("Cookie", DevToolsParse.cookieHeader(cookies))
            Tab.STORAGE -> copyToClipboard(
                "storage", DevToolsParse.storageJson(localStorage, sessionStorage),
            )
            Tab.INDEXEDDB -> copyToClipboard(
                "indexeddb", DevToolsParse.storageJson(indexedDb, emptyList()),
            )
            Tab.TOKEN -> {
                val jwts = DevToolsParse.findJwts(cookies + localStorage + sessionStorage + indexedDb)
                copyToClipboard("tokens", jwts.joinToString("\n") { it.token })
            }
        }
    }

    private fun exportJson() {
        when (tab) {
            Tab.COOKIES -> copyToClipboard(
                "cookies.json", DevToolsParse.cookiesJson(pageUrl, cookies),
            )
            Tab.STORAGE -> copyToClipboard(
                "storage.json", DevToolsParse.storageJson(localStorage, sessionStorage),
            )
            Tab.INDEXEDDB -> copyToClipboard(
                "indexeddb.json", DevToolsParse.storageJson(indexedDb, emptyList()),
            )
            Tab.TOKEN -> copyAll()
        }
    }

    private fun copyToClipboard(label: String, value: String) {
        if (value.isEmpty()) {
            Toast.makeText(
                activity,
                AccountSessionLanguage.text3("没有可复制的内容", "Nothing to copy", "Tidak ada yang disalin"),
                Toast.LENGTH_SHORT,
            ).show()
            return
        }
        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboard.setPrimaryClip(ClipData.newPlainText(label, value))
        Toast.makeText(
            activity,
            AccountSessionLanguage.text3("已复制", "Copied", "Disalin"),
            Toast.LENGTH_SHORT,
        ).show()
    }

    /** Sage dialog chrome: rounded surface + accent actions. */
    private fun AlertDialog.themed(): AlertDialog {
        show()
        window?.setBackgroundDrawable(theme.shape(activity, theme.surface, radiusDp = 24))
        getButton(AlertDialog.BUTTON_POSITIVE)?.setTextColor(theme.accentDeep)
        getButton(AlertDialog.BUTTON_NEGATIVE)?.setTextColor(theme.sub)
        return this
    }

    private fun cardLayout(): LinearLayout = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        background = theme.shape(activity, theme.surface, radiusDp = 16)
        elevation = dp(1).toFloat()
        setPadding(dp(14), dp(12), dp(14), dp(12))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply { setMargins(0, dp(4), 0, dp(4)) }
    }

    private fun sectionTitle(text: String): TextView = TextView(activity).apply {
        this.text = text
        setTextColor(theme.text)
        textSize = 14f
        setTypeface(typeface, Typeface.BOLD)
        setPadding(0, dp(10), 0, dp(2))
    }

    private fun emptyText(text: String): TextView = TextView(activity).apply {
        this.text = text
        setTextColor(theme.muted)
        textSize = 13f
        setPadding(0, dp(16), 0, dp(16))
        gravity = Gravity.CENTER
    }

    private fun smallButton(
        label: String,
        danger: Boolean = false,
        onClick: () -> Unit,
    ): Button =
        Button(activity).apply {
            text = label
            theme.stylePillButton(this, danger = danger)
            setPadding(dp(14), dp(7), dp(14), dp(7))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { setMargins(dp(2), 0, dp(2), 0) }
            setOnClickListener { onClick() }
        }

    private fun dp(value: Int): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP,
        value.toFloat(),
        activity.resources.displayMetrics,
    ).toInt()

    companion object {
        private const val SEEN_PREFS = "devtools_cookie_seen"

        private const val INDEXEDDB_SCRIPT = """
            (function() {
              window.__stackDevToolsIdb = '';
              (async function() {
                try {
                  var dbs = indexedDB.databases ? await indexedDB.databases() : [];
                  var items = [];
                  for (var d = 0; d < Math.min(dbs.length, 20); d++) {
                    var dbName = dbs[d] && dbs[d].name;
                    if (!dbName) continue;
                    await new Promise(function(resolve) {
                      var req;
                      try { req = indexedDB.open(dbName); } catch (e) { resolve(); return; }
                      req.onerror = function() { resolve(); };
                      req.onsuccess = function() {
                        var db = req.result;
                        var stores = Array.prototype.slice.call(db.objectStoreNames).slice(0, 20);
                        if (stores.length === 0) { db.close(); resolve(); return; }
                        var pending = stores.length;
                        function done() { if (--pending === 0) { db.close(); resolve(); } }
                        stores.forEach(function(storeName) {
                          try {
                            var tx = db.transaction(storeName, 'readonly');
                            var cursorReq = tx.objectStore(storeName).openCursor();
                            var count = 0;
                            cursorReq.onsuccess = function() {
                              var cursor = cursorReq.result;
                              if (cursor && count < 50 && items.length < 300) {
                                var v;
                                try {
                                  v = typeof cursor.value === 'string'
                                    ? cursor.value : JSON.stringify(cursor.value);
                                } catch (e) { v = String(cursor.value); }
                                if (v == null) v = String(cursor.value);
                                items.push([
                                  String(cursor.key),
                                  String(v).slice(0, 20000),
                                  'IndexedDB:' + dbName + '/' + storeName
                                ]);
                                count++;
                                cursor.continue();
                              } else { done(); }
                            };
                            cursorReq.onerror = done;
                          } catch (e) { done(); }
                        });
                      };
                    });
                    if (items.length >= 300) break;
                  }
                  window.__stackDevToolsIdb = JSON.stringify({ items: items });
                } catch (e) {
                  window.__stackDevToolsIdb = JSON.stringify({ error: String(e), items: [] });
                }
              })();
              return 'started';
            })()
        """

        private const val CLEAR_SITE_SCRIPT = """
            (function() {
              try { window.localStorage.clear(); } catch (e) {}
              try { window.sessionStorage.clear(); } catch (e) {}
              try {
                if (indexedDB.databases) {
                  indexedDB.databases().then(function(dbs) {
                    dbs.forEach(function(db) {
                      if (db && db.name) indexedDB.deleteDatabase(db.name);
                    });
                  }).catch(function() {});
                }
              } catch (e) {}
              return 'cleared';
            })()
        """

        private const val STORAGE_SCRIPT = """
            (function() {
              function dump(s) {
                var out = [];
                try {
                  for (var i = 0; i < s.length && out.length < 200; i++) {
                    var k = s.key(i);
                    if (k === null) continue;
                    var v = s.getItem(k) || '';
                    if (v.length > 20000) v = v.slice(0, 20000);
                    out.push([k, v]);
                  }
                } catch (e) {}
                return out;
              }
              try {
                return JSON.stringify({
                  local: dump(window.localStorage),
                  session: dump(window.sessionStorage)
                });
              } catch (e) {
                return JSON.stringify({ error: String(e), local: [], session: [] });
              }
            })()
        """
    }
}
