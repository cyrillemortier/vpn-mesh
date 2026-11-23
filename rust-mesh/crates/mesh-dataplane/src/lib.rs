//! Moteur de données userspace : WireGuard (boringtun) + plan de contrôle Hello.

mod engine;
mod peer;
mod pump;
mod routing;
mod state;
mod status;
mod table;

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

pub use engine::Engine;
pub use status::{PeerStatus, Status};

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
}

pub trait Admission: Send + Sync + 'static {
    /// Appelé par le moteur de l'AUTORITÉ sur réception d'un JoinRequest valide
    /// (enveloppe et preuve de possession vérifiées ; l'invitation reste à vérifier).
    fn admit_online(
        &self,
        body: &mesh_core::JoinRequestBody,
        join: &mesh_proto::OnlineJoin,
    ) -> Result<mesh_core::AdmissionBundle, String>;
}

pub trait RouteSink: Send + Sync + 'static {
    /// Ensemble complet des sous-réseaux joignables via le mesh.
    fn set_routes(&self, routes: &[ipnet::Ipv4Net]);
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
