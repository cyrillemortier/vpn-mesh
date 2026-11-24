//! Messages du relais WSS (Contrats v8) partagés par le serveur (`mesh-web`) et le client (`mesh-dataplane`).

use std::time::Duration;

use mesh_core::{ByteBuf, MeshId, Sig64, SignedCert, from_cbor, to_cbor};
use mesh_crypto::DeviceIdentity;
use serde::{Deserialize, Serialize};

/// Contexte de signature du défi (distinct de tous les autres contextes).
pub const RELAY_CTX: &[u8] = b"rust-mesh/relay-auth/v1\0";
/// Taille maximale du premier message.
pub const MAX_HELLO_BYTES: usize = 4096;
/// Charge utile maximale d'une trame (un paquet WireGuard tient dans un MTU).
pub const MAX_PAYLOAD: usize = 2048;
pub const NODE_ID_LEN: usize = 16;
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(2);
pub const FRESHNESS_SECS: u64 = 30;
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Premier message : certificat + défi signé.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientHello {
    pub cert: SignedCert,
    pub ts: u64,
    pub nonce: ByteBuf,
    pub sig: Sig64,
}

pub fn challenge_bytes(mesh_id: &MeshId, ts: u64, nonce: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + 8 + nonce.len());
    v.extend_from_slice(&mesh_id.0);
    v.extend_from_slice(&ts.to_be_bytes());
    v.extend_from_slice(nonce);
    v
}

/// Construit le premier message (côté client).
pub fn build_hello(identity: &DeviceIdentity, cert: &SignedCert, mesh_id: &MeshId, ts: u64) -> mesh_core::Result<Vec<u8>> {
    let nonce = mesh_core::random_bytes::<16>()?.to_vec();
    let sig = identity.sign(RELAY_CTX, &challenge_bytes(mesh_id, ts, &nonce));
    to_cbor(&ClientHello { cert: cert.clone(), ts, nonce: ByteBuf(nonce), sig })
}

/// Décode un premier message (taille déjà contrôlée par l'appelant).
pub fn decode_hello(raw: &[u8]) -> mesh_core::Result<ClientHello> {
    from_cbor(raw)
}
