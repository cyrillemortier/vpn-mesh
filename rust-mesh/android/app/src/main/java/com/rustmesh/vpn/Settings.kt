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

    /** DNS du mesh (`<nom>.<suffixe>` résolu par le moteur) : pris en compte au prochain démarrage du VPN. */
    fun dnsEnabled(ctx: Context): Boolean = p(ctx).getBoolean("mesh_dns", true)
    fun setDnsEnabled(ctx: Context, v: Boolean) = p(ctx).edit().putBoolean("mesh_dns", v).apply()

    /** Utiliser les DNS partagés annoncés par les nœuds du mesh (ex. `*.priv.mortier.live`), Contrats v25 : prochain démarrage du VPN. */
    fun dnsSharedEnabled(ctx: Context): Boolean = p(ctx).getBoolean("mesh_dns_shared", true)
    fun setDnsSharedEnabled(ctx: Context, v: Boolean) = p(ctx).edit().putBoolean("mesh_dns_shared", v).apply()

    /** Dossier partagé par l'application (Contrats v28) : dossier de l'application, visible dans le gestionnaire de fichiers. */
    fun shareDir(ctx: Context): String = java.io.File(ctx.getExternalFilesDir(null) ?: ctx.filesDir, "partage").absolutePath

    /** Le propriétaire veut le VPN actif : relancé après un redémarrage ou une mise à jour (StartReceiver). */
    fun wantUp(ctx: Context): Boolean = p(ctx).getBoolean("want_up", false)
    fun setWantUp(ctx: Context, v: Boolean) = p(ctx).edit().putBoolean("want_up", v).apply()
}
