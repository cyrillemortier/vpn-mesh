//! Relais d'enrôlement (Contrats v7) : serveur HTTP qui n'expose QUE les routes publiques
//! (`/j/{code}`, `/api/info`, `/api/enroll`, `/.well-known/assetlinks.json`) et les relaie à l'autorité
//! par le mesh (`http://<IP mesh de l'autorité>:8080`).
//!
//! Aucune identité n'est ajoutée ni transmise : seuls `Content-Type`, `Accept` et un `X-Forwarded-For`
//! (IP cliente vue par le relais) sont envoyés à l'autorité ; `X-Forwarded-Email/User/Groups`,
//! `Authorization`, cookies, etc. sont retirés. La limite de débit est conservée côté relais.
//! Toute autre route répond 404 : `/api/mesh/*` (API d'invitation) n'est jamais relayée.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use tokio::sync::watch;
use tracing::{info, warn};

use crate::portal::{client_ip, generic_error, now};
use crate::ratelimit::RateLimiter;

/// Fournit l'adresse du serveur HTTP de l'autorité (IP mesh + port), si elle est connue.
pub type AuthorityAddr = Arc<dyn Fn() -> Option<SocketAddr> + Send + Sync>;

#[derive(Clone)]
pub struct RelayConfig {
    pub authority: AuthorityAddr,
}

struct RelayState {
    cfg: RelayConfig,
    enroll_rl: RateLimiter,
    other_rl: RateLimiter,
}

fn valid_code(c: &str) -> bool {
    !c.is_empty() && c.len() <= 64 && c.chars().all(|c| c.is_ascii_alphanumeric())
}

async fn forward(st: Arc<RelayState>, peer: SocketAddr, method: Method, uri: Uri, h: HeaderMap, body: axum::body::Body) -> Response {
    let path = uri.path().to_string();
    // Liste blanche stricte des chemins relayés.
    let allowed = match (method.as_str(), path.as_str()) {
        ("GET", "/api/info") | ("GET", "/.well-known/assetlinks.json") | ("POST", "/api/enroll") => true,
        ("GET", p) => p.strip_prefix("/j/").is_some_and(valid_code),
        _ => false,
    };
    if !allowed {
        return StatusCode::NOT_FOUND.into_response();
    }
    let ip = client_ip(&h, peer);
    let rl = if path == "/api/enroll" { &st.enroll_rl } else { &st.other_rl };
    if !rl.check(&ip, now()) {
        warn!(%ip, "relais : limite de débit");
        return generic_error(StatusCode::TOO_MANY_REQUESTS);
    }
    // Taille bornée AVANT lecture complète (403 générique), puis seulement on contacte l'autorité.
    let body = match crate::portal::read_bounded(&h, body, crate::portal::ENROLL_MAX_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(auth) = (st.cfg.authority)() else {
        return generic_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let content_type = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_string);
    let accept = h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).map(str::to_string);
    let is_post = method == Method::POST;
    let url = format!("http://{auth}{path}");
    let res = tokio::task::spawn_blocking(move || -> Result<(u16, Option<String>, Vec<u8>), String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .into();
        let ct = content_type.unwrap_or_else(|| "application/json".into());
        let mut resp = if is_post {
            let mut r = agent.post(&url).header("X-Forwarded-For", &ip).header("Content-Type", &ct);
            if let Some(a) = &accept {
                r = r.header("Accept", a);
            }
            r.send(&body[..])
        } else {
            let mut r = agent.get(&url).header("X-Forwarded-For", &ip);
            if let Some(a) = &accept {
                r = r.header("Accept", a);
            }
            r.call()
        }
        .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
        let bytes = resp.body_mut().with_config().limit(256 * 1024).read_to_vec().map_err(|e| e.to_string())?;
        Ok((status, ctype, bytes))
    })
    .await;
    match res {
        Ok(Ok((status, ctype, bytes))) => {
            let code = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            (code, [(header::CONTENT_TYPE, ctype.unwrap_or_else(|| "application/octet-stream".into())), (header::CACHE_CONTROL, "no-store".into())], bytes).into_response()
        }
        Ok(Err(e)) => {
            warn!(error = %e, "relais : autorité injoignable par le mesh");
            generic_error(StatusCode::BAD_GATEWAY)
        }
        Err(_) => generic_error(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

async fn handler(State(st): State<Arc<RelayState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, method: Method, uri: Uri, h: HeaderMap, body: axum::body::Body) -> Response {
    forward(st, peer, method, uri, h, body).await
}

pub fn relay_router(cfg: RelayConfig) -> Router {
    relay_router_with_ws(cfg, None)
}

/// Comme `relay_router`, avec en plus la route `/relay` (WebSocket, Contrats v8) si un `RelayHub` est fourni.
pub fn relay_router_with_ws(cfg: RelayConfig, hub: Option<Arc<crate::relay_ws::RelayHub>>) -> Router {
    let st = Arc::new(RelayState { cfg, enroll_rl: RateLimiter::new(10, 60), other_rl: RateLimiter::new(60, 60) });
    let app = Router::new()
        .route("/j/{code}", get(handler))
        .route("/api/info", get(handler))
        .route("/api/enroll", post(handler))
        .route("/.well-known/assetlinks.json", get(handler))
        .with_state(st);
    match hub {
        Some(h) => app.merge(crate::relay_ws::relay_ws_router(h)),
        None => app,
    }
}

/// Sert le relais jusqu'à `shutdown`.
pub async fn serve_relay(listener: tokio::net::TcpListener, cfg: RelayConfig, shutdown: watch::Receiver<bool>) -> anyhow::Result<()> {
    serve_relay_with_ws(listener, cfg, None, shutdown).await
}

pub async fn serve_relay_with_ws(
    listener: tokio::net::TcpListener,
    cfg: RelayConfig,
    hub: Option<Arc<crate::relay_ws::RelayHub>>,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    if let Ok(a) = listener.local_addr() {
        info!(addr = %a, "relais d'enrôlement à l'écoute (routes publiques seulement)");
    }
    axum::serve(listener, relay_router_with_ws(cfg, hub).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            while !*shutdown.borrow() {
                if shutdown.changed().await.is_err() {
                    break;
                }
            }
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use crate::testutil::http;
    use axum::routing::any;
    use std::sync::Mutex;

    type Seen = Arc<Mutex<Vec<(String, String, HeaderMap, String)>>>;

    /// Autorité factice : enregistre chaque requête reçue.
    async fn upstream() -> (SocketAddr, Seen) {
        let seen: Seen = Arc::new(Mutex::new(vec![]));
        let s2 = seen.clone();
        let app = Router::new().fallback(any(move |m: Method, u: Uri, h: HeaderMap, b: Bytes| {
            let s = s2.clone();
            async move {
                s.lock().unwrap().push((m.to_string(), u.path().to_string(), h, String::from_utf8_lossy(&b).to_string()));
                if u.path() == "/api/enroll" {
                    return (StatusCode::FORBIDDEN, [("content-type", "application/json")], r#"{"error":"demande refusée"}"#.to_string());
                }
                (StatusCode::OK, [("content-type", "application/json")], r#"{"name":"m","authority_fingerprint":"ab"}"#.to_string())
            }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (addr, seen)
    }

    async fn relay(auth: Option<SocketAddr>) -> (SocketAddr, watch::Sender<bool>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = watch::channel(false);
        let cfg = RelayConfig { authority: Arc::new(move || auth) };
        tokio::spawn(serve_relay(l, cfg, rx));
        (addr, tx)
    }

    async fn call(addr: SocketAddr, m: &'static str, p: &str, h: &'static [(&'static str, &'static str)], b: &str) -> (u16, String) {
        let (p, b) = (p.to_string(), b.to_string());
        tokio::task::spawn_blocking(move || http(addr, m, &p, h, &b)).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn relaie_les_routes_publiques_sans_identite() {
        let (up, seen) = upstream().await;
        let (r, _s) = relay(Some(up)).await;
        // en-têtes d'identité / sensibles fournis par le client : jamais transmis ; X-Forwarded-For = IP cliente
        let h: &'static [(&str, &str)] = &[
            ("X-Forwarded-Email", "alice@x"),
            ("X-Forwarded-User", "alice"),
            ("X-Forwarded-Groups", "admins"),
            ("X-Auth-Request-Email", "alice@x"),
            ("Authorization", "Bearer secret"),
            ("Cookie", "s=1"),
            ("X-Requested-With", "mesh-portal"),
            ("CF-Connecting-IP", "203.0.113.9"),
        ];
        let (c, body) = call(r, "GET", "/api/info", h, "").await;
        assert_eq!(c, 200);
        assert!(body.contains("authority_fingerprint"));
        let (c, body) = call(r, "POST", "/api/enroll", h, r#"{"code":"X","join_request":"Y"}"#).await;
        assert_eq!((c, body.contains("demande refusée")), (403, true), "le statut de l'autorité est conservé");
        assert_eq!(call(r, "GET", "/j/ABC123", h, "").await.0, 200);
        assert_eq!(call(r, "GET", "/.well-known/assetlinks.json", h, "").await.0, 200);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        for (_, _, hd, _) in seen.iter() {
            for bad in ["x-forwarded-email", "x-forwarded-user", "x-forwarded-groups", "x-auth-request-email", "authorization", "cookie", "x-requested-with", "cf-connecting-ip"] {
                assert!(hd.get(bad).is_none(), "{bad} ne doit pas être relayé");
            }
            assert_eq!(hd.get("x-forwarded-for").unwrap(), "203.0.113.9");
        }
        assert_eq!(seen[1].3, r#"{"code":"X","join_request":"Y"}"#, "corps transmis tel quel");
        assert_eq!(seen[1].2.get("content-type").unwrap(), "application/json");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ne_laisse_passer_que_les_routes_publiques() {
        let (up, seen) = upstream().await;
        let (r, _s) = relay(Some(up)).await;
        for (m, p) in [
            ("GET", "/"),
            ("GET", "/api/status"),
            ("GET", "/api/qr"),
            ("GET", "/api/codes"),
            ("POST", "/api/codes"),
            ("POST", "/api/codes/abc/revoke"),
            ("GET", "/api/mesh/codes"),
            ("POST", "/api/mesh/codes"),
            ("DELETE", "/api/mesh/codes/abc"),
            ("GET", "/api/enroll"),
            ("POST", "/api/info"),
            ("GET", "/j/"),
            ("GET", "/j/a/b"),
            ("GET", "/j/..%2Fapi%2Fmesh%2Fcodes"),
            ("GET", "/api/info/../mesh/codes"),
        ] {
            let c = call(r, m, p, &[], "{}").await.0;
            assert!(c == 404 || c == 405, "{m} {p} -> {c}");
        }
        assert!(seen.lock().unwrap().is_empty(), "aucune de ces requêtes n'atteint l'autorité");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn limite_de_debit_et_autorite_inconnue() {
        let (up, seen) = upstream().await;
        let (r, _s) = relay(Some(up)).await;
        let h: &'static [(&str, &str)] = &[("CF-Connecting-IP", "198.51.100.7")];
        let codes: Vec<u16> = {
            let mut v = vec![];
            for _ in 0..12 {
                v.push(call(r, "POST", "/api/enroll", h, "{}").await.0);
            }
            v
        };
        assert!(codes[..10].iter().all(|c| *c == 403) && codes[10..].iter().all(|c| *c == 429), "{codes:?}");
        assert_eq!(seen.lock().unwrap().len(), 10, "les requêtes limitées ne sont pas relayées");
        let h2: &'static [(&str, &str)] = &[("CF-Connecting-IP", "198.51.100.8")];
        assert_eq!(call(r, "POST", "/api/enroll", h2, "{}").await.0, 403, "une autre IP n'est pas affectée");
        // autorité inconnue (mesh pas encore établi) : 503 générique
        let (r2, _s2) = relay(None).await;
        assert_eq!(call(r2, "GET", "/api/info", &[], "").await.0, 503);
        // autorité injoignable : 502
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let (r3, _s3) = relay(Some(dead)).await;
        assert_eq!(call(r3, "GET", "/api/info", &[], "").await.0, 502);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn corps_trop_gros_refuse_avant_lecture_et_sans_relayer() {
        let (up, seen) = upstream().await;
        let (r, _s) = relay(Some(up)).await;
        let big = "x".repeat(crate::portal::ENROLL_MAX_BODY + 1);
        let t = std::time::Instant::now();
        let (c, body) = call(r, "POST", "/api/enroll", &[], &big).await;
        assert_eq!((c, body.contains("demande refusée")), (403, true));
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(seen.lock().unwrap().is_empty(), "rien n'est relayé à l'autorité");
    }
}
