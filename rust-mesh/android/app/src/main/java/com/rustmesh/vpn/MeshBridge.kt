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
