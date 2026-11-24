use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use ipnet::Ipv4Net;

use crate::{ForwardingGuard, run_cmd};

const IP_FORWARD: &str = "/proc/sys/net/ipv4/ip_forward";

pub fn state_dir() -> PathBuf {
    PathBuf::from("/var/lib/rust-mesh")
}
pub fn interface_name() -> Option<String> {
    Some("mesh0".into())
}
pub fn is_privileged() -> bool {
    // SAFETY: geteuid n'a pas de précondition.
    unsafe { libc::geteuid() == 0 }
}
/// Marque (SO_MARK) du socket UDP du mesh et table de routage des sous-réseaux des pairs.
///
/// Routage par politique, comme wg-quick et Tailscale : une route de sous-réseau dans la table
/// principale capturerait aussi les paquets WireGuard vers un pair situé DANS ce sous-réseau
/// (ex. l'autorité sur 192.168.60.207 qui annonce 192.168.60.0/24) : boucle, handshake impossible.
/// Ici les routes vont dans ROUTE_TABLE, consultée seulement par le trafic NON marqué ; le socket
/// du mesh est marqué et suit donc la table principale. La règle `suppress_prefixlength 0` laisse
/// gagner les routes spécifiques de la table principale (hôte déjà sur le sous-réseau : accès direct).
pub const FWMARK: u32 = 0x5274;
pub const ROUTE_TABLE: u32 = 5274;
const RULE_PRIO_MAIN: u32 = 5273;
const RULE_PRIO_MESH: u32 = 5274;

fn ensure_rules() {
    let out = Command::new("ip").args(["-4", "rule", "show"]).output();
    let rules = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let table = ROUTE_TABLE.to_string();
    if !rules.lines().any(|l| l.starts_with(&format!("{RULE_PRIO_MAIN}:"))) {
        run_cmd("ip", &["-4", "rule", "add", "priority", &RULE_PRIO_MAIN.to_string(), "table", "main", "suppress_prefixlength", "0"]);
    }
    if !rules.lines().any(|l| l.starts_with(&format!("{RULE_PRIO_MESH}:"))) {
        run_cmd("ip", &["-4", "rule", "add", "priority", &RULE_PRIO_MESH.to_string(), "not", "fwmark", &format!("{FWMARK:#x}"), "table", &table]);
    }
}

fn drop_rules_if_unused() {
    let out = Command::new("ip").args(["-4", "route", "show", "table", &ROUTE_TABLE.to_string()]).output();
    let empty = out.map(|o| o.stdout.iter().all(|b| b.is_ascii_whitespace())).unwrap_or(false);
    if empty {
        run_cmd("ip", &["-4", "rule", "del", "priority", &RULE_PRIO_MESH.to_string()]);
        run_cmd("ip", &["-4", "rule", "del", "priority", &RULE_PRIO_MAIN.to_string()]);
    }
}

pub fn add_route(ifname: &str, _idx: u32, net: Ipv4Net) -> bool {
    ensure_rules();
    // Ancienne version : route dans la table principale (boucle possible), retirée au passage.
    let _ = Command::new("ip").args(["route", "del", &net.to_string(), "dev", ifname]).output();
    run_cmd("ip", &["route", "replace", &net.to_string(), "dev", ifname, "table", &ROUTE_TABLE.to_string()])
}
pub fn del_route(ifname: &str, _idx: u32, net: Ipv4Net) -> bool {
    let ok = run_cmd("ip", &["route", "del", &net.to_string(), "dev", ifname, "table", &ROUTE_TABLE.to_string()]);
    drop_rules_if_unused();
    ok
}

/// Marque le socket UDP du mesh (exige CAP_NET_ADMIN ; sans elle, avertissement et pas de marque).
pub fn mark_socket(fd: std::os::fd::RawFd) {
    let mark: libc::c_int = FWMARK as libc::c_int;
    // SAFETY: fd est un socket valide le temps de l'appel ; option entière de taille correcte.
    let r = unsafe {
        libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_MARK, (&mark as *const libc::c_int).cast(), std::mem::size_of::<libc::c_int>() as libc::socklen_t)
    };
    if r != 0 {
        tracing::warn!("SO_MARK impossible ({}) : un pair situé dans un sous-réseau routé pourrait être injoignable", std::io::Error::last_os_error());
    }
}

/// Script nft idempotent : `table` (crée si absente) puis `delete table` puis recréation.
pub(crate) fn nft_script(ifname: &str, mesh_cidr: Ipv4Net, routes: &[Ipv4Net]) -> String {
    let mut s = String::new();
    s.push_str("table inet rust_mesh\ndelete table inet rust_mesh\n");
    s.push_str("table inet rust_mesh {\n");
    s.push_str("  chain forward {\n    type filter hook forward priority filter; policy accept;\n");
    s.push_str(&format!("    iifname \"{ifname}\" accept\n    oifname \"{ifname}\" accept\n  }}\n"));
    s.push_str("  chain postrouting {\n    type nat hook postrouting priority srcnat; policy accept;\n");
    if !routes.is_empty() {
        let list: Vec<String> = routes.iter().map(|r| r.to_string()).collect();
        s.push_str(&format!(
            "    ip saddr {mesh_cidr} ip daddr {{ {} }} masquerade\n",
            list.join(", ")
        ));
    }
    s.push_str("  }\n}\n");
    s
}

fn nft_apply(script: &str) -> anyhow::Result<()> {
    let mut child = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("lancement de nft")?;
    child.stdin.take().context("stdin nft")?.write_all(script.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("nft a échoué ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Active ip_forward + table nft `inet rust_mesh` (forward accept sur IF, masquerade
/// du trafic mesh vers les routes annoncées). Retiré au Drop du guard.
///
/// Attention : Docker positionne la policy iptables FORWARD à DROP ; cette table nft
/// (accept) ne l'emporte pas sur un drop d'une autre table : les paquets forwardés
/// peuvent rester bloqués (ajouter une règle DOCKER-USER si besoin).
pub fn enable_subnet_router(
    ifname: &str,
    mesh_cidr: Ipv4Net,
    routes: &[Ipv4Net],
) -> anyhow::Result<ForwardingGuard> {
    if ifname.is_empty()
        || !ifname.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!("nom d'interface invalide: {ifname:?}");
    }
    let prev = std::fs::read_to_string(IP_FORWARD).ok().map(|s| s.trim().to_string());
    // Déjà actif (pod k8s : espace réseau hérité du nœud, /proc/sys en lecture seule) :
    // on n'écrit pas et on ne restaure rien.
    let prev = if prev.as_deref() == Some("1") {
        None
    } else {
        std::fs::write(IP_FORWARD, "1").context("écriture de ip_forward")?;
        prev
    };
    let guard = ForwardingGuard { prev_ip_forward: prev };
    // en cas d'erreur nft, le guard est droppé et restaure ip_forward
    nft_apply(&nft_script(ifname, mesh_cidr, routes))?;
    Ok(guard)
}

pub fn drop_guard(g: &mut ForwardingGuard) {
    let _ = run_cmd("nft", &["delete", "table", "inet", "rust_mesh"]);
    if let Some(prev) = g.prev_ip_forward.take()
        && let Err(e) = std::fs::write(IP_FORWARD, prev)
    {
        tracing::warn!("restauration ip_forward: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script() {
        let s = nft_script(
            "mesh0",
            "100.64.0.0/10".parse().unwrap(),
            &["192.168.1.0/24".parse().unwrap(), "10.0.0.0/8".parse().unwrap()],
        );
        assert!(s.starts_with("table inet rust_mesh\ndelete table inet rust_mesh\n"));
        assert!(s.contains("iifname \"mesh0\" accept"));
        assert!(s.contains("oifname \"mesh0\" accept"));
        assert!(s.contains("ip saddr 100.64.0.0/10 ip daddr { 192.168.1.0/24, 10.0.0.0/8 } masquerade"));
        let e = nft_script("mesh0", "100.64.0.0/10".parse().unwrap(), &[]);
        assert!(!e.contains("masquerade"));
    }
}
