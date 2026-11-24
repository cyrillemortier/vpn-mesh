package com.rustmesh.vpn

import android.content.Context

/** Préférences de l'application. */
object Settings {
    private const val PREFS = "settings"
    val intervalsSec = intArrayOf(1, 2, 5, 10)

    private fun p(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun showMap(ctx: Context): Boolean = p(ctx).getBoolean("show_map", false)
    fun setShowMap(ctx: Context, v: Boolean) = p(ctx).edit().putBoolean("show_map", v).apply()

    /** Intervalle de relevé et de rafraîchissement, en secondes (2 par défaut). */
    fun intervalSec(ctx: Context): Int = p(ctx).getInt("interval_sec", 2).takeIf { it in intervalsSec } ?: 2
    fun setIntervalSec(ctx: Context, v: Int) = p(ctx).edit().putInt("interval_sec", v).apply()
    fun intervalMs(ctx: Context): Long = intervalSec(ctx) * 1000L
}
