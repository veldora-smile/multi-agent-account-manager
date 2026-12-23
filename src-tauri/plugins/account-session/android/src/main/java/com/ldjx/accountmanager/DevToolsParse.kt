package com.ldjx.accountmanager

/**
 * Pure parsers for the account-browser DevTools panel (Stack v0.5.81).
 * No Android imports on purpose: this file is compiled and unit-tested on
 * the JVM as-is. Values handled here are login secrets of the user's own
 * account — callers must never log them, persist them, or sync them.
 */
internal object DevToolsParse {

    data class NameValue(val name: String, val value: String, val source: String = "")

    data class JwtInfo(
        val token: String,
        val source: String,
        val alg: String,
        val headerPretty: String,
        val payloadPretty: String,
        val expSeconds: Long?,
        val iatSeconds: Long?,
    )

    data class StorageDump(
        val local: List<NameValue>,
        val session: List<NameValue>,
        val error: String?,
    )

    const val MAX_ITEMS = 300
    const val MAX_VALUE_CHARS = 20000

    // ---------- cookies ----------

    /**
     * Parse a Cookie header value as returned by Android
     * CookieManager.getCookie(url): "a=1; b=two=2; c=\"x;y\"".
     * Android only exposes name=value pairs — no expiry/domain/path/
     * HttpOnly attributes exist in the public API.
     * A ';' inside a quoted value stays in the value; an unquoted ';'
     * always separates pairs (that is the header grammar, a raw ';'
     * can never be part of an unquoted cookie value).
     */
    fun parseCookieHeader(header: String?): List<NameValue> {
        if (header.isNullOrBlank()) return emptyList()
        val out = ArrayList<NameValue>()
        for (part in splitRespectingQuotes(header)) {
            val trimmed = part.trim()
            if (trimmed.isEmpty()) continue
            val eq = trimmed.indexOf('=')
            if (eq <= 0) continue
            val name = trimmed.substring(0, eq).trim()
            if (name.isEmpty()) continue
            var value = trimmed.substring(eq + 1).trim()
            if (value.length >= 2 && value.first() == '"' && value.last() == '"') {
                value = value.substring(1, value.length - 1)
            }
            out.add(NameValue(name, value, "cookie"))
            if (out.size >= MAX_ITEMS) break
        }
        return out
    }

    private fun splitRespectingQuotes(s: String): List<String> {
        val parts = ArrayList<String>()
        val cur = StringBuilder()
        var inQuotes = false
        for (ch in s) {
            when {
                ch == '"' -> {
                    inQuotes = !inQuotes
                    cur.append(ch)
                }
                ch == ';' && !inQuotes -> {
                    parts.add(cur.toString())
                    cur.setLength(0)
                }
                else -> cur.append(ch)
            }
        }
        parts.add(cur.toString())
        return parts
    }

    fun cookieHeader(pairs: List<NameValue>): String =
        pairs.joinToString("; ") { "${it.name}=${it.value}" }

    fun cookiesJson(url: String, pairs: List<NameValue>): String {
        val arr = pairs.map { linkedMapOf<String, Any?>("name" to it.name, "value" to it.value) }
        return JsonMini.stringify(
            linkedMapOf<String, Any?>("url" to url, "cookies" to arr),
            pretty = true,
        )
    }

    // ---------- masking / token-like keys ----------

    fun mask(value: String): String =
        if (value.isEmpty()) "(empty)" else "•••••••• (${value.length})"

    private val tokenKeyHints = listOf(
        "token", "auth", "session", "jwt", "bearer", "refresh", "access",
        "credential", "secret", "api_key", "apikey",
    )

    fun isTokenLikeKey(key: String): Boolean {
        val k = key.lowercase()
        return tokenKeyHints.any { k.contains(it) }
    }

    // ---------- storage payload ----------

    /**
     * evaluateJavascript returns a JSON-encoded string (or "null").
     * The page script returns JSON.stringify({local:[[k,v]..],
     * session:[[k,v]..], error?}), so unwrap twice. Broken payloads
     * yield an empty dump with an error note, never an exception.
     */
    fun parseStoragePayload(evaluateResult: String?): StorageDump {
        if (evaluateResult.isNullOrBlank() || evaluateResult == "null") {
            return StorageDump(emptyList(), emptyList(), "empty")
        }
        val outer = try {
            JsonMini.parse(evaluateResult)
        } catch (_: Exception) {
            null
        }
        val innerText = outer as? String
            ?: return StorageDump(emptyList(), emptyList(), "bad-payload")
        val root = try {
            JsonMini.parse(innerText)
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return StorageDump(emptyList(), emptyList(), "bad-json")
        fun pairs(key: String, source: String): List<NameValue> {
            val list = root[key] as? List<*> ?: return emptyList()
            val out = ArrayList<NameValue>()
            for (item in list) {
                val pair = item as? List<*> ?: continue
                if (pair.size < 2) continue
                val k = pair[0]?.toString() ?: continue
                var v = pair[1]?.toString() ?: ""
                if (v.length > MAX_VALUE_CHARS) v = v.substring(0, MAX_VALUE_CHARS)
                out.add(NameValue(k, v, source))
                if (out.size >= MAX_ITEMS) break
            }
            return out
        }
        return StorageDump(
            local = pairs("local", "localStorage"),
            session = pairs("session", "sessionStorage"),
            error = (root["error"] as? String)?.takeIf { it.isNotBlank() },
        )
    }

    fun storageJson(local: List<NameValue>, session: List<NameValue>): String {
        fun obj(pairs: List<NameValue>): Map<String, Any?> =
            pairs.associate { it.name to it.value }
        return JsonMini.stringify(
            linkedMapOf<String, Any?>(
                "localStorage" to obj(local),
                "sessionStorage" to obj(session),
            ),
            pretty = true,
        )
    }

    // ---------- JWT ----------

    private val jwtRegex = Regex("""[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*""")

    /** Find JWTs inside values (a value may be JSON wrapping the token). */
    fun findJwts(items: List<NameValue>): List<JwtInfo> {
        val seen = HashSet<String>()
        val out = ArrayList<JwtInfo>()
        for (item in items) {
            if (item.value.length < 24) continue
            for (match in jwtRegex.findAll(item.value)) {
                val token = match.value
                if (!seen.add(token)) continue
                val info = decodeJwt(token, "${item.source}:${item.name}") ?: continue
                out.add(info)
                if (out.size >= 50) return out
            }
        }
        return out
    }

    fun decodeJwt(token: String, source: String): JwtInfo? {
        val parts = token.split('.')
        if (parts.size != 3) return null
        val headerText = base64UrlDecodeToString(parts[0]) ?: return null
        val header = try {
            JsonMini.parse(headerText)
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return null
        val alg = header["alg"] as? String ?: return null
        val payloadText = base64UrlDecodeToString(parts[1]) ?: return null
        val payload = try {
            JsonMini.parse(payloadText)
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return null
        fun seconds(key: String): Long? = when (val v = payload[key]) {
            is Double -> v.toLong()
            is String -> v.toLongOrNull()
            else -> null
        }
        return JwtInfo(
            token = token,
            source = source,
            alg = alg,
            headerPretty = JsonMini.stringify(header, pretty = true),
            payloadPretty = JsonMini.stringify(payload, pretty = true),
            expSeconds = seconds("exp"),
            iatSeconds = seconds("iat"),
        )
    }

    fun base64UrlDecodeToString(segment: String): String? {
        val bytes = base64UrlDecode(segment) ?: return null
        return try {
            String(bytes, Charsets.UTF_8)
        } catch (_: Exception) {
            null
        }
    }

    fun base64UrlDecode(segment: String): ByteArray? {
        if (segment.isEmpty()) return ByteArray(0)
        val table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        val clean = segment.trimEnd('=')
        if (clean.length % 4 == 1) return null
        val out = ArrayList<Byte>(clean.length * 3 / 4 + 3)
        var buffer = 0
        var bits = 0
        for (ch in clean) {
            val v = table.indexOf(ch)
            if (v < 0) return null
            buffer = (buffer shl 6) or v
            bits += 6
            if (bits >= 8) {
                bits -= 8
                out.add(((buffer shr bits) and 0xFF).toByte())
            }
        }
        return ByteArray(out.size) { out[it] }
    }
}

/** Minimal JSON parser/printer: objects, arrays, strings, numbers, bool, null. */
internal object JsonMini {

    fun parse(text: String): Any? {
        val p = Parser(text)
        val value = p.value()
        p.ws()
        if (!p.atEnd()) throw IllegalArgumentException("trailing")
        return value
    }

    fun stringify(value: Any?, pretty: Boolean = false, indent: Int = 0): String {
        val sb = StringBuilder()
        write(sb, value, pretty, indent)
        return sb.toString()
    }

    private fun write(sb: StringBuilder, value: Any?, pretty: Boolean, indent: Int) {
        when (value) {
            null -> sb.append("null")
            is String -> writeString(sb, value)
            is Boolean -> sb.append(value.toString())
            is Double -> {
                if (value == value.toLong().toDouble() && value.isFinite()) {
                    sb.append(value.toLong().toString())
                } else {
                    sb.append(value.toString())
                }
            }
            is Number -> sb.append(value.toString())
            is Map<*, *> -> {
                if (value.isEmpty()) {
                    sb.append("{}")
                    return
                }
                sb.append('{')
                var first = true
                for ((k, v) in value) {
                    if (!first) sb.append(',')
                    first = false
                    if (pretty) {
                        sb.append('\n').append("  ".repeat(indent + 1))
                    }
                    writeString(sb, k.toString())
                    sb.append(if (pretty) ": " else ":")
                    write(sb, v, pretty, indent + 1)
                }
                if (pretty) sb.append('\n').append("  ".repeat(indent))
                sb.append('}')
            }
            is List<*> -> {
                if (value.isEmpty()) {
                    sb.append("[]")
                    return
                }
                sb.append('[')
                var first = true
                for (v in value) {
                    if (!first) sb.append(',')
                    first = false
                    if (pretty) sb.append('\n').append("  ".repeat(indent + 1))
                    write(sb, v, pretty, indent + 1)
                }
                if (pretty) sb.append('\n').append("  ".repeat(indent))
                sb.append(']')
            }
            else -> writeString(sb, value.toString())
        }
    }

    private fun writeString(sb: StringBuilder, s: String) {
        sb.append('"')
        for (ch in s) {
            when (ch) {
                '"' -> sb.append("\\\"")
                '\\' -> sb.append("\\\\")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                '\b' -> sb.append("\\b")
                '\u000C' -> sb.append("\\f")
                else -> {
                    if (ch.code < 0x20) {
                        sb.append("\\u").append(ch.code.toString(16).padStart(4, '0'))
                    } else {
                        sb.append(ch)
                    }
                }
            }
        }
        sb.append('"')
    }

    private class Parser(private val text: String) {
        private var pos = 0

        fun atEnd(): Boolean = pos >= text.length

        fun ws() {
            while (pos < text.length && text[pos] in " \t\r\n") pos++
        }

        fun value(): Any? {
            ws()
            if (atEnd()) throw IllegalArgumentException("eof")
            return when (text[pos]) {
                '{' -> obj()
                '[' -> arr()
                '"' -> string()
                't' -> literal("true", true)
                'f' -> literal("false", false)
                'n' -> literal("null", null)
                else -> number()
            }
        }

        private fun literal(word: String, value: Any?): Any? {
            if (!text.startsWith(word, pos)) throw IllegalArgumentException("literal")
            pos += word.length
            return value
        }

        private fun obj(): Map<String, Any?> {
            pos++ // {
            val map = LinkedHashMap<String, Any?>()
            ws()
            if (!atEnd() && text[pos] == '}') {
                pos++
                return map
            }
            while (true) {
                ws()
                val key = string()
                ws()
                if (atEnd() || text[pos] != ':') throw IllegalArgumentException("colon")
                pos++
                map[key] = value()
                ws()
                if (atEnd()) throw IllegalArgumentException("eof-obj")
                when (text[pos]) {
                    ',' -> pos++
                    '}' -> {
                        pos++
                        return map
                    }
                    else -> throw IllegalArgumentException("obj-sep")
                }
            }
        }

        private fun arr(): List<Any?> {
            pos++ // [
            val list = ArrayList<Any?>()
            ws()
            if (!atEnd() && text[pos] == ']') {
                pos++
                return list
            }
            while (true) {
                list.add(value())
                ws()
                if (atEnd()) throw IllegalArgumentException("eof-arr")
                when (text[pos]) {
                    ',' -> pos++
                    ']' -> {
                        pos++
                        return list
                    }
                    else -> throw IllegalArgumentException("arr-sep")
                }
            }
        }

        private fun string(): String {
            if (atEnd() || text[pos] != '"') throw IllegalArgumentException("quote")
            pos++
            val sb = StringBuilder()
            while (true) {
                if (atEnd()) throw IllegalArgumentException("eof-string")
                val ch = text[pos++]
                when (ch) {
                    '"' -> return sb.toString()
                    '\\' -> {
                        if (atEnd()) throw IllegalArgumentException("eof-escape")
                        when (val esc = text[pos++]) {
                            '"' -> sb.append('"')
                            '\\' -> sb.append('\\')
                            '/' -> sb.append('/')
                            'b' -> sb.append('\b')
                            'f' -> sb.append('\u000C')
                            'n' -> sb.append('\n')
                            'r' -> sb.append('\r')
                            't' -> sb.append('\t')
                            'u' -> {
                                if (pos + 4 > text.length) throw IllegalArgumentException("unicode")
                                val hex = text.substring(pos, pos + 4)
                                pos += 4
                                var code = hex.toIntOrNull(16)
                                    ?: throw IllegalArgumentException("unicode-hex")
                                // surrogate pair
                                if (code in 0xD800..0xDBFF &&
                                    pos + 6 <= text.length &&
                                    text[pos] == '\\' && text[pos + 1] == 'u'
                                ) {
                                    val low = text.substring(pos + 2, pos + 6).toIntOrNull(16)
                                    if (low != null && low in 0xDC00..0xDFFF) {
                                        pos += 6
                                        code = 0x10000 + ((code - 0xD800) shl 10) + (low - 0xDC00)
                                        sb.appendCodePoint(code)
                                        continue
                                    }
                                }
                                sb.append(code.toChar())
                            }
                            else -> throw IllegalArgumentException("escape-$esc")
                        }
                    }
                    else -> sb.append(ch)
                }
            }
        }

        private fun number(): Double {
            val start = pos
            while (!atEnd() && text[pos] in "-+0123456789.eE") pos++
            if (start == pos) throw IllegalArgumentException("number")
            return text.substring(start, pos).toDoubleOrNull()
                ?: throw IllegalArgumentException("number-parse")
        }
    }
}

/**
 * Pure logic for cookie expiry / import / IP echo / IndexedDB payloads
 * (Stack v0.5.82). No Android imports; JVM unit-tested as-is.
 *
 * Expiry audit summary (evidence in the v0.5.82 build report):
 * - Public Android CookieManager only exposes name=value.
 * - JS document.cookie never exposes attributes, HttpOnly invisible.
 * - shouldInterceptRequest sees requests, never response headers, so
 *   Set-Cookie cannot be captured without replacing the network stack.
 * - The Chromium cookie store inside this app's own WebView profile
 *   directory does carry expires_utc metadata. Reading it is
 *   best-effort and read-only; when it cannot be located or matched
 *   unambiguously the UI must say expiry is unknown and fall back to
 *   first/last-seen monitoring. Never invent a date.
 */
internal object DevToolsExpiry {

    data class CookieMeta(
        val hostKey: String,
        val name: String,
        val path: String,
        val expiresChromiumUtc: Long,
        val isSecure: Boolean,
        val isHttpOnly: Boolean,
    ) {
        /** Session cookies are stored with expires_utc = 0. */
        val isSession: Boolean get() = expiresChromiumUtc <= 0L

        /** Unix epoch millis, or null for session cookies. */
        fun expiryMillis(): Long? {
            if (isSession) return null
            // Chromium epoch: microseconds since 1601-01-01.
            val ms = expiresChromiumUtc / 1000L - 11644473600000L
            return if (ms > 0L) ms else null
        }
    }

    /**
     * Find the profile directory name for [profileName] inside the
     * Chromium "Local State" JSON: profile.list = [{name, path}, ...]
     * where path is like "Profile 3" (never the profile name itself).
     * Returns null on any shape mismatch or unsafe path.
     */
    fun profilePathFromLocalState(localStateJson: String?, profileName: String): String? {
        if (localStateJson.isNullOrBlank() || profileName.isBlank()) return null
        val root = try {
            JsonMini.parse(localStateJson)
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return null
        val profile = root["profile"] as? Map<*, *> ?: return null
        val list = profile["list"] as? List<*> ?: return null
        for (entry in list) {
            val dict = entry as? Map<*, *> ?: continue
            if (dict["name"]?.toString() != profileName) continue
            val path = dict["path"]?.toString()?.trim().orEmpty()
            if (path.isEmpty() || path == "." || path == "..") return null
            if (path.contains('/') || path.contains('\\')) return null
            return path
        }
        return null
    }

    fun hostMatches(hostKey: String, pageHost: String): Boolean {
        val key = hostKey.trim().lowercase().trimStart('.')
        val host = pageHost.trim().lowercase()
        if (key.isEmpty() || host.isEmpty()) return false
        return host == key || host.endsWith(".$key")
    }

    /**
     * Pick the metadata row for a cookie shown for [pageHost]/[pagePath].
     * Longest host key + longest matching path wins. If the best score
     * is tied between rows with different expiry, return null (unknown)
     * rather than guessing.
     */
    fun matchCookieMeta(
        cookieName: String,
        pageHost: String,
        pagePath: String,
        metas: List<CookieMeta>,
    ): CookieMeta? {
        val path = if (pagePath.isBlank()) "/" else pagePath
        var best: CookieMeta? = null
        var bestScore = -1
        var ambiguous = false
        for (meta in metas) {
            if (meta.name != cookieName) continue
            if (!hostMatches(meta.hostKey, pageHost)) continue
            val metaPath = if (meta.path.isBlank()) "/" else meta.path
            if (!path.startsWith(metaPath)) continue
            val score = meta.hostKey.trimStart('.').length * 1000 + metaPath.length
            when {
                score > bestScore -> {
                    best = meta
                    bestScore = score
                    ambiguous = false
                }
                score == bestScore && best != null &&
                    meta.expiresChromiumUtc != best.expiresChromiumUtc -> {
                    ambiguous = true
                }
            }
        }
        return if (ambiguous) null else best
    }

    // ---------- first/last seen monitoring (names + timestamps only) ----------

    data class SeenRecord(val firstSeenMillis: Long, val lastSeenMillis: Long)

    fun mergeSeen(existing: SeenRecord?, nowMillis: Long): SeenRecord =
        if (existing == null) {
            SeenRecord(nowMillis, nowMillis)
        } else {
            SeenRecord(minOf(existing.firstSeenMillis, nowMillis), maxOf(existing.lastSeenMillis, nowMillis))
        }

    fun encodeSeen(record: SeenRecord): String = "${record.firstSeenMillis},${record.lastSeenMillis}"

    fun decodeSeen(raw: String?): SeenRecord? {
        if (raw.isNullOrBlank()) return null
        val parts = raw.split(',')
        if (parts.size != 2) return null
        val first = parts[0].trim().toLongOrNull() ?: return null
        val last = parts[1].trim().toLongOrNull() ?: return null
        if (first <= 0L || last < first) return null
        return SeenRecord(first, last)
    }

    /** Keep at most [cap] entries, dropping the least recently seen. */
    fun pruneSeen(entries: Map<String, SeenRecord>, cap: Int): Map<String, SeenRecord> {
        if (entries.size <= cap) return entries
        return entries.entries
            .sortedByDescending { it.value.lastSeenMillis }
            .take(cap)
            .associate { it.key to it.value }
    }

    // ---------- cookie import ----------

    data class ImportCookie(
        val name: String,
        val value: String,
        val domain: String? = null,
        val path: String? = null,
        val expiresEpochSeconds: Long? = null,
        val secure: Boolean = false,
        val httpOnly: Boolean = false,
    )

    data class ImportResult(val items: List<ImportCookie>, val skipped: Int)

    private fun validCookieName(name: String): Boolean =
        name.isNotEmpty() && name.length <= 256 &&
            name.none { it.isWhitespace() || it == '=' || it == ';' || it == ',' || it.code < 0x20 }

    private fun validCookieValue(value: String): Boolean =
        value.length <= 8192 && value.none { it == ';' || it == '\n' || it == '\r' || it.code < 0x20 }

    /**
     * Parse pasted cookies in header ("a=1; b=2"), JSON (array of
     * {name,value,...}, {"cookies":[...]}, or a flat {name:value} map)
     * or Netscape cookies.txt form. Invalid entries are counted as
     * skipped, never thrown.
     */
    fun parseCookieImport(text: String?): ImportResult {
        if (text.isNullOrBlank()) return ImportResult(emptyList(), 0)
        val trimmed = text.trim()
        if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
            return parseCookieImportJson(trimmed)
        }
        val lines = trimmed.lines().map { it.trim() }.filter { it.isNotEmpty() }
        val netscapeLines = lines.filter { it.contains('\t') }
        if (netscapeLines.isNotEmpty() && netscapeLines.size >= lines.size / 2) {
            return parseCookieImportNetscape(lines)
        }
        val pairs = DevToolsParse.parseCookieHeader(trimmed.replace('\n', ';'))
        val items = ArrayList<ImportCookie>()
        var skipped = 0
        for (pair in pairs) {
            if (validCookieName(pair.name) && validCookieValue(pair.value)) {
                items.add(ImportCookie(pair.name, pair.value))
            } else {
                skipped++
            }
        }
        return ImportResult(items.take(DevToolsParse.MAX_ITEMS), skipped)
    }

    private fun parseCookieImportJson(text: String): ImportResult {
        val root = try {
            JsonMini.parse(text)
        } catch (_: Exception) {
            null
        } ?: return ImportResult(emptyList(), 1)
        val items = ArrayList<ImportCookie>()
        var skipped = 0
        fun addEntry(name: String?, value: String?, entry: Map<*, *>? = null) {
            if (name == null || value == null ||
                !validCookieName(name) || !validCookieValue(value)
            ) {
                skipped++
                return
            }
            val expires = when (val e = entry?.get("expirationDate") ?: entry?.get("expires")) {
                is Double -> e.toLong()
                is String -> e.toLongOrNull()
                else -> null
            }
            items.add(
                ImportCookie(
                    name = name,
                    value = value,
                    domain = (entry?.get("domain") as? String)?.takeIf { it.isNotBlank() },
                    path = (entry?.get("path") as? String)?.takeIf { it.isNotBlank() },
                    expiresEpochSeconds = expires?.takeIf { it > 0L },
                    secure = entry?.get("secure") == true,
                    httpOnly = entry?.get("httpOnly") == true || entry?.get("httponly") == true,
                ),
            )
        }
        when (root) {
            is List<*> -> for (entry in root) {
                val dict = entry as? Map<*, *>
                if (dict == null) {
                    skipped++
                } else {
                    addEntry(dict["name"]?.toString(), dict["value"]?.toString(), dict)
                }
            }
            is Map<*, *> -> {
                val cookies = root["cookies"] as? List<*>
                if (cookies != null) {
                    for (entry in cookies) {
                        val dict = entry as? Map<*, *>
                        if (dict == null) {
                            skipped++
                        } else {
                            addEntry(dict["name"]?.toString(), dict["value"]?.toString(), dict)
                        }
                    }
                } else {
                    for ((k, v) in root) {
                        if (k?.toString() == "url") continue
                        addEntry(k?.toString(), v?.toString())
                    }
                }
            }
            else -> skipped++
        }
        return ImportResult(items.take(DevToolsParse.MAX_ITEMS), skipped)
    }

    private fun parseCookieImportNetscape(lines: List<String>): ImportResult {
        val items = ArrayList<ImportCookie>()
        var skipped = 0
        for (line in lines) {
            if (line.startsWith("#") && !line.startsWith("#HttpOnly_")) continue
            val httpOnly = line.startsWith("#HttpOnly_")
            val body = if (httpOnly) line.removePrefix("#HttpOnly_") else line
            val fields = body.split('\t')
            if (fields.size < 7) {
                skipped++
                continue
            }
            val name = fields[5].trim()
            val value = fields[6].trim()
            if (!validCookieName(name) || !validCookieValue(value)) {
                skipped++
                continue
            }
            items.add(
                ImportCookie(
                    name = name,
                    value = value,
                    domain = fields[0].trim().takeIf { it.isNotEmpty() },
                    path = fields[2].trim().takeIf { it.isNotEmpty() },
                    expiresEpochSeconds = fields[4].trim().toLongOrNull()?.takeIf { it > 0L },
                    secure = fields[3].trim().equals("TRUE", ignoreCase = true),
                    httpOnly = httpOnly,
                ),
            )
        }
        return ImportResult(items.take(DevToolsParse.MAX_ITEMS), skipped)
    }

    /**
     * Build a Set-Cookie header for [item] on the current page, or null
     * when the cookie's domain does not belong to [pageHost] (import is
     * scoped to the domain currently open; other domains are skipped,
     * never planted).
     */
    fun buildSetCookieHeader(item: ImportCookie, pageHost: String, pageIsHttps: Boolean): String? {
        if (!validCookieName(item.name) || !validCookieValue(item.value)) return null
        val domain = item.domain?.trim()?.lowercase()
        if (!domain.isNullOrEmpty() && !hostMatches(domain, pageHost)) return null
        val sb = StringBuilder()
        sb.append(item.name).append('=').append(item.value)
        val path = item.path?.takeIf { it.startsWith("/") && it.none { c -> c == ';' || c.isWhitespace() } } ?: "/"
        sb.append("; Path=").append(path)
        if (!domain.isNullOrEmpty()) sb.append("; Domain=").append(domain)
        item.expiresEpochSeconds?.let { exp ->
            sb.append("; Expires=").append(rfc1123Utc(exp * 1000L))
        }
        if (item.secure && pageIsHttps) sb.append("; Secure")
        if (item.httpOnly) sb.append("; HttpOnly")
        return sb.toString()
    }

    fun expiredCookieHeader(name: String, path: String = "/"): String =
        "$name=; Path=$path; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=0"

    fun rfc1123Utc(epochMillis: Long): String {
        val fmt = java.text.SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss 'GMT'", java.util.Locale.US)
        fmt.timeZone = java.util.TimeZone.getTimeZone("GMT")
        return fmt.format(java.util.Date(epochMillis))
    }

    // ---------- IP echo ----------

    data class IpInfo(
        val ip: String,
        val country: String,
        val region: String,
        val city: String,
        val isp: String,
    )

    /** Parse ipwho.is or ipapi.co shaped JSON. Null when no IP present. */
    fun parseIpEcho(json: String?): IpInfo? {
        if (json.isNullOrBlank()) return null
        val root = try {
            JsonMini.parse(json.trim())
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return null
        if (root["success"] == false || root["error"] == true) return null
        val ip = (root["ip"] as? String)?.trim().orEmpty()
        if (ip.isEmpty() || ip.length > 64 || ip.any { it.isWhitespace() }) return null
        fun str(key: String): String = (root[key] as? String)?.trim().orEmpty()
        val connection = root["connection"] as? Map<*, *>
        val isp = str("org").ifEmpty { str("isp") }
            .ifEmpty { (connection?.get("isp") as? String)?.trim().orEmpty() }
            .ifEmpty { (connection?.get("org") as? String)?.trim().orEmpty() }
        return IpInfo(
            ip = ip,
            country = str("country").ifEmpty { str("country_name") },
            region = str("region"),
            city = str("city"),
            isp = isp,
        )
    }

    // ---------- IndexedDB payload ----------

    /**
     * The page script stores JSON.stringify({items:[[key,value,source]..],
     * error?}) in a window slot; evaluateJavascript returns it as a
     * JSON-encoded string, so unwrap twice like the storage payload.
     */
    fun parseIndexedDbPayload(evaluateResult: String?): DevToolsParse.StorageDump {
        if (evaluateResult.isNullOrBlank() || evaluateResult == "null") {
            return DevToolsParse.StorageDump(emptyList(), emptyList(), "empty")
        }
        val outer = try {
            JsonMini.parse(evaluateResult)
        } catch (_: Exception) {
            null
        }
        val innerText = outer as? String
            ?: return DevToolsParse.StorageDump(emptyList(), emptyList(), "bad-payload")
        if (innerText.isBlank()) {
            return DevToolsParse.StorageDump(emptyList(), emptyList(), "pending")
        }
        val root = try {
            JsonMini.parse(innerText)
        } catch (_: Exception) {
            null
        } as? Map<*, *> ?: return DevToolsParse.StorageDump(emptyList(), emptyList(), "bad-json")
        val list = root["items"] as? List<*> ?: emptyList<Any?>()
        val out = ArrayList<DevToolsParse.NameValue>()
        for (item in list) {
            val triple = item as? List<*> ?: continue
            if (triple.size < 2) continue
            val k = triple[0]?.toString() ?: continue
            var v = triple[1]?.toString() ?: ""
            if (v.length > DevToolsParse.MAX_VALUE_CHARS) {
                v = v.substring(0, DevToolsParse.MAX_VALUE_CHARS)
            }
            val source = triple.getOrNull(2)?.toString()?.takeIf { it.isNotBlank() } ?: "IndexedDB"
            out.add(DevToolsParse.NameValue(k, v, source))
            if (out.size >= DevToolsParse.MAX_ITEMS) break
        }
        return DevToolsParse.StorageDump(
            local = out,
            session = emptyList(),
            error = (root["error"] as? String)?.takeIf { it.isNotBlank() },
        )
    }
}
