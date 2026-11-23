# Contrats inter-crates (phase 1)

Ce document fige les API publiques entre crates pour permettre un développement
en parallèle. **Ne pas changer une signature ci-dessous sans mettre à jour ce
document.** Crates déjà écrits (référence, à lire) : `mesh-core`, `mesh-crypto`,
`mesh-proto`.

Rust edition 2024, toolchain 1.100. Dépendances : uniquement celles déclarées dans
`[workspace.dependencies]` du `Cargo.toml` racine (ajouter au workspace si besoin
d'une nouvelle, avec version exacte majeure).

APIs externes vérifiées :
- `boringtun 0.7.1` (`default-features = false`) : `boringtun::noise::{Tunn, TunnResult, Packet, errors::WireGuardError, handshake::parse_handshake_anon}`,
  `Tunn::new(StaticSecret, PublicKey, Option<[u8;32]>, Option<u16> keepalive, u32 index, Option<Arc<RateLimiter>>)`,
  `encapsulate(&mut self, src, dst) -> TunnResult`, `decapsulate(&mut self, Option<IpAddr>, datagram, dst) -> TunnResult`
  (si `WriteToNetwork`, rappeler avec datagram vide jusqu'à `Done`), `update_timers(&mut self, dst)`,
  `format_handshake_initiation(&mut self, dst, force_resend: bool)`, `stats() -> (Option<Duration>, usize tx, usize rx, f32 loss, Option<u32> rtt_ms)`,
  `Tunn::parse_incoming_packet(&[u8]) -> Result<Packet, _>` (variants `HandshakeInit(_)`, `HandshakeResponse{receiver_idx,..}`, `PacketCookieReply{receiver_idx,..}`, `PacketData{receiver_idx,..}`),
  `Tunn::dst_address(&[u8]) -> Option<IpAddr>`, `parse_handshake_anon(&StaticSecret, &PublicKey, &HandshakeInit) -> Result<HalfHandshake{peer_index, peer_static_public: [u8;32]}>`.
  L'index interne de session = `index << 8` → retrouver le pair avec `receiver_idx >> 8`. Types x25519 : `mesh_crypto::x25519` (ré-export boringtun, x25519-dalek 2).
- `tun-rs 2.8.18` feature `async_tokio` : `tun_rs::DeviceBuilder::new().name(..).ipv4(addr, prefix_u8, None).mtu(u16).build_async() -> io::Result<tun_rs::AsyncDevice>` (ajoute la route connectée du préfixe),
  `AsyncDevice::recv(&self, &mut [u8]).await`, `send(&self, &[u8]).await`, `name()`, `if_index()` (unix/windows), `unsafe AsyncDevice::from_fd(RawFd)` (unix/android). Windows : `wintun.dll` à côté de l'exécutable.

---

## mesh-dataplane

Moteur userspace : 1 tâche tokio, `select!` sur TUN, UDP, timer 250 ms, Hello 5 s, shutdown.

```rust
pub struct EngineConfig {
    pub mesh: mesh_core::MeshParams,
    pub node_id: mesh_core::NodeId,
    pub identity: std::sync::Arc<mesh_crypto::DeviceIdentity>,
    pub wg: mesh_crypto::WgKeys,
    pub cert: mesh_core::SignedCert,          // propre certificat signé
    pub seeds: Vec<String>,                   // "hôte:port", résolus au démarrage puis toutes les 60 s
    pub persistent_keepalive: u16,            // 25 par défaut, 0 = désactivé
    pub status_file: Option<std::path::PathBuf>, // JSON écrit atomiquement (tmp + rename) toutes les 2 s
}

pub trait RouteSink: Send + Sync + 'static {
    /// Ensemble COMPLET des sous-réseaux joignables via le mesh (routes des
    /// certificats des pairs, hors address_space du mesh et hors routes du nœud
    /// local). Appelé à chaque changement ; l'implémentation fait le diff.
    fn set_routes(&self, routes: &[ipnet::Ipv4Net]);
}
pub struct NoRoutes; // impl RouteSink no-op

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub mesh_name: String,
    pub node_id: String,
    pub node_name: String,
    pub mesh_ip: Option<std::net::Ipv4Addr>,
    pub listen_port: u16,
    pub observed_endpoints: Vec<std::net::SocketAddr>, // vus par les pairs (≈ STUN)
    pub local_endpoints: Vec<std::net::SocketAddr>,
    pub peers: Vec<PeerStatus>,
    pub updated_at: u64,                                // epoch secs
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PeerStatus {
    pub node_id: String,
    pub name: String,
    pub mesh_ip: Option<std::net::Ipv4Addr>,
    pub endpoint: Option<std::net::SocketAddr>,
    pub state: String,                 // "connected" | "handshaking" | "no-endpoint"
    pub last_handshake_secs: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub rtt_ms: Option<u32>,
    pub routes: Vec<ipnet::Ipv4Net>,
}

pub struct Engine;
impl Engine {
    pub async fn run(
        cfg: EngineConfig,
        tun: tun_rs::AsyncDevice,
        udp: tokio::net::UdpSocket,
        routes: std::sync::Arc<dyn RouteSink>,
        status: tokio::sync::watch::Sender<Status>,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> anyhow::Result<()>;
}

/// Adresses locales candidates (astuce : `connect` UDP vers 192.0.2.1:9 sans
/// envoi, puis `local_addr`), port remplacé par `port`.
pub fn local_endpoints(port: u16) -> Vec<std::net::SocketAddr>;
```

Comportement attendu (voir `mesh-proto` pour Hello) :
- TUN → IPv4 dst → pair par plus long préfixe (mesh_ip/32 + routes du cert) → `encapsulate` → UDP vers l'endpoint du pair. IPv6 ignoré (phase 1).
- UDP : si `mesh_proto::is_control` → `mesh_proto::open` ; anti-rejeu : `timestamp_ms` strictement croissant par émetteur.
  Sinon WireGuard : init → `parse_handshake_anon` → pair par clé WG ; autres → `receiver_idx >> 8`.
  Paquet déchiffré : **vérifier que l'IP source est dans les allowed IPs du pair** sinon drop. Succès d'authentification → endpoint du pair = adresse source (roaming).
- Hello reçu : upsert pair depuis le cert (nouveau, ou serial supérieur / clé WG changée → recréer `Tunn`) ; ignorer son propre NodeId ;
  endpoint = source si aucun endpoint actif (pas de réception depuis 15 s) ; ajouter `local_endpoints` comme candidats ; `observed_addr` → observed_endpoints ;
  hints : pairs connus → candidats, inconnus → liste de cibles à « puncher » (envoi de Hello) pendant 60 s ;
  si `!reply` → répondre immédiatement `reply: true`. Nouveau pair → `format_handshake_initiation` envoyé tout de suite.
- Architecture données/contrôle (signature d'`Engine::run` inchangée) : sous Linux, si le TUN est en mode offload
  (`mesh_platform::create_tun` le crée ainsi, repli classique sinon ou avec `RUST_MESH_NO_OFFLOAD=1`), 2 threads de données
  (`pump::linux` : TUN→chiffrement→UDP en GSO/`sendmmsg`, UDP GRO/`recvmmsg`→déchiffrement→TUN en `GROTable`) lisent un instantané
  de la table de pairs (`table::Publish`, reconstruit par le thread de contrôle à chaque `refresh_routes`) et verrouillent le
  `Mutex<Tunn>` du pair une fois par lot. Le contrôle reste mono-thread (boucle tokio, propriétaire de `State`) ; il reçoit par canal borné
  (`try_send`, jamais bloquant) les datagrammes de contrôle et de handshake WG, et les événements d'itinérance. Ailleurs (Windows, macOS,
  Android) : boucle paquet à paquet monotâche. `RUST_MESH_NO_GSO=1` désactive UDP GSO/GRO.
- Hello périodique (5 s, 2 s tant qu'aucun pair n'est connecté) vers : endpoint de chaque pair, candidats des pairs sans endpoint actif, cibles de punch, seeds.
- Timers : `update_timers` pour chaque pair ; `RouteSink::set_routes` à chaque changement de l'ensemble.

---

## mesh-platform

Dépend de `mesh-dataplane` (pour `RouteSink`). Implémentations par `cfg(target_os)` : linux, macos, windows, android (no-op).

```rust
pub fn default_state_dir() -> std::path::PathBuf;
//   linux : /var/lib/rust-mesh ; macOS : /Library/Application Support/rust-mesh ;
//   windows : %ProgramData%\rust-mesh ; autres : ./rust-mesh-state
//   Surchargé par la variable d'env RUST_MESH_DIR.
pub fn default_interface_name() -> Option<String>; // linux Some("mesh0"), windows Some("rust-mesh"), macOS None (utunN auto)
pub fn is_privileged() -> bool;                    // root (geteuid==0) / admin Windows (best effort)

pub struct TunParams { pub name: Option<String>, pub address: std::net::Ipv4Addr, pub prefix_len: u8, pub mtu: u16 }
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn create_tun(p: &TunParams) -> anyhow::Result<tun_rs::AsyncDevice>; // à appeler dans un runtime tokio

pub fn bind_udp(port: u16) -> anyhow::Result<std::net::UdpSocket>; // 0.0.0.0:port, non bloquant, buffers 4 MiB si possible

/// Routes système vers l'interface mesh. Diff ajout/suppression ; supprime tout au Drop.
pub struct SystemRoutes { /* ifname, if_index, Mutex<BTreeSet<Ipv4Net>> */ }
impl SystemRoutes { pub fn new(ifname: String, if_index: u32) -> Self; }
impl mesh_dataplane::RouteSink for SystemRoutes { .. }
//   linux : `ip route replace NET dev IF` / `ip route del NET dev IF`
//   macOS : `route -n add -net NET -interface IF` / `route -n delete -net NET`
//   windows : `netsh interface ipv4 add route prefix=NET interface=IFINDEX store=active` / `delete route`

/// Active le rôle subnet router (routes approuvées dans le propre cert).
/// linux : sysctl net.ipv4.ip_forward=1 + table nft dédiée `inet rust_mesh`
///   (forward accept iif/oif IF, masquerade ip saddr MESH_CIDR ip daddr ROUTES),
///   appliquée via `nft -f -` de façon idempotente (delete table puis add) ; retirée au Drop.
/// autres OS : log warn, Ok(guard no-op).
pub struct ForwardingGuard;
pub fn enable_subnet_router(ifname: &str, mesh_cidr: ipnet::Ipv4Net, routes: &[ipnet::Ipv4Net]) -> anyhow::Result<ForwardingGuard>;
```

Les commandes système passent par `std::process::Command` (pas de shell), avec log `tracing` de la commande et de stderr en cas d'échec.

---

## mesh-node

Gestion de l'état local et de l'enrôlement. Utilisé par `mesh-agent` (CLI) et `mesh-android` (JNI).

Fichiers dans le state dir :
- `identity.key`, `wireguard.key` : base64 de 32 octets, permissions 0600 (unix) ;
- `node.toml` : `NodeConfig` ; `mesh.toml` : `MeshParams` ; `cert.toml` : `SignedCert` ;
- `authority/ipam.toml` (autorité seulement) : `{ next_serial, assigned: { "<node_id>" = "10.73.0.x" } }`.

```rust
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NodeConfig {
    pub node_id: mesh_core::NodeId,
    pub name: String,
    pub listen_port: u16,            // défaut 51820
    pub interface: Option<String>,
    pub mtu: u16,                    // défaut 1280
    pub seeds: Vec<String>,
    pub persistent_keepalive: u16,   // défaut 25
}

pub struct InitOptions { pub mesh_name: String, pub cidr: ipnet::Ipv4Net, pub node_name: String, pub listen_port: u16, pub routes: Vec<ipnet::Ipv4Net> }
pub fn init_mesh(dir: &std::path::Path, o: &InitOptions) -> anyhow::Result<mesh_core::MemberCert>;
//   fondateur = autorité ; IP = 1re adresse hôte du CIDR ; rôles ["authority","admin"].

pub fn create_join_request(dir: &std::path::Path, node_name: &str, listen_port: u16) -> anyhow::Result<String>;
//   crée identité + clés WG + node.toml si absents ; renvoie un token `rmjoin1.`

pub struct AdmitOptions { pub ip: Option<std::net::Ipv4Addr>, pub routes: Vec<ipnet::Ipv4Net>, pub roles: Vec<String>, pub seeds: Vec<String>, pub ttl_days: Option<u64> }
pub fn admit(authority_dir: &std::path::Path, request_token: &str, o: &AdmitOptions) -> anyhow::Result<(mesh_core::MemberCert, String)>;
//   vérifie la demande, alloue l'IP (ipam), signe le cert, renvoie le token `rmadmit1.` ;
//   seeds par défaut = endpoints locaux de l'autorité (mesh_dataplane::local_endpoints) + seeds de son node.toml.

pub fn join(dir: &std::path::Path, bundle_token: &str) -> anyhow::Result<mesh_core::MemberCert>;
//   vérifie : signature autorité, identity_key & wg_key == clés locales ; écrit mesh.toml, cert.toml, ajoute seeds.

pub struct LoadedNode { pub config: NodeConfig, pub mesh: mesh_core::MeshParams, pub identity: std::sync::Arc<mesh_crypto::DeviceIdentity>, pub wg: mesh_crypto::WgKeys, pub cert: mesh_core::SignedCert, pub cert_body: mesh_core::MemberCert }
pub fn load(dir: &std::path::Path) -> anyhow::Result<LoadedNode>;
impl LoadedNode { pub fn engine_config(&self, status_file: Option<std::path::PathBuf>) -> mesh_dataplane::EngineConfig; }
pub fn status_file(dir: &std::path::Path) -> std::path::PathBuf; // dir/status.json
```

---

## mesh-agent (binaire `mesh`)

```
mesh [--state-dir DIR] init --mesh-name NAME [--cidr 10.73.0.0/16] [--name NODE] [--port 51820] [--route CIDR]...
mesh [--state-dir DIR] request --name NODE [--port 51820]            # affiche le token rmjoin1.
mesh [--state-dir DIR] admit <TOKEN> [--ip IP] [--route CIDR]... [--seed HOST:PORT]... [--ttl-days N]
mesh [--state-dir DIR] join <TOKEN>
mesh [--state-dir DIR] up                                           # root/admin requis
mesh [--state-dir DIR] status [--json]
mesh [--state-dir DIR] show                                         # identité, IP, mesh
```

## mesh-android (cdylib `libmesh_android.so`)

Classe Kotlin `com.rustmesh.vpn.MeshBridge` (object, méthodes `@JvmStatic external`) :
`nativeRequest(stateDir, name): String`, `nativeJoin(stateDir, token): String` (JSON résultat),
`nativeConfig(stateDir): String` (JSON `{address, prefix, mtu, routes[], listenPort}`),
`nativeCreateSocket(stateDir): Int` (fd UDP à passer à `VpnService.protect`),
`nativeStart(stateDir, tunFd, udpFd): Boolean`, `nativeStop()`, `nativeStatus(): String` (JSON `Status`).

---

# Contrats v2 — mode « Tailscale-like » (démon + IPC + invitations en ligne)

Objectif UX : `mesh join <invitation>` puis `mesh up` / `mesh down`, démon persistant (service
systemd / service Windows / container), clients légers (CLI, tray Windows, waybar plus tard, Android).

## Invitation en ligne (mesh-core + mesh-proto + mesh-dataplane + mesh-node)

`mesh-core` (ajouts) :
```rust
pub mod sig_context { pub const INVITE: &[u8] = b"rust-mesh/invite/v1\0"; pub const JOIN_ONLINE: &[u8] = b"rust-mesh/join-online/v1\0"; }
id16!(InviteId);
pub struct InviteBody { pub version: u8, pub mesh: MeshParams, pub invite_id: InviteId, pub issuer: NodeId,
    pub seeds: Vec<String>, pub roles: Vec<String>, pub routes: Vec<Ipv4Net>,
    pub max_uses: u32, pub created_at: u64, pub expires_at: u64 }
pub struct Invite { pub body: ByteBuf, pub signature: Sig64 }   // signé par l'autorité (ctx INVITE)
pub const INVITE_PREFIX: &str = "rminv1.";
```
`mesh-crypto` : `sign_invite(authority, &InviteBody) -> Invite`, `verify_invite(&Invite, now) -> InviteBody`
(vérifie avec `body.mesh.authority_key` — auto-portant : l'invité ne connaît rien d'autre ; l'autorité
re-vérifie que `mesh.authority_key` == sa propre clé), `verify_invite_for(&Invite, &MeshParams, now)`.

`mesh-proto` (ajouts ; `Message` gagne 2 variantes, `open` continue de n'accepter que Hello) :
```rust
pub enum Message { Hello(Hello), JoinRequest(OnlineJoin), JoinResponse(JoinResult) }
pub struct OnlineJoin { pub request: JoinRequest, pub invite: Invite }
pub struct JoinResult { pub bundle: Option<AdmissionBundle>, pub error: Option<String> }
pub enum Kind { Hello, JoinRequest, JoinResponse }
pub fn peek_kind(packet: &[u8]) -> Option<Kind>;
pub fn encode_join_request(identity: &DeviceIdentity, node_id: NodeId, ts_ms: u64, j: &OnlineJoin) -> Result<Vec<u8>>;
/// vérifie : enveloppe signée par la clé d'identité de la demande, demande signée (preuve de possession), horodatage.
pub fn open_join_request(packet: &[u8], now_ms: u64) -> Result<(JoinRequestBody, OnlineJoin)>;
pub fn encode_join_response(authority: &DeviceIdentity, authority_node: NodeId, ts_ms: u64, r: &JoinResult) -> Result<Vec<u8>>;
/// vérifie la signature de l'enveloppe avec `authority_key`.
pub fn open_join_response(packet: &[u8], authority_key: &Key32, now_ms: u64) -> Result<JoinResult>;
```
`mesh-dataplane` : `EngineConfig` gagne `pub admission: Option<Arc<dyn Admission>>` et
```rust
pub trait Admission: Send + Sync + 'static {
    /// Appelé par le moteur de l'AUTORITÉ sur réception d'un JoinRequest valide.
    fn admit_online(&self, body: &JoinRequestBody, join: &OnlineJoin) -> Result<AdmissionBundle, String>;
}
```
Le moteur répond par JoinResponse à l'adresse source ; limite 5 demandes / 10 s par IP source.
Le nouveau pair apparaîtra ensuite via ses Hello.

`mesh-node` (ajouts) :
```rust
pub struct InviteOptions { pub ttl_secs: u64, pub max_uses: u32, pub roles: Vec<String>, pub routes: Vec<Ipv4Net>, pub seeds: Vec<String> }
pub fn create_invite(authority_dir: &Path, o: &InviteOptions) -> anyhow::Result<String>;   // token rminv1.
pub struct NodeAdmission { /* dir */ } impl NodeAdmission { pub fn new(dir: PathBuf) -> Self }
impl mesh_dataplane::Admission for NodeAdmission  // vérifie invitation (signature, expiration, max_uses comptés dans authority/invites.toml), alloue IP, signe cert
pub async fn join_with_invite(dir: &Path, invite_token: &str, node_name: &str, listen_port: u16) -> anyhow::Result<MemberCert>;
//   crée clés si absentes, envoie JoinRequest en UDP (socket éphémère) à chaque seed, 3 tentatives / 5 s,
//   vérifie la réponse avec la clé d'autorité de l'invitation, puis applique comme `join`.
```
`LoadedNode::engine_config` remplit `admission` si le nœud est l'autorité.

## IPC démon (crate `mesh-ipc`)

JSON une ligne par message. Unix : socket `/run/rust-mesh/meshd.sock` (0660, groupe `rust-mesh` s'il
existe) ; Windows : named pipe `\\.\pipe\rust-mesh`. Surchargeable par `MESH_SOCKET`.
```rust
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request { Status, Up, Down, Join { invite: String, name: Option<String> }, Leave,
                   InviteCreate { ttl_secs: u64, max_uses: u32, routes: Vec<Ipv4Net>, roles: Vec<String> } }
pub struct Response { pub ok: bool, pub error: Option<String>, pub status: Option<DaemonStatus>, pub token: Option<String> }
pub struct DaemonStatus { pub state: String /* "needs-join"|"stopped"|"starting"|"running"|"error" */,
                          pub error: Option<String>, pub is_authority: bool, pub mesh: Option<mesh_dataplane::Status> }
pub fn default_endpoint() -> String;
pub async fn call(endpoint: &str, req: &Request) -> anyhow::Result<Response>;
pub fn call_blocking(endpoint: &str, req: &Request) -> anyhow::Result<Response>;  // pour GUI/tray (runtime current-thread interne)
pub async fn serve<H>(endpoint: &str, handler: H, shutdown: watch::Receiver<bool>) -> anyhow::Result<()>
    where H: Fn(Request) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync + 'static;
```

## Démon (crate `mesh-daemon`)

```rust
pub struct DaemonOptions { pub state_dir: PathBuf, pub endpoint: String, pub env: EnvConfig }
pub struct EnvConfig { pub invite: Option<String>, pub node_name: Option<String>, pub listen_port: Option<u16>,
    pub extra_seeds: Vec<String>, pub auto_up: Option<bool>, pub init_mesh_name: Option<String>, pub init_cidr: Option<Ipv4Net> }
impl EnvConfig { pub fn from_env() -> Self }
pub async fn run(opts: DaemonOptions, shutdown: watch::Receiver<bool>) -> anyhow::Result<()>;
```
État désiré persistant `daemon.toml` (`want_up`), restauré au démarrage (comme tailscaled).
Au démarrage : si pas de mesh et `init_mesh_name` → `init_mesh` ; si pas de mesh et `invite` → `join_with_invite` ; puis up si `want_up` ou `auto_up`.

Variables d'environnement (container / GitOps) : `MESH_STATE_DIR`, `MESH_SOCKET`, `MESH_INVITE`, `MESH_NODE_NAME`,
`MESH_LISTEN_PORT`, `MESH_SEEDS` (virgules), `MESH_AUTO_UP` (true/false), `MESH_INIT_MESH_NAME`, `MESH_INIT_CIDR`, `RUST_LOG`.

## CLI `mesh` (v2)
`mesh daemon` (premier plan, utilisé par systemd/container) ; `mesh up` ; `mesh down` ; `mesh status [--json]` ;
`mesh join <rminv1…> [--name N]` ; `mesh leave` ; `mesh invite [--ttl 1h] [--uses 1] [--route CIDR]... [--role R]...`
(via IPC) ; commandes hors-ligne conservées : `init`, `request`, `admit`, `show`. Linux : `packaging/linux/install.sh`.

## Windows (crates `mesh-winsvc`, `mesh-tray`)
`mesh-service.exe` : service Windows (crate `windows-service`) qui appelle `mesh_daemon::run` ; sous-commandes
`install` / `uninstall` / `run`. `mesh-tray.exe` : icône de notification (crate `tray-icon`), menu
Connecter / Déconnecter / Rejoindre (coller invitation) / Statut / Quitter, via `mesh_ipc::call_blocking`.
