package com.rustmesh.vpn

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.Spinner
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import java.util.concurrent.Executors

/** UI en vues classiques (sans Compose) : statut, bascule, pairs, invitation. */
class MainActivity : Activity() {
    private lateinit var stateView: TextView
    private lateinit var detailView: TextView
    private lateinit var toggle: Button
    private lateinit var joinButton: Button
    private lateinit var peersBox: LinearLayout
    private lateinit var card: LinearLayout
    private lateinit var settingsButton: Button
    private lateinit var rateSection: LinearLayout
    private lateinit var rateText: TextView
    private lateinit var rateGraph: Sparkline
    private lateinit var netSection: LinearLayout
    private lateinit var netText: TextView
    private lateinit var netTable: LinearLayout
    private lateinit var mapSection: LinearLayout
    private lateinit var mapView: MeshMapView
    private lateinit var mapDetail: TextView
    private val handler = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor()
    private var joining = false
    private val ticker = object : Runnable {
        override fun run() {
            refreshStatus()
            handler.postDelayed(this, Settings.intervalMs(this@MainActivity))
        }
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    private fun heading(t: String) = TextView(this).apply {
        text = t
        textSize = 18f
        setTypeface(typeface, Typeface.BOLD)
        setPadding(0, dp(16), 0, dp(4))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(24), dp(16), dp(16))
        }
        card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(20), dp(20), dp(20))
        }
        stateView = TextView(this).apply {
            textSize = 28f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(Color.WHITE)
        }
        detailView = TextView(this).apply {
            textSize = 16f
            setTextColor(Color.WHITE)
        }
        card.addView(stateView)
        card.addView(detailView)
        root.addView(card, LinearLayout.LayoutParams(-1, -2))

        val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        toggle = Button(this).apply { setOnClickListener { onToggle() } }
        row.addView(toggle, LinearLayout.LayoutParams(0, dp(64), 1f))
        settingsButton = Button(this).apply {
            text = "Paramètres"
            setOnClickListener { showSettings() }
        }
        row.addView(settingsButton, LinearLayout.LayoutParams(-2, dp(64)).apply { leftMargin = dp(8) })
        root.addView(row, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(12) })
        joinButton = Button(this).apply {
            text = "Rejoindre un réseau"
            setOnClickListener { showJoinDialog(null) }
        }
        root.addView(joinButton, LinearLayout.LayoutParams(-1, -2))

        // Débit global
        rateSection = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        rateSection.addView(heading("Débit"))
        rateText = TextView(this).apply { textSize = 16f }
        rateSection.addView(rateText)
        rateGraph = Sparkline(this)
        rateSection.addView(rateGraph, LinearLayout.LayoutParams(-1, dp(72)))
        rateSection.addView(TextView(this).apply {
            text = "60 dernières secondes : ↑ orange, ↓ bleu"
            textSize = 11f
        })
        root.addView(rateSection)

        // Volume par réseau sous-jacent
        netSection = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        netSection.addView(heading("Volume par réseau"))
        netText = TextView(this).apply { textSize = 14f }
        netSection.addView(netText)
        netTable = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        netSection.addView(netTable)
        netSection.addView(Button(this).apply {
            text = "Remettre à zéro"
            setOnClickListener { confirmReset() }
        }, LinearLayout.LayoutParams(-2, -2))
        root.addView(netSection)

        // Carte du mesh (désactivée par défaut)
        mapSection = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        mapSection.addView(heading("Carte du réseau mesh"))
        mapView = MeshMapView(this)
        mapSection.addView(mapView, LinearLayout.LayoutParams(-1, -2))
        mapDetail = TextView(this).apply {
            textSize = 14f
            setPadding(0, dp(6), 0, 0)
        }
        mapSection.addView(mapDetail)
        mapView.onSelect = { refreshMapDetail() }
        root.addView(mapSection)

        root.addView(heading("Pairs"))
        peersBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(peersBox)
        setContentView(ScrollView(this).apply { addView(root) })

        if (Build.VERSION.SDK_INT >= 33) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        }
        handleIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIntent(intent)
    }

    /** Invitation reçue par partage (text/plain) ou lien rustmesh://join?invite=… */
    private fun handleIntent(i: Intent?) {
        i ?: return
        val invite = when (i.action) {
            Intent.ACTION_SEND -> i.getStringExtra(Intent.EXTRA_TEXT)?.let(::extractInvite)
            Intent.ACTION_VIEW -> i.data?.getQueryParameter("invite")?.trim()
            else -> null
        }
        i.action = null
        if (invite != null) showJoinDialog(invite)
    }

    private fun extractInvite(text: String): String? =
        Regex("rminv1\\.[A-Za-z0-9_=\\-]+").find(text)?.value

    override fun onResume() {
        super.onResume()
        handler.post(ticker)
    }

    override fun onPause() {
        handler.removeCallbacks(ticker)
        super.onPause()
    }

    override fun onDestroy() {
        io.shutdown()
        super.onDestroy()
    }

    private fun showJoinDialog(prefill: String?) {
        val pad = dp(16)
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, 0)
        }
        val invite = EditText(this).apply {
            hint = "Invitation (rminv1…)"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            minLines = 2
            prefill?.let { setText(it) }
        }
        val name = EditText(this).apply {
            hint = "Nom de l'appareil"
            setText(Build.MODEL ?: "android")
            setSingleLine()
        }
        box.addView(invite)
        box.addView(name)
        AlertDialog.Builder(this)
            .setTitle("Rejoindre un réseau")
            .setView(box)
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Rejoindre") { _, _ ->
                val tok = extractInvite(invite.text.toString()) ?: invite.text.toString().trim()
                if (!tok.startsWith("rminv1.")) {
                    toast("Invitation invalide (doit commencer par rminv1.)")
                } else {
                    join(tok, name.text.toString().trim().ifEmpty { Build.MODEL ?: "android" })
                }
            }
            .show()
    }

    private fun join(invite: String, name: String) {
        if (MeshVpnService.running) {
            toast("Déconnectez le VPN avant de rejoindre un réseau")
            return
        }
        if (joining) return
        joining = true
        joinButton.isEnabled = false
        toast("Connexion au réseau…")
        val dir = MeshVpnService.stateDir(this)
        io.execute {
            val res = MeshBridge.parse(MeshBridge.nativeJoinInvite(dir, invite, name))
            runOnUiThread {
                joining = false
                joinButton.isEnabled = true
                if (res.optBoolean("ok")) {
                    toast("Réseau rejoint : ${res.optString("meshName")} (${res.optString("meshIp")})")
                } else {
                    toast("Échec : ${res.optString("error", "erreur inconnue")}")
                }
                refreshStatus()
            }
        }
    }

    private fun onToggle() {
        if (MeshVpnService.running) disconnect() else connect()
    }

    private fun connect() {
        val intent = VpnService.prepare(this)
        if (intent != null) {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQ_VPN)
        } else {
            startVpn()
        }
    }

    @Deprecated("API simple suffisante ici")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_VPN) {
            if (resultCode == RESULT_OK) startVpn() else toast("Autorisation VPN refusée")
        }
    }

    private fun startVpn() {
        startForegroundService(Intent(this, MeshVpnService::class.java))
        handler.postDelayed({ MeshVpnService.lastError?.let { toast(it) } }, 1500)
    }

    private fun disconnect() {
        startService(Intent(this, MeshVpnService::class.java).setAction(MeshVpnService.ACTION_STOP))
    }

    private fun refreshStatus() {
        val running = MeshVpnService.running
        val st = MeshBridge.parse(MeshBridge.nativeStatus())
        val peers = st.optJSONArray("peers")
        val n = peers?.length() ?: 0
        stateView.text = if (running) "Connecté" else "Déconnecté"
        card.background = GradientDrawable().apply {
            cornerRadius = dp(16).toFloat()
            setColor(if (running) Color.parseColor("#2E7D32") else Color.parseColor("#616161"))
        }
        val sb = StringBuilder()
        if (running && st.has("mesh_name")) {
            sb.append("Réseau : ${st.optString("mesh_name")}\n")
            sb.append("Mon IP : ${st.optString("mesh_ip", "-")}\n")
            sb.append("Pairs : $n")
        } else {
            sb.append(if (running) "Démarrage…" else "VPN arrêté")
        }
        MeshVpnService.lastError?.takeIf { !running }?.let { sb.append("\nErreur : $it") }
        detailView.text = sb.toString()
        toggle.text = if (running) "Déconnecter" else "Connecter"
        joinButton.visibility = if (running) View.GONE else View.VISIBLE

        val snap = TrafficMonitor.snapshot(this)
        rateSection.visibility = if (running) View.VISIBLE else View.GONE
        rateText.text = "↑ ${Format.rate(snap.upBps)}   ↓ ${Format.rate(snap.downBps)}"
        rateGraph.setData(snap.history)
        refreshNetworks(snap, running)

        val showMap = Settings.showMap(this)
        mapSection.visibility = if (showMap) View.VISIBLE else View.GONE
        if (showMap) {
            mapView.setData(snap)
            refreshMapDetail()
        }

        peersBox.removeAllViews()
        if (!running || snap.peers.isEmpty()) {
            peersBox.addView(TextView(this).apply {
                text = if (running) "Aucun pair" else "-"
            })
            return
        }
        for (p in snap.peers) peersBox.addView(peerView(p, snap.peerHistory[p.nodeId].orEmpty()))
    }

    private fun peerView(p: PeerSample, hist: List<RatePoint>): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(8), 0, dp(8))
        }
        val hs = p.handshakeSecs?.let { "handshake il y a ${Format.age(it)}" } ?: "pas de handshake"
        val rtt = p.rttMs?.let { "RTT $it ms" } ?: "RTT -"
        box.addView(TextView(this).apply {
            text = "${p.name}  ${p.meshIp}"
            textSize = 16f
            setTypeface(typeface, Typeface.BOLD)
        })
        box.addView(TextView(this).apply {
            text = "${p.path.label} · $rtt · $hs"
        })
        box.addView(TextView(this).apply {
            text = "Volume : ↑ ${Format.bytes(p.txBytes)}  ↓ ${Format.bytes(p.rxBytes)}\n" +
                "Débit : ↑ ${Format.rate(p.upBps)}  ↓ ${Format.rate(p.downBps)}"
        })
        box.addView(Sparkline(this).also { it.setData(hist) }, LinearLayout.LayoutParams(-1, dp(36)))
        return box
    }

    private fun refreshNetworks(snap: TrafficSnapshot, running: Boolean) {
        val df = java.text.SimpleDateFormat("dd/MM/yyyy HH:mm", java.util.Locale.FRANCE)
        netText.text = (if (running) "Réseau du tunnel : ${snap.underlay.label}\n" +
            "Session : ↑ ${Format.bytes(snap.session.tx)}  ↓ ${Format.bytes(snap.session.rx)}\n" else "") +
            "Compteurs depuis le ${df.format(java.util.Date(snap.sinceMs))}"
        netTable.removeAllViews()
        netTable.addView(tableRow("Réseau", "↑", "↓", "Total", true))
        for ((u, t) in snap.perNetwork) {
            if (u == Underlay.OTHER && t.total == 0L) continue
            netTable.addView(tableRow(u.label, Format.bytes(t.tx), Format.bytes(t.rx), Format.bytes(t.total), false,
                running && u == snap.underlay))
        }
    }

    private fun tableRow(a: String, b: String, c: String, d: String, header: Boolean, current: Boolean = false): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(4), 0, dp(4))
        }
        listOf(a, b, c, d).forEachIndexed { i, t ->
            row.addView(TextView(this).apply {
                text = if (i == 0 && current) "$t ●" else t
                textSize = 14f
                gravity = if (i == 0) Gravity.START else Gravity.END
                if (header || current) setTypeface(typeface, Typeface.BOLD)
            }, LinearLayout.LayoutParams(0, -2, if (i == 0) 1.2f else 1f))
        }
        return row
    }

    private fun refreshMapDetail() {
        val id = mapView.selectedId
        val p = TrafficMonitor.snapshot(this).peers.firstOrNull { it.nodeId == id }
        mapDetail.text = if (p == null) {
            "Touchez un pair pour afficher ses détails."
        } else {
            "${p.name} (${p.meshIp})\n" +
                "Chemin : ${p.path.label}\n" +
                "Endpoint : ${p.endpoint ?: "-"}\n" +
                "État : ${p.state} · " + (p.handshakeSecs?.let { "handshake il y a ${Format.age(it)}" } ?: "pas de handshake") + "\n" +
                "RTT : ${p.rttMs?.let { "$it ms" } ?: "-"}\n" +
                "Volume : ↑ ${Format.bytes(p.txBytes)}  ↓ ${Format.bytes(p.rxBytes)}\n" +
                "Débit : ↑ ${Format.rate(p.upBps)}  ↓ ${Format.rate(p.downBps)}"
        }
    }

    private fun confirmReset() {
        AlertDialog.Builder(this)
            .setTitle("Remettre à zéro ?")
            .setMessage("Les volumes par réseau (Wi-Fi, mobile, Ethernet) et de la session seront effacés.")
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Remettre à zéro") { _, _ ->
                TrafficMonitor.reset(this)
                refreshStatus()
            }
            .show()
    }

    private fun showSettings() {
        val pad = dp(16)
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, 0)
        }
        val mapBox = CheckBox(this).apply {
            text = "Afficher la carte du réseau mesh"
            isChecked = Settings.showMap(this@MainActivity)
        }
        box.addView(mapBox)
        box.addView(TextView(this).apply {
            text = "Intervalle de rafraîchissement"
            setPadding(0, dp(12), 0, 0)
        })
        val spin = Spinner(this)
        val labels = Settings.intervalsSec.map { "$it s" }
        spin.adapter = ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, labels)
        spin.setSelection(Settings.intervalsSec.indexOf(Settings.intervalSec(this)))
        box.addView(spin)
        AlertDialog.Builder(this)
            .setTitle("Paramètres")
            .setView(box)
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Enregistrer") { _, _ ->
                Settings.setShowMap(this, mapBox.isChecked)
                Settings.setIntervalSec(this, Settings.intervalsSec[spin.selectedItemPosition])
                refreshStatus()
            }
            .show()
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    companion object {
        const val REQ_VPN = 100
    }
}
