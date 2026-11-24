package com.rustmesh.vpn

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import android.util.Log
import java.io.File

/** Service VPN au premier plan : établit le TUN et lance le moteur Rust. */
class MeshVpnService : VpnService() {
    private var tun: ParcelFileDescriptor? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopMesh()
            stopSelf()
            return START_NOT_STICKY
        }
        startForegroundCompat()
        if (!startMesh()) {
            stopMesh()
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    private fun startMesh(): Boolean {
        if (running) return true
        val dir = stateDir(this)
        val cfg = MeshBridge.parse(MeshBridge.nativeConfig(dir))
        if (cfg.has("error") || !cfg.has("address")) {
            Log.e(TAG, "config: ${cfg.optString("error")}")
            lastError = cfg.optString("error", "config invalide")
            return false
        }
        val builder = Builder()
            .setSession("Rust Mesh")
            .setMtu(cfg.getInt("mtu"))
            .addAddress(cfg.getString("address"), cfg.getInt("prefix"))
            .setBlocking(false)
        val routes = cfg.getJSONArray("routes")
        for (i in 0 until routes.length()) {
            val (net, len) = routes.getString(i).split("/").let { it[0] to it[1].toInt() }
            builder.addRoute(net, len)
        }
        val pfd = builder.establish()
        if (pfd == null) {
            lastError = "VPN non autorisé"
            return false
        }
        val udpFd = MeshBridge.nativeCreateSocket(dir)
        if (udpFd < 0 || !protect(udpFd)) {
            lastError = "socket UDP impossible"
            pfd.close()
            return false
        }
        tun = pfd
        // detachFd : Rust devient propriétaire du fd TUN.
        if (!MeshBridge.nativeStart(dir, pfd.detachFd(), udpFd)) {
            lastError = "démarrage du moteur échoué"
            tun = null
            return false
        }
        lastError = null
        running = true
        TrafficMonitor.start(this)
        return true
    }

    private fun stopMesh() {
        TrafficMonitor.stop() // dernier relevé avant l'arrêt du moteur
        MeshBridge.nativeStop()
        tun?.let { runCatching { it.close() } } // fd déjà détaché : sans effet
        tun = null
        running = false
    }

    override fun onRevoke() {
        stopMesh()
        stopSelf()
    }

    override fun onDestroy() {
        stopMesh()
        super.onDestroy()
    }

    private fun startForegroundCompat() {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "Rust Mesh", NotificationManager.IMPORTANCE_LOW)
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        val stop = PendingIntent.getService(
            this, 1,
            Intent(this, MeshVpnService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE
        )
        val n = Notification.Builder(this, CHANNEL)
            .addAction(
                Notification.Action.Builder(null, "Déconnecter", stop).build()
            )
            .setContentTitle("Rust Mesh")
            .setContentText("VPN mesh actif")
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(1, n)
        }
    }

    companion object {
        const val TAG = "MeshVpn"
        const val CHANNEL = "mesh"
        const val ACTION_STOP = "com.rustmesh.vpn.STOP"

        @Volatile var running = false
        @Volatile var lastError: String? = null

        fun stateDir(ctx: android.content.Context): String =
            File(ctx.filesDir, "rust-mesh").apply { mkdirs() }.absolutePath
    }
}
