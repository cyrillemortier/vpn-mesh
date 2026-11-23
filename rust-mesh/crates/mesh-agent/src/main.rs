//! CLI `mesh` : gestion du nœud et démon de données.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ipnet::Ipv4Net;
use mesh_dataplane::{Engine, Status};
use mesh_node::{AdmitOptions, InitOptions};

#[derive(Parser)]
#[command(name = "mesh", version, about = "VPN mesh WireGuard en espace utilisateur")]
struct Cli {
    /// Répertoire d'état (défaut : dépend de l'OS, ou RUST_MESH_DIR)
    #[arg(long, global = true)]
    state_dir: Option<PathBuf>,
    /// Journaux plus bavards (-v : debug, -vv : trace)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Crée un nouveau mesh (ce nœud devient l'autorité)
    Init {
        #[arg(long)]
        mesh_name: String,
        #[arg(long, default_value = "10.73.0.0/16")]
        cidr: Ipv4Net,
        /// Nom de ce nœud (défaut : nom d'hôte)
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value_t = 51820)]
        port: u16,
        /// Sous-réseau routé par ce nœud (répétable)
        #[arg(long = "route")]
        routes: Vec<Ipv4Net>,
    },
    /// Génère une demande d'adhésion (token rmjoin1.)
    Request {
        #[arg(long)]
        name: String,
        #[arg(long, default_value_t = 51820)]
        port: u16,
    },
    /// Admet un nœud (sur l'autorité) et produit le token rmadmit1.
    Admit {
        token: String,
        #[arg(long)]
        ip: Option<Ipv4Addr>,
        #[arg(long = "route")]
        routes: Vec<Ipv4Net>,
        #[arg(long = "seed")]
        seeds: Vec<String>,
        #[arg(long)]
        ttl_days: Option<u64>,
    },
    /// Applique un token d'admission
    Join { token: String },
    /// Démarre le démon (root/administrateur requis)
    Up,
    /// Affiche l'état du démon
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Affiche l'identité, l'IP et le mesh
    Show,
}

fn main() {
    let cli = Cli::parse();
    init_logging(cli.verbose);
    if let Err(e) = run(cli) {
        eprintln!("erreur : {e:#}");
        std::process::exit(1);
    }
}

fn init_logging(verbose: u8) {
    use tracing_subscriber::EnvFilter;
    let level = match verbose {
        0 => "info",
        1 => "debug",
        _ => "trace",
    };
    let filter = if std::env::var_os("RUST_LOG").is_some() {
        EnvFilter::from_default_env()
    } else {
        EnvFilter::new(level)
    };
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "node".to_string())
}

fn run(cli: Cli) -> Result<()> {
    let dir = cli.state_dir.unwrap_or_else(mesh_platform::default_state_dir);
    match cli.cmd {
        Cmd::Init { mesh_name, cidr, name, port, routes } => {
            let node_name = name.unwrap_or_else(hostname);
            let cert = mesh_node::init_mesh(&dir, &InitOptions { mesh_name: mesh_name.clone(), cidr, node_name, listen_port: port, routes })?;
            eprintln!("Mesh « {mesh_name} » créé dans {}", dir.display());
            eprintln!("Nœud : {} ({})", cert.name, cert.node_id);
            eprintln!("IP mesh : {}", cert.mesh_ip);
            eprintln!("Prochaine étape : `mesh up` (root), puis `mesh admit <token>` pour ajouter des nœuds.");
            Ok(())
        }
        Cmd::Request { name, port } => {
            let token = mesh_node::create_join_request(&dir, &name, port)?;
            eprintln!("Demande d'adhésion créée. Transmettez ce token à l'autorité (`mesh admit`) :");
            println!("{token}");
            Ok(())
        }
        Cmd::Admit { token, ip, routes, seeds, ttl_days } => {
            let (cert, bundle) = mesh_node::admit(&dir, &token, &AdmitOptions { ip, routes, roles: vec![], seeds, ttl_days })?;
            eprintln!("Nœud admis : {} ({}) -> {} (série {})", cert.name, cert.node_id.short(), cert.mesh_ip, cert.serial);
            eprintln!("Transmettez ce token au nœud (`mesh join`) :");
            println!("{bundle}");
            Ok(())
        }
        Cmd::Join { token } => {
            let cert = mesh_node::join(&dir, &token)?;
            eprintln!("Mesh rejoint : {} -> {}", cert.name, cert.mesh_ip);
            eprintln!("Lancez `mesh up` (root) pour démarrer le démon.");
            Ok(())
        }
        Cmd::Show => show(&dir),
        Cmd::Status { json } => status(&dir, json),
        Cmd::Up => up(dir),
    }
}

fn show(dir: &std::path::Path) -> Result<()> {
    let n = mesh_node::load(dir)?;
    let c = &n.cert_body;
    println!("Mesh      : {} ({})", n.mesh.name, n.mesh.mesh_id);
    println!("Espace    : {}", n.mesh.address_space);
    println!("Nœud      : {} ({})", n.config.name, n.config.node_id);
    println!("IP mesh   : {}", c.mesh_ip);
    println!("Rôles     : {}", c.roles.join(", "));
    if !c.routes.is_empty() {
        let r: Vec<String> = c.routes.iter().map(|r| r.to_string()).collect();
        println!("Routes    : {}", r.join(", "));
    }
    println!("Série     : {}", c.serial);
    match c.expires_at {
        Some(e) => println!("Expire    : epoch {e}"),
        None => println!("Expire    : jamais"),
    }
    println!("Identité  : {}", c.identity_key);
    println!("Clé WG    : {}", c.wg_key);
    println!("Port UDP  : {}", n.config.listen_port);
    println!("Autorité  : {}", if n.mesh.authority_key == c.identity_key { "oui" } else { "non" });
    if !n.config.seeds.is_empty() {
        println!("Seeds     : {}", n.config.seeds.join(", "));
    }
    Ok(())
}

fn human_bytes(b: u64) -> String {
    const U: [&str; 4] = ["o", "Kio", "Mio", "Gio"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} o") } else { format!("{v:.1} {}", U[i]) }
}

fn human_age(secs: u64) -> String {
    if secs < 60 {
        format!("il y a {secs}s")
    } else if secs < 3600 {
        format!("il y a {}m{}s", secs / 60, secs % 60)
    } else {
        format!("il y a {}h{}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn status(dir: &std::path::Path, json: bool) -> Result<()> {
    let path = mesh_node::status_file(dir);
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("lecture de {} (le démon `mesh up` tourne-t-il ?)", path.display()))?;
    if json {
        println!("{}", raw.trim_end());
        return Ok(());
    }
    let st: Status = serde_json::from_str(&raw).context("status.json invalide")?;
    let now = mesh_core::now_secs();
    let age = now.saturating_sub(st.updated_at);
    if age > 10 {
        eprintln!("attention : état vieux de {age}s (démon arrêté ?)");
    }
    println!("Mesh : {}", st.mesh_name);
    println!("Nœud : {} ({})", st.node_name, st.node_id.chars().take(8).collect::<String>());
    match st.mesh_ip {
        Some(ip) => println!("IP   : {ip}"),
        None => println!("IP   : -"),
    }
    println!("Port : {}", st.listen_port);
    if !st.observed_endpoints.is_empty() {
        let v: Vec<String> = st.observed_endpoints.iter().map(|e| e.to_string()).collect();
        println!("Vu par les pairs : {}", v.join(", "));
    }
    println!();
    if st.peers.is_empty() {
        println!("Aucun pair.");
        return Ok(());
    }
    println!("{:<16} {:<15} {:<22} {:<12} {:<16} {:>10} {:>10}", "PAIR", "IP MESH", "ENDPOINT", "ÉTAT", "HANDSHAKE", "RX", "TX");
    for p in &st.peers {
        let ip = p.mesh_ip.map(|i| i.to_string()).unwrap_or_else(|| "-".into());
        let ep = p.endpoint.map(|e| e.to_string()).unwrap_or_else(|| "-".into());
        let hs = p.last_handshake_secs.map(human_age).unwrap_or_else(|| "jamais".into());
        println!("{:<16} {:<15} {:<22} {:<12} {:<16} {:>10} {:>10}", p.name, ip, ep, p.state, hs, human_bytes(p.rx_bytes), human_bytes(p.tx_bytes));
    }
    Ok(())
}

fn up(dir: PathBuf) -> Result<()> {
    if !mesh_platform::is_privileged() {
        bail!("`mesh up` nécessite les droits root/administrateur (création de l'interface TUN)");
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(up_async(dir))
}

async fn wait_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn up_async(dir: PathBuf) -> Result<()> {
    let node = mesh_node::load(&dir)?;
    let cert = &node.cert_body;
    let name = node.config.interface.clone().or_else(mesh_platform::default_interface_name);
    let tun = mesh_platform::create_tun(&mesh_platform::TunParams {
        name,
        address: cert.mesh_ip,
        prefix_len: node.mesh.address_space.prefix_len(),
        mtu: node.config.mtu,
    })
    .context("création de l'interface TUN")?;
    let ifname = tun.name().context("nom de l'interface")?;
    let if_index = tun.if_index().unwrap_or(0);
    tracing::info!("interface {ifname} ({}), IP {}", node.config.mtu, cert.mesh_ip);

    let std_udp = mesh_platform::bind_udp(node.config.listen_port)
        .with_context(|| format!("ouverture du port UDP {}", node.config.listen_port))?;
    let udp = tokio::net::UdpSocket::from_std(std_udp)?;

    // Les gardes sont libérées à la sortie de cette fonction.
    let routes = Arc::new(mesh_platform::SystemRoutes::new(ifname.clone(), if_index));
    let _fwd = if cert.routes.is_empty() {
        None
    } else {
        Some(mesh_platform::enable_subnet_router(&ifname, node.mesh.address_space, &cert.routes)?)
    };

    let cfg = node.engine_config(Some(mesh_node::status_file(&dir)));
    let (status_tx, _status_rx) = tokio::sync::watch::channel(Status::default());
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        wait_signal().await;
        tracing::info!("arrêt demandé");
        let _ = stop_tx.send(true);
    });

    let res = Engine::run(cfg, tun, udp, routes.clone(), status_tx, stop_rx).await;
    drop(routes);
    res
}
