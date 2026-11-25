//! DNS du mesh (Contrats v20) : adresse « magique », noms et politique du mesh. Logique pure, sans E/S.

use std::net::Ipv4Addr;

use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};

/// Politique DNS décidée par l'autorité et transmise dans le contexte du mesh (`MESH_DNS`, `MESH_DNS_SUFFIX`).
/// `Default` : DNS activé, suffixe par défaut (un contexte ancien, sans ce champ, donne donc le même résultat).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DnsPolicy {
    /// Le DNS du mesh est désactivé pour tout le mesh.
    #[serde(default)]
    pub off: bool,
    /// Suffixe imposé (sinon `<nom-du-mesh>.mesh`).
    #[serde(default)]
    pub suffix: Option<String>,
}

/// Adresse du résolveur du mesh : la dernière adresse hôte de l'espace d'adresses (`10.73.255.254` pour `10.73.0.0/16`).
/// Jamais attribuée à un nœud. `None` si l'espace est trop petit (moins de 4 adresses).
pub fn dns_ip(space: &Ipv4Net) -> Option<Ipv4Addr> {
    if space.prefix_len() > 30 {
        return None;
    }
    Some(Ipv4Addr::from(u32::from(space.broadcast()) - 1))
}

/// Un libellé DNS : minuscules, `[a-z0-9-]`, tout autre caractère devient `-`, sans `-` en bordure, 63 caractères au plus.
/// Un libellé vide après nettoyage devient `noeud`.
pub fn normalize_label(s: &str) -> String {
    let mapped: String = s
        .trim()
        .chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' { c } else { '-' })
        .collect();
    let t = mapped.trim_matches('-');
    let t: String = t.chars().take(63).collect();
    let t = t.trim_end_matches('-');
    if t.is_empty() { "noeud".to_string() } else { t.to_string() }
}

/// Un suffixe (`homelab.mesh`) : libellés normalisés, sans point en bordure. `None` si vide.
pub fn normalize_suffix(s: &str) -> Option<String> {
    let labels: Vec<String> = s
        .split('.')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(normalize_label)
        .collect();
    if labels.is_empty() || labels.join(".").len() > 200 { None } else { Some(labels.join(".")) }
}

/// Suffixe par défaut : `<nom-du-mesh>.mesh`.
pub fn default_suffix(mesh_name: &str) -> String {
    format!("{}.mesh", normalize_label(mesh_name))
}

/// Suffixe effectif : l'appareil l'emporte, puis le mesh, puis le défaut.
pub fn effective_suffix(mesh_name: &str, device: Option<&str>, policy: &DnsPolicy) -> String {
    device
        .and_then(normalize_suffix)
        .or_else(|| policy.suffix.as_deref().and_then(normalize_suffix))
        .unwrap_or_else(|| default_suffix(mesh_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_magique_derniere_adresse_hote() {
        let n: Ipv4Net = "10.73.0.0/16".parse().unwrap();
        assert_eq!(dns_ip(&n), Some("10.73.255.254".parse().unwrap()));
        assert_eq!(dns_ip(&"10.0.0.0/30".parse().unwrap()), Some("10.0.0.2".parse().unwrap()));
        assert_eq!(dns_ip(&"10.0.0.0/31".parse().unwrap()), None);
    }

    #[test]
    fn normalisation_des_noms() {
        assert_eq!(normalize_label("Latitude7330"), "latitude7330");
        assert_eq!(normalize_label("Mon PC_perso"), "mon-pc-perso");
        assert_eq!(normalize_label("é.t"), "t");
        assert_eq!(normalize_label("--a--"), "a");
        assert_eq!(normalize_label("!!!"), "noeud");
        assert_eq!(normalize_label(&"a".repeat(100)).len(), 63);
        assert_eq!(normalize_suffix(".Homelab.Mesh."), Some("homelab.mesh".into()));
        assert_eq!(normalize_suffix(" . "), None);
        assert_eq!(default_suffix("Mon Mesh"), "mon-mesh.mesh");
    }

    #[test]
    fn suffixe_effectif_priorites() {
        let p = DnsPolicy { off: false, suffix: Some("corp.lan".into()) };
        assert_eq!(effective_suffix("homelab", None, &DnsPolicy::default()), "homelab.mesh");
        assert_eq!(effective_suffix("homelab", None, &p), "corp.lan");
        assert_eq!(effective_suffix("homelab", Some("Dev.Mesh"), &p), "dev.mesh");
    }
}
