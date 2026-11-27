//! Table de pairs publiée par le thread de contrôle et lue par les threads de données.
//! Le contrôle reconstruit un instantané immuable à chaque changement (pair ajouté/retiré,
//! allowed IPs, index) ; les threads de données le relisent une fois par lot (compteur de version).

// Lu seulement par le chemin rapide Linux (`pump::linux`) : code mort ailleurs (Android, macOS, Windows).
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use ipnet::Ipv4Net;
use mesh_core::NodeId;

use crate::peer::Shared;

pub struct DataPeer {
    pub id: NodeId,
    pub shared: Arc<Shared>,
    pub allowed: Vec<Ipv4Net>,
    /// IPv6 du pair dans le mesh (Contrats v21) : seule source IPv6 acceptée de ce pair ; `None` si l'IPv6 est coupé.
    pub ip6: Option<Ipv6Addr>,
    /// Ce pair porte actuellement la route par défaut IPv6 `::/0` (Contrats v36) : autorisé à renvoyer des sources IPv6 publiques.
    pub v6_exit: bool,
    /// Services de ce nœud que ce pair peut joindre (bits `1 << SVC_*`, Contrats v29/v30).
    pub svc_ok: u8,
    /// Filtre d'un pair d'un autre mesh (Contrats v33) ; `None` pour un pair du mesh.
    pub fed: Option<Arc<crate::fedlink::Policy>>,
}

#[derive(Default)]
pub struct DataTable {
    pub peers: Vec<DataPeer>,
    /// (préfixe, index dans `peers`), plus long préfixe d'abord.
    routes: Vec<(Ipv4Net, usize)>,
    by_index: HashMap<u32, usize>,
    /// IPv6 du mesh -> index dans `peers`.
    v6: HashMap<Ipv6Addr, usize>,
    /// Index dans `peers` des sorties actives portant `::/0` (Contrats v36).
    v6_default: Vec<usize>,
    /// Préfixes ULA locaux et fédérés (ne partent jamais vers la sortie Internet).
    v6_local: Vec<ipnet::Ipv6Net>,
    /// Filtre des services protégés de ce nœud (SSH v29, écran v30) : `None` si aucune capacité n'est annoncée.
    pub services: Option<crate::services::ServiceGuard>,
}

impl DataTable {
    /// Vrai si `pkt`, venant du pair `pi`, doit être abandonné : pair étranger visant autre chose que ce que l'accord exporte
    /// (Contrats v33), ou service protégé de ce nœud sans autorisation (Contrats v29/v30).
    pub fn service_denied(&self, pi: usize, pkt: &[u8]) -> bool {
        self.peers[pi].fed.as_ref().is_some_and(|f| f.denies(pkt)) || self.services.is_some_and(|g| g.denies(self.peers[pi].svc_ok, pkt))
    }

    /// Source IPv6 `sip` autorisée en réception depuis le pair `pi` : son adresse `/128` dans le mesh, ou une adresse
    /// publique hors ULA locaux si ce pair est une sortie IPv6 active (Contrats v36).
    pub fn ip6_allowed(&self, pi: usize, sip: Ipv6Addr) -> bool {
        self.peers[pi].ip6 == Some(sip)
            || (self.peers[pi].v6_exit && crate::fedlink::is_public_v6(sip) && !self.v6_local.iter().any(|n| n.contains(&sip)))
    }
}

impl DataTable {
    pub fn new(
        peers: Vec<DataPeer>,
        indices: Vec<u32>,
        routes: impl Iterator<Item = (Ipv4Net, NodeId)>,
    ) -> Self {
        let by_id: HashMap<NodeId, usize> = peers.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        let routes = routes.filter_map(|(n, id)| by_id.get(&id).map(|i| (n, *i))).collect();
        let by_index = indices.into_iter().enumerate().map(|(i, x)| (x, i)).collect();
        let v6 = peers.iter().enumerate().filter_map(|(i, p)| p.ip6.map(|a| (a, i))).collect();
        Self { peers, routes, by_index, v6, v6_default: Vec::new(), v6_local: Vec::new(), services: None }
    }

    pub fn with_v6_exit(mut self, exits: &[NodeId], local_ulas: Vec<ipnet::Ipv6Net>) -> Self {
        self.v6_default = exits
            .iter()
            .filter_map(|id| self.peers.iter().position(|p| &p.id == id))
            .collect();
        self.v6_local = local_ulas;
        self
    }

    #[cfg(test)]
    pub fn lookup(&self, dst: Ipv4Addr) -> Option<usize> {
        self.routes.iter().find(|(n, _)| n.contains(&dst)).map(|(_, i)| *i)
    }

    /// Voir `RouteTable::lookup_flow` : répartition par flux entre plusieurs pairs portant la route par défaut.
    pub fn lookup_flow(&self, dst: Ipv4Addr, flow: impl FnOnce() -> u64) -> Option<usize> {
        let (n, i) = self.routes.iter().find(|(n, _)| n.contains(&dst))?;
        if n.prefix_len() == 0 && self.routes.iter().filter(|(m, _)| m.prefix_len() == 0).nth(1).is_some() {
            let pick = crate::exit::pick_flow(flow(), self.routes.iter().filter(|(m, _)| m.prefix_len() == 0).map(|(_, j)| self.peers[*j].id))?;
            return self.routes.iter().find(|(m, j)| m.prefix_len() == 0 && self.peers[*j].id == pick).map(|(_, j)| *j);
        }
        Some(*i)
    }

    #[allow(dead_code)]
    pub fn lookup6(&self, dst: Ipv6Addr) -> Option<usize> {
        self.lookup6_flow(dst, || 0)
    }

    /// Voir `RouteTable::lookup6_flow` : pair `/128` d'abord, puis sortie(s) IPv6 par défaut pour une destination publique.
    pub fn lookup6_flow(&self, dst: Ipv6Addr, flow: impl FnOnce() -> u64) -> Option<usize> {
        if let Some(&i) = self.v6.get(&dst) {
            return Some(i);
        }
        if self.v6_local.iter().any(|n| n.contains(&dst)) || !crate::fedlink::is_public_v6(dst) {
            return None;
        }
        if self.v6_default.is_empty() {
            return None;
        }
        if self.v6_default.len() == 1 {
            return Some(self.v6_default[0]);
        }
        let pick = crate::exit::pick_flow(flow(), self.v6_default.iter().map(|j| self.peers[*j].id))?;
        self.v6_default.iter().copied().find(|j| self.peers[*j].id == pick)
    }

    pub fn by_index(&self, idx: u32) -> Option<usize> {
        self.by_index.get(&idx).copied()
    }
}

#[derive(Default)]
pub struct Publish {
    version: AtomicU64,
    table: RwLock<Arc<DataTable>>,
}

impl Publish {
    pub fn set(&self, t: DataTable) {
        *self.table.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(t);
        self.version.fetch_add(1, Ordering::Release);
    }
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
    pub fn snapshot(&self) -> Arc<DataTable> {
        self.table.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Lecteur avec cache : ne prend le verrou que si la version a changé.
pub struct Reader {
    publish: Arc<Publish>,
    seen: u64,
    cur: Arc<DataTable>,
}

impl Reader {
    pub fn new(publish: Arc<Publish>) -> Self {
        let seen = publish.version();
        let cur = publish.snapshot();
        Self { publish, seen, cur }
    }
    pub fn get(&mut self) -> Arc<DataTable> {
        let v = self.publish.version();
        if v != self.seen {
            self.cur = self.publish.snapshot();
            self.seen = v;
        }
        self.cur.clone()
    }
}
