//! État du moteur (propriété exclusive de la tâche) et gestionnaires de paquets.
//! Les E/S passent par le trait `PacketIo` : testable sans TUN ni socket.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;

use boringtun::noise::handshake::parse_handshake_anon;
use boringtun::noise::{Packet, Tunn, TunnResult};
use ipnet::Ipv4Net;
use mesh_core::{MemberCert, MeshParams, NodeId, SignedCert};
use mesh_crypto::DeviceIdentity;
use mesh_crypto::x25519::{PublicKey, StaticSecret};
use mesh_proto::{Hello, MAX_ENDPOINTS, MAX_HINTS, Message, PeerHint, VerifiedHello};
use tracing::{debug, info};

use crate::peer::{
    Peer, Shared, PunchSet, ReplayGuard, UpsertAction, alloc_index, decide_upsert, plan_hints,
    valid_endpoint,
};
use crate::routing::{RouteTable, compute_sink_routes, ip_allowed};
use crate::status::{PeerStatus, Status};
use crate::table::{DataPeer, DataTable, Publish};
use crate::{EngineConfig, RouteSink};

pub trait PacketIo {
    fn udp(&mut self, dst: SocketAddr, data: &[u8]);
    fn tun(&mut self, data: &[u8]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Init,
    Response,
    Cookie,
    Data,
}

pub struct State {
    mesh: MeshParams,
    node_id: NodeId,
    identity: Arc<DeviceIdentity>,
    wg_secret: StaticSecret,
    wg_public: PublicKey,
    own_cert: SignedCert,
    own: MemberCert,
    keepalive: Option<u16>,
    listen_port: u16,
    peers: HashMap<NodeId, Peer>,
    by_index: HashMap<u32, NodeId>,
    by_wg: HashMap<[u8; 32], NodeId>,
    table: RouteTable,
    publish: Arc<Publish>,
    replay: ReplayGuard,
    punch: PunchSet,
    next_index: u32,
    observed: Vec<SocketAddr>,
    local_eps: Vec<SocketAddr>,
    seed_addrs: Vec<SocketAddr>,
    last_ts: u64,
    sink: Arc<dyn RouteSink>,
    sink_routes: Option<Vec<Ipv4Net>>,
    admission: Option<Arc<dyn crate::Admission>>,
    join_limits: HashMap<std::net::IpAddr, (Instant, u32)>,
}

fn is_cookie_reply(d: &[u8]) -> bool {
    d.len() == 64 && d[0] == 3
}

impl State {
    pub fn new(
        cfg: EngineConfig,
        sink: Arc<dyn RouteSink>,
        listen_port: u16,
        local_eps: Vec<SocketAddr>,
    ) -> anyhow::Result<Self> {
        let own = cfg
            .cert
            .decode_unverified()
            .map_err(|e| anyhow::anyhow!("certificat local illisible : {e}"))?;
        let wg_secret = cfg.wg.static_secret();
        let wg_public = PublicKey::from(&wg_secret);
        Ok(Self {
            mesh: cfg.mesh,
            node_id: cfg.node_id,
            identity: cfg.identity,
            wg_secret,
            wg_public,
            own_cert: cfg.cert,
            own,
            keepalive: if cfg.persistent_keepalive == 0 { None } else { Some(cfg.persistent_keepalive) },
            listen_port,
            peers: HashMap::new(),
            by_index: HashMap::new(),
            by_wg: HashMap::new(),
            table: RouteTable::default(),
            publish: Arc::new(Publish::default()),
            replay: ReplayGuard::default(),
            punch: PunchSet::default(),
            next_index: 1,
            observed: Vec::new(),
            local_eps,
            seed_addrs: Vec::new(),
            last_ts: 0,
            sink,
            sink_routes: None,
            admission: cfg.admission,
            join_limits: HashMap::new(),
        })
    }

    pub fn publish(&self) -> Arc<Publish> {
        self.publish.clone()
    }

    /// Itinérance constatée par un thread de données : mémorise le candidat.
    pub fn on_roam(&mut self, id: NodeId, src: SocketAddr) {
        if let Some(p) = self.peers.get_mut(&id) {
            info!(peer = %id.short(), endpoint = %src, "endpoint du pair mis à jour");
            p.add_candidate(src);
        }
    }

    pub fn set_seed_addrs(&mut self, a: Vec<SocketAddr>) {
        self.seed_addrs = a;
    }

    pub fn set_local_endpoints(&mut self, a: Vec<SocketAddr>) {
        self.local_eps = a;
    }

    pub fn any_connected(&self) -> bool {
        let now = Instant::now();
        self.peers.values().any(|p| p.is_connected(now))
    }

    #[cfg(test)]
    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    // ------------------------------------------------------------------ TUN

    pub fn on_tun<I: PacketIo>(&mut self, pkt: &[u8], out: &mut [u8], io: &mut I) {
        if pkt.len() < 20 || pkt[0] >> 4 != 4 {
            return; // IPv6 ignoré (phase 1)
        }
        let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
        let Some(id) = self.table.lookup(dst) else {
            debug!(%dst, "pas de route");
            return;
        };
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let Some(ep) = peer.endpoint() else {
            debug!(%dst, "pair sans endpoint");
            return;
        };
        match peer.shared.tunn().encapsulate(pkt, out) {
            TunnResult::WriteToNetwork(d) => io.udp(ep, d),
            TunnResult::Err(e) => debug!(?e, "encapsulate"),
            _ => {}
        }
    }

    // ------------------------------------------------------------------ UDP

    pub fn on_udp<I: PacketIo>(&mut self, src: SocketAddr, data: &[u8], out: &mut [u8], io: &mut I) {
        if mesh_proto::is_control(data) {
            self.on_control(src, data, out, io);
        } else {
            self.on_wireguard(src, data, out, io);
        }
    }

    fn classify(&self, data: &[u8]) -> Option<(NodeId, Kind)> {
        let pkt = Tunn::parse_incoming_packet(data).ok()?;
        match pkt {
            Packet::HandshakeInit(init) => {
                let half = parse_handshake_anon(&self.wg_secret, &self.wg_public, &init).ok()?;
                let id = self.by_wg.get(&half.peer_static_public)?;
                Some((*id, Kind::Init))
            }
            Packet::HandshakeResponse(p) => {
                self.by_index.get(&(p.receiver_idx >> 8)).map(|id| (*id, Kind::Response))
            }
            Packet::PacketCookieReply(p) => {
                self.by_index.get(&(p.receiver_idx >> 8)).map(|id| (*id, Kind::Cookie))
            }
            Packet::PacketData(p) => {
                self.by_index.get(&(p.receiver_idx >> 8)).map(|id| (*id, Kind::Data))
            }
        }
    }

    fn on_wireguard<I: PacketIo>(&mut self, src: SocketAddr, data: &[u8], out: &mut [u8], io: &mut I) {
        let Some((id, kind)) = self.classify(data) else {
            debug!(%src, "paquet WG inconnu");
            return;
        };
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let ip = src.ip();
        let mut authed = false;
        for i in 0..64 {
            let first = i == 0;
            let dg: &[u8] = if first { data } else { &[] };
            match peer.shared.tunn().decapsulate(Some(ip), dg, out) {
                TunnResult::Done => {
                    if first && kind == Kind::Data {
                        authed = true; // keepalive
                    }
                    break;
                }
                TunnResult::Err(e) => {
                    debug!(%src, ?e, "decapsulate");
                    break;
                }
                TunnResult::WriteToNetwork(d) => {
                    if first && !is_cookie_reply(d) {
                        authed = true;
                    }
                    io.udp(src, d);
                }
                TunnResult::WriteToTunnelV4(pkt, sip) => {
                    authed = true;
                    if ip_allowed(&peer.allowed, sip) {
                        io.tun(pkt);
                    } else {
                        debug!(peer = %id.short(), %sip, "source usurpée, paquet rejeté");
                    }
                    break;
                }
                TunnResult::WriteToTunnelV6(..) => {
                    authed = true;
                    break;
                }
            }
        }
        if authed {
            let now = Instant::now();
            if peer.shared.rx_authed(src, now) {
                info!(peer = %id.short(), endpoint = %src, "endpoint du pair mis à jour");
            }
            peer.add_candidate(src);
        }
    }

    // -------------------------------------------------------------- contrôle

    /// Limite : 5 demandes par fenêtre de 10 s et par IP source.
    fn join_allowed(&mut self, ip: std::net::IpAddr) -> bool {
        let now = Instant::now();
        if self.join_limits.len() > 1024 {
            self.join_limits.retain(|_, (t, _)| now.duration_since(*t).as_secs() < 10);
        }
        let e = self.join_limits.entry(ip).or_insert((now, 0));
        if now.duration_since(e.0).as_secs() >= 10 {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= 5
    }

    fn on_join_request<I: PacketIo>(&mut self, src: SocketAddr, data: &[u8], io: &mut I) {
        let Some(adm) = self.admission.clone() else { return };
        if !self.join_allowed(src.ip()) {
            debug!(%src, "JoinRequest : limite de débit");
            return;
        }
        let now = mesh_core::now_millis();
        let (body, join) = match mesh_proto::open_join_request(data, now) {
            Ok(v) => v,
            Err(e) => {
                debug!(%src, error = %e, "JoinRequest rejeté");
                return;
            }
        };
        let result = match adm.admit_online(&body, &join) {
            Ok(bundle) => {
                info!(node = %body.node_id.short(), name = %body.name, "adhésion en ligne acceptée");
                mesh_proto::JoinResult { bundle: Some(bundle), error: None }
            }
            Err(e) => {
                info!(node = %body.node_id.short(), error = %e, "adhésion en ligne refusée");
                mesh_proto::JoinResult { bundle: None, error: Some(e) }
            }
        };
        match mesh_proto::encode_join_response(&self.identity, self.node_id, now, &result) {
            Ok(pkt) => io.udp(src, &pkt),
            Err(e) => debug!(error = %e, "JoinResponse"),
        }
    }

    fn on_control<I: PacketIo>(&mut self, src: SocketAddr, data: &[u8], out: &mut [u8], io: &mut I) {
        match mesh_proto::peek_kind(data) {
            Some(mesh_proto::Kind::Hello) => {}
            Some(mesh_proto::Kind::JoinRequest) => {
                self.on_join_request(src, data, io);
                return;
            }
            _ => return,
        }
        let v = match mesh_proto::open(data, &self.mesh, mesh_core::now_millis()) {
            Ok(v) => v,
            Err(e) => {
                debug!(%src, error = %e, "contrôle rejeté");
                return;
            }
        };
        if v.sender == self.node_id {
            return;
        }
        if !self.replay.accept(v.sender, v.timestamp_ms) {
            debug!(%src, "contrôle rejoué");
            return;
        }
        self.handle_hello(src, v, out, io);
    }

    fn note_observed(&mut self, a: SocketAddr) {
        if !valid_endpoint(&a) || self.observed.contains(&a) {
            return;
        }
        self.observed.insert(0, a);
        self.observed.truncate(4);
    }

    fn new_tunn(&self, wg_key: &[u8; 32], index: u32) -> Tunn {
        Tunn::new(self.wg_secret.clone(), PublicKey::from(*wg_key), None, self.keepalive, index, None)
    }

    fn handle_hello<I: PacketIo>(&mut self, src: SocketAddr, v: VerifiedHello, out: &mut [u8], io: &mut I) {
        let now = Instant::now();
        let VerifiedHello { sender, cert, hello, .. } = v;
        if !self.mesh.address_space.contains(&cert.mesh_ip) || cert.mesh_ip == self.own.mesh_ip {
            debug!(peer = %sender.short(), "mesh_ip invalide");
            return;
        }
        if let Some(a) = hello.observed_addr {
            self.note_observed(a);
        }
        self.punch.remove(&src);

        let existing = self.peers.get(&sender).map(|p| (p.cert.serial, p.cert.wg_key));
        let action = decide_upsert(existing, &cert);
        if action != UpsertAction::Ignore {
            let conflict = self.by_wg.get(&cert.wg_key.0).is_some_and(|o| *o != sender)
                || self.peers.values().any(|p| p.node_id != sender && p.cert.mesh_ip == cert.mesh_ip);
            if conflict {
                debug!(peer = %sender.short(), "conflit de clé WG ou d'IP");
                return;
            }
        }
        let mut fresh = false;
        match action {
            UpsertAction::Create => {
                let index = self.alloc_index();
                let tunn = self.new_tunn(&cert.wg_key.0, index);
                info!(peer = %sender.short(), name = %cert.name, ip = %cert.mesh_ip, "nouveau pair");
                self.by_index.insert(index, sender);
                self.by_wg.insert(cert.wg_key.0, sender);
                self.peers.insert(sender, Peer::new(cert, index, tunn));
                fresh = true;
                self.refresh_routes();
            }
            UpsertAction::Recreate => {
                let index = self.alloc_index();
                let tunn = self.new_tunn(&cert.wg_key.0, index);
                if let Some(old) = self.peers.get_mut(&sender) {
                    info!(peer = %sender.short(), "clé WG changée, tunnel recréé");
                    self.by_index.remove(&old.index);
                    self.by_wg.remove(&old.cert.wg_key.0);
                    self.by_index.insert(index, sender);
                    self.by_wg.insert(cert.wg_key.0, sender);
                    old.index = index;
                    let ep = old.shared.endpoint();
                    old.shared = Arc::new(Shared::new(tunn));
                    old.shared.set_endpoint(ep);
                    old.allowed = crate::routing::allowed_ips(&cert);
                    old.cert = cert;
                    fresh = true;
                }
                self.refresh_routes();
            }
            UpsertAction::UpdateCert => {
                if let Some(p) = self.peers.get_mut(&sender) {
                    p.allowed = crate::routing::allowed_ips(&cert);
                    p.cert = cert;
                }
                self.refresh_routes();
            }
            UpsertAction::Ignore => {}
        }

        // Endpoints
        {
            let Some(peer) = self.peers.get_mut(&sender) else { return };
            let active = peer.endpoint_active(now);
            peer.add_candidate(src);
            for e in hello.local_endpoints.iter().take(MAX_ENDPOINTS) {
                peer.add_candidate(*e);
            }
            if !active {
                if peer.endpoint() != Some(src) {
                    info!(peer = %sender.short(), endpoint = %src, "endpoint du pair");
                }
                peer.shared.set_endpoint(Some(src));
            }
            if peer.endpoint() == Some(src) {
                peer.shared.touch_seen(now);
            }
            if fresh
                && let Some(ep) = peer.endpoint()
                    && let TunnResult::WriteToNetwork(d) = peer.shared.tunn().format_handshake_initiation(out, false) {
                        io.udp(ep, d);
                    }
        }

        // Hints
        let plan = plan_hints(&hello.hints, &self.node_id, &sender, |id| self.peers.contains_key(id));
        for (id, eps) in plan.known {
            if let Some(p) = self.peers.get_mut(&id) {
                for e in eps {
                    p.add_candidate(e);
                }
            }
        }
        for a in plan.unknown {
            if !self.local_eps.contains(&a) {
                self.punch.add(a, now);
            }
        }

        if !hello.reply
            && let Some(pkt) = self.build_hello(true, Some(src)) {
                io.udp(src, &pkt);
            }
    }

    fn alloc_index(&mut self) -> u32 {
        let by_index = &self.by_index;
        alloc_index(&mut self.next_index, |i| by_index.contains_key(&i))
    }

    fn refresh_routes(&mut self) {
        let mut entries = Vec::new();
        for p in self.peers.values() {
            for n in &p.allowed {
                entries.push((*n, p.node_id));
            }
        }
        self.table = RouteTable::from_entries(entries);
        let mut dp = Vec::new();
        let mut idx = Vec::new();
        for p in self.peers.values() {
            dp.push(DataPeer { id: p.node_id, shared: p.shared.clone(), allowed: p.allowed.clone() });
            idx.push(p.index);
        }
        self.publish.set(DataTable::new(dp, idx, self.table.iter()));
        let routes = compute_sink_routes(
            self.peers.values().flat_map(|p| p.cert.routes.iter()),
            &self.mesh.address_space,
            &self.own.routes,
        );
        if self.sink_routes.as_ref() != Some(&routes) {
            self.sink.set_routes(&routes);
            self.sink_routes = Some(routes);
        }
    }

    fn next_ts(&mut self) -> u64 {
        let ts = mesh_core::now_millis().max(self.last_ts + 1);
        self.last_ts = ts;
        ts
    }

    pub fn build_hello(&mut self, reply: bool, observed: Option<SocketAddr>) -> Option<Vec<u8>> {
        let now = Instant::now();
        let mut local: Vec<SocketAddr> = Vec::new();
        for a in self.observed.iter().take(2).chain(self.local_eps.iter()) {
            if !local.contains(a) {
                local.push(*a);
            }
        }
        local.truncate(MAX_ENDPOINTS);
        let hints: Vec<PeerHint> = self
            .peers
            .values()
            .filter(|p| p.endpoint_active(now))
            .take(MAX_HINTS)
            .map(|p| {
                let mut eps: Vec<SocketAddr> = p.endpoint().into_iter().collect();
                for c in &p.candidates {
                    if !eps.contains(c) {
                        eps.push(*c);
                    }
                }
                eps.truncate(2);
                PeerHint { node_id: p.node_id, endpoints: eps }
            })
            .collect();
        let msg = Message::Hello(Hello {
            cert: self.own_cert.clone(),
            reply,
            observed_addr: observed,
            local_endpoints: local,
            hints,
        });
        let ts = self.next_ts();
        match mesh_proto::encode(&self.identity, self.node_id, ts, &msg) {
            Ok(p) => Some(p),
            Err(e) => {
                debug!(error = %e, "encode hello");
                None
            }
        }
    }

    // --------------------------------------------------------------- timers

    pub fn on_hello_tick<I: PacketIo>(&mut self, io: &mut I) {
        let now = Instant::now();
        let mut targets: Vec<SocketAddr> = Vec::new();
        let push = |a: SocketAddr, t: &mut Vec<SocketAddr>| {
            if !t.contains(&a) {
                t.push(a);
            }
        };
        for p in self.peers.values() {
            if let Some(ep) = p.endpoint() {
                push(ep, &mut targets);
            }
            if !p.endpoint_active(now) {
                for c in &p.candidates {
                    push(*c, &mut targets);
                }
            }
        }
        for a in self.punch.active(now) {
            push(a, &mut targets);
        }
        for a in &self.seed_addrs {
            push(*a, &mut targets);
        }
        targets.retain(|a| !self.local_eps.contains(a));
        if targets.is_empty() {
            return;
        }
        if let Some(pkt) = self.build_hello(false, None) {
            for t in targets {
                io.udp(t, &pkt);
            }
        }
    }

    pub fn on_timer<I: PacketIo>(&mut self, out: &mut [u8], io: &mut I) {
        let now = Instant::now();
        for p in self.peers.values_mut() {
            let timer = p.shared.tunn().update_timers(out);
            match timer {
                TunnResult::WriteToNetwork(d) => {
                    if let Some(ep) = p.endpoint() {
                        io.udp(ep, d);
                    }
                }
                TunnResult::Err(e) => debug!(peer = %p.node_id.short(), ?e, "timer"),
                _ => {}
            }
            let c = p.is_connected(now);
            if c != p.up {
                p.up = c;
                if c {
                    info!(peer = %p.node_id.short(), name = %p.cert.name, "pair connecté");
                } else {
                    info!(peer = %p.node_id.short(), name = %p.cert.name, "pair déconnecté");
                }
            }
        }
        // Certificats expirés
        let nows = mesh_core::now_secs();
        let expired: Vec<NodeId> =
            self.peers.values().filter(|p| p.cert.is_expired(nows)).map(|p| p.node_id).collect();
        if !expired.is_empty() {
            for id in expired {
                if let Some(p) = self.peers.remove(&id) {
                    info!(peer = %id.short(), "certificat expiré, pair retiré");
                    self.by_index.remove(&p.index);
                    self.by_wg.remove(&p.cert.wg_key.0);
                }
            }
            self.refresh_routes();
        }
    }

    // --------------------------------------------------------------- statut

    pub fn status(&self) -> Status {
        let now = Instant::now();
        let mut peers: Vec<PeerStatus> = self
            .peers
            .values()
            .map(|p| {
                let (hs, tx, rx, _loss, rtt) = p.shared.tunn().stats();
                let state = if p.endpoint().is_none() {
                    "no-endpoint"
                } else if p.is_connected(now) {
                    "connected"
                } else {
                    "handshaking"
                };
                PeerStatus {
                    node_id: p.node_id.to_string(),
                    name: p.cert.name.clone(),
                    mesh_ip: Some(p.cert.mesh_ip),
                    endpoint: p.endpoint(),
                    state: state.to_string(),
                    last_handshake_secs: hs.map(|d| d.as_secs()),
                    tx_bytes: tx as u64,
                    rx_bytes: rx as u64,
                    rtt_ms: rtt,
                    routes: p.cert.routes.clone(),
                }
            })
            .collect();
        peers.sort_by(|a, b| a.name.cmp(&b.name).then(a.node_id.cmp(&b.node_id)));
        Status {
            mesh_name: self.mesh.name.clone(),
            node_id: self.node_id.to_string(),
            node_name: self.own.name.clone(),
            mesh_ip: Some(self.own.mesh_ip),
            listen_port: self.listen_port,
            observed_endpoints: self.observed.clone(),
            local_endpoints: self.local_eps.clone(),
            peers,
            updated_at: mesh_core::now_secs(),
        }
    }

    /// Nettoyage à l'arrêt : retire les routes.
    pub fn shutdown(&mut self) {
        if self.sink_routes.as_ref().is_some_and(|r| !r.is_empty()) {
            self.sink.set_routes(&[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoRoutes;
    use mesh_core::{Key32, MeshId};
    use mesh_crypto::WgKeys;

    #[derive(Default)]
    struct TestIo {
        udp: Vec<(SocketAddr, Vec<u8>)>,
        tun: Vec<Vec<u8>>,
    }
    impl PacketIo for TestIo {
        fn udp(&mut self, dst: SocketAddr, data: &[u8]) {
            self.udp.push((dst, data.to_vec()));
        }
        fn tun(&mut self, data: &[u8]) {
            self.tun.push(data.to_vec());
        }
    }

    struct Node {
        st: State,
        io: TestIo,
        addr: SocketAddr,
    }

    fn mk_nodes() -> (Node, Node) {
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
        let mk = |n: u8, ip: Ipv4Addr, port: u16| {
            let id = DeviceIdentity::generate().unwrap();
            let wg = WgKeys::generate().unwrap();
            let node_id = NodeId([n; 16]);
            let cert = MemberCert {
                version: 1,
                mesh_id: mesh.mesh_id,
                node_id,
                name: format!("n{n}"),
                identity_key: id.public(),
                wg_key: wg.public(),
                mesh_ip: ip,
                routes: vec![],
                roles: vec![],
                serial: 1,
                issued_at: 0,
                expires_at: None,
            };
            let signed = mesh_crypto::sign_cert(&authority, &cert).unwrap();
            let addr: SocketAddr = format!("192.0.2.{n}:{port}").parse().unwrap();
            let cfg = EngineConfig {
                mesh: mesh.clone(),
                node_id,
                identity: Arc::new(id),
                wg,
                cert: signed,
                seeds: vec![],
                persistent_keepalive: 25,
                status_file: None,
                admission: None,
            };
            let st = State::new(cfg, Arc::new(NoRoutes), port, vec![addr]).unwrap();
            Node { st, io: TestIo::default(), addr }
        };
        let _ = Key32([0; 32]);
        (mk(1, Ipv4Addr::new(10, 73, 0, 1), 1000), mk(2, Ipv4Addr::new(10, 73, 0, 2), 1000))
    }

    fn pump(a: &mut Node, b: &mut Node) {
        let mut out = vec![0u8; 65536];
        for _ in 0..50 {
            let to_b: Vec<_> = std::mem::take(&mut a.io.udp);
            let to_a: Vec<_> = std::mem::take(&mut b.io.udp);
            if to_b.is_empty() && to_a.is_empty() {
                return;
            }
            for (dst, d) in to_b {
                if dst == b.addr {
                    b.st.on_udp(a.addr, &d, &mut out, &mut b.io);
                }
            }
            for (dst, d) in to_a {
                if dst == a.addr {
                    a.st.on_udp(b.addr, &d, &mut out, &mut a.io);
                }
            }
        }
    }

    fn ipv4(src: Ipv4Addr, dst: Ipv4Addr) -> Vec<u8> {
        let mut p = vec![0u8; 40];
        p[0] = 0x45;
        p[2..4].copy_from_slice(&40u16.to_be_bytes());
        p[8] = 64;
        p[9] = 17;
        p[12..16].copy_from_slice(&src.octets());
        p[16..20].copy_from_slice(&dst.octets());
        p
    }

    #[test]
    fn two_engines_handshake_and_data() {
        let (mut a, mut b) = mk_nodes();
        let hello = a.st.build_hello(false, None).unwrap();
        a.io.udp.push((b.addr, hello));
        pump(&mut a, &mut b);
        assert_eq!(a.st.peer_count(), 1);
        assert_eq!(b.st.peer_count(), 1);

        let mut out = vec![0u8; 65536];
        let good = ipv4(Ipv4Addr::new(10, 73, 0, 1), Ipv4Addr::new(10, 73, 0, 2));
        a.st.on_tun(&good, &mut out, &mut a.io);
        pump(&mut a, &mut b);
        assert_eq!(b.io.tun.len(), 1);
        assert_eq!(b.io.tun[0], good);

        // source usurpée : rejetée par B
        let spoof = ipv4(Ipv4Addr::new(10, 99, 0, 1), Ipv4Addr::new(10, 73, 0, 2));
        a.st.on_tun(&spoof, &mut out, &mut a.io);
        pump(&mut a, &mut b);
        assert_eq!(b.io.tun.len(), 1);

        // destination sans route : ignorée
        let none = ipv4(Ipv4Addr::new(10, 73, 0, 1), Ipv4Addr::new(8, 8, 8, 8));
        a.st.on_tun(&none, &mut out, &mut a.io);
        assert!(a.io.udp.is_empty());

        let s = a.st.status();
        assert_eq!(s.peers.len(), 1);
        assert_eq!(s.peers[0].state, "connected");
    }

    #[test]
    fn replayed_hello_ignored() {
        let (mut a, mut b) = mk_nodes();
        let hello = a.st.build_hello(true, None).unwrap();
        let mut out = vec![0u8; 65536];
        b.st.on_udp(a.addr, &hello, &mut out, &mut b.io);
        assert_eq!(b.st.peer_count(), 1);
        b.io.udp.clear();
        b.st.on_udp(a.addr, &hello, &mut out, &mut b.io);
        assert!(b.io.udp.is_empty());
    }
}
