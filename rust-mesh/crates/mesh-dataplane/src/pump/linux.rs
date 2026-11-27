//! Chemin rapide Linux : voir `pump/mod.rs`.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

use boringtun::noise::{Tunn, TunnResult};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tracing::{debug, info};
use tun_rs::{AsyncDevice, GROTable, IDEAL_BATCH_SIZE, VIRTIO_NET_HDR_LEN};

use super::Event;
use super::batch::{RecvBatch, SendBatch, enable_gro, gso_supported, poll_fd};
use crate::routing::ip_allowed;
use crate::table::{DataTable, Publish, Reader};

const MAXB: usize = 256;
const POLL_MS: i32 = 200;
const OFF: usize = VIRTIO_NET_HDR_LEN;

pub struct Pump {
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl Pump {
    pub fn start(
        tun: Arc<AsyncDevice>,
        udp: Arc<UdpSocket>,
        publish: Arc<Publish>,
        ev: mpsc::Sender<Event>,
        dns: crate::dns::DnsTargets,
    ) -> io::Result<Pump> {
        let fd = udp.as_raw_fd();
        let no_gso = std::env::var_os("RUST_MESH_NO_GSO").is_some();
        let gro = !no_gso && enable_gro(fd);
        let gso = !no_gso && gso_supported(fd);
        let mtu = tun.mtu().unwrap_or(1500) as usize;
        let slot = (mtu + 128).next_multiple_of(64).max(2048);
        info!(gso, gro, mtu, "chemin rapide Linux (offload TUN, 2 threads de données)");
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::new();
        {
            let (tun, udp, stop, ev, publish) = (tun.clone(), udp.clone(), stop.clone(), ev.clone(), publish.clone());
            handles.push(
                std::thread::Builder::new()
                    .name("mesh-tx".into())
                    .spawn(move || tx_loop(&tun, &udp, publish, &ev, &stop, slot, gso, dns))?,
            );
        }
        {
            let stop = stop.clone();
            handles.push(
                std::thread::Builder::new()
                    .name("mesh-rx".into())
                    .spawn(move || rx_loop(&tun, &udp, publish, &ev, &stop, slot))?,
            );
        }
        Ok(Pump { stop, handles })
    }

    /// Arrête et attend les threads (≤ POLL_MS).
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for h in self.handles {
            let _ = h.join();
        }
    }
}

fn fatal(ev: &mpsc::Sender<Event>, msg: String) {
    let _ = ev.try_send(Event::Fatal(msg));
}

/// TUN → chiffrement → UDP.
#[allow(clippy::too_many_arguments)]
fn tx_loop(
    tun: &AsyncDevice,
    udp: &UdpSocket,
    publish: Arc<Publish>,
    ev: &mpsc::Sender<Event>,
    stop: &AtomicBool,
    slot: usize,
    gso: bool,
    dns: crate::dns::DnsTargets,
) {
    let sync = std::ops::Deref::deref(tun);
    let mut reader = Reader::new(publish);
    let tun_fd = tun.as_raw_fd();
    let udp_fd = udp.as_raw_fd();
    let mut orig = vec![0u8; VIRTIO_NET_HDR_LEN + 65535];
    let mut bufs = vec![vec![0u8; slot]; MAXB];
    let mut sizes = vec![0usize; MAXB];
    let mut sb = SendBatch::new(MAXB, slot, gso);
    sb.set_v6(udp.local_addr().is_ok_and(|a| a.is_ipv6()));
    while !stop.load(Ordering::Relaxed) {
        if !poll_fd(tun_fd, libc::POLLIN, POLL_MS) {
            continue;
        }
        // Drainer le TUN jusqu'à EAGAIN (sinon les ACK s'accumulent et la file TUN déborde).
        let mut n = 0;
        while n + 64 <= MAXB {
            match sync.recv_multiple(&mut orig, &mut bufs[n..], &mut sizes[n..], 0) {
                Ok(c) => n += c,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    if n == 0 {
                        fatal(ev, format!("lecture TUN : {e}"));
                        return;
                    }
                    break;
                }
            }
        }
        let table = reader.get();
        {
            let mut cur: Option<(usize, std::sync::MutexGuard<'_, Tunn>, Option<SocketAddr>)> = None;
            for i in 0..n {
                let pkt = &bufs[i][..sizes[i]];
                // IPv4 et IPv6 (Contrats v21) par le même chemin : seule la recherche de la destination diffère.
                let pi = match pkt.first().map(|b| b >> 4) {
                    Some(4) if pkt.len() >= 20 => {
                        let dst = Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]);
                        // DNS du mesh (Contrats v20) : transmis au thread de contrôle avant la table (la route par défaut d'une sortie l'avalerait).
                        if dns.v4 == Some(dst) && crate::dns::is_dns_packet(pkt, dst) {
                            let _ = ev.try_send(Event::Dns(pkt.to_vec()));
                            continue;
                        }
                        table.lookup_flow(dst, || crate::exit::flow_hash(pkt))
                    }
                    Some(6) if pkt.len() >= 40 => {
                        let d: [u8; 16] = pkt[24..40].try_into().expect("16 octets");
                        let dst = Ipv6Addr::from(d);
                        if dns.v6 == Some(dst) && crate::dns::is_dns_packet6(pkt, dst) {
                            let _ = ev.try_send(Event::Dns(pkt.to_vec()));
                            continue;
                        }
                        table.lookup6_flow(dst, || crate::exit::flow_hash(pkt))
                    }
                    _ => continue,
                };
                let Some(pi) = pi else { continue };
                if cur.as_ref().map(|c| c.0) != Some(pi) {
                    drop(cur.take());
                    let sh = &table.peers[pi].shared;
                    let ep = sh.endpoint();
                    cur = Some((pi, sh.tunn(), ep));
                }
                let Some((_, g, Some(ep))) = cur.as_mut() else { continue };
                let len = match g.encapsulate(pkt, sb.tail()) {
                    TunnResult::WriteToNetwork(d) => d.len(),
                    _ => continue,
                };
                table.peers[pi].shared.count_tx_pkt();
                sb.commit(len, *ep);
            }
        }
        if !sb.is_empty() {
            sb.flush(udp_fd);
        }
    }
}

/// UDP → déchiffrement → TUN. Ce qui n'est pas un paquet de données WG connu part au contrôle.
fn rx_loop(
    tun: &AsyncDevice,
    udp: &UdpSocket,
    publish: Arc<Publish>,
    ev: &mpsc::Sender<Event>,
    stop: &AtomicBool,
    slot: usize,
) {
    let mut reader = Reader::new(publish);
    let udp_fd = udp.as_raw_fd();
    // 16 messages x 64 Ko : un message GRO contient jusqu'à ~45 datagrammes.
    let mut rb = RecvBatch::new(16, 65536);
    let mut rx = Rx {
        tun,
        udp,
        udp_v6: udp.local_addr().is_ok_and(|a| a.is_ipv6()),
        ev,
        slot,
        outs: (0..IDEAL_BATCH_SIZE).map(|_| vec![0u8; OFF + slot]).collect(),
        k: 0,
        gro: GROTable::default(),
    };
    while !stop.load(Ordering::Relaxed) {
        if !poll_fd(udp_fd, libc::POLLIN, POLL_MS) {
            continue;
        }
        loop {
            match rb.recv(udp_fd) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break, // WouldBlock ou erreur ICMP différée : on repart sur poll
            }
            let table = reader.get();
            for mi in 0..rb.count() {
                let Some(src) = rb.src(mi) else { continue };
                rx.message(&table, src, rb.datagrams(mi));
            }
            rx.flush();
        }
    }
}

struct Rx<'a> {
    tun: &'a AsyncDevice,
    udp: &'a UdpSocket,
    udp_v6: bool,
    ev: &'a mpsc::Sender<Event>,
    slot: usize,
    outs: Vec<Vec<u8>>,
    k: usize,
    gro: GROTable,
}

impl Rx<'_> {
    fn flush(&mut self) {
        if self.k > 0 {
            if let Err(e) = std::ops::Deref::deref(self.tun).send_multiple(&mut self.gro, &mut self.outs[..self.k], OFF) {
                debug!(error = %e, "écriture TUN");
            }
            self.k = 0;
        }
    }

    /// Traite les datagrammes d'un même message (même source). Verrou du `Tunn` pris une fois par
    /// pair consécutif et relâché avant chaque écriture TUN.
    fn message<'d>(&mut self, table: &DataTable, src: SocketAddr, dgrams: impl Iterator<Item = &'d [u8]>) {
        let mut cur: Option<(usize, std::sync::MutexGuard<'_, Tunn>)> = None;
        let mut authed: Option<usize> = None;
        for d in dgrams {
            // Contrôle (Hello/Join) et messages WG non-données (handshake, cookie) : thread de contrôle.
            if mesh_proto::is_control(d) || d.len() < 32 || d[0] != 4 {
                let _ = self.ev.try_send(Event::Udp { src, data: d.to_vec() });
                continue;
            }
            let Some(pi) = table.by_index(u32::from_le_bytes([d[4], d[5], d[6], d[7]]) >> 8) else {
                continue; // index inconnu
            };
            if cur.as_ref().map(|c| c.0) != Some(pi) {
                drop(cur.take());
                cur = Some((pi, table.peers[pi].shared.tunn()));
            }
            let Some((_, g)) = cur.as_mut() else { continue };
            let kk = self.k;
            self.outs[kk].resize(OFF + self.slot, 0);
            match g.decapsulate(Some(src.ip()), d, &mut self.outs[kk][OFF..]) {
                TunnResult::WriteToTunnelV4(p, sip) => {
                    authed = Some(pi);
                    // Contrats v29/v30 : services protégés (SSH, écran) de ce nœud réservés aux pairs autorisés (paquet abandonné sinon).
                    if ip_allowed(&table.peers[pi].allowed, sip) && !table.service_denied(pi, p) {
                        let m = p.len();
                        table.peers[pi].shared.count_rx_pkt();
                        self.outs[kk].truncate(OFF + m);
                        self.k += 1;
                    }
                }
                TunnResult::WriteToTunnelV6(p, sip) => {
                    authed = Some(pi);
                    // Anti-usurpation IPv6 (Contrats v21/v36) : l'IPv6 déduite du certificat du pair, ou une source publique d'une sortie IPv6 active.
                    if table.ip6_allowed(pi, sip) && !table.service_denied(pi, p) {
                        let m = p.len();
                        table.peers[pi].shared.count_rx_pkt();
                        self.outs[kk].truncate(OFF + m);
                        self.k += 1;
                    }
                }
                TunnResult::Done => authed = Some(pi),
                TunnResult::WriteToNetwork(x) => {
                    authed = Some(pi);
                    let _ = self.udp.try_send_to(x, crate::to_wire(src, self.udp_v6));
                    while let TunnResult::WriteToNetwork(x) = g.decapsulate(None, &[], &mut self.outs[kk][OFF..]) {
                        let _ = self.udp.try_send_to(x, crate::to_wire(src, self.udp_v6));
                    }
                }
                TunnResult::Err(_) => {}
            }
            if self.k >= IDEAL_BATCH_SIZE {
                drop(cur.take());
                self.flush();
            }
        }
        drop(cur);
        if let Some(pi) = authed {
            let p = &table.peers[pi];
            if p.shared.rx_authed(src, Instant::now()) {
                let _ = self.ev.try_send(Event::Roam { id: p.id, src });
            }
        }
    }
}
