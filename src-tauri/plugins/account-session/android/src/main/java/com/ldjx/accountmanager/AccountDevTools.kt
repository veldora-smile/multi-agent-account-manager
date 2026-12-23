package com.ldjx.accountmanager

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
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
    }

    private enum class Tab { COOKIES, STORAGE, TOKEN }

    val root: LinearLayout

    private val titleView: TextView
    private val noteView: TextView
    private val searchInput: EditText
    private val listContainer: LinearLayout
    private val tabButtons = HashMap<Tab, Button>()
    private val copyAllBtn: Button
    private val exportBtn: Button

    private var tab = Tab.COOKIES
    private var pageUrl: String = ""
    private var cookies: List<DevToolsParse.NameValue> = emptyList()
    private var localStorage: List<DevToolsParse.NameValue> = emptyList()
    private var sessionStorage: List<DevToolsParse.NameValue> = emptyList()
    private var storageError: String? = null
    private var storageLoaded = false
    private val revealed = HashSet<String>()

    val isOpen: Boolean get() = root.visibility == View.VISIBLE

    init {
        root = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            setBackgroundColor(Color.parseColor("#F7F7F7"))
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
        }

        val header = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.parseColor("#EDEDED"))
            setPadding(dp(12), dp(6), dp(10), dp(6))
            minimumHeight = dp(52)
        }
        titleView = TextView(activity).apply {
            text = "DevTools"
            setTextColor(Color.parseColor("#191919"))
            textSize = 15f
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        val refreshBtn = smallButton("↻") { refresh() }
        val closeBtn = smallButton("✕") { close() }
        header.addView(titleView)
        header.addView(refreshBtn)
        header.addView(closeBtn)
        root.addView(header)

        noteView = TextView(activity).apply {
            setTextColor(Color.parseColor("#92400E"))
            textSize = 12f
            setPadding(dp(12), dp(8), dp(12), dp(4))
        }
        root.addView(noteView)

        val tabRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), dp(4), dp(12), dp(4))
        }
        for ((t, label) in listOf(
            Tab.COOKIES to "Cookies",
            Tab.STORAGE to "Storage",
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
        localStorage = emptyList()
        sessionStorage = emptyList()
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
            "这些值是登录钥匙，拿到的人可直接登录。默认隐藏，点按才显示/复制；关闭面板即清除，不写入日志或同步。Android 仅提供 Cookie 的名称=值，无过期/域名/路径/HttpOnly 属性。",
            "These values are login keys — anyone holding them can sign in. Masked by default, tap to reveal/copy; cleared when the panel closes, never logged or synced. Android only exposes cookie name=value, no expiry/domain/path/HttpOnly attributes.",
            "Nilai ini kunci login — yang memegangnya bisa langsung masuk. Tersamar secara default, ketuk untuk menampilkan/menyalin; dibersihkan saat panel ditutup, tidak masuk log atau sync. Android hanya memberi nama=nilai cookie, tanpa atribut expiry/domain/path/HttpOnly.",
        )
        searchInput.hint = AccountSessionLanguage.text3("搜索名称", "Search name", "Cari nama")
        cookies = if (pageUrl.isBlank()) {
            emptyList()
        } else {
            DevToolsParse.parseCookieHeader(host.cookieHeaderFor(pageUrl))
        }
        storageLoaded = false
        storageError = null
        localStorage = emptyList()
        sessionStorage = emptyList()
        render()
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
            btn.alpha = if (t == tab) 1f else 0.55f
        }
        copyAllBtn.text = when (tab) {
            Tab.COOKIES -> AccountSessionLanguage.text3(
                "复制全部 (Cookie 头)", "Copy all (Cookie header)", "Salin semua (header Cookie)",
            )
            Tab.STORAGE -> AccountSessionLanguage.text3(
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
                for (item in items) listContainer.addView(itemRow(item, badge = null))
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
        if (!storageLoaded) {
            listContainer.addView(emptyText(
                AccountSessionLanguage.text3("读取中…", "Loading…", "Memuat…"),
            ))
            return
        }
        val all = cookies + localStorage + sessionStorage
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

        val tokenLike = filtered(localStorage + sessionStorage)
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

    private fun itemRow(item: DevToolsParse.NameValue, badge: String?): View {
        val key = "${item.source}:${item.name}"
        val isRevealed = revealed.contains(key)
        val card = cardLayout()

        val nameRow = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val nameView = TextView(activity).apply {
            text = if (badge == null) item.name else "${item.name}  [$badge]"
            setTextColor(Color.parseColor("#191919"))
            textSize = 13.5f
            setTypeface(Typeface.MONOSPACE, Typeface.BOLD)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        nameRow.addView(nameView)
        card.addView(nameRow)

        val valueView = TextView(activity).apply {
            text = if (isRevealed) item.value else DevToolsParse.mask(item.value)
            setTextColor(Color.parseColor("#374151"))
            textSize = 12.5f
            typeface = Typeface.MONOSPACE
            setTextIsSelectable(isRevealed)
            setPadding(0, dp(4), 0, dp(4))
        }
        card.addView(valueView)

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
            setTextColor(Color.parseColor("#191919"))
            textSize = 13.5f
            setTypeface(Typeface.MONOSPACE, Typeface.BOLD)
        })
        card.addView(TextView(activity).apply {
            text = "$iatText\n$expText"
            setTextColor(Color.parseColor("#374151"))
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
            setTextColor(Color.parseColor("#374151"))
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

    private fun copyAll() {
        when (tab) {
            Tab.COOKIES -> copyToClipboard("Cookie", DevToolsParse.cookieHeader(cookies))
            Tab.STORAGE -> copyToClipboard(
                "storage", DevToolsParse.storageJson(localStorage, sessionStorage),
            )
            Tab.TOKEN -> {
                val jwts = DevToolsParse.findJwts(cookies + localStorage + sessionStorage)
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

    private fun cardLayout(): LinearLayout = LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        background = GradientDrawable().apply {
            setColor(Color.WHITE)
            cornerRadius = dp(10).toFloat()
            setStroke(dp(1), Color.parseColor("#E5E7EB"))
        }
        setPadding(dp(10), dp(8), dp(10), dp(8))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply { setMargins(0, dp(4), 0, dp(4)) }
    }

    private fun sectionTitle(text: String): TextView = TextView(activity).apply {
        this.text = text
        setTextColor(Color.parseColor("#191919"))
        textSize = 14f
        setTypeface(typeface, Typeface.BOLD)
        setPadding(0, dp(10), 0, dp(2))
    }

    private fun emptyText(text: String): TextView = TextView(activity).apply {
        this.text = text
        setTextColor(Color.parseColor("#6B7280"))
        textSize = 13f
        setPadding(0, dp(16), 0, dp(16))
        gravity = Gravity.CENTER
    }

    private fun smallButton(label: String, onClick: () -> Unit): Button =
        Button(activity).apply {
            text = label
            textSize = 12.5f
            isAllCaps = false
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(10), dp(4), dp(10), dp(4))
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
