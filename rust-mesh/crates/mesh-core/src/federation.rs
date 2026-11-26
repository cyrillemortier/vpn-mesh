//! Accord de fédération entre deux meshes (Contrats v32) : format, sans E/S ni cryptographie.
//!
//! Un accord lie deux meshes (`a` et `b`) pour une durée donnée et dit ce que chacun exporte vers l'autre. Il est signé
//! par l'autorité de CHAQUE côté (Ed25519, comme les certificats) sur son encodage CBOR canonique
//! ([`FederationAgreement::encode`] : champs dans l'ordre de la structure, `signed_by_*` absent quand il est vide).
//! La signature et les vérifications (chevauchement, expiration) sont dans `mesh_crypto::federation`.

use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use serde::{Deserialize, Serialize};

use crate::{Key32, MeshId, Result, Sig64, to_cbor};

/// Nombre maximal d'accords conservés par autorité (actifs, expirés et révoqués).
pub const MAX_AGREEMENTS: usize = 64;
/// Bornes d'un accord : durée maximale (400 jours) et tailles des listes d'exports.
pub const MAX_AGREEMENT_SECS: u64 = 400 * 86_400;
pub const MAX_EXPORT_ITEMS: usize = 64;

/// Identité d'un mesh dans un accord.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeshRef {
    pub mesh_id: MeshId,
    pub name: String,
    /// Clé de l'autorité : c'est elle qui signe l'accord pour ce côté.
    pub authority_key: Key32,
    pub ipv4_range: Ipv4Net,
    pub ula_prefix: Ipv6Net,
}

/// Ce qu'un côté met à disposition de l'autre. Vide = rien.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Exports {
    /// Rôles dont les nœuds sont joignables par l'autre côté.
    #[serde(default)]
    pub roles: Vec<String>,
    /// Noms de nœuds joignables.
    #[serde(default)]
    pub nodes: Vec<String>,
    /// Sous-réseaux annoncés (routes derrière un nœud du mesh).
    #[serde(default)]
    pub subnets: Vec<IpNet>,
    /// Les sorties Internet du mesh sont utilisables par l'autre côté.
    #[serde(default)]
    pub exits: bool,
}

impl Exports {
    pub fn is_empty(&self) -> bool {
        self.roles.is_empty() && self.nodes.is_empty() && self.subnets.is_empty() && !self.exits
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederationAgreement {
    /// Numéro choisi par l'offrant ; distingue deux accords successifs entre les mêmes meshes.
    pub serial: u64,
    /// Le mesh qui a fait l'offre.
    pub a: MeshRef,
    /// Le mesh qui l'a acceptée.
    pub b: MeshRef,
    /// Ce que `a` exporte vers `b`.
    pub exports_a: Exports,
    /// Ce que `b` exporte vers `a`.
    pub exports_b: Exports,
    pub not_before: u64,
    pub not_after: u64,
    /// Identité (Keycloak, étape F6) qui a approuvé côté `a` ; absente sans Keycloak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_by_a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_by_b: Option<String>,
}

impl FederationAgreement {
    /// Octets signés : encodage CBOR canonique.
    pub fn encode(&self) -> Result<Vec<u8>> {
        to_cbor(self)
    }
    /// L'accord lie-t-il ce mesh ?
    pub fn involves(&self, id: &MeshId) -> bool {
        &self.a.mesh_id == id || &self.b.mesh_id == id
    }
    /// L'autre côté, vu depuis `me`.
    pub fn peer_of(&self, me: &MeshId) -> Option<&MeshRef> {
        if &self.a.mesh_id == me {
            Some(&self.b)
        } else if &self.b.mesh_id == me {
            Some(&self.a)
        } else {
            None
        }
    }
}

/// Accord et signatures des deux autorités ; un côté peut manquer pendant la négociation seulement.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedAgreement {
    pub agreement: FederationAgreement,
    #[serde(default)]
    pub sig_a: Option<Sig64>,
    #[serde(default)]
    pub sig_b: Option<Sig64>,
}

/// Révocation d'un accord : `serial` identifie l'accord entre les deux meshes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgreementRevocation {
    pub mesh_id_a: MeshId,
    pub mesh_id_b: MeshId,
    pub serial: u64,
    pub revoked_at: u64,
}

impl AgreementRevocation {
    pub fn encode(&self) -> Result<Vec<u8>> {
        to_cbor(self)
    }
}

/// Révocation signée par l'autorité de l'un OU de l'autre côté (`signer`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedAgreementRevocation {
    pub revocation: AgreementRevocation,
    pub signer: Key32,
    pub sig: Sig64,
}

/// Accords et révocations d'accords d'un mesh : stockés par l'autorité, diffusés aux nœuds dans le contexte signé.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederationState {
    #[serde(default)]
    pub agreements: Vec<SignedAgreement>,
    #[serde(default)]
    pub revocations: Vec<SignedAgreementRevocation>,
}

impl FederationState {
    pub fn is_empty(&self) -> bool {
        self.agreements.is_empty() && self.revocations.is_empty()
    }
    /// Révocation (de l'un ou l'autre côté) qui vise cet accord.
    pub fn revocation_of(&self, ag: &FederationAgreement) -> Option<&SignedAgreementRevocation> {
        self.revocations.iter().find(|r| {
            r.revocation.serial == ag.serial
                && ((r.revocation.mesh_id_a == ag.a.mesh_id && r.revocation.mesh_id_b == ag.b.mesh_id)
                    || (r.revocation.mesh_id_a == ag.b.mesh_id && r.revocation.mesh_id_b == ag.a.mesh_id))
        })
    }
}

/// Offre faite par l'autorité `a` (servie à l'autre console contre un code à usage unique).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederationOffer {
    pub serial: u64,
    pub a: MeshRef,
    pub exports_a: Exports,
    pub not_before: u64,
    pub not_after: u64,
}

/// Un accord vu depuis un mesh (affichage seulement : console, statut des nœuds, `mesh federation ls`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FederationView {
    pub peer_name: String,
    pub peer_mesh_id: String,
    pub peer_fingerprint: String,
    pub peer_ipv4_range: String,
    pub serial: u64,
    /// Ce que CE mesh exporte vers le pair.
    pub exports_out: Exports,
    /// Ce que le pair exporte vers CE mesh.
    pub exports_in: Exports,
    pub not_before: u64,
    pub not_after: u64,
    /// `active`, `pending`, `expired`, `revoked` ou `invalid`.
    pub state: String,
    /// Nom du mesh dont l'autorité a signé la révocation.
    #[serde(default)]
    pub revoked_by: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un contexte écrit avant Contrats v32 (sans `federation`) se décode, avec une liste vide.
    #[test]
    fn contexte_ancien_sans_federation() {
        #[derive(Serialize)]
        struct Old {
            mesh: crate::MeshParams,
            version: u64,
            issued_at: u64,
            members: Vec<crate::ContextMember>,
            crl_version: u64,
        }
        let old = Old {
            mesh: crate::MeshParams {
                version: 1,
                mesh_id: MeshId([1; 16]),
                name: "m".into(),
                epoch: 0,
                address_space: "10.73.0.0/16".parse().unwrap(),
                authority_key: Key32([2; 32]),
                created_at: 0,
            },
            version: 3,
            issued_at: 9,
            members: vec![],
            crl_version: 0,
        };
        let ctx: crate::MeshContext = crate::from_cbor(&to_cbor(&old).unwrap()).unwrap();
        assert_eq!(ctx.version, 3);
        assert!(ctx.federation.is_empty());
    }
}
