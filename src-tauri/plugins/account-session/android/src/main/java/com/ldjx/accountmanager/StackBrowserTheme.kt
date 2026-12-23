package com.ldjx.accountmanager

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.content.res.ColorStateList
import android.util.TypedValue
import android.widget.Button

/**
 * Stack v0.5.85: one sage design language for the native account
 * browser (top bar, tab chips, account picker, DevTools panel),
 * mirroring the frontend .wx-mobile tokens in styles.css so the
 * browser chrome reads as Stack, not stock Android grey. Light
 * and dark follow the app theme mirrored by setAppTheme
 * (AccountSessionTheme.resolveDark), never the system alone.
 */
internal class StackBrowserTheme(context: Context) {
    val dark: Boolean = AccountSessionTheme.resolveDark(context)

    val bg: Int = c(if (dark) "#12170F" else "#EEF2EA")
    val bar: Int = c(if (dark) "#12170F" else "#EEF2EA")
    val surface: Int = c(if (dark) "#1C241C" else "#FFFFFF")
    val hover: Int = c(if (dark) "#232D23" else "#EEF2EA")
    val active: Int = c(if (dark) "#2A362A" else "#E2EADF")
    val accent: Int = c(if (dark) "#8FAE94" else "#5E7A63")
    val accentDeep: Int = c(if (dark) "#A9C6AE" else "#47604B")
    val accentSoft: Int = c(if (dark) "#223028" else "#E6EEE3")
    val onAccent: Int = c(if (dark) "#12170F" else "#FFFFFF")
    val text: Int = c(if (dark) "#E9F0E9" else "#1D2B1F")
    val sub: Int = c(if (dark) "#A9B8AA" else "#5D6F5F")
    val muted: Int = c(if (dark) "#82967F" else "#5F7161")
    val divider: Int = c(if (dark) "#28332A" else "#DCE5DA")
    val warnBg: Int = c(if (dark) "#2A2110" else "#FFFBEB")
    val warnBorder: Int = c(if (dark) "#6B5518" else "#FDE68A")
    val warnText: Int = c(if (dark) "#FCD34D" else "#92400E")
    val danger: Int = c(if (dark) "#F87171" else "#DC2626")
    val dangerSoft: Int = c(if (dark) "#33191B" else "#FEF2F2")

    private fun c(hex: String): Int = Color.parseColor(hex)

    fun dp(context: Context, value: Int): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP,
        value.toFloat(),
        context.resources.displayMetrics,
    ).toInt()

    /** Soft pill/card shape with a hairline sage outline. */
    fun shape(
        context: Context,
        fill: Int,
        radiusDp: Int = 999,
        stroke: Int = divider,
    ): GradientDrawable = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = dp(context, radiusDp).toFloat()
        setStroke(maxOf(1, dp(context, 1)), stroke)
    }

    fun ripple(
        context: Context,
        fill: Int,
        radiusDp: Int = 999,
        stroke: Int = divider,
    ): RippleDrawable = RippleDrawable(
        ColorStateList.valueOf(
            Color.argb(48, Color.red(accent), Color.green(accent), Color.blue(accent)),
        ),
        shape(context, fill, radiusDp, stroke),
        null,
    )

    /**
     * Pill button in the Stack language. Selected = accent-soft
     * fill with deep sage text; primary = solid accent; danger =
     * soft red. No stock Android button background survives.
     */
    fun stylePillButton(
        button: Button,
        selected: Boolean = false,
        primary: Boolean = false,
        danger: Boolean = false,
        textSizeSp: Float = 12.5f,
    ) {
        val ctx = button.context
        button.apply {
            isAllCaps = false
            textSize = textSizeSp
            minWidth = 0
            minimumWidth = 0
            minHeight = 0
            minimumHeight = 0
            stateListAnimator = null
            elevation = 0f
            when {
                primary -> {
                    background = ripple(ctx, accent, stroke = accent)
                    setTextColor(onAccent)
                    setTypeface(typeface, Typeface.BOLD)
                }
                danger -> {
                    background = ripple(ctx, dangerSoft, stroke = dangerSoft)
                    setTextColor(this@StackBrowserTheme.danger)
                }
                selected -> {
                    background = ripple(ctx, accentSoft, stroke = accent)
                    setTextColor(accentDeep)
                    setTypeface(typeface, Typeface.BOLD)
                }
                else -> {
                    background = ripple(ctx, surface)
                    setTextColor(this@StackBrowserTheme.text)
                }
            }
        }
    }

    /** Round icon button (back / refresh / close / pin / × / +). */
    fun styleIconButton(
        button: Button,
        selected: Boolean = false,
        danger: Boolean = false,
        textSizeSp: Float = 15f,
    ) {
        stylePillButton(button, selected, danger = danger, textSizeSp = textSizeSp)
        val size = dp(button.context, 36)
        button.layoutParams = android.widget.LinearLayout.LayoutParams(size, size)
            .apply { setMargins(dp(button.context, 2), 0, dp(button.context, 2), 0) }
        button.setPadding(0, 0, 0, 0)
        button.gravity = android.view.Gravity.CENTER
    }
}
