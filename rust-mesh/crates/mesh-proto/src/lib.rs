//! Protocole de contrôle de rust-mesh.
//!
//! Les messages de contrôle circulent sur le MÊME socket UDP que WireGuard :
//! ainsi un trou NAT ouvert par l'un sert à l'autre (hole punching commun).
//! Les paquets WireGuard commencent par un type 1..=4 suivi de trois octets
//! nuls ; un paquet de contrôle commence par `MAGIC` (premier octet 0xFF),
//! ce qui rend le démultiplexage trivial et sans ambiguïté.
//!
//! Chaque message est signé par la clé d'identité Ed25519 de l'émetteur, et
//! transporte son certificat de membre signé par l'autorité du mesh.

use std::net::SocketAddr;

use mesh_core::{
    ByteBuf, MemberCert, MeshParams, NodeId, Sig64, SignedCert, from_cbor, sig_context, to_cbor,
};
use mesh_crypto::DeviceIdentity;
use serde::{Deserialize, Serialize};

/// En-tête des paquets de contrôle : 0xFF 'R' 'M' version.
pub const MAGIC: [u8; 4] = [0xFF, b'R', b'M', 0x01];

/// Nombre maximal d'indices de pairs par Hello (garde le paquet < ~1200 o).
pub const MAX_HINTS: usize = 12;
/// Nombre maximal d'endpoints par indice / endpoints locaux annoncés.
pub const MAX_ENDPOINTS: usize = 4;
/// Tolérance d'horloge pour les messages de contrôle.
pub const MAX_CLOCK_SKEW_MS: u64 = 120_000;

#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("pas un paquet de contrôle")]
    NotControl,
    #[error("décodage : {0}")]
    Decode(String),
    #[error("encodage : {0}")]
    Encode(String),
    #[error("certificat rejeté : {0}")]
    Cert(mesh_crypto::CryptoError),
    #[error("signature du message invalide")]
    BadSignature,
    #[error("l'émetteur ne correspond pas au certificat")]
    SenderMismatch,
    #[error("horodatage hors tolérance")]
    Stale,
}

pub type Result<T> = std::result::Result<T, ProtoError>;

pub fn is_control(packet: &[u8]) -> bool {
    packet.len() > MAGIC.len() && packet[..MAGIC.len()] == MAGIC
}

/// Enveloppe signée.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub sender: NodeId,
    pub timestamp_ms: u64,
    /// CBOR d'un `Message`.
    pub payload: ByteBuf,
    pub signature: Sig64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Message {
    Hello(Hello),
}

/// Message unique de la phase 1 : présentation + rendez-vous.
///
/// - `cert` : preuve d'appartenance au mesh ;
/// - `observed_addr` : l'adresse sous laquelle l'émetteur voit le
///   destinataire (équivalent STUN : le destinataire apprend son endpoint
///   public) ;
/// - `local_endpoints` : adresses LAN de l'émetteur (chemin direct local) ;
/// - `hints` : endpoints connus d'autres pairs, pour que le destinataire
///   tente un hole punching direct vers eux.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub cert: SignedCert,
    /// `true` si ce Hello répond à un Hello reçu (évite les boucles).
    pub reply: bool,
    pub observed_addr: Option<SocketAddr>,
    pub local_endpoints: Vec<SocketAddr>,
    pub hints: Vec<PeerHint>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerHint {
    pub node_id: NodeId,
    pub endpoints: Vec<SocketAddr>,
}

fn signed_bytes(sender: &NodeId, timestamp_ms: u64, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + 8 + payload.len());
    v.extend_from_slice(&sender.0);
    v.extend_from_slice(&timestamp_ms.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

/// Encode et signe un message de contrôle prêt à être envoyé en UDP.
pub fn encode(
    identity: &DeviceIdentity,
    sender: NodeId,
    timestamp_ms: u64,
    message: &Message,
) -> Result<Vec<u8>> {
    let payload = to_cbor(message).map_err(|e| ProtoError::Encode(e.to_string()))?;
    let signature = identity.sign(
        sig_context::CONTROL,
        &signed_bytes(&sender, timestamp_ms, &payload),
    );
    let env = Envelope { sender, timestamp_ms, payload: ByteBuf(payload), signature };
    let mut out = MAGIC.to_vec();
    out.extend(to_cbor(&env).map_err(|e| ProtoError::Encode(e.to_string()))?);
    Ok(out)
}

/// Hello dont l'origine et l'appartenance au mesh ont été vérifiées.
#[derive(Clone, Debug)]
pub struct VerifiedHello {
    pub sender: NodeId,
    pub timestamp_ms: u64,
    pub cert: MemberCert,
    pub hello: Hello,
}

/// Décode et vérifie un paquet de contrôle :
/// 1. certificat signé par l'autorité du mesh, bon MeshId, non expiré ;
/// 2. émetteur de l'enveloppe = NodeId du certificat ;
/// 3. signature de l'enveloppe par la clé d'identité du certificat ;
/// 4. horodatage dans la tolérance `MAX_CLOCK_SKEW_MS`.
///
/// L'anti-rejeu fin (horodatage strictement croissant par émetteur) est à la
/// charge de l'appelant, qui connaît l'historique.
pub fn open(packet: &[u8], mesh: &MeshParams, now_ms: u64) -> Result<VerifiedHello> {
    if !is_control(packet) {
        return Err(ProtoError::NotControl);
    }
    let env: Envelope =
        from_cbor(&packet[MAGIC.len()..]).map_err(|e| ProtoError::Decode(e.to_string()))?;
    if env.timestamp_ms.abs_diff(now_ms) > MAX_CLOCK_SKEW_MS {
        return Err(ProtoError::Stale);
    }
    let Message::Hello(hello) =
        from_cbor(&env.payload.0).map_err(|e| ProtoError::Decode(e.to_string()))?;
    let cert = mesh_crypto::verify_cert(
        &mesh.authority_key,
        &mesh.mesh_id,
        &hello.cert,
        now_ms / 1000,
    )
    .map_err(ProtoError::Cert)?;
    if cert.node_id != env.sender {
        return Err(ProtoError::SenderMismatch);
    }
    mesh_crypto::verify(
        &cert.identity_key,
        sig_context::CONTROL,
        &signed_bytes(&env.sender, env.timestamp_ms, &env.payload.0),
        &env.signature,
    )
    .map_err(|_| ProtoError::BadSignature)?;
    Ok(VerifiedHello { sender: env.sender, timestamp_ms: env.timestamp_ms, cert, hello })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::{Key32, MeshId};
    use std::net::Ipv4Addr;

    fn setup() -> (DeviceIdentity, MeshParams, DeviceIdentity, SignedCert, NodeId) {
        let authority = DeviceIdentity::generate().unwrap();
        let mesh = MeshParams {
            version: 1,
            mesh_id: MeshId([1; 16]),
            name: "t".into(),
            epoch: 1,
            address_space: "10.73.0.0/16".parse().unwrap(),
            authority_key: authority.public(),
            created_at: 0,
        };
        let node = DeviceIdentity::generate().unwrap();
        let node_id = NodeId([5; 16]);
        let cert = MemberCert {
            version: 1,
            mesh_id: mesh.mesh_id,
            node_id,
            name: "a".into(),
            identity_key: node.public(),
            wg_key: Key32([0; 32]),
            mesh_ip: Ipv4Addr::new(10, 73, 0, 2),
            routes: vec![],
            roles: vec![],
            serial: 1,
            issued_at: 0,
            expires_at: None,
        };
        let signed = mesh_crypto::sign_cert(&authority, &cert).unwrap();
        (authority, mesh, node, signed, node_id)
    }

    fn hello(cert: SignedCert) -> Message {
        Message::Hello(Hello {
            cert,
            reply: false,
            observed_addr: Some("1.2.3.4:5".parse().unwrap()),
            local_endpoints: vec!["192.168.1.2:51820".parse().unwrap()],
            hints: vec![PeerHint { node_id: NodeId([7; 16]), endpoints: vec![] }],
        })
    }

    #[test]
    fn roundtrip_and_not_wireguard() {
        let (_a, mesh, node, cert, id) = setup();
        let pkt = encode(&node, id, 1_000_000, &hello(cert)).unwrap();
        assert!(is_control(&pkt));
        assert!(pkt.len() < 1200, "Hello trop gros : {}", pkt.len());
        let v = open(&pkt, &mesh, 1_000_500).unwrap();
        assert_eq!(v.sender, id);
        assert!(!is_control(&[4, 0, 0, 0, 1, 2, 3]));
    }

    #[test]
    fn rejects_forgery_and_stale() {
        let (_a, mesh, node, cert, id) = setup();
        // Un tiers qui rejoue le certificat mais signe avec sa propre clé.
        let thief = DeviceIdentity::generate().unwrap();
        let pkt = encode(&thief, id, 1_000_000, &hello(cert.clone())).unwrap();
        assert!(matches!(open(&pkt, &mesh, 1_000_000), Err(ProtoError::BadSignature)));
        // Mauvais émetteur déclaré.
        let pkt = encode(&node, NodeId([9; 16]), 1_000_000, &hello(cert.clone())).unwrap();
        assert!(matches!(open(&pkt, &mesh, 1_000_000), Err(ProtoError::SenderMismatch)));
        // Trop vieux.
        let pkt = encode(&node, id, 1_000_000, &hello(cert)).unwrap();
        assert!(matches!(open(&pkt, &mesh, 1_000_000 + MAX_CLOCK_SKEW_MS + 1), Err(ProtoError::Stale)));
    }
}
