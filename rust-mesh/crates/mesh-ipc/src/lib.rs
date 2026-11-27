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
    /// `replace` (Contrats v31) : l'ancien comportement (remplace le mesh unique) ; sinon le mesh s'ajoute aux meshes rejoints.
    Join { invite: String, name: Option<String>, #[serde(default)] replace: bool },
    Leave,
    /// Liste des meshes rejoints par cet appareil (Contrats v31) ; réponse : `meshes`.
    Meshes,
    /// Vise un mesh précis (nom, uuid ou préfixe d'uuid, Contrats v31) : la requête interne s'applique à ce mesh seulement.
    OnMesh { mesh: String, req: Box<Request> },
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
    /// Contrats v26 : plusieurs noms séparés par des virgules, `auto` (toutes, élection de la plus rapide) ou `all`
    /// (toutes, mode inchangé) ; le choix est retenu par NOM.
    ExitUse { target: String },
    /// Mode de choix entre plusieurs sorties (Contrats v26) : `fixe`, `auto` ou `repartition`.
    ExitMode { mode: String },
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
    /// chaîne vide pour l'effacer, absent pour ne pas y toucher. `v6` : offre aussi l'IPv6 (NAT66, Contrats v36).
    ExitOffer {
        on: bool,
        #[serde(default)]
        dns: Option<String>,
        #[serde(default)]
        v6: Option<bool>,
    },
    /// Active ou coupe l'IPv6 dans le mesh sur cet appareil (Contrats v21/v36). Persistant ; redémarre le moteur s'il tourne.
    Ipv6 { on: bool },
    /// Active ou coupe le DNS du mesh sur cet appareil (Contrats v20). `suffix` : suffixe imposé, chaîne vide pour l'effacer,
    /// absent pour ne pas y toucher. Le démon redémarre le moteur s'il tourne.
    Dns {
        on: bool,
        #[serde(default)]
        suffix: Option<String>,
    },
    /// DNS partagés (Contrats v25) : `op` = `add` (domaine + serveurs), `rm` (domaine), `use-on` / `use-off` (utiliser les DNS
    /// partagés des autres nœuds). Persistant ; le démon redémarre le moteur s'il tourne. La liste vient du statut.
    DnsShare {
        op: String,
        #[serde(default)]
        domain: Option<String>,
        #[serde(default)]
        servers: Vec<String>,
    },
    /// Partage de fichiers de ce nœud (Contrats v28) : `on`/`off` (capacité `files`), dossier partagé (chemin absolu choisi par
    /// la CLI : le démon tourne souvent sous un autre compte), liste d'accès élargi (`allow`, remplace l'existante), suppression
    /// distante (`write`). Persistant ; le démon redémarre le moteur s'il tourne. L'état vient du statut (`capabilities`).
    Share {
        on: bool,
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        allow: Option<Vec<String>>,
        #[serde(default)]
        write: Option<bool>,
    },
    /// Accès SSH par le mesh (Contrats v29) : `on`/`off` (capacité `ssh`, serveur SSH du système), port du serveur, liste d'accès
    /// élargi (`allow`, remplace l'existante). Persistant ; le démon redémarre le moteur s'il tourne. L'état vient du statut.
    ShareSsh {
        on: bool,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        allow: Option<Vec<String>>,
    },
    /// Écran à distance par le mesh (Contrats v30) : `on`/`off` (capacité `screen`, serveur VNC ou RDP du système), protocole (`vnc`/`rdp`),
    /// port du serveur, liste d'accès élargi (`allow`, remplace l'existante). Persistant ; le démon redémarre le moteur s'il tourne.
    ShareScreen {
        on: bool,
        #[serde(default)]
        proto: Option<String>,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        allow: Option<Vec<String>>,
    },
    /// Autorité : accorde (ou retire) un rôle (`exit`, `dns`, `invite`, `authority` ou `tag:<nom>`) à un nœud ; effectif à son prochain renouvellement.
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

/// Un mesh rejoint par l'appareil (Contrats v31).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeshInfo {
    pub name: String,
    pub uuid: String,
    /// Plage IPv4 du mesh (CIDR).
    pub range: String,
    pub mesh_ip: Option<std::net::Ipv4Addr>,
    /// Interface TUN du mesh (`mesh0`, `mesh1`…), si connue.
    #[serde(default)]
    pub interface: Option<String>,
    /// État du démon pour ce mesh (`running`, `stopped`, `joining`, …).
    pub state: String,
    #[serde(default)]
    pub status: Option<DaemonStatus>,
    /// État d'une migration F7 en cours ou exécutée sur ce mesh (Contrats v35/v37), si présent.
    #[serde(default)]
    pub migration: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Response {
    /// Meshes rejoints (Contrats v31) : réponse de `Meshes`, et de `Status` sans sélection.
    #[serde(default)]
    pub meshes: Option<Vec<MeshInfo>>,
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
    /// "needs-join" | "joining" | "recovery" | "stopped" | "starting" | "running" | "revoked" | "error"
    /// (`recovery` : quorum perdu, une ancre publique existe mais aucune réplique ne porte le mesh : récupération nécessaire).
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
    /// Position de cette réplique dans le quorum Raft (absent hors autorité répliquée), Contrats v15.
    #[serde(default)]
    pub raft: Option<RaftInfo>,
}

/// Position d'une réplique d'autorité dans le quorum Raft : de quoi décider si le pod est « prêt » (`mesh ready`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaftInfo {
    /// Cette réplique est votante dans le membership qu'elle connaît.
    pub voter: bool,
    pub leader: bool,
    /// Un leader est connu (cette réplique ou une autre).
    pub leader_known: bool,
    /// Dernier index appliqué à la machine à états.
    pub last_applied: Option<u64>,
    /// Dernier index du journal reçu du leader (ou écrit par lui).
    pub last_log: Option<u64>,
    pub voters: usize,
}

impl RaftInfo {
    /// `None` si la réplique est prête : leader, ou votante ayant appliqué tout le journal reçu du leader.
    /// Sinon la raison, affichée par `mesh ready`. Une réplique relancée (vide) n'est pas votante tant que le leader ne l'a pas
    /// admise, puis n'est prête qu'une fois l'instantané installé et le journal rattrapé : le pod suivant d'une mise à jour
    /// progressive n'est donc arrêté qu'après le retour du précédent dans le quorum.
    pub fn not_ready_reason(&self) -> Option<String> {
        if self.leader {
            return None;
        }
        if !self.voter {
            return Some("pas encore votant du quorum Raft".into());
        }
        if !self.leader_known {
            return Some("aucun leader connu (élection en cours ou quorum perdu)".into());
        }
        match (self.last_applied, self.last_log) {
            (None, _) => Some("état de l'autorité pas encore reçu du leader".into()),
            (Some(a), Some(l)) if a < l => Some(format!("rattrapage du leader en cours (appliqué {a} sur {l})")),
            _ => None,
        }
    }
}

impl DaemonStatus {
    /// `Ok` si le démon est actif et, pour une réplique d'autorité Raft, à jour dans le quorum ; sinon la raison.
    pub fn readiness(&self) -> std::result::Result<(), String> {
        if self.state != "running" {
            return Err(match &self.error {
                Some(e) => format!("démon « {} » : {e}", self.state),
                None => format!("démon « {} »", self.state),
            });
        }
        match self.raft.as_ref().and_then(RaftInfo::not_ready_reason) {
            Some(r) => Err(r),
            None => Ok(()),
        }
    }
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
        let r = call(&ep, &Request::Join { invite: "abc".into(), name: None, replace: false }).await.unwrap();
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

#[cfg(test)]
mod ready_tests {
    use super::*;

    fn info(voter: bool, leader: bool, known: bool, applied: Option<u64>, log: Option<u64>) -> RaftInfo {
        RaftInfo { voter, leader, leader_known: known, last_applied: applied, last_log: log, voters: 3 }
    }

    #[test]
    fn pret_seulement_une_fois_rattrape() {
        // Le leader est prêt.
        assert!(info(true, true, true, Some(5), Some(5)).not_ready_reason().is_none());
        // Réplique relancée vide : pas votante, puis votante sans état, puis en rattrapage, puis prête.
        assert!(info(false, false, true, None, None).not_ready_reason().unwrap().contains("votant"));
        assert!(info(true, false, false, Some(3), Some(3)).not_ready_reason().unwrap().contains("leader"));
        assert!(info(true, false, true, None, None).not_ready_reason().unwrap().contains("pas encore reçu"));
        assert!(info(true, false, true, Some(3), Some(9)).not_ready_reason().unwrap().contains("rattrapage"));
        assert!(info(true, false, true, Some(9), Some(9)).not_ready_reason().is_none());
    }

    #[test]
    fn la_disponibilite_suit_l_etat_du_demon_et_du_quorum() {
        let run = |raft| DaemonStatus { state: "running".into(), raft, ..Default::default() };
        assert!(run(None).readiness().is_ok(), "hors Raft : prêt dès que le démon tourne");
        assert!(run(Some(info(true, false, true, Some(1), Some(4)))).readiness().is_err());
        assert!(run(Some(info(true, false, true, Some(4), Some(4)))).readiness().is_ok());
        let rec = DaemonStatus { state: "recovery".into(), error: Some("quorum perdu : récupération nécessaire".into()), ..Default::default() };
        assert!(rec.readiness().unwrap_err().contains("quorum perdu"));
    }
}
