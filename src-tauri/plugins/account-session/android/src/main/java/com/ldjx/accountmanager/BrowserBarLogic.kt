package com.ldjx.accountmanager

/**
 * Pure logic for the one-row browser bar + categorized account
 * picker (Stack v0.5.87). No Android imports on purpose: compiled
 * and unit-tested on the JVM, same pattern as TabLogic.
 *
 * Category values come from Rust normalize_provider_category:
 * "agent" / "social" / "mail" / "other" (unknown lands on agent).
 * The picker payload already carried category end-to-end since
 * v0.5.84; this file is only how the UI groups/filters it.
 */
internal object BrowserBarLogic {

    /** Picker filter chips in display order; "all" is UI-only. */
    val CATEGORIES = listOf("all", "agent", "social", "mail", "other")

    /** Section order when grouping (never "all"). */
    val SECTION_ORDER = listOf("agent", "social", "mail", "other")

    fun normalizeCategory(raw: String?): String =
        when (raw?.trim()?.lowercase()) {
            "social" -> "social"
            "mail" -> "mail"
            "other" -> "other"
            else -> "agent"
        }

    /**
     * Short chip/row name: the alias when set, otherwise the part
     * before "@" so a chip never shows a full email address.
     * Trailing digits of a generated local part are kept (they are
     * how the user tells accounts apart), only length is capped.
     */
    fun shortName(alias: String, providerName: String): String {
        val raw = alias.trim().ifBlank { providerName.trim() }
        val local = raw.substringBefore('@').trim().ifBlank { raw }
        return if (local.length > 18) local.take(17).trimEnd() + "…" else local
    }

    /** Avatar initial from the short name, uppercased. */
    fun initial(alias: String, providerName: String): String {
        val name = shortName(alias, providerName)
        val first = name.firstOrNull { it.isLetterOrDigit() } ?: return "?"
        return first.uppercaseChar().toString()
    }

    data class PickerEntry(
        val providerId: String,
        val providerName: String,
        val uuid: String,
        val alias: String,
        val category: String,
    )

    data class Section(
        val category: String,
        val providerName: String,
        val entries: List<PickerEntry>,
    )

    /**
     * Filter by category chip + search text, then group into
     * category·provider sections in SECTION_ORDER. Search matches
     * alias, short name and provider name, case-insensitive.
     * Entries keep their incoming order inside a section; sections
     * keep first-appearance order inside their category.
     */
    fun sections(
        entries: List<PickerEntry>,
        categoryFilter: String,
        query: String,
    ): List<Section> {
        val filter = if (categoryFilter == "all") "all" else normalizeCategory(categoryFilter)
        val q = query.trim().lowercase()
        val matched = entries.filter { e ->
            (filter == "all" || normalizeCategory(e.category) == filter) &&
                (q.isEmpty() ||
                    e.alias.lowercase().contains(q) ||
                    shortName(e.alias, e.providerName).lowercase().contains(q) ||
                    e.providerName.lowercase().contains(q))
        }
        val out = mutableListOf<Section>()
        for (cat in SECTION_ORDER) {
            val inCat = matched.filter { normalizeCategory(it.category) == cat }
            val byProvider = LinkedHashMap<String, MutableList<PickerEntry>>()
            for (e in inCat) byProvider.getOrPut(e.providerName) { mutableListOf() }.add(e)
            for ((provider, list) in byProvider) out.add(Section(cat, provider, list))
        }
        return out
    }
}
