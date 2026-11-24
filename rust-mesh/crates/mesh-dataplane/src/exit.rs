//! Nœud de sortie (Contrats v11-exit) : logique pure, sans E/S.
//!
//! - garde de rôle : une offre `exit` n'est retenue que si le certificat vérifié de l'émetteur porte le rôle `exit` ;
//! - décision « le trafic Internet passe-t-il par la route système du tunnel ? » (kill switch, repli direct) ;
//! - calcul des exclusions du réseau local (`allow_lan`) et du complémentaire pour Android < 13.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use ipnet::Ipv4Net;
use mesh_core::{MemberCert, NodeId};
use mesh_proto::ExitOffer;

/// Sans pair de sortie joignable depuis ce délai (et sans kill switch), le trafic repasse en direct.
pub const EXIT_GRACE: Duration = Duration::from_secs(15);

/// Choix de l'utilisateur sur un client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitSelection {
    /// Nœud de sortie choisi (`None` : aucune sortie).
    pub node: Option<NodeId>,
    /// Sortie injoignable : bloquer l'Internet au lieu de repasser en direct.
    pub kill_switch: bool,
    /// Les réseaux locaux restent hors du tunnel.
    pub allow_lan: bool,
}

impl Default for ExitSelection {
    fn default() -> Self {
        Self { node: None, kill_switch: false, allow_lan: true }
    }
}

/// Demande faite à la plateforme (routes système) ; `default_route == false` : trafic en direct.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExitRouting {
    /// Route par défaut du système via l'interface du mesh.
    pub default_route: bool,
    /// Résolveur DNS à utiliser à travers le tunnel (annoncé par la sortie).
    pub dns: Option<IpAddr>,
    pub allow_lan: bool,
}

/// Garde de rôle : l'offre n'est retenue que si le certificat vérifié a le rôle `exit` et si elle relaie l'IPv4.
pub fn accept_offer(cert: &MemberCert, offer: Option<&ExitOffer>) -> Option<ExitOffer> {
    let o = offer?;
    (cert.can_exit() && o.v4).then(|| ExitOffer {
        v4: true,
        // Le plan de données ne porte pas IPv6 : on n'en tient pas compte.
        v6: false,
        dns: o.dns.filter(|ip| !ip.is_unspecified() && !ip.is_multicast()),
    })
}

/// Le trafic Internet doit-il suivre la route par défaut du tunnel ?
///
/// - rien de choisi : non ;
/// - kill switch : oui, toujours (une sortie injoignable bloque l'Internet) ;
/// - sinon : oui si la sortie est joignable, et on y reste `EXIT_GRACE` après sa disparition (évite le battement).
pub fn route_wanted(selected: bool, kill_switch: bool, exit_ok: bool, currently_on: bool, down_for: Option<Duration>) -> bool {
    selected && (kill_switch || exit_ok || (currently_on && down_for.is_some_and(|d| d < EXIT_GRACE)))
}

/// Réseaux qui restent hors du tunnel avec `allow_lan` : RFC 1918, lien local, CGNAT, multicast.
pub fn lan_ranges() -> Vec<Ipv4Net> {
    ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "100.64.0.0/10", "224.0.0.0/4"]
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// Exclusions du tunnel pour une sortie : les réseaux locaux si `allow_lan`, MOINS ce qui doit rester dans le tunnel
/// (`keep` : espace d'adresses du mesh et routes de sous-réseaux des pairs, qui gardent leur pair par le plus long préfixe).
/// L'exclusion d'un réseau qui en contient un à garder est scindée pour ne pas l'avaler.
pub fn lan_exclusions(allow_lan: bool, keep: &[Ipv4Net]) -> Vec<Ipv4Net> {
    if !allow_lan {
        return Vec::new();
    }
    let mut out = Vec::new();
    for r in lan_ranges() {
        out.extend(subtract(r, keep));
    }
    out.sort();
    out.dedup();
    out
}

/// `net` privé des sous-réseaux de `holes` (résultat : liste de préfixes disjoints).
fn subtract(net: Ipv4Net, holes: &[Ipv4Net]) -> Vec<Ipv4Net> {
    if holes.iter().any(|h| h.contains(&net)) {
        return Vec::new();
    }
    if !holes.iter().any(|h| net.contains(h)) {
        return vec![net];
    }
    let Ok(mut halves) = net.subnets(net.prefix_len() + 1).map(|it| it.collect::<Vec<_>>()) else {
        return vec![net];
    };
    halves.drain(..).flat_map(|h| subtract(h, holes)).collect()
}

/// Complémentaire de `excluded` dans 0.0.0.0/0 : routes à ajouter pour tout envoyer dans le tunnel SAUF `excluded`
/// (Android < 13, sans `excludeRoute`). Préfixes disjoints, triés.
pub fn complement(excluded: &[Ipv4Net]) -> Vec<Ipv4Net> {
    fn go(net: Ipv4Net, excl: &[Ipv4Net], out: &mut Vec<Ipv4Net>) {
        if excl.iter().any(|e| e.contains(&net)) {
            return;
        }
        if !excl.iter().any(|e| net.contains(e)) {
            out.push(net);
            return;
        }
        if let Ok(it) = net.subnets(net.prefix_len() + 1) {
            for h in it {
                go(h, excl, out);
            }
        }
    }
    let mut out = Vec::new();
    go(Ipv4Net::new(Ipv4Addr::UNSPECIFIED, 0).expect("0.0.0.0/0"), excluded, &mut out);
    out.sort();
    out
}

/// `0.0.0.0/0`.
pub fn default_net() -> Ipv4Net {
    Ipv4Net::new(Ipv4Addr::UNSPECIFIED, 0).expect("0.0.0.0/0")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::{Key32, MeshId};

    fn net(s: &str) -> Ipv4Net {
        s.parse().unwrap()
    }

    fn cert(roles: &[&str]) -> MemberCert {
        MemberCert {
            version: 1,
            mesh_id: MeshId([1; 16]),
            node_id: NodeId([2; 16]),
            name: "n".into(),
            identity_key: Key32([3; 32]),
            wg_key: Key32([4; 32]),
            mesh_ip: "10.73.0.9".parse().unwrap(),
            routes: vec![],
            roles: roles.iter().map(|s| s.to_string()).collect(),
            serial: 1,
            issued_at: 0,
            expires_at: None,
            owner: None,
            owner_sub: None,
        }
    }

    fn offer(dns: Option<&str>) -> ExitOffer {
        ExitOffer { v4: true, v6: true, dns: dns.map(|d| d.parse().unwrap()) }
    }

    #[test]
    fn garde_de_role() {
        let o = offer(Some("1.1.1.1"));
        assert!(accept_offer(&cert(&["member"]), Some(&o)).is_none(), "sans rôle exit, l'annonce est ignorée");
        assert!(accept_offer(&cert(&["admin", "authority", "invite"]), Some(&o)).is_none());
        let ok = accept_offer(&cert(&["member", "exit"]), Some(&o)).unwrap();
        assert!(ok.v4 && !ok.v6, "IPv6 jamais retenu");
        assert_eq!(ok.dns, Some("1.1.1.1".parse().unwrap()));
        assert!(accept_offer(&cert(&["exit"]), None).is_none());
        assert!(accept_offer(&cert(&["exit"]), Some(&ExitOffer { v4: false, v6: false, dns: None })).is_none());
        assert_eq!(accept_offer(&cert(&["exit"]), Some(&offer(Some("0.0.0.0")))).unwrap().dns, None, "DNS invalide écarté");
    }

    #[test]
    fn kill_switch_et_repli() {
        let g = Some(Duration::from_secs(1));
        let late = Some(EXIT_GRACE + Duration::from_secs(1));
        // rien de choisi
        assert!(!route_wanted(false, true, true, true, None));
        // sortie joignable : route active
        assert!(route_wanted(true, false, true, false, None));
        // sortie perdue : on garde la route pendant le délai de grâce, puis repli direct
        assert!(route_wanted(true, false, false, true, g));
        assert!(!route_wanted(true, false, false, true, late));
        // pas encore établie (démarrage) et sans kill switch : trafic direct
        assert!(!route_wanted(true, false, false, false, g));
        // kill switch : la route reste, même sortie perdue ou jamais vue
        assert!(route_wanted(true, true, false, true, late));
        assert!(route_wanted(true, true, false, false, late));
    }

    #[test]
    fn exclusions_du_reseau_local() {
        assert!(lan_exclusions(false, &[]).is_empty());
        let all = lan_exclusions(true, &[]);
        assert!(all.contains(&net("192.168.0.0/16")) && all.contains(&net("10.0.0.0/8")));
        // l'espace du mesh (10.73.0.0/16) reste dans le tunnel : 10.0.0.0/8 est scindé autour de lui
        let ex = lan_exclusions(true, &[net("10.73.0.0/16")]);
        assert!(!ex.contains(&net("10.0.0.0/8")));
        assert!(ex.iter().all(|n| !n.contains(&"10.73.1.2".parse::<Ipv4Addr>().unwrap())));
        assert!(ex.iter().any(|n| n.contains(&"10.1.2.3".parse::<Ipv4Addr>().unwrap())));
        assert!(ex.iter().any(|n| n.contains(&"10.74.0.1".parse::<Ipv4Addr>().unwrap())));
        assert!(ex.iter().any(|n| n.contains(&"10.72.255.255".parse::<Ipv4Addr>().unwrap())));
        // un sous-réseau de pair dans le LAN reste aussi dans le tunnel
        let ex = lan_exclusions(true, &[net("192.168.60.0/24")]);
        assert!(ex.iter().any(|n| n.contains(&"192.168.1.1".parse::<Ipv4Addr>().unwrap())));
        assert!(ex.iter().all(|n| !n.contains(&"192.168.60.7".parse::<Ipv4Addr>().unwrap())));
    }

    #[test]
    fn complementaire_pour_android_ancien() {
        let ex = lan_exclusions(true, &[net("10.73.0.0/16")]);
        let comp = complement(&ex);
        let inside = |ip: &str| comp.iter().any(|n| n.contains(&ip.parse::<Ipv4Addr>().unwrap()));
        assert!(inside("8.8.8.8") && inside("1.1.1.1") && inside("10.73.4.4") && inside("172.15.0.1"));
        assert!(!inside("192.168.1.1") && !inside("10.1.1.1") && !inside("172.16.5.5") && !inside("169.254.1.1") && !inside("100.100.0.1"));
        // disjoint
        for (i, a) in comp.iter().enumerate() {
            for b in &comp[i + 1..] {
                assert!(!a.contains(b) && !b.contains(a), "{a} chevauche {b}");
            }
        }
        // sans exclusion : une seule route
        assert_eq!(complement(&[]), vec![default_net()]);
    }
}
