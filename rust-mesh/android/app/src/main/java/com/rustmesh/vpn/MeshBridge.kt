package com.rustmesh.vpn

import org.json.JSONObject

/** Pont JNI vers libmesh_android.so. */
object MeshBridge {
    init {
        System.loadLibrary("mesh_android")
    }

    /** Renvoie un token `rmjoin1.…`, ou `ERROR: …`. */
    @JvmStatic external fun nativeRequest(stateDir: String, name: String): String

    /** JSON `{ok, meshIp, meshName}` ou `{ok:false, error}`. */
    @JvmStatic external fun nativeJoin(stateDir: String, token: String): String

    /** Invitation en ligne `rminv1.…` : JSON `{ok, meshIp, meshName}` ou `{ok:false, error}`. */
    @JvmStatic external fun nativeJoinInvite(stateDir: String, invite: String, name: String): String

    /** Lien d'enrôlement `https://hôte/j/<code>#ak=<empreinte>` : JSON `{ok, meshIp, meshName}` ou `{ok:false, error}`. */
    @JvmStatic external fun nativeJoinUrl(stateDir: String, url: String, name: String): String

    /** Identité locale (certificat) : JSON `{ok, meshIp, roles[], canInvite, isAuthority, revoked}`. */
    @JvmStatic external fun nativeIdentity(stateDir: String): String

    /**
     * Crée un code d'enrôlement par l'API mesh de l'autorité (`authorityIp`, joint par le tunnel) :
     * JSON `{ok, id, url, expires_at, …}` ou `{ok:false, error}`.
     */
    @JvmStatic external fun nativeInviteCreate(authorityIp: String, ttlSecs: Long, uses: Int, note: String): String

    /** Révoque un code créé par [nativeInviteCreate] : JSON `{ok}` ou `{ok:false, error}`. */
    @JvmStatic external fun nativeInviteRevoke(authorityIp: String, id: String): String

    /** Matrice d'un QR : 1re ligne = largeur, puis une ligne de `0`/`1` par rangée ; `ERROR: …` sinon. */
    @JvmStatic external fun nativeQr(text: String): String

    /** Démarre le relais d'enrôlement sur `bindIp:port` (port occupé : éphémère) : JSON `{ok, addr, port}`. */
    @JvmStatic external fun nativeRelayStart(bindIp: String, port: Int, authorityIp: String): String

    @JvmStatic external fun nativeRelayStop()

    /** JSON `{address, prefix, mtu, routes[], listenPort}` ou `{error}`. */
    @JvmStatic external fun nativeConfig(stateDir: String): String

    /** fd UDP brut (à protéger avec VpnService.protect), -1 si échec. */
    @JvmStatic external fun nativeCreateSocket(stateDir: String): Int

    /** Prend possession des deux fds. */
    @JvmStatic external fun nativeStart(stateDir: String, tunFd: Int, udpFd: Int): Boolean

    @JvmStatic external fun nativeStop()

    /** JSON du dernier Status (`{}` si arrêté). */
    @JvmStatic external fun nativeStatus(): String

    fun parse(json: String): JSONObject = try {
        JSONObject(json)
    } catch (e: Exception) {
        JSONObject()
    }
}
