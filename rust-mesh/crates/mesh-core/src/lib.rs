//! Types partagés par tous les composants de rust-mesh.
//!
//! Ce crate ne contient aucune logique réseau ni cryptographique : uniquement
//! les modèles de données (identifiants, paramètres du mesh, certificats de
//! membre, demandes d'adhésion) et leur encodage (CBOR + base64url).

use std::fmt;
use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ipnet::Ipv4Net;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use ipnet;

pub mod dns;
pub mod federation;
pub mod ipv6;
pub use dns::DnsPolicy;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("encodage CBOR : {0}")]
    Encode(String),
    #[error("décodage CBOR : {0}")]
    Decode(String),
    #[error("token invalide : {0}")]
    Token(String),
    #[error("générateur aléatoire indisponible : {0}")]
    Random(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// Contextes de signature (séparation de domaine) : une signature produite
/// pour un usage ne peut jamais être rejouée pour un autre.
pub mod sig_context {
    pub const MEMBER_CERT: &[u8] = b"rust-mesh/member-cert/v1\0";
    pub const JOIN_REQUEST: &[u8] = b"rust-mesh/join-request/v1\0";
    pub const CONTROL: &[u8] = b"rust-mesh/control/v1\0";
    pub const INVITE: &[u8] = b"rust-mesh/invite/v1\0";
    pub const JOIN_ONLINE: &[u8] = b"rust-mesh/join-online/v1\0";
    pub const REVOCATION_LIST: &[u8] = b"rust-mesh/revocation-list/v1\0";
    pub const RENEW: &[u8] = b"rust-mesh/renew/v1\0";
    /// Preuve de remplacement d'une ancienne identité (Contrats v10).
    /// Authentification mutuelle du transport Raft entre répliques d'autorité (Contrats v11).
    pub const RAFT_AUTH: &[u8] = b"rust-mesh/raft-auth/v1\0";
    pub const REPLACE: &[u8] = b"rust-mesh/replace/v1\0";
    /// Contexte de membres du mesh, signé par l'autorité (Contrats v13).
    pub const MESH_CONTEXT: &[u8] = b"rust-mesh/mesh-context/v1\0";
    /// Accord de fédération (chaque autorité signe) et sa révocation (Contrats v32).
    pub const FEDERATION_AGREEMENT: &[u8] = b"rust-mesh/federation-agreement/v1\0";
    pub const FEDERATION_REVOKE: &[u8] = b"rust-mesh/federation-revoke/v1\0";
    /// Rapport d'état d'un nœud pendant une migration (Contrats v35), signé par sa clé d'identité.
    pub const MIGRATION_REPORT: &[u8] = b"rust-mesh/migration-report/v1\0";
}

// ---------------------------------------------------------------------------
// Utilitaires
// ---------------------------------------------------------------------------

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Empreinte de la clé d'autorité (Contrats v5) : clé publique Ed25519 en hexadécimal minuscule (64 car.).
/// Publique par nature ; sert à épingler l'autorité dans les liens d'enrôlement (`#ak=`).
pub fn authority_fingerprint(key: &Key32) -> String {
    hex::encode(key.as_bytes())
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| CoreError::Random(e.to_string()))?;
    Ok(buf)
}

pub fn to_cbor<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).map_err(|e| CoreError::Encode(e.to_string()))?;
    Ok(out)
}

pub fn from_cbor<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T> {
    // ciborium refuse les chaînes d'octets plus longues que son tampon de travail (4 Kio par défaut) : un tampon
    // par fil, dimensionné pour les contextes du mesh (listes de révocation et de membres volumineuses comprises).
    thread_local! {
        static SCRATCH: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0u8; MAX_CONTEXT_BYTES + 4096]);
    }
    SCRATCH.with(|s| match s.try_borrow_mut() {
        Ok(mut buf) => ciborium::de::from_reader_with_buffer(bytes, &mut buf[..]),
        Err(_) => ciborium::from_reader(bytes),
    })
    .map_err(|e| CoreError::Decode(e.to_string()))
}

pub fn b64_encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn b64_decode(s: &str) -> std::result::Result<Vec<u8>, String> {
    STANDARD.decode(s.trim()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Octets sérialisés en base64 (lisibles dans TOML/JSON, compacts en CBOR)
// ---------------------------------------------------------------------------

macro_rules! fixed_bytes {
    ($name:ident, $len:expr) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(pub [u8; $len]);

        impl $name {
            pub fn as_bytes(&self) -> &[u8; $len] {
                &self.0
            }
            pub fn to_base64(&self) -> String {
                b64_encode(&self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.to_base64())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.to_base64())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                if s.is_human_readable() {
                    s.serialize_str(&self.to_base64())
                } else {
                    s.serialize_bytes(&self.0)
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                let bytes: Vec<u8> = if d.is_human_readable() {
                    let s = String::deserialize(d)?;
                    b64_decode(&s).map_err(D::Error::custom)?
                } else {
                    ByteBuf::deserialize(d)?.0
                };
                let arr: [u8; $len] = bytes.try_into().map_err(|v: Vec<u8>| {
                    D::Error::custom(format!(
                        "{} : {} octets attendus, {} reçus",
                        stringify!($name),
                        $len,
                        v.len()
                    ))
                })?;
                Ok($name(arr))
            }
        }
    };
}

fixed_bytes!(Key32, 32);
fixed_bytes!(Sig64, 64);

/// Tampon d'octets de taille variable.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ByteBuf(pub Vec<u8>);

impl fmt::Debug for ByteBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ByteBuf({} octets)", self.0.len())
    }
}

impl Serialize for ByteBuf {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.serialize_str(&b64_encode(&self.0))
        } else {
            s.serialize_bytes(&self.0)
        }
    }
}

impl<'de> Deserialize<'de> for ByteBuf {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ByteBuf;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("des octets ou une chaîne base64")
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> std::result::Result<ByteBuf, E> {
                Ok(ByteBuf(v.to_vec()))
            }
            fn visit_byte_buf<E: serde::de::Error>(
                self,
                v: Vec<u8>,
            ) -> std::result::Result<ByteBuf, E> {
                Ok(ByteBuf(v))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> std::result::Result<ByteBuf, E> {
                b64_decode(v).map(ByteBuf).map_err(E::custom)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<ByteBuf, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = seq.next_element::<u8>()? {
                    out.push(b);
                }
                Ok(ByteBuf(out))
            }
        }
        if d.is_human_readable() {
            d.deserialize_str(V)
        } else {
            d.deserialize_bytes(V)
        }
    }
}

// ---------------------------------------------------------------------------
// Identifiants
// ---------------------------------------------------------------------------

macro_rules! id16 {
    ($name:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; 16]);

        impl $name {
            pub fn random() -> Result<Self> {
                Ok(Self(random_bytes::<16>()?))
            }
            /// Forme courte (8 caractères hexadécimaux) pour l'affichage.
            pub fn short(&self) -> String {
                hex::encode(&self.0[..4])
            }
            /// Forme UUID (8-4-4-4-12 hexadécimaux) : nom d'hôte public d'un mesh (`<uuid>.<domaine>`, Contrats v10).
            pub fn uuid(&self) -> String {
                let h = hex::encode(self.0);
                format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&hex::encode(self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.short())
            }
        }

        impl std::str::FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> std::result::Result<Self, String> {
                let v = hex::decode(s.trim()).map_err(|e| e.to_string())?;
                let arr: [u8; 16] = v
                    .try_into()
                    .map_err(|_| format!("{} : 16 octets attendus", stringify!($name)))?;
                Ok(Self(arr))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                if s.is_human_readable() {
                    s.serialize_str(&self.to_string())
                } else {
                    s.serialize_bytes(&self.0)
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                if d.is_human_readable() {
                    let s = String::deserialize(d)?;
                    s.parse().map_err(D::Error::custom)
                } else {
                    let b = ByteBuf::deserialize(d)?.0;
                    let arr: [u8; 16] = b
                        .try_into()
                        .map_err(|_| D::Error::custom("identifiant : 16 octets attendus"))?;
                    Ok(Self(arr))
                }
            }
        }
    };
}

id16!(NodeId);
id16!(MeshId);
id16!(InviteId);

// ---------------------------------------------------------------------------
// Paramètres du mesh (Genesis)
// ---------------------------------------------------------------------------

/// Paramètres immuables du mesh, créés par `mesh init` (objet Genesis).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeshParams {
    pub version: u8,
    pub mesh_id: MeshId,
    pub name: String,
    pub epoch: u64,
    /// Plage d'adresses du mesh, ex. 10.73.0.0/16.
    pub address_space: Ipv4Net,
    /// Clé Ed25519 de l'autorité de registre. Phase 1 : clé du fondateur.
    /// Phase 3 : remplacée par l'état répliqué des voters.
    pub authority_key: Key32,
    pub created_at: u64,
}

// ---------------------------------------------------------------------------
// Certificat de membre
// ---------------------------------------------------------------------------

/// Contenu d'un certificat de membre. Lie l'identité logique (NodeId + clé
/// Ed25519) à la clé WireGuard courante, à l'adresse mesh et aux capacités
/// approuvées par l'autorité.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemberCert {
    pub version: u8,
    pub mesh_id: MeshId,
    pub node_id: NodeId,
    pub name: String,
    pub identity_key: Key32,
    pub wg_key: Key32,
    pub mesh_ip: Ipv4Addr,
    /// Sous-réseaux que ce nœud est autorisé à router (subnet router).
    /// L'annonce est l'approbation : seule l'autorité peut les inscrire ici.
    pub routes: Vec<Ipv4Net>,
    pub roles: Vec<String>,
    /// Numéro croissant : un certificat plus récent remplace le précédent.
    pub serial: u64,
    pub issued_at: u64,
    pub expires_at: Option<u64>,
    /// Propriétaire humain authentifié par OIDC à l'enrôlement (Contrats v4) :
    /// `preferred_username`, sinon e-mail. Absent pour les nœuds admis sans OIDC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Claim `sub` de l'ID token (identifiant stable de l'humain chez l'émetteur).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_sub: Option<String>,
}

/// Rôle donnant le droit d'inviter un appareil (créer des codes d'enrôlement par le mesh).
pub const ROLE_INVITE: &str = "invite";

/// Vrai si ces rôles autorisent à inviter : `invite`, ou `admin` / `authority` qui l'impliquent.
pub fn roles_allow_invite(roles: &[String]) -> bool {
    roles.iter().any(|r| matches!(r.as_str(), "invite" | "admin" | "authority"))
}

/// Rôle donnant le droit d'être nœud de sortie (Contrats v12) : décerné par l'autorité.
pub const ROLE_EXIT: &str = "exit";

/// Vrai si ces rôles autorisent à offrir une sortie Internet. `admin` / `authority` ne l'impliquent PAS :
/// le rôle doit être accordé explicitement (un nœud de sortie voit le trafic en clair de ses clients).
pub fn roles_allow_exit(roles: &[String]) -> bool {
    roles.iter().any(|r| r == ROLE_EXIT)
}

/// Rôle donnant le droit d'annoncer des DNS partagés aux autres nœuds (Contrats v25) : décerné par l'autorité.
pub const ROLE_DNS: &str = "dns";

/// Vrai si ces rôles autorisent à annoncer des DNS partagés. Comme `exit`, jamais implicite (`admin` / `authority` ne suffisent pas) :
/// un serveur annoncé voit les noms demandés par tous les clients qui l'utilisent.
pub fn roles_allow_dns(roles: &[String]) -> bool {
    roles.iter().any(|r| r == ROLE_DNS)
}

/// Préfixe des étiquettes (`tag:<nom>`) stockées dans `roles` (Contrats v37).
pub const TAG_PREFIX: &str = "tag:";

/// Vrai si `role` est une étiquette (`tag:<nom>`).
pub fn is_tag(role: &str) -> bool {
    role.starts_with(TAG_PREFIX) && role.len() > TAG_PREFIX.len()
}

/// Normalise une étiquette (`"serveur"` ou `"tag:Serveur_1"` -> `Some("tag:serveur_1")`) :
/// trim, minuscule, retire le préfixe `tag:` éventuel, vérifie que le nom fait `1..=32` caractères parmi `[a-z0-9_-]`.
pub fn normalize_tag(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    let nom = s.strip_prefix(TAG_PREFIX).unwrap_or(&s);
    if !(1..=32).contains(&nom.len()) {
        return None;
    }
    if !nom.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-') {
        return None;
    }
    Some(format!("{TAG_PREFIX}{nom}"))
}

impl MemberCert {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|exp| now >= exp)
    }

    /// Droit d'inviter (rôle `invite`, ou `admin` / `authority` qui l'impliquent).
    pub fn can_invite(&self) -> bool {
        roles_allow_invite(&self.roles)
    }

    /// Droit d'offrir une sortie Internet (rôle `exit`, explicite).
    pub fn can_exit(&self) -> bool {
        roles_allow_exit(&self.roles)
    }

    /// Droit d'annoncer des DNS partagés (rôle `dns`, explicite, Contrats v25).
    pub fn can_dns(&self) -> bool {
        roles_allow_dns(&self.roles)
    }

    /// Étiquettes (`tag:<nom>`) portées par ce certificat (Contrats v37).
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        self.roles.iter().map(String::as_str).filter(|r| is_tag(r))
    }

    /// Vrai si ce certificat porte l'étiquette `tag` (avec ou sans préfixe `tag:`, insensible à la casse).
    pub fn has_tag(&self, tag: &str) -> bool {
        normalize_tag(tag).is_some_and(|norm| self.roles.iter().any(|r| r == &norm))
    }
}

/// Certificat signé. On signe les octets CBOR exacts du corps : aucun besoin
/// de canonicalisation, le vérificateur décode ce qu'il a vérifié.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedCert {
    pub body: ByteBuf,
    pub signature: Sig64,
}

impl SignedCert {
    /// Décode le corps SANS vérifier la signature. Utiliser
    /// `mesh_crypto::verify_cert` pour obtenir un certificat de confiance.
    pub fn decode_unverified(&self) -> Result<MemberCert> {
        from_cbor(&self.body.0)
    }
}

// ---------------------------------------------------------------------------
// Demande d'adhésion / admission
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequestBody {
    pub version: u8,
    pub node_id: NodeId,
    pub name: String,
    pub identity_key: Key32,
    pub wg_key: Key32,
    pub created_at: u64,
    /// Anciennes identités de cet appareil que la nouvelle remplace (Contrats v10) : chaque preuve est signée
    /// par la clé de l'ancienne identité. L'autorité ne révoque que sur preuve valide. Absent : aucun remplacement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<ReplaceProof>,
}

/// Preuve qu'une ancienne identité (`node_id`) accepte d'être remplacée par la nouvelle demande (Contrats v10).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplaceProof {
    /// Ancien nœud à remplacer.
    pub node_id: NodeId,
    /// Signature (contexte `REPLACE`) de l'ancienne clé d'identité sur un `ReplaceStatement` lié à la nouvelle demande.
    pub signature: Sig64,
}

/// Texte signé par l'ancienne identité : lie le remplacement à la nouvelle identité et à la date de la demande.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplaceStatement {
    pub old_node_id: NodeId,
    pub new_node_id: NodeId,
    pub new_identity_key: Key32,
    pub new_wg_key: Key32,
    pub created_at: u64,
}

/// Demande signée par la clé d'identité du nouveau device (preuve de
/// possession de la clé privée).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinRequest {
    pub body: ByteBuf,
    pub signature: Sig64,
}

/// Réponse de l'autorité : paramètres du mesh + certificat + seeds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdmissionBundle {
    pub version: u8,
    pub mesh: MeshParams,
    pub cert: SignedCert,
    /// Points de contact initiaux "hôte:port" (LAN, DNS, IP publique…).
    pub seeds: Vec<String>,
    /// Certificat de l'autorité elle-même (Contrats v9) : identité, clé WireGuard et IP mesh connues dès l'enrôlement,
    /// pour joindre l'autorité par le relais sans avoir reçu de Hello. Absent chez une autorité 0.3.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_cert: Option<SignedCert>,
}

// ---------------------------------------------------------------------------
// Invitation en ligne
// ---------------------------------------------------------------------------

/// Contenu d'une invitation, signé par l'autorité (contexte INVITE).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InviteBody {
    pub version: u8,
    pub mesh: MeshParams,
    pub invite_id: InviteId,
    pub issuer: NodeId,
    pub seeds: Vec<String>,
    pub roles: Vec<String>,
    pub routes: Vec<Ipv4Net>,
    pub max_uses: u32,
    pub created_at: u64,
    pub expires_at: u64,
    /// Durée de vie (secondes) des certificats émis via cette invitation
    /// (absent : politique par défaut de l'autorité, sinon pas d'expiration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_ttl_secs: Option<u64>,
    /// Contrats v4 : l'enrôlement exige un ID token OIDC valide.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_oidc: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_client_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Invite {
    pub body: ByteBuf,
    pub signature: Sig64,
}

impl Invite {
    /// Décode le corps SANS vérifier la signature.
    pub fn decode_unverified(&self) -> Result<InviteBody> {
        from_cbor(&self.body.0)
    }
}

pub const INVITE_PREFIX: &str = "rminv1.";

// ---------------------------------------------------------------------------
// Révocation (Contrats v3)
// ---------------------------------------------------------------------------

/// Nombre maximal d'entrées d'une liste de révocation (tient dans un datagramme UDP).
pub const MAX_CRL_ENTRIES: usize = 200;
/// Longueur maximale (caractères) du motif d'une révocation.
pub const MAX_REVOCATION_REASON: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevokedEntry {
    pub node_id: NodeId,
    pub reason: String,
    pub revoked_at: u64,
}

/// Liste de révocation : instantané COMPLET et versionné (la version la plus
/// haute remplace les précédentes).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevocationList {
    pub mesh_id: MeshId,
    /// Strictement croissante : une liste n'est acceptée que si sa version dépasse la courante.
    pub version: u64,
    pub entries: Vec<RevokedEntry>,
    pub issued_at: u64,
}

impl RevocationList {
    /// Liste vide (version 0), état initial de tout nœud.
    pub fn empty(mesh_id: MeshId) -> Self {
        Self { mesh_id, version: 0, entries: Vec::new(), issued_at: 0 }
    }
    pub fn get(&self, id: &NodeId) -> Option<&RevokedEntry> {
        self.entries.iter().find(|e| &e.node_id == id)
    }
    pub fn is_revoked(&self, id: &NodeId) -> bool {
        self.get(id).is_some()
    }
}

/// Liste signée par l'autorité (contexte REVOCATION_LIST), sur les octets CBOR exacts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedRevocationList {
    pub body: ByteBuf,
    pub signature: Sig64,
}

impl SignedRevocationList {
    /// Décode le corps SANS vérifier la signature.
    pub fn decode_unverified(&self) -> Result<RevocationList> {
        from_cbor(&self.body.0)
    }
}

// ---------------------------------------------------------------------------
// Contexte du mesh partagé par tous les appareils (Contrats v13)
// ---------------------------------------------------------------------------

/// Taille maximale du corps CBOR d'un contexte (au-delà : refusé à l'émission comme à la réception).
pub const MAX_CONTEXT_BYTES: usize = 128 * 1024;

/// Membre dans le contexte : de quoi vérifier un pair sans joindre le quorum.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextMember {
    pub node_id: NodeId,
    pub name: String,
    pub mesh_ip: Ipv4Addr,
    pub identity_key: Key32,
    pub roles: Vec<String>,
    /// Série du dernier certificat émis.
    pub serial: u64,
}

/// Points d'entrée publics du mesh.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntryPoints {
    /// URL publique du portail (`https://<uuid>.mortier.live`), si connue.
    #[serde(default)]
    pub public_url: Option<String>,
    /// URL du relais WSS public, si connue.
    #[serde(default)]
    pub relay_url: Option<String>,
}

/// Contexte du mesh : paramètres, membres, version de la liste de révocation (liste embarquée), votants, points d'entrée.
/// `version` est strictement croissante ; un appareil n'adopte qu'un contexte plus récent que le sien.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeshContext {
    pub mesh: MeshParams,
    pub version: u64,
    pub issued_at: u64,
    pub members: Vec<ContextMember>,
    pub crl_version: u64,
    /// Liste de révocation signée correspondante (vérifiable seule : elle porte sa propre signature d'autorité).
    #[serde(default)]
    pub crl: Option<SignedRevocationList>,
    /// Identifiants Raft (8 premiers octets du `node_id`, hexadécimal) des votants du quorum.
    #[serde(default)]
    pub voters: Vec<String>,
    #[serde(default)]
    pub entry_points: EntryPoints,
    /// Politique DNS du mesh (Contrats v20).
    #[serde(default)]
    pub dns: DnsPolicy,
    /// Accords de fédération et leurs révocations (Contrats v32) ; absent des contextes anciens.
    #[serde(default)]
    pub federation: federation::FederationState,
}

impl MeshContext {
    pub fn member(&self, id: &NodeId) -> Option<&ContextMember> {
        self.members.iter().find(|m| &m.node_id == id)
    }
    /// Contenu hors `version` et `issued_at` : sert à détecter un changement réel.
    pub fn same_content(&self, o: &MeshContext) -> bool {
        self.mesh == o.mesh
            && self.members == o.members
            && self.crl_version == o.crl_version
            && self.voters == o.voters
            && self.entry_points == o.entry_points
            && self.dns == o.dns
            && self.federation == o.federation
    }
}

/// Contexte signé par l'autorité (contexte `MESH_CONTEXT`), sur les octets CBOR exacts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedContext {
    pub body: ByteBuf,
    pub signature: Sig64,
}

impl SignedContext {
    pub fn decode_unverified(&self) -> Result<MeshContext> {
        from_cbor(&self.body.0)
    }
}

// ---------------------------------------------------------------------------
// Tokens texte (copier/coller, QR code, lien…)
// ---------------------------------------------------------------------------

pub const JOIN_REQUEST_PREFIX: &str = "rmjoin1.";
pub const ADMISSION_PREFIX: &str = "rmadmit1.";

pub fn encode_token<T: Serialize>(prefix: &str, value: &T) -> Result<String> {
    Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(to_cbor(value)?)))
}

pub fn decode_token<T: for<'de> Deserialize<'de>>(prefix: &str, token: &str) -> Result<T> {
    let token = token.trim();
    let payload = token
        .strip_prefix(prefix)
        .ok_or_else(|| CoreError::Token(format!("préfixe attendu : {prefix}")))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|e| CoreError::Token(e.to_string()))?;
    from_cbor(&bytes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mesh_id_en_uuid() {
        let id = MeshId([0xab; 16]);
        assert_eq!(id.uuid(), "abababab-abab-abab-abab-abababababab");
        assert_eq!(id.uuid().replace('-', ""), id.to_string());
    }

    use super::*;

    #[test]
    fn droit_d_inviter_selon_les_roles() {
        let r = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(roles_allow_invite(&r(&["member", "invite"])));
        assert!(roles_allow_invite(&r(&["admin"])), "admin implique invite");
        assert!(roles_allow_invite(&r(&["authority"])), "authority implique invite");
        assert!(!roles_allow_invite(&r(&["member"])));
        assert!(!roles_allow_invite(&[]));
        assert!(roles_allow_exit(&r(&["member", "exit"])));
        assert!(!roles_allow_exit(&r(&["admin", "authority", "invite"])), "exit n'est jamais implicite");
        assert!(roles_allow_dns(&r(&["member", "dns"])));
        assert!(!roles_allow_dns(&r(&["admin", "authority", "invite", "exit"])), "dns n'est jamais implicite");
    }

    #[test]
    fn key_roundtrip_cbor_and_json_like() {
        let k = Key32([7u8; 32]);
        let cbor = to_cbor(&k).unwrap();
        assert_eq!(cbor.len(), 34, "CBOR doit encoder 32 octets bruts");
        let back: Key32 = from_cbor(&cbor).unwrap();
        assert_eq!(back, k);
    }

    #[test]
    fn token_roundtrip() {
        let id = NodeId([1; 16]);
        let t = encode_token("x1.", &id).unwrap();
        let back: NodeId = decode_token("x1.", &t).unwrap();
        assert_eq!(back, id);
        assert!(decode_token::<NodeId>("y1.", &t).is_err());
    }

    #[test]
    fn etiquettes_normalisation_et_certificat() {
        assert_eq!(normalize_tag("serveur").as_deref(), Some("tag:serveur"));
        assert_eq!(normalize_tag(" tag:Serveur_1-a ").as_deref(), Some("tag:serveur_1-a"));
        assert_eq!(normalize_tag("TAG:Prod_01").as_deref(), Some("tag:prod_01"));
        assert_eq!(normalize_tag(""), None);
        assert_eq!(normalize_tag("tag:"), None);
        assert_eq!(normalize_tag("tag:tag:x"), None);
        assert_eq!(normalize_tag("a b"), None);
        assert_eq!(normalize_tag(&"a".repeat(33)), None);
        assert!(is_tag("tag:serveur") && !is_tag("tag:") && !is_tag("member"));

        let cert = MemberCert {
            version: 1,
            mesh_id: MeshId([1; 16]),
            node_id: NodeId([2; 16]),
            name: "n".into(),
            identity_key: Key32([3; 32]),
            wg_key: Key32([4; 32]),
            mesh_ip: Ipv4Addr::new(10, 73, 0, 2),
            routes: vec![],
            roles: vec!["member".into(), "tag:serveur".into(), "tag:prod_1".into()],
            serial: 1,
            issued_at: 0,
            expires_at: None,
            owner: None,
            owner_sub: None,
        };
        assert_eq!(cert.tags().collect::<Vec<_>>(), vec!["tag:serveur", "tag:prod_1"]);
        assert!(cert.has_tag("serveur") && cert.has_tag("TAG:Serveur") && cert.has_tag("tag:prod_1"));
        assert!(!cert.has_tag("member") && !cert.has_tag("autre"));
    }
}
