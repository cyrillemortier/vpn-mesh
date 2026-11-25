//! Intégration OS du DNS du mesh (Contrats v20) : DNS « fractionné », seul le suffixe du mesh est envoyé au résolveur
//! intégré au moteur (adresse magique). Les générateurs de commandes sont purs (testés sur tous les OS) ; l'exécution
//! dépend de l'OS : `resolvectl` (Linux), règle NRPT (Windows), `/etc/resolver/<suffixe>` (macOS), rien sur Android
//! (`VpnService.Builder.addDnsServer` + `addSearchDomain` côté Kotlin).

use std::net::{IpAddr, Ipv4Addr};

#[allow(unused_imports)]
use crate::run_cmd;

/// DNS du mesh à installer sur le système.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshDns {
    /// Adresse du résolveur du moteur.
    pub ip: Ipv4Addr,
    /// Suffixe du mesh (`homelab.mesh`).
    pub suffix: String,
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// Commandes `resolvectl` sur l'interface du mesh (systemd-resolved).
///
/// - mesh seul : `dns <magique>`, `domain ~<suffixe>` (domaine de routage : seules les requêtes du suffixe y vont), `default-route no` ;
/// - avec la DNS d'une sortie Internet active : le seul serveur du lien reste l'adresse magique (un lien ne sait pas router
///   par domaine entre deux serveurs), `domain ~. ~<suffixe>` et `default-route yes` ; c'est le moteur qui répond au suffixe
///   et relaie le reste vers la DNS de la sortie, à travers le tunnel ;
/// - rien : `revert` (retour à la configuration d'origine du lien).
pub fn resolvectl_cmds(ifname: &str, exit_dns: Option<IpAddr>, mesh: Option<&MeshDns>) -> Vec<Vec<String>> {
    match (exit_dns, mesh) {
        (Some(ip), None) => vec![
            v(&["resolvectl", "dns", ifname, &ip.to_string()]),
            v(&["resolvectl", "domain", ifname, "~."]),
            v(&["resolvectl", "default-route", ifname, "yes"]),
        ],
        (Some(_), Some(m)) => vec![
            v(&["resolvectl", "dns", ifname, &m.ip.to_string()]),
            v(&["resolvectl", "domain", ifname, "~.", &format!("~{}", m.suffix)]),
            v(&["resolvectl", "default-route", ifname, "yes"]),
        ],
        (None, Some(m)) => vec![
            v(&["resolvectl", "dns", ifname, &m.ip.to_string()]),
            v(&["resolvectl", "domain", ifname, &format!("~{}", m.suffix)]),
            v(&["resolvectl", "default-route", ifname, "no"]),
        ],
        (None, None) => vec![v(&["resolvectl", "revert", ifname])],
    }
}

/// Commentaire des règles NRPT du mesh (pour les retrouver et les retirer).
pub const NRPT_COMMENT: &str = "rust-mesh";

/// Windows : règle NRPT `.<suffixe>` -> adresse magique (PowerShell). La règle précédente du mesh est retirée d'abord
/// (idempotent) ; `None` : retrait seul.
pub fn nrpt_cmds(mesh: Option<&MeshDns>) -> Vec<Vec<String>> {
    let ps = |script: String| vec!["powershell".to_string(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script];
    let mut out = vec![ps(format!(
        "Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} | Remove-DnsClientNrptRule -Force"
    ))];
    if let Some(m) = mesh {
        out.push(ps(format!(
            "Add-DnsClientNrptRule -Namespace '.{}' -NameServers '{}' -Comment '{NRPT_COMMENT}'",
            m.suffix, m.ip
        )));
    }
    out
}

/// Marque du fichier `/etc/resolver/<suffixe>` écrit par le mesh (on ne supprime que ce qu'on a écrit).
pub const RESOLVER_MARK: &str = "# rust-mesh : DNS du mesh (supprimé à l'arrêt)";

/// macOS : (chemin, contenu) du fichier de résolveur du suffixe.
pub fn macos_resolver_file(mesh: &MeshDns) -> (String, String) {
    (format!("/etc/resolver/{}", mesh.suffix), format!("{RESOLVER_MARK}\nnameserver {}\n", mesh.ip))
}

/// Installe le DNS du mesh sur le système (hors Linux : là, `SystemRoutes` compose avec la DNS de la sortie).
/// Sans effet sur Android. Un échec est journalisé, jamais fatal.
pub fn install(_ifname: &str, _mesh: &MeshDns) {
    #[cfg(target_os = "linux")]
    crate::linux::dns_apply(_ifname, None, Some(_mesh));
    #[cfg(windows)]
    for c in nrpt_cmds(Some(_mesh)) {
        let a: Vec<&str> = c[1..].iter().map(String::as_str).collect();
        run_cmd(&c[0], &a);
    }
    #[cfg(target_os = "macos")]
    {
        let (path, content) = macos_resolver_file(_mesh);
        let res = std::fs::create_dir_all("/etc/resolver").and_then(|_| std::fs::write(&path, content));
        if let Err(e) = res {
            tracing::warn!("DNS du mesh : écriture de {path} impossible : {e}");
        }
    }
}

/// Retire le DNS du mesh du système.
pub fn remove(_ifname: &str, _mesh: &MeshDns) {
    #[cfg(target_os = "linux")]
    crate::linux::dns_apply(_ifname, None, None);
    #[cfg(windows)]
    for c in nrpt_cmds(None) {
        let a: Vec<&str> = c[1..].iter().map(String::as_str).collect();
        run_cmd(&c[0], &a);
    }
    #[cfg(target_os = "macos")]
    {
        let (path, _) = macos_resolver_file(_mesh);
        if std::fs::read_to_string(&path).is_ok_and(|s| s.starts_with(RESOLVER_MARK)) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh() -> MeshDns {
        MeshDns { ip: "10.73.255.254".parse().unwrap(), suffix: "homelab.mesh".into() }
    }

    fn j(c: &[Vec<String>]) -> Vec<String> {
        c.iter().map(|x| x.join(" ")).collect()
    }

    #[test]
    fn linux_dns_fractionne() {
        let c = j(&resolvectl_cmds("mesh0", None, Some(&mesh())));
        assert_eq!(c[0], "resolvectl dns mesh0 10.73.255.254");
        assert_eq!(c[1], "resolvectl domain mesh0 ~homelab.mesh");
        assert_eq!(c[2], "resolvectl default-route mesh0 no");
    }

    #[test]
    fn linux_coexiste_avec_la_dns_de_la_sortie() {
        let exit: IpAddr = "1.1.1.1".parse().unwrap();
        let c = j(&resolvectl_cmds("mesh0", Some(exit), Some(&mesh())));
        assert_eq!(c[0], "resolvectl dns mesh0 10.73.255.254", "le moteur relaie vers la sortie");
        assert_eq!(c[1], "resolvectl domain mesh0 ~. ~homelab.mesh");
        assert_eq!(c[2], "resolvectl default-route mesh0 yes");
        // sans DNS du mesh : comportement v12 inchangé
        let c = j(&resolvectl_cmds("mesh0", Some(exit), None));
        assert_eq!(c, ["resolvectl dns mesh0 1.1.1.1", "resolvectl domain mesh0 ~.", "resolvectl default-route mesh0 yes"]);
        assert_eq!(j(&resolvectl_cmds("mesh0", None, None)), ["resolvectl revert mesh0"]);
    }

    #[test]
    fn windows_nrpt() {
        let c = nrpt_cmds(Some(&mesh()));
        assert_eq!(c.len(), 2);
        assert!(c[0].last().unwrap().contains("Remove-DnsClientNrptRule") && c[0].last().unwrap().contains("'rust-mesh'"));
        assert_eq!(
            c[1].last().unwrap(),
            "Add-DnsClientNrptRule -Namespace '.homelab.mesh' -NameServers '10.73.255.254' -Comment 'rust-mesh'"
        );
        assert_eq!(nrpt_cmds(None).len(), 1, "arrêt : retrait seul");
    }

    #[test]
    fn macos_fichier_de_resolveur() {
        let (p, c) = macos_resolver_file(&mesh());
        assert_eq!(p, "/etc/resolver/homelab.mesh");
        assert!(c.starts_with(RESOLVER_MARK) && c.ends_with("nameserver 10.73.255.254\n"));
    }
}
