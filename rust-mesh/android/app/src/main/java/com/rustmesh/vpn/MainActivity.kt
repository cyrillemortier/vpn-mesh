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
import android.widget.Button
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
    private val handler = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor()
    private var joining = false
    private val ticker = object : Runnable {
        override fun run() {
            refreshStatus()
            handler.postDelayed(this, 2000)
        }
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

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

        toggle = Button(this).apply { setOnClickListener { onToggle() } }
        root.addView(toggle, LinearLayout.LayoutParams(-1, dp(64)).apply { topMargin = dp(12) })
        joinButton = Button(this).apply {
            text = "Rejoindre un réseau"
            setOnClickListener { showJoinDialog(null) }
        }
        root.addView(joinButton, LinearLayout.LayoutParams(-1, -2))

        root.addView(TextView(this).apply {
            text = "Pairs"
            textSize = 18f
            setTypeface(typeface, Typeface.BOLD)
            setPadding(0, dp(16), 0, dp(4))
        })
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

        peersBox.removeAllViews()
        if (peers == null || n == 0) {
            peersBox.addView(TextView(this).apply {
                text = if (running) "Aucun pair" else "-"
            })
            return
        }
        for (i in 0 until n) {
            val p = peers.getJSONObject(i)
            val hs = if (p.isNull("last_handshake_secs")) "jamais"
            else "il y a ${p.optLong("last_handshake_secs")} s"
            peersBox.addView(TextView(this).apply {
                text = "${p.optString("name")}  ${p.optString("mesh_ip")}\n" +
                    "${p.optString("state")} · handshake $hs"
                setPadding(0, dp(6), 0, dp(6))
                gravity = Gravity.START
            })
        }
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    companion object {
        const val REQ_VPN = 100
    }
}
