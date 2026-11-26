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
    /// Accorde un rôle à un nœud (autorité, via le démon) : `mesh grant <nœud> exit` autorise ce nœud à offrir une sortie
    /// Internet ; `mesh grant <nœud> authority` promeut un membre en votant du quorum (le leader l'ajoute dès qu'il est en ligne).
    /// Pris en compte au prochain renouvellement du certificat (`mesh renew` sur ce nœud pour le hâter).
    Grant {
        /// node_id (complet ou préfixe d'au moins 4 caractères) ou nom du nœud
        target: String,
        /// Rôle : `exit`, `dns`, `invite` ou `authority`
        role: String,
        /// Retire le rôle au lieu de l'accorder
        #[arg(long)]
        remove: bool,
    },
    /// Redemande tout de suite le certificat de ce nœud à l'autorité (prise en compte d'un rôle accordé)
    Renew,
    /// Sortie Internet : liste des nœuds de sortie, choix sur ce client, offre sur ce nœud
    Exit {
        #[command(subcommand)]
        cmd: ExitCmd,
    },
    /// DNS du mesh : résoudre `<nom-du-nœud>.<suffixe>` (par défaut `<mesh>.mesh`) depuis cet appareil
    Dns {
        #[command(subcommand)]
        cmd: DnsCmd,
    },
    /// Liste les certificats émis par l'autorité (via le démon)
    Nodes {
        #[arg(long)]
        json: bool,
    },
    /// Exécute le démon au premier plan (systemd, container)
    Daemon,
    /// Sonde de disponibilité (readinessProbe) : code 0 seulement si le démon est actif et, pour une réplique d'autorité Raft,
    /// leader ou votante ayant rattrapé le journal du leader ; sinon code 1 et la raison sur stderr
    Ready,
    /// Affiche l'état du démon
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Affiche l'identité, l'IP et le mesh
    Show {
        /// Nœud à décrire (nom ou préfixe du node_id, depuis le registre d'une réplique d'autorité) ; sans argument, ce nœud
        node: Option<String>,
    },
}

#[derive(Subcommand)]
enum DnsCmd {
    /// Active le DNS du mesh sur cet appareil (persisté, redémarre le moteur)
    On {
        /// Suffixe des noms (défaut : celui du mesh, sinon `<nom-du-mesh>.mesh`) ; `-` l'efface
        #[arg(long)]
        suffix: Option<String>,
    },
    /// Coupe le DNS du mesh sur cet appareil (persisté, redémarre le moteur)
    Off,
    /// Affiche l'état du DNS du mesh : activé, suffixe, adresse du résolveur, DNS partagés reçus et annoncés
    Status {
        #[arg(long)]
        json: bool,
    },
    /// DNS partagés que CE nœud annonce aux autres (rôle `dns` requis : `mesh grant <nœud> dns`) ; persistant, effectif au
    /// redémarrage du moteur (fait par la commande)
    Share {
        #[command(subcommand)]
        cmd: ShareCmd,
    },
    /// Utiliser (on) ou ignorer (off) les DNS partagés annoncés par les autres nœuds (persistant, redémarre le moteur)
    Shared {
        /// `on` ou `off`
        state: String,
    },
}

#[derive(Subcommand)]
enum ShareCmd {
    /// Annonce que les noms finissant par <domaine> se résolvent auprès de ces serveurs (joignables par le mesh : IP mesh de ce
    /// nœud ou IP d'une route qu'il annonce), ex. `mesh dns share add priv.mortier.live 192.168.60.200`
    Add {
        /// Domaine (`.` : DNS par défaut)
        domain: String,
        /// Serveurs DNS (adresses IPv4)
        #[arg(required = true, num_args = 1..)]
        servers: Vec<String>,
    },
    /// Retire l'annonce d'un domaine
    Rm { domain: String },
    /// Liste les DNS partagés configurés sur ce nœud et dit s'ils sont annoncés
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ExitCmd {
    /// Liste les nœuds de sortie du mesh (annonce valide d'un nœud ayant le rôle `exit`)
    List {
        #[arg(long)]
        json: bool,
    },
    /// Fait passer tout le trafic de cet appareil par un nœud de sortie (à chaud, persisté)
    Use {
        /// nom(s) séparés par des virgules (ou node_id / préfixe de 4 caractères au moins) de `mesh exit list` ;
        /// `auto` : toutes les sorties, la plus rapide est élue ; `all` : toutes les sorties (mode inchangé). Retenu par NOM.
        target: String,
        /// Bloque l'Internet si la sortie est injoignable (au lieu de repasser en direct)
        #[arg(long, conflicts_with = "no_kill_switch")]
        kill_switch: bool,
        #[arg(long)]
        no_kill_switch: bool,
        /// Les réseaux locaux restent hors du tunnel (défaut : oui)
        #[arg(long, conflicts_with = "no_lan")]
        lan: bool,
        /// Le réseau local passe aussi par la sortie (Android seulement ; sans effet sous Linux)
        #[arg(long)]
        no_lan: bool,
    },
    /// Mode de choix entre plusieurs sorties : `fixe` (la première), `auto` (la plus rapide, avec hystérésis), `repartition` (par flux)
    Mode {
        /// `fixe`, `auto` ou `repartition`
        mode: String,
    },
    /// Sortie(s) choisie(s), mode, sortie élue et RTT de chacune
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Retire la sortie : le trafic repasse en direct
    Off,
    /// Options de la sortie choisie : kill switch, accès au réseau local
    Set {
        #[arg(long)]
        kill_switch: Option<bool>,
        #[arg(long)]
        allow_lan: Option<bool>,
    },
    /// Offre (on) ou retire (off) une sortie Internet sur CE nœud (Linux ; rôle `exit` accordé par l'autorité requis)
    Offer {
        /// `on` ou `off`
        state: String,
        /// Résolveur DNS annoncé aux clients (vide : aucun)
        #[arg(long)]
        dns: Option<String>,
    },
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
            let (cert, bundle) = mesh_node::admit(&dir, &token, &AdmitOptions { ip, routes, roles: vec![], seeds, ttl_days, ttl_secs, owner: None, replace_name: None })?;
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
        Cmd::Grant { target, role, remove } => {
            let r = ipc(&ep, Request::Grant { target: target.clone(), role: role.clone(), remove })?;
            let roles = r.nodes.and_then(|n| n.into_iter().next()).map(|n| n.roles.join(", ")).unwrap_or_default();
            eprintln!("Rôle « {role} » {} pour « {target} » (rôles : {roles}).", if remove { "retiré" } else { "accordé" });
            eprintln!("Effectif au prochain renouvellement du certificat : `mesh renew` sur ce nœud pour le hâter.");
            Ok(())
        }
        Cmd::Renew => {
            ipc(&ep, Request::Renew)?;
            eprintln!("Renouvellement demandé (suivre les journaux du démon ; `mesh show` affiche les rôles).");
            Ok(())
        }
        Cmd::Exit { cmd } => exit_cmd(&ep, cmd),
        Cmd::Dns { cmd } => dns_cmd(&ep, cmd),
        Cmd::Nodes { json } => nodes(&ep, json),
        Cmd::Show { node: None } => show(&dir),
        Cmd::Show { node: Some(t) } => show_node(&dir, &t),
        Cmd::Status { json } => status(&ep, json),
        Cmd::Ready => ready(&ep),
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

fn dns_cmd(ep: &str, cmd: DnsCmd) -> Result<()> {
    match cmd {
        DnsCmd::On { suffix } => {
            let suffix = suffix.map(|s| if s.trim() == "-" { String::new() } else { s });
            ipc(ep, Request::Dns { on: true, suffix })?;
            eprintln!("DNS du mesh activé sur cet appareil (`mesh dns status` pour le suffixe).");
            Ok(())
        }
        DnsCmd::Off => {
            ipc(ep, Request::Dns { on: false, suffix: None })?;
            eprintln!("DNS du mesh coupé sur cet appareil.");
            Ok(())
        }
        DnsCmd::Status { json } => {
            let st = ipc(ep, Request::Status)?.status.context("réponse sans statut")?.mesh.context("le mesh n'est pas démarré (`mesh up`)")?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "dns_enabled": st.dns_enabled, "dns_suffix": st.dns_suffix, "dns_ip": st.dns_ip,
                        "dns_use_shared": st.dns_use_shared, "dns_shared": st.dns_shared, "dns_share_own": st.dns_share_own,
                    }))?
                );
            } else {
                print!("{}", format_dns_status(&st));
            }
            Ok(())
        }
        DnsCmd::Share { cmd } => match cmd {
            ShareCmd::Add { domain, servers } => {
                ipc(ep, Request::DnsShare { op: "add".into(), domain: Some(domain.clone()), servers })?;
                eprintln!("DNS partagé « {domain} » enregistré, moteur redémarré. Il n'est annoncé que si ce nœud a le rôle `dns` (`mesh grant <nœud> dns`, puis `mesh renew`)");
                eprintln!("et si chaque serveur est joignable par le mesh à travers ce nœud (`mesh dns share list` dit ce qui est annoncé).");
                Ok(())
            }
            ShareCmd::Rm { domain } => {
                ipc(ep, Request::DnsShare { op: "rm".into(), domain: Some(domain.clone()), servers: Vec::new() })?;
                eprintln!("DNS partagé « {domain} » retiré.");
                Ok(())
            }
            ShareCmd::List { json } => {
                let st = ipc(ep, Request::Status)?.status.context("réponse sans statut")?.mesh.context("le mesh n'est pas démarré (`mesh up`)")?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "configured": st.dns_share_cfg, "announced": st.dns_share_own }))?);
                } else {
                    print!("{}", format_share_list(&st));
                }
                Ok(())
            }
        },
        DnsCmd::Shared { state } => {
            let on = match state.as_str() {
                "on" => true,
                "off" => false,
                other => bail!("attendu `on` ou `off`, pas « {other} »"),
            };
            ipc(ep, Request::DnsShare { op: if on { "use-on" } else { "use-off" }.into(), domain: None, servers: Vec::new() })?;
            eprintln!("DNS partagés du mesh {} sur cet appareil.", if on { "utilisés" } else { "ignorés" });
            Ok(())
        }
    }
}

fn servers_text(s: &[std::net::IpAddr]) -> String {
    s.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

/// Texte de `mesh dns status`.
fn format_dns_status(st: &mesh_dataplane::Status) -> String {
    let mut out = match (st.dns_enabled, st.dns_ip) {
        (true, Some(ip)) => format!("DNS du mesh : activé\nSuffixe      : {}\nRésolveur    : {ip}\nExemple      : ping {}.{}\n", st.dns_suffix, st.node_name.to_lowercase(), st.dns_suffix),
        _ => "DNS du mesh : désactivé (`mesh dns on` ; ou coupé pour tout le mesh par l'autorité : MESH_DNS=off)\n".to_string(),
    };
    out.push_str(&format!("DNS partagés des autres nœuds : {}\n", if st.dns_use_shared { "utilisés (`mesh dns shared off` pour les ignorer)" } else { "ignorés (`mesh dns shared on`)" }));
    if st.dns_shared.is_empty() {
        out.push_str("  Aucun DNS partagé reçu (un nœud avec le rôle `dns` en annonce : `mesh dns share add`).\n");
    }
    for d in &st.dns_shared {
        out.push_str(&format!("  {} -> {} ({}) : {}\n", d.domain, d.node, servers_text(&d.servers), if d.used { "utilisé" } else { "non utilisé" }));
    }
    if !st.dns_share_cfg.is_empty() {
        out.push_str("DNS partagés annoncés par ce nœud :\n");
        out.push_str(&format_share_list(st));
    }
    out
}

/// Texte de `mesh dns share list` : ce qui est configuré et si le moteur l'annonce.
fn format_share_list(st: &mesh_dataplane::Status) -> String {
    if st.dns_share_cfg.is_empty() {
        return "Aucun DNS partagé configuré sur ce nœud (`mesh dns share add <domaine> <serveur>…`).\n".to_string();
    }
    let mut out = String::new();
    for r in &st.dns_share_cfg {
        let state = match st.dns_share_own.iter().find(|a| a.domain == r.domain) {
            Some(a) if a.servers == r.servers => "annoncé".to_string(),
            Some(a) => format!("annoncé en partie ({})", servers_text(&a.servers)),
            None => "NON annoncé (rôle `dns` manquant ou serveur injoignable par ce nœud : voir les journaux)".to_string(),
        };
        out.push_str(&format!("  {} -> {} : {state}\n", r.domain, servers_text(&r.servers)));
    }
    out
}

fn exit_cmd(ep: &str, cmd: ExitCmd) -> Result<()> {
    match cmd {
        ExitCmd::List { json } => {
            let st = ipc(ep, Request::Status)?.status.context("réponse sans statut")?.mesh.context("le mesh n'est pas démarré (`mesh up`)")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "exit_nodes": st.exit_nodes, "exit_selected": st.exit_selected }))?);
                return Ok(());
            }
            print!("{}", format_exit_list(&st));
            Ok(())
        }
        ExitCmd::Use { target, kill_switch, no_kill_switch, lan, no_lan } => {
            let opts = (kill_switch || no_kill_switch, lan || no_lan);
            ipc(ep, Request::ExitUse { target: target.clone() })?;
            if opts.0 || opts.1 {
                ipc(ep, Request::ExitOptions { kill_switch: opts.0.then_some(kill_switch), allow_lan: opts.1.then_some(lan) })?;
            }
            eprintln!("Tout le trafic de cet appareil passe désormais par « {target} » (`mesh exit status` pour le détail, `mesh exit off` pour revenir en direct).");
            eprintln!("Attention : ce nœud voit votre trafic Internet en clair.");
            Ok(())
        }
        ExitCmd::Mode { mode } => {
            ipc(ep, Request::ExitMode { mode: mode.clone() })?;
            eprintln!("Mode de sortie : {mode}.");
            Ok(())
        }
        ExitCmd::Status { json } => {
            let st = ipc(ep, Request::Status)?.status.context("réponse sans statut")?.mesh.context("le mesh n'est pas démarré (`mesh up`)")?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "exit_mode": st.exit_mode, "exit_set": st.exit_set, "exit_all": st.exit_all, "exit_elected": st.exit_elected,
                        "exit_selected": st.exit_selected, "exit_route_on": st.exit_route_on, "exit_nodes": st.exit_nodes,
                    }))?
                );
                return Ok(());
            }
            print!("{}", format_exit_status(&st));
            Ok(())
        }
        ExitCmd::Off => {
            ipc(ep, Request::ExitOff)?;
            eprintln!("Sortie retirée : le trafic repasse en direct.");
            Ok(())
        }
        ExitCmd::Set { kill_switch, allow_lan } => {
            ipc(ep, Request::ExitOptions { kill_switch, allow_lan })?;
            Ok(())
        }
        ExitCmd::Offer { state, dns } => {
            let on = match state.as_str() {
                "on" => true,
                "off" => false,
                s => bail!("`on` ou `off` attendu, pas « {s} »"),
            };
            ipc(ep, Request::ExitOffer { on, dns })?;
            eprintln!("{}", if on { "Ce nœud offre une sortie Internet (NAT + ip_forward, annonce dans le Hello)." } else { "Ce nœud n'offre plus de sortie Internet." });
            Ok(())
        }
    }
}

/// Texte de `mesh exit status` (Contrats v26) : choix, mode, sortie élue, RTT de chacune.
fn format_exit_status(st: &mesh_dataplane::Status) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let mode = if st.exit_mode.is_empty() { "fixe" } else { st.exit_mode.as_str() };
    let choix = if st.exit_all {
        "toutes les sorties".to_string()
    } else if !st.exit_set.is_empty() {
        st.exit_set.join(", ")
    } else if st.exit_selected.is_some() {
        "une sortie choisie par identifiant (ancien choix)".to_string()
    } else {
        "aucune".to_string()
    };
    let _ = writeln!(out, "Choix : {choix}\nMode : {mode}");
    let elue = st.exit_nodes.iter().find(|n| n.elected).map(|n| n.name.as_str());
    match (mode, elue) {
        ("repartition", _) => {
            let v: Vec<&str> = st.exit_nodes.iter().filter(|n| n.elected).map(|n| n.name.as_str()).collect();
            let _ = writeln!(out, "Répartition sur : {}", if v.is_empty() { "-".to_string() } else { v.join(", ") });
        }
        (_, Some(n)) => {
            let _ = writeln!(out, "Sortie élue : {n}");
        }
        _ => {
            let _ = writeln!(out, "Sortie élue : aucune");
        }
    }
    let _ = writeln!(out, "Route par défaut : {}", if st.exit_route_on { "par le tunnel" } else { "directe" });
    if !st.exit_nodes.is_empty() {
        let _ = writeln!(out, "\n  {:<16} {:<11} {:>8}", "NOM", "ÉTAT", "RTT");
        for n in &st.exit_nodes {
            let rtt = n.rtt_ms.map(|r| format!("{r} ms")).unwrap_or_else(|| "-".into());
            let _ = writeln!(out, "{} {:<16} {:<11} {:>8}", if n.elected { "*" } else { " " }, n.name, if n.online { "en ligne" } else { "hors ligne" }, rtt);
        }
    }
    out
}

/// Tableau de `mesh exit list` : `*` devant la sortie choisie.
fn format_exit_list(st: &mesh_dataplane::Status) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if st.exit_nodes.is_empty() {
        out.push_str("Aucun nœud de sortie dans ce mesh (rôle `exit` accordé par l'autorité : `mesh grant <nœud> exit`, offre : `mesh exit offer on`).\n");
        return out;
    }
    let _ = writeln!(out, "  {:<16} {:<15} {:<11} {:<9} {:>8} {:<16} DNS", "NOM", "IP MESH", "ÉTAT", "CHEMIN", "RTT", "HANDSHAKE");
    for n in &st.exit_nodes {
        let ip = n.mesh_ip.map(|i| i.to_string()).unwrap_or_else(|| "-".into());
        let path = match n.path.as_str() {
            "relay" => "relais",
            "lan" => "direct",
            "internet" => "direct",
            _ => "-",
        };
        let rtt = n.rtt_ms.map(|r| format!("{r} ms")).unwrap_or_else(|| "-".into());
        let hs = n.last_handshake_secs.map(human_age).unwrap_or_else(|| "jamais".into());
        let dns = n.dns.map(|d| d.to_string()).unwrap_or_else(|| "-".into());
        let _ = writeln!(out, "{} {:<16} {:<15} {:<11} {:<9} {:>8} {:<16} {dns}", if n.selected { "*" } else { " " }, n.name, ip, if n.online { "en ligne" } else { "hors ligne" }, path, rtt, hs);
    }
    if st.exit_selected.is_some() {
        let _ = writeln!(out, "\nSortie active : {} ; kill switch : {} ; réseau local : {}", if st.exit_route_on { "oui" } else { "non (repli direct)" }, if st.exit_kill_switch { "oui" } else { "non" }, if st.exit_allow_lan { "hors tunnel" } else { "dans le tunnel" });
    }
    out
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

/// `mesh show <nœud>` : enregistrement d'un nœud dans le registre de cette réplique d'autorité (nom ou préfixe du node_id).
fn show_node(dir: &std::path::Path, target: &str) -> Result<()> {
    let own = mesh_node::load(dir)?;
    if own.config.name == target || (target.len() >= 4 && own.config.node_id.to_string().starts_with(&target.to_ascii_lowercase())) {
        return show(dir);
    }
    let nodes = mesh_node::list_nodes(dir).map_err(|e| anyhow::anyhow!("registre indisponible (réservé aux répliques d'autorité) : {e:#}"))?;
    let lower = target.to_ascii_lowercase();
    let hits: Vec<_> = nodes.iter().filter(|n| n.name == target || (lower.len() >= 4 && n.node_id.to_string().starts_with(&lower))).collect();
    let n = match hits.as_slice() {
        [n] => n,
        [] => anyhow::bail!("nœud inconnu : {target}"),
        _ => anyhow::bail!("{target} est ambigu ({} nœuds) : utilisez le node_id complet", hits.len()),
    };
    println!("Nœud      : {} ({})", n.name, n.node_id);
    println!("IP mesh   : {}", n.mesh_ip);
    println!("Rôles     : {}", n.roles.join(", "));
    if let Some(o) = &n.owner {
        println!("Propriétaire : {o} (OIDC)");
    }
    println!("Série     : {}", n.serial);
    match n.expires_at {
        Some(e) => println!("Expire    : epoch {e}"),
        None => println!("Expire    : jamais"),
    }
    if n.revoked {
        println!("RÉVOQUÉ");
    }
    Ok(())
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

/// `mesh ready` : code 0 si prêt, 1 sinon (raison sur stderr).
fn ready(endpoint: &str) -> Result<()> {
    let ds = ipc(endpoint, Request::Status)?.status.context("réponse sans statut")?;
    match ds.readiness() {
        Ok(()) => Ok(()),
        Err(why) => {
            eprintln!("pas prêt : {why}");
            std::process::exit(1);
        }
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
        "recovery" => "QUORUM PERDU : récupération nécessaire (aucun nouveau mesh fondé)",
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
    print!("{}", format_ip_lines(&st));
    println!("Port : {}", st.listen_port);
    println!("Contexte du mesh : v{} (liste de révocation v{})", st.ctx_version, st.crl_version);
    if let Some(sel) = st.exit_nodes.iter().find(|n| n.elected).or_else(|| st.exit_nodes.iter().find(|n| n.selected)) {
        let m = match st.exit_mode.as_str() {
            "auto" => " (auto)",
            "repartition" => " (répartition)",
            _ => "",
        };
        println!("Sortie : {}{m}{}", sel.name, if st.exit_route_on { "" } else { " (injoignable : trafic direct)" });
    } else if st.exit_selected.is_some() {
        println!("Sortie : choisie mais inconnue (hors ligne ?)");
    }
    if st.exit_offering {
        println!("Offre une sortie Internet");
    }
    if st.dns_enabled {
        println!("DNS  : <nom>.{} via {}", st.dns_suffix, st.dns_ip.map(|i| i.to_string()).unwrap_or_default());
    }
    if !st.observed_endpoints.is_empty() {
        let v: Vec<String> = st.observed_endpoints.iter().map(|e| e.to_string()).collect();
        println!("Vu par les pairs : {}", v.join(", "));
    }
    print!("{}", format_nat_lines(&st));
    println!();
    if st.peers.is_empty() {
        println!("Aucun pair.");
        return Ok(());
    }
    println!("{:<16} {:<15} {:<22} {:<12} {:<16} {:>10} {:>10}  IPV6", "PAIR", "IP MESH", "ENDPOINT", "ÉTAT", "HANDSHAKE", "RX", "TX");
    for p in &st.peers {
        let ip = p.mesh_ip.map(|i| i.to_string()).unwrap_or_else(|| "-".into());
        let ep = match (p.endpoint, p.path.as_str()) {
            (_, "relay") => "(relais)".to_string(),
            (Some(e), _) => e.to_string(),
            (None, _) => "-".to_string(),
        };
        let hs = p.last_handshake_secs.map(human_age).unwrap_or_else(|| "jamais".into());
        let state = if p.offline { "hors ligne" } else { p.state.as_str() };
        let ip6 = p.mesh_ip6.map(|i| i.to_string()).unwrap_or_else(|| "-".into());
        println!("{:<16} {:<15} {:<22} {:<12} {:<16} {:>10} {:>10}  {}", p.name, ip, ep, state, hs, human_bytes(p.rx_bytes), human_bytes(p.tx_bytes), ip6);
    }
    Ok(())
}

/// Lignes `NAT` et `Public` de `mesh status` (Contrats v22) : type de NAT IPv4 et endpoints publics (IPv4 vues par les
/// pairs, IPv6 globales) ; vide si rien n'est connu.
fn format_nat_lines(st: &mesh_dataplane::Status) -> String {
    let mut t = format!("NAT  : {}\n", st.nat_type.label());
    if !st.public_endpoints.is_empty() {
        let v: Vec<String> = st.public_endpoints.iter().map(|e| e.to_string()).collect();
        t.push_str(&format!("Public : {}\n", v.join(", ")));
    }
    t
}

/// Lignes `IP` et `IPv6` de `mesh status` (Contrats v21) ; la ligne IPv6 n'apparaît que si l'IPv6 est actif.
fn format_ip_lines(st: &mesh_dataplane::Status) -> String {
    let mut t = match st.mesh_ip {
        Some(ip) => format!("IP   : {ip}\n"),
        None => "IP   : -\n".to_string(),
    };
    if let Some(ip6) = st.mesh_ip6 {
        t.push_str(&format!("IPv6 : {ip6}\n"));
    }
    t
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liste_des_sorties() {
        let mut st = mesh_dataplane::Status::default();
        assert!(format_exit_list(&st).contains("Aucun nœud de sortie"));
        st.exit_nodes = vec![
            mesh_dataplane::ExitNodeStatus {
                node_id: "ab".repeat(16),
                name: "paris".into(),
                mesh_ip: Some("10.73.0.4".parse().unwrap()),
                online: true,
                path: "relay".into(),
                rtt_ms: Some(42),
                last_handshake_secs: Some(3),
                dns: Some("1.1.1.1".parse().unwrap()),
                selected: true,
                ..Default::default()
            },
            mesh_dataplane::ExitNodeStatus { node_id: "cd".repeat(16), name: "tokyo".into(), ..Default::default() },
        ];
        st.exit_selected = Some("ab".repeat(16));
        let t = format_exit_list(&st);
        let l: Vec<&str> = t.lines().collect();
        assert!(l[1].starts_with("* paris") && l[1].contains("en ligne") && l[1].contains("relais") && l[1].contains("42 ms") && l[1].contains("1.1.1.1"), "{t}");
        assert!(l[2].starts_with("  tokyo") && l[2].contains("hors ligne"), "{t}");
    }

    #[test]
    fn statut_des_sorties_multiples() {
        let mut st = mesh_dataplane::Status { exit_mode: "auto".into(), exit_all: true, exit_route_on: true, ..Default::default() };
        st.exit_nodes = vec![
            mesh_dataplane::ExitNodeStatus { name: "rust-mesh-0".into(), online: true, rtt_ms: Some(12), selected: true, elected: true, ..Default::default() },
            mesh_dataplane::ExitNodeStatus { name: "tokyo".into(), online: true, rtt_ms: Some(180), selected: true, ..Default::default() },
        ];
        let t = format_exit_status(&st);
        assert!(t.contains("Choix : toutes les sorties") && t.contains("Mode : auto") && t.contains("Sortie élue : rust-mesh-0"), "{t}");
        assert!(t.contains("* rust-mesh-0") && t.contains("12 ms") && t.contains("180 ms"), "{t}");
        st.exit_mode = "repartition".into();
        assert!(format_exit_status(&st).contains("Répartition sur : rust-mesh-0"));
    }

    #[test]
    fn statut_ipv6() {
        let mut st = mesh_dataplane::Status { mesh_ip: Some("10.73.0.5".parse().unwrap()), ..Default::default() };
        assert_eq!(format_ip_lines(&st), "IP   : 10.73.0.5\n", "IPv6 coupé : pas de ligne IPv6");
        st.mesh_ip6 = Some("fd12:3456:789a::a49:5".parse().unwrap());
        assert_eq!(format_ip_lines(&st), "IP   : 10.73.0.5\nIPv6 : fd12:3456:789a::a49:5\n");
        // Contrats v22 : NAT et endpoints publics
        assert_eq!(format_nat_lines(&st), "NAT  : inconnu\n");
        st.nat_type = mesh_dataplane::nat::NatKind::Dependant;
        st.public_endpoints = vec!["51.15.0.1:40000".parse().unwrap(), "[2a01:e0a::7]:51820".parse().unwrap()];
        assert_eq!(format_nat_lines(&st), "NAT  : dépendant (symétrique)\nPublic : 51.15.0.1:40000, [2a01:e0a::7]:51820\n");
    }

    #[test]
    fn statut_dns() {
        let mut st = mesh_dataplane::Status { node_name: "Latitude7330".into(), ..Default::default() };
        assert!(format_dns_status(&st).contains("désactivé"));
        st.dns_enabled = true;
        st.dns_suffix = "homelab.mesh".into();
        st.dns_ip = Some("10.73.255.254".parse().unwrap());
        let t = format_dns_status(&st);
        assert!(t.contains("10.73.255.254") && t.contains("ping latitude7330.homelab.mesh"));
    }

    #[test]
    fn statut_dns_partages() {
        let mut st = mesh_dataplane::Status { node_name: "Pod".into(), dns_use_shared: true, ..Default::default() };
        assert!(format_dns_status(&st).contains("Aucun DNS partagé reçu"));
        st.dns_shared = vec![
            mesh_dataplane::SharedDnsStatus { domain: "priv.mortier.live".into(), node_id: "ab".into(), node: "rust-mesh-0".into(), servers: vec!["192.168.60.200".parse().unwrap()], used: true },
            mesh_dataplane::SharedDnsStatus { domain: "priv.mortier.live".into(), node_id: "cd".into(), node: "rust-mesh-1".into(), servers: vec!["10.73.0.3".parse().unwrap()], used: false },
        ];
        let t = format_dns_status(&st);
        assert!(t.contains("priv.mortier.live -> rust-mesh-0 (192.168.60.200) : utilisé"), "{t}");
        assert!(t.contains("rust-mesh-1 (10.73.0.3) : non utilisé"), "{t}");
        // annonce locale : configurée mais pas annoncée (rôle manquant)
        let r = mesh_core::dns::parse_dns_route("lab.home=10.0.0.1").unwrap();
        st.dns_share_cfg = vec![r.clone()];
        let t = format_share_list(&st);
        assert!(t.contains("NON annoncé"), "{t}");
        st.dns_share_own = vec![r];
        assert!(format_share_list(&st).contains("lab.home -> 10.0.0.1 : annoncé"));
        st.dns_use_shared = false;
        assert!(format_dns_status(&st).contains("ignorés"));
    }
}

