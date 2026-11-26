//! Table de routage (plus long préfixe) et allowed IPs.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};

use ipnet::Ipv4Net;
use mesh_core::{MemberCert, NodeId};

/// Allowed IPs d'un pair : mesh_ip/32 + routes de son certificat.
pub fn allowed_ips(cert: &MemberCert) -> Vec<Ipv4Net> {
    let mut v = Vec::with_capacity(1 + cert.routes.len());
    if let Ok(n) = Ipv4Net::new(cert.mesh_ip, 32) {
        v.push(n);
    }
    v.extend(cert.routes.iter().copied());
    v
}

pub fn ip_allowed(allowed: &[Ipv4Net], ip: Ipv4Addr) -> bool {
    allowed.iter().any(|n| n.contains(&ip))
}

/// Table triée par longueur de préfixe décroissante.
#[derive(Default, Debug, Clone)]
pub struct RouteTable {
    entries: Vec<(Ipv4Net, NodeId)>,
    /// IPv6 du mesh (Contrats v21) : une adresse (/128) par pair, déduite de son IPv4 ; pas de route IPv6 annoncée.
    v6: HashMap<Ipv6Addr, NodeId>,
}

impl RouteTable {
    pub fn from_entries(mut entries: Vec<(Ipv4Net, NodeId)>) -> Self {
        entries.sort_by(|a, b| {
            b.0.prefix_len()
                .cmp(&a.0.prefix_len())
                .then(a.1.cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        Self { entries, v6: HashMap::new() }
    }

    /// Ajoute les adresses IPv6 des pairs.
    pub fn with_v6(mut self, v6: impl IntoIterator<Item = (Ipv6Addr, NodeId)>) -> Self {
        self.v6 = v6.into_iter().collect();
        self
    }

    pub fn lookup6(&self, ip: Ipv6Addr) -> Option<NodeId> {
        self.v6.get(&ip).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Ipv4Net, NodeId)> + '_ {
        self.entries.iter().copied()
    }

    #[cfg(test)]
    pub fn lookup(&self, ip: Ipv4Addr) -> Option<NodeId> {
        self.entries.iter().find(|(n, _)| n.contains(&ip)).map(|(_, id)| *id)
    }

    /// Comme `lookup`, mais la route par défaut portée par PLUSIEURS pairs (répartition de charge sur les sorties,
    /// Contrats v26) est départagée par le hachage du flux (`flow`, évalué seulement dans ce cas).
    pub fn lookup_flow(&self, ip: Ipv4Addr, flow: impl FnOnce() -> u64) -> Option<NodeId> {
        let (n, id) = self.entries.iter().find(|(n, _)| n.contains(&ip))?;
        if n.prefix_len() == 0 && self.entries.iter().filter(|(m, _)| m.prefix_len() == 0).nth(1).is_some() {
            return crate::exit::pick_flow(flow(), self.entries.iter().filter(|(m, _)| m.prefix_len() == 0).map(|(_, i)| *i));
        }
        Some(*id)
    }
}

/// Routes à installer dans l'OS : routes des pairs hors address_space et hors routes locales.
pub fn compute_sink_routes<'a>(
    peer_routes: impl Iterator<Item = &'a Ipv4Net>,
    space: &Ipv4Net,
    local: &[Ipv4Net],
) -> Vec<Ipv4Net> {
    let mut v: Vec<Ipv4Net> = peer_routes
        .filter(|r| !space.contains(*r) && !local.iter().any(|l| l.contains(*r)))
        .copied()
        .collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(s: &str) -> Ipv4Net {
        s.parse().unwrap()
    }

    #[test]
    fn longest_prefix() {
        let a = NodeId([1; 16]);
        let b = NodeId([2; 16]);
        let t = RouteTable::from_entries(vec![
            (net("192.168.0.0/16"), a),
            (net("192.168.1.0/24"), b),
            (net("10.73.0.2/32"), a),
        ]);
        assert_eq!(t.lookup("192.168.1.5".parse().unwrap()), Some(b));
        assert_eq!(t.lookup("192.168.2.5".parse().unwrap()), Some(a));
        assert_eq!(t.lookup("10.73.0.2".parse().unwrap()), Some(a));
        assert_eq!(t.lookup("8.8.8.8".parse().unwrap()), None);
    }

    #[test]
    fn route_ipv6_par_adresse() {
        let (a, b) = (NodeId([1; 16]), NodeId([2; 16]));
        let (ia, ib): (Ipv6Addr, Ipv6Addr) = ("fd00::a49:2".parse().unwrap(), "fd00::a49:3".parse().unwrap());
        let t = RouteTable::default().with_v6([(ia, a), (ib, b)]);
        assert_eq!(t.lookup6(ia), Some(a));
        assert_eq!(t.lookup6(ib), Some(b));
        assert_eq!(t.lookup6("fd00::a49:4".parse().unwrap()), None);
        assert_eq!(t.lookup6("2001:db8::1".parse().unwrap()), None, "pas de route par défaut IPv6");
    }

    #[test]
    fn sortie_par_defaut_et_routes_specifiques() {
        let (exit, sub, peer) = (NodeId([1; 16]), NodeId([2; 16]), NodeId([3; 16]));
        let t = RouteTable::from_entries(vec![
            (net("0.0.0.0/0"), exit),
            (net("10.73.0.0/16"), peer),
            (net("192.168.60.0/24"), sub),
        ]);
        assert_eq!(t.lookup("8.8.8.8".parse().unwrap()), Some(exit));
        assert_eq!(t.lookup("10.73.4.4".parse().unwrap()), Some(peer), "le mesh reste sur son pair");
        assert_eq!(t.lookup("192.168.60.9".parse().unwrap()), Some(sub), "le sous-réseau reste sur son routeur");
        // le 0.0.0.0/0 de la sortie n'est jamais une route système « sous-réseau de pair »
        let r = [net("0.0.0.0/0"), net("192.168.60.0/24")];
        let out = compute_sink_routes(r.iter().filter(|n| n.prefix_len() > 0), &net("10.73.0.0/16"), &[]);
        assert_eq!(out, vec![net("192.168.60.0/24")]);
    }

    #[test]
    fn sink_routes_filtering() {
        let space = net("10.73.0.0/16");
        let rs = [net("10.73.5.0/24"), net("192.168.1.0/24"), net("172.16.0.0/12"), net("192.168.1.0/24")];
        let out = compute_sink_routes(rs.iter(), &space, &[net("172.16.0.0/12")]);
        assert_eq!(out, vec![net("192.168.1.0/24")]);
    }
}
