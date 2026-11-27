//! Console d'administration du mesh, réservée au réseau local (Contrats v17).
//!
//! Servie par chaque réplique d'autorité sur `MESH_CONSOLE_ADDR` (l'IP du POD, jamais l'IP mesh : un pair du mesh,
//! même en 4G, ne la joint pas). Publiée par Traefik sur le seul nom interne (`*.priv.mortier.live`, résolu par le DNS de
//! la maison, jamais par le tunnel Cloudflare). Pas de compte : l'accès au réseau local fait foi, comme pour les autres
//! consoles internes du homelab. Défenses en profondeur : refus d'une requête portant `Cf-Connecting-Ip` (venue du tunnel)
//! ou d'une source dans le CIDR du mesh ; écritures avec l'en-tête anti-CSRF `X-Requested-With: mesh-console`.
//!
//! - `GET /` : page (carte, nœuds, sorties, invitations) ;
//! - `GET /api/console/overview` : mesh, statut de la réplique (pairs, topologie, sorties), registre des nœuds, codes ;
//! - `POST /api/console/codes`, `DELETE /api/console/codes/{id}` : invitations (QR et lien) ;
//! - `POST /api/console/nodes/{node}/role` (`{role, grant}`) : `invite` ou `exit` ;
//! - `POST /api/console/nodes/{node}/revoke` (`{reason}`) ;
//! - `/api/console/login/…` : connexion OIDC d'un administrateur pour les étapes sensibles, si exigée (Contrats v34) ;
//! - `/api/console/federation…` : accords de fédération (offre, lien collé, accords, révocation ; Contrats v32).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;
use tracing::{info, warn};

use crate::codes::CodeError;
use crate::portal::{PortalState, code_json, generic_error, json_resp, now};
use crate::relay::LocalPortal;

/// Durée d'une invitation créée par la console : 1 minute à 7 jours.
const MIN_TTL: u64 = 60;
const MAX_TTL: u64 = 604_800;
/// Propriétaire inscrit sur les codes créés par la console.
const OWNER: &str = "console";
/// Rôles modifiables depuis la console (`authority` reste en ligne de commande).
const ROLES: [&str; 3] = ["invite", "exit", "dns"];

#[derive(Clone)]
struct ConsoleState {
    portal: LocalPortal,
}

fn refuse(code: StatusCode, msg: &str) -> Response {
    json_resp(code, json!({ "error": msg }))
}

/// Contrôle commun : pas de requête venue du tunnel, pas de source dans le mesh ; écriture = en-tête anti-CSRF.
fn guard(st: &ConsoleState, peer: SocketAddr, h: &HeaderMap, write: bool) -> Result<Arc<PortalState>, Response> {
    if h.contains_key("cf-connecting-ip") {
        return Err(refuse(StatusCode::FORBIDDEN, "console réservée au réseau local"));
    }
    if write && h.get("x-requested-with").and_then(|v| v.to_str().ok()) != Some("mesh-console") {
        return Err(refuse(StatusCode::FORBIDDEN, "requête refusée"));
    }
    let Some(p) = (st.portal)() else {
        return Err(refuse(StatusCode::SERVICE_UNAVAILABLE, "cette réplique n'a pas (encore) le mesh"));
    };
    if let IpAddr::V4(ip) = peer.ip()
        && let Ok(n) = mesh_node::load(&p.cfg.state_dir)
        && n.mesh.address_space.contains(&ip)
    {
        return Err(refuse(StatusCode::FORBIDDEN, "console réservée au réseau local"));
    }
    Ok(p)
}

async fn index(h: HeaderMap) -> Response {
    if h.contains_key("cf-connecting-ip") {
        return (StatusCode::FORBIDDEN, "console réservée au réseau local\n").into_response();
    }
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")],
        crate::pages::console_page(),
    )
        .into_response()
}

/// Statut de cette réplique (écrit par le moteur toutes les ~2 s) ; `None` s'il est absent ou vieux de plus d'une minute.
fn local_status(dir: &std::path::Path) -> Option<crate::status::StatusDto> {
    let st: mesh_dataplane::Status = serde_json::from_slice(&std::fs::read(mesh_node::status_file(dir)).ok()?).ok()?;
    (now().saturating_sub(st.updated_at) <= 60).then(|| crate::status::to_dto(&st))
}

async fn overview(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    let p = match guard(&st, peer, &h, false) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dir = p.cfg.state_dir.clone();
    let res = tokio::task::spawn_blocking(move || (mesh_node::list_nodes(&dir), local_status(&dir))).await;
    let Ok((nodes, status)) = res else { return generic_error(StatusCode::INTERNAL_SERVER_ERROR) };
    let nodes = match nodes {
        Ok(n) => n,
        Err(e) => {
            warn!(error = %e, "console : registre illisible");
            return generic_error(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let mid = p.mesh_uuid.replace('-', "").parse::<mesh_core::MeshId>().ok();
    let nodes: Vec<_> = nodes
        .iter()
        .map(|n| {
            let id = n.node_id.to_string();
            let peer = status.as_ref().and_then(|s| s.peers.iter().find(|q| q.node_id == id));
            let is_self = status.as_ref().is_some_and(|s| s.node_id == id);
            let exit_v6 = status.as_ref().and_then(|s| s.exit_nodes.iter().find(|x| x.node_id == id).map(|x| x.v6));
            let ip6 = mid
                .map(|m| mesh_core::ipv6::mesh_ip6(&m, n.mesh_ip).to_string())
                .or_else(|| peer.and_then(|q| q.mesh_ip6.map(|a| a.to_string())));
            let routes: Vec<String> = if !n.routes.is_empty() {
                n.routes.iter().map(ToString::to_string).collect()
            } else {
                peer.map(|q| q.routes.clone()).unwrap_or_default()
            };
            json!({ "node_id": id, "name": n.name, "mesh_ip": n.mesh_ip, "mesh_ip6": ip6, "routes": routes,
                    "serial": n.serial, "expires_at": n.expires_at,
                    "revoked": n.revoked, "owner": n.owner, "roles": n.roles, "is_self": is_self,
                    "online": is_self || peer.is_some_and(|q| !q.offline && q.last_handshake_secs.is_some_and(|s| s < 180)),
                    "path": peer.map(|q| q.path.clone()), "rtt_ms": peer.and_then(|q| q.rtt_ms),
                    "last_handshake_secs": peer.and_then(|q| q.last_handshake_secs), "endpoint": peer.and_then(|q| q.endpoint.clone()), "nat_type": if is_self { status.as_ref().map(|s| s.nat_type) } else { peer.map(|q| q.nat_type) },
                    "rx_bytes": peer.map(|q| q.rx_bytes), "tx_bytes": peer.map(|q| q.tx_bytes),
                    "exit_v6": exit_v6,
                    "ssh_port": if is_self { status.as_ref().and_then(|s| s.ssh_port) } else { peer.and_then(|q| q.ssh_port) },
                    "screen_proto": if is_self { status.as_ref().and_then(|s| s.screen_proto.clone()) } else { peer.and_then(|q| q.screen_proto.clone()) },
                    "capabilities": if is_self { status.as_ref().map(|s| s.capabilities.clone()) } else { peer.map(|q| q.capabilities.clone()) }.unwrap_or_default() })
        })
        .collect();
    let codes: Vec<_> = p.store.list(None, now()).iter().map(|e| code_json(&p, e)).collect();
    let dns_suffix = format!("{}.mesh", p.mesh_name);
    json_resp(
        StatusCode::OK,
        json!({ "login_required": p.login_required(), "mesh": { "name": p.mesh_name, "uuid": p.mesh_uuid, "fingerprint": p.fingerprint,
                          "dns_suffix": dns_suffix, "public_url": p.public_url, "private_url": p.cfg.private_url },
                "status": status, "nodes": nodes, "codes": codes }),
    )
}

#[derive(Deserialize)]
struct NewCode {
    ttl_secs: u64,
    max_uses: u32,
    #[serde(default)]
    note: String,
    #[serde(default)]
    can_invite: bool,
    /// L'enrôlement avec ce code exige la connexion OIDC du porteur (Contrats v34) ; seulement si la connexion est exigée.
    #[serde(default)]
    require_login: bool,
}

fn qr_svg(text: &str) -> Option<String> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(code.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).quiet_zone(true).build())
}

async fn create_code(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<NewCode>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    if !(MIN_TTL..=MAX_TTL).contains(&n.ttl_secs) || n.note.chars().count() > 80 {
        return generic_error(StatusCode::BAD_REQUEST);
    }
    if n.require_login && !p.login_required() {
        return refuse(StatusCode::BAD_REQUEST, "connexion Keycloak non exigée sur ce mesh (Keycloak non configuré ou MESH_FEDERATION_REQUIRE_LOGIN absent)");
    }
    let p2 = p.clone();
    let res = tokio::task::spawn_blocking(move || p2.store.create_ext(OWNER, OWNER, "link", n.ttl_secs, n.max_uses, &n.note, n.can_invite, n.require_login, now())).await;
    match res {
        Ok(Ok(e)) => {
            info!(uses = e.max_uses, ttl = e.expires_at.saturating_sub(e.created_at), "console : invitation créée");
            let mut v = code_json(&p, &e);
            v["qr_svg"] = json!(qr_svg(&p.link(&e.code)));
            json_resp(StatusCode::OK, v)
        }
        Ok(Err(CodeError::Limit(m))) => json_resp(StatusCode::TOO_MANY_REQUESTS, json!({ "error": m })),
        Ok(Err(CodeError::Param(_))) => generic_error(StatusCode::BAD_REQUEST),
        _ => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn revoke_code(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(cid): Path<String>) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let ok = tokio::task::spawn_blocking(move || p.store.revoke(&cid, None)).await.unwrap_or(false);
    if ok { json_resp(StatusCode::OK, json!({ "ok": true })) } else { generic_error(StatusCode::NOT_FOUND) }
}

#[derive(Deserialize)]
struct RoleChange {
    role: String,
    grant: bool,
}

async fn set_role(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(node): Path<String>, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(c) = serde_json::from_slice::<RoleChange>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    if !ROLES.contains(&c.role.as_str()) {
        return refuse(StatusCode::BAD_REQUEST, "rôle non modifiable depuis la console (invite, exit)");
    }
    let dir = p.cfg.state_dir.clone();
    match tokio::task::spawn_blocking(move || mesh_node::set_role(&dir, &node, &c.role, c.grant)).await {
        Ok(Ok(rec)) => {
            info!(node = %rec.name, roles = ?rec.roles, "console : rôles modifiés");
            json_resp(StatusCode::OK, json!({ "ok": true, "roles": rec.roles }))
        }
        Ok(Err(e)) => refuse(StatusCode::BAD_REQUEST, &format!("{e:#}")),
        Err(_) => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[derive(Deserialize)]
struct TagChange {
    tag: String,
    grant: bool,
}

async fn set_tag(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(node): Path<String>, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(c) = serde_json::from_slice::<TagChange>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    let dir = p.cfg.state_dir.clone();
    match tokio::task::spawn_blocking(move || mesh_node::set_tag(&dir, &node, &c.tag, !c.grant)).await {
        Ok(Ok(rec)) => {
            info!(node = %rec.name, roles = ?rec.roles, "console : étiquette modifiée");
            json_resp(StatusCode::OK, json!({ "ok": true, "roles": rec.roles }))
        }
        Ok(Err(e)) => refuse(StatusCode::BAD_REQUEST, &format!("{e:#}")),
        Err(_) => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[derive(Deserialize)]
struct Revoke {
    #[serde(default)]
    reason: String,
}

async fn revoke_node(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(node): Path<String>, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let r = serde_json::from_slice::<Revoke>(&body).unwrap_or(Revoke { reason: String::new() });
    let reason = if r.reason.trim().is_empty() { "révoqué depuis la console".to_string() } else { r.reason.chars().take(120).collect() };
    let dir = p.cfg.state_dir.clone();
    // Une réplique d'autorité ne se révoque pas depuis la console (perte de quorum) : CLI seulement.
    let res = tokio::task::spawn_blocking(move || {
        let target = mesh_node::list_nodes(&dir)?
            .into_iter()
            .find(|n| !n.revoked && (n.name == node || n.node_id.to_string().starts_with(&node)))
            .ok_or_else(|| anyhow::anyhow!("nœud inconnu ou déjà révoqué"))?;
        if target.roles.iter().any(|r| r == "authority") {
            anyhow::bail!("une réplique d'autorité ne se révoque pas depuis la console");
        }
        mesh_node::revoke(&dir, &target.node_id.to_string(), &reason)
    })
    .await;
    match res {
        Ok(Ok((entry, signed))) => {
            info!(node = %entry.node_id.short(), "console : nœud révoqué");
            p.push_crl(signed);
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        Ok(Err(e)) => refuse(StatusCode::BAD_REQUEST, &format!("{e:#}")),
        Err(_) => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[derive(Deserialize)]
struct NewOffer {
    exports: mesh_core::federation::Exports,
    duration_days: u64,
    /// Connexion Keycloak d'un administrateur (Contrats v34), si le mesh l'exige.
    #[serde(default)]
    login_id: Option<String>,
}

#[derive(Deserialize)]
struct LinkReq {
    link: String,
    #[serde(default)]
    exports: mesh_core::federation::Exports,
    #[serde(default)]
    login_id: Option<String>,
}

/// Exécute une action de fédération (bloquante : fichiers, HTTP vers l'autre autorité) et la met en réponse JSON.
async fn fed_run<F>(p: Arc<PortalState>, f: F) -> Response
where
    F: FnOnce(&PortalState) -> Result<serde_json::Value, String> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || f(&p)).await {
        Ok(Ok(v)) => json_resp(StatusCode::OK, v),
        Ok(Err(e)) => refuse(StatusCode::BAD_REQUEST, &e),
        Err(_) => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn fed_overview(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    match guard(&st, peer, &h, false) {
        Ok(p) => fed_run(p, |p| Ok(crate::federation::overview(p))).await,
        Err(r) => r,
    }
}

async fn mig_overview(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    match guard(&st, peer, &h, false) {
        Ok(p) => fed_run(p, crate::migration::overview).await,
        Err(r) => r,
    }
}

async fn mig_campaign(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<crate::migration::NewCampaign>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    fed_run(p, move |p| crate::migration::create_campaign(p, n)).await
}

async fn mig_start(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<crate::migration::StartMigration>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    fed_run(p, move |p| crate::migration::start(p, n)).await
}

async fn mig_cancel(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    match guard(&st, peer, &h, true) {
        Ok(p) => fed_run(p, crate::migration::cancel).await,
        Err(r) => r,
    }
}

async fn fed_offer(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<NewOffer>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    fed_run(p, move |p| crate::federation::create_offer(p, n.exports, n.duration_days, n.login_id.as_deref())).await
}

async fn fed_offer_delete(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let ok = tokio::task::spawn_blocking(move || p.store.revoke(&id, Some("console"))).await.unwrap_or(false);
    if ok { json_resp(StatusCode::OK, json!({ "ok": true })) } else { generic_error(StatusCode::NOT_FOUND) }
}

async fn fed_preview(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<LinkReq>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    fed_run(p, move |p| crate::federation::preview(p, &n.link)).await
}

async fn fed_accept(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(n) = serde_json::from_slice::<LinkReq>(&body) else { return generic_error(StatusCode::BAD_REQUEST) };
    fed_run(p, move |p| crate::federation::accept(p, &n.link, n.exports, n.login_id.as_deref())).await
}

async fn login_start(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    fed_run(p, |p| p.login_start()).await
}

async fn login_status(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let p = match guard(&st, peer, &h, false) {
        Ok(p) => p,
        Err(r) => return r,
    };
    json_resp(StatusCode::OK, p.login_status(&id))
}

async fn fed_revoke(State(st): State<ConsoleState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path((mesh, serial)): Path<(String, u64)>) -> Response {
    let p = match guard(&st, peer, &h, true) {
        Ok(p) => p,
        Err(r) => return r,
    };
    fed_run(p, move |p| crate::federation::revoke(p, &mesh, serial)).await
}

/// Routes de la console. `portal` : état de l'autorité résolu à chaque requête (une réplique admise après le démarrage
/// la sert aussi).
pub fn console_router(portal: LocalPortal) -> Router {
    let st = ConsoleState { portal };
    Router::new()
        .route("/", get(index))
        .route("/api/console/overview", get(overview))
        .route("/api/console/codes", post(create_code))
        .route("/api/console/codes/{id}", delete(revoke_code))
        .route("/api/console/nodes/{node}/role", post(set_role))
        .route("/api/console/nodes/{node}/tag", post(set_tag))
        .route("/api/console/nodes/{node}/revoke", post(revoke_node))
        .route("/api/console/login/start", post(login_start))
        .route("/api/console/login/{id}", get(login_status))
        .route("/api/console/federation", get(fed_overview))
        .route("/api/console/migration", get(mig_overview).delete(mig_cancel))
        .route("/api/console/migration/campaigns", post(mig_campaign))
        .route("/api/console/migration/start", post(mig_start))
        .route("/api/console/federation/offers", post(fed_offer))
        .route("/api/console/federation/offers/{id}", delete(fed_offer_delete))
        .route("/api/console/federation/preview", post(fed_preview))
        .route("/api/console/federation/accept", post(fed_accept))
        .route("/api/console/federation/{mesh}/{serial}/revoke", post(fed_revoke))
        .with_state(st)
}

pub async fn serve_console(
    listener: tokio::net::TcpListener,
    portal: LocalPortal,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    axum::serve(listener, console_router(portal).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            let _ = shutdown.wait_for(|v| *v).await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::PortalConfig;
    use crate::testutil::http_from;
    use std::net::Ipv4Addr;
    use std::path::PathBuf;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("mesh-console-test-{}", mesh_core::NodeId::random().unwrap().short()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const W: &[(&str, &str)] = &[("X-Requested-With", "mesh-console"), ("Content-Type", "application/json")];

    struct Env {
        addr: SocketAddr,
        _stop: watch::Sender<bool>,
    }

    /// Mesh 10.73.0.0/16 (autorité « auth ») + « tel » (member) ; la console écoute sur 127.0.0.1 (hors du mesh).
    async fn start() -> Env {
        start_in("10.73.0.0/16").await
    }

    async fn start_in(cidr: &str) -> Env {
        let dir = tmp();
        mesh_node::init_mesh(
            &dir,
            &mesh_node::InitOptions { mesh_name: "m".into(), cidr: cidr.parse().unwrap(), node_name: "auth".into(), listen_port: 51820, routes: vec![] },
        )
        .unwrap();
        let req = mesh_node::create_join_request(&tmp(), "tel", 51820).unwrap();
        mesh_node::admit(&dir, &req, &mesh_node::AdmitOptions { ip: cidr.starts_with("127.").then(|| Ipv4Addr::new(127, 0, 0, 2)), ..Default::default() }).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let st = PortalState::new(PortalConfig {
            addr: addr.to_string(),
            state_dir: dir,
            public_url: Some("https://mesh.test".into()),
            private_url: Some("https://mesh.priv.test".into()),
            admin_group: "admins".into(),
            ..Default::default()
        })
        .unwrap();
        let portal: LocalPortal = Arc::new(move || Some(st.clone()));
        let (tx, rx) = watch::channel(false);
        tokio::spawn(serve_console(l, portal, rx));
        Env { addr, _stop: tx }
    }

    async fn call(e: &Env, m: &'static str, p: &str, h: &'static [(&'static str, &'static str)], b: &str) -> (u16, serde_json::Value) {
        let (addr, p, b) = (e.addr, p.to_string(), b.to_string());
        let (c, t) = tokio::task::spawn_blocking(move || http_from(Some(Ipv4Addr::LOCALHOST), addr, m, &p, h, &b)).await.unwrap();
        (c, serde_json::from_str(&t).unwrap_or(serde_json::Value::Null))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn console_vue_invitation_roles_et_revocation() {
        let e = start().await;
        // page et vue d'ensemble
        let (c, _) = call(&e, "GET", "/", &[], "").await;
        assert_eq!(c, 200);
        let (c, v) = call(&e, "GET", "/api/console/overview", &[], "").await;
        assert_eq!(c, 200);
        assert_eq!(v["mesh"]["name"], "m");
        assert_eq!(v["mesh"]["private_url"], "https://mesh.priv.test");
        let nodes = v["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 2);
        let tel = nodes.iter().find(|n| n["name"] == "tel").unwrap()["node_id"].as_str().unwrap().to_string();
        // invitation : QR + lien
        let (c, v) = call(&e, "POST", "/api/console/codes", W, r#"{"ttl_secs":900,"max_uses":1,"note":"tel2"}"#).await;
        assert_eq!(c, 200, "{v}");
        assert!(v["url"].as_str().unwrap().starts_with("https://mesh.test/j/"));
        assert!(v["qr_svg"].as_str().unwrap().contains("<svg"));
        let id = v["id"].as_str().unwrap().to_string();
        let (_, v) = call(&e, "GET", "/api/console/overview", &[], "").await;
        assert_eq!(v["codes"].as_array().unwrap().len(), 1);
        let (c, _) = call(&e, "DELETE", &format!("/api/console/codes/{id}"), W, "").await;
        assert_eq!(c, 200);
        // rôles : invite et exit seulement ; étiquettes tag:<nom> via /tag
        let (c, v) = call(&e, "POST", &format!("/api/console/nodes/{tel}/role"), W, r#"{"role":"invite","grant":true}"#).await;
        assert_eq!(c, 200, "{v}");
        assert!(v["roles"].as_array().unwrap().iter().any(|r| r == "invite"));
        let (c, v) = call(&e, "POST", &format!("/api/console/nodes/{tel}/tag"), W, r#"{"tag":"homelab","grant":true}"#).await;
        assert_eq!(c, 200, "{v}");
        assert!(v["roles"].as_array().unwrap().iter().any(|r| r == "tag:homelab"));
        let (c, v) = call(&e, "POST", &format!("/api/console/nodes/{tel}/tag"), W, r#"{"tag":"tag:homelab","grant":false}"#).await;
        assert_eq!(c, 200, "{v}");
        assert!(!v["roles"].as_array().unwrap().iter().any(|r| r == "tag:homelab"));
        let (c, _) = call(&e, "POST", &format!("/api/console/nodes/{tel}/role"), W, r#"{"role":"authority","grant":true}"#).await;
        assert_eq!(c, 400);
        // l'autorité ne se révoque pas depuis la console ; un membre oui
        let (c, _) = call(&e, "POST", "/api/console/nodes/auth/revoke", W, "{}").await;
        assert_eq!(c, 400);
        let (c, v) = call(&e, "POST", &format!("/api/console/nodes/{tel}/revoke"), W, r#"{"reason":"perdu"}"#).await;
        assert_eq!(c, 200, "{v}");
        let (_, v) = call(&e, "GET", "/api/console/overview", &[], "").await;
        assert!(v["nodes"].as_array().unwrap().iter().any(|n| n["name"] == "tel" && n["revoked"] == true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn console_refuse_tunnel_et_ecriture_sans_en_tete() {
        let e = start().await;
        // requête venue du tunnel Cloudflare : refusée, page comprise
        let (c, _) = call(&e, "GET", "/", &[("Cf-Connecting-Ip", "1.2.3.4")], "").await;
        assert_eq!(c, 403);
        let (c, _) = call(&e, "GET", "/api/console/overview", &[("Cf-Connecting-Ip", "1.2.3.4")], "").await;
        assert_eq!(c, 403);
        // écriture sans l'en-tête anti-CSRF
        let (c, _) = call(&e, "POST", "/api/console/codes", &[("Content-Type", "application/json")], r#"{"ttl_secs":900,"max_uses":1}"#).await;
        assert_eq!(c, 403);
        // durée hors bornes
        let (c, _) = call(&e, "POST", "/api/console/codes", W, r#"{"ttl_secs":10,"max_uses":1}"#).await;
        assert_eq!(c, 400);
    }

    /// Un pair du mesh (source dans le CIDR du mesh) n'a pas accès à la console, même s'il joint son port.
    #[tokio::test(flavor = "multi_thread")]
    async fn console_refuse_une_source_du_mesh() {
        let e = start_in("127.0.0.0/8").await;
        let addr = e.addr;
        let (c, _) = tokio::task::spawn_blocking(move || http_from(Some(Ipv4Addr::new(127, 0, 0, 2)), addr, "GET", "/api/console/overview", &[], "")).await.unwrap();
        assert_eq!(c, 403);
    }
}
