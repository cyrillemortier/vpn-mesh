//! Moteur de données userspace : WireGuard (boringtun) + plan de contrôle Hello.

pub mod dns;
mod engine;
pub mod exit;
mod peer;
mod pump;
mod relay;
mod routing;
mod state;
mod status;
mod table;

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

pub use dns::DnsConfig;
pub use engine::Engine;
pub use exit::{ExitRouting, ExitSelection};
pub use mesh_proto::ExitOffer;
pub use relay::RelayOut;
pub use status::{Edge, ExitNodeStatus, PeerStatus, Status, path_kind};

pub struct EngineConfig {
    pub mesh: mesh_core::MeshParams,
    pub node_id: mesh_core::NodeId,
    pub identity: Arc<mesh_crypto::DeviceIdentity>,
    pub wg: mesh_crypto::WgKeys,
    pub cert: mesh_core::SignedCert,
    pub seeds: Vec<String>,
    pub persistent_keepalive: u16,
    pub status_file: Option<PathBuf>,
    /// Présent uniquement sur l'autorité : traite les JoinRequest en ligne.
    pub admission: Option<Arc<dyn Admission>>,
    /// Liste de révocation persistée au démarrage (déjà vérifiée par l'appelant ; revérifiée ici).
    pub revocations: Option<mesh_core::SignedRevocationList>,
    /// Persistance des listes de révocation / certificats renouvelés reçus à chaud.
    pub persist: Option<Arc<dyn Persist>>,
    /// Commandes du démon vers le moteur (poussée d'une nouvelle liste sur l'autorité).
    pub commands: Option<tokio::sync::mpsc::UnboundedReceiver<EngineCmd>>,
    /// URL du relais WSS (`wss://hôte/relay`, `MESH_RELAY_URL`) : chemin de repli sans UDP.
    pub relay_url: Option<String>,
    /// URL publique du relais WSS que CE nœud annonce dans ses Hello (autorité : dérivée de `MESH_PUBLIC_URL`, Contrats v9).
    pub announce_relay_url: Option<String>,
    /// Certificat de l'autorité connu dès le départ (bundle d'admission, Contrats v9) : l'autorité est un pair d'emblée.
    pub authority_cert: Option<mesh_core::SignedCert>,
    /// Réseaux internes (Contrats v9) : un nœud dont une adresse locale y tombe ne publie pas son endpoint public.
    pub internal_cidrs: Vec<ipnet::Ipv4Net>,
    /// Relais WSS hébergé par CE nœud (démon avec `MESH_RELAY_WS=on`).
    pub relay_out: Option<Arc<dyn RelayOut>>,
    /// Offre de sortie locale (Contrats v12) : annoncée dans le Hello seulement si le certificat porte le rôle `exit`.
    pub exit_offer: Option<ExitOffer>,
    /// Sortie choisie sur ce client (persistée dans `node.toml`).
    pub exit: ExitSelection,
    /// La route par défaut vers la sortie est déjà en place au démarrage (Android : `VpnService` construit avec `0.0.0.0/0`) :
    /// le moteur ne la retire qu'après le délai de grâce sans sortie joignable (sans kill switch).
    pub exit_route_assumed: bool,
    /// Réplique d'autorité (Contrats v11) : clé d'autorité qui signe JoinResponse et RenewResponse à la place de l'identité du nœud
    /// (chaque réplique garde sa propre identité de nœud). Absent : l'identité du nœud signe (autorité unique, membres).
    pub authority_signer: Option<Arc<mesh_crypto::DeviceIdentity>>,
    /// DNS du mesh (Contrats v20) : résolveur intégré sur l'adresse magique, décidé par `mesh-node` (défaut : désactivé).
    pub dns: DnsConfig,
    /// IPv6 dans le mesh (Contrats v21) : routage des paquets IPv6 vers les adresses déduites des pairs, AAAA du DNS. `false` : IPv4 seul.
    pub ipv6: bool,
}

pub enum EngineCmd {
    /// Nouvelle liste (déjà signée et persistée par l'autorité) : l'appliquer et la pousser à tous les pairs.
    Revocations(mesh_core::SignedRevocationList),
    /// Trame d'un client accroché à notre relais WSS, à destination d'un autre nœud (ou de nous : `dest` nul ou notre id).
    RelayFromClient { src: mesh_core::NodeId, dest: mesh_core::NodeId, payload: Vec<u8> },
    /// Choix de la sortie, appliqué à chaud (routes du moteur et du système) sans redémarrage.
    SetExit(ExitSelection),
    /// Redemande un certificat à l'autorité tout de suite (après `mesh grant` : prise en compte d'un nouveau rôle).
    RenewNow,
    /// Recharge le certificat propre déjà écrit sur disque (auto-attribution d'un rôle sur l'autorité locale).
    ReloadCert(mesh_core::SignedCert),
}

/// Stockage durable côté nœud (écrit avant d'appliquer, pour survivre à un redémarrage).
pub trait Persist: Send + Sync + 'static {
    fn save_revocations(&self, crl: &mesh_core::SignedRevocationList) -> Result<(), String>;
    fn save_cert(&self, cert: &mesh_core::SignedCert) -> Result<(), String>;
    /// Contexte du mesh persisté (Contrats v13), relu au démarrage et, sur l'autorité, à chaque tick. Défaut : aucun.
    fn load_context(&self) -> Option<mesh_core::SignedContext> {
        None
    }
    /// Contexte du mesh plus récent, déjà vérifié par le moteur (Contrats v13). Défaut : rien.
    fn save_context(&self, _ctx: &mesh_core::SignedContext) -> Result<(), String> {
        Ok(())
    }
    /// Certificat de l'autorité appris (Hello) alors que le bundle n'en portait pas (Contrats v9).
    fn save_authority_cert(&self, _cert: &mesh_core::SignedCert) -> Result<(), String> {
        Ok(())
    }
    /// URL de relais apprise de l'autorité (Contrats v9) ; à écrire dans `node.toml` si aucune n'y figure.
    fn save_relay_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Erreur renvoyée par `Engine::run` quand ce nœud apprend qu'il est lui-même révoqué.
#[derive(Debug)]
pub struct Revoked {
    pub reason: String,
}

impl std::fmt::Display for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ce nœud a été révoqué par l'autorité (motif : {})", self.reason)
    }
}

impl std::error::Error for Revoked {}

pub trait Admission: Send + Sync + 'static {
    /// Appelé par le moteur de l'AUTORITÉ sur réception d'un JoinRequest valide
    /// (enveloppe et preuve de possession vérifiées ; l'invitation reste à vérifier).
    fn admit_online(
        &self,
        body: &mesh_core::JoinRequestBody,
        join: &mesh_proto::OnlineJoin,
    ) -> Result<mesh_core::AdmissionBundle, String>;

    /// Renouvellement : `cert` est le certificat courant, déjà vérifié (signature, mesh,
    /// non expiré, preuve de possession de la clé d'identité). Refuse les nœuds révoqués ou inconnus.
    fn renew(&self, _cert: &mesh_core::MemberCert) -> Result<mesh_core::SignedCert, String> {
        Err("renouvellement non supporté".into())
    }

    /// Liste de révocation courante de l'autorité (persistée) : après une admission qui a remplacé d'anciennes
    /// identités (Contrats v10), le moteur l'applique et la diffuse. Défaut : rien.
    fn current_revocations(&self) -> Option<mesh_core::SignedRevocationList> {
        None
    }
}

pub trait RouteSink: Send + Sync + 'static {
    /// Ensemble complet des sous-réseaux joignables via le mesh.
    fn set_routes(&self, routes: &[ipnet::Ipv4Net]);
    /// Route par défaut et DNS de la sortie choisie (Contrats v12). Par défaut : sans effet (Android : Kotlin).
    fn set_exit(&self, _routing: &ExitRouting) {}
}

/// Appelé sur chaque socket TCP sortant du démon (relais WSS) AVANT la connexion : le socket doit contourner le
/// tunnel, sinon il boucle dedans quand une sortie est active. Linux : `SO_MARK` ; Android : `VpnService.protect`.
#[cfg(unix)]
pub type SocketProtect = Arc<dyn Fn(std::os::fd::RawFd) -> bool + Send + Sync>;

#[cfg(unix)]
static PROTECT: std::sync::OnceLock<SocketProtect> = std::sync::OnceLock::new();

/// Installe le crochet de protection des sockets (une seule fois par processus).
#[cfg(unix)]
pub fn set_socket_protect(f: SocketProtect) {
    let _ = PROTECT.set(f);
}

/// Protège `fd` si un crochet est installé ; faux si le crochet a échoué.
#[cfg(unix)]
pub(crate) fn protect_fd(fd: std::os::fd::RawFd) -> bool {
    PROTECT.get().is_none_or(|f| f(fd))
}

pub struct NoRoutes;
impl RouteSink for NoRoutes {
    fn set_routes(&self, _routes: &[ipnet::Ipv4Net]) {}
}

/// Adresse locale sortante (sans envoi), port remplacé par `port`.
pub fn local_endpoints(port: u16) -> Vec<SocketAddr> {
    let probe = || -> std::io::Result<IpAddr> {
        let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
        s.connect("192.0.2.1:9")?;
        Ok(s.local_addr()?.ip())
    };
    match probe() {
        Ok(ip) if !ip.is_unspecified() => vec![SocketAddr::new(ip, port)],
        _ => Vec::new(),
    }
}
