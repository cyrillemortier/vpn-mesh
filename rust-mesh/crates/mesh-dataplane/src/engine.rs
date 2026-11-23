//! Boucle principale : une tâche, tout l'état local, aucun verrou.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};
use tun_rs::AsyncDevice;

use crate::pump::Event;
use crate::state::{PacketIo, State};
use crate::status::{Status, write_status_file};
use crate::{EngineConfig, RouteSink};

struct NetIo<'a> {
    udp: &'a UdpSocket,
    tun: &'a AsyncDevice,
    /// TUN en mode offload (virtio-net hdr) : l'écriture passe par `send_multiple`.
    offload: bool,
}

impl PacketIo for NetIo<'_> {
    fn udp(&mut self, dst: SocketAddr, data: &[u8]) {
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

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Engine {
    pub async fn run(
        cfg: EngineConfig,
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
        let ipv4_only = local.is_ipv4();
        let seeds = cfg.seeds.clone();
        let status_file = cfg.status_file.clone();
        let mut state = State::new(cfg, routes, port, crate::local_endpoints(port))?;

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
            match crate::pump::linux::Pump::start(tun.clone(), udp.clone(), state.publish(), ev_tx.clone()) {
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

        if !*shutdown.borrow() {
            loop {
                tokio::select! {
                    r = tun.recv(&mut tun_buf), if !fast => match r {
                        Ok(n) => {
                            let mut io = NetIo { udp: &udp, tun: &tun, offload: fast };
                            state.on_tun(&tun_buf[..n], &mut out_buf, &mut io);
                        }
                        Err(e) => { io_err = Some(anyhow::anyhow!("lecture TUN : {e}")); break; }
                    },
                    r = udp.recv_from(&mut udp_buf), if !fast => match r {
                        Ok((n, src)) => {
                            let mut io = NetIo { udp: &udp, tun: &tun, offload: fast };
                            state.on_udp(src, &udp_buf[..n], &mut out_buf, &mut io);
                        }
                        Err(e) => debug!(error = %e, "lecture UDP"),
                    },
                    Some(e) = ev_rx.recv() => match e {
                        Event::Udp { src, data } => {
                            let mut io = NetIo { udp: &udp, tun: &tun, offload: fast };
                            state.on_udp(src, &data, &mut out_buf, &mut io);
                        }
                        Event::Roam { id, src } => state.on_roam(id, src),
                        Event::Fatal(m) => { io_err = Some(anyhow::anyhow!(m)); break; }
                    },
                    _ = tick.tick() => {
                        let mut io = NetIo { udp: &udp, tun: &tun, offload: fast };
                        state.on_timer(&mut out_buf, &mut io);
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
                        let iv = if state.any_connected() { 5 } else { 2 };
                        if last_hello.elapsed() >= Duration::from_secs(iv) {
                            last_hello = Instant::now();
                            let mut io = NetIo { udp: &udp, tun: &tun, offload: fast };
                            state.on_hello_tick(&mut io);
                        }
                        if last_local.elapsed() >= Duration::from_secs(60) {
                            last_local = Instant::now();
                            state.set_local_endpoints(crate::local_endpoints(port));
                        }
                    },
                    Some(a) = seed_rx.recv() => state.set_seed_addrs(a),
                    r = shutdown.changed() => {
                        if r.is_err() || *shutdown.borrow() { break; }
                    },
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
        match io_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
