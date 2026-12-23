package com.ldjx.accountmanager

/**
 * Pure desktop-viewport logic (Stack v0.5.84).
 * No Android imports on purpose: compiled and unit-tested on the JVM.
 *
 * Akar bug Desktop v0.5.82/83: toggle hanya mengganti User-Agent.
 * Situs responsif menentukan layout dari lebar CSS viewport
 * (meta viewport width=device-width), jadi tampilan tidak berubah.
 * Fix: paksa meta viewport width=1280 dengan initial-scale hasil
 * hitung lebar layar/1280 supaya layout desktop muat selebar layar
 * dan pinch zoom tetap bisa memperbesar. Balik Mobile memulihkan
 * meta viewport asal halaman (disimpan sekali di window).
 */
internal object DesktopViewport {
    const val DESKTOP_WIDTH = 1280

    /** Skala awal agar layout 1280px muat di lebar layar (dp). */
    fun initialScale(screenWidthDp: Int): Double {
        if (screenWidthDp <= 0) return 1.0
        val scale = screenWidthDp.toDouble() / DESKTOP_WIDTH.toDouble()
        return scale.coerceIn(0.1, 1.0)
    }

    fun desktopMetaContent(screenWidthDp: Int): String {
        val scale = initialScale(screenWidthDp)
        val formatted = String.format(java.util.Locale.US, "%.4f", scale)
            .trimEnd('0').trimEnd('.')
        return "width=$DESKTOP_WIDTH, initial-scale=$formatted, " +
            "minimum-scale=0.1, maximum-scale=5, user-scalable=yes"
    }

    /** Script memasang meta viewport desktop, menyimpan meta asal sekali. */
    fun applyScript(screenWidthDp: Int): String {
        val content = desktopMetaContent(screenWidthDp)
        return """
            (() => {
              try {
                let m = document.querySelector('meta[name="viewport"]');
                if (!m) {
                  m = document.createElement('meta');
                  m.setAttribute('name', 'viewport');
                  (document.head || document.documentElement).appendChild(m);
                  if (window.__maamOrigViewport === undefined) {
                    window.__maamOrigViewport = null;
                  }
                } else if (window.__maamOrigViewport === undefined) {
                  window.__maamOrigViewport = m.getAttribute('content');
                }
                m.setAttribute('content', '$content');
              } catch (_) {}
            })()
        """.trimIndent()
    }

    /** Script memulihkan meta viewport asal (atau device-width). */
    fun restoreScript(): String = """
        (() => {
          try {
            const m = document.querySelector('meta[name="viewport"]');
            if (!m) return;
            if (window.__maamOrigViewport === null) {
              m.remove();
            } else if (typeof window.__maamOrigViewport === 'string') {
              m.setAttribute('content', window.__maamOrigViewport);
            } else {
              m.setAttribute('content', 'width=device-width, initial-scale=1');
            }
            delete window.__maamOrigViewport;
          } catch (_) {}
        })()
    """.trimIndent()
}
