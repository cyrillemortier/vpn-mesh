//! Chemin « relais » du moteur (Contrats v8) : sockets virtuels par nœud distant et client WSS.
//!
//! Chaque nœud distant joint par un relais a un socket UDP local (`127.0.0.1:port`) : son adresse sert de
//! endpoint virtuel dans le `State` (et dans les threads de données Linux, sans les modifier). Un paquet écrit
//! vers ce socket est repris par `Shims` puis routé par le moteur (client WSS, relais de ce nœud, ou trame
//! `RelayFrame` portée par un pair). Un paquet reçu du relais est réinjecté vers le socket principal depuis
//! le socket virtuel de son émetteur.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use mesh_core::{MeshId, NodeId, SignedCert};
use mesh_crypto::DeviceIdentity;
use mesh_proto::relay::{NODE_ID_LEN, build_hello, build_hello_foreign};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

/// Côté serveur du relais de CE nœud (implémenté par le démon autour de `RelayHub`).
pub trait RelayOut: Send + Sync + 'static {
    /// Livre `[src][charge]` à un client accroché ; faux s'il n'y est pas.
    fn deliver(&self, dest: NodeId, src: NodeId, payload: &[u8]) -> bool;
    /// Clients actuellement accrochés (annoncés dans le Hello).
    fn attached(&self) -> Vec<NodeId>;
    /// Vue de la fédération (accords actifs, listes de révocation voisines, nœuds exportés), publiée par le moteur à chaque
    /// changement (Contrats v35 E) : le relais n'admet un pair d'un autre mesh que d'après cette vue. Défaut : ignorée.
    fn set_federation(&self, _view: Arc<crate::fedlink::FedView>) {}
}

/// Sockets virtuels : un par nœud distant.
pub struct Shims {
    main: SocketAddr,
    map: Mutex<HashMap<NodeId, (Arc<UdpSocket>, SocketAddr)>>,
    out: mpsc::Sender<(NodeId, Vec<u8>)>,
    created: Mutex<Vec<(NodeId, SocketAddr)>>,
}

impl Shims {
    /// `main` : adresse du socket WireGuard principal (loopback, même port).
    pub fn new(main_port: u16, out: mpsc::Sender<(NodeId, Vec<u8>)>) -> Arc<Self> {
        Arc::new(Self { main: SocketAddr::from(([127, 0, 0, 1], main_port)), map: Mutex::new(HashMap::new()), out, created: Mutex::new(Vec::new()) })
    }

    pub fn get_or_create(self: &Arc<Self>, id: NodeId) -> std::io::Result<(Arc<UdpSocket>, SocketAddr)> {
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = m.get(&id) {
            return Ok(v.clone());
        }
        if m.len() >= 1024 {
            return Err(std::io::Error::other("trop de sockets virtuels"));
        }
        let std = std::net::UdpSocket::bind("127.0.0.1:0")?;
        std.set_nonblocking(true)?;
        let addr = std.local_addr()?;
        let sock = Arc::new(UdpSocket::from_std(std)?);
        m.insert(id, (sock.clone(), addr));
        self.created.lock().unwrap_or_else(|e| e.into_inner()).push((id, addr));
        let (s2, out) = (sock.clone(), self.out.clone());
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            while let Ok((n, _from)) = s2.recv_from(&mut buf).await {
                if n <= mesh_proto::MAX_RELAY_PAYLOAD && out.try_send((id, buf[..n].to_vec())).is_err() {
                    debug!("relais : file de sortie pleine, paquet perdu");
                }
            }
        });
        Ok((sock, addr))
    }

    /// Réinjecte `payload` comme reçu de `src` (vers le socket principal).
    pub fn inject(self: &Arc<Self>, src: NodeId, payload: &[u8]) {
        match self.get_or_create(src) {
            Ok((sock, _)) => {
                if sock.try_send_to(payload, self.main).is_err() {
                    // Socket pas encore prêt en écriture (création récente) : envoi asynchrone.
                    let (p, main) = (payload.to_vec(), self.main);
                    tokio::spawn(async move {
                        let _ = sock.send_to(&p, main).await;
                    });
                }
            }
            Err(e) => debug!(error = %e, "relais : socket virtuel"),
        }
    }

    /// Nœuds dont le socket vient d'être créé (à enregistrer dans le `State`).
    pub fn take_created(&self) -> Vec<(NodeId, SocketAddr)> {
        std::mem::take(&mut *self.created.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Client WSS : connexion, accueil signé, reconnexion avec attente croissante.
pub struct WssClient {
    pub tx: mpsc::Sender<(NodeId, Vec<u8>)>,
    pub up: watch::Receiver<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for WssClient {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct WssParams {
    pub url: String,
    pub identity: Arc<DeviceIdentity>,
    pub cert: SignedCert,
    pub mesh_id: MeshId,
    /// Connexion au relais d'un AUTRE mesh (Contrats v35 E) : l'accord de fédération qui sert de preuve ; `cert` est alors le
    /// certificat de CE nœud dans son propre mesh et `mesh_id` celui du mesh du relais.
    pub proof: Option<mesh_core::federation::SignedAgreement>,
}

impl WssClient {
    /// `incoming` reçoit `(émetteur, charge)`.
    pub fn start(p: WssParams, incoming: mpsc::Sender<(NodeId, Vec<u8>)>) -> Self {
        let (tx, rx) = mpsc::channel::<(NodeId, Vec<u8>)>(1024);
        let (up_tx, up) = watch::channel(false);
        let task = tokio::spawn(run(p, rx, incoming, up_tx));
        Self { tx, up, task }
    }
}

async fn run(p: WssParams, mut rx: mpsc::Receiver<(NodeId, Vec<u8>)>, incoming: mpsc::Sender<(NodeId, Vec<u8>)>, up: watch::Sender<bool>) {
    let mut backoff = 1u64;
    loop {
        match session(&p, &mut rx, &incoming, &up).await {
            Ok(()) => backoff = 1,
            Err(e) => warn!(error = %format!("{e:#}"), url = %p.url, retry_s = backoff, "relais WSS : session échouée"),
        }
        let _ = up.send(false);
        while rx.try_recv().is_ok() {} // rien ne s'accumule hors connexion
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}

fn parse_url(url: &str) -> anyhow::Result<(bool, String, u16, String)> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        anyhow::bail!("URL de relais : ws:// ou wss:// attendu");
    };
    let (hostport, path) = rest.split_once('/').map_or((rest, "/relay".to_string()), |(h, p)| (h, format!("/{p}")));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h.to_string(), p.parse()?),
        _ => (hostport.to_string(), if tls { 443 } else { 80 }),
    };
    Ok((tls, host, port, path))
}

/// Connexion TCP : résolution, IPv4 d'abord, puis chaque adresse avec son propre délai
/// (une adresse IPv6 injoignable ne doit pas consommer tout le délai global).
async fn tcp_connect(host: &str, port: u16) -> anyhow::Result<tokio::net::TcpStream> {
    use anyhow::Context;
    // Dernières adresses résolues : si une sortie est active et que le DNS passe par elle, le relais doit pouvoir
    // se reconnecter même quand la résolution échoue (sinon on ne retrouve jamais le chemin vers la sortie).
    static LAST_ADDRS: Mutex<Vec<(String, Vec<SocketAddr>)>> = Mutex::new(Vec::new());
    let resolved: anyhow::Result<Vec<SocketAddr>> = async {
        Ok(tokio::time::timeout(Duration::from_secs(10), tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| anyhow::anyhow!("résolution DNS de {host} : délai dépassé"))?
            .with_context(|| format!("résolution DNS de {host}"))?
            .collect())
    }
    .await;
    let mut addrs = match resolved {
        Ok(a) if !a.is_empty() => {
            let mut c = LAST_ADDRS.lock().unwrap_or_else(|e| e.into_inner());
            c.retain(|(h, _)| h != host);
            c.push((host.to_string(), a.clone()));
            a
        }
        other => {
            let cached = LAST_ADDRS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(h, _)| h == host).map(|(_, a)| a.clone());
            match (cached, other) {
                (Some(a), _) => {
                    debug!(%host, "résolution DNS impossible : dernières adresses connues");
                    a
                }
                (None, Err(e)) => return Err(e),
                (None, Ok(_)) => anyhow::bail!("résolution DNS de {host} : aucune adresse"),
            }
        }
    };
    addrs.sort_by_key(|a| a.is_ipv6());
    let mut last = None;
    for a in addrs {
        match tokio::time::timeout(Duration::from_secs(5), connect_protected(a)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = Some(anyhow::anyhow!("connexion TCP à {a} : {e}")),
            Err(_) => last = Some(anyhow::anyhow!("connexion TCP à {a} : délai dépassé")),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("connexion TCP impossible")))
}

/// Connexion TCP dont le socket est protégé AVANT `connect` (contourne le tunnel : Linux `SO_MARK`, Android `protect`).
async fn connect_protected(a: SocketAddr) -> std::io::Result<tokio::net::TcpStream> {
    let sock = if a.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        if !crate::protect_fd(sock.as_raw_fd()) {
            return Err(std::io::Error::other("protection du socket TCP impossible"));
        }
    }
    sock.connect(a).await
}

async fn session(
    p: &WssParams,
    rx: &mut mpsc::Receiver<(NodeId, Vec<u8>)>,
    incoming: &mpsc::Sender<(NodeId, Vec<u8>)>,
    up: &watch::Sender<bool>,
) -> anyhow::Result<()> {
    let (tls, host, port, path) = parse_url(&p.url)?;
    let tcp = tcp_connect(&host, port).await?;
    let _ = tcp.set_nodelay(true);
    // Port omis quand c'est celui par défaut : l'en-tête Host reste `hôte` (routage des ingress).
    let default_port = if tls { 443 } else { 80 };
    let authority = if port == default_port { host.clone() } else { format!("{host}:{port}") };
    let req = format!("{}://{authority}{path}", if tls { "wss" } else { "ws" });
    use anyhow::Context;
    if tls {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.clone())?;
        let stream = tokio::time::timeout(Duration::from_secs(10), tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp))
            .await
            .map_err(|_| anyhow::anyhow!("TLS vers {host} : délai dépassé"))?
            .with_context(|| format!("TLS vers {host}"))?;
        let (ws, _) = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::client_async(req, stream))
            .await
            .map_err(|_| anyhow::anyhow!("poignée de main WebSocket : délai dépassé"))?
            .context("poignée de main WebSocket")?;
        pump(p, ws, rx, incoming, up).await
    } else {
        let (ws, _) = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::client_async(req, tcp))
            .await
            .map_err(|_| anyhow::anyhow!("poignée de main WebSocket : délai dépassé"))?
            .context("poignée de main WebSocket")?;
        pump(p, ws, rx, incoming, up).await
    }
}

async fn pump<S>(
    p: &WssParams,
    mut ws: tokio_tungstenite::WebSocketStream<S>,
    rx: &mut mpsc::Receiver<(NodeId, Vec<u8>)>,
    incoming: &mpsc::Sender<(NodeId, Vec<u8>)>,
    up: &watch::Sender<bool>,
) -> anyhow::Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let hello = match &p.proof {
        Some(ag) => build_hello_foreign(&p.identity, &p.cert, &p.mesh_id, mesh_core::now_secs(), ag)?,
        None => build_hello(&p.identity, &p.cert, &p.mesh_id, mesh_core::now_secs())?,
    };
    ws.send(Message::Binary(hello.into())).await?;
    match tokio::time::timeout(Duration::from_secs(5), ws.next()).await? {
        Some(Ok(Message::Binary(b))) if &b[..] == b"OK" => {}
        other => anyhow::bail!("accueil refusé par le relais : {other:?}"),
    }
    info!(url = %p.url, "relais WSS connecté");
    let _ = up.send(true);
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            out = rx.recv() => {
                let Some((dest, data)) = out else { return Ok(()) };
                let mut f = Vec::with_capacity(NODE_ID_LEN + data.len());
                f.extend_from_slice(&dest.0);
                f.extend_from_slice(&data);
                ws.send(Message::Binary(f.into())).await?;
            }
            m = ws.next() => match m {
                Some(Ok(Message::Binary(b))) if b.len() > NODE_ID_LEN => {
                    let mut s = [0u8; NODE_ID_LEN];
                    s.copy_from_slice(&b[..NODE_ID_LEN]);
                    let _ = incoming.try_send((NodeId(s), b[NODE_ID_LEN..].to_vec()));
                }
                Some(Ok(Message::Close(_))) | None => anyhow::bail!("relais fermé"),
                Some(Err(e)) => return Err(e.into()),
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => ws.send(Message::Ping(Vec::new().into())).await?,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_de_relais() {
        assert_eq!(parse_url("wss://mesh.mortier.live/relay").unwrap(), (true, "mesh.mortier.live".into(), 443, "/relay".into()));
        assert_eq!(parse_url("ws://10.0.0.1:8081/relay").unwrap(), (false, "10.0.0.1".into(), 8081, "/relay".into()));
        assert_eq!(parse_url("ws://h").unwrap().3, "/relay");
        assert!(parse_url("http://h/relay").is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sockets_virtuels_aller_retour() {
        let main = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        main.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        let shims = Shims::new(main.local_addr().unwrap().port(), tx);
        let id = NodeId([9; 16]);
        shims.inject(id, b"entrant");
        let created = shims.take_created();
        assert_eq!(created.len(), 1);
        let mut buf = [0u8; 64];
        let (n, from) = main.recv_from(&mut buf).unwrap();
        assert_eq!((&buf[..n], from), (&b"entrant"[..], created[0].1));
        main.send_to(b"sortant", created[0].1).unwrap();
        let (dest, data) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
        assert_eq!((dest, &data[..]), (id, &b"sortant"[..]));
    }
}
