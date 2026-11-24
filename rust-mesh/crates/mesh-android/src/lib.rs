//! Pont JNI Android pour rust-mesh (`libmesh_android.so`).
//!
//! La logique pure (JSON de config, machine d'état démarrage/arrêt) est
//! séparée de la glue JNI, fine, située en bas du fichier.
//!
//! Les erreurs de `nativeRequest` sont renvoyées sous la forme `"ERROR: ..."`
//! (le token `rmjoin1.` ne commence jamais ainsi).
//! Pas de `android_logger` : dépendance supplémentaire pour peu de valeur ici ;
//! les erreurs remontent via les valeurs de retour JSON et `tracing` (sans
//! abonné par défaut).

use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use mesh_dataplane::Status;
use tokio::sync::watch;

const DEFAULT_PORT: u16 = 51820;

// ---------------------------------------------------------------------------
// Logique pure
// ---------------------------------------------------------------------------

/// JSON de configuration du VpnService.
/// Seul l'address_space du mesh est connu au démarrage : les routes de
/// sous-réseaux des pairs ne sont apprises qu'ensuite (il faut ré-établir le VPN).
pub fn config_json(
    address: std::net::Ipv4Addr,
    prefix: u8,
    mtu: u16,
    routes: &[String],
    listen_port: u16,
) -> String {
    serde_json::json!({
        "address": address.to_string(),
        "prefix": prefix,
        "mtu": mtu,
        "routes": routes,
        "listenPort": listen_port,
    })
    .to_string()
}

fn op_config(dir: &Path) -> anyhow::Result<String> {
    let node = mesh_node::load(dir)?;
    let space = node.mesh.address_space;
    Ok(config_json(
        node.cert_body.mesh_ip,
        space.prefix_len(),
        node.config.mtu,
        &[space.to_string()],
        node.config.listen_port,
    ))
}

fn op_join(dir: &Path, token: &str) -> String {
    match mesh_node::join(dir, token.trim()) {
        Ok(cert) => serde_json::json!({
            "ok": true,
            "meshIp": cert.mesh_ip.to_string(),
            "meshName": cert.name,
        }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:#}") }),
    }
    .to_string()
}

/// Rejoint un mesh via une invitation `rminv1.` (runtime tokio temporaire).
/// Nécessite `mesh_node::join_with_invite` : activer la feature `join-invite`
/// (désactivée par défaut tant que la fonction n'existe pas dans mesh-node).
fn op_join_invite(dir: &Path, invite: &str, name: &str) -> String {
    let _ = std::fs::create_dir_all(dir);
    let res: anyhow::Result<(String, String)> = (|| {
        #[cfg(feature = "join-invite")]
        {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let cert = rt.block_on(mesh_node::join_with_invite(
                dir,
                invite.trim(),
                name,
                DEFAULT_PORT,
            ))?;
            Ok((cert.mesh_ip.to_string(), cert.name))
        }
        #[cfg(not(feature = "join-invite"))]
        {
            let _ = (dir, invite, name);
            anyhow::bail!("non disponible (join_with_invite absent)")
        }
    })();
    match res {
        Ok((ip, mesh)) => serde_json::json!({ "ok": true, "meshIp": ip, "meshName": mesh }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:#}") }),
    }
    .to_string()
}

/// Adhésion par lien d'enrôlement `https://hôte/j/<code>#ak=…` (Contrats v5) : HTTPS, sans UDP.
fn op_join_url(dir: &Path, url: &str, name: &str) -> String {
    let _ = std::fs::create_dir_all(dir);
    let res: anyhow::Result<(String, String)> = (|| {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let cert = rt.block_on(mesh_node::join_with_url(dir, url, name, DEFAULT_PORT, &[]))?;
        let mesh = mesh_node::load(dir).map(|n| n.mesh.name).unwrap_or_default();
        Ok((cert.mesh_ip.to_string(), mesh))
    })();
    match res {
        Ok((ip, mesh)) => serde_json::json!({ "ok": true, "meshIp": ip, "meshName": mesh }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:#}") }),
    }
    .to_string()
}

fn op_request(dir: &Path, name: &str) -> String {
    let _ = std::fs::create_dir_all(dir);
    match mesh_node::create_join_request(dir, name, DEFAULT_PORT) {
        Ok(t) => t,
        Err(e) => format!("ERROR: {e:#}"),
    }
}

/// Crée le socket UDP d'écoute et renvoie son fd brut (propriété transférée), -1 si échec.
fn op_create_socket(dir: &Path) -> i32 {
    let port = match mesh_node::load(dir) {
        Ok(n) => n.config.listen_port,
        Err(e) => {
            tracing::error!("create_socket: {e:#}");
            return -1;
        }
    };
    match std::net::UdpSocket::bind(("0.0.0.0", port)) {
        Ok(s) => s.into_raw_fd(),
        Err(e) => {
            tracing::error!("bind udp {port}: {e}");
            -1
        }
    }
}

/// Instance en cours d'exécution.
struct Running {
    shutdown: watch::Sender<bool>,
    status: watch::Receiver<Status>,
    thread: JoinHandle<()>,
}

/// Signal « prêt » envoyé par le corps du thread après initialisation.
pub type Ready = mpsc::Sender<Result<(), String>>;

/// Machine d'état démarrage/arrêt, idempotente.
pub struct Controller {
    inner: Mutex<Option<Running>>,
}

impl Controller {
    pub const fn new() -> Self {
        Self { inner: Mutex::new(None) }
    }

    /// Lance `body` sur un thread dédié. Renvoie true si l'instance tourne
    /// (déjà démarrée ou démarrée maintenant). `body` doit signaler `ready`.
    pub fn start<F>(&self, body: F) -> bool
    where
        F: FnOnce(watch::Receiver<bool>, watch::Sender<Status>, Ready) + Send + 'static,
    {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(r) = guard.as_ref() {
            if !r.thread.is_finished() {
                return true;
            }
            // Instance terminée toute seule : on nettoie et on redémarre.
            if let Some(r) = guard.take() {
                let _ = r.thread.join();
            }
        }
        let (sd_tx, sd_rx) = watch::channel(false);
        let (st_tx, st_rx) = watch::channel(Status::default());
        let (rd_tx, rd_rx) = mpsc::channel();
        let thread = match std::thread::Builder::new()
            .name("mesh-engine".into())
            .spawn(move || body(sd_rx, st_tx, rd_tx))
        {
            Ok(t) => t,
            Err(_) => return false,
        };
        match rd_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {
                *guard = Some(Running { shutdown: sd_tx, status: st_rx, thread });
                true
            }
            _ => {
                let _ = sd_tx.send(true);
                let _ = thread.join();
                false
            }
        }
    }

    /// Arrête l'instance (no-op si absente).
    pub fn stop(&self) {
        let r = match self.inner.lock() {
            Ok(mut g) => g.take(),
            Err(p) => p.into_inner().take(),
        };
        if let Some(r) = r {
            let _ = r.shutdown.send(true);
            let _ = r.thread.join();
        }
    }

    /// JSON du dernier `Status` (`{}` si arrêté).
    pub fn status_json(&self) -> String {
        let g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        match g.as_ref() {
            Some(r) => serde_json::to_string(&*r.status.borrow()).unwrap_or_else(|_| "{}".into()),
            None => "{}".into(),
        }
    }
}

impl Default for Controller {
    fn default() -> Self {
        Self::new()
    }
}

static CONTROLLER: Controller = Controller::new();

/// Corps du thread moteur : runtime tokio + Engine::run.
fn run_engine(
    cfg: mesh_dataplane::EngineConfig,
    tun_fd: OwnedFd,
    udp_fd: OwnedFd,
    shutdown: watch::Receiver<bool>,
    status: watch::Sender<Status>,
    ready: Ready,
) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(format!("runtime: {e}")));
            return;
        }
    };
    rt.block_on(async move {
        // SAFETY : fd TUN valide fourni par VpnService (détaché côté Kotlin) ; on en prend la propriété.
        let tun = match unsafe { tun_rs::AsyncDevice::from_fd(tun_fd.into_raw_fd()) } {
            Ok(t) => t,
            Err(e) => {
                let _ = ready.send(Err(format!("tun: {e}")));
                return;
            }
        };
        let std_udp = std::net::UdpSocket::from(udp_fd);
        let udp = match std_udp
            .set_nonblocking(true)
            .and_then(|_| tokio::net::UdpSocket::from_std(std_udp))
        {
            Ok(u) => u,
            Err(e) => {
                let _ = ready.send(Err(format!("udp: {e}")));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let routes = std::sync::Arc::new(mesh_dataplane::NoRoutes);
        if let Err(e) = mesh_dataplane::Engine::run(cfg, tun, udp, routes, status, shutdown).await {
            tracing::error!("engine: {e:#}");
        }
    });
}

fn op_start(dir: &Path, tun_fd: i32, udp_fd: i32) -> bool {
    if tun_fd < 0 || udp_fd < 0 {
        return false;
    }
    // SAFETY : fds fournis par Kotlin avec transfert de propriété ; OwnedFd les ferme en cas d'échec.
    let (tun, udp) = unsafe { (OwnedFd::from_raw_fd(tun_fd), OwnedFd::from_raw_fd(udp_fd)) };
    let node = match mesh_node::load(dir) {
        Ok(n) => n,
        Err(e) => {
            tracing::error!("load: {e:#}");
            return false;
        }
    };
    let cfg = node.engine_config(None);
    CONTROLLER.start(move |sd, st, ready| run_engine(cfg, tun, udp, sd, st, ready))
}

// ---------------------------------------------------------------------------
// Glue JNI
// ---------------------------------------------------------------------------

mod jni_glue {
    use super::*;
    use jni::errors::{Result as JResult, ThrowRuntimeExAndDefault};
    use jni::objects::{JClass, JString};
    use jni::{Env, EnvUnowned};
    use std::path::PathBuf;

    fn arg(env: &Env<'_>, s: &JString<'_>) -> JResult<String> {
        s.try_to_string(env)
    }

    fn dir_of(env: &Env<'_>, s: &JString<'_>) -> JResult<PathBuf> {
        Ok(PathBuf::from(arg(env, s)?))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeRequest<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
        name: JString<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            let name = arg(env, &name)?;
            JString::from_str(env, op_request(&dir, &name))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeJoin<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
        token: JString<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            let token = arg(env, &token)?;
            JString::from_str(env, op_join(&dir, &token))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeJoinInvite<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
        invite: JString<'l>,
        name: JString<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            let invite = arg(env, &invite)?;
            let name = arg(env, &name)?;
            JString::from_str(env, op_join_invite(&dir, &invite, &name))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeJoinUrl<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
        url: JString<'l>,
        name: JString<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            let url = arg(env, &url)?;
            let name = arg(env, &name)?;
            JString::from_str(env, op_join_url(&dir, &url, &name))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeConfig<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            let out = match op_config(&dir) {
                Ok(j) => j,
                Err(e) => serde_json::json!({ "error": format!("{e:#}") }).to_string(),
            };
            JString::from_str(env, out)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeCreateSocket<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
    ) -> i32 {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            Ok(op_create_socket(&dir))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeStart<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
        state_dir: JString<'l>,
        tun_fd: i32,
        udp_fd: i32,
    ) -> bool {
        env.with_env(|env| -> JResult<_> {
            let dir = dir_of(env, &state_dir)?;
            Ok(op_start(&dir, tun_fd, udp_fd))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeStop<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
    ) {
        env.with_env(|_env| -> JResult<_> {
            CONTROLLER.stop();
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_rustmesh_vpn_MeshBridge_nativeStatus<'l>(
        mut env: EnvUnowned<'l>,
        _c: JClass<'l>,
    ) -> JString<'l> {
        env.with_env(|env| -> JResult<_> { JString::from_str(env, CONTROLLER.status_json()) })
            .resolve::<ThrowRuntimeExAndDefault>()
    }
}

// ---------------------------------------------------------------------------
// Tests (hôte)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn config_json_shape() {
        let j = config_json(Ipv4Addr::new(10, 73, 0, 5), 16, 1280, &["10.73.0.0/16".to_string()], 51820);
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["address"], "10.73.0.5");
        assert_eq!(v["prefix"], 16);
        assert_eq!(v["mtu"], 1280);
        assert_eq!(v["routes"][0], "10.73.0.0/16");
        assert_eq!(v["listenPort"], 51820);
    }

    fn body(
        sd: watch::Receiver<bool>,
        st: watch::Sender<Status>,
        ready: Ready,
    ) {
        let _ = st.send(Status { mesh_name: "m".into(), ..Default::default() });
        let _ = ready.send(Ok(()));
        let mut sd = sd;
        while !*sd.borrow() {
            if sd.has_changed().is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            let _ = sd.borrow_and_update();
        }
    }

    #[test]
    fn start_stop_idempotent() {
        let c = Controller::new();
        assert_eq!(c.status_json(), "{}");
        assert!(c.start(body));
        assert!(c.start(body)); // déjà démarré
        let v: serde_json::Value = serde_json::from_str(&c.status_json()).unwrap();
        assert_eq!(v["mesh_name"], "m");
        c.stop();
        c.stop();
        assert_eq!(c.status_json(), "{}");
        assert!(c.start(body)); // redémarrage possible
        c.stop();
    }

    #[test]
    fn start_failure() {
        let c = Controller::new();
        assert!(!c.start(|_sd, _st, ready| {
            let _ = ready.send(Err("boom".into()));
        }));
        assert_eq!(c.status_json(), "{}");
    }
}
