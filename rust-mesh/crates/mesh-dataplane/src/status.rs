//! Types de statut et écriture atomique.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;

use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Status {
    pub mesh_name: String,
    pub node_id: String,
    pub node_name: String,
    pub mesh_ip: Option<Ipv4Addr>,
    pub listen_port: u16,
    pub observed_endpoints: Vec<SocketAddr>,
    pub local_endpoints: Vec<SocketAddr>,
    pub peers: Vec<PeerStatus>,
    pub updated_at: u64,
    /// Version de la liste de révocation appliquée (0 = aucune).
    #[serde(default)]
    pub crl_version: u64,
    /// Série et expiration du certificat de CE nœud (suit les renouvellements).
    #[serde(default)]
    pub cert_serial: u64,
    #[serde(default)]
    pub cert_expires_at: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PeerStatus {
    pub node_id: String,
    pub name: String,
    pub mesh_ip: Option<Ipv4Addr>,
    pub endpoint: Option<SocketAddr>,
    pub state: String,
    pub last_handshake_secs: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub rtt_ms: Option<u32>,
    pub routes: Vec<Ipv4Net>,
}

/// Écrit tmp puis renomme.
pub fn write_status_file(path: &Path, status: &Status) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(status).map_err(std::io::Error::other)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_roundtrip() {
        let dir = std::env::temp_dir().join(format!("mesh-dp-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("status.json");
        let s = Status { mesh_name: "m".into(), ..Default::default() };
        write_status_file(&p, &s).unwrap();
        let back: Status = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(back.mesh_name, "m");
        assert!(!dir.join("status.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
