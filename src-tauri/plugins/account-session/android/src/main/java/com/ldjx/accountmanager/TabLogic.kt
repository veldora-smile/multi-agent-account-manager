package com.ldjx.accountmanager

/**
 * Pure tab-budget logic for Tahap 1 tab hidup (Stack v0.5.83).
 * No Android imports on purpose: compiled and unit-tested on the JVM.
 *
 * Rules (plan rekomendasi): maks 4 tab, satu akun satu tab, tab pin
 * tidak pernah jadi dingin, tab latar tidak-pin yang hidup maks 2
 * (patokan parkir RecentAccountPages yang teruji di HP user).
 */
internal object TabLogic {
    const val MAX_TABS = 4
    const val MAX_LIVE_BACKGROUND = 2

    data class TabInfo(
        val uuid: String,
        val pinned: Boolean,
        val hasView: Boolean,
        val lastTouched: Long,
    )

    /** Tab baru boleh dibuat? Akun yang sudah jadi tab selalu boleh (fokus). */
    fun canOpenTab(existingUuids: Collection<String>, uuid: String): Boolean =
        existingUuids.contains(uuid) || existingUuids.size < MAX_TABS

    /**
     * Uuid tab latar yang harus jadi dingin: tidak-pin, punya view,
     * bukan fokus, terlama disentuh dulu, sampai sisa hidup = batas.
     */
    fun tabsToMakeCold(tabs: List<TabInfo>, focusedUuid: String?): List<String> {
        val liveBackground = tabs
            .filter { it.uuid != focusedUuid && !it.pinned && it.hasView }
            .sortedBy { it.lastTouched }
        val excess = liveBackground.size - MAX_LIVE_BACKGROUND
        if (excess <= 0) return emptyList()
        return liveBackground.take(excess).map { it.uuid }
    }

    /** Tab yang difokuskan sesudah tab fokus ditutup: terakhir disentuh. */
    fun nextFocusUuid(tabs: List<TabInfo>, closedUuid: String): String? =
        tabs.filter { it.uuid != closedUuid }
            .maxByOrNull { it.lastTouched }?.uuid
}
