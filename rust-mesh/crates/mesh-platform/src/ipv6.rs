//! Adresse IPv6 de l'interface du mesh (Contrats v21). Les générateurs de commandes sont purs (testés sur tous les OS) ;
//! l'exécution dépend de l'OS : `ip -6 addr` (Linux), `netsh interface ipv6` (Windows), `ifconfig inet6` (macOS). Android :
//! `VpnService.Builder.addAddress` côté Kotlin, rien ici.
//!
//! L'adresse est posée avec un préfixe /64 (le sous-réseau du mesh) : le système crée la route « sur le lien » du /64, donc tout
//! `ping -6 <ip6 d'un pair>` part dans la TUN, sans route supplémentaire.

use std::net::Ipv6Addr;

/// Longueur de préfixe de l'adresse de l'interface (le /64 du mesh).
pub const PREFIX_LEN: u8 = 64;

/// OS visé par un générateur de commandes (tous compilés partout pour être testés).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetOs {
    Linux,
    Windows,
    MacOs,
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// Commandes qui posent l'adresse `addr`/64 sur l'interface. `if_index` : indice système (Windows).
/// - Linux : `ip -6 addr replace <a>/64 dev <if> nodad` (idempotent, sans attente de la détection de doublon) ;
/// - Windows : `netsh interface ipv6 add address interface=<indice> address=<a>/64 store=active` ;
/// - macOS : `ifconfig <if> inet6 <a> prefixlen 64 alias`.
pub fn addr_cmds(os: TargetOs, ifname: &str, if_index: u32, addr: Ipv6Addr) -> Vec<Vec<String>> {
    match os {
        TargetOs::Linux => vec![v(&["ip", "-6", "addr", "replace", &format!("{addr}/{PREFIX_LEN}"), "dev", ifname, "nodad"])],
        TargetOs::Windows => vec![v(&[
            "netsh",
            "interface",
            "ipv6",
            "add",
            "address",
            &format!("interface={if_index}"),
            &format!("address={addr}/{PREFIX_LEN}"),
            "store=active",
        ])],
        TargetOs::MacOs => vec![v(&["ifconfig", ifname, "inet6", &addr.to_string(), "prefixlen", &PREFIX_LEN.to_string(), "alias"])],
    }
}

/// Linux : pourquoi l'IPv6 est inutilisable sur `ifname` (`None` : utilisable). `read` lit un fichier sous `/proc/sys/net/ipv6`.
/// `disable_ipv6 = 1` (sysctl global, `default` hérité par la nouvelle interface, ou propre à l'interface) ou module absent.
pub fn linux_disabled_reason(read: &dyn Fn(&str) -> Option<String>, ifname: &str) -> Option<String> {
    let v = |p: &str| read(p).map(|s| s.trim().to_string());
    match v(&format!("conf/{ifname}/disable_ipv6")).as_deref() {
        Some("1") => Some(format!("sysctl net.ipv6.conf.{ifname}.disable_ipv6 = 1")),
        Some(_) => None,
        None if v("conf/all/disable_ipv6").is_none() => Some("IPv6 absent du noyau (/proc/sys/net/ipv6)".to_string()),
        None => v("conf/all/disable_ipv6").filter(|s| s == "1").map(|_| "sysctl net.ipv6.conf.all.disable_ipv6 = 1".to_string()),
    }
}

/// Pose l'adresse IPv6 sur l'interface. `false` : IPv6 inutilisable ou commande en échec, avec un avertissement ; l'appelant
/// continue alors en IPv4 seul (et coupe l'IPv6 du moteur).
#[allow(unused_variables)]
pub fn configure(ifname: &str, if_index: u32, addr: Ipv6Addr) -> bool {
    #[cfg(target_os = "linux")]
    {
        let read = |p: &str| std::fs::read_to_string(std::path::Path::new("/proc/sys/net/ipv6").join(p)).ok();
        if let Some(why) = linux_disabled_reason(&read, ifname) {
            tracing::warn!("IPv6 désactivé sur cette machine ({why}) : le mesh continue en IPv4 seul (`ipv6 = false` dans node.toml pour ne plus avertir)");
            return false;
        }
    }
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        let os = if cfg!(target_os = "linux") {
            TargetOs::Linux
        } else if cfg!(windows) {
            TargetOs::Windows
        } else {
            TargetOs::MacOs
        };
        let mut ok = true;
        for c in addr_cmds(os, ifname, if_index, addr) {
            let a: Vec<&str> = c[1..].iter().map(String::as_str).collect();
            ok &= crate::run_cmd(&c[0], &a);
        }
        if !ok {
            tracing::warn!("adresse IPv6 {addr} non posée sur {ifname} : le mesh continue en IPv4 seul");
        }
        ok
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        true // Android : adresse posée par VpnService.Builder.addAddress
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a() -> Ipv6Addr {
        "fd12:3456:789a::a49:5".parse().unwrap()
    }

    fn j(c: &[Vec<String>]) -> Vec<String> {
        c.iter().map(|x| x.join(" ")).collect()
    }

    #[test]
    fn commandes_par_os() {
        assert_eq!(j(&addr_cmds(TargetOs::Linux, "mesh0", 7, a())), ["ip -6 addr replace fd12:3456:789a::a49:5/64 dev mesh0 nodad"]);
        assert_eq!(
            j(&addr_cmds(TargetOs::Windows, "rust-mesh", 12, a())),
            ["netsh interface ipv6 add address interface=12 address=fd12:3456:789a::a49:5/64 store=active"]
        );
        assert_eq!(j(&addr_cmds(TargetOs::MacOs, "utun4", 0, a())), ["ifconfig utun4 inet6 fd12:3456:789a::a49:5 prefixlen 64 alias"]);
    }

    #[test]
    fn linux_ipv6_desactive() {
        let files = |pairs: &'static [(&'static str, &'static str)]| {
            move |p: &str| pairs.iter().find(|(k, _)| *k == p).map(|(_, v)| v.to_string())
        };
        // utilisable
        assert_eq!(linux_disabled_reason(&files(&[("conf/mesh0/disable_ipv6", "0\n")]), "mesh0"), None);
        // coupé sur l'interface (hérité de `default`) ou globalement
        assert!(linux_disabled_reason(&files(&[("conf/mesh0/disable_ipv6", "1\n")]), "mesh0").unwrap().contains("mesh0.disable_ipv6"));
        assert!(linux_disabled_reason(&files(&[("conf/all/disable_ipv6", "1\n")]), "mesh0").unwrap().contains("all.disable_ipv6"));
        // module IPv6 absent du noyau
        assert!(linux_disabled_reason(&files(&[]), "mesh0").unwrap().contains("absent"));
        // interface pas encore visible mais IPv6 présent et actif
        assert_eq!(linux_disabled_reason(&files(&[("conf/all/disable_ipv6", "0\n")]), "mesh0"), None);
    }
}
