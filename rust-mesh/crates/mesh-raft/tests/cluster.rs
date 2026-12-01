//! Grappe de 3 répliques en processus (TCP sur 127.0.0.1, vrais certificats, vrai magasin chiffré).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use mesh_core::NodeId;
use mesh_node::{AdmitOptions, InitOptions};
use mesh_raft::{raft_id, PeerAddr, RaftAuthority, RaftSettings};

const KEY: [u8; 32] = [42; 32];

/// `MESH_STATE_KEY_FILE` est global au processus : une seule clé pour tous les tests (la clé fautive est passée en paramètre).
fn env_key() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let p = std::env::temp_dir().join(format!("mesh-raft-key-{}", std::process::id()));
        std::fs::write(&p, mesh_core::b64_encode(&KEY)).unwrap();
        // SAFETY: appelé une seule fois avant tout autre fil qui lit l'environnement dans ces tests.
        unsafe { std::env::set_var("MESH_STATE_KEY_FILE", &p) };
    });
}

fn tmp() -> PathBuf {
    let p = std::env::temp_dir().join(format!("mesh-raft-test-{}", NodeId::random().unwrap().short()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn enroll(a: &Path, b: &Path, name: &str, roles: &[&str]) -> mesh_core::MemberCert {
    let req = mesh_node::create_join_request(b, name, 51820).unwrap();
    let (cert, tok) = mesh_node::admit(a, &req, &AdmitOptions { roles: roles.iter().map(|s| s.to_string()).collect(), ..Default::default() }).unwrap();
    mesh_node::join(b, &tok).unwrap();
    cert
}

struct Replica {
    dir: PathBuf,
    port: u16,
    node_id: NodeId,
    raft: Option<Arc<RaftAuthority>>,
}

fn settings(dir: &Path, port: u16, key: Option<mesh_crypto::StateKey>, replicas: usize, bootstrap: bool, peers: Arc<Mutex<Vec<PeerAddr>>>) -> RaftSettings {
    settings_in(mesh_raft::Storage::Disk, dir, port, key, replicas, bootstrap, peers)
}

fn settings_in(storage: mesh_raft::Storage, dir: &Path, port: u16, key: Option<mesh_crypto::StateKey>, replicas: usize, bootstrap: bool, peers: Arc<Mutex<Vec<PeerAddr>>>) -> RaftSettings {
    let n = mesh_node::load(dir).unwrap();
    let (d2, m2) = (dir.to_path_buf(), n.mesh.clone());
    RaftSettings {
        storage,
        dir: dir.to_path_buf(),
        node_id: n.config.node_id,
        listen: format!("127.0.0.1:{port}").parse().unwrap(),
        advertise: format!("127.0.0.1:{port}"),
        identity: n.identity.clone(),
        cert: n.cert.clone(),
        mesh: n.mesh.clone(),
        key,
        replicas,
        bootstrap,
        is_revoked: Arc::new(move |id| mesh_node::load_revocations(&d2, &m2).0.is_revoked(id)),
        discover: Arc::new(move || peers.lock().unwrap().clone()),
        heartbeat_ms: 100,
        election_min_ms: 400,
        election_max_ms: 800,
        snapshot_every: 6,
        entry_points: mesh_core::EntryPoints { public_url: Some("https://m.example".into()), relay_url: None },
    }
}

async fn wait<F: FnMut() -> bool>(what: &str, secs: u64, mut f: F) {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(std::time::Instant::now() < end, "délai dépassé : {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Fondateur (A) avec `pre` nœuds déjà enrôlés avant Raft, plus deux réplicas B et C enrôlés avec le rôle `authority`.
async fn cluster(pre: usize) -> (Vec<Replica>, Arc<Mutex<Vec<PeerAddr>>>) {
    cluster_in(pre, mesh_raft::Storage::Disk).await
}

async fn cluster_in(pre: usize, storage: mesh_raft::Storage) -> (Vec<Replica>, Arc<Mutex<Vec<PeerAddr>>>) {
    env_key();
    let a = tmp();
    mesh_node::init_mesh(&a, &InitOptions { mesh_name: "m".into(), cidr: "10.73.0.0/16".parse().unwrap(), node_name: "r0".into(), listen_port: 51820, routes: vec![] }).unwrap();
    for i in 0..pre {
        enroll(&a, &tmp(), &format!("pre{i}"), &[]);
    }
    let (b, c) = (tmp(), tmp());
    enroll(&a, &b, "r1", &["member", "authority"]);
    enroll(&a, &c, "r2", &["member", "authority"]);
    let mut reps = Vec::new();
    for d in [a, b, c] {
        reps.push(Replica { node_id: mesh_node::load(&d).unwrap().config.node_id, dir: d, port: free_port(), raft: None });
    }
    let peers = Arc::new(Mutex::new(Vec::new()));
    for (i, r) in reps.iter_mut().enumerate() {
        let key = (storage == mesh_raft::Storage::Disk).then(|| mesh_crypto::StateKey::from_bytes(KEY));
        let st = settings_in(storage, &r.dir, r.port, key, 3, i == 0, peers.clone());
        r.raft = Some(RaftAuthority::start(st).await.unwrap());
    }
    *peers.lock().unwrap() = reps.iter().map(|r| PeerAddr { node_id: r.node_id, addr: format!("127.0.0.1:{}", r.port) }).collect();
    let rafts: Vec<_> = reps.iter().map(|r| r.raft.clone().unwrap()).collect();
    wait("3 votants", 30, || rafts[0].voters().len() == 3 && rafts.iter().all(|r| r.voters().len() == 3)).await;
    wait("un leader", 15, || rafts.iter().any(|r| r.is_leader())).await;
    (reps, peers)
}

fn ipam_has(dir: &Path, name: &str) -> bool {
    mesh_node::list_nodes(dir).map(|v| v.iter().any(|n| n.name == name)).unwrap_or(false)
}

fn portal_enroll(dir: &Path, name: &str) -> Result<mesh_core::MemberCert, String> {
    let n = tmp();
    let req = mesh_node::create_join_request(&n, name, 51820).unwrap();
    let dir = dir.to_path_buf();
    mesh_node::admit_portal(&dir, &req, ("o".into(), "o".into()), false).map(|(c, _, _)| c).map_err(|e| e.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn grappe_import_suiveur_transmet_et_bascule_du_leader() {
    let (mut reps, _peers) = cluster(2).await;
    let leader = reps.iter().position(|r| r.raft.as_ref().unwrap().is_leader()).unwrap();
    let follower = (0..3).find(|i| *i != leader).unwrap();

    // Import : les 2 nœuds enrôlés AVANT Raft sont dans l'état de chaque réplique, et les répliques B et C ont la clé d'autorité.
    for r in &reps {
        wait("import de l'état existant", 20, || ipam_has(&r.dir, "pre0") && ipam_has(&r.dir, "pre1")).await;
    }
    for r in &reps[1..] {
        let n = mesh_node::load(&r.dir).unwrap();
        assert!(mesh_node::load_authority_key(&r.dir, &n.mesh).is_ok(), "réplique sans clé d'autorité");
        assert!(r.dir.join("authority/authority.key.sealed").exists() && !r.dir.join("authority/authority.key").exists());
    }

    // Un suiveur transmet l'écriture au leader.
    let d = reps[follower].dir.clone();
    let cert = tokio::task::spawn_blocking(move || portal_enroll(&d, "via-suiveur")).await.unwrap().unwrap();
    assert_eq!(cert.name, "via-suiveur");
    for r in &reps {
        wait("réplication", 20, || ipam_has(&r.dir, "via-suiveur")).await;
    }

    // Bascule : le leader tombe, l'enrôlement continue sur les deux autres.
    reps[leader].raft.take().unwrap().shutdown().await;
    let alive: Vec<usize> = (0..3).filter(|i| *i != leader).collect();
    wait("nouveau leader", 30, || alive.iter().any(|i| reps[*i].raft.as_ref().unwrap().is_leader())).await;
    let d = reps[alive[0]].dir.clone();
    let cert = tokio::task::spawn_blocking(move || portal_enroll(&d, "apres-bascule")).await.unwrap().unwrap();
    assert_eq!(cert.name, "apres-bascule");
    for i in &alive {
        wait("réplication après bascule", 20, || ipam_has(&reps[*i].dir, "apres-bascule")).await;
    }
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redemarrage_depuis_un_magasin_chiffre_et_instantane() {
    let (mut reps, peers) = cluster(0).await;
    let rafts: Vec<_> = reps.iter().map(|r| r.raft.clone().unwrap()).collect();
    // Plus d'écritures que le seuil d'instantané (6) : le journal est compacté.
    let leader_dir = reps[rafts.iter().position(|r| r.is_leader()).unwrap()].dir.clone();
    for i in 0..9 {
        let d = leader_dir.clone();
        tokio::task::spawn_blocking(move || portal_enroll(&d, &format!("n{i}"))).await.unwrap().unwrap();
    }
    let last = reps.iter().position(|r| !r.raft.as_ref().unwrap().is_leader()).unwrap();
    wait("réplication", 20, || ipam_has(&reps[last].dir, "n8")).await;
    // Le magasin est scellé : aucun nom de nœud en clair.
    let raw = std::fs::read(reps[last].dir.join("raft/raft.state")).unwrap();
    assert!(mesh_crypto::atrest::is_sealed(&raw), "magasin Raft non chiffré");
    assert!(!raw.windows(2).any(|w| w == b"n8") || !String::from_utf8_lossy(&raw).contains("\"n8\""));
    assert!(!String::from_utf8_lossy(&raw).contains("ipam"));

    // Redémarrage de cette réplique avec la bonne clé : l'état revient, elle rejoint la grappe sans réimport.
    reps[last].raft.take().unwrap().shutdown().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let st = settings(&reps[last].dir, reps[last].port, Some(mesh_crypto::StateKey::from_bytes(KEY)), 3, false, peers.clone());
    let again = RaftAuthority::start(st).await.unwrap();
    wait("réplique relancée à jour", 20, || again.voters().len() == 3 && again.last_applied_index().is_some()).await;
    assert!(ipam_has(&reps[last].dir, "n8"));
    let d = leader_dir.clone();
    tokio::task::spawn_blocking(move || portal_enroll(&d, "apres-redemarrage")).await.unwrap().unwrap();
    wait("rattrapage", 20, || ipam_has(&reps[last].dir, "apres-redemarrage")).await;

    // Mauvaise clé, absence de clé : démarrage refusé sur ce magasin chiffré.
    again.shutdown().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let bad = settings(&reps[last].dir, free_port(), Some(mesh_crypto::StateKey::from_bytes([1; 32])), 3, false, peers.clone());
    let e = RaftAuthority::start(bad).await.err().expect("mauvaise clé acceptée").to_string();
    assert!(e.contains("clé"), "{e}");
    let none = settings(&reps[last].dir, free_port(), None, 1, false, peers.clone());
    let e = RaftAuthority::start(none).await.err().expect("absence de clé acceptée").to_string();
    assert!(e.contains("clé"), "{e}");
    // Plusieurs répliques sans clé : refusé d'emblée.
    let multi = settings(&tmp_replica().await, free_port(), None, 3, true, peers.clone());
    let e = RaftAuthority::start(multi).await.err().expect("3 répliques sans clé acceptées").to_string();
    assert!(e.contains("MESH_STATE_KEY_FILE"), "{e}");
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

async fn tmp_replica() -> PathBuf {
    env_key();
    let a = tmp();
    mesh_node::init_mesh(&a, &InitOptions { mesh_name: "x".into(), cidr: "10.74.0.0/16".parse().unwrap(), node_name: "solo".into(), listen_port: 51820, routes: vec![] }).unwrap();
    a
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn autorite_unique_importee_sans_cle_comme_avant() {
    // Un mesh à une seule réplique fonctionne sans clé d'état, magasin en clair, état existant importé.
    let a = tmp_replica().await;
    enroll(&a, &tmp(), "avant", &[]);
    let peers = Arc::new(Mutex::new(Vec::new()));
    let r = RaftAuthority::start(settings(&a, free_port(), None, 1, true, peers)).await.unwrap();
    wait("leader", 15, || r.is_leader()).await;
    let d = a.clone();
    tokio::task::spawn_blocking(move || portal_enroll(&d, "apres")).await.unwrap().unwrap();
    assert!(ipam_has(&a, "avant") && ipam_has(&a, "apres"));
    assert!(!mesh_crypto::atrest::is_sealed(&std::fs::read(a.join("raft/raft.state")).unwrap()));
    assert_eq!(raft_id(&r_node(&a)), r.id());
    r.shutdown().await;
}

fn r_node(dir: &Path) -> NodeId {
    mesh_node::load(dir).unwrap().config.node_id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn un_membre_sans_role_authority_est_refuse_par_le_transport() {
    let (mut reps, _p) = cluster(0).await;
    // Un membre ordinaire du même mesh (certificat valide, sans le rôle `authority`) ne peut ni lire ni écrire.
    let m = tmp();
    enroll(&reps[0].dir, &m, "intrus", &[]);
    let n = mesh_node::load(&m).unwrap();
    let auth = Arc::new(mesh_raft::net::Auth {
        identity: n.identity.clone(),
        cert: n.cert.clone(),
        authority_key: n.mesh.authority_key,
        mesh_id: n.mesh.mesh_id,
        is_revoked: Arc::new(|_| false),
    });
    let mut c = mesh_raft::net::Client::new(auth, format!("127.0.0.1:{}", reps[1].port));
    let r = c.call(&mesh_raft::net::Req::Forward(mesh_node::AuthCmd::Revoke { target: "r1".into(), reason: "x".into(), now: 1 })).await;
    assert!(r.is_err(), "un membre sans rôle authority a été accepté");
    assert!(!mesh_node::list_nodes(&reps[0].dir).unwrap().iter().any(|n| n.revoked));
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn codes_du_portail_repliques_usage_unique_sur_toute_la_grappe() {
    env_key();
    // Les magasins de codes sont branchés AVANT le démarrage de Raft (comme le démon).
    let a = tmp_replica().await;
    let stores: Vec<Arc<mesh_web::codes::CodeStore>> = vec![Arc::new(mesh_web::codes::CodeStore::open_in(&a))];
    mesh_node::authority::set_ext_applier(&a, Some(Arc::new(mesh_web::codes::CodeApplier(stores[0].clone()))));
    let peers = Arc::new(Mutex::new(Vec::new()));
    let r = RaftAuthority::start(settings(&a, free_port(), Some(mesh_crypto::StateKey::from_bytes(KEY)), 1, true, peers)).await.unwrap();
    wait("leader", 15, || r.is_leader()).await;
    let s = stores[0].clone();
    let (code, red1, red2) = tokio::task::spawn_blocking(move || {
        let c = s.create("alice@x", "alice", "link", 900, 1, "n", mesh_core::now_secs()).unwrap();
        let r1 = s.redeem(&c.code, mesh_core::now_secs());
        let r2 = s.redeem(&c.code, mesh_core::now_secs());
        (c, r1, r2)
    })
    .await
    .unwrap();
    assert!(red1.is_ok() && red2.is_err(), "un code à usage unique ne sert qu'une fois : {code:?}");
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quorum_en_memoire_perte_du_leader_et_replique_relancee_vide() {
    let (mut reps, peers) = cluster_in(1, mesh_raft::Storage::Memory).await;
    // Rien du journal Raft n'est écrit sur disque.
    for r in &reps {
        assert!(!r.dir.join("raft/raft.state").exists(), "magasin Raft écrit en mémoire-seule");
    }
    let rafts: Vec<_> = reps.iter().map(|r| r.raft.clone().unwrap()).collect();
    // Le contexte signé, identique sur toutes les répliques, liste les 3 votants et les points d'entrée.
    for r in &reps {
        wait("contexte à 3 votants", 20, || mesh_node::load_context(&r.dir).is_some_and(|(c, _)| c.voters.len() == 3)).await;
    }
    let versions: Vec<u64> = reps.iter().map(|r| mesh_node::context_version(&r.dir)).collect();
    assert!(versions.windows(2).all(|w| w[0] == w[1]), "contextes divergents : {versions:?}");
    assert_eq!(mesh_node::load_context(&reps[1].dir).unwrap().0.entry_points.public_url.as_deref(), Some("https://m.example"));
    let leader = rafts.iter().position(|r| r.is_leader()).unwrap();
    // Le leader tombe : l'enrôlement continue sur les deux autres (quorum 2 sur 3).
    reps[leader].raft.take().unwrap().shutdown().await;
    let alive: Vec<usize> = (0..3).filter(|i| *i != leader).collect();
    wait("nouveau leader", 30, || alive.iter().any(|i| reps[*i].raft.as_ref().unwrap().is_leader())).await;
    let d = reps[alive[0]].dir.clone();
    tokio::task::spawn_blocking(move || portal_enroll(&d, "apres-perte")).await.unwrap().unwrap();
    for i in 0..9 {
        let d = reps[alive[0]].dir.clone();
        tokio::task::spawn_blocking(move || portal_enroll(&d, &format!("m{i}"))).await.unwrap().unwrap();
    }
    for i in &alive {
        wait("réplication", 20, || ipam_has(&reps[*i].dir, "m8")).await;
    }
    // La réplique arrêtée repart VIDE (état local effacé) et rattrape par instantané.
    let dir = reps[leader].dir.clone();
    for f in ["authority/ipam.toml", "authority/revocations.toml"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let again = RaftAuthority::start(settings_in(mesh_raft::Storage::Memory, &dir, reps[leader].port, None, 3, false, peers.clone())).await.unwrap();
    wait("rattrapage de la réplique vide", 40, || ipam_has(&dir, "m8") && ipam_has(&dir, "apres-perte")).await;
    again.shutdown().await;
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn contexte_signe_suit_les_admissions_et_les_revocations() {
    let a = tmp_replica().await;
    assert_eq!(mesh_node::context_version(&a), 0);
    let b = tmp();
    enroll(&a, &b, "bob", &[]);
    let (c1, s1) = mesh_node::load_context(&a).expect("contexte après la première admission");
    assert!(c1.members.iter().any(|m| m.name == "bob"));
    enroll(&a, &tmp(), "carol", &[]);
    let (c2, s2) = mesh_node::load_context(&a).unwrap();
    assert!(c2.version > c1.version && c2.members.len() == c1.members.len() + 1);
    // Contenu inchangé : pas de nouvelle version.
    let (c2b, _) = mesh_node::load_context(&a).unwrap();
    assert_eq!(c2b.version, c2.version);
    // Révocation : le membre disparaît du contexte et la liste signée est embarquée.
    mesh_node::revoke(&a, "bob", "test").unwrap();
    let (c3, s3) = mesh_node::load_context(&a).unwrap();
    assert!(c3.version > c2.version && !c3.members.iter().any(|m| m.name == "bob"));
    assert_eq!(c3.crl_version, 1);
    assert!(c3.crl.is_some());
    // Un appareil (carol-like : le mesh de bob) adopte les contextes plus récents seulement, sans joindre l'autorité.
    let dev = tmp();
    enroll(&a, &dev, "dev", &[]);
    assert!(mesh_node::save_context(&dev, &s2).is_ok_and(|w| w), "contexte plus récent refusé");
    assert!(!mesh_node::save_context(&dev, &s1).unwrap(), "contexte plus ancien accepté");
    assert!(mesh_node::save_context(&dev, &s3).unwrap());
    assert_eq!(mesh_node::context_version(&dev), c3.version);
    // Les révocations du contexte sont appliquées localement.
    let mesh = mesh_node::load(&dev).unwrap().mesh;
    assert_eq!(mesh_node::load_revocations(&dev, &mesh).0.version, 1);
    // Contexte d'un autre mesh (même forme, autre autorité) : refusé.
    let other = tmp_replica().await;
    enroll(&other, &tmp(), "x", &[]);
    let (_, foreign) = mesh_node::load_context(&other).unwrap();
    assert!(mesh_node::save_context(&dev, &foreign).is_err(), "contexte d'un autre mesh accepté");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn promotion_d_un_membre_en_votant_par_le_quorum() {
    // Un seul votant (le fondateur) ; un membre ordinaire rejoint SANS le rôle authority.
    let a = tmp_replica().await;
    let b = tmp();
    enroll(&a, &b, "membre", &[]);
    let peers = Arc::new(Mutex::new(Vec::new()));
    let ra = RaftAuthority::start(settings_in(mesh_raft::Storage::Memory, &a, free_port(), None, 1, true, peers.clone())).await.unwrap();
    wait("leader", 15, || ra.is_leader()).await;
    let port_b = free_port();
    let nb = mesh_node::load(&b).unwrap();
    *peers.lock().unwrap() = vec![PeerAddr { node_id: nb.config.node_id, addr: format!("127.0.0.1:{port_b}") }];
    // Tant qu'il n'est pas promu, il n'est pas votant (même annoncé par la découverte : son certificat n'a pas le rôle,
    // donc le transport Raft l'authentifie mal et il n'a pas d'état).
    assert_eq!(ra.voters().len(), 1);
    // Promotion décidée par le quorum : écriture répliquée `SetRole authority`, puis renouvellement du certificat du membre.
    let a2 = a.clone();
    let rec = tokio::task::spawn_blocking(move || mesh_node::set_role(&a2, "membre", "authority", true)).await.unwrap().unwrap();
    assert!(rec.roles.iter().any(|r| r == "authority"));
    let (a3, cert) = (a.clone(), nb.cert_body.clone());
    let renewed = tokio::task::spawn_blocking(move || mesh_node::renew_cert(&a3, &cert)).await.unwrap().unwrap();
    mesh_dataplane::Persist::save_cert(&mesh_node::NodeStore::new(b.clone()), &renewed).unwrap();
    // Le membre renouvelé démarre sa réplique ; le leader l'ajoute (apprenant puis votant) et lui envoie l'état.
    let rb = RaftAuthority::start(settings_in(mesh_raft::Storage::Memory, &b, port_b, None, 2, false, peers.clone())).await.unwrap();
    wait("deux votants", 40, || ra.voters().len() == 2 && rb.voters().len() == 2).await;
    wait("état reçu par la réplique promue", 30, || ipam_has(&b, "membre")).await;
    // Il peut ensuite recevoir des écritures transmises au leader.
    let d = b.clone();
    let cert = tokio::task::spawn_blocking(move || portal_enroll(&d, "via-promu")).await.unwrap().unwrap();
    assert_eq!(cert.name, "via-promu");
    wait("réplication", 20, || ipam_has(&a, "via-promu")).await;
    rb.shutdown().await;
    ra.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn un_votant_revoque_est_retire_du_quorum() {
    let (mut reps, _peers) = cluster_in(0, mesh_raft::Storage::Memory).await;
    let rafts: Vec<_> = reps.iter().map(|r| r.raft.clone().unwrap()).collect();
    let leader = rafts.iter().position(|r| r.is_leader()).unwrap();
    // Un votant suiveur autre que le fondateur (r0) est révoqué (identité remplacée ou appareil perdu).
    let victim = (1..3).find(|i| *i != leader).unwrap();
    let (d, name) = (reps[leader].dir.clone(), format!("r{victim}"));
    tokio::task::spawn_blocking(move || mesh_node::revoke(&d, &name, "perdu")).await.unwrap().unwrap();
    wait("votant révoqué retiré du quorum", 40, || rafts[leader].voters().len() == 2).await;
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

/// Une réplique est « prête » (même règle que `mesh ready`) : leader, ou votante ayant appliqué tout le journal du leader.
fn ready(r: &RaftAuthority) -> bool {
    let p = r.position();
    p.leader || (p.voter && p.leader_known && p.last_applied.is_some() && p.last_applied >= p.last_log)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mise_a_jour_progressive_une_replique_a_la_fois_garde_le_meme_mesh() {
    // Contrats v15 : avec OrderedReady + readinessProbe, une seule réplique est vide à la fois ; le quorum (2 sur 3) survit
    // donc à chaque redémarrage et le mesh (identifiant, clé, état, contexte) reste le même.
    let (mut reps, peers) = cluster_in(1, mesh_raft::Storage::Memory).await;
    let mesh_id = mesh_node::load(&reps[0].dir).unwrap().mesh.mesh_id;
    // Plus d'entrées que le seuil d'instantané (6) : journal purgé, les répliques relancées rattrapent par instantané.
    let leader = reps.iter().position(|r| r.raft.as_ref().unwrap().is_leader()).unwrap();
    let mut names = vec!["pre0".to_string()];
    for i in 0..9 {
        let (d, n) = (reps[leader].dir.clone(), format!("avant{i}"));
        let n2 = n.clone();
        tokio::task::spawn_blocking(move || portal_enroll(&d, &n2)).await.unwrap().unwrap();
        names.push(n);
    }
    wait("contexte à 3 votants", 30, || mesh_node::load_context(&reps[leader].dir).is_some_and(|(c, _)| c.voters.len() == 3)).await;
    let v0 = mesh_node::load_context(&reps[leader].dir).unwrap().0.version;

    // Ordre du StatefulSet en mise à jour : du dernier pod au premier (le fondateur, ici le leader probable, en dernier).
    for step in (0..3).rev() {
        reps[step].raft.take().unwrap().shutdown().await;
        // Le quorum tient avec les deux autres : un leader existe et les écritures continuent.
        let alive: Vec<usize> = (0..3).filter(|i| *i != step).collect();
        wait("leader parmi les deux répliques restantes", 30, || alive.iter().any(|i| reps[*i].raft.as_ref().unwrap().is_leader())).await;
        let d = reps[alive[0]].dir.clone();
        let n = format!("pendant{step}");
        let n2 = n.clone();
        tokio::task::spawn_blocking(move || portal_enroll(&d, &n2)).await.unwrap().unwrap();
        names.push(n);
        // La réplique repart VIDE (état local effacé) : elle n'est pas prête avant d'avoir rattrapé le leader.
        for f in ["authority/ipam.toml", "authority/revocations.toml"] {
            let _ = std::fs::remove_file(reps[step].dir.join(f));
        }
        let again = RaftAuthority::start(settings_in(mesh_raft::Storage::Memory, &reps[step].dir, reps[step].port, None, 3, false, peers.clone())).await.unwrap();
        assert!(!ready(&again), "réplique vide déclarée prête");
        reps[step].raft = Some(again.clone());
        // Le pod suivant ne redémarre qu'une fois celui-ci revenu dans le quorum et à jour (readiness).
        wait("réplique relancée prête (votante, à jour)", 60, || ready(&again) && again.voters().len() == 3 && names.iter().all(|n| ipam_has(&reps[step].dir, n))).await;
    }

    // Même mesh : identifiant et clé inchangés, tous les enrôlements présents sur chaque réplique, contexte avancé (jamais refondé).
    for r in &reps {
        assert_eq!(mesh_node::load(&r.dir).unwrap().mesh.mesh_id, mesh_id);
        wait("état complet", 30, || names.iter().all(|n| ipam_has(&r.dir, n))).await;
        wait("contexte à 3 votants", 30, || mesh_node::load_context(&r.dir).is_some_and(|(c, _)| c.voters.len() == 3 && c.mesh.mesh_id == mesh_id)).await;
        let (c, _) = mesh_node::load_context(&r.dir).unwrap();
        assert!(c.version >= v0, "contexte revenu en arrière : {} < {v0}", c.version);
    }
    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}

/// Proxy TCP local coupable à la volée dans les DEUX sens (entrant et sortant) pour simuler une
/// partition réseau réelle (1 vs 2) sans modifier le code de production.
async fn spawn_partition_proxy(
    target_port: u16,
    target_idx: usize,
    cert_sigs: Arc<Vec<Vec<u8>>>,
    isolated_idx: Arc<std::sync::atomic::AtomicUsize>,
    cut_rx: tokio::sync::watch::Receiver<usize>,
) -> u16 {
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut inbound, _)) = listener.accept().await {
            if isolated_idx.load(Ordering::SeqCst) == target_idx {
                drop(inbound);
                continue;
            }
            let sigs = cert_sigs.clone();
            let iso = isolated_idx.clone();
            let mut cut = cut_rx.clone();
            tokio::spawn(async move {
                let Ok(mut outbound) = tokio::net::TcpStream::connect(format!("127.0.0.1:{target_port}")).await else {
                    return;
                };
                // 1. Relai du défi serveur (16 octets).
                let mut nonce = [0u8; 16];
                if outbound.read_exact(&mut nonce).await.is_err() || inbound.write_all(&nonce).await.is_err() {
                    return;
                }
                // 2. Lecture de la trame HelloMsg du client pour identifier la réplique appelante.
                let mut len_buf = [0u8; 4];
                if inbound.read_exact(&mut len_buf).await.is_err() {
                    return;
                }
                let frame_len = u32::from_be_bytes(len_buf) as usize;
                if frame_len > 64 * 1024 {
                    return;
                }
                let mut body = vec![0u8; frame_len];
                if inbound.read_exact(&mut body).await.is_err() {
                    return;
                }
                let src_idx = sigs.iter().position(|sig| body.windows(sig.len()).any(|w| w == sig.as_slice()));
                let is_cut = |cur: usize| cur == target_idx || src_idx.is_some_and(|s| cur == s);
                if is_cut(iso.load(Ordering::SeqCst)) {
                    return;
                }
                if outbound.write_all(&len_buf).await.is_err() || outbound.write_all(&body).await.is_err() {
                    return;
                }
                // 3. Relai bidirectionnel tant qu'aucune des deux extrémités n'est isolée.
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
                    _ = async {
                        while !is_cut(iso.load(Ordering::SeqCst)) {
                            if cut.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => {}
                }
            });
        }
    });
    proxy_port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn partition_reseau_minorite_isolee_puis_reunion_sans_divergence() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    env_key();
    let a = tmp();
    mesh_node::init_mesh(
        &a,
        &InitOptions {
            mesh_name: "part-mesh".into(),
            cidr: "10.73.0.0/16".parse().unwrap(),
            node_name: "r0".into(),
            listen_port: 51820,
            routes: vec![],
        },
    )
    .unwrap();
    let (b, c) = (tmp(), tmp());
    enroll(&a, &b, "r1", &["member", "authority"]);
    enroll(&a, &c, "r2", &["member", "authority"]);

    let dirs = [a, b, c];
    let real_ports: Vec<u16> = (0..3).map(|_| free_port()).collect();
    let mut reps = Vec::new();
    let mut cert_sigs = Vec::new();
    for (i, d) in dirs.into_iter().enumerate() {
        let loaded = mesh_node::load(&d).unwrap();
        cert_sigs.push(mesh_core::b64_encode(&loaded.cert.signature.0).into_bytes());
        reps.push(Replica {
            node_id: loaded.config.node_id,
            dir: d,
            port: real_ports[i],
            raft: None,
        });
    }
    let cert_sigs = Arc::new(cert_sigs);
    let isolated_idx = Arc::new(AtomicUsize::new(usize::MAX));
    let (cut_tx, cut_rx) = tokio::sync::watch::channel(usize::MAX);
    let mut proxy_ports = Vec::new();
    for (i, &port) in real_ports.iter().enumerate() {
        let pp = spawn_partition_proxy(port, i, cert_sigs.clone(), isolated_idx.clone(), cut_rx.clone()).await;
        proxy_ports.push(pp);
    }

    let peers = Arc::new(Mutex::new(
        (0..3)
            .map(|i| PeerAddr { node_id: reps[i].node_id, addr: format!("127.0.0.1:{}", proxy_ports[i]) })
            .collect::<Vec<_>>(),
    ));

    for i in 0..3 {
        let mut st = settings_in(
            mesh_raft::Storage::Memory,
            &reps[i].dir,
            real_ports[i],
            None,
            3,
            i == 0,
            peers.clone(),
        );
        st.advertise = format!("127.0.0.1:{}", proxy_ports[i]);
        reps[i].raft = Some(RaftAuthority::start(st).await.unwrap());
    }

    let rafts: Vec<_> = reps.iter().map(|r| r.raft.clone().unwrap()).collect();
    wait("3 votants avant partition", 30, || rafts.iter().all(|r| r.voters().len() == 3)).await;
    wait("leader initial", 15, || rafts.iter().any(|r| r.is_leader())).await;

    let initial_leader = rafts.iter().position(|r| r.is_leader()).unwrap();
    let d_init = reps[initial_leader].dir.clone();
    tokio::task::spawn_blocking(move || portal_enroll(&d_init, "avant-partition")).await.unwrap().unwrap();
    wait("réplication initiale", 20, || reps.iter().all(|r| ipam_has(&r.dir, "avant-partition"))).await;

    // Partition réseau 1 vs 2 : on isole l'ancien leader dans les deux sens (entrant + sortant).
    isolated_idx.store(initial_leader, Ordering::SeqCst);
    let _ = cut_tx.send(initial_leader);
    let majority: Vec<usize> = (0..3).filter(|i| *i != initial_leader).collect();

    // La majorité (2 sur 3) élit un nouveau leader et continue d'accepter les admissions.
    wait("nouveau leader dans la majorité", 30, || majority.iter().any(|&m| rafts[m].is_leader())).await;
    let new_leader = majority.iter().copied().find(|&m| rafts[m].is_leader()).unwrap();
    let d_maj = reps[new_leader].dir.clone();
    tokio::task::spawn_blocking(move || portal_enroll(&d_maj, "pendant-partition")).await.unwrap().unwrap();
    wait("réplication sur la majorité", 20, || majority.iter().all(|&m| ipam_has(&reps[m].dir, "pendant-partition"))).await;
    // La minorité isolée n'a pas reçu l'écriture pendant la partition.
    assert!(!ipam_has(&reps[initial_leader].dir, "pendant-partition"));

    // Fin de la partition : les liens réseau sont rétablis.
    isolated_idx.store(usize::MAX, Ordering::SeqCst);
    let _ = cut_tx.send(usize::MAX);

    // Convergence complète sans split-brain : l'ancien leader rattrape toutes les entrées et le même contexte signé.
    wait("convergence post-partition", 30, || {
        if !reps.iter().all(|r| ipam_has(&r.dir, "avant-partition") && ipam_has(&r.dir, "pendant-partition")) {
            return false;
        }
        let Some(v0) = mesh_node::load_context(&reps[0].dir).map(|(c, _)| c.version) else {
            return false;
        };
        reps.iter().all(|r| mesh_node::load_context(&r.dir).is_some_and(|(c, _)| c.version == v0))
    })
    .await;

    for r in reps.iter_mut() {
        if let Some(x) = r.raft.take() {
            x.shutdown().await;
        }
    }
}
