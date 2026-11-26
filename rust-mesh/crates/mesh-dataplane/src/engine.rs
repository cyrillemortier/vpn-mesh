//! Boucle principale : une tâche, tout l'état local, aucun verrou.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};
use tun_rs::AsyncDevice;

use crate::pump::Event;
use crate::relay::{RelayOut, Shims, WssClient, WssParams};
use crate::state::{PacketIo, State};
use crate::status::{Status, write_status_file};
use crate::{EngineCmd, EngineConfig, RouteSink};

struct NetIo<'a> {
    udp: &'a UdpSocket,
    /// Socket double pile (`[::]`) : les destinations IPv4 sont envoyées IPv4-mappées.
    udp_v6: bool,
    tun: &'a AsyncDevice,
    /// TUN en mode offload (virtio-net hdr) : l'écriture passe par `send_multiple`.
    offload: bool,
    shims: &'a Arc<Shims>,
    hub: Option<&'a Arc<dyn RelayOut>>,
    wss: Option<&'a WssClient>,
    /// Connexions aux relais des meshes voisins (Contrats v35 E), par mesh.
    fwss: &'a HashMap<mesh_core::MeshId, FedWss>,
}

/// Connexion au relais d'un mesh voisin et ce qui l'a motivée (remplacée quand l'accord, l'URL ou notre certificat change).
struct FedWss {
    key: (String, u64, u64),
    client: WssClient,
}

impl PacketIo for NetIo<'_> {
    fn relay_inject(&mut self, src: mesh_core::NodeId, payload: &[u8]) {
        self.shims.inject(src, payload);
    }
    fn relay_hub_deliver(&mut self, dest: mesh_core::NodeId, src: mesh_core::NodeId, payload: &[u8]) -> bool {
        self.hub.is_some_and(|h| h.deliver(dest, src, payload))
    }
    fn relay_wss(&mut self, dest: mesh_core::NodeId, payload: &[u8]) -> bool {
        self.wss.is_some_and(|w| *w.up.borrow() && w.tx.try_send((dest, payload.to_vec())).is_ok())
    }
    fn relay_wss_foreign(&mut self, mesh: mesh_core::MeshId, dest: mesh_core::NodeId, payload: &[u8]) -> bool {
        self.fwss.get(&mesh).is_some_and(|f| *f.client.up.borrow() && f.client.tx.try_send((dest, payload.to_vec())).is_ok())
    }
    fn udp(&mut self, dst: SocketAddr, data: &[u8]) {
        let dst = crate::to_wire(dst, self.udp_v6);
        if let Err(e) = self.udp.try_send_to(data, dst) {
            debug!(%dst, error = %e, "envoi UDP");
        }
    }
    fn tun(&mut self, data: &[u8]) {
        #[cfg(target_os = "linux")]
        if self.offload {
            // Chemin lent (rare) : un seul paquet, avec l'en-tête virtio nul devant.
            let mut b = vec![0u8; tun_rs::VIRTIO_NET_HDR_LEN];
            b.extend_from_slice(data);
            let mut gro = tun_rs::GROTable::default();
            if let Err(e) = std::ops::Deref::deref(self.tun).send_multiple(&mut gro, &mut [b], tun_rs::VIRTIO_NET_HDR_LEN) {
                debug!(error = %e, "envoi TUN");
            }
            return;
        }
        let _ = self.offload;
        if let Err(e) = self.tun.try_send(data) {
            debug!(error = %e, "envoi TUN");
        }
    }
}

pub struct Engine;

async fn resolve_seeds(seeds: &[String], ipv4_only: bool) -> Vec<SocketAddr> {
    let mut v = Vec::new();
    for s in seeds {
        match tokio::net::lookup_host(s.as_str()).await {
            Ok(it) => {
                for a in it {
                    if (!ipv4_only || a.is_ipv4()) && !v.contains(&a) {
                        v.push(a);
                    }
                }
            }
            Err(e) => debug!(seed = %s, error = %e, "résolution de seed"),
        }
    }
    v
}

/// Aligne les connexions aux relais voisins sur les accords actifs : démarre, remplace (URL, accord ou certificat changés) ou arrête.
fn sync_fed_wss(
    cur: &mut HashMap<mesh_core::MeshId, FedWss>,
    wants: Vec<crate::state::FedRelayWant>,
    identity: &Arc<mesh_crypto::DeviceIdentity>,
    incoming: &mpsc::Sender<(mesh_core::NodeId, Vec<u8>)>,
) {
    cur.retain(|m, _| wants.iter().any(|w| w.mesh_id == *m));
    for w in wants {
        let key = (w.url.clone(), w.agreement.agreement.serial, w.cert_serial);
        if cur.get(&w.mesh_id).is_some_and(|f| f.key == key) {
            continue;
        }
        info!(url = %w.url, mesh = %w.mesh_id.uuid(), "client relais WSS du mesh voisin démarré");
        let params = WssParams { url: w.url, identity: identity.clone(), cert: w.cert, mesh_id: w.mesh_id, proof: Some(w.agreement) };
        cur.insert(w.mesh_id, FedWss { key, client: WssClient::start(params, incoming.clone()) });
    }
}

async fn next_cmd(rx: &mut Option<mpsc::UnboundedReceiver<EngineCmd>>) -> EngineCmd {
    match rx {
        Some(r) => match r.recv().await {
            Some(c) => c,
            None => std::future::pending().await,
        },
        None => std::future::pending().await,
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Engine {
    pub async fn run(
        mut cfg: EngineConfig,
        tun: AsyncDevice,
        udp: UdpSocket,
        routes: Arc<dyn RouteSink>,
        status: watch::Sender<Status>,
        mut shutdown: watch::Receiver<bool>,
    ) -> anyhow::Result<()> {
        let tun = Arc::new(tun);
        let udp = Arc::new(udp);
        let local = udp.local_addr()?;
        let port = local.port();
        let udp_v6 = local.is_ipv6();
        let ipv4_only = local.is_ipv4();
        let seeds = cfg.seeds.clone();
        let status_file = cfg.status_file.clone();
        let mut cmd_rx = cfg.commands.take();
        let relay_hub = cfg.relay_out.clone();
        let cfg_identity = cfg.identity.clone();
        let wss_mk = {
            let (identity, cert, mesh_id) = (cfg.identity.clone(), cfg.cert.clone(), cfg.mesh.mesh_id);
            move |url: String| WssParams { url, identity: identity.clone(), cert: cert.clone(), mesh_id, proof: None }
        };
        let wss_params = cfg.relay_url.clone().map(&wss_mk);
        let mut state = State::new(cfg, routes, port, crate::local_endpoints_for(port, udp_v6))?;
        let (dns_back_tx, mut dns_back_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        state.set_dns_back(dns_back_tx);
        #[cfg(target_os = "linux")]
        let dns_targets = state.dns_targets();

        // Relais (Contrats v8) : sockets virtuels par nœud, client WSS éventuel.
        let (shim_out_tx, mut shim_out_rx) = mpsc::channel::<(mesh_core::NodeId, Vec<u8>)>(2048);
        let shims = Shims::new(port, shim_out_tx);
        let (wss_in_tx, mut wss_in_rx) = mpsc::channel::<(mesh_core::NodeId, Vec<u8>)>(2048);
        match &wss_params {
            Some(p) => info!(url = %p.url, "client relais WSS démarré"),
            None => info!("pas d'URL de relais (relay_url) : relais WSS client désactivé"),
        }
        let mut wss = wss_params.map(|p| WssClient::start(p, wss_in_tx.clone()));
        // Relais des meshes voisins (Contrats v35 E) : un client par accord qui annonce un relais, en repli seulement (le moteur
        // n'y envoie qu'à défaut de chemin direct ; voir `State::fed_relay_bootstrap`).
        let mut fed_wss: HashMap<mesh_core::MeshId, FedWss> = HashMap::new();
        let identity_fed = cfg_identity.clone();

        // Points d'entrée des meshes voisins (accords de fédération, Contrats v33) : résolus à part, dès qu'ils changent.
        let fed_seeds = state.fed_seeds_handle();
        let (fseed_tx, mut fseed_rx) = mpsc::channel::<Vec<(mesh_core::MeshId, SocketAddr)>>(2);
        let _fseed_task = AbortOnDrop(tokio::spawn(async move {
            loop {
                let list: Vec<(mesh_core::MeshId, String)> = fed_seeds.list.read().unwrap_or_else(|e| e.into_inner()).clone();
                let mut out = Vec::new();
                for (m, s) in &list {
                    for a in resolve_seeds(std::slice::from_ref(s), ipv4_only).await {
                        out.push((*m, a));
                    }
                }
                if fseed_tx.send(out).await.is_err() {
                    break;
                }
                tokio::select! {
                    _ = fed_seeds.changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
            }
        }));
        let (seed_tx, mut seed_rx) = mpsc::channel::<Vec<SocketAddr>>(2);
        let _seed_task = AbortOnDrop(tokio::spawn(async move {
            loop {
                let a = resolve_seeds(&seeds, ipv4_only).await;
                if seed_tx.send(a).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }));

        // Chemin rapide Linux si le TUN a été créé en mode offload ; sinon boucle portable.
        let (ev_tx, mut ev_rx) = mpsc::channel::<Event>(4096);
        #[cfg(target_os = "linux")]
        let mut pump = if tun.tcp_gso() && !*shutdown.borrow() {
            match crate::pump::linux::Pump::start(tun.clone(), udp.clone(), state.publish(), ev_tx.clone(), dns_targets) {
                Ok(p) => Some(p),
                Err(e) => return Err(anyhow::anyhow!("démarrage des threads de données : {e}")),
            }
        } else {
            None
        };
        #[cfg(target_os = "linux")]
        let fast = pump.is_some();
        #[cfg(not(target_os = "linux"))]
        let fast = false;
        drop(ev_tx);

        let mut wss_rx_logged = false;
        let mut tun_buf = vec![0u8; 65536];
        let mut udp_buf = vec![0u8; 65536];
        let mut out_buf = vec![0u8; 65536];

        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut hello_tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        hello_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_hello = Instant::now() - Duration::from_secs(60);
        let mut last_status = Instant::now() - Duration::from_secs(60);
        let mut last_local = Instant::now();

        info!(port, "moteur démarré");
        let mut io_err: Option<anyhow::Error> = None;
        let mut revoked: Option<String> = state.self_revoked().map(str::to_string);

        if !*shutdown.borrow() && revoked.is_none() {
            loop {
                tokio::select! {
                    r = tun.recv(&mut tun_buf), if !fast => match r {
                        Ok(n) => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.on_tun(&tun_buf[..n], &mut out_buf, &mut io);
                        }
                        Err(e) => { io_err = Some(anyhow::anyhow!("lecture TUN : {e}")); break; }
                    },
                    r = udp.recv_from(&mut udp_buf), if !fast => match r {
                        Ok((n, src)) => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.on_udp(crate::from_wire(src), &udp_buf[..n], &mut out_buf, &mut io);
                        }
                        Err(e) => debug!(error = %e, "lecture UDP"),
                    },
                    Some(e) = ev_rx.recv() => match e {
                        Event::Udp { src, data } => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.on_udp(src, &data, &mut out_buf, &mut io);
                        }
                        Event::Roam { id, src } => state.on_roam(id, src),
                        Event::Dns(pkt) => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.on_dns(&pkt, &mut io);
                        }
                        Event::Fatal(m) => { io_err = Some(anyhow::anyhow!(m)); break; }
                    },
                    _ = tick.tick() => {
                        let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                        state.on_timer(&mut out_buf, &mut io);
                        // Contrats v9 : URL de relais apprise de l'autorité -> démarrage à chaud du client WSS.
                        // Contrats v24 : nouvelle URL alors qu'un client tourne -> on le remplace (l'ancien est arrêté en sortant de portée).
                        if let Some(u) = state.take_learned_relay_url() {
                            info!(url = %u, remplace = wss.is_some(), "client relais WSS démarré (URL apprise)");
                            wss = Some(WssClient::start(wss_mk(u), wss_in_tx.clone()));
                        }
                        state.set_relay_up(relay_hub.is_some() || wss.as_ref().is_some_and(|w| *w.up.borrow()));
                        // Relais entre meshes : connexions voulues par les accords actifs, vue publiée au relais de ce nœud.
                        sync_fed_wss(&mut fed_wss, state.fed_relay_wants(), &identity_fed, &wss_in_tx);
                        state.set_fed_relay_up(fed_wss.iter().filter(|(_, f)| *f.client.up.borrow()).map(|(m, _)| *m).collect());
                        if let Some(h) = &relay_hub && let Some(v) = state.fed_view() { h.set_federation(v); }
                        if let Some(h) = &relay_hub { state.set_my_relay_clients(h.attached()); }
                        if relay_hub.is_some() || wss.is_some() {
                            for id in state.peer_ids() {
                                let _ = shims.get_or_create(id);
                            }
                        }
                        for id in state.fed_relay_peer_ids() {
                            let _ = shims.get_or_create(id);
                        }
                        if last_status.elapsed() >= Duration::from_secs(2) {
                            last_status = Instant::now();
                            let s = state.status();
                            if let Some(p) = &status_file
                                && let Err(e) = write_status_file(p, &s) {
                                    warn!(error = %e, "écriture du statut");
                                }
                            status.send_replace(s);
                        }
                    },
                    _ = hello_tick.tick() => {
                        let iv = if state.any_connected() && !state.any_relayed() { 5 } else { 2 };
                        if last_hello.elapsed() >= Duration::from_secs(iv) {
                            last_hello = Instant::now();
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.on_hello_tick(&mut io);
                        }
                        if last_local.elapsed() >= Duration::from_secs(5) {
                            last_local = Instant::now();
                            state.set_local_endpoints(crate::local_endpoints_for(port, udp_v6));
                        }
                    },
                    Some(a) = seed_rx.recv() => state.set_seed_addrs(a),
                    Some(a) = fseed_rx.recv() => state.set_fed_seed_addrs(a),
                    Some((dest, data)) = shim_out_rx.recv() => {
                        let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                        state.route_out(dest, &data, &mut io);
                    },
                    Some(pkt) = dns_back_rx.recv() => {
                        let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                        io.tun(&pkt);
                    },
                    Some((src, data)) = wss_in_rx.recv() => {
                        if !wss_rx_logged {
                            wss_rx_logged = true;
                            info!(src = %src.short(), len = data.len(), "première trame reçue du relais WSS");
                        }
                        shims.inject(src, &data);
                        for (id, addr) in shims.take_created() { state.register_relay_shim(id, addr); }
                    },
                    cmd = next_cmd(&mut cmd_rx) => match cmd {
                        EngineCmd::RelayFromClient { src, dest, payload } => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.forward_from_client(src, dest, &payload, &mut io);
                        }
                        EngineCmd::SetExit(sel) => state.set_exit(sel),
                        EngineCmd::RenewNow => state.renew_now(),
                        EngineCmd::ReloadCert(c) => { if !state.reload_cert(c) { tracing::warn!("rechargement du certificat refusé"); } }
                        EngineCmd::Revocations(crl) => {
                            let mut io = NetIo { udp: &udp, udp_v6, tun: &tun, offload: fast, shims: &shims, hub: relay_hub.as_ref(), wss: wss.as_ref(), fwss: &fed_wss };
                            state.apply_crl(crl, None, &mut io);
                        }
                    },
                    r = shutdown.changed() => {
                        if r.is_err() || *shutdown.borrow() { break; }
                    },
                }
                for (id, addr) in shims.take_created() {
                    state.register_relay_shim(id, addr);
                }
                if let Some(r) = state.self_revoked() {
                    revoked = Some(r.to_string());
                    break;
                }
            }
        }

        #[cfg(target_os = "linux")]
        if let Some(p) = pump.take() {
            let _ = tokio::task::spawn_blocking(move || p.stop()).await;
        }
        state.shutdown();
        let s = state.status();
        if let Some(p) = &status_file {
            let _ = write_status_file(p, &s);
        }
        status.send_replace(s);
        info!("moteur arrêté");
        match (io_err, revoked) {
            (Some(e), _) => Err(e),
            (None, Some(reason)) => Err(anyhow::Error::new(crate::Revoked { reason })),
            (None, None) => Ok(()),
        }
    }
}
