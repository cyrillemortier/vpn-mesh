# Suivi d'avancement — rust-mesh

Référence : `../mesh-rust-note-cadrage.md`. Contrats d'API : `docs/CONTRACTS.md`.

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

## Limites connues

- `parse_handshake_anon` fait un DH avant la vérification mac1 du rate limiter : risque CPU en cas de flood d'initiations.
- Pas de suppression des pairs inactifs (seulement à l'expiration du cert). Révocation : liste de 200 entrées max, autorité unique (voir Contrats v3).
- Hello signé mais non chiffré : métadonnées visibles sur le réseau.
- IPv6 ignoré. Pas de punch coordonné (les deux côtés envoient périodiquement, ce qui suffit pour un NAT « cone »).
- Windows : pas encore de gestionnaire de service SCM. macOS et Windows : le subnet router n'est pas implémenté.
- Android : les routes des sous-réseaux des pairs ne sont connues qu'à l'établissement du VPN.

## Bloquants environnement

- gcc est installé. La cross-compilation demande les toolchains des cibles, car `ring`, dépendance de boringtun, compile du C :
  `mingw64-gcc` pour Windows, le NDK Android avec `cargo-ndk`, et un Mac ou osxcross pour macOS.

## TODO obligatoires — performance du data plane (voir docs/benchmark-debit.md)

1. **P1.1** Batching `sendmmsg`/`recvmmsg` + lecture TUN par lots : objectif ≥ 1 Gbit/s. **FAIT (2026-11-23)** : porté, voir benchmark-debit.md.
2. **P1.2** Offload TSO/GSO/GRO (tun-rs `offload(true)`, `UDP_SEGMENT`) : objectif ≥ 2,5 Gbit/s. **FAIT (2026-11-23)** : 3,1-3,5 Gbit/s mesurés dans le produit.
3. **P1.3** Plusieurs cœurs (pipeline TUN → workers crypto → UDP) : objectif ≥ 5 Gbit/s.

Point de départ : 0,62 Gbit/s, 1 cœur saturé (WireGuard kernel : 2,81 Gbit/s). Banc : `unshare -rn bash scripts/bench-throughput.sh`.

## Prochaines étapes

1. Cross-check Windows (`rustup target add x86_64-pc-windows-gnu` + `sudo dnf install mingw64-gcc`) et Android (NDK).
2. Test réel sur 2 machines Linux du LAN, puis 4G vers homelab avec un pair public servant de rendez-vous.
3. Contrôler le coût du flood de handshakes (mac1 avant DH).
4. Phase 2 : Bootstrap API + Cloudflare Tunnel, JoinTicket multi-seeds (Keycloak OIDC : fait côté enrôlement, voir Contrats v4).
5. Phase 3 : voters/Raft (openraft), révocation répliquée, rotation de la clé d'autorité.
6. Phase 4 : NAT traversal avancé (punch coordonné, keepalive adaptatif, diagnostics).

## 0.3.0 en cours (repris le 2026-11-24, arrêt volontaire pour économiser la fenêtre d'usage)

**Fait et commité** : fail fast WireGuard (mac1/cookies avant DH) et enrôlement ; Contrats v8 (invariant) ;
**point 1, moitié WSS** : `crates/mesh-web/src/relay_ws.rs` (`RelayHub`, `relay_ws_router`, `build_hello`), route `/relay` fusionnée au serveur
`MESH_RELAY_ADDR` si `MESH_RELAY_WS=on` (`serve_relay_with_ws`, câblé dans `mesh-daemon`). Ordre des vérifications : limite IP -> taille (4096 o) -> décodage ->
fraîcheur ±30 s -> certificat (signature autorité, mesh, expiration) -> CRL (relue depuis `revocations.toml`) -> signature du défi -> nonce (mémorisé APRÈS la signature, cache borné 8192).
Premier message sous 2 s sinon fermeture ; échec = fermeture 1008, log `debug`. Trames `[node_id dest:16][charge <= 2048]` -> livrées `[node_id src:16][charge]` ; 2 sessions/nœud,
file 64, débit 4 Mio/s, inactivité 120 s. Crochet `RelayHub::set_forward(Fn(dest, src, payload) -> bool)` prévu pour le relais par l'UDP du mesh (NON câblé).
Tests : 4 unitaires `relay_ws` (chaque rejet, aucune session/nonce créé, 1000 rejets < 100 ms, quotas, trames opaques, WS de bout en bout, rejet < 100 ms, silence fermé à ~2 s).
**Point 4 FAIT** : `crates/mesh-daemon/src/k8s_leader.rs` (Lease coordination.k8s.io/v1 par ureq+rustls, bail 15 s, renouvellement 5 s, label `rust-mesh.mortier.live/leader`),
RBAC et variables dans `docker/README.md`. Tests unitaires avec faux client Kubernetes (prise, renouvellement, expiration, conflit 409, horodatage RFC 3339). Non testé contre un vrai cluster (interdit).

**Reste (prochaine étape précise : point 2)** :
1. Client WSS dans le moteur : tâche tokio dans `mesh-dataplane` (ou crate dédié) avec `tokio-tungstenite` + rustls, URL `MESH_RELAY_URL` / champ d'enrôlement `relay_url`
   (`/api/info` + bundle), envoi de `build_hello(identity, cert, mesh_id, now)` (déplacer `ClientHello`/`build_hello` dans `mesh-proto` pour que le client n'importe pas `mesh-web`), attente de `OK`, reconnexion avec backoff.
2. Chemin `relay` dans `State` : adresse virtuelle par pair `240.0.x.y:port` (dérivée de l'index du pair) utilisée comme endpoint boringtun ; `PacketIo::udp(dst)` dont `dst` est dans 240.0.0.0/16
   -> trame WSS `[node_id pair][paquet]` ; trame entrante `[src][paquet]` -> `on_udp(virtuelle(src), paquet)`. Activation si aucun handshake direct en N s (ex. 8) ou aucun seed UDP joignable ; désactivation dès qu'un handshake direct aboutit (`on_roam`).
   `path_kind` : `relay` pour 240.0.0.0/16 ; `Status`/`PeerDto`/topologie/UI Android (couleur dédiée dans `MeshMapView`) à étendre ; `docs/CONTRACTS.md` v8 à compléter.
3. Relais par le mesh : annoncer dans le Hello les `node_id` accrochés (`RelayHub::attached_nodes`) ; message de contrôle `RelayFrame` porté par UDP entre pods ; câbler `set_forward`.
4. Perçage coordonné : message `PunchRequest{observed_addr, local_endpoints}` échangé via le relais, puis envoi simultané de Hello/initiations des deux côtés ; bascule `direct` automatique, relais conservé en secours.
5. `scripts/e2e-relay-ws.sh` (`unshare -rn`, nft/iptables dans le netns de C pour couper l'UDP vers A/B), non-régression des e2e (portal, topology, relay), `bash scripts/build-android.sh`.
Bilan : `cargo clippy --workspace --all-targets -- -D warnings` propre ; `cargo test --workspace` : 98 tests OK (25 lignes `test result`).
