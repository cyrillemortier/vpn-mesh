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
import com.google.android.gms.common.moduleinstall.ModuleInstall
import com.google.android.gms.common.moduleinstall.ModuleInstallRequest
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
    private lateinit var createButton: Button
    private lateinit var networkButton: Button
    private lateinit var filesButton: Button
    private var dialog: AlertDialog? = null
    private lateinit var bleButton: Button
    private var bleScanner: BlePairing.Scanner? = null
    private lateinit var peersBox: LinearLayout
    private lateinit var searchInput: EditText
    private lateinit var countBadge: TextView
    private var searchQuery: String = ""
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
        bleButton = Button(this).apply {
            text = "Rejoindre par Bluetooth"
            setOnClickListener { bleJoin() }
        }
        root.addView(bleButton, LinearLayout.LayoutParams(-1, -2))
        // Créer son propre réseau (Contrats v27) : cet appareil en devient l'autorité (un seul votant).
        createButton = Button(this).apply {
            text = "Créer un réseau"
            setOnClickListener { startCreate() }
        }
        root.addView(createButton, LinearLayout.LayoutParams(-1, -2))
        // « Ce réseau » : réglages, visibles seulement sur l'autorité du réseau.
        networkButton = Button(this).apply {
            text = "Ce réseau"
            visibility = View.GONE
            setOnClickListener { showNetworkSettings() }
        }
        root.addView(networkButton, LinearLayout.LayoutParams(-1, -2))
        // Fichiers des autres appareils (Contrats v28) : pairs qui annoncent la capacité `files`.
        filesButton = Button(this).apply {
            text = "Fichiers"
            setOnClickListener { startActivity(Intent(this@MainActivity, FilesActivity::class.java)) }
        }
        root.addView(filesButton, LinearLayout.LayoutParams(-1, -2))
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

        root.addView(heading("Machines"))
        searchInput = EditText(this).apply {
            hint = "Rechercher par nom, IP, tag, rôle…"
            setSingleLine()
            textSize = 14f
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = GradientDrawable().apply {
                cornerRadius = dp(8).toFloat()
                setStroke(dp(1), Color.parseColor("#D9DDE3"))
            }
            addTextChangedListener(object : android.text.TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                    searchQuery = s?.toString()?.trim()?.lowercase().orEmpty()
                    refreshStatus()
                }
                override fun afterTextChanged(s: android.text.Editable?) {}
            })
        }
        root.addView(searchInput, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(4); bottomMargin = dp(8) })
        countBadge = TextView(this).apply {
            text = "0 machines"
            textSize = 12f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(Color.parseColor("#444341"))
            setPadding(dp(10), dp(4), dp(10), dp(4))
            background = GradientDrawable().apply {
                cornerRadius = dp(999).toFloat()
                setColor(Color.parseColor("#EBE9E6"))
            }
        }
        root.addView(countBadge, LinearLayout.LayoutParams(-2, -2).apply { bottomMargin = dp(8) })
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

    /**
     * Scanner Google (Play Services) : le module se télécharge au premier usage. S'il manque, on demande son
     * installation (ModuleInstall) puis on relance le scan, au lieu d'échouer avec « Scanner indisponible ».
     */
    private fun scanQr() {
        val opts = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).enableAutoZoom().build()
        val scanner = GmsBarcodeScanning.getClient(this, opts)
        val installer = ModuleInstall.getClient(this)
        installer.areModulesAvailable(scanner)
            .addOnSuccessListener { r ->
                if (r.areModulesAvailable()) startScan(scanner)
                else {
                    toast("Installation du scanner de QR code (Google Play Services)…")
                    installer.installModules(ModuleInstallRequest.newBuilder().addApi(scanner).build())
                        .addOnSuccessListener { startScan(scanner) }
                        .addOnFailureListener { scanUnavailable(it) }
                }
            }
            .addOnFailureListener { scanUnavailable(it) }
    }

    private fun startScan(scanner: com.google.mlkit.vision.codescanner.GmsBarcodeScanner) {
        scanner.startScan()
            .addOnSuccessListener { code ->
                val raw = code.rawValue.orEmpty()
                val input = extractInput(raw)
                if (input != null) showJoinDialog(input) else toast("Ce QR code n'est pas un lien rust-mesh")
            }
            .addOnCanceledListener { }
            .addOnFailureListener { scanUnavailable(it) }
    }

    private fun scanUnavailable(e: Exception) {
        android.util.Log.w("rust-mesh", "scanner QR indisponible", e)
        AlertDialog.Builder(this)
            .setTitle("Scanner indisponible")
            .setMessage("Le scanner de Google Play Services n'a pas pu démarrer (${e.message ?: e.javaClass.simpleName}).\n\n" +
                "Autres moyens : scannez le QR avec l'appareil photo ou Google Lens (le lien ouvre l'application), " +
                "utilisez « Rejoindre par Bluetooth », ou collez le lien dans « Rejoindre le mesh ».")
            .setPositiveButton("OK", null)
            .show()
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
        bleScanner?.cancel()
        io.shutdown()
        super.onDestroy()
    }

    private fun defaultName() = Build.MODEL ?: "android"

    /** Appairage Bluetooth (contrats v19) : cherche un appareil qui invite à proximité et lit son lien. */
    private fun bleJoin() {
        if (bleScanner != null) return
        if (!BlePairing.ensurePermissions(this, REQ_BLE)) return
        bleButton.isEnabled = false
        bleButton.text = "Recherche Bluetooth…"
        val sc = BlePairing.Scanner(this, onLink = { link ->
            bleDone()
            showJoinDialog(link, BlePairing.checkCode(link))
        }, onError = { err ->
            bleDone()
            toast(err)
        })
        bleScanner = sc
        sc.start()
    }

    private fun bleDone() {
        bleScanner = null
        bleButton.isEnabled = true
        bleButton.text = "Rejoindre par Bluetooth"
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_BLE) return
        if (grantResults.isNotEmpty() && grantResults.all { it == android.content.pm.PackageManager.PERMISSION_GRANTED }) {
            bleJoin()
        } else {
            toast("Autorisation Bluetooth refusée : rejoignez par QR code ou par lien")
        }
    }

    private fun showJoinDialog(prefill: String?, check: String? = null) {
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
            .apply { if (check != null) setMessage("Reçu par Bluetooth. Code de vérification : $check\nIl doit être identique sur l'appareil qui invite ; sinon, annulez.") }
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
        val isUrl = input.startsWith("http://") || input.startsWith("https://")
        var promptDialog: AlertDialog? = null
        var promptedCode = ""
        val promptPoller = object : Runnable {
            override fun run() {
                if (!joining) return
                val p = MeshBridge.parse(MeshBridge.nativeJoinPrompt())
                if (p.optBoolean("pending")) {
                    val userCode = p.strOrEmpty("userCode")
                    val uri = p.strOrEmpty("verificationUriComplete").ifEmpty { p.strOrEmpty("verificationUri") }
                    if (userCode.isNotEmpty() && userCode != promptedCode) {
                        promptedCode = userCode
                        promptDialog?.dismiss()
                        promptDialog = AlertDialog.Builder(this@MainActivity)
                            .setTitle("Connexion Keycloak requise")
                            .setMessage(
                                "Ce lien exige une authentification.\n\n" +
                                    "Code de vérification : $userCode\n\n" +
                                    "Ouvrez la page de connexion dans le navigateur, identifiez-vous, puis revenez dans l'application."
                            )
                            .setCancelable(false)
                            .setPositiveButton("Ouvrir la page de connexion", null)
                            .setNegativeButton("Annuler") { _, _ ->
                                MeshBridge.nativeJoinCancel()
                            }
                            .create()
                            .also { dlg ->
                                dlg.setOnShowListener {
                                    dlg.getButton(AlertDialog.BUTTON_POSITIVE)?.setOnClickListener {
                                        if (uri.isNotEmpty()) {
                                            runCatching {
                                                startActivity(Intent(Intent.ACTION_VIEW, android.net.Uri.parse(uri)))
                                            }.onFailure {
                                                toast("Impossible d'ouvrir : $uri")
                                            }
                                        }
                                    }
                                }
                                dlg.show()
                            }
                    }
                }
                if (joining) handler.postDelayed(this, 400L)
            }
        }
        if (isUrl) handler.postDelayed(promptPoller, 400L)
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
                if (isUrl) {
                    MeshBridge.nativeJoinUrl(dir, input, name)
                } else {
                    MeshBridge.nativeJoinInvite(dir, input, name)
                }
            )
            if (!res.optBoolean("ok") && backup != null) restoreBackup(backup)
            runOnUiThread {
                handler.removeCallbacks(promptPoller)
                promptDialog?.dismiss()
                promptDialog = null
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

    /** État propre à l'autorité d'un réseau créé ici (Contrats v27) : mis de côté avec le reste pour qu'un nouveau réseau reparte de zéro. */
    private val leaveAuthorityFiles = listOf("revocations.toml", "context.toml", "authority_cert.toml")

    /**
     * Sauvegarde puis retire cert/mesh/node.toml (identity.key et wireguard.key sont conservées). Pour l'autorité d'un réseau créé
     * ici, le dossier `authority/` (membres, codes) et la liste de révocation sont aussi déplacés dans la sauvegarde : rien n'est perdu.
     */
    private fun backupAndLeave(): File {
        val dir = stateDirFile()
        val bk = File(dir, "backup-" + System.currentTimeMillis()).apply { mkdirs() }
        for (f in leaveFiles + leaveAuthorityFiles) {
            val src = File(dir, f)
            if (src.exists()) {
                src.copyTo(File(bk, f), overwrite = true)
                src.delete()
            }
        }
        File(dir, "authority").takeIf { it.isDirectory }?.let { a ->
            a.copyRecursively(File(bk, "authority"), overwrite = true)
            a.deleteRecursively()
        }
        return bk
    }

    private fun restoreBackup(bk: File) {
        val dir = stateDirFile()
        for (f in leaveFiles + leaveAuthorityFiles) {
            val src = File(bk, f)
            if (src.exists()) src.copyTo(File(dir, f), overwrite = true)
        }
        File(bk, "authority").takeIf { it.isDirectory }?.let { it.copyRecursively(File(dir, "authority"), overwrite = true) }
    }

    private fun isAuthority() = isMember() &&
        MeshBridge.parse(MeshBridge.nativeIdentity(MeshVpnService.stateDir(this))).optBoolean("isAuthority")

    /** « Créer un réseau » : confirmation si l'appareil est déjà membre (comme « Quitter et rejoindre »). */
    private fun startCreate() {
        if (joining) return
        if (isMember()) {
            val mesh = currentMeshName()
            val auth = isAuthority()
            dialog?.dismiss()
            dialog = AlertDialog.Builder(this)
                .setTitle("Créer un nouveau réseau ?")
                .setMessage(
                    "Quitter « $mesh » et créer un nouveau réseau ? Le VPN sera arrêté ; l'ancienne configuration est sauvegardée." +
                        if (auth) "\n\nCe téléphone est l'AUTORITÉ de « $mesh » : les appareils de ce réseau continueront de fonctionner, " +
                            "mais vous n'en serez plus l'administrateur ici." else ""
                )
                .setNegativeButton("Annuler", null)
                .setPositiveButton("Continuer") { _, _ -> showCreateDialog(leave = true) }
                .show()
        } else {
            showCreateDialog(leave = false)
        }
    }

    private fun showCreateDialog(leave: Boolean) {
        dialog?.dismiss()
        val pad = dp(16)
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, 0)
        }
        val meshName = EditText(this).apply {
            hint = "Nom du réseau"
            setText("maison")
            setSingleLine()
        }
        val devName = EditText(this).apply {
            hint = "Nom de cet appareil"
            setText(defaultName())
            setSingleLine()
        }
        val range = EditText(this).apply {
            hint = "Plage d'adresses (vide = tirée au hasard)"
            setSingleLine()
        }
        box.addView(meshName)
        box.addView(devName)
        box.addView(range)
        box.addView(TextView(this).apply {
            text = "Ce téléphone devient l'autorité du réseau (un seul votant) : il admet et révoque les appareils. " +
                "La clé d'autorité reste SUR CE TÉLÉPHONE et n'est pas exportable : perdre ce téléphone, c'est perdre " +
                "l'administration du réseau (les appareils déjà admis continuent de fonctionner). " +
                "Plus tard : parts de secours (FROST).\n" +
                "La plage est un /16 de 10.64.0.0/10, tiré au hasard."
            textSize = 12f
            setPadding(0, dp(8), 0, 0)
        })
        dialog = AlertDialog.Builder(this)
            .setTitle("Créer un réseau")
            .setView(ScrollView(this).apply { addView(box) })
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Créer") { _, _ ->
                createMesh(
                    meshName.text.toString().trim().ifEmpty { "maison" },
                    devName.text.toString().trim().ifEmpty { defaultName() },
                    range.text.toString().trim(),
                    leave,
                )
            }
            .show()
    }

    private fun createMesh(meshName: String, device: String, range: String, leave: Boolean) {
        if (joining) return
        if (!leave && MeshVpnService.running) {
            toast("Déconnectez le VPN avant de créer un réseau")
            return
        }
        joining = true
        joinButton.isEnabled = false
        createButton.isEnabled = false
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
            val res = MeshBridge.parse(MeshBridge.nativeMeshAdmin(dir, "create", meshName, device, range))
            if (!res.optBoolean("ok") && backup != null) restoreBackup(backup)
            runOnUiThread {
                joining = false
                joinButton.isEnabled = true
                createButton.isEnabled = true
                if (res.optBoolean("ok")) {
                    toast("Réseau créé : ${res.optString("meshName")} (${res.optString("cidr")}). Connectez le VPN puis invitez vos appareils.")
                } else {
                    toast("Échec : ${res.optString("error", "erreur inconnue")}" + if (backup != null) " (ancienne configuration restaurée)" else "")
                }
                refreshStatus()
            }
        }
    }

    /** « Ce réseau » (autorité seulement) : nom, plage, membres, rôles par défaut des invités, droits et révocation. */
    private fun showNetworkSettings() {
        val dir = MeshVpnService.stateDir(this)
        val info = MeshBridge.parse(MeshBridge.nativeMeshAdmin(dir, "info", "", "", ""))
        if (!info.optBoolean("ok")) {
            toast("Réglages indisponibles : ${info.optString("error")}")
            return
        }
        dialog?.dismiss()
        val pad = dp(16)
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, 0)
        }
        val members = info.optJSONArray("members")
        val count = (0 until (members?.length() ?: 0)).count { !members!!.getJSONObject(it).optBoolean("revoked") }
        box.addView(TextView(this).apply {
            text = "Réseau : ${info.optString("meshName")}\nPlage : ${info.optString("cidr")}\nMembres : $count"
            textSize = 16f
        })
        box.addView(TextView(this).apply {
            text = "Le nom et la plage sont fixés à la création."
            textSize = 12f
        })
        val defaults = info.optJSONArray("defaultRoles")
        val canInviteByDefault = (0 until (defaults?.length() ?: 0)).any { defaults!!.getString(it) == "invite" }
        val inviteDefault = CheckBox(this).apply {
            text = "Les appareils invités peuvent eux-mêmes inviter"
            isChecked = canInviteByDefault
        }
        box.addView(inviteDefault)
        box.addView(heading("Membres"))
        for (i in 0 until (members?.length() ?: 0)) {
            val m = members!!.getJSONObject(i)
            val roles = m.optJSONArray("roles")
            val rl = (0 until (roles?.length() ?: 0)).map { roles!!.getString(it) }
            val revoked = m.optBoolean("revoked")
            val self = m.optBoolean("self")
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(6), 0, dp(6))
                alpha = if (revoked) 0.45f else 1f
            }
            row.addView(TextView(this).apply {
                text = "${m.optString("name")}  ${m.optString("meshIp")}" +
                    (if (self) "  (ce téléphone)" else "") + (if (revoked) "  (révoqué)" else "") + "\n" + rl.joinToString(", ")
            })
            if (!self && !revoked) {
                val btns = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
                fun roleButton(role: String, label: String) {
                    val has = rl.contains(role)
                    btns.addView(Button(this).apply {
                        text = if (has) "Retirer $label" else "Accorder $label"
                        textSize = 11f
                        setOnClickListener {
                            val r = MeshBridge.parse(MeshBridge.nativeMeshAdmin(dir, "grant", m.optString("name"), role, if (has) "0" else "1"))
                            toast(if (r.optBoolean("ok")) "$label ${if (has) "retiré" else "accordé"} à ${m.optString("name")} (pris en compte à son prochain démarrage du VPN)"
                                else "Échec : ${r.optString("error")}")
                            showNetworkSettings()
                        }
                    }, LinearLayout.LayoutParams(0, -2, 1f))
                }
                roleButton("invite", "inviter")
                roleButton("exit", "sortie")
                btns.addView(Button(this).apply {
                    text = "Révoquer"
                    textSize = 11f
                    setOnClickListener { confirmRevoke(m.optString("name")) }
                }, LinearLayout.LayoutParams(0, -2, 1f))
                row.addView(btns)
            }
            box.addView(row)
        }
        box.addView(TextView(this).apply {
            text = "La clé d'autorité est sur ce téléphone : le perdre, c'est perdre l'administration du réseau (les membres continuent de " +
                "fonctionner). Pas d'export de clé dans cette version ; plus tard : parts de secours (FROST)."
            textSize = 12f
            setPadding(0, dp(12), 0, 0)
        })
        dialog = AlertDialog.Builder(this)
            .setTitle("Ce réseau")
            .setView(ScrollView(this).apply { addView(box) })
            .setNegativeButton("Fermer", null)
            .setPositiveButton("Enregistrer") { _, _ ->
                if (inviteDefault.isChecked != canInviteByDefault) {
                    val r = MeshBridge.parse(MeshBridge.nativeMeshAdmin(dir, "default_roles", if (inviteDefault.isChecked) "member,invite" else "member", "", ""))
                    toast(if (r.optBoolean("ok")) "Rôles par défaut enregistrés" else "Échec : ${r.optString("error")}")
                }
            }
            .show()
    }

    private fun confirmRevoke(name: String) {
        dialog?.dismiss()
        dialog = AlertDialog.Builder(this)
            .setTitle("Révoquer $name ?")
            .setMessage("L'appareil ne pourra plus rejoindre le réseau (irréversible).")
            .setNegativeButton("Annuler") { _, _ -> showNetworkSettings() }
            .setPositiveButton("Révoquer") { _, _ ->
                val r = MeshBridge.parse(MeshBridge.nativeMeshAdmin(MeshVpnService.stateDir(this), "revoke", name, "", ""))
                toast(if (r.optBoolean("ok")) "$name révoqué" else "Échec : ${r.optString("error")}")
                showNetworkSettings()
            }
            .show()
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
            st.optString("mesh_ip6", "").takeIf { it.isNotEmpty() && it != "null" }?.let { sb.append("IPv6 : $it\n") }
            sb.append("Pairs : $n")
            if (off > 0) sb.append(" (+ $off hors ligne)")
            exitLabel(st)?.let { sb.append("\nSortie : $it") }
            st.strOrEmpty("nat_type").takeIf { it.isNotEmpty() && it != "inconnu" }?.let { sb.append("\nNAT : $it") }
            val pubEps = st.optJSONArray("public_endpoints")
            if (pubEps != null && pubEps.length() > 0) {
                val eps = (0 until pubEps.length()).mapNotNull { pubEps.optString(it).takeIf(String::isNotEmpty) }
                if (eps.isNotEmpty()) sb.append("\nEndpoints publics : ${eps.joinToString(", ")}")
            }
        } else {
            sb.append(if (running) "Démarrage…" else "VPN arrêté")
        }
        MeshVpnService.lastError?.takeIf { !running }?.let { sb.append("\nErreur : $it") }
        detailView.text = sb.toString()
        toggle.text = if (running) "Déconnecter" else "Connecter"
        joinButton.visibility = if (running) View.GONE else View.VISIBLE
        scanButton.visibility = if (running) View.GONE else View.VISIBLE
        bleButton.visibility = if (running) View.GONE else View.VISIBLE
        createButton.visibility = if (running) View.GONE else View.VISIBLE
        networkButton.visibility = if (isAuthority()) View.VISIBLE else View.GONE
        inviteButton.visibility = if (running && st.optBoolean("can_invite")) View.VISIBLE else View.GONE
        filesButton.visibility = if (running) View.VISIBLE else View.GONE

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
            countBadge.text = "0 machines"
            peersBox.addView(TextView(this).apply {
                text = if (running) "Aucun pair" else "-"
            })
            return
        }
        val filtered = snap.peers.sortedBy { it.offline }.filter { p ->
            if (searchQuery.isEmpty()) true
            else {
                val hay = (listOf(p.name, p.meshIp, p.meshIp6, p.owner.orEmpty(), p.endpoint.orEmpty(), p.path.label) +
                    p.roles + p.routes + p.capabilities).joinToString(" ").lowercase()
                hay.contains(searchQuery)
            }
        }
        countBadge.text = "${filtered.size} machine" + if (filtered.size > 1) "s" else ""
        for (p in filtered) peersBox.addView(peerView(p, snap.peerHistory[p.nodeId].orEmpty()))
    }

    private fun makeBadge(label: String, bgHex: String, fgHex: String, pill: Boolean = false): TextView = TextView(this).apply {
        text = label
        textSize = 11f
        setTypeface(typeface, Typeface.BOLD)
        setTextColor(Color.parseColor(fgHex))
        setPadding(dp(8), dp(2), dp(8), dp(2))
        background = GradientDrawable().apply {
            cornerRadius = dp(if (pill) 999 else 5).toFloat()
            setColor(Color.parseColor(bgHex))
        }
    }

    private fun copyToClipboard(label: String, value: String) {
        val cm = getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
        cm.setPrimaryClip(android.content.ClipData.newPlainText(label, value))
        Toast.makeText(this, "$label copié : $value", Toast.LENGTH_SHORT).show()
    }

    private fun peerView(p: PeerSample, hist: List<RatePoint>): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(12), dp(12), dp(12), dp(12))
            alpha = if (p.offline) 0.5f else 1f
            background = GradientDrawable().apply {
                cornerRadius = dp(10).toFloat()
                setStroke(dp(1), Color.parseColor("#E5E3E0"))
            }
        }
        // En-tête style Tailscale : point vert/gris + nom à gauche, IP mesh (cliquable pour copier) à droite
        val topRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val online = !p.offline && p.state == "connected"
        val dot = View(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.parseColor(if (online) "#15B077" else "#C6C4C2"))
            }
        }
        topRow.addView(dot, LinearLayout.LayoutParams(dp(9), dp(9)).apply { rightMargin = dp(8) })
        topRow.addView(TextView(this).apply {
            text = p.name + if (p.offline) " (hors ligne)" else ""
            textSize = 16f
            setTypeface(typeface, Typeface.BOLD)
        }, LinearLayout.LayoutParams(0, -2, 1f))
        topRow.addView(TextView(this).apply {
            text = "${p.meshIp} ▾"
            textSize = 14f
            typeface = Typeface.MONOSPACE
            setPadding(dp(6), dp(2), dp(6), dp(2))
            setOnClickListener {
                val items = ArrayList<Pair<String, String>>()
                if (p.meshIp.isNotEmpty()) items.add("IPv4 : ${p.meshIp}" to p.meshIp)
                if (p.meshIp6.isNotEmpty()) items.add("IPv6 ULA : ${p.meshIp6}" to p.meshIp6)
                if (!p.endpoint.isNullOrEmpty()) items.add("Endpoint : ${p.endpoint}" to p.endpoint)
                if (p.routes.isNotEmpty()) items.add("Subnets : ${p.routes.joinToString(", ")}" to p.routes.joinToString(", "))
                AlertDialog.Builder(this@MainActivity)
                    .setTitle("Adresses de ${p.name}")
                    .setItems(items.map { it.first }.toTypedArray()) { _, which ->
                        copyToClipboard(p.name, items[which].second)
                    }
                    .show()
            }
        })
        box.addView(topRow)

        // Sous-titre propriétaire + chemin (Direct IPv6 / LAN / Relais) + RTT
        val isV6 = p.endpoint?.startsWith("[") == true
        val pathLabel = when {
            isV6 && p.path == PathKind.DIRECT -> "Direct IPv6"
            else -> p.path.label
        }
        val hs = p.handshakeSecs?.let { "il y a ${Format.age(it)}" } ?: "pas de handshake"
        val rtt = p.rttMs?.let { "$it ms" } ?: "-"
        val ownerPrefix = p.owner?.let { "$it · " } ?: ""
        box.addView(TextView(this).apply {
            text = "$ownerPrefix$pathLabel · $rtt · $hs"
            textSize = 12.5f
            setTextColor(Color.parseColor("#6F6D6A"))
            setPadding(dp(17), dp(2), 0, dp(4))
        })

        // Badges style Tailscale : tags, Subnets, Exit Node, Authority, DNS, SSH, Files
        val badgesRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(17), dp(2), 0, dp(6))
        }
        fun addBadge(tv: TextView) {
            badgesRow.addView(tv, LinearLayout.LayoutParams(-2, -2).apply { rightMargin = dp(5) })
        }
        for (tg in p.roles.filter { it.startsWith("tag:") }) {
            addBadge(makeBadge(tg, "#EBE9E6", "#1F1E1D", pill = true))
        }
        if (p.routes.isNotEmpty()) {
            addBadge(makeBadge("Subnets (${p.routes.joinToString(", ")})", "#DDE8FF", "#1D4ED8"))
        }
        if (p.roles.contains("exit")) {
            addBadge(makeBadge("Exit Node", "#DDE8FF", "#1D4ED8"))
        }
        if (p.roles.contains("authority")) {
            addBadge(makeBadge("Authority", "#F3E8FF", "#6B21A8"))
        }
        if (p.roles.contains("dns")) {
            addBadge(makeBadge("DNS", "#F3E8FF", "#6B21A8"))
        }
        if (p.capabilities.contains("ssh") || p.sshPort != null) {
            addBadge(makeBadge("SSH", "#DCFCE7", "#15803D"))
        }
        if (p.capabilities.contains("files")) {
            addBadge(makeBadge("Files", "#DCFCE7", "#15803D"))
        }
        if (badgesRow.childCount > 0) {
            box.addView( android.widget.HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(badgesRow)
            })
        }

        box.addView(TextView(this).apply {
            text = "↓ ${Format.bytes(p.rxBytes)} (${Format.rate(p.downBps)})   ↑ ${Format.bytes(p.txBytes)} (${Format.rate(p.upBps)})"
            textSize = 12f
            setTextColor(Color.parseColor("#6F6D6A"))
            setPadding(dp(17), 0, 0, dp(4))
        })
        box.addView(Sparkline(this).also { it.setData(hist) }, LinearLayout.LayoutParams(-1, dp(32)))
        p.sshPort?.let { port ->
            val cmd = "ssh " + (if (port != 22) "-p $port " else "") + "utilisateur@${p.meshIp}"
            box.addView(Button(this).apply {
                text = "Copier : $cmd"
                textSize = 12f
                setOnClickListener { copyToClipboard("SSH", cmd) }
            })
        }
        p.screenUrl?.let { url ->
            box.addView(Button(this).apply {
                text = "Ouvrir l'écran ($url)"
                textSize = 12f
                setOnClickListener {
                    try {
                        startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)))
                    } catch (e: android.content.ActivityNotFoundException) {
                        val kind = if (url.startsWith("rdp")) "RDP (par exemple Microsoft Remote Desktop)" else "VNC (par exemple bVNC ou RealVNC Viewer)"
                        Toast.makeText(this@MainActivity, "Aucune application ne sait ouvrir $url : installez un client $kind", Toast.LENGTH_LONG).show()
                    }
                }
            })
        }
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(box, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })
        }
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
            sb.append("Ce nœud · ${snap.meshName} · contexte v${snap.ctxVersion}\n")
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

    /** « paris (auto) » ou « paris (injoignable : trafic direct) » ; null sans sortie choisie. */
    private fun exitLabel(st: org.json.JSONObject): String? {
        val wanted = st.strOrEmpty("exit_selected").isNotEmpty() || st.optBoolean("exit_all") ||
            (st.optJSONArray("exit_set")?.length() ?: 0) > 0
        if (!wanted) return null
        val nodes = st.optJSONArray("exit_nodes")
        var name = "inconnue"
        val mode = st.optString("exit_mode")
        val active = ArrayList<String>()
        for (i in 0 until (nodes?.length() ?: 0)) {
            val n = nodes!!.getJSONObject(i)
            if (n.optBoolean("elected")) active.add(n.optString("name"))
            else if (name == "inconnue" && n.optBoolean("selected") && active.isEmpty()) name = n.optString("name")
        }
        if (active.isNotEmpty()) name = if (mode == "repartition") active.joinToString(", ") else active[0]
        val v6 = if (st.optBoolean("exit_route_v6")) " (IPv4+IPv6)" else ""
        val suffix = when (mode) { "auto" -> " (auto)"; "repartition" -> " (répartition)"; else -> "" }
        val down = !st.optBoolean("exit_route_on") && !st.optBoolean("exit_kill_switch")
        return name + v6 + suffix + when {
            down -> " (injoignable : trafic direct)"
            st.optBoolean("exit_kill_switch") && !st.optBoolean("exit_route_on") -> " (injoignable : trafic bloqué)"
            else -> ""
        }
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
        val dnsBox = CheckBox(this).apply {
            text = "DNS du mesh (<nom>.<suffixe>, ex. latitude7330.homelab.mesh)"
            isChecked = Settings.dnsEnabled(this@MainActivity)
        }
        box.addView(dnsBox)
        box.addView(TextView(this).apply {
            text = "Pris en compte au prochain démarrage du VPN. L'autorité peut aussi le couper pour tout le mesh."
            textSize = 12f
        })
        val dnsSharedBox = CheckBox(this).apply {
            text = "Utiliser les DNS partagés du mesh (ex. *.priv.mortier.live)"
            isChecked = Settings.dnsSharedEnabled(this@MainActivity)
        }
        box.addView(dnsSharedBox)
        box.addView(TextView(this).apply {
            text = "Les noms des domaines annoncés par un nœud du mesh sont résolus par ses serveurs, à travers le tunnel. Pris en compte au prochain démarrage du VPN."
            textSize = 12f
        })
        val ipv6Was = Settings.ipv6Enabled(this)
        val ipv6Box = CheckBox(this).apply {
            text = "IPv6 dans le mesh"
            isChecked = ipv6Was
        }
        box.addView(ipv6Box)
        box.addView(TextView(this).apply {
            text = "Active l'adressage IPv6 ULA du mesh (Contrats v21/v36). Effectif au redémarrage du VPN."
            textSize = 12f
        })
        val wifiLowLatWas = Settings.wifiLowLatency(this)
        val wifiLowLatBox = CheckBox(this).apply {
            text = "Wi-Fi faible latence en veille"
            isChecked = wifiLowLatWas
        }
        box.addView(wifiLowLatBox)
        box.addView(TextView(this).apply {
            text = "Maintient le Wi-Fi en mode faible latence pendant que le VPN est actif pour éviter les pics de latence écran éteint (N7)."
            textSize = 12f
        })

        // Partage d'un dossier (Contrats v28) : accessible aux appareils du même propriétaire, dans le mesh seulement.
        val dir = MeshVpnService.stateDir(this)
        val share = MeshBridge.parse(MeshBridge.nativeFilesShare(dir, "", ""))
        val shareWas = share.optBoolean("on", false)
        val shareBox = CheckBox(this).apply {
            text = "Partager un dossier"
            isChecked = shareWas
            isEnabled = isMember()
        }
        box.addView(shareBox)
        box.addView(TextView(this).apply {
            text = "Les appareils de votre compte (même propriétaire) peuvent lister, télécharger et déposer des fichiers dans " +
                Settings.shareDir(this@MainActivity) + ", à travers le mesh uniquement (jamais depuis Internet). Pris en compte au redémarrage du VPN."
            textSize = 12f
        })

        // Nœud de sortie : tout le trafic de l'appareil passe par le nœud choisi (il voit ce trafic en clair).
        val cur = MeshBridge.parse(MeshBridge.nativeExitState(dir))
        val curMode = cur.optString("mode", "fixe")
        val curAll = cur.optBoolean("all", false)
        val curNames = ArrayList<String>()
        for (i in 0 until (cur.optJSONArray("names")?.length() ?: 0)) curNames.add(cur.optJSONArray("names")!!.getString(i))
        val legacyId = cur.strOrEmpty("selected")
        box.addView(heading("Nœud de sortie"))
        val st = MeshBridge.parse(MeshBridge.nativeStatus())
        val nodes = st.optJSONArray("exit_nodes")
        // Ancien choix par identifiant : retrouvé par son nom dans la liste.
        if (curNames.isEmpty() && !curAll && legacyId.isNotEmpty()) {
            for (i in 0 until (nodes?.length() ?: 0)) {
                val n = nodes!!.getJSONObject(i)
                if (n.optString("node_id") == legacyId) curNames.add(n.optString("name"))
            }
        }
        // Clés des choix : "" aucun, "@auto", "@balance", "n:<nom>" une sortie précise.
        val curKey = when {
            curMode == "auto" && (curAll || curNames.isNotEmpty()) -> "@auto"
            curMode == "repartition" && (curAll || curNames.isNotEmpty()) -> "@balance"
            curNames.isNotEmpty() -> "n:" + curNames[0]
            legacyId.isNotEmpty() -> "n:?"
            else -> ""
        }
        val ids = ArrayList<String>()
        val radios = android.widget.RadioGroup(this)
        fun radio(label: String, id: String, enabled: Boolean = true) {
            val rb = android.widget.RadioButton(this).apply {
                text = label
                isEnabled = enabled
                alpha = if (enabled) 1f else 0.5f
                this.id = View.generateViewId()
            }
            radios.addView(rb)
            ids.add(id)
            if (id == curKey) rb.isChecked = true
        }
        radio("Aucun (trafic direct)", "")
        radio("Automatique (la plus rapide)", "@auto")
        radio("Répartition de charge (par connexion)", "@balance")
        val nodeNames = ArrayList<String>()
        for (i in 0 until (nodes?.length() ?: 0)) {
            val n = nodes!!.getJSONObject(i)
            val online = n.optBoolean("online")
            val path = when (n.optString("path")) { "relay" -> "relais"; "lan", "internet" -> "direct"; else -> "-" }
            val rtt = if (n.has("rtt_ms") && !n.isNull("rtt_ms")) " · ${n.optInt("rtt_ms")} ms" else ""
            val v6 = if (n.optBoolean("v6")) " · IPv4+IPv6" else ""
            nodeNames.add(n.optString("name"))
            radio("${n.optString("name")}  ${n.optString("mesh_ip")}\n" +
                (if (online) "en ligne" else "hors ligne") + " · $path$rtt$v6", "n:" + n.optString("name"))
        }
        // Une sortie choisie mais absente de la liste (VPN arrêté, nœud disparu) reste affichée pour pouvoir la retirer.
        if (curKey.startsWith("n:") && !ids.contains(curKey)) radio("Sortie choisie (${curKey.removePrefix("n:")})", curKey, true)
        box.addView(radios)
        // Ensemble des sorties pour « Automatique » et « Répartition » : toutes cochées = toutes les sorties.
        box.addView(TextView(this).apply {
            text = "Sorties utilisées en mode automatique ou répartition :"
            textSize = 12f
        })
        val setBoxes = ArrayList<CheckBox>()
        for (nm in nodeNames) {
            val cb = CheckBox(this).apply {
                text = nm
                isChecked = curAll || curNames.isEmpty() || curNames.contains(nm)
            }
            setBoxes.add(cb)
            box.addView(cb)
        }
        if (!MeshVpnService.running) {
            box.addView(TextView(this).apply {
                text = "Connectez le VPN pour voir les nœuds de sortie disponibles."
                textSize = 12f
            })
        } else if ((nodes?.length() ?: 0) == 0) {
            box.addView(TextView(this).apply {
                text = "Aucun nœud de sortie dans ce mesh (rôle « exit » accordé par l'autorité)."
                textSize = 12f
            })
        }
        val killBox = CheckBox(this).apply {
            text = "Kill switch : bloquer l'Internet si la sortie est injoignable"
            isChecked = cur.optBoolean("killSwitch", false)
        }
        val lanBox = CheckBox(this).apply {
            text = "Accès au réseau local (hors du tunnel)"
            isChecked = cur.optBoolean("allowLan", true)
        }
        box.addView(killBox)
        box.addView(lanBox)
        box.addView(TextView(this).apply {
            text = "Le nœud de sortie voit votre trafic Internet en clair. Aucune connexion entrante depuis Internet n'atteint cet appareil."
            textSize = 12f
        })
        AlertDialog.Builder(this)
            .setTitle("Paramètres")
            .setView(ScrollView(this).apply { addView(box) })
            .setNegativeButton("Annuler", null)
            .setPositiveButton("Enregistrer") { _, _ ->
                Settings.setShowMap(this, mapBox.isChecked)
                Settings.setIntervalSec(this, Settings.intervalsSec[spin.selectedItemPosition])
                Settings.setDnsEnabled(this, dnsBox.isChecked)
                Settings.setDnsSharedEnabled(this, dnsSharedBox.isChecked)
                Settings.setIpv6Enabled(this, ipv6Box.isChecked)
                Settings.setWifiLowLatency(this, wifiLowLatBox.isChecked)
                if (ipv6Box.isChecked != ipv6Was && isMember()) {
                    val r = MeshBridge.parse(MeshBridge.nativeSetIpv6(dir, ipv6Box.isChecked))
                    if (!r.optBoolean("ok")) {
                        toast("IPv6 : ${r.optString("error", "échec")}")
                    } else if (MeshVpnService.running) {
                        startForegroundService(Intent(this, MeshVpnService::class.java).setAction(MeshVpnService.ACTION_RESTART))
                    }
                }
                if (shareBox.isChecked != shareWas) {
                    val r = MeshBridge.parse(MeshBridge.nativeFilesShare(dir, if (shareBox.isChecked) "1" else "0", Settings.shareDir(this)))
                    if (!r.optBoolean("ok")) {
                        toast("Partage : ${r.optString("error", "échec")}")
                    } else if (MeshVpnService.running) {
                        startForegroundService(Intent(this, MeshVpnService::class.java).setAction(MeshVpnService.ACTION_RESTART))
                    }
                }
                val checked = radios.indexOfChild(radios.findViewById(radios.checkedRadioButtonId))
                val newKey = ids.getOrElse(checked) { curKey }
                val picked = nodeNames.filterIndexed { i, _ -> setBoxes[i].isChecked }
                val allPicked = picked.size == nodeNames.size || picked.isEmpty()
                val (choice, mode) = when {
                    newKey == "" -> Pair("", "")
                    newKey == "@auto" -> Pair(if (allPicked) "*" else picked.joinToString(","), "auto")
                    newKey == "@balance" -> Pair(if (allPicked) "*" else picked.joinToString(","), "repartition")
                    else -> Pair(newKey.removePrefix("n:"), "fixe")
                }
                val changed = newKey != curKey || killBox.isChecked != cur.optBoolean("killSwitch", false) ||
                    lanBox.isChecked != cur.optBoolean("allowLan", true) ||
                    ((newKey == "@auto" || newKey == "@balance") && choice != (if (curAll) "*" else curNames.joinToString(",")))
                if (changed && newKey != "n:?") {
                    val r = MeshBridge.parse(
                        MeshBridge.nativeExitChoice(dir, choice, mode, if (killBox.isChecked) 1 else 0, if (lanBox.isChecked) 1 else 0)
                    )
                    if (!r.optBoolean("ok")) {
                        toast("Sortie : ${r.optString("error", "échec")}")
                    } else if (MeshVpnService.running) {
                        MeshVpnService.exitDns = null
                        startForegroundService(Intent(this, MeshVpnService::class.java).setAction(MeshVpnService.ACTION_RESTART))
                    }
                }
                refreshStatus()
            }
            .show()
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_LONG).show()

    companion object {
        const val REQ_VPN = 100
        const val REQ_BLE = 42
    }
}
