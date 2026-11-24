//! CLI `mesh` : gestion du nœud et démon de données.

use std::net::Ipv4Addr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ipnet::Ipv4Net;
use mesh_ipc::{Request, Response};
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
        /// Durée de vie en secondes (prioritaire sur --ttl-days)
        #[arg(long)]
        ttl_secs: Option<u64>,
    },
    /// Applique un token d'admission (hors ligne)
    Apply { token: String },
    /// Rejoint un mesh avec une invitation en ligne (via le démon)
    Join {
        /// Invitation `rminv1.…` (ou token `rmadmit1.…` : appliqué hors ligne)
        invite: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Quitte le mesh (oublie mesh.toml/cert.toml, garde les clés)
    Leave,
    /// Démarre le mesh (via le démon)
    Up,
    /// Arrête le mesh (via le démon)
    Down,
    /// Crée une invitation (autorité uniquement, via le démon)
    Invite {
        /// Durée de validité : 30m, 1h, 2d… (défaut : 1h ; 15m avec --qr)
        #[arg(long)]
        ttl: Option<String>,
        #[arg(long, default_value_t = 1)]
        uses: u32,
        #[arg(long = "route")]
        routes: Vec<Ipv4Net>,
        /// Rôle inscrit dans le certificat (répétable) ; `invite` donne le droit d'inviter un appareil
        #[arg(long = "role", alias = "roles")]
        roles: Vec<String>,
        /// Durée de vie des certificats émis (30d, 12h, 60s…), renouvelés automatiquement.
        /// Défaut : politique de l'autorité (`cert_ttl_secs` de node.toml), sinon sans expiration
        /// (30d recommandé).
        #[arg(long)]
        cert_ttl: Option<String>,
        /// Exiger l'authentification OIDC (défaut automatique : oui si le mesh a OIDC configuré)
        #[arg(long, conflicts_with = "no_oidc")]
        oidc: bool,
        /// Invitation sans authentification OIDC (même si le mesh en a une)
        #[arg(long)]
        no_oidc: bool,
        /// Crée un code d'enrôlement par le mesh (API de l'autorité, droit `invite` requis) et affiche le lien + un QR
        #[arg(long, conflicts_with_all = ["routes", "cert_ttl", "oidc", "no_oidc"])]
        qr: bool,
        /// Avec --qr : ajoute l'entrée du relais local (MESH_RELAY_ADDR) au lien : `lan=<ip:port>` dans le réseau interne,
        /// `pub=<IP publique>:<port>` hors réseau interne (Contrats v9)
        #[arg(long, requires = "qr")]
        lan: Option<String>,
        /// Avec --qr : le nœud admis reçoit le droit d'inviter (administrateurs seulement)
        #[arg(long, requires = "qr")]
        can_invite: bool,
        /// Avec --qr : note associée au code
        #[arg(long, requires = "qr")]
        note: Option<String>,
    },
    /// Configuration de l'authentification humaine OIDC / Keycloak (autorité, via le démon)
    Oidc {
        #[command(subcommand)]
        cmd: OidcCmd,
    },
    /// Révoque un nœud (autorité uniquement, via le démon)
    Revoke {
        /// node_id (complet ou préfixe d'au moins 4 caractères) ou nom du nœud
        target: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Liste les certificats émis par l'autorité (via le démon)
    Nodes {
        #[arg(long)]
        json: bool,
    },
    /// Exécute le démon au premier plan (systemd, container)
    Daemon,
    /// Affiche l'état du démon
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Affiche l'identité, l'IP et le mesh
    Show,
}

#[derive(Subcommand)]
enum OidcCmd {
    /// Définit l'émetteur OIDC (ex. https://sso.example.org/realms/homelab) et le client public
    Set {
        #[arg(long)]
        issuer: String,
        #[arg(long)]
        client_id: String,
        /// Groupe (claim `groups`) autorisé à s'enrôler (répétable) ; sans --group ni --email : tout utilisateur du realm
        #[arg(long = "group")]
        groups: Vec<String>,
        /// E-mail autorisé (répétable)
        #[arg(long = "email")]
        emails: Vec<String>,
    },
    /// Affiche la configuration OIDC
    Show,
    /// Supprime la configuration OIDC (les nouvelles invitations ne l'exigeront plus)
    Clear,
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

fn run(cli: Cli) -> Result<()> {
    let dir = cli
        .state_dir
        .or_else(|| std::env::var_os("MESH_STATE_DIR").filter(|s| !s.is_empty()).map(PathBuf::from))
        .unwrap_or_else(mesh_platform::default_state_dir);
    let ep = mesh_ipc::default_endpoint();
    match cli.cmd {
        Cmd::Init { mesh_name, cidr, name, port, routes } => {
            let node_name = name.unwrap_or_else(mesh_daemon::hostname);
            let cert = mesh_node::init_mesh(&dir, &InitOptions { mesh_name: mesh_name.clone(), cidr, node_name, listen_port: port, routes })?;
            eprintln!("Mesh « {mesh_name} » créé dans {}", dir.display());
            eprintln!("Nœud : {} ({})", cert.name, cert.node_id);
            eprintln!("IP mesh : {}", cert.mesh_ip);
            eprintln!("Prochaine étape : `mesh daemon` (root) puis `mesh up`, et `mesh invite` pour ajouter des nœuds.");
            Ok(())
        }
        Cmd::Request { name, port } => {
            let token = mesh_node::create_join_request(&dir, &name, port)?;
            eprintln!("Demande d'adhésion créée. Transmettez ce token à l'autorité (`mesh admit`) :");
            println!("{token}");
            Ok(())
        }
        Cmd::Admit { token, ip, routes, seeds, ttl_days, ttl_secs } => {
            let (cert, bundle) = mesh_node::admit(&dir, &token, &AdmitOptions { ip, routes, roles: vec![], seeds, ttl_days, ttl_secs, owner: None })?;
            eprintln!("Nœud admis : {} ({}) -> {} (série {})", cert.name, cert.node_id.short(), cert.mesh_ip, cert.serial);
            eprintln!("Transmettez ce token au nœud (`mesh join`) :");
            println!("{bundle}");
            Ok(())
        }
        Cmd::Apply { token } => {
            let cert = mesh_node::join(&dir, &token)?;
            eprintln!("Mesh rejoint : {} -> {}", cert.name, cert.mesh_ip);
            eprintln!("Lancez `mesh up` pour démarrer le mesh.");
            Ok(())
        }
        Cmd::Join { invite, name } => {
            if invite.trim().starts_with(mesh_core::ADMISSION_PREFIX) {
                let cert = mesh_node::join(&dir, &invite)?;
                eprintln!("Mesh rejoint : {} -> {}", cert.name, cert.mesh_ip);
                return Ok(());
            }
            let r = ipc(&ep, Request::Join { invite: invite.trim().to_string(), name })?;
            if let Some(p) = r.prompt {
                // Adhésion en attente de l'humain : le démon continue en arrière-plan.
                eprintln!("Authentification requise. Ouvrez dans un navigateur :");
                eprintln!("  {}", p.verification_uri_complete.as_deref().unwrap_or(&p.verification_uri));
                eprintln!("Code de l'appareil : {}  (valable {} s)", p.user_code, p.expires_in);
                eprintln!("En attente de l'authentification…");
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let st = ipc(&ep, Request::Status)?.status.context("réponse sans statut")?;
                    if st.state != "joining" {
                        if let Some(e) = st.error.filter(|_| st.state == "needs-join" || st.state == "error") {
                            bail!("{e}");
                        }
                        break;
                    }
                }
            }
            eprintln!("Mesh rejoint et démarré.");
            Ok(())
        }
        Cmd::Leave => {
            ipc(&ep, Request::Leave)?;
            eprintln!("Mesh quitté.");
            Ok(())
        }
        Cmd::Up => {
            ipc(&ep, Request::Up)?;
            eprintln!("Mesh démarré.");
            Ok(())
        }
        Cmd::Down => {
            ipc(&ep, Request::Down)?;
            eprintln!("Mesh arrêté.");
            Ok(())
        }
        Cmd::Invite { ttl, uses, qr: true, lan, can_invite, note, roles, .. } => {
            let ttl = ttl.unwrap_or_else(|| "15m".into());
            let can_invite = can_invite || roles.iter().any(|r| r == mesh_core::ROLE_INVITE);
            invite_qr(&ep, parse_ttl(&ttl)?, uses, note.unwrap_or_default(), can_invite, lan)
        }
        Cmd::Invite { ttl, uses, routes, roles, cert_ttl, oidc, no_oidc, .. } => {
            let ttl = ttl.unwrap_or_else(|| "1h".into());
            let ttl_secs = parse_ttl(&ttl)?;
            let cert_ttl_secs = cert_ttl.as_deref().map(parse_ttl).transpose()?;
            let r = ipc(&ep, Request::InviteCreate { ttl_secs, max_uses: uses, routes, roles, cert_ttl_secs, require_oidc: if oidc { Some(true) } else if no_oidc { Some(false) } else { None } })?;
            eprintln!("Invitation valable {ttl}, {uses} utilisation(s). Sur l'autre nœud : `mesh join <invitation>`");
            println!("{}", r.token.unwrap_or_default());
            Ok(())
        }
        Cmd::Oidc { cmd } => match cmd {
            OidcCmd::Set { issuer, client_id, groups, emails } => {
                ipc(&ep, Request::OidcSet { issuer, client_id, groups, emails })?;
                eprintln!("OIDC configuré : les prochaines invitations exigeront l'authentification (--no-oidc pour l'éviter).");
                Ok(())
            }
            OidcCmd::Show => {
                match ipc(&ep, Request::OidcShow)?.oidc {
                    None => println!("OIDC non configuré."),
                    Some(o) => {
                        println!("Émetteur  : {}", o.issuer);
                        println!("Client ID : {}", o.client_id);
                        println!("Groupes   : {}", if o.groups.is_empty() { "(tous)".into() } else { o.groups.join(", ") });
                        if !o.emails.is_empty() {
                            println!("E-mails   : {}", o.emails.join(", "));
                        }
                    }
                }
                Ok(())
            }
            OidcCmd::Clear => {
                ipc(&ep, Request::OidcClear)?;
                eprintln!("Configuration OIDC supprimée.");
                Ok(())
            }
        },
        Cmd::Revoke { target, reason } => {
            ipc(&ep, Request::Revoke { target: target.clone(), reason })?;
            eprintln!("Nœud « {target} » révoqué : la liste est diffusée aux pairs connectés.");
            Ok(())
        }
        Cmd::Nodes { json } => nodes(&ep, json),
        Cmd::Show => show(&dir),
        Cmd::Status { json } => status(&ep, json),
        Cmd::Daemon => daemon(dir, ep),
    }
}

/// `mesh invite --qr` : crée un code par l'API d'invitation de l'autorité (par le mesh ; en local si nous le sommes)
/// et affiche le lien `https://…/j/<code>#ak=…[&lan=…]` avec un QR en caractères Unicode.
fn invite_qr(ep: &str, ttl_secs: u64, uses: u32, note: String, can_invite: bool, lan: Option<String>) -> Result<()> {
    if let Some(l) = &lan {
        l.parse::<std::net::SocketAddrV4>().with_context(|| format!("--lan invalide : {l} (attendu ip:port)"))?;
    }
    let ds = ipc(ep, Request::Status)?.status.context("réponse sans statut")?;
    let st = ds.mesh.context("le mesh n'est pas démarré (`mesh up`) : l'API d'invitation passe par le mesh")?;
    let auth = st.authority_ip.context("autorité injoignable : IP mesh inconnue (pair non connecté ?)")?;
    let port: u16 = std::env::var("MESH_WEB_PORT").ok().and_then(|s| s.trim().parse().ok()).unwrap_or(8080);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .into();
    let mut resp = agent
        .post(&format!("http://{auth}:{port}/api/mesh/codes"))
        .header("X-Requested-With", "mesh-portal")
        .content_type("application/json")
        .send(serde_json::json!({ "ttl_secs": ttl_secs, "max_uses": uses, "note": note, "can_invite": can_invite }).to_string())
        .map_err(|e| anyhow::anyhow!("autorité injoignable ({auth}:{port}) : {e} — l'autorité est-elle en 0.2.1 ou plus ?"))?;
    let code = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if code != 200 {
        let msg = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| text.trim().to_string());
        bail!("l'autorité refuse (HTTP {code}){}", if msg.is_empty() { String::new() } else { format!(" : {msg}") });
    }
    let v: serde_json::Value = serde_json::from_str(&text).context("réponse illisible")?;
    let mut url = v["url"].as_str().context("réponse sans lien")?.to_string();
    if let Some(l) = &lan {
        // Contrats v9 : dans le réseau interne -> `lan=` ; hors réseau -> `pub=<IP publique>:<port du relais>`.
        let relay: std::net::SocketAddrV4 = l.parse().context("--lan invalide")?;
        let entries = mesh_node::link_entries(relay, st.internal_network, &st.observed_endpoints);
        if entries.is_empty() {
            eprintln!("Aucun endpoint public connu pour l'instant : le lien ne porte que l'adresse publique de l'autorité.");
        }
        url.push_str(&entries);
        if !entries.is_empty() && st.listen_port != 51820 {
            url.push_str(&format!("&sp={}", st.listen_port));
        }
    }
    let qr = qrcode::QrCode::new(url.as_bytes()).context("génération du QR")?;
    let art = qr.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build();
    eprintln!("Lien valable {} s, {uses} utilisation(s). Sur l'autre appareil : scanner le QR, ou `mesh join <lien>`", ttl_secs);
    eprintln!("{art}");
    println!("{url}");
    Ok(())
}

fn parse_ttl(s: &str) -> Result<u64> {
    let s = s.trim();
    let (num, mult) = match s.chars().last() {
        Some('s') => (&s[..s.len() - 1], 1),
        Some('m') => (&s[..s.len() - 1], 60),
        Some('h') => (&s[..s.len() - 1], 3600),
        Some('d') => (&s[..s.len() - 1], 86_400),
        _ => (s, 1),
    };
    let n: u64 = num.parse().with_context(|| format!("durée invalide : {s} (ex. 30m, 1h, 2d)"))?;
    Ok(n * mult)
}

/// Appel IPC ; une réponse `ok: false` devient une erreur.
fn ipc(endpoint: &str, req: Request) -> Result<Response> {
    let r = mesh_ipc::call_blocking(endpoint, &req)?;
    if !r.ok {
        bail!("{}", r.error.unwrap_or_else(|| "échec".into()));
    }
    Ok(r)
}

fn nodes(endpoint: &str, json: bool) -> Result<()> {
    let r = ipc(endpoint, Request::Nodes)?;
    let list = r.nodes.unwrap_or_default();
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }
    let now = mesh_core::now_secs();
    println!("{:<16} {:<15} {:<34} {:>6} {:<14} {:<16} ÉTAT", "NOM", "IP MESH", "NODE_ID", "SÉRIE", "EXPIRE", "PROPRIÉTAIRE");
    for n in &list {
        let exp = match n.expires_at {
            None => "jamais".to_string(),
            Some(e) if e <= now => "expiré".to_string(),
            Some(e) => format!("dans {}", human_span(e - now)),
        };
        println!("{:<16} {:<15} {:<34} {:>6} {:<14} {:<16} {}", n.name, n.mesh_ip, n.node_id, n.serial, exp, n.owner.as_deref().unwrap_or("-"), if n.revoked { "RÉVOQUÉ" } else { "actif" });
    }
    Ok(())
}

fn human_span(secs: u64) -> String {
    if secs < 120 {
        format!("{secs}s")
    } else if secs < 7200 {
        format!("{}m", secs / 60)
    } else if secs < 172_800 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}j", secs / 86_400)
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
    if let Some(o) = &c.owner {
        println!("Propriétaire : {o} (OIDC)");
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
    if let Some(r) = &n.revoked {
        println!("RÉVOQUÉ   : {}", if r.reason.is_empty() { "(motif non précisé)" } else { &r.reason });
    }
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

fn status(endpoint: &str, json: bool) -> Result<()> {
    let r = ipc(endpoint, Request::Status)?;
    let ds = r.status.context("réponse sans statut")?;
    if json {
        println!("{}", serde_json::to_string_pretty(&ds)?);
        return Ok(());
    }
    let label = match ds.state.as_str() {
        "needs-join" => "aucun mesh : `mesh join <invitation>`",
        "joining" if ds.pending_auth.is_some() => "en attente d'authentification",
        "joining" => "adhésion en cours",
        "stopped" => "arrêté (`mesh up`)",
        "starting" => "démarrage",
        "running" => "actif",
        "revoked" => "RÉVOQUÉ par l'autorité",
        _ => "erreur",
    };
    println!("Démon : {label}{}", if ds.is_authority { " [autorité]" } else { "" });
    if let Some(e) = &ds.error {
        println!("Erreur : {e}");
    }
    if let Some(p) = &ds.pending_auth {
        println!("Ouvrez : {}", p.verification_uri_complete.as_deref().unwrap_or(&p.verification_uri));
        println!("Code   : {}  (valable {} s)", p.user_code, p.expires_in);
    }
    let Some(st) = ds.mesh else { return Ok(()) };
    let now = mesh_core::now_secs();
    let age = now.saturating_sub(st.updated_at);
    if age > 10 {
        eprintln!("attention : état vieux de {age}s (démon arrêté ?)");
    }
    println!("Mesh : {}", st.mesh_name);
    if !st.mesh_uuid.is_empty() {
        println!("UUID : {}  (hôte public : {}.<domaine>)", st.mesh_uuid, st.mesh_uuid);
    }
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
        let ep = match (p.endpoint, p.path.as_str()) {
            (_, "relay") => "(relais)".to_string(),
            (Some(e), _) => e.to_string(),
            (None, _) => "-".to_string(),
        };
        let hs = p.last_handshake_secs.map(human_age).unwrap_or_else(|| "jamais".into());
        let state = if p.offline { "hors ligne" } else { p.state.as_str() };
        println!("{:<16} {:<15} {:<22} {:<12} {:<16} {:>10} {:>10}", p.name, ip, ep, state, hs, human_bytes(p.rx_bytes), human_bytes(p.tx_bytes));
    }
    Ok(())
}

fn daemon(dir: PathBuf, endpoint: String) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            wait_signal().await;
            tracing::info!("arrêt demandé");
            let _ = stop_tx.send(true);
        });
        mesh_daemon::run(
            mesh_daemon::DaemonOptions { state_dir: dir, endpoint, env: mesh_daemon::EnvConfig::from_env() },
            stop_rx,
        )
        .await
    })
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
