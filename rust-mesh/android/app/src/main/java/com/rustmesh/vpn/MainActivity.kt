package com.rustmesh.vpn

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast

/** UI minimale en vues classiques (sans Compose). */
class MainActivity : Activity() {
    private lateinit var nameField: EditText
    private lateinit var tokenField: EditText
    private lateinit var requestView: TextView
    private lateinit var statusView: TextView
    private val handler = Handler(Looper.getMainLooper())
    private val ticker = object : Runnable {
        override fun run() {
            refreshStatus()
            handler.postDelayed(this, 2000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pad = (16 * resources.displayMetrics.density).toInt()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
        }
        fun button(label: String, action: () -> Unit) = Button(this).apply {
            text = label
            setOnClickListener { action() }
            root.addView(this)
        }

        nameField = EditText(this).apply {
            hint = "Nom de l'appareil"
            setText(Build.MODEL ?: "android")
            setSingleLine()
        }
        root.addView(nameField)
        button("Générer demande") { generateRequest() }
        requestView = TextView(this).apply { setTextIsSelectable(true) }
        root.addView(requestView)

        tokenField = EditText(this).apply {
            hint = "Coller le token rmadmit1…"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        }
        root.addView(tokenField)
        button("Rejoindre") { join() }
        button("Connecter") { connect() }
        button("Déconnecter") { disconnect() }

        statusView = TextView(this)
        root.addView(statusView)
        setContentView(ScrollView(this).apply { addView(root) })

        if (Build.VERSION.SDK_INT >= 33) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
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

    private fun generateRequest() {
        val name = nameField.text.toString().trim().ifEmpty { "android" }
        val token = MeshBridge.nativeRequest(MeshVpnService.stateDir(this), name)
        requestView.text = token
        if (token.startsWith("ERROR")) return
        val cm = getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData.newPlainText("rmjoin1", token))
        toast("Demande copiée")
        startActivity(
            Intent.createChooser(
                Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    putExtra(Intent.EXTRA_TEXT, token)
                },
                "Envoyer la demande"
            )
        )
    }

    private fun join() {
        val res = MeshBridge.parse(
            MeshBridge.nativeJoin(MeshVpnService.stateDir(this), tokenField.text.toString().trim())
        )
        if (res.optBoolean("ok")) {
            toast("Mesh rejoint : ${res.optString("meshName")} (${res.optString("meshIp")})")
        } else {
            toast("Échec : ${res.optString("error", "erreur inconnue")}")
        }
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
    }

    private fun disconnect() {
        startService(Intent(this, MeshVpnService::class.java).setAction(MeshVpnService.ACTION_STOP))
    }

    private fun refreshStatus() {
        val st = MeshBridge.parse(MeshBridge.nativeStatus())
        val sb = StringBuilder()
        sb.append(if (MeshVpnService.running) "Connecté" else "Déconnecté").append('\n')
        MeshVpnService.lastError?.let { sb.append("Erreur : ").append(it).append('\n') }
        if (st.has("mesh_name")) {
            sb.append("Mesh : ${st.optString("mesh_name")}  IP : ${st.optString("mesh_ip")}\n")
            val peers = st.optJSONArray("peers")
            if (peers != null) {
                for (i in 0 until peers.length()) {
                    val p = peers.getJSONObject(i)
                    sb.append("- ${p.optString("name")} ${p.optString("mesh_ip")} " +
                        "[${p.optString("state")}] " +
                        "tx ${p.optLong("tx_bytes")} rx ${p.optLong("rx_bytes")}\n")
                }
            }
        }
        statusView.text = sb.toString()
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    companion object {
        const val REQ_VPN = 100
    }
}
