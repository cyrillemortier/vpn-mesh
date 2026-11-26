//! Signatures et contrôles des accords de fédération (Contrats v32).
//!
//! Chaque autorité signe l'encodage CBOR canonique de l'accord (`FederationAgreement::encode`) avec sa clé Ed25519,
//! contexte `FEDERATION_AGREEMENT`. Un accord n'est valide qu'avec LES DEUX signatures, des plages IPv4 et ULA qui ne se
//! chevauchent pas et une période de validité ouverte. La révocation est signée par l'une OU l'autre autorité.

use mesh_core::federation::{
    AgreementRevocation, FederationAgreement, FederationState, FederationView, MAX_AGREEMENT_SECS, MAX_EXPORT_ITEMS, MeshRef, SignedAgreement,
    SignedAgreementRevocation,
};
use mesh_core::{Key32, MeshId, Sig64, sig_context};

use crate::{CryptoError, DeviceIdentity, Result, verify};

fn bad(m: impl Into<String>) -> CryptoError {
    CryptoError::Format(m.into())
}

fn ranges_overlap_v4(a: &mesh_core::ipnet::Ipv4Net, b: &mesh_core::ipnet::Ipv4Net) -> bool {
    a.contains(&b.network()) || b.contains(&a.network())
}
fn ranges_overlap_v6(a: &mesh_core::ipnet::Ipv6Net, b: &mesh_core::ipnet::Ipv6Net) -> bool {
    a.contains(&b.network()) || b.contains(&a.network())
}

/// Deux meshes peuvent-ils être fédérés ? (identifiants distincts, plages IPv4 et préfixes ULA disjoints)
pub fn check_meshes(a: &MeshRef, b: &MeshRef) -> Result<()> {
    if a.mesh_id == b.mesh_id || a.authority_key == b.authority_key {
        return Err(bad("un mesh ne se fédère pas avec lui-même"));
    }
    if ranges_overlap_v4(&a.ipv4_range, &b.ipv4_range) {
        return Err(bad(format!("plages IPv4 qui se chevauchent ({} et {})", a.ipv4_range, b.ipv4_range)));
    }
    if ranges_overlap_v6(&a.ula_prefix, &b.ula_prefix) {
        return Err(bad("préfixes ULA qui se chevauchent"));
    }
    Ok(())
}

/// Contrôles de forme d'un accord, sans signature : meshes, bornes, taille des exports. `now` : refus si la période est close.
pub fn check_agreement(ag: &FederationAgreement, now: Option<u64>) -> Result<()> {
    check_meshes(&ag.a, &ag.b)?;
    if ag.not_after <= ag.not_before || ag.not_after - ag.not_before > MAX_AGREEMENT_SECS {
        return Err(bad("période de validité invalide"));
    }
    if let Some(now) = now
        && ag.not_after <= now
    {
        return Err(bad("accord expiré"));
    }
    for e in [&ag.exports_a, &ag.exports_b] {
        if e.roles.len() > MAX_EXPORT_ITEMS || e.nodes.len() > MAX_EXPORT_ITEMS || e.subnets.len() > MAX_EXPORT_ITEMS {
            return Err(bad("trop d'éléments exportés"));
        }
    }
    for m in [&ag.a, &ag.b] {
        if m.name.is_empty() || m.name.chars().count() > 64 || m.name.chars().any(|c| c.is_control()) {
            return Err(bad("nom de mesh invalide"));
        }
        if m.seeds.len() > mesh_core::federation::MAX_SEEDS || m.seeds.iter().any(|s| !mesh_core::federation::valid_seed(s)) {
            return Err(bad("points d'entrée du mesh invalides"));
        }
    }
    Ok(())
}

/// Signature de l'autorité `identity` sur l'accord.
pub fn sign_agreement(identity: &DeviceIdentity, ag: &FederationAgreement) -> Result<Sig64> {
    Ok(identity.sign(sig_context::FEDERATION_AGREEMENT, &ag.encode()?))
}

fn verify_side(ag: &FederationAgreement, key: &Key32, sig: &Option<Sig64>) -> Result<()> {
    let sig = sig.as_ref().ok_or_else(|| bad("signature manquante"))?;
    verify(key, sig_context::FEDERATION_AGREEMENT, &ag.encode()?, sig)
}

/// Vérifie la signature du côté `a` (quand `b_side` est faux) ou `b`, sans exiger l'autre.
pub fn verify_agreement_side(s: &SignedAgreement, b_side: bool) -> Result<()> {
    if b_side {
        verify_side(&s.agreement, &s.agreement.b.authority_key, &s.sig_b)
    } else {
        verify_side(&s.agreement, &s.agreement.a.authority_key, &s.sig_a)
    }
}

/// Vérifie un accord complet : contrôles de forme, DEUX signatures valides. `now` : refus s'il est expiré.
pub fn verify_agreement(s: &SignedAgreement, now: Option<u64>) -> Result<()> {
    check_agreement(&s.agreement, now)?;
    verify_agreement_side(s, false)?;
    verify_agreement_side(s, true)
}

/// Révocation de l'accord (`mesh_id_a`/`mesh_id_b` dans l'ordre de l'accord) signée par `identity`.
pub fn sign_agreement_revocation(identity: &DeviceIdentity, ag: &FederationAgreement, now: u64) -> Result<SignedAgreementRevocation> {
    let revocation = AgreementRevocation { mesh_id_a: ag.a.mesh_id, mesh_id_b: ag.b.mesh_id, serial: ag.serial, revoked_at: now };
    let sig = identity.sign(sig_context::FEDERATION_REVOKE, &revocation.encode()?);
    Ok(SignedAgreementRevocation { revocation, signer: identity.public(), sig })
}

/// Vérifie qu'une révocation vise cet accord et qu'elle est signée par l'autorité de l'un des deux côtés.
pub fn verify_agreement_revocation(r: &SignedAgreementRevocation, ag: &FederationAgreement) -> Result<()> {
    let v = &r.revocation;
    let same = v.serial == ag.serial
        && ((v.mesh_id_a == ag.a.mesh_id && v.mesh_id_b == ag.b.mesh_id) || (v.mesh_id_a == ag.b.mesh_id && v.mesh_id_b == ag.a.mesh_id));
    if !same {
        return Err(bad("révocation d'un autre accord"));
    }
    if r.signer != ag.a.authority_key && r.signer != ag.b.authority_key {
        return Err(CryptoError::BadSignature);
    }
    verify(&r.signer, sig_context::FEDERATION_REVOKE, &v.encode()?, &r.sig)
}

/// État d'un accord vu depuis un mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgreementStatus {
    Active,
    /// Pas encore valide (`not_before` dans le futur).
    Pending,
    Expired,
    Revoked,
    /// Signatures invalides : ignoré.
    Invalid,
}

impl AgreementStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Pending => "pending",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::Invalid => "invalid",
        }
    }
}

/// État d'un accord de `state` à l'instant `now` (signatures et révocation vérifiées).
pub fn agreement_status(state: &FederationState, s: &SignedAgreement, now: u64) -> AgreementStatus {
    if verify_agreement(s, None).is_err() {
        return AgreementStatus::Invalid;
    }
    if let Some(r) = state.revocation_of(&s.agreement)
        && verify_agreement_revocation(r, &s.agreement).is_ok()
    {
        return AgreementStatus::Revoked;
    }
    if s.agreement.not_after <= now {
        AgreementStatus::Expired
    } else if s.agreement.not_before > now {
        AgreementStatus::Pending
    } else {
        AgreementStatus::Active
    }
}

/// Vue des accords de `state` depuis le mesh `me` (affichage : console, statut des nœuds). Les accords qui ne concernent
/// pas `me` sont ignorés ; ceux aux signatures invalides sont marqués `invalid`.
pub fn views(state: &FederationState, me: &MeshId, now: u64) -> Vec<FederationView> {
    state
        .agreements
        .iter()
        .filter_map(|s| {
            let ag = &s.agreement;
            let peer = ag.peer_of(me)?;
            let (out, inn) = if &ag.a.mesh_id == me { (&ag.exports_a, &ag.exports_b) } else { (&ag.exports_b, &ag.exports_a) };
            let st = agreement_status(state, s, now);
            let revoked_by = state.revocation_of(ag).filter(|_| st == AgreementStatus::Revoked).map(|r| {
                if r.signer == ag.a.authority_key { ag.a.name.clone() } else { ag.b.name.clone() }
            });
            Some(FederationView {
                peer_name: peer.name.clone(),
                peer_mesh_id: peer.mesh_id.to_string(),
                peer_fingerprint: mesh_core::authority_fingerprint(&peer.authority_key),
                peer_ipv4_range: peer.ipv4_range.to_string(),
                serial: ag.serial,
                exports_out: out.clone(),
                exports_in: inn.clone(),
                not_before: ag.not_before,
                not_after: ag.not_after,
                state: st.as_str().to_string(),
                revoked_by,
                signed_by_local: if &ag.a.mesh_id == me { ag.signed_by_a.clone() } else { ag.signed_by_b.clone() },
                signed_by_peer: if &ag.a.mesh_id == me { ag.signed_by_b.clone() } else { ag.signed_by_a.clone() },
                traffic: Default::default(),
            })
        })
        .collect()
}

/// Le mesh `me` apparaît-il bien dans l'accord, avec la clé d'autorité donnée ? (côté local d'un accord stocké)
pub fn local_side<'a>(ag: &'a FederationAgreement, me: &MeshId, key: &Key32) -> Option<&'a MeshRef> {
    [&ag.a, &ag.b].into_iter().find(|m| &m.mesh_id == me && &m.authority_key == key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::federation::Exports;

    fn mref(seed: u8, name: &str, v4: &str, ula: &str) -> (MeshRef, DeviceIdentity) {
        let id = DeviceIdentity::from_seed([seed; 32]);
        (MeshRef { mesh_id: MeshId([seed; 16]), name: name.into(), authority_key: id.public(), ipv4_range: v4.parse().unwrap(), ula_prefix: ula.parse().unwrap(), seeds: vec![] }, id)
    }

    fn agreement() -> (FederationAgreement, DeviceIdentity, DeviceIdentity) {
        let (a, ia) = mref(1, "maison", "10.73.0.0/16", "fd00:1::/48");
        let (b, ib) = mref(2, "atelier", "10.74.0.0/16", "fd00:2::/48");
        let ag = FederationAgreement {
            serial: 7,
            a,
            b,
            exports_a: Exports { roles: vec!["exit".into()], nodes: vec!["nas".into()], subnets: vec!["192.168.1.0/24".parse().unwrap()], exits: true },
            exports_b: Exports::default(),
            not_before: 1_000,
            not_after: 100_000,
            signed_by_a: None,
            signed_by_b: None,
        };
        (ag, ia, ib)
    }

    fn signed(ag: &FederationAgreement, ia: &DeviceIdentity, ib: &DeviceIdentity) -> SignedAgreement {
        SignedAgreement { agreement: ag.clone(), sig_a: Some(sign_agreement(ia, ag).unwrap()), sig_b: Some(sign_agreement(ib, ag).unwrap()) }
    }

    #[test]
    fn encodage_canonique_stable() {
        let (ag, _, _) = agreement();
        let e1 = ag.encode().unwrap();
        assert_eq!(e1, ag.encode().unwrap());
        let back: FederationAgreement = mesh_core::from_cbor(&e1).unwrap();
        assert_eq!(back, ag);
        assert_eq!(back.encode().unwrap(), e1, "décoder puis réencoder redonne les mêmes octets");
        // `signed_by_*` vide n'apparaît pas : l'encodage d'un accord F2 ne change pas quand F6 ajoutera le champ.
        let mut with = ag.clone();
        with.signed_by_a = Some("alice".into());
        assert_ne!(with.encode().unwrap(), e1);
        assert!(!String::from_utf8_lossy(&e1).contains("signed_by"));
        // un champ de plus ou un exports différent change les octets signés
        let mut other = ag.clone();
        other.exports_b.exits = true;
        assert_ne!(other.encode().unwrap(), e1);
    }

    #[test]
    fn accord_complet_valide() {
        let (ag, ia, ib) = agreement();
        verify_agreement(&signed(&ag, &ia, &ib), Some(50_000)).unwrap();
    }

    #[test]
    fn signature_manquante_falsifiee_ou_mauvaise_cle() {
        let (ag, ia, ib) = agreement();
        let ok = signed(&ag, &ia, &ib);
        let mut s = ok.clone();
        s.sig_b = None;
        assert!(verify_agreement(&s, Some(5)).is_err());
        let mut s = ok.clone();
        s.sig_a = None;
        assert!(verify_agreement(&s, Some(5)).is_err());
        // accord modifié après signature
        let mut s = ok.clone();
        s.agreement.exports_b.exits = true;
        assert!(matches!(verify_agreement(&s, Some(5)), Err(CryptoError::BadSignature)));
        // signature de a faite avec une autre clé
        let thief = DeviceIdentity::from_seed([9; 32]);
        let mut s = ok.clone();
        s.sig_a = Some(sign_agreement(&thief, &ag).unwrap());
        assert!(verify_agreement(&s, Some(5)).is_err());
        // signatures échangées
        let s = SignedAgreement { agreement: ag.clone(), sig_a: ok.sig_b, sig_b: ok.sig_a };
        assert!(verify_agreement(&s, Some(5)).is_err());
    }

    #[test]
    fn chevauchement_refuse() {
        let (mut ag, ia, ib) = agreement();
        ag.b.ipv4_range = "10.73.128.0/17".parse().unwrap();
        assert!(check_agreement(&ag, None).unwrap_err().to_string().contains("IPv4"));
        assert!(verify_agreement(&signed(&ag, &ia, &ib), None).is_err());
        let (mut ag, _, _) = agreement();
        ag.b.ula_prefix = ag.a.ula_prefix;
        assert!(check_agreement(&ag, None).unwrap_err().to_string().contains("ULA"));
        let (mut ag, _, _) = agreement();
        ag.b.mesh_id = ag.a.mesh_id;
        assert!(check_agreement(&ag, None).is_err());
    }

    #[test]
    fn expiration_et_bornes() {
        let (ag, ia, ib) = agreement();
        let s = signed(&ag, &ia, &ib);
        assert!(verify_agreement(&s, Some(100_000)).is_err(), "not_after dépassé");
        assert!(verify_agreement(&s, Some(99_999)).is_ok());
        let mut bad = ag.clone();
        bad.not_after = bad.not_before;
        assert!(check_agreement(&bad, None).is_err());
        let mut bad = ag.clone();
        bad.not_after = bad.not_before + MAX_AGREEMENT_SECS + 1;
        assert!(check_agreement(&bad, None).is_err());
        let state = FederationState { agreements: vec![s.clone()], revocations: vec![] };
        assert_eq!(agreement_status(&state, &s, 500), AgreementStatus::Pending);
        assert_eq!(agreement_status(&state, &s, 5_000), AgreementStatus::Active);
        assert_eq!(agreement_status(&state, &s, 100_001), AgreementStatus::Expired);
    }

    #[test]
    fn revocation_par_chaque_cote_et_par_aucun_tiers() {
        let (ag, ia, ib) = agreement();
        let s = signed(&ag, &ia, &ib);
        for who in [&ia, &ib] {
            let r = sign_agreement_revocation(who, &ag, 2_000).unwrap();
            verify_agreement_revocation(&r, &ag).unwrap();
            let state = FederationState { agreements: vec![s.clone()], revocations: vec![r] };
            assert_eq!(agreement_status(&state, &s, 5_000), AgreementStatus::Revoked);
        }
        // un tiers ne peut pas révoquer
        let thief = DeviceIdentity::from_seed([9; 32]);
        let r = sign_agreement_revocation(&thief, &ag, 2_000).unwrap();
        assert!(verify_agreement_revocation(&r, &ag).is_err());
        let state = FederationState { agreements: vec![s.clone()], revocations: vec![r] };
        assert_eq!(agreement_status(&state, &s, 5_000), AgreementStatus::Active);
        // un autre numéro de série n'est pas révoqué
        let mut other = ag.clone();
        other.serial = 8;
        let r = sign_agreement_revocation(&ia, &other, 2_000).unwrap();
        assert!(verify_agreement_revocation(&r, &ag).is_err());
        // signature falsifiée (date changée)
        let mut r = sign_agreement_revocation(&ia, &ag, 2_000).unwrap();
        r.revocation.revoked_at = 3;
        assert!(verify_agreement_revocation(&r, &ag).is_err());
    }

    #[test]
    fn points_d_entree_invalides_refuses() {
        let (mut a, _) = mref(1, "a", "10.70.0.0/16", "fd00:1::/48");
        let (b, _) = mref(2, "b", "10.71.0.0/16", "fd00:2::/48");
        let mut ag = FederationAgreement { serial: 1, a: a.clone(), b: b.clone(), exports_a: Default::default(), exports_b: Default::default(), not_before: 1, not_after: 100, signed_by_a: None, signed_by_b: None };
        a.seeds = vec!["ok.example:51820".into()];
        ag.a = a.clone();
        assert!(check_agreement(&ag, None).is_ok());
        ag.a.seeds = vec!["pas valide".into()];
        assert!(check_agreement(&ag, None).is_err());
        ag.a.seeds = (0..9).map(|i| format!("h{i}.example:1")).collect();
        assert!(check_agreement(&ag, None).is_err(), "trop de points d'entrée");
    }
}
