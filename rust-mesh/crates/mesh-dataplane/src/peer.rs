//! Pair, décisions d'upsert, anti-rejeu, indices (logique pure testable).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use boringtun::noise::Tunn;
use ipnet::Ipv4Net;
use mesh_core::{Key32, MemberCert, NodeId};
use mesh_proto::{MAX_ENDPOINTS, MAX_HINTS, PeerHint};

/// Sans réception depuis ce délai, l'endpoint n'est plus « actif ».
pub const ENDPOINT_ACTIVE: Duration = Duration::from_secs(15);
/// Délai sans réception WG au-delà duquel le pair n'est plus « connecté ».
pub const CONNECTED_WINDOW: Duration = Duration::from_secs(40);
pub const PUNCH_DURATION: Duration = Duration::from_secs(60);
const MAX_CANDIDATES: usize = 8;
const MAX_PUNCH: usize = 64;

pub struct Peer {
    pub node_id: NodeId,
    pub cert: MemberCert,
    pub index: u32,
    pub tunn: Tunn,
    pub allowed: Vec<Ipv4Net>,
    pub endpoint: Option<SocketAddr>,
    pub candidates: Vec<SocketAddr>,
    pub last_seen: Option<Instant>,
    pub last_wg_rx: Option<Instant>,
    pub up: bool,
}

/// Endpoint plausible (ni port 0, ni adresse non spécifiée/multicast).
pub fn valid_endpoint(a: &SocketAddr) -> bool {
    a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast()
}

impl Peer {
    pub fn new(cert: MemberCert, index: u32, tunn: Tunn) -> Self {
        Self {
            node_id: cert.node_id,
            allowed: crate::routing::allowed_ips(&cert),
            cert,
            index,
            tunn,
            endpoint: None,
            candidates: Vec::new(),
            last_seen: None,
            last_wg_rx: None,
            up: false,
        }
    }

    pub fn endpoint_active(&self, now: Instant) -> bool {
        self.endpoint.is_some()
            && self.last_seen.is_some_and(|t| now.duration_since(t) < ENDPOINT_ACTIVE)
    }

    pub fn is_connected(&self, now: Instant) -> bool {
        self.tunn.stats().0.is_some()
            && self.last_wg_rx.is_some_and(|t| now.duration_since(t) < CONNECTED_WINDOW)
    }

    pub fn add_candidate(&mut self, a: SocketAddr) {
        if !valid_endpoint(&a) || self.candidates.contains(&a) {
            return;
        }
        if self.candidates.len() >= MAX_CANDIDATES {
            self.candidates.remove(0);
        }
        self.candidates.push(a);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum UpsertAction {
    Create,
    /// Clé WG changée : nouveau Tunn.
    Recreate,
    /// Serial supérieur, même clé : met à jour cert/routes.
    UpdateCert,
    /// Identique ou plus ancien.
    Ignore,
}

pub fn decide_upsert(existing: Option<(u64, Key32)>, new: &MemberCert) -> UpsertAction {
    match existing {
        None => UpsertAction::Create,
        Some((serial, key)) => {
            if new.serial < serial {
                UpsertAction::Ignore
            } else if key != new.wg_key {
                if new.serial > serial {
                    UpsertAction::Recreate
                } else {
                    UpsertAction::Ignore
                }
            } else if new.serial > serial {
                UpsertAction::UpdateCert
            } else {
                UpsertAction::Ignore
            }
        }
    }
}

/// Anti-rejeu : timestamp strictement croissant par émetteur.
#[derive(Default)]
pub struct ReplayGuard {
    last: HashMap<NodeId, u64>,
}

impl ReplayGuard {
    pub fn accept(&mut self, id: NodeId, ts: u64) -> bool {
        match self.last.get(&id) {
            Some(&l) if ts <= l => false,
            _ => {
                self.last.insert(id, ts);
                true
            }
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct HintPlan {
    pub known: Vec<(NodeId, Vec<SocketAddr>)>,
    pub unknown: Vec<SocketAddr>,
}

pub fn plan_hints(
    hints: &[PeerHint],
    self_id: &NodeId,
    sender: &NodeId,
    is_known: impl Fn(&NodeId) -> bool,
) -> HintPlan {
    let mut plan = HintPlan::default();
    for h in hints.iter().take(MAX_HINTS) {
        if &h.node_id == self_id || &h.node_id == sender {
            continue;
        }
        let eps: Vec<SocketAddr> =
            h.endpoints.iter().filter(|e| valid_endpoint(e)).take(MAX_ENDPOINTS).copied().collect();
        if eps.is_empty() {
            continue;
        }
        if is_known(&h.node_id) {
            plan.known.push((h.node_id, eps));
        } else {
            plan.unknown.extend(eps);
        }
    }
    plan
}

/// Cibles à « puncher » avec expiration.
#[derive(Default)]
pub struct PunchSet {
    targets: HashMap<SocketAddr, Instant>,
}

impl PunchSet {
    pub fn add(&mut self, a: SocketAddr, now: Instant) {
        if self.targets.len() >= MAX_PUNCH && !self.targets.contains_key(&a) {
            return;
        }
        self.targets.insert(a, now + PUNCH_DURATION);
    }
    pub fn remove(&mut self, a: &SocketAddr) {
        self.targets.remove(a);
    }
    pub fn active(&mut self, now: Instant) -> Vec<SocketAddr> {
        self.targets.retain(|_, exp| *exp > now);
        self.targets.keys().copied().collect()
    }
}

/// Allocation d'indices incrémentaux (1..2^24).
pub fn alloc_index(next: &mut u32, used: impl Fn(u32) -> bool) -> u32 {
    const MAX: u32 = 1 << 24;
    loop {
        if *next == 0 || *next >= MAX {
            *next = 1;
        }
        let i = *next;
        *next += 1;
        if !used(i) {
            return i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn cert(serial: u64, key: u8) -> MemberCert {
        MemberCert {
            version: 1,
            mesh_id: mesh_core::MeshId([1; 16]),
            node_id: NodeId([2; 16]),
            name: "n".into(),
            identity_key: Key32([3; 32]),
            wg_key: Key32([key; 32]),
            mesh_ip: Ipv4Addr::new(10, 73, 0, 2),
            routes: vec![],
            roles: vec![],
            serial,
            issued_at: 0,
            expires_at: None,
        }
    }

    #[test]
    fn upsert_decisions() {
        let k = Key32([4; 32]);
        assert_eq!(decide_upsert(None, &cert(1, 4)), UpsertAction::Create);
        assert_eq!(decide_upsert(Some((1, k)), &cert(1, 4)), UpsertAction::Ignore);
        assert_eq!(decide_upsert(Some((1, k)), &cert(2, 4)), UpsertAction::UpdateCert);
        assert_eq!(decide_upsert(Some((1, k)), &cert(2, 5)), UpsertAction::Recreate);
        assert_eq!(decide_upsert(Some((2, k)), &cert(1, 5)), UpsertAction::Ignore);
    }

    #[test]
    fn replay() {
        let mut g = ReplayGuard::default();
        let id = NodeId([1; 16]);
        assert!(g.accept(id, 10));
        assert!(!g.accept(id, 10));
        assert!(!g.accept(id, 9));
        assert!(g.accept(id, 11));
        assert!(g.accept(NodeId([2; 16]), 1));
    }

    #[test]
    fn hints() {
        let me = NodeId([1; 16]);
        let sender = NodeId([2; 16]);
        let known = NodeId([3; 16]);
        let unk = NodeId([4; 16]);
        let ep = |s: &str| s.parse::<SocketAddr>().unwrap();
        let hints = vec![
            PeerHint { node_id: me, endpoints: vec![ep("1.1.1.1:1")] },
            PeerHint { node_id: sender, endpoints: vec![ep("1.1.1.2:1")] },
            PeerHint { node_id: known, endpoints: vec![ep("1.1.1.3:1"), ep("0.0.0.0:5")] },
            PeerHint { node_id: unk, endpoints: vec![ep("1.1.1.4:1")] },
        ];
        let plan = plan_hints(&hints, &me, &sender, |id| *id == known);
        assert_eq!(plan.known, vec![(known, vec![ep("1.1.1.3:1")])]);
        assert_eq!(plan.unknown, vec![ep("1.1.1.4:1")]);
    }

    #[test]
    fn index_alloc() {
        let mut n = 1;
        assert_eq!(alloc_index(&mut n, |_| false), 1);
        assert_eq!(alloc_index(&mut n, |i| i == 2), 3);
        let mut n = (1 << 24) - 1;
        assert_eq!(alloc_index(&mut n, |_| false), (1 << 24) - 1);
        assert_eq!(alloc_index(&mut n, |_| false), 1);
    }
}
