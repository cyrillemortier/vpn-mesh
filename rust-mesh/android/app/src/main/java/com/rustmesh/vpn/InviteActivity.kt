package com.rustmesh.vpn

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.concurrent.Executors

/**
 * « Inviter un appareil » : demande un code à l'autorité par le mesh (VPN actif), démarre un relais
 * d'enrôlement sur l'IP Wi-Fi du téléphone et affiche le QR plein écran (lien multi-entrées
 * `https://<public>/j/<code>#ak=…&lan=<ip:port>`). Le relais et le code sont arrêtés à la fermeture
 * ou à l'expiration.
 *
 * Si cet appareil EST l'autorité (réseau créé ici, Contrats v27), le code est créé localement et le serveur d'invitation
 * est celui de l'autorité sur l'IP Wi-Fi : lien `http://<IP Wi-Fi>:<port>/j/<code>#ak=…&lan=…`, sans URL publique ni relais Internet.
 *
 * Le socket sortant du relais passe par le VPN de l'app (l'IP de l'autorité est dans le CIDR du mesh ;
 * l'app n'est pas exclue de son propre VPN : aucun `addDisallowedApplication`).
 */
class InviteActivity : Activity() {
    private companion object {
        const val REQ_BLE = 43
    }

    private val handler = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor()
    private lateinit var info: TextView
    private lateinit var countdown: TextView
    private lateinit var qr: QrView
    private lateinit var share: Button
    private var link: String? = null
    private var expiresAt = 0L
    private var codeId: String? = null
    private var authorityIp = ""
    private var relayOn = false
    /** Cet appareil EST l'autorité du réseau (Contrats v27) : code créé localement, serveur d'invitation sur le Wi-Fi. */
    private var localAuthority = false
    private var closed = false
    private lateinit var ble: Button
    private var advertiser: BlePairing.Advertiser? = null

    private val tick = object : Runnable {
        override fun run() {
            if (link == null || closed) return
            val left = expiresAt - System.currentTimeMillis() / 1000
            if (left <= 0) {
                expire()
                return
            }
            countdown.text = "Expire dans %d:%02d".format(left / 60, left % 60)
            handler.postDelayed(this, 1000)
        }
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setBackgroundColor(Color.WHITE)
            setPadding(dp(16), dp(24), dp(16), dp(16))
        }
        root.addView(TextView(this).apply {
            text = "Inviter un appareil"
            textSize = 22f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(Color.BLACK)
        })
        info = TextView(this).apply {
            text = "Création du code d'invitation…"
            textSize = 14f
            setTextColor(Color.DKGRAY)
            setPadding(0, dp(8), 0, dp(8))
        }
        root.addView(info)
        qr = QrView(this)
        root.addView(qr, LinearLayout.LayoutParams(-1, -2))
        countdown = TextView(this).apply {
            textSize = 20f
            gravity = Gravity.CENTER
            setTextColor(Color.BLACK)
            setPadding(0, dp(8), 0, dp(8))
        }
        root.addView(countdown, LinearLayout.LayoutParams(-1, -2))
        share = Button(this).apply {
            text = "Partager le lien"
            isEnabled = false
            setOnClickListener { shareLink() }
        }
        root.addView(share, LinearLayout.LayoutParams(-1, -2))
        ble = Button(this).apply {
            text = "Partager par Bluetooth"
            isEnabled = false
            setOnClickListener { bleShare() }
        }
        root.addView(ble, LinearLayout.LayoutParams(-1, -2))
        root.addView(Button(this).apply {
            text = "Fermer"
            setOnClickListener { finish() }
        }, LinearLayout.LayoutParams(-1, -2))
        setContentView(ScrollView(this).apply { addView(root) })
        io.execute { prepare() }
    }

    private fun fail(msg: String) = runOnUiThread {
        info.text = msg
        info.setTextColor(Color.parseColor("#B71C1C"))
    }

    /** Autorité locale : code créé sans passer par le mesh, lien `http://<IP Wi-Fi>:<port>/j/<code>#ak=…&lan=…` (aucune URL publique). */
    private fun prepareLocal(st: org.json.JSONObject) {
        localAuthority = true
        val wifi = wifiIp(st.optString("mesh_ip"))
            ?: return fail("Aucun Wi-Fi : connectez ce téléphone à un Wi-Fi (ou activez le point d'accès) ; le nouvel appareil rejoint par le réseau local.")
        val server = MeshBridge.parse(MeshBridge.nativePortalStart(MeshVpnService.stateDir(this), wifi, 8099))
        if (!server.optBoolean("ok")) return fail("Serveur d'invitation impossible : ${server.optString("error")}")
        relayOn = true
        val res = MeshBridge.parse(MeshBridge.nativeLocalInviteCreate(900, 1, "Android " + (android.os.Build.MODEL ?: "")))
        if (!res.optBoolean("ok")) {
            MeshBridge.nativeRelayStop()
            relayOn = false
            return fail(res.optString("error", "erreur inconnue"))
        }
        codeId = res.optString("id")
        expiresAt = res.optLong("expires_at")
        val url = res.optString("url")
        val vpnNote = if (MeshVpnService.running) "" else "\nConnectez le VPN de ce téléphone : le nouvel appareil doit pouvoir le joindre."
        show(url, "Le nouvel appareil doit être sur le même Wi-Fi (${server.optString("addr")}).$vpnNote")
    }

    private fun show(url: String, lanNote: String) {
        val matrix = MeshBridge.nativeQr(url)
        runOnUiThread {
            if (closed) return@runOnUiThread
            if (!qr.setMatrix(matrix)) return@runOnUiThread fail("QR impossible à générer.")
            link = url
            info.text = "Scannez ce QR avec l'application rust-mesh du nouvel appareil (usage unique).\n$lanNote"
            share.isEnabled = true
            ble.isEnabled = true
            handler.post(tick)
        }
    }

    private fun prepare() {
        val st = MeshBridge.parse(MeshBridge.nativeStatus())
        if (MeshBridge.parse(MeshBridge.nativeIdentity(MeshVpnService.stateDir(this))).optBoolean("isAuthority")) return prepareLocal(st)
        if (!MeshVpnService.running || !st.has("mesh_name")) return fail("Connectez d'abord le VPN : le code est demandé à l'autorité par le mesh.")
        authorityIp = st.optString("authority_ip", "")
        if (authorityIp.isEmpty() || authorityIp == "null") return fail("Autorité injoignable pour le moment (aucun pair autorité connecté). Réessayez dans quelques secondes.")
        val res = MeshBridge.parse(MeshBridge.nativeInviteCreate(authorityIp, 900, 1, "Android " + (android.os.Build.MODEL ?: "")))
        if (!res.optBoolean("ok")) return fail(res.optString("error", "erreur inconnue"))
        codeId = res.optString("id")
        expiresAt = res.optLong("expires_at")
        var url = res.optString("url")
        // Entrée LAN : relais sur l'IP Wi-Fi (8099 si libre, sinon port éphémère).
        val wifi = wifiIp(st.optString("mesh_ip"))
        var lanNote = "Pas de Wi-Fi : le lien public seul est utilisable (l'invité doit joindre l'autorité)."
        if (wifi != null) {
            val relay = MeshBridge.parse(MeshBridge.nativeRelayStart(wifi, 8099, authorityIp))
            if (relay.optBoolean("ok")) {
                relayOn = true
                // Contrats v9 : dans le réseau interne -> lan= ; dehors -> pub=<IP publique vue par les pairs>:<port du relais>.
                val relayAddr = relay.optString("addr")
                if (st.optBoolean("internal_network")) {
                    url += "&lan=$relayAddr"
                } else {
                    val obs = st.optJSONArray("observed_endpoints")
                    val pubIp = (0 until (obs?.length() ?: 0)).map { obs!!.getString(it).substringBeforeLast(':') }
                        .firstOrNull { !it.startsWith("10.") && !it.startsWith("192.168.") && !it.startsWith("127.") && !it.contains(':') }
                    if (pubIp != null) url += "&pub=$pubIp:${relayAddr.substringAfterLast(':')}"
                }
                val port = st.optInt("listen_port", 51820)
                if (port != 51820) url += "&sp=$port"
                lanNote = "Le nouvel appareil doit être sur le même Wi-Fi (${relay.optString("addr")}) ou joindre l'adresse publique."
            } else {
                lanNote = "Relais Wi-Fi indisponible (${relay.optString("error")}) : lien public seul."
            }
        }
        show(url, lanNote)
    }

    /** IP Wi-Fi (ou point d'accès) du téléphone, hors adresse mesh. `allNetworks` est déprécié sans remplaçant synchrone : gardé. */
    @Suppress("DEPRECATION")
    private fun wifiIp(meshIp: String): String? {
        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        for (n in cm.allNetworks) {
            val caps = cm.getNetworkCapabilities(n) ?: continue
            if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue
            cm.getLinkProperties(n)?.linkAddresses?.map { it.address }?.filterIsInstance<Inet4Address>()
                ?.firstOrNull { !it.isLoopbackAddress && !it.isLinkLocalAddress }?.hostAddress?.let { return it }
        }
        // Repli (point d'accès Wi-Fi activé, Ethernet…) : première IPv4 privée d'une interface non-tunnel.
        return runCatching {
            NetworkInterface.getNetworkInterfaces().toList()
                .filter { it.isUp && !it.isLoopback && !it.name.startsWith("tun") && !it.name.startsWith("rmnet") }
                .flatMap { it.inetAddresses.toList() }
                .filterIsInstance<Inet4Address>()
                .firstOrNull { it.isSiteLocalAddress && it.hostAddress != meshIp }?.hostAddress
        }.getOrNull()
    }

    /** Annonce Bluetooth LE du lien (contrats v19) : l'autre appareil choisit « Rejoindre par Bluetooth ». */
    private fun bleShare() {
        val l = link ?: return
        if (advertiser != null) {
            advertiser?.stop()
            return
        }
        if (!BlePairing.ensurePermissions(this, REQ_BLE)) return
        val adv = BlePairing.Advertiser(this, l, onEvent = { msg ->
            runOnUiThread { info.text = msg + "\nCode de vérification : " + BlePairing.checkCode(l) }
        }, onDone = {
            runOnUiThread {
                advertiser = null
                ble.text = "Partager par Bluetooth"
            }
        })
        advertiser = adv
        ble.text = "Arrêter l'annonce Bluetooth (code ${BlePairing.checkCode(l)})"
        adv.start()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_BLE && grantResults.isNotEmpty() && grantResults.all { it == android.content.pm.PackageManager.PERMISSION_GRANTED }) {
            bleShare()
        } else if (requestCode == REQ_BLE) {
            info.text = "Autorisation Bluetooth refusée : utilisez le QR code ou le lien."
        }
    }

    private fun shareLink() {
        val l = link ?: return
        val send = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_SUBJECT, "Invitation rust-mesh")
            putExtra(Intent.EXTRA_TEXT, "Rejoins mon mesh avec l'application rust-mesh (lien valable 15 minutes, usage unique) :\n$l")
        }
        startActivity(Intent.createChooser(send, "Partager le lien"))
    }

    private fun expire() {
        link = null
        advertiser?.stop()
        ble.isEnabled = false
        countdown.text = "Code expiré"
        share.isEnabled = false
        info.text = "Le code a expiré : fermez et recommencez."
        qr.visibility = android.view.View.INVISIBLE
        cleanup()
    }

    /** Arrête le relais et révoque le code (au mieux : l'autorité peut être injoignable). */
    private fun cleanup() {
        val id = codeId
        val ip = authorityIp
        val relay = relayOn
        val local = localAuthority
        codeId = null
        relayOn = false
        if (id == null && !relay) return
        Thread {
            if (!id.isNullOrEmpty() && local) MeshBridge.nativeLocalInviteRevoke(id)
            if (relay) MeshBridge.nativeRelayStop()
            if (!id.isNullOrEmpty() && ip.isNotEmpty() && !local) MeshBridge.nativeInviteRevoke(ip, id)
        }.start()
    }

    override fun onDestroy() {
        closed = true
        advertiser?.stop()
        handler.removeCallbacksAndMessages(null)
        cleanup()
        io.shutdown()
        super.onDestroy()
    }
}
