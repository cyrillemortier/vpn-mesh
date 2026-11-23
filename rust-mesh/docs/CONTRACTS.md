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

---

# Contrats v3 — révocation et renouvellement de certificats (note de cadrage §21, §33, §34)

Autorité phase 1 = nœud fondateur : sa clé d'identité (`mesh.authority_key`) signe certificats, invitations
et listes de révocation. Tous les ajouts sont rétro-compatibles (champs `serde(default)`).

## Liste de révocation (mesh-core, mesh-crypto)
```rust
pub mod sig_context { pub const REVOCATION_LIST: &[u8] = b"rust-mesh/revocation-list/v1\0"; pub const RENEW: &[u8] = b"rust-mesh/renew/v1\0"; }
pub struct RevokedEntry { pub node_id: NodeId, pub reason: String /* <= 64 car. */, pub revoked_at: u64 }
pub struct RevocationList { pub mesh_id: MeshId, pub version: u64 /* strictement croissante */, pub entries: Vec<RevokedEntry>, pub issued_at: u64 }
pub struct SignedRevocationList { pub body: ByteBuf /* CBOR exact */, pub signature: Sig64 }   // ctx REVOCATION_LIST
pub const MAX_CRL_ENTRIES: usize = 200;
// mesh-crypto
pub fn sign_revocations(&DeviceIdentity, &RevocationList) -> Result<SignedRevocationList>;
pub fn verify_revocations(authority_key: &Key32, mesh_id: &MeshId, &SignedRevocationList) -> Result<RevocationList>; // signature, mesh_id, <= 200 entrées
```
La liste est un instantané COMPLET : la plus haute version remplace les précédentes. Un nœud ne l'accepte que
si elle est valide (clé d'autorité du mesh) ET `version` > version locale. Stockage : `revocations.toml`
(`SignedRevocationList` en TOML : `body` base64 + `signature`), dans le dossier d'état de chaque nœud, écrit
atomiquement AVANT application. `InviteBody` gagne `cert_ttl_secs: Option<u64>` (durée des certificats émis).

## Protocole (mesh-proto)
- `Hello.crl_version: u64` (`#[serde(default)]` = 0 pour les anciens pairs).
- `Message::Revocations(SignedRevocationList)` — `encode_revocations(identity, sender, ts, &crl)` /
  `open_revocations(packet, &mesh, now) -> (RevocationList, SignedRevocationList)`. L'enveloppe est signée par
  l'émetteur mais seule la signature de l'AUTORITÉ dans la liste fait foi (n'importe quel pair peut relayer ;
  rejeu inoffensif : monotonie).
- `Message::RenewRequest { cert: SignedCert }` — enveloppe signée par la clé d'identité du nœud, contexte `RENEW` ;
  `open_renew_request(packet, &mesh, now) -> MemberCert` vérifie : certificat courant valide (autorité, mesh, non
  expiré), émetteur = node_id, preuve de possession. Un certificat expiré ne peut plus être renouvelé (re-`join`).
- `Message::RenewResponse(RenewResult { cert: Option<SignedCert>, error: Option<String> })` — enveloppe signée par
  l'autorité (ctx `RENEW`) : `open_renew_response(packet, &authority_key, now)`.
- `Kind` gagne `Revocations`, `RenewRequest`, `RenewResponse`.

## Moteur (mesh-dataplane)
```rust
EngineConfig { …, revocations: Option<SignedRevocationList>, persist: Option<Arc<dyn Persist>>,
               commands: Option<UnboundedReceiver<EngineCmd>> }
pub enum EngineCmd { Revocations(SignedRevocationList) }          // autorité : poussée immédiate
pub trait Persist { fn save_revocations(&self, &SignedRevocationList) -> Result<(), String>; fn save_cert(&self, &SignedCert) -> Result<(), String>; }
Admission::renew(&self, &MemberCert) -> Result<SignedCert, String>   // défaut : refus
pub struct Revoked { pub reason: String }                           // erreur de Engine::run si CE nœud est révoqué
Status { …, crl_version: u64, cert_serial: u64, cert_expires_at: Option<u64> }   // champs ajoutés (defaults serde)
```
- **Distribution** : si le Hello d'un pair annonce `crl_version` < la nôtre, on lui envoie notre liste
  (au plus une fois / 3 s / pair), y compris à un pair révoqué (c'est ainsi qu'il l'apprend). À réception d'une
  liste valide et plus récente : persistance, RELAIS à tous les pairs connus (sauf la source), puis application.
  Le relais est sûr (boucle impossible : seule une version strictement supérieure est appliquée).
- **Application** : pairs listés retirés de la table (`by_index`, `by_wg`) → `refresh_routes` republie la `DataTable`
  (les threads de données cessent d'accepter/émettre pour ce pair : plus d'index ni de route ; la session WG est
  détruite avec le `Tunn`) et les routes du `RouteSink` sont recalculées ; leurs Hello sont rejetés ; leurs
  invitations/admissions/renouvellements refusés par l'autorité (`NodeAdmission`, par NodeId).
- **Auto-révocation** : liste contenant notre NodeId → `Engine::run` rend `Err(Revoked)` ; démon : état `revoked`.
  Au redémarrage, `mesh_node::load().revoked` empêche le démarrage. `mesh leave` sur un nœud révoqué efface aussi
  son identité (NodeId révoqué à vie) : nouvelle invitation requise.
- **Renouvellement (côté nœud, dans le moteur)** : tous les ~250 ms (peu coûteux) on teste `restant < durée/3` ;
  si oui `RenewRequest` vers l'autorité (endpoint du pair dont la clé d'identité = `authority_key`, sinon seeds), avec
  backoff 5 s → 300 s. La réponse est vérifiée (signature d'autorité, même node_id/clés/IP, serial strictement
  supérieur), persistée (`cert.toml`), puis le certificat des Hello est remplacé ; les pairs mettent à jour par serial.
  Le fondateur (sans expiration) ne se renouvelle pas.

## mesh-node
```rust
NodeConfig.cert_ttl_secs: Option<u64>      // node.toml de l'autorité : durée par défaut des certificats (absent = sans expiration)
InviteOptions.cert_ttl_secs, AdmitOptions.ttl_secs                      // priorité : option > ttl_days > node.toml
pub fn revoke(dir, target /* node_id, préfixe ≥ 4 hex, ou nom */, reason) -> Result<(RevokedEntry, SignedRevocationList)>;  // version + 1, écrit revocations.toml
pub fn list_nodes(dir) -> Result<Vec<NodeRecord>>;       // certificats émis (authority/ipam.toml, table `nodes`)
pub fn renew_cert(dir, &MemberCert) -> Result<SignedCert>;
pub struct NodeStore; impl mesh_dataplane::Persist for NodeStore;
LoadedNode { revocations: Option<SignedRevocationList>, revoked: Option<RevokedEntry>, … }
```
`authority/ipam.toml` mémorise par nœud : nom, IP, clés, routes, rôles, serial, expiration et `ttl_secs` (politique réappliquée au
renouvellement). Le renouvellement reconstruit le certificat depuis l'IPAM (pas depuis le certificat présenté : un vieux
certificat ne ressuscite pas d'anciens privilèges) ; refus si révoqué, inconnu (hors `ipam.assigned`) ou clés différentes.
Les nœuds admis avant la v3 (sans enregistrement) sont reconstruits depuis leur certificat présenté.
`revoke` refuse : l'autorité elle-même, un nœud inconnu/déjà révoqué, une liste pleine (200).

## IPC / démon / CLI
```rust
Request::InviteCreate { …, #[serde(default)] cert_ttl_secs: Option<u64> }
Request::Revoke { target: String, #[serde(default)] reason: Option<String> }   // autorité
Request::Nodes                                                                  // autorité
Response.nodes: Option<Vec<NodeInfo { name, node_id, mesh_ip, serial, expires_at: Option<u64>, revoked }>>
DaemonStatus.state: …| "revoked"   // `error` contient l'explication ; `mesh status --json` reste inchangé sinon
```
CLI : `mesh revoke <node-id|nom> [--reason R]`, `mesh nodes [--json]`, `mesh invite … [--cert-ttl 30d|60s]`,
`mesh admit … [--ttl-days N | --ttl-secs N]`. `mesh status` affiche « RÉVOQUÉ par l'autorité » + motif.
Sur `Revoke` le démon écrit la liste puis envoie `EngineCmd::Revocations` au moteur, qui la pousse immédiatement
à tous les pairs connectés.

**Recommandation** : émettre des certificats courts (`node.toml` : `cert_ttl_secs = 2592000`, soit 30 jours, ou
`mesh invite --cert-ttl 30d`) : le renouvellement est automatique tant que le nœud joint l'autorité dans le dernier tiers de
vie, et un nœud perdu cesse d'être accepté à l'expiration même si la liste n'a pas pu lui parvenir. Défaut conservé : sans expiration.

## Limites (phase 1)
- 200 entrées maximum ; au-delà de ~10 entrées le datagramme dépasse 1200 o et repose sur la fragmentation IP (pas de découpage applicatif).
- Pas de révocation de l'autorité elle-même (rotation de clé d'autorité = phase 3). L'autorité doit être joignable pour révoquer ; un pair
  hors ligne reçoit la liste à sa reconnexion (via `crl_version` dans le Hello), au pire il expire avec son certificat.
- Un nœud révoqué n'ayant jamais vu la liste (isolé) reste accepté par les pairs qui ne l'ont pas non plus.
- Un certificat expiré ne se renouvelle pas (nœud éteint plus longtemps que sa durée de vie : re-`join`).
- Les rôles/routes ne sont pas modifiables par renouvellement (identiques à l'émission initiale).
- Tests : `scripts/e2e-revoke.sh` (`unshare -rn bash scripts/e2e-revoke.sh`, ~70 s : révocation de C + renouvellement de B avec certificat de 60 s).

---

# Contrats v4 — authentification humaine OIDC (Keycloak) à l'enrôlement

Principe (note de cadrage §4.2) : Keycloak authentifie l'**humain** une seule fois, à l'enrôlement. Ensuite seuls l'identité du
device (Ed25519) et le certificat signé portent la confiance. Aucun appel OIDC dans le plan de données : Keycloak arrêté
n'affecte ni les tunnels en cours, ni les renouvellements de certificat ; seules les **nouvelles** adhésions OIDC échouent.

## Crate `mesh-oidc` (nouveau)
Dépendances : `ureq 3` (`default-features = false`, `rustls` = ring + webpki-roots, pas d'openssl/native-tls) et `ring` (déjà présent via boringtun) ;
pas de `jsonwebtoken` : JWT RS256/ES256 vérifiés directement avec `ring` (~150 lignes).
```rust
OidcConfig { issuer, client_id, allowed_groups: Vec<String>, allowed_emails: Vec<String> }   // authority/oidc.toml
DevicePrompt { verification_uri, verification_uri_complete: Option<String>, user_code, expires_in }
device_login(issuer, client_id, on_prompt: &mut dyn FnMut(&DevicePrompt), cancel: &dyn Fn()->bool) -> Result<String /*id_token*/>  // bloquant
verify_id_token(token, &OidcConfig, &JwksCache, now) -> Result<Identity{sub, owner, email, groups}, VerifyError{Transient|Invalid}>
JwksCache::{global(), refresh_in_background(issuer), refresh_blocking(issuer), set_keys(..)}
```
- Découverte `/.well-known/openid-configuration` (l'`issuer` du document doit égaler celui configuré). HTTPS obligatoire, sauf boucle locale
  (`127.0.0.x`, `localhost`) ou `MESH_OIDC_ALLOW_HTTP=1`.
- Device flow RFC 8628 : `device_authorization_endpoint` (scope `openid profile email`), polling du `token_endpoint` (`authorization_pending`,
  `slow_down` +5 s, `access_denied`, `expired_token`) -> `id_token`.
- Vérification : algorithmes `RS256` / `ES256` seulement (`none`, HS* refusés) ; clé choisie par `kid` dans le JWKS ; `iss` == issuer ;
  `aud` contient `client_id` et `azp` (si présent) == `client_id` ; `exp` (tolérance 60 s), `iat`/`nbf` pas dans le futur (+60 s) ; `sub` présent.
  Pas de nonce (inutile en device flow).
- Politique : si `allowed_groups` ou `allowed_emails` non vides, l'utilisateur doit avoir un groupe du claim `groups` (barre initiale ignorée)
  ou un e-mail de la liste ; sinon tout utilisateur authentifié du realm est accepté.
- JWKS : cache mémoire, **jamais** chargé dans le chemin du moteur. Kid inconnu -> rafraîchissement en arrière-plan (au plus une tentative
  / 10 s) et erreur transitoire préfixée `[réessayer] ` ; le joiner réessaie après 1,5 s (4 tentatives de 5 s). Préchargé au démarrage
  de l'autorité et à `oidc set`.

## Formats (compatibles : champs `serde(default)`, omis si vides)
- `MemberCert` : `owner: Option<String>` (`preferred_username`, sinon e-mail, sinon `sub`), `owner_sub: Option<String>`. Conservés au renouvellement (IPAM).
- `InviteBody` : `requires_oidc: bool`, `oidc_issuer`, `oidc_client_id` (signés par l'autorité : le joiner s'y fie).
- `OnlineJoin` : `id_token: Option<String>`.
- Autorité (`NodeAdmission::admit`) : si l'invitation exige OIDC -> `oidc.toml` doit exister avec le même `issuer`, `id_token` obligatoire et valide,
  sinon `JoinResult.error` (« authentification OIDC requise », « utilisateur « bob » non autorisé … », « ID token expiré », …).
  L'exigence est portée par l'invitation signée ; une invitation sans OIDC reste utilisable (`mesh invite --no-oidc`).

## mesh-node
```rust
load_oidc(authority_dir) -> Result<Option<OidcConfig>>;  set_oidc(dir, &OidcConfig);  clear_oidc(dir)      // authority/oidc.toml
InviteOptions { …, require_oidc: Option<bool> }   // None = oui si OIDC configuré ; Some(true) sans config = erreur
AdmitOptions  { …, owner: Option<(String /*owner*/, String /*sub*/)> }
NodeRecord    { …, owner: Option<String> }
JoinHooks { on_prompt: Arc<dyn Fn(&DevicePrompt)+Send+Sync>, cancel: Arc<AtomicBool> }        // Default : affiche sur stderr
join_with_invite_hooks(dir, token, name, port, extra_seeds, hooks)   // join_with_invite[_ex] inchangés (hooks par défaut)
```

## IPC / démon / CLI
```rust
Request::Join { invite, name }          // inchangé ; si OIDC : la réponse arrive dès que le code est connu
Response.prompt: Option<AuthPrompt { verification_uri, verification_uri_complete, user_code, expires_in }>  // adhésion continue en arrière-plan
DaemonStatus { state: …|"joining", pending_auth: Option<AuthPrompt> }  // "joining" = adhésion en cours ; erreur finale : state "needs-join" + error
Request::InviteCreate { …, #[serde(default)] require_oidc: Option<bool> }
Request::OidcSet { issuer, client_id, groups, emails } | OidcShow | OidcClear      // autorité ; Response.oidc: Option<OidcInfo>
NodeInfo.owner: Option<String>
```
- Le démon exécute l'adhésion dans une tâche (`JoinTask`) : `Status` et `Join` ne tiennent plus le verrou de commandes, donc `mesh status` répond
  pendant l'attente de l'humain (« en attente d'authentification » + URL + code). `MESH_INVITE` suit le même chemin (prompt journalisé en WARN).
  `Leave` pendant l'attente annule le polling. Sans OIDC : comportement one-shot identique (la réponse de `Join` arrive après démarrage du mesh).
- CLI : `mesh oidc set --issuer URL --client-id ID [--group G]... [--email E]...`, `mesh oidc show|clear`, `mesh invite [--oidc|--no-oidc]`,
  `mesh join <invitation>` (affiche URL + code puis attend), `mesh nodes` (colonne PROPRIÉTAIRE), `mesh show` (Propriétaire).

## Keycloak de test et e2e
`docker/keycloak/` (compose `quay.io/keycloak/keycloak:26.8.2`, `start-dev`, 127.0.0.1:8080, realm `rust-mesh`, client public `rust-mesh`
avec device grant, mapper `groups`, utilisateurs `alice` (groupe `mesh-users`) et `bob`). Test : `bash scripts/e2e-oidc.sh` (sans sudo).

## Limites (v4)
- Le jeton voyage dans le datagramme UDP `JoinRequest` (CBOR, non chiffré au-delà de l'enveloppe signée) : ~1–2 Ko, peut être fragmenté par IP ; un ID token
  volé (durée de vie courte, 5 min par défaut sous Keycloak) + une invitation valide permettent d'enrôler un autre appareil au nom de l'humain.
- Pas de liaison jeton <-> clé du device (pas de nonce / DPoP) ; pas de ré-authentification au renouvellement (le certificat garde son `owner`).
- Une révocation côté Keycloak (utilisateur désactivé) n'invalide pas les certificats déjà émis : utiliser `mesh revoke` (filtrer `mesh nodes` par propriétaire).
- JWKS uniquement en mémoire : autorité redémarrée pendant une panne Keycloak = pas de nouvelle adhésion OIDC jusqu'au retour de Keycloak.
- Android : `nativeJoinInvite` reste synchrone ; une invitation OIDC y affichera le prompt sur stderr seulement (UI d'authentification à faire).
- Clients privés / secret, PKCE, CA privée pour l'émetteur (webpki-roots uniquement) : non gérés.
