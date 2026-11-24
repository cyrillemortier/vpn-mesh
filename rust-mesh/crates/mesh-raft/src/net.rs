//! Transport Raft : TCP sur l'IP mesh, trames `u32` + JSON, authentification mutuelle par certificat de membre.
//!
//! Poignée de main : le serveur envoie un défi (16 octets) ; le client répond avec son certificat, son propre défi et la
//! signature du défi du serveur ; le serveur vérifie puis répond avec son certificat et la signature du défi du client.
//! Chaque côté exige un certificat signé par l'autorité du mesh, non expiré, non révoqué, portant le rôle `authority`.
//! Le trafic circule dans le tunnel WireGuard du mesh (chiffré) ; aucun message Raft n'est lu avant la poignée de main.

use std::sync::Arc;
use std::time::Duration;

use mesh_core::{Key32, MeshId, NodeId, Sig64, SignedCert};
use mesh_crypto::DeviceIdentity;
use mesh_node::authority::{AuthCmd, AuthReply};
use openraft::error::{InstallSnapshotError, NetworkError, RPCError, RaftError};
use openraft::network::{RPCOption, RaftNetwork, RaftNetworkFactory};
use openraft::raft::{
    AppendEntriesRequest, AppendEntriesResponse, InstallSnapshotRequest, InstallSnapshotResponse, VoteRequest, VoteResponse,
};
use openraft::BasicNode;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::TC;

pub const MAX_FRAME: usize = 32 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const RPC_TIMEOUT: Duration = Duration::from_secs(8);

/// Identité de transport d'une réplique.
pub struct Auth {
    pub identity: Arc<DeviceIdentity>,
    pub cert: SignedCert,
    pub authority_key: Key32,
    pub mesh_id: MeshId,
    pub is_revoked: Arc<dyn Fn(&NodeId) -> bool + Send + Sync>,
}

#[derive(Serialize, Deserialize)]
struct HelloMsg {
    cert: SignedCert,
    nonce: [u8; 16],
    sig: Sig64,
}

#[derive(Serialize, Deserialize)]
struct ProofMsg {
    cert: SignedCert,
    sig: Sig64,
}

#[derive(Serialize, Deserialize)]
pub enum Req {
    Append(AppendEntriesRequest<TC>),
    Snapshot(InstallSnapshotRequest<TC>),
    Vote(VoteRequest<u64>),
    /// Écriture transmise par un suiveur au leader.
    Forward(AuthCmd),
}

#[derive(Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum Resp {
    Append(AppendEntriesResponse<u64>),
    Snapshot(InstallSnapshotResponse<u64>),
    Vote(VoteResponse<u64>),
    Forward(AuthReply),
    Err(String),
}

pub async fn write_frame<W: AsyncWriteExt + Unpin>(w: &mut W, v: &impl Serialize) -> std::io::Result<()> {
    let b = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    if b.len() > MAX_FRAME {
        return Err(std::io::Error::other("trame trop grande"));
    }
    w.write_all(&(b.len() as u32).to_be_bytes()).await?;
    w.write_all(&b).await?;
    w.flush().await
}

pub async fn read_frame<R: AsyncReadExt + Unpin, T: for<'de> Deserialize<'de>>(r: &mut R, limit: usize) -> std::io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let n = u32::from_be_bytes(len) as usize;
    if n > limit.min(MAX_FRAME) {
        return Err(std::io::Error::other("trame trop grande"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).await?;
    serde_json::from_slice(&buf).map_err(std::io::Error::other)
}

fn transcript(a: &[u8; 16], b: &[u8; 16], role: u8) -> Vec<u8> {
    let mut v = vec![role];
    v.extend_from_slice(a);
    v.extend_from_slice(b);
    v
}

impl Auth {
    /// Certificat présenté par le pair : autorité du mesh, non expiré, non révoqué, rôle `authority`.
    fn check_peer(&self, cert: &SignedCert) -> Result<mesh_core::MemberCert, String> {
        let c = mesh_crypto::verify_cert(&self.authority_key, &self.mesh_id, cert, mesh_core::now_secs()).map_err(|e| format!("certificat refusé : {e}"))?;
        if !c.roles.iter().any(|r| r == "authority") {
            return Err("le pair n'a pas le rôle authority".into());
        }
        if (self.is_revoked)(&c.node_id) {
            return Err("pair révoqué".into());
        }
        Ok(c)
    }

    /// Côté serveur : retourne le certificat vérifié du client.
    pub async fn accept(&self, s: &mut TcpStream) -> Result<mesh_core::MemberCert, String> {
        let io = |e: std::io::Error| e.to_string();
        let sn = mesh_core::random_bytes::<16>().map_err(|e| e.to_string())?;
        s.write_all(&sn).await.map_err(io)?;
        let hello: HelloMsg = tokio::time::timeout(CONNECT_TIMEOUT, read_frame(s, 16 * 1024)).await.map_err(|_| "délai".to_string())?.map_err(io)?;
        let c = self.check_peer(&hello.cert)?;
        mesh_crypto::verify(&c.identity_key, mesh_core::sig_context::RAFT_AUTH, &transcript(&sn, &hello.nonce, 1), &hello.sig)
            .map_err(|_| "signature du défi invalide".to_string())?;
        let proof = ProofMsg { cert: self.cert.clone(), sig: self.identity.sign(mesh_core::sig_context::RAFT_AUTH, &transcript(&sn, &hello.nonce, 2)) };
        write_frame(s, &proof).await.map_err(io)?;
        Ok(c)
    }

    /// Côté client : retourne le certificat vérifié du serveur.
    pub async fn connect(&self, s: &mut TcpStream) -> Result<mesh_core::MemberCert, String> {
        let io = |e: std::io::Error| e.to_string();
        let mut sn = [0u8; 16];
        tokio::time::timeout(CONNECT_TIMEOUT, s.read_exact(&mut sn)).await.map_err(|_| "délai".to_string())?.map_err(io)?;
        let cn = mesh_core::random_bytes::<16>().map_err(|e| e.to_string())?;
        let hello = HelloMsg { cert: self.cert.clone(), nonce: cn, sig: self.identity.sign(mesh_core::sig_context::RAFT_AUTH, &transcript(&sn, &cn, 1)) };
        write_frame(s, &hello).await.map_err(io)?;
        let proof: ProofMsg = tokio::time::timeout(CONNECT_TIMEOUT, read_frame(s, 16 * 1024)).await.map_err(|_| "délai".to_string())?.map_err(io)?;
        let c = self.check_peer(&proof.cert)?;
        mesh_crypto::verify(&c.identity_key, mesh_core::sig_context::RAFT_AUTH, &transcript(&sn, &cn, 2), &proof.sig)
            .map_err(|_| "preuve du serveur invalide".to_string())?;
        Ok(c)
    }
}

/// Connexion mise en cache vers une réplique.
pub struct Client {
    auth: Arc<Auth>,
    addr: String,
    conn: Option<TcpStream>,
}

impl Client {
    pub fn new(auth: Arc<Auth>, addr: String) -> Self {
        Self { auth, addr, conn: None }
    }

    pub async fn call(&mut self, req: &Req) -> Result<Resp, String> {
        for attempt in 0..2 {
            if self.conn.is_none() {
                let mut s = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
                    .await
                    .map_err(|_| format!("{} : délai de connexion", self.addr))?
                    .map_err(|e| format!("{} : {e}", self.addr))?;
                let _ = s.set_nodelay(true);
                self.auth.connect(&mut s).await.map_err(|e| format!("{} : {e}", self.addr))?;
                self.conn = Some(s);
            }
            let s = self.conn.as_mut().expect("connexion");
            let r = tokio::time::timeout(RPC_TIMEOUT, async {
                write_frame(s, req).await?;
                read_frame::<_, Resp>(s, MAX_FRAME).await
            })
            .await;
            match r {
                Ok(Ok(Resp::Err(e))) => {
                    self.conn = None;
                    return Err(e);
                }
                Ok(Ok(resp)) => return Ok(resp),
                Ok(Err(e)) => {
                    self.conn = None;
                    // Connexion périmée (pair redémarré) : une seule reconnexion.
                    if attempt == 1 {
                        return Err(format!("{} : {e}", self.addr));
                    }
                }
                Err(_) => {
                    self.conn = None;
                    return Err(format!("{} : délai de réponse", self.addr));
                }
            }
        }
        Err("connexion impossible".into())
    }
}

pub struct NetFactory {
    pub auth: Arc<Auth>,
}

pub struct NetClient {
    client: Client,
}

fn net_err<T>(e: String) -> RPCError<u64, BasicNode, T>
where T: std::error::Error {
    RPCError::Network(NetworkError::new(&std::io::Error::other(e)))
}

impl RaftNetworkFactory<TC> for NetFactory {
    type Network = NetClient;

    async fn new_client(&mut self, _target: u64, node: &BasicNode) -> NetClient {
        NetClient { client: Client::new(self.auth.clone(), node.addr.clone()) }
    }
}

impl RaftNetwork<TC> for NetClient {
    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<TC>,
        _option: RPCOption,
    ) -> Result<AppendEntriesResponse<u64>, RPCError<u64, BasicNode, RaftError<u64>>> {
        match self.client.call(&Req::Append(rpc)).await.map_err(net_err)? {
            Resp::Append(r) => Ok(r),
            _ => Err(net_err("réponse inattendue".into())),
        }
    }

    async fn install_snapshot(
        &mut self,
        rpc: InstallSnapshotRequest<TC>,
        _option: RPCOption,
    ) -> Result<InstallSnapshotResponse<u64>, RPCError<u64, BasicNode, RaftError<u64, InstallSnapshotError>>> {
        match self.client.call(&Req::Snapshot(rpc)).await.map_err(net_err)? {
            Resp::Snapshot(r) => Ok(r),
            _ => Err(net_err("réponse inattendue".into())),
        }
    }

    async fn vote(&mut self, rpc: VoteRequest<u64>, _option: RPCOption) -> Result<VoteResponse<u64>, RPCError<u64, BasicNode, RaftError<u64>>> {
        match self.client.call(&Req::Vote(rpc)).await.map_err(net_err)? {
            Resp::Vote(r) => Ok(r),
            _ => Err(net_err("réponse inattendue".into())),
        }
    }
}
