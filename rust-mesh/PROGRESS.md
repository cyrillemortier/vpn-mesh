# Suivi d'avancement — rust-mesh

**Journal technique daté** (choix, tests, mesures, par session). L'avancement et le reste à faire ne sont plus suivis ici : voir [SUIVI-AVANCEMENT.md](../SUIVI-AVANCEMENT.md). Index de la documentation : [docs/README.md](docs/README.md) ; contrats : [docs/CONTRACTS.md](docs/CONTRACTS.md) ; cadrage : [docs/note-de-cadrage.md](docs/note-de-cadrage.md).

## Choix techniques (session du 2026-11-23)

- **Data plane commun aux 4 OS** : WireGuard userspace `boringtun` 0.7 + TUN `tun-rs` 2.8
  (Linux, Windows via wintun, macOS utun, Android via fd du VpnService).
  Le backend WireGuard kernel Linux reste une optimisation ultérieure (ADR 1).
- **Contrôle multiplexé sur le socket WireGuard** : paquets préfixés `0xFF 'R' 'M' 0x01`,
  signés Ed25519, transportant le certificat de membre. Le même trou NAT sert au contrôle et au WireGuard.
- **Autorité phase 1** : la clé d'identité du fondateur signe les certificats (MeshParams.authority_key).
  Elle sera remplacée par l'état répliqué des voters en phase 3.
- **Certificats** : on signe les octets CBOR exacts. Pas de canonicalisation, le vérificateur décode ce qu'il a vérifié.
- **Routes de sous-réseau** : inscrites par l'autorité dans le certificat. C'est le certificat qui vaut approbation : un pair ne peut pas annoncer de route lui-même.
- **Découverte** : seeds `hôte:port` + Hello périodiques avec `observed_addr` (équivalent STUN),
  `local_endpoints` (LAN) et `hints` (endpoints des autres pairs, pour le hole punching via un pair rendez-vous).

## État des crates

| Crate | Rôle | État |
|---|---|---|
| mesh-core | types, certificats, tokens | écrit, tests unitaires |
| mesh-crypto | Ed25519 / X25519, signature des certificats | écrit, tests unitaires |
| mesh-proto | Hello signé, démultiplexage | écrit, tests unitaires |
| mesh-dataplane | moteur boringtun + TUN + UDP | écrit, 9 tests dont 2 moteurs en mémoire |
| mesh-platform | TUN, routes, nft, chemins par OS | écrit ; Linux testé, Windows et macOS non compilés |
| mesh-node | état local, enrôlement | écrit, tests du flux complet |
| mesh-agent | CLI `mesh` + packaging | écrit, testé en bout en bout sous Linux |
| mesh-android | JNI + app Kotlin | Rust compilé sur l'hôte et testé ; NDK et Gradle jamais construits |

`cargo test --workspace` : 24 tests OK. `cargo clippy --workspace --all-targets` : propre.

## Validé sous Linux (2026-11-23, netns via `unshare -rn`, sans root)

- 2 nœuds : `init` → `request` → `admit` → `join` → `up`, puis ping dans les deux sens via `mesh0` (~1 ms).
- 3 nœuds : C n'a que B comme seed. Il découvre A grâce aux hints de B, puis se connecte **directement** à A.
- Binaire release : 3,0 Mo. RSS au repos : 5,7 Mio.
- Scripts : `scripts/netns-test.sh` et `scripts/netns-3nodes.sh` (`E2E_DIR=... unshare -rn scripts/netns-test.sh`, après enrôlement des state dirs A/B/C).

## Révocation et renouvellement (2026-11-23, Contrats v3)

- Liste de révocation signée par l'autorité (`revocations.toml`, version monotone), diffusée via `crl_version` dans le Hello + message `Revocations` (poussée immédiate de l'autorité, relais pair à pair).
- Application : pair retiré, `DataTable` republiée, routes recalculées, Hello/invitations/renouvellements refusés ; auto-révocation → démon `revoked`.
- CLI : `mesh revoke <id|nom> [--reason]`, `mesh nodes [--json]`, `mesh invite --cert-ttl 30d`. `mesh status --json` inchangé (état `revoked` en plus, champs `crl_version`, `cert_serial`, `cert_expires_at` ajoutés).
- Renouvellement automatique (< 1/3 de vie restante) par `RenewRequest`/`RenewResponse` ; défaut conservé : sans expiration (30 jours recommandé).
- Tests : 39 tests unitaires ; `scripts/e2e-revoke.sh` (révocation + renouvellement), `scripts/e2e-invite.sh` OK ; bench 3,65 Gbit/s (pas de régression).

## Authentification humaine OIDC / Keycloak (2026-11-24, Contrats v4)

- Nouveau crate `mesh-oidc` : device flow RFC 8628 (joiner) + vérification d'ID token RS256/ES256 par JWKS (autorité, cache en mémoire, rafraîchi en arrière-plan), politique groupes/e-mails. Dépendances : `ureq 3` (rustls/ring) + `ring` ; binaire `mesh` release : 5,5 Mo (3,0 Mo avant ; ~+2,5 Mo dus à ureq/rustls/webpki-roots).
- Config autorité : `authority/oidc.toml` via `mesh oidc set|show|clear` ; les invitations portent `requires_oidc`/`oidc_issuer`/`oidc_client_id` (exigées par défaut si OIDC configuré, `--oidc`/`--no-oidc`). `OnlineJoin.id_token`, `MemberCert.owner`/`owner_sub` (conservés au renouvellement), `mesh nodes` (PROPRIÉTAIRE), `mesh show`.
- Démon : adhésion en tâche de fond (état `joining`, `pending_auth`), `mesh join` affiche URL + code puis attend ; `mesh status` répond pendant l'attente.
- Keycloak de test : `docker/keycloak/` (26.8.2, realm `rust-mesh`, alice/bob). E2E : `bash scripts/e2e-oidc.sh` OK (alice admise owner=alice, bob refusé, tunnel vivant Keycloak coupé) ; `e2e-invite.sh` et `e2e-revoke.sh` OK ; bench 3,9 Gbit/s (pas de régression). Détails et limites : `docs/CONTRACTS.md` Contrats v4.
- Reste : UI Android pour le prompt OIDC, Keycloak réel du homelab (HTTPS), liaison jeton/device, Cloudflare bootstrap (reporté).

## Serveur HTTP du démon, portail d'enrôlement (2026-11-24, Contrats v5, version 0.2.0 visée)

- Crate `mesh-web` : page de statut par nœud (IP mesh, CIDR du mesh seulement, carte SVG, `/api/status`) et portail d'autorité (`MESH_PORTAL_ADDR`) : QR, liens
  d'invitation (15 min / 24 h / 7 j, 1-10 usages), révocation, `/j/<code>`, `/api/enroll`, `/api/info`, `assetlinks.json`. Identité oauth2-proxy via `X-Forwarded-*` uniquement.
- Client : `mesh join https://…/j/<code>#ak=…` (`mesh_node::join_with_url`, épinglage de l'autorité), JNI `nativeJoinUrl` (Kotlin à faire).
- Tests : unitaires `mesh-web`/`mesh-node`, e2e `unshare -rn bash scripts/e2e-portal.sh`.
- Reste : manifestes k8s (NetworkPolicy, Traefik, oauth2-proxy), UI Android (scan QR, App Links), numéro de version 0.2.0 du workspace, TLS direct non géré (derrière proxy).

## 0.3.2 : identités remplacées, pairs hors ligne, nom public par mesh (2026-11-24, Contrats v10)

- **Remplacement d'identité** : `JoinRequestBody.replaces` (preuves signées par les anciennes clés, retrouvées dans `backup-*/`) ; l'autorité révoque l'ancien nœud dans la même admission (CRL + 1, IP réutilisée), jamais sans preuve valide. La nouvelle liste est diffusée par le moteur (UDP : `Admission::current_revocations` ; portail : `PortalState::set_crl_sink`).
- **Pairs hors ligne** : `PeerStatus.offline` (aucun signe de vie > 10 min et non cité par un lien frais), grisés dans Android, page web et CLI ; oubliés après 1 h (la table de pairs du moteur était la source des fantômes : retrait seulement à l'expiration du certificat).
- **Nom public par mesh** : rien en dur ; `mesh_uuid` exposé ; manifeste App Links `*.mortier.live` ; « Déployer un mesh » (`docker/README.md`).
- Tests : 3 de remplacement (`mesh-node`), 1 de pair hors ligne (`mesh-dataplane`), 1 UUID (`mesh-core`).

## Nœud de sortie Internet « exit node » (Contrats v12) — FAIT (non versionné)

- Rôle `exit` (autorité : `mesh invite --role exit`, `mesh grant <nœud> exit`, `mesh renew`) + opt-in local (`MESH_EXIT_NODE`, `mesh exit offer on`) ; annonce `Hello.exit` ignorée sans rôle.
- Sortie Linux : ip_forward + NAT nft (table `rust_mesh`). Client : `mesh exit list|use|off|set`, `0.0.0.0/0` vers la sortie choisie, kill switch, `allow_lan`, repli direct, DNS resolvectl, IPv6 bloqué.
- Android : Paramètres > Nœud de sortie, `VpnService` reconstruit (routes, `excludeRoute`, DNS), `protect()` des sockets UDP et TCP (relais WSS) par JNI.
- Non fait : offrir ou choisir une sortie sous Windows/macOS ; IPv6 de bout en bout ; `allow_lan = false` sous Linux ; exclusion des sous-réseaux de pairs sous Android.
## 0.4.0 : autorité répliquée Raft, chiffrée au repos (2026-11-24, Contrats v11)

- Crate `mesh-raft` (openraft 0.9, stockage v1 + `Adaptor`) ; commandes `AuthCmd` dans `mesh-node::authority` ; magasin `raft/raft.state` scellé XChaCha20-Poly1305 ; transport TCP authentifié par certificat `authority` ; `MeshId::uuid`.
- Tests (`crates/mesh-raft/tests/cluster.rs`, grappe de 3 en processus) : import d'un état existant, écriture d'un suiveur transmise, bascule du leader, redémarrage depuis un magasin chiffré avec instantané, mauvaise clé / absence de clé / 3 répliques sans clé refusées, pair sans rôle `authority` refusé, codes à usage unique répliqués, autorité unique en clair.
- Reste : FROST 2-sur-3 (étape D), test e2e réel sur le cluster (démon + k3s), retrait automatique de répliques, chiffrement de `authority/*.toml` matérialisés.

## Limites connues (relevé historique du 2026-11-23 — levées depuis)

> **Note (2026-12-01, v1.0.0) :** les limites ci-dessous dataient de la phase 1 (2026-11-23) et ont été levées dans les versions suivantes :
> - `verify_packet` (mac1 + cookie `RateLimiter`) est exécuté **avant** `parse_handshake_anon` dans `State::classify`.
> - Pairs hors ligne oubliés après 1 h (0.3.2), purge des révoqués `MESH_PRUNE_REVOKED_DAYS` (0.8.0), autorité répliquée Raft RAM + FROST 2/3 (0.5.0–0.10.0).
> - IPv6 ULA interne, NAT66, underlay IPv6 double pile, perçage simultané en 4G (0.7.0–0.10.3).
> - Windows : service SCM (`mesh-service.exe`), systray (`mesh-tray.exe`), sortie cliente (v36), UTF-8 `CP65001` (1.0.0).
> - Android : `AndroidRoutes` + `peer-routes.txt` avec reconstruction automatique du `VpnService` (0.10.1–0.10.4).

- *(historique 2026-11-23)* `parse_handshake_anon` fait un DH avant la vérification mac1 du rate limiter : risque CPU en cas de flood d'initiations.
- *(historique 2026-11-23)* Pas de suppression des pairs inactifs (seulement à l'expiration du cert). Révocation : liste de 200 entrées max, autorité unique (voir Contrats v3).
- Hello signé mais non chiffré : métadonnées visibles sur le réseau (choix assumé : authentification sans état sur le même trou NAT).
- *(historique 2026-11-23)* IPv6 ignoré. Pas de punch coordonné (les deux côtés envoient périodiquement, ce qui suffit pour un NAT « cone »).
- *(historique 2026-11-23)* Windows : pas encore de gestionnaire de service SCM. macOS et Windows : le subnet router (offre) reste Linux-only ; le mode client de sortie est actif (v36).
- *(historique 2026-11-23)* Android : les routes des sous-réseaux des pairs ne sont connues qu'à l'établissement du VPN.

## Bloquants environnement

- gcc est installé. La cross-compilation demande les toolchains des cibles, car `ring`, dépendance de boringtun, compile du C :
  `mingw64-gcc` pour Windows, le NDK Android avec `cargo-ndk`, et un Mac ou osxcross/cargo-zigbuild pour macOS (tous automatisés en CI GitHub Actions et Gitea Actions).

## TODO obligatoires — performance du data plane (voir docs/benchmark-debit.md)

1. **P1.1** Batching `sendmmsg`/`recvmmsg` + lecture TUN par lots : objectif ≥ 1 Gbit/s. **FAIT (2026-11-23)** : porté, voir benchmark-debit.md.
2. **P1.2** Offload TSO/GSO/GRO (tun-rs `offload(true)`, `UDP_SEGMENT`) : objectif ≥ 2,5 Gbit/s. **FAIT (2026-11-23)** : 3,1-3,5 Gbit/s mesurés dans le produit.
3. **P1.3** Plusieurs cœurs (pipeline TUN → workers crypto → UDP) : **FAIT (2026-11-27, Contrats v37)** : `CryptoPool` + partitionnement par pair (`RUST_MESH_WORKERS`) sous Linux, avec chemin mono-pair zéro-copie conservé.

Point de départ : 0,62 Gbit/s, 1 cœur saturé (WireGuard kernel : 2,81 Gbit/s). Banc : `unshare -rn bash scripts/bench-throughput.sh`.

## Prochaines étapes (historique 2026-11-23 — toutes réalisées)

1. ✅ Cross-check Windows (`x86_64-pc-windows-gnu`), macOS (`aarch64-apple-darwin`) et Android (`cargo-ndk`) en CI.
2. ✅ Test réel LAN + 4G vers homelab (relais WSS puis direct IPv6 ~32 ms).
3. ✅ Coût du flood de handshakes contrôlé (`wg_rl.verify_packet` mac1/cookie avant DH).
4. ✅ Phase 2 : portail/relais Cloudflare Tunnel, invitations multi-entrées, Keycloak OIDC (v4, v34, v37).
5. ✅ Phase 3 : voters/Raft en mémoire (`openraft`), révocation répliquée, FROST 2/3 (`mesh frost`, `mesh recover`).
6. ✅ Phase 4 : NAT traversal avancé (underlay IPv6, classification NAT, prédiction de port bornée, perçage simultané).

## 0.3.0 : relais WSS et chemin `relay` (2026-11-24, Contrats v8) — FAIT

- **Serveur** (`mesh-web/src/relay_ws.rs`, `MESH_RELAY_WS=on` + `MESH_RELAY_ADDR`) : route `/relay`, défi signé fail fast (IP -> taille -> décodage -> fraîcheur -> certificat -> CRL -> signature -> nonce), quotas, trames opaques `[node_id][charge]`. `ClientHello`/`build_hello` vivent dans `mesh-proto::relay`.
- **Client** (`mesh-dataplane/src/relay.rs`) : `MESH_RELAY_URL` (sinon `relay_url` de `node.toml`, posé à l'enrôlement par lien : `https://hôte/j/..` -> `wss://hôte/relay`). Un socket UDP loopback par nœud distant sert d'**adresse virtuelle** (endpoint du pair : les threads de données Linux ne changent pas). Reconnexion avec attente croissante.
- **Routage** : client WSS -> relais ; relais -> moteur du pod (`EngineCmd::RelayFromClient`, `RelayOut`) ; entre pods par `RelayFrame` signée (`mesh-proto`, un saut, émetteur connu vérifié avant la signature) ; clients accrochés annoncés dans le Hello (`relay_clients`).
- **Bascule** : sans trafic direct authentifié depuis 8 s, l'endpoint passe au relais (`path = "relay"`, `LINK_RELAY`). Un Hello direct reçu pendant ce temps déclenche un handshake direct ; dès qu'un paquet direct authentifié arrive, l'endpoint redevient direct et le relais ne le supplante plus tant qu'il vit (5 s). Perçage coordonné : les `local_endpoints` annoncés par le Hello relayé sont sondés immédiatement des deux côtés.
- **Statut/UI** : `PeerStatus.path`, page web (« Relais », orange), CLI (`(relais)`), Android (`PathKind.RELAY`, couleur dédiée dans `MeshMapView`).
- **Lease k8s** (`mesh-daemon/src/k8s_leader.rs`) : voir `docker/README.md`.
- Tests : `cargo clippy --workspace --all-targets -- -D warnings` propre ; `cargo test --workspace` 102 tests OK ; e2e `portal`, `topology`, `relay` et `relay-ws` OK ; `bash scripts/build-android.sh` OK.
- Limites : un seul saut entre pods ; le relais n'est pas exposé sur le port du portail (utiliser `MESH_RELAY_ADDR`, donc `MESH_RELAY_URL` si l'URL publique diffère de celle du lien) ; la sonde des pairs inconnus passe par les hints (un pair jamais cité n'est découvert qu'à travers un Hello) ; Ed25519 par trame entre pods (chemin de repli, pas de débit nominal).

## 0.3.1 : correctifs du test 4G réel (2026-11-24, Contrats v9)

- **Battement direct/relais** : la bascule ne se fait plus après 8 s de silence (normal au repos) mais quand une initiation de handshake directe reste sans réponse directe (`Peer::note_tx`, `direct_unanswered`).
- **Android** : journal Rust vers logcat (tag `rust-mesh`, INFO) ; client WSS durci (délais par étape, IPv4 d'abord, `Host` sans port par défaut) et chaque échec de session visible en WARN.
- **URL de relais** : l'autorité l'annonce dans le Hello (`relay_url`, dérivée de `MESH_PUBLIC_URL`) ; un nœud sans `relay_url` (enrôlé avant 0.3.0) la retient, la persiste dans `node.toml` et démarre le client WSS à chaud.
- **Politique d'endpoints** : dans le réseau interne (`MESH_INTERNAL_CIDRS`, défaut `192.168.0.0/16` + `10.42.0.0/16`) un nœud ne publie pas l'IP publique du homelab et offre `lan=` + le relais ; hors réseau il publie son endpoint public et ses liens portent `pub=`. Voir CONTRACTS v9.
- Limites : détection « dedans » par CIDR local (un Wi-Fi tiers en 192.168.x compte comme interne : ajuster `MESH_INTERNAL_CIDRS`) ; l'URL de relais ne s'apprend que par un Hello de l'autorité.

## 0.5.0 : quorum en mémoire, contexte du mesh, promotion, FROST (2026-11-25, Contrats v13)

Décisions du propriétaire : pas de production, « repartir de zéro à chaque déploiement » acceptable ; un mesh à une réplique doit continuer de marcher.

- **Quorum en mémoire** : `Store::memory` (aucun fichier `raft/raft.state`), `Storage::{Memory, Disk}` dans `RaftSettings`, `MESH_RAFT_STORAGE` (défaut `memory`). Test : 3 répliques, le leader tombe, l'enrôlement continue ; la réplique relancée repart vide (fichiers d'état effacés) et rattrape par instantané (le journal est compacté après 6 entrées dans le test).
- **Rechargement du certificat** : `EngineCmd::ReloadCert` ; le démon l'envoie quand `mesh grant` vise ce nœud. Le NAT de l'offre de sortie ne dépend plus du rôle présent au démarrage (le moteur filtre l'annonce).
- **Contexte du mesh** : `mesh_core::{MeshContext, SignedContext}`, `mesh_crypto::{sign,verify}_context`, `mesh_node::context` (reconstruction déterministe dans `apply_cmd`, `AuthCmd::SetContext`, `context.toml`), `mesh_proto::{ContextChunk, ContextAssembler, split_context}`, `Hello.ctx_version`, `State::{send_context, adopt_context}`. Piège rencontré : ciborium refuse les chaînes d'octets de plus de 4 Kio ; `from_cbor` utilise désormais un tampon par fil de 132 Kio.
- **Promotion** : `grant authority` ; le membre en attente demande son renouvellement toutes les 20 s, redémarre le moteur dès que son certificat porte le rôle, puis le leader l'ajoute. Retrait des votants révoqués (`membership_loop`) ; piège : un votant révoqué n'est plus joignable (authentification du transport), donc le retrait exige que la majorité restante suffise (testé à 3 votants, pas à 2).
- **FROST** : `frost-ed25519` 3.0.0 est compatible (deux versions de curve25519-dalek coexistent, échanges en octets) ; DKG, signature 2 sur 3, parts de secours par partage réparable (`repair_share_part1/2/3` pour un identifiant nouveau), paquet public étendu, signature d'un contexte de « nouveau quorum » par deux parts de secours seules. Limite structurante : l'autorité signe dans `apply_cmd` (déterministe, sur chaque réplique), incompatible avec une signature à seuil interactive ; il faut signer avant de proposer. Non fait dans cette version.
- **Autre** : `MESH_INIT_NODE` (un seul pod fonde, et seulement sans invitation) ; `mesh revoke` accepte une réplique votante (seule la clé d'autorité est irrévocable).
- **Tests** : `cargo clippy --workspace --all-targets -- -D warnings` propre ; `cargo test --workspace` : 158 tests OK, 0 échec (mesh-raft 9 en cluster simulé, mesh-crypto 12 dont 4 FROST/contexte, mesh-dataplane 42, mesh-proto 12). `cargo tree -p mesh-agent --target x86_64-apple-darwin` : ni `openraft` ni `core-foundation`.
- **Reste** : voir Contrats v13, « Limites » (branchement de FROST à l'autorité, DKG par le mesh, commandes `mesh frost backup-share` et `mesh recover --with-shares`, rafraîchissement des parts, retrait du votant au `grant --remove`).


## 0.5.1 : admission Kubernetes des pods par jeton (2026-11-25, Contrats v14)

Décision du propriétaire : aucune invitation ni mot de passe stocké (ni Vaultwarden, ni Secret) ; un code n'existe que pour inviter un appareil et ne vit que sur l'appareil ; plus tard le seul secret protégé viendra de Keycloak. Jusqu'ici les pods 1 et 2 étaient joints à la main (`kubectl exec`) et un pod relancé (état en mémoire) aurait demandé la même étape.

- **Entrée** : listener dédié (`MESH_K8S_ADMISSION_ADDR`, 8083) du démon, `mesh_web::k8s_join` (`POST /api/k8s/join`, `GET /api/k8s/state`). Choisi plutôt que le portail ou `/api/enroll` : ces chemins sont exposés à Traefik et reposent sur un code et une empreinte d'autorité (`#ak=`) absents ici. Fail fast : en-têtes de proxy, débit, taille, forme, TokenReview, demande signée, PUIS admission.
- **Validation** (`mesh_node::k8s`) : trait `TokenReviewer` (faux dans les tests, `KubeClient` en production avec `POST …/tokenreviews`), `K8sPolicy::verify` (authentifié, audience, `system:serviceaccount:<ns>:<sa>`, claim `pod-name`, pod dans `MESH_RAFT_PEERS`), `admit_pod` (nom du nœud == pod, rôles `member`+`authority`).
- **Remplacement par nom de pod vérifié** : `AdmitOptions/AdmitSpec.replace_name` (commande Raft `Admit`) révoque les autres identités du même nom (fondateur compris : seule son identité de pod, pas la clé d'autorité) et reprend l'IP la plus récente.
- **Démon** : `k8s_admission` (client : jeton relu à chaque tentative, essai de chaque réplique, refus = arrêt, 503 = nouvelle tentative toutes les 3 s ; `founder_decision`), serveur démarré avec le démon, `begin_join` factorisé (`new_join_task`).
- **Manifeste** : `rust-mesh/docker/k8s/rust-mesh.yaml` (RBAC, volume projeté, NetworkPolicy, Services MetalLB, sans Secret ni PVC) ; `docker/README.md` réécrit sans `MESH_INVITE`.
- **Bogue évité** : le relais d'enrôlement du manifeste occupe déjà le port 8082, d'où 8083 pour l'admission.
- Tests : voir Contrats v14 §6 (mesh-node 4, mesh-web 1, mesh-daemon 5, mesh-raft 1 : 3 votants admis par jeton puis pod 0 relancé qui remplace son votant). `cargo clippy --workspace --all-targets -- -D warnings` propre ; `cargo test --workspace` OK ; `cargo tree -p mesh-agent --target x86_64-apple-darwin` : ni `openraft` ni `core-foundation`.
- **Reste** : essai réel dans k3s (RBAC, DNS headless, NetworkPolicy), TLS interne si besoin, branchement de FROST (0.6).


## 0.5.3 : ancre du mesh, quorum perdu, disponibilité (2026-11-25, Contrats v15)

Incident réel de la mise à jour 0.5.1 → 0.5.2 : `Parallel` a fait perdre 2 votants sur 3, `rust-mesh-0` a paniqué dans `BTreeMap::range` puis fondé un nouveau mesh (appareils laissés sur le mesh mort).

- **Panique** : `mesh_raft::store::entries_in` normalise les bornes (début > fin ou bornes égales exclues : vide). `loosen-follower-log-revert` activé : découvert par le test de mise à jour progressive (`debug_assert` d'openraft quand un suiveur relancé repart à journal vide).
- **Ancre** : `mesh_daemon::k8s_anchor` (`Anchor`, `AnchorStore`, `ensure`, `lookup`), implémentée par `KubeClient` (ConfigMap `rust-mesh-ancre`) ; `anchor_loop` (le leader l'écrit), `founder_decision` à trois issues (`Found` / `Join` / `Recover`), `recovery_loop` (réessai toutes les 5 s : rejoint si une réplique réapparaît, fonde si l'ancre est supprimée), `join_loop` vérifie `mesh_id` et clé d'autorité. État `recovery` dans `DaemonStatus` et `mesh status`.
- **Disponibilité** : `mesh_raft::position_from` (métriques -> `Position`), `mesh_ipc::RaftInfo::not_ready_reason`, `DaemonStatus.readiness()`, `mesh ready`.
- **Manifeste** : `OrderedReady`, `RollingUpdate`, `minReadySeconds`, PDB `minAvailable: 2`, RBAC `configmaps`.
- **Reste** : essai réel dans k3s ; parts de secours FROST (`mesh recover`) pour restaurer le mesh sans réenrôler ; l'index de commit du leader n'étant pas exposé aux suiveurs par openraft 0.9, la disponibilité d'un suiveur se base sur son journal reçu.

## IPv6 vers Internet par le nœud de sortie (NAT66), fédération IPv6 et client de sortie Windows/macOS (2026-11-27, Contrats v36)

- **Offre et NAT66** : `ExitOffer.v6 = true` par défaut quand l'IPv6 du nœud est actif (`exit_v6` de `node.toml`, `MESH_EXIT_IPV6=on|off`, `mesh exit offer on [--v6|--no-v6]`, forcé à `false` si `ipv6::configure` échoue) ; `exit::accept_offer` retient `o.v6` ; `enable_subnet_router(..., exit = true)` active `/proc/sys/net/ipv6/conf/all/forwarding = 1` (et le restaure au `Drop` de `ForwardingGuard`), la table nftables `table inet rust_mesh` assurant à la fois le NAT44 et le NAT66.
- **Moteur et anti-usurpation** : `RouteTable::lookup6_flow` et `DataTable::lookup6_flow` (chemin rapide Linux compris) routent les `/128` des pairs en priorité, bloquent les destinations appartenant aux préfixes ULA `/48` des meshes local et fédérés (`v6_local`) ou non globales (`!fedlink::is_public_v6`), et routent `::/0` vers la sortie IPv6 élue ou répartissent par flux 5-uplet IPv6 (`exit::flow_hash` + `exit::pick_flow`). Au retour (`WriteToTunnelV6`), une sortie IPv6 active (`v6_exit`) est autorisée à émettre des sources `is_public_v6` hors `v6_local`.
- **Fédération IPv6** : `fedlink::Policy::denies` autorise le trafic IPv6 public vers une sortie partagée (`exit_ok && own_ip6.is_some()`) et conserve les DNS IPv6 publics ; `RouteSink::set_routes6` installe dans le système les sous-réseaux ULA `/64` des meshes voisins ayant au moins un pair accepté.
- **Plateformes et CLI** : sous Linux, la table `5274` pose `ip -6 route replace default dev <if>` quand `ExitRouting.v6` est vrai et `unreachable default` sinon ; sous Android 13+, `exit_json_with_v6` fournit `includeV6: ["::/0"]` et `excludeV6` (`lan_exclusions6`, scindant `fc00::/7` autour du `/48` ULA du mesh) ; sous Windows et macOS, `exit_client_supported()` active `mesh exit use` avec les routes `0.0.0.0/1` + `128.0.0.0/1` et `::/1` + `8000::/1`. CLI `mesh ipv6 on|off|status`.
- **Tests** : `cargo clippy --workspace --all-targets -- -D warnings` propre ; `cargo test --workspace` : 427 tests OK, 0 échec.

## FROST 2 sur 3 branché à l'autorité, parts de secours, étiquettes par appareil, data plane multi-cœurs et optimisations Android (2026-11-27, Contrats v37)

- **FROST branché à l'autorité (`L1`)** : `mesh_node::frost` (`FROST_SHARE_FILE` `0600` hors `STATE_FILES`, `FROST_PUBLIC_FILE` dans `STATE_FILES`, `AuthCmd::PreSigned` préparé par `presign_cmd` sur le leader avant `submit` pour que toutes les répliques Raft convergent sans détenir `authority/authority.key`). `mesh frost dkg`, `mesh frost backup-share` (RTS `backup_deltas`/`backup_sigma`/`backup_share`), `mesh frost status` et `mesh recover --with-shares <part1.toml> <part2.toml>` (reconstruit `authority/ipam.toml`, `revocations.toml`, `authority/federation.toml` et signe un nouveau `context.toml` de version `v + 1` depuis le dernier contexte signé d'un membre, sans réenrôler aucun appareil).
- **Étiquettes (`tag:<nom>`, `N10`)** : `mesh_core::{TAG_PREFIX, is_tag, normalize_tag}`, `mesh tag <nœud> <tag> [--remove]` (`mesh_node::set_tag`, hérité par les pods relancés dans `k8s::replace_by_name`), filtrage dans `services::peer_allowed`, `mesh_web::files` (`files_allow`) et `Exports::covers_node`.
- **Multi-cœurs Linux (`P1.3`), reprise de téléchargement (`L2 F1`) et migration dans `mesh meshes` (`L3 F7`)** : `CryptoPool` et `partition_by_peer` dans `pump/linux.rs` (`RUST_MESH_WORKERS`, zéro-copie conservé en mono-pair) ; `files_client::get_with_resume` (`Range: bytes=<offset>-` sur `<dest>.part`, HTTP 206) ; `MeshInfo.migration` affiché dans `mesh meshes`.
- **Android (`N7`, `L4 S2`)** : `WifiLock` `WIFI_MODE_FULL_LOW_LATENCY` dans `MeshVpnService.kt`, device flow OIDC (`nativeJoinPrompt` / `nativeJoinCancel` + dialogue Keycloak dans `MainActivity.kt`), interrupteur IPv6 (`nativeSetIpv6`) et affichage du diagnostic NAT (`nat_type`, `public_endpoints`).
- **Perçage direct IPv6, routes LAN sur Android en 4G et refonte UI/UX Tailscale (`0.10.1`, Contrats v22 / v37)** :
  - `protect_fd(s.as_raw_fd())` ajouté sur `probe4` et `probe6` dans `mesh_dataplane::local_endpoints`, envoi immédiat d'un `Hello` UDP vers les `local_endpoints` lors d'un `Hello` relayé + `format_handshake_initiation(out, true)` dans `State::handle_hello`, et `hostNetwork: true` + `dnsPolicy: ClusterFirstWithHostNet` restaurés sur `StatefulSet/rust-mesh` dans k3s (avec autorisation des IP VTEP `flannel.1` `10.42.x.0/32` sur le port 8083 de `NetworkPolicy/rust-mesh-admission`).
  - `AndroidRoutes` (`RouteSink` dans `mesh-android`) + persistance `peer-routes.txt` + inclusion dans `routes` et dans `keep` (`exit_json_with_v6`) + surveillance dynamique des routes dans `MeshVpnService.kt` pour garantir l'accès à `192.168.60.0/24` (`*.priv.mortier.live`) depuis Android en 4G avec ou sans nœud de sortie.
  - Refonte UI/UX façon Tailscale Admin Console sur la console web (`pages.rs`, `console.rs` avec `POST /api/console/nodes/{node}/tag`) et sur l'application Android (`MainActivity.kt` en version `0.10.2`–`0.10.6` : barre supérieure 9 points précédée d'un `statusBarSpacer` ajusté aux `WindowInsets` edge-to-edge SDK 35, déplacement de `window.insetsController` après `setContentView` contre le `NullPointerException` `DecorView` sous Android 16/OxygenOS, onglets `Machines | Trafic & Carte | Fichiers | Ce réseau` dans un `HorizontalScrollView` compact avec largeur mesurée de soulignement éliminant l'espace vide sous la barre supérieure, connexion VPN automatique après `join()`/`createMesh()`, bouton bleu `Add device ▾`, bandeau `Cet appareil` + `Exit Node ▾`, recherche + `Filters ▾`, table `MACHINE / ADDRESSES ⓘ / VERSION / •••`, conservation de `peer-routes.txt` à l'arrêt dans `AndroidRoutes::set_routes` et permission `WAKE_LOCK`, filtrage `filter_underlay_eps` / `is_underlay_endpoint` dans `state.rs`, `FWMARK = 0x1274` hors `KUBE-MARK-MASQ 0x4000` et règles `iptables`/`ip6tables FORWARD ACCEPT` sur `mesh0` dans `linux.rs`, attribution de `MESH_INIT_ROUTES` aux 3 répliques `MESH_RAFT_PEERS` avec bascule automatique sur pair connecté, perçage IPv6 global continu tant que `on_relay`, pipelines GitHub Actions CI/Release/Pages et mises à jour Renovate).

## 1.0.0 : finalisation, durcissement CI/tests et documentation complète (2026-12-01)

- **CI sécurité & SBOM** : création de `rust-mesh/deny.toml` (licences compatibles GPL-3.0-or-later vérifiées via `cargo metadata`), ajout de `.github/workflows/security.yml` (`cargo-audit`, `cargo-deny`, `gitleaks`, `Trivy`), génération automatique d'un SBOM CycloneDX (`rust-mesh-vX.Y.Z-sbom.cdx.json`) dans `.github/workflows/release.yml` (avec détection dynamique de la version depuis `Cargo.toml` en `workflow_dispatch`), et correction de `.github/workflows/pages.yml` (retrait du déclencheur `tags: ['v*.*.*']` rejeté par la protection d'environnement `github-pages`).
- **Tests de robustesse** :
  - `crates/mesh-proto/tests/fuzz_protocol.rs` : fuzzing déterministe (2 000+ paquets aléatoires/CBOR extrêmes, troncatures exhaustives, mutation bit à bit de tous les types de messages signés) sur l'ensemble des parseurs publics + `ContextAssembler` + `relay::decode_hello`.
  - `crates/mesh-raft/tests/cluster.rs::partition_reseau_minorite_isolee_puis_reunion_sans_divergence` : isolation réseau réelle du leader (1 vs 2 via proxy TCP coupable à la volée), élection d'un nouveau leader et admissions sur la majorité, absence de split-brain, puis convergence exacte de l'IPAM et de la version de contexte à la reconnexion.
- **CLI Windows & journaux** : `SetConsoleOutputCP(65001)` sous `#[cfg(windows)]` et `.with_ansi(std::io::stderr().is_terminal())` dans `mesh-agent/src/main.rs`.
- **Kubernetes & documentation** : migration des annotations MetalLB (`metallb.universe.tf/*` → `metallb.io/*`) et image `:1.0.0` dans `docker/k8s/rust-mesh.yaml` ; synchronisation complète de tous les fichiers Markdown du dépôt et du site vitrine `docs/site/index.html`.
