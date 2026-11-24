//! IPC entre le démon et ses clients (CLI, tray, …).
//!
//! Protocole : une connexion = une requête JSON sur une ligne, une réponse JSON sur une ligne.
//! Unix : socket `/run/rust-mesh/meshd.sock` (macOS : `/var/run/rust-mesh/meshd.sock`) ; Windows : named pipe `\\.\pipe\rust-mesh`.
//! Surchargeable par `MESH_SOCKET`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::watch;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    Status,
    Up,
    Down,
    Join { invite: String, name: Option<String> },
    Leave,
    InviteCreate {
        ttl_secs: u64,
        max_uses: u32,
        routes: Vec<Ipv4Net>,
        roles: Vec<String>,
        /// Durée de vie (secondes) des certificats émis via l'invitation ; absent : politique de l'autorité.
        #[serde(default)]
        cert_ttl_secs: Option<u64>,
        /// Exiger OIDC : absent = oui si le mesh a une configuration OIDC (Contrats v4).
        #[serde(default)]
        require_oidc: Option<bool>,
    },
    /// Autorité : définit la configuration OIDC du mesh.
    OidcSet {
        issuer: String,
        client_id: String,
        #[serde(default)]
        groups: Vec<String>,
        #[serde(default)]
        emails: Vec<String>,
    },
    /// Autorité : affiche la configuration OIDC (réponse : `oidc`, absente si non configuré).
    OidcShow,
    /// Autorité : supprime la configuration OIDC.
    OidcClear,
    /// Autorité : révoque un nœud (node_id complet/préfixe ou nom).
    Revoke { target: String, #[serde(default)] reason: Option<String> },
    /// Autorité : liste des certificats émis.
    Nodes,
    /// Choisit la sortie Internet de ce client (nom, node_id complet ou préfixe d'un nœud de `exit_nodes`). À chaud.
    ExitUse { target: String },
    /// Retire la sortie : le trafic repasse en direct.
    ExitOff,
    /// Options de la sortie (kill switch, réseau local) ; `None` : inchangé.
    ExitOptions {
        #[serde(default)]
        kill_switch: Option<bool>,
        #[serde(default)]
        allow_lan: Option<bool>,
    },
    /// Offre (ou retire l'offre) d'une sortie Internet sur ce nœud (rôle `exit` requis). `dns` : résolveur annoncé,
    /// chaîne vide pour l'effacer, absent pour ne pas y toucher.
    ExitOffer {
        on: bool,
        #[serde(default)]
        dns: Option<String>,
    },
    /// Autorité : accorde (ou retire) un rôle (`exit`, `invite`) à un nœud ; effectif à son prochain renouvellement.
    Grant {
        target: String,
        role: String,
        #[serde(default)]
        remove: bool,
    },
    /// Demande un renouvellement immédiat du certificat de ce nœud (prise en compte d'un rôle accordé).
    Renew,
}

/// Une ligne de `mesh nodes`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NodeInfo {
    pub name: String,
    pub node_id: String,
    pub mesh_ip: std::net::Ipv4Addr,
    pub serial: u64,
    #[serde(default)]
    pub expires_at: Option<u64>,
    pub revoked: bool,
    /// Propriétaire humain authentifié par OIDC (Contrats v4).
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
}

/// Ce que l'humain doit faire pour s'authentifier (device flow OIDC).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuthPrompt {
    pub verification_uri: String,
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    pub user_code: String,
    pub expires_in: u64,
}

/// Configuration OIDC du mesh (réponse de `OidcShow`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OidcInfo {
    pub issuer: String,
    pub client_id: String,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub emails: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub status: Option<DaemonStatus>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub nodes: Option<Vec<NodeInfo>>,
    /// `Join` : authentification humaine en attente (l'adhésion continue en arrière-plan).
    #[serde(default)]
    pub prompt: Option<AuthPrompt>,
    #[serde(default)]
    pub oidc: Option<OidcInfo>,
}

impl Response {
    pub fn ok() -> Self {
        Self { ok: true, ..Default::default() }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// "needs-join" | "joining" | "stopped" | "starting" | "running" | "revoked" | "error"
    /// (`joining` : adhésion en cours, éventuellement en attente d'authentification — voir `pending_auth`).
    pub state: String,
    /// Présent en état `joining` quand l'humain doit s'authentifier.
    #[serde(default)]
    pub pending_auth: Option<AuthPrompt>,
    #[serde(default)]
    pub error: Option<String>,
    pub is_authority: bool,
    #[serde(default)]
    pub mesh: Option<mesh_dataplane::Status>,
}

pub fn default_endpoint() -> String {
    if let Some(s) = std::env::var_os("MESH_SOCKET").filter(|s| !s.is_empty()) {
        return s.to_string_lossy().into_owned();
    }
    // macOS : pas de /run (racine en lecture seule), /var/run est le répertoire d'exécution.
    #[cfg(target_os = "macos")]
    {
        "/var/run/rust-mesh/meshd.sock".to_string()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "/run/rust-mesh/meshd.sock".to_string()
    }
    #[cfg(windows)]
    {
        r"\\.\pipe\rust-mesh".to_string()
    }
}

#[cfg(target_os = "macos")]
const NOT_RUNNING: &str = "le démon ne tourne pas : sudo launchctl kickstart -k system/com.rustmesh.agent";
#[cfg(all(unix, not(target_os = "macos")))]
const NOT_RUNNING: &str = "le démon ne tourne pas : sudo systemctl start rust-mesh";
#[cfg(not(unix))]
const NOT_RUNNING: &str = "le démon ne tourne pas : démarrez le service « RustMesh » (net start RustMesh)";

fn friendly(e: std::io::Error, endpoint: &str) -> anyhow::Error {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound | ConnectionRefused => anyhow!("{NOT_RUNNING}"),
        PermissionDenied => anyhow!(
            "accès refusé à {endpoint} : ajoutez-vous au groupe rust-mesh (sudo usermod -aG rust-mesh $USER) puis reconnectez-vous"
        ),
        _ => anyhow!("connexion au démon ({endpoint}) : {e}"),
    }
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(stream: S, req: &Request) -> Result<Response> {
    let (r, mut w) = tokio::io::split(stream);
    let mut line = serde_json::to_vec(req)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    let mut reader = BufReader::new(r);
    let mut resp = String::new();
    let n = reader.read_line(&mut resp).await?;
    if n == 0 {
        return Err(anyhow!("le démon a fermé la connexion sans répondre"));
    }
    serde_json::from_str(resp.trim()).context("réponse du démon invalide")
}

#[cfg(unix)]
pub async fn call(endpoint: &str, req: &Request) -> Result<Response> {
    let s = tokio::net::UnixStream::connect(endpoint).await.map_err(|e| friendly(e, endpoint))?;
    exchange(s, req).await
}

#[cfg(windows)]
pub async fn call(endpoint: &str, req: &Request) -> Result<Response> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let mut tries = 0;
    let client = loop {
        match ClientOptions::new().open(endpoint) {
            Ok(c) => break c,
            // ERROR_PIPE_BUSY
            Err(e) if e.raw_os_error() == Some(231) && tries < 20 => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(e) => return Err(friendly(e, endpoint)),
        }
    };
    exchange(client, req).await
}

/// Version bloquante pour les interfaces graphiques (runtime current-thread interne).
pub fn call_blocking(endpoint: &str, req: &Request) -> Result<Response> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(call(endpoint, req))
}

type Handler = Arc<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

async fn handle_conn<S: AsyncRead + AsyncWrite + Unpin>(stream: S, handler: Handler) {
    let (r, mut w) = tokio::io::split(stream);
    let mut reader = BufReader::new(r.take(64 * 1024));
    let mut line = String::new();
    let read = tokio::time::timeout(std::time::Duration::from_secs(10), reader.read_line(&mut line)).await;
    let resp = match read {
        Ok(Ok(n)) if n > 0 => match serde_json::from_str::<Request>(line.trim()) {
            Ok(req) => handler(req).await,
            Err(e) => Response::err(format!("requête invalide : {e}")),
        },
        _ => return,
    };
    if let Ok(mut out) = serde_json::to_vec(&resp) {
        out.push(b'\n');
        let _ = w.write_all(&out).await;
        let _ = w.flush().await;
    }
}

#[cfg(unix)]
fn set_socket_perms(path: &str) {
    use std::ffi::CString;
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
    let (Ok(grp), Ok(cpath)) = (CString::new("rust-mesh"), CString::new(path)) else { return };
    // SAFETY : getgrnam renvoie un pointeur sur une structure statique (lu immédiatement) ;
    // chown reçoit une chaîne C valide.
    unsafe {
        let g = libc::getgrnam(grp.as_ptr());
        if !g.is_null() {
            let gid = (*g).gr_gid;
            if libc::chown(cpath.as_ptr(), u32::MAX as libc::uid_t, gid) != 0 {
                tracing::warn!("chown du socket vers le groupe rust-mesh impossible");
            }
        }
    }
}

#[cfg(unix)]
pub async fn serve<H>(endpoint: &str, handler: H, mut shutdown: watch::Receiver<bool>) -> Result<()>
where
    H: Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync + 'static,
{
    let handler: Handler = Arc::new(handler);
    let path = std::path::Path::new(endpoint);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| format!("création de {}", parent.display()))?;
    }
    let _ = std::fs::remove_file(path);
    let listener = tokio::net::UnixListener::bind(path).with_context(|| format!("bind de {endpoint}"))?;
    set_socket_perms(endpoint);
    tracing::info!(socket = endpoint, "IPC prête");
    loop {
        tokio::select! {
            r = listener.accept() => match r {
                Ok((stream, _)) => { tokio::spawn(handle_conn(stream, handler.clone())); }
                Err(e) => tracing::debug!(error = %e, "accept IPC"),
            },
            r = shutdown.changed() => {
                if r.is_err() || *shutdown.borrow() { break; }
            }
        }
    }
    let _ = std::fs::remove_file(path);
    Ok(())
}

#[cfg(windows)]
pub async fn serve<H>(endpoint: &str, handler: H, mut shutdown: watch::Receiver<bool>) -> Result<()>
where
    H: Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync + 'static,
{
    use tokio::net::windows::named_pipe::ServerOptions;
    let handler: Handler = Arc::new(handler);
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(endpoint)
        .with_context(|| format!("création du pipe {endpoint}"))?;
    tracing::info!(pipe = endpoint, "IPC prête");
    loop {
        tokio::select! {
            r = server.connect() => {
                if let Err(e) = r {
                    tracing::debug!(error = %e, "connexion pipe");
                    continue;
                }
                let next = ServerOptions::new().create(endpoint)?;
                let conn = std::mem::replace(&mut server, next);
                tokio::spawn(handle_conn(conn, handler.clone()));
            }
            r = shutdown.changed() => {
                if r.is_err() || *shutdown.borrow() { break; }
            }
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip() {
        let path = std::env::temp_dir().join(format!("mesh-ipc-test-{}.sock", std::process::id()));
        let ep = path.to_string_lossy().into_owned();
        let (tx, rx) = watch::channel(false);
        let ep2 = ep.clone();
        let srv = tokio::spawn(async move {
            serve(
                &ep2,
                |req| {
                    Box::pin(async move {
                        match req {
                            Request::Join { invite, .. } => Response { ok: true, token: Some(invite), ..Default::default() },
                            Request::Status => Response {
                                ok: true,
                                status: Some(DaemonStatus { state: "stopped".into(), ..Default::default() }),
                                ..Default::default()
                            },
                            _ => Response::err("non"),
                        }
                    })
                },
                rx,
            )
            .await
        });
        for _ in 0..50 {
            if path.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let r = call(&ep, &Request::Join { invite: "abc".into(), name: None }).await.unwrap();
        assert!(r.ok);
        assert_eq!(r.token.as_deref(), Some("abc"));
        let r = call(&ep, &Request::Status).await.unwrap();
        assert_eq!(r.status.unwrap().state, "stopped");
        let r = call(&ep, &Request::Down).await.unwrap();
        assert!(!r.ok);
        tx.send(true).unwrap();
        srv.await.unwrap().unwrap();
        let e = call(&ep, &Request::Up).await.unwrap_err();
        assert!(e.to_string().contains("le démon ne tourne pas"));
        let j = serde_json::to_string(&Request::InviteCreate { ttl_secs: 1, max_uses: 1, routes: vec![], roles: vec![], cert_ttl_secs: None, require_oidc: None }).unwrap();
        assert!(j.contains("\"cmd\":\"invite-create\""));
        // compatibilité : un ancien client n'envoie pas cert_ttl_secs / reason
        let old: Request = serde_json::from_str(r#"{"cmd":"invite-create","ttl_secs":1,"max_uses":1,"routes":[],"roles":[]}"#).unwrap();
        assert!(matches!(old, Request::InviteCreate { cert_ttl_secs: None, .. }));
        let r: Request = serde_json::from_str(r#"{"cmd":"revoke","target":"bob"}"#).unwrap();
        assert_eq!(r, Request::Revoke { target: "bob".into(), reason: None });
        assert_eq!(serde_json::to_string(&Request::Nodes).unwrap(), r#"{"cmd":"nodes"}"#);
    }
}
