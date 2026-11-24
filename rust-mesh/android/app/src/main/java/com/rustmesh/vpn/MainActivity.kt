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
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import java.io.File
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
    private lateinit var scanButton: Button
    private lateinit var inviteButton: Button
    private var dialog: AlertDialog? = null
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
        scanButton = Button(this).apply {
            text = "Scanner un QR code"
            setOnClickListener { scanQr() }
        }
        root.addView(scanButton, LinearLayout.LayoutParams(-1, -2))
        // Visible si le VPN est actif et que le certificat local porte le droit d'inviter.
        inviteButton = Button(this).apply {
            text = "Inviter un appareil"
            visibility = View.GONE
            setOnClickListener { startActivity(Intent(this@MainActivity, InviteActivity::class.java)) }
        }
        root.addView(inviteButton, LinearLayout.LayoutParams(-1, -2))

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

    /**
     * Lien ou invitation reçu : partage de texte, App Link `https://…/j/<code>#ak=…`, ou
     * `rustmesh://join?invite=…` / `?url=…`. Ouvre la boîte « Rejoindre le mesh » (nouvelle intention
     * comprise : onNewIntent, application déjà ouverte).
     */
    private fun handleIntent(i: Intent?) {
        i ?: return
        val input = when (i.action) {
            Intent.ACTION_SEND -> i.getStringExtra(Intent.EXTRA_TEXT)?.let(::extractInput)
            Intent.ACTION_VIEW -> i.data?.let { d ->
                when (d.scheme) {
                    "http", "https" -> d.toString()
                    else -> d.getQueryParameter("url")?.trim() ?: d.getQueryParameter("invite")?.trim()
                }
            }
            else -> null
        }
        i.action = null
        i.data = null
        if (input != null) {
            // après onResume : la fenêtre est prête, et une boîte déjà ouverte est remplacée
            handler.post { showJoinDialog(input) }
        }
    }

    /** Lien d'enrôlement ou invitation `rminv1.…` extrait d'un texte quelconque. */
    private fun extractInput(text: String): String? =
        Regex("https?://[^\\s\"<>]+/j/[^\\s\"<>]+").find(text)?.value
            ?: Regex("rminv1\\.[A-Za-z0-9_=\\-]+").find(text)?.value

    private fun scanQr() {
        val opts = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(this, opts).startScan()
            .addOnSuccessListener { code ->
                val raw = code.rawValue.orEmpty()
                val input = extractInput(raw)
                if (input != null) showJoinDialog(input) else toast("Ce QR code n'est pas un lien rust-mesh")
            }
            .addOnCanceledListener { }
            .addOnFailureListener {
                toast("Scanner indisponible sur cet appareil : scannez le QR code avec l'appareil photo, le lien ouvrira l'application.")
            }
    }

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

    private fun defaultName() = Build.MODEL ?: "android"

    private fun showJoinDialog(prefill: String?) {
        dialog?.dismiss()
        val pad = dp(16)
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, 0)
        }
        val invite = EditText(this).apply {
            hint = "Lien d'enrôlement (https://…) ou invitation (rminv1…)"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            minLines = 2
            prefill?.let { setText(it) }
        }
        val name = EditText(this).apply {
            hint = "Nom de l'appareil"
            setText(defaultName())
            setSingleLine()
        }
        box.addView(invite)
        box.addView(name)
        dialog = AlertDialog.Builder(this)
            .setTitle("Rejoindre le mesh")
            .setView(box)
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Rejoindre") { _, _ ->
                val txt = invite.text.toString().trim()
                val tok = extractInput(txt) ?: txt
                if (!tok.startsWith("rminv1.") && !tok.startsWith("https://") && !tok.startsWith("http://")) {
                    toast("Lien invalide (https://…/j/… ou rminv1.…)")
                } else {
                    startJoin(tok, name.text.toString().trim().ifEmpty { defaultName() })
                }
            }
            .show()
    }

    private fun stateDirFile() = File(MeshVpnService.stateDir(this))

    private fun isMember() = File(stateDirFile(), "cert.toml").exists()

    /** Nom du mesh actuel : statut si le moteur tourne, sinon `name` de mesh.toml. */
    private fun currentMeshName(): String {
        MeshBridge.parse(MeshBridge.nativeStatus()).optString("mesh_name").takeIf { it.isNotEmpty() }?.let { return it }
        return runCatching {
            Regex("(?m)^name\\s*=\\s*\"([^\"]*)\"").find(File(stateDirFile(), "mesh.toml").readText())?.groupValues?.get(1)
        }.getOrNull() ?: "mesh actuel"
    }

    private fun startJoin(input: String, name: String) {
        if (joining) return
        if (isMember()) {
            val mesh = currentMeshName()
            dialog = AlertDialog.Builder(this)
                .setTitle("Changer de mesh ?")
                .setMessage("Quitter « $mesh » et rejoindre le nouveau mesh ? Le VPN sera arrêté ; l'ancienne configuration est sauvegardée.")
                .setNegativeButton("Annuler", null)
                .setPositiveButton("Quitter et rejoindre") { _, _ -> join(input, name, leave = true) }
                .show()
        } else {
            join(input, name, leave = false)
        }
    }

    private fun join(input: String, name: String, leave: Boolean) {
        if (joining) return
        if (!leave && MeshVpnService.running) {
            toast("Déconnectez le VPN avant de rejoindre un réseau")
            return
        }
        joining = true
        joinButton.isEnabled = false
        scanButton.isEnabled = false
        toast("Connexion au réseau…")
        val dir = MeshVpnService.stateDir(this)
        io.execute {
            var backup: File? = null
            if (leave) {
                if (MeshVpnService.running) {
                    runOnUiThread { disconnect() }
                    var n = 0
                    while (MeshVpnService.running && n++ < 60) Thread.sleep(100)
                }
                backup = backupAndLeave()
            }
            val res = MeshBridge.parse(
                if (input.startsWith("http://") || input.startsWith("https://")) {
                    MeshBridge.nativeJoinUrl(dir, input, name)
                } else {
                    MeshBridge.nativeJoinInvite(dir, input, name)
                }
            )
            if (!res.optBoolean("ok") && backup != null) restoreBackup(backup)
            runOnUiThread {
                joining = false
                joinButton.isEnabled = true
                scanButton.isEnabled = true
                if (res.optBoolean("ok")) {
                    toast("Réseau rejoint : ${res.optString("meshName")} (${res.optString("meshIp")})")
                } else {
                    toast("Échec : ${res.optString("error", "erreur inconnue")}" +
                        if (backup != null) " (ancienne configuration restaurée)" else "")
                }
                refreshStatus()
            }
        }
    }

    private val leaveFiles = listOf("cert.toml", "mesh.toml", "node.toml")

    /** Sauvegarde puis retire cert/mesh/node.toml (identity.key et wireguard.key sont conservées). */
    private fun backupAndLeave(): File {
        val dir = stateDirFile()
        val bk = File(dir, "backup-" + System.currentTimeMillis()).apply { mkdirs() }
        for (f in leaveFiles) {
            val src = File(dir, f)
            if (src.exists()) {
                src.copyTo(File(bk, f), overwrite = true)
                src.delete()
            }
        }
        return bk
    }

    private fun restoreBackup(bk: File) {
        val dir = stateDirFile()
        for (f in leaveFiles) {
            val src = File(bk, f)
            if (src.exists()) src.copyTo(File(dir, f), overwrite = true)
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
        var n = 0
        var off = 0
        for (i in 0 until (peers?.length() ?: 0)) {
            if (peers?.optJSONObject(i)?.optBoolean("offline", false) == true) off++ else n++
        }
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
            if (off > 0) sb.append(" (+ $off hors ligne)")
        } else {
            sb.append(if (running) "Démarrage…" else "VPN arrêté")
        }
        MeshVpnService.lastError?.takeIf { !running }?.let { sb.append("\nErreur : $it") }
        detailView.text = sb.toString()
        toggle.text = if (running) "Déconnecter" else "Connecter"
        joinButton.visibility = if (running) View.GONE else View.VISIBLE
        scanButton.visibility = if (running) View.GONE else View.VISIBLE
        inviteButton.visibility = if (running && st.optBoolean("can_invite")) View.VISIBLE else View.GONE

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
        for (p in snap.peers.sortedBy { it.offline }) peersBox.addView(peerView(p, snap.peerHistory[p.nodeId].orEmpty()))
    }

    private fun peerView(p: PeerSample, hist: List<RatePoint>): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(8), 0, dp(8))
            alpha = if (p.offline) 0.45f else 1f
        }
        val hs = p.handshakeSecs?.let { "handshake il y a ${Format.age(it)}" } ?: "pas de handshake"
        val rtt = p.rttMs?.let { "RTT $it ms" } ?: "RTT -"
        box.addView(TextView(this).apply {
            text = "${p.name}  ${p.meshIp}" + if (p.offline) "  (hors ligne)" else ""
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
        val snap = TrafficMonitor.snapshot(this)
        val id = mapView.selectedId ?: snap.selfId
        val me = snap.selfId
        fun label(nid: String): String {
            if (nid == me) return if (snap.nodeName.isEmpty()) "moi" else "${snap.nodeName} (moi)"
            val p = snap.peers.firstOrNull { it.nodeId == nid } ?: return nid.take(8)
            return p.name + if (p.meshIp.isNotEmpty()) " (${p.meshIp})" else ""
        }
        if (id.isEmpty()) {
            mapDetail.text = "Touchez un nœud pour voir ses liens."
            return
        }
        val sb = StringBuilder()
        val peer = snap.peers.firstOrNull { it.nodeId == id }
        sb.append(label(id)).append('\n')
        if (peer != null) {
            sb.append("Endpoint : ${peer.endpoint ?: "-"} · ${peer.path.label}\n")
        } else if (id == me) {
            sb.append("Ce nœud · ${snap.meshName}\n")
        }
        val links = snap.edges.filter { it.touches(id) }
        if (links.isEmpty()) {
            sb.append("Relié à : aucun lien connu")
        } else {
            sb.append("Relié à :")
            for (e in links.sortedBy { label(it.other(id)) }) {
                val o = e.other(id)
                val path = when (e.path) { "lan" -> "LAN"; "internet" -> "Internet"; "relay" -> "Relais"; else -> "chemin inconnu" }
                sb.append("\n• ${label(o)} · $path")
                e.rttMs?.let { sb.append(" · $it ms") }
                if (e.local && (id == me || o == me)) {
                    val pr = snap.peers.firstOrNull { it.nodeId == (if (id == me) o else id) }
                    if (pr != null) sb.append(" · ↑ ${Format.rate(pr.upBps)} ↓ ${Format.rate(pr.downBps)}")
                } else if (!e.local) {
                    sb.append(" · annoncé")
                }
            }
        }
        mapDetail.text = sb.toString()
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
