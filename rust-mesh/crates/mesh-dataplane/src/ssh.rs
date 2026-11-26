//! Capacité SSH (Contrats v29) : le démon ne lance PAS de serveur SSH, il s'appuie sur celui du système et filtre ici l'accès à son
//! port via l'interface mesh. Un paquet TCP à destination du port SSH annoncé, sur une adresse mesh de CE nœud, venant d'un pair non
//! autorisé est abandonné (plan de données, avant l'écriture dans la TUN). Les autres ports et les autres destinations (routage,
//! sortie Internet) ne sont pas touchés.

use std::net::{Ipv4Addr, Ipv6Addr};

use mesh_core::MemberCert;

/// Réglage SSH de ce nœud (décidé par `mesh-node`, `node.toml` `[capabilities]`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfig {
    /// Port du serveur SSH du système (défaut 22).
    pub port: u16,
    /// Clé d'hôte publique `ssh-ed25519 AAAA…` lue (fichier `.pub`), si elle a pu l'être.
    pub host_key: Option<String>,
    /// Noms de nœuds autorisés EN PLUS du même propriétaire (insensible à la casse), `*` = tout membre.
    pub allow: Vec<String>,
}

/// « Même propriétaire » : `owner_sub` identique si les deux certificats en ont un ; sinon `owner` identique si aucun n'a de `sub` ;
/// un nœud sans propriétaire n'est jamais du même propriétaire qu'un autre (même règle que le partage de fichiers).
pub fn same_owner(a: &MemberCert, b: &MemberCert) -> bool {
    match (&a.owner_sub, &b.owner_sub) {
        (Some(x), Some(y)) => x == y,
        (None, None) => matches!((&a.owner, &b.owner), (Some(x), Some(y)) if x == y),
        _ => false,
    }
}

/// Le pair `peer` peut-il joindre le SSH de `own` ? Même propriétaire, ou nommé dans `allow`, ou `*`.
pub fn peer_allowed(own: &MemberCert, peer: &MemberCert, allow: &[String]) -> bool {
    same_owner(own, peer)
        || allow.iter().any(|a| {
            let a = a.trim();
            a == "*" || a.eq_ignore_ascii_case(&peer.name)
        })
}

/// Filtre du plan de données : adresses mesh de ce nœud et port SSH annoncé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SshGuard {
    pub port: u16,
    pub ip4: Ipv4Addr,
    pub ip6: Option<Ipv6Addr>,
}

impl SshGuard {
    /// Vrai si `pkt` (paquet IP déchiffré) est du TCP vers le port SSH, sur une adresse mesh de ce nœud : à abandonner
    /// quand l'émetteur n'est pas autorisé. Paquet illisible ou autre protocole : faux (non concerné).
    pub fn targets_ssh(&self, pkt: &[u8]) -> bool {
        match pkt.first().map(|b| b >> 4) {
            Some(4) => self.v4(pkt),
            Some(6) => self.v6(pkt),
            _ => false,
        }
    }

    fn v4(&self, p: &[u8]) -> bool {
        if p.len() < 20 {
            return false;
        }
        let ihl = usize::from(p[0] & 0x0f) * 4;
        let dst = Ipv4Addr::new(p[16], p[17], p[18], p[19]);
        if dst != self.ip4 || p[9] != 6 || ihl < 20 {
            return false;
        }
        // Fragment non initial : pas d'en-tête TCP, et le premier fragment (abandonné) empêche le réassemblage.
        if u16::from_be_bytes([p[6], p[7]]) & 0x1fff != 0 {
            return false;
        }
        p.len() >= ihl + 4 && u16::from_be_bytes([p[ihl + 2], p[ihl + 3]]) == self.port
    }

    fn v6(&self, p: &[u8]) -> bool {
        if p.len() < 40 {
            return false;
        }
        let mut d = [0u8; 16];
        d.copy_from_slice(&p[24..40]);
        if self.ip6 != Some(Ipv6Addr::from(d)) {
            return false;
        }
        // Parcours des en-têtes d'extension (contourner le filtre en en ajoutant un ne doit pas marcher).
        let (mut nh, mut off) = (p[6], 40usize);
        for _ in 0..8 {
            match nh {
                6 => return p.len() >= off + 4 && u16::from_be_bytes([p[off + 2], p[off + 3]]) == self.port,
                0 | 43 | 60 => {
                    // Hop-by-hop, routage, options de destination : longueur en unités de 8 octets hors le premier.
                    if p.len() < off + 8 {
                        return false;
                    }
                    nh = p[off];
                    off += (usize::from(p[off + 1]) + 1) * 8;
                }
                44 => {
                    // Fragment : un fragment non initial n'a pas d'en-tête TCP (le premier est abandonné).
                    if p.len() < off + 8 || u16::from_be_bytes([p[off + 2], p[off + 3]]) & 0xfff8 != 0 {
                        return false;
                    }
                    nh = p[off];
                    off += 8;
                }
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME4: Ipv4Addr = Ipv4Addr::new(10, 73, 0, 1);
    fn me6() -> Ipv6Addr {
        "fd12:3456:789a::1".parse().unwrap()
    }
    fn guard() -> SshGuard {
        SshGuard { port: 22, ip4: ME4, ip6: Some(me6()) }
    }

    fn v4(dst: Ipv4Addr, proto: u8, port: u16, frag: u16) -> Vec<u8> {
        let mut p = vec![0u8; 40];
        p[0] = 0x45;
        p[6..8].copy_from_slice(&frag.to_be_bytes());
        p[9] = proto;
        p[12..16].copy_from_slice(&[10, 73, 0, 2]);
        p[16..20].copy_from_slice(&dst.octets());
        p[22..24].copy_from_slice(&port.to_be_bytes());
        p
    }

    fn v6(dst: Ipv6Addr, nh: u8, port: u16) -> Vec<u8> {
        let mut p = vec![0u8; 60];
        p[0] = 0x60;
        p[6] = nh;
        p[24..40].copy_from_slice(&dst.octets());
        p[42..44].copy_from_slice(&port.to_be_bytes());
        p
    }

    #[test]
    fn ipv4_port_ssh_vers_ce_noeud() {
        let g = guard();
        assert!(g.targets_ssh(&v4(ME4, 6, 22, 0)), "TCP/22 vers nous");
        assert!(!g.targets_ssh(&v4(ME4, 6, 8090, 0)), "autre port : non affecté");
        assert!(!g.targets_ssh(&v4(ME4, 6, 2222, 0)));
        assert!(!g.targets_ssh(&v4(ME4, 17, 22, 0)), "UDP/22 : non affecté");
        assert!(!g.targets_ssh(&v4(Ipv4Addr::new(8, 8, 8, 8), 6, 22, 0)), "trafic routé par ce nœud : non affecté");
        assert!(!g.targets_ssh(&v4(ME4, 6, 22, 0x00b9)), "fragment non initial : pas d'en-tête TCP");
        assert!(g.targets_ssh(&v4(ME4, 6, 22, 0x2000)), "premier fragment (MF) : abandonné");
        assert!(!g.targets_ssh(&[0x45, 0, 0]), "paquet tronqué");
        assert!(!g.targets_ssh(&[]));
        let mut court = v4(ME4, 6, 22, 0);
        court.truncate(22);
        assert!(!g.targets_ssh(&court));
    }

    #[test]
    fn ipv4_options_ip_decalent_l_en_tete_tcp() {
        let g = guard();
        let mut p = vec![0u8; 48];
        p[0] = 0x46; // IHL 6 : 4 octets d'options
        p[9] = 6;
        p[16..20].copy_from_slice(&ME4.octets());
        p[26..28].copy_from_slice(&22u16.to_be_bytes());
        assert!(g.targets_ssh(&p));
    }

    #[test]
    fn ipv6_port_ssh_et_en_tetes_d_extension() {
        let g = guard();
        assert!(g.targets_ssh(&v6(me6(), 6, 22)));
        assert!(!g.targets_ssh(&v6(me6(), 6, 443)));
        assert!(!g.targets_ssh(&v6(me6(), 17, 22)));
        assert!(!g.targets_ssh(&v6("fd12:3456:789a::99".parse().unwrap(), 6, 22)), "autre destination");
        let sans_v6 = SshGuard { ip6: None, ..g };
        assert!(!sans_v6.targets_ssh(&v6(me6(), 6, 22)), "IPv6 coupé : rien à filtrer");
        // en-tête d'options de destination (8 octets) avant le TCP : le contournement ne marche pas
        let mut p = vec![0u8; 68];
        p[0] = 0x60;
        p[6] = 60;
        p[24..40].copy_from_slice(&me6().octets());
        p[40] = 6; // prochain en-tête : TCP
        p[50..52].copy_from_slice(&22u16.to_be_bytes());
        assert!(g.targets_ssh(&p));
        // en-tête de fragment, offset 0 : filtré ; offset non nul : non
        let mut f = p.clone();
        f[6] = 44;
        assert!(g.targets_ssh(&f));
        f[42..44].copy_from_slice(&0x00b8u16.to_be_bytes());
        assert!(!g.targets_ssh(&f));
        // chaîne d'en-têtes sans fin : abandon de l'analyse, sans panique
        let mut boucle = vec![0u8; 40 + 8 * 10];
        boucle[0] = 0x60;
        boucle[6] = 0;
        boucle[24..40].copy_from_slice(&me6().octets());
        assert!(!g.targets_ssh(&boucle));
    }

    fn cert(name: &str, owner: Option<&str>, sub: Option<&str>) -> MemberCert {
        let mut c = MemberCert {
            version: 1,
            mesh_id: mesh_core::MeshId([0; 16]),
            node_id: mesh_core::NodeId([1; 16]),
            name: name.into(),
            identity_key: mesh_core::Key32([0; 32]),
            wg_key: mesh_core::Key32([0; 32]),
            mesh_ip: Ipv4Addr::new(10, 73, 0, 9),
            routes: vec![],
            roles: vec![],
            serial: 1,
            issued_at: 0,
            expires_at: None,
            owner: owner.map(Into::into),
            owner_sub: sub.map(Into::into),
        };
        c.version = 1;
        c
    }

    #[test]
    fn politique_meme_proprietaire_et_liste() {
        let me = cert("serveur", Some("alice"), Some("s-1"));
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(peer_allowed(&me, &cert("portable", Some("alice"), Some("s-1")), &[]), "même sub");
        assert!(!peer_allowed(&me, &cert("autre", Some("alice"), Some("s-2")), &[]), "même nom, autre sub");
        assert!(!peer_allowed(&me, &cert("bob", Some("bob"), Some("s-9")), &[]));
        assert!(peer_allowed(&me, &cert("bob", Some("bob"), Some("s-9")), &s(&["BOB"])), "liste, insensible à la casse");
        assert!(!peer_allowed(&me, &cert("eve", Some("eve"), None), &s(&["bob"])));
        assert!(peer_allowed(&me, &cert("eve", None, None), &s(&["*"])), "* = tout membre");
        // sans sub des deux côtés : comparaison du nom du propriétaire
        let a = cert("a", Some("Alice"), None);
        assert!(peer_allowed(&a, &cert("b", Some("Alice"), None), &[]));
        assert!(!peer_allowed(&a, &cert("b", Some("alice"), None), &[]), "comparaison exacte, comme pour les fichiers");
        assert!(!peer_allowed(&a, &cert("b", Some("alice"), Some("s-1")), &[]), "un seul des deux a un sub");
        // sans propriétaire : jamais du même
        assert!(!peer_allowed(&cert("a", None, None), &cert("b", None, None), &[]));
    }
}
