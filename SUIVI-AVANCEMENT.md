# Suivi d'avancement — `rust-mesh`

**Référence :** [Note de cadrage](mesh-rust-note-cadrage.md)
**Dernière mise à jour :** 24 novembre 2026 (0.4.0 : autorité Raft chiffrée au repos ; 0.3.2 : remplacement d'identité à l'enrôlement, pairs hors ligne, nom public par mesh ; voir `rust-mesh/PROGRESS.md`)
**Code :** [`rust-mesh/`](rust-mesh/) · détails techniques : [`rust-mesh/PROGRESS.md`](rust-mesh/PROGRESS.md)

Légende : ✅ fait et testé · 🟢 fait, pas encore testé en conditions réelles · 🟡 en cours · ⬜ pas commencé · ➖ sans objet pour l'instant

---

## 1. Vue d'ensemble

| Phase | Intitulé | Avancement | État | Commentaire |
|:---:|---|---|:---:|---|
| 0 | Spikes techniques | `█████░░░░░` 55 % | 🟡 | WireGuard depuis Rust, TUN et nftables sont validés. Le NAT 4G/CGNAT n'a pas encore été testé, alors que c'est le risque n°1. |
| 1 | Mesh minimal Linux | `██████████` 100 % | ✅ | 2 puis 3 nœuds, ping via le tunnel et découverte par rendez-vous, validés en namespaces réseau. |
| 2 | Bootstrap / admission | `███████░░░` 70 % | 🟡 | Invitation en ligne, démon « à la Tailscale » et **Keycloak OIDC** (device flow) validés en e2e. Cloudflare et le QR code ne sont pas faits. |
| 3 | Résilience distribuée | `███░░░░░░░` 30 % | 🟡 | Révocation et renouvellement des certificats faits, testés en e2e. Pas encore de Raft : l'autorité reste le fondateur. |
| 4 | NAT traversal | `██░░░░░░░░` 20 % | 🟡 | Mécanismes de base en place (≈ STUN via les pairs, hints). Pas de punch coordonné. |
| 5 | Routage avancé | `██░░░░░░░░` 25 % | 🟡 | Le subnet router Linux est fait. Exit node, DNS et IPv6 restent à faire. |
| 6 | Clients desktop / mobile | `█████░░░░░` 50 % | 🟡 | Linux est OK. Windows est compilé, en test en VM. Android est en build. macOS n'est pas compilé. |
| 7 | Durcissement | `█░░░░░░░░░` 10 % | ⬜ | 29 tests et un banc de débit. Pas de fuzzing ni de tests de partition. |
| — | Livraison (CI/CD) | `███░░░░░░░` 30 % | 🟡 | Les workflows Gitea Actions et Harbor sont écrits. Le dépôt n'est pas encore créé. |

```mermaid
%%{init: {"theme": "neutral"}}%%
xychart-beta
    title "Avancement par phase (%)"
    x-axis ["P0 Spikes", "P1 Mesh", "P2 Admission", "P3 Résilience", "P4 NAT", "P5 Routage", "P6 Clients", "P7 Durcis.", "CI/CD"]
    y-axis "%" 0 --> 100
    bar [55, 100, 70, 30, 20, 25, 55, 15, 30]
```

---

## 2. Détail par phase

### Phase 0 — Spikes techniques (§40)

| # | Spike | État | Commentaire |
|:---:|---|:---:|---|
| 1 | WireGuard piloté depuis Rust | ✅ | Userspace (boringtun), même code sur les 4 OS. Le kernel Linux est reporté (ADR 1). |
| 2 | TUN / backend userspace | ✅ | `tun-rs` : `mesh0` sous Linux, wintun sous Windows, utun sous macOS, fd VpnService sous Android. |
| 3 | Hole punching entre deux NAT réels | ⬜ | **Prioritaire.** Validé seulement en LAN simulé. |
| 4 | 4G/5G ↔ fibre homelab | ⬜ | **Prioritaire.** |
| 5 | Control plane QUIC | ➖ | Remplacé par des messages UDP signés, multiplexés sur le socket WireGuard. |
| 6 | OIDC Keycloak | ✅ | Keycloak 26 de test, alice admise et bob refusé. Le tunnel continue de fonctionner quand Keycloak est coupé. |
| 7 | JoinTicket signé | ✅ | Invitation `rminv1.` signée par l'autorité, à usages limités, testée en e2e. |
| 8 | Passage Wi-Fi → 5G | ⬜ | Le roaming d'endpoint existe, mais n'a pas été testé sur un vrai changement de réseau. |
| 9 | Routage `0.0.0.0/0` via un pair | ⬜ | |
| 10 | nftables sans collision Docker/K8s | 🟢 | Table dédiée `inet rust_mesh`. Le `DROP` de la chaîne FORWARD de Docker peut encore bloquer le trafic : à tester. |

### Phase 1 — Mesh minimal Linux

| Élément | État | Commentaire |
|---|:---:|---|
| Identité device Ed25519 | ✅ | Clé générée localement, fichier en 0600. |
| Clé WireGuard séparée | ✅ | Liée à l'identité par le certificat de membre. |
| Membership signé | ✅ | Certificat signé par l'autorité, sans canonicalisation : la signature porte sur les octets CBOR exacts. |
| WireGuard P2P | ✅ | Ping ~1 ms entre namespaces. |
| Découverte via un pair rendez-vous | ✅ | C ne connaît que B, apprend A par B, puis se connecte **directement** à A. |
| `mesh status` | ✅ | Pairs, endpoint, handshake, octets RX/TX. |
| Routage CIDR | 🟢 | Routes de sous-réseau approuvées dans le certificat. |
| Légèreté | ✅ | Binaire de 3 Mo, **5,7 Mio de RAM** au repos (objectif < 30-50 Mio). |
| Débit | ✅ | **~3,4 Gbit/s** sous Linux (offload + GSO/GRO + 2 threads), contre 0,62 avant. ≈ 95 % du WireGuard kernel. Voir le [banc](rust-mesh/docs/benchmark-debit.md). |

### Phase 2 — Bootstrap / admission

| Élément | État | Commentaire |
|---|:---:|---|
| Admission hors ligne (`request` / `admit` / `join`) | ✅ | Tokens à copier-coller. |
| Invitation en ligne (`mesh join rminv1…`) | ✅ | Expiration, usages limités (une invitation épuisée est refusée), rate limit. Testé en e2e. |
| JoinTicket multi-seeds | ✅ | Seeds inclus dans l'invitation, plus `MESH_SEEDS`. |
| Démon persistant + `mesh up` / `mesh down` | ✅ | Socket IPC (groupe `rust-mesh`), état mémorisé au redémarrage. Testé en e2e. |
| Keycloak OIDC | ✅ | Device flow comme `tailscale login`, JWT vérifié (JWKS), politique par groupe. Le propriétaire est inscrit dans le certificat. Testé en e2e sur un Keycloak de test (Docker). |
| Bootstrap API + Cloudflare Tunnel | ⬜ | Condition du critère « aucun port ouvert ». |
| QR code | ⬜ | Le partage de l'invitation par lien et intent Android est prévu. |
| Admission `pending` / quarantaine | ⬜ | |
| Délégation d'invitation à un membre | ⬜ | Seule l'autorité invite aujourd'hui. |

### Phase 3 — Résilience distribuée

| Élément | État | Commentaire |
|---|:---:|---|
| Voters / consensus (Raft) | ⬜ | |
| Élection de leader | ⬜ | |
| Snapshots / deltas d'état | ⬜ | |
| Révocation | ✅ | `mesh revoke` : liste de révocation signée et versionnée, propagée par les Hello. Le pair est coupé en quelques secondes, et un nœud révoqué s'arrête. Testé en e2e. |
| Renouvellement des certificats | ✅ | Certificats à durée limitée (`--cert-ttl`), renouvelés automatiquement à 2/3 de leur vie. Testé en e2e avec un TTL de 60 s. |
| Gossip de l'état éphémère | 🟢 | Hints d'endpoints dans les Hello (base du gossip). |

### Phase 4 — NAT traversal

| Élément | État | Commentaire |
|---|:---:|---|
| Endpoint observé (≈ STUN) | ✅ | `observed_addr` renvoyé par les pairs. |
| Endpoints LAN annoncés | ✅ | |
| Hints de rendez-vous | ✅ | |
| Hole punching coordonné | ⬜ | Aujourd'hui, chaque côté tente périodiquement, ce qui suffit pour un NAT « cone ». |
| Keepalive adaptatif | ⬜ | Fixe à 25 s. |
| Diagnostics NAT (`mesh debug nat`) | ⬜ | |
| Relay optionnel | ⬜ | Hors MVP. |

### Phase 5 — Routage avancé

| Élément | État | Commentaire |
|---|:---:|---|
| Subnet router Linux | 🟢 | `ip_forward` et masquerade nftables, restaurés à l'arrêt. |
| Subnet router Windows / macOS | ⬜ | |
| Exit node | ⬜ | |
| Fail-open / fail-closed | ⬜ | |
| DNS mesh | ⬜ | |
| IPv6 | ⬜ | Ignoré pour l'instant. |

### Phase 6 — Clients

| Plateforme | Cœur | Service / démon | Interface | Build | Test réel |
|---|:---:|:---:|:---:|:---:|:---:|
| **Linux** | ✅ | 🟢 systemd + `install.sh` | ✅ CLI · 🟢 module waybar/polybar (`~/git/homelab/polybar-rust-mesh`) | ✅ | ✅ namespaces |
| **Docker (GitOps)** | ✅ | ✅ variables `MESH_*` (e2e) | ✅ CLI | 🟢 Dockerfile | ⬜ |
| **Windows** | ✅ | 🟢 service `RustMesh` | 🟢 systray | ✅ 3 exe cross-compilés | ✅ VM : ping + TCP via le tunnel ([note](rust-mesh/docs/test-windows.md)) |
| **Android** | ✅ | 🟢 VpnService | 🟡 UI | 🟡 APK via Docker | ⬜ |
| **macOS** | ✅ | 🟢 plist launchd | ✅ CLI | ⬜ | ⬜ |

### Phase 7 — Durcissement

| Élément | État | Commentaire |
|---|:---:|---|
| Tests unitaires (signatures, falsification, rejeu) | ✅ | 29 tests, clippy propre. |
| Tests e2e automatisés | ✅ | Scripts en namespaces : 2 nœuds, 3 nœuds, invitation en ligne. |
| Fuzzing du protocole | ⬜ | |
| Tests de partition / révocation | ⬜ | |
| SBOM, builds reproductibles, signature des binaires | ⬜ | |
| Protection contre le flood de handshakes | ⬜ | Limite connue : un calcul DH a lieu avant la vérification anti-flood. |

---

## 3. TODO obligatoires (engagés, pas « nice to have »)

| ID | Tâche | État | Objectif | Référence |
|:---:|---|:---:|---|---|
| **P1.1** | Data plane : traitement par lots `sendmmsg` / `recvmmsg` (+ TUN par lots) | ✅ porté dans le produit | ≥ 1 Gbit/s | [banc de débit](rust-mesh/docs/benchmark-debit.md) |
| **P1.2** | Data plane : offload TSO/GSO/GRO (tun-rs `offload(true)`, `UDP_SEGMENT`) | ✅ porté : **~3,4 Gbit/s** (×5,5), ≈ 95 % du kernel, Linux. Repli automatique ailleurs | ≥ 2,5 Gbit/s (niveau du kernel) | idem |
| **P1.3** | Data plane : plusieurs cœurs (pipeline TUN → workers crypto → UDP, multi-queue) | 🟡 spike non concluant : instable, CPU +80 %. À reprendre après le portage | ≥ 5 Gbit/s | idem |

Ordre imposé : P1.1 → P1.2 → P1.3. On relance `scripts/bench-throughput.sh` après chaque étape. Les retransmissions doivent tendre vers 0, et les tests e2e doivent rester verts.

Mesure de départ (i7-1265U) : rust-mesh **0,62 Gbit/s**, WireGuard kernel **2,81 Gbit/s**, veth brut 27 Gbit/s. **Après portage de P1.1 et P1.2 : ~3,4 Gbit/s** (kernel 3,5-3,6 dans les mêmes runs). Il reste P1.3 (plusieurs cœurs) et l'optimisation des chemins Windows, macOS et Android.

---

## 2 bis. Feuille de route des versions (décidée le 2026-11-24)

| Version | Contenu | État |
| --- | --- | --- |
| 0.1.0 | Première release : Linux x86_64/arm64, Windows, DMG macOS, APK ; image Harbor ; déploiement k3s (autorité + 2 membres) | ✅ publiée |
| 0.2.0 | Serveur HTTP du démon : page de statut par nœud (IP mesh), portail d'enrôlement (QR code, liens d'invitation par mail, `mesh.priv.mortier.live` derrière Keycloak, `mesh.mortier.live` public restreint) ; topologie du mesh (liens annoncés dans le Hello) et **état des liens** sur la carte (Android et web, nœud local sélectionné par défaut) ; Android : liens App Links, bouton « Scanner un QR code » | 🟡 en cours |
| 0.2.1 | **QR code généré depuis l'app Android** (code demandé à l'autorité par le mesh, droit « inviter » inscrit dans le certificat) ; **QR multi-entrées** (relais direct par le téléphone sur le LAN, puis URL privée, puis publique, même code) ; **une seule URL servie par les 3 pods k3s** (un membre relaie l'enrôlement à l'autorité par le mesh) | ⬜ planifiée |
| plus tard | Enrôlement par **Bluetooth LE** (sans réseau commun) ; phase 3 **Raft** (plusieurs voters capables d'admettre : vraie réplication) | ⬜ |

## 3 bis. Évolutions futures (backlog produit)

| ID | Fonction | Principe | Pré-requis |
|:---:|---|---|---|
| **F1** | **Transfert / synchronisation de fichiers P2P** (type Taildrop / Syncthing) | Envoi de fichiers entre nœuds du mesh, directement en P2P via le tunnel. Synchronisation de dossiers. | Data plane optimisé (P1), identité des nœuds (✅) |
| F1.a | Compression **au niveau applicatif** (zstd) | La compression est faite dans le service de transfert, **pas dans le tunnel**. Grand contexte, seuls les fichiers compressibles sont compressés, pas de fuite de type VORACLE. | F1 |
| F1.b | Reprise sur coupure, déduplication par blocs | Fichiers découpés en blocs hachés. Seuls les blocs manquants sont renvoyés. | F1 |
| **F0** | **Capacités par nœud** (socle des services ci-dessous) | Chaque nœud déclare les services qu'il **offre** (fichiers, nœud de sortie, SSH, écran…), choisis dans l'**interface web de configuration** du nœud ou par argument / variable d'environnement (`MESH_CAPABILITIES=files,ssh`, GitOps). Désactivé par défaut. L'autorité inscrit dans le certificat qui a le droit d'**utiliser** chaque capacité (groupes Keycloak, propriétaire), comme les routes : un nœud ne peut pas s'accorder un droit lui-même. | Certificats (✅), OIDC (✅), interface web de configuration (à faire) |
| F1.c | Exploration des dossiers de l'hôte | Parcourir, télécharger et déposer des fichiers sur un nœud distant, dans les dossiers qu'il expose (racines déclarées, lecture seule ou lecture/écriture). Depuis l'app Android, le bureau et le web. | F0, F1 |
| **F2** | **Nœud de sortie** (exit node) | Un nœud qui l'offre fait sortir tout le trafic Internet d'un client par sa propre connexion (Wi-Fi public, 4G à l'étranger). Route `0.0.0.0/0` approuvée par l'autorité, NAT côté nœud de sortie, DNS. Était déjà le critère MVP 11. | F0 |
| **F3** | **SSH par le mesh** | Accès shell aux nœuds qui l'offrent, authentifié par l'identité mesh (certificat + propriétaire Keycloak) au lieu de clés SSH à distribuer ; journal des sessions. | F0 |
| **F4** | **Partage d'écran et prise de contrôle à distance** | Voir l'écran d'un nœud et, si la capacité l'autorise, le piloter (clavier, souris, toucher) : assistance familiale, PC sans écran. Vidéo encodée (H.264/AV1) dans le tunnel ; consentement visible côté hôte selon le réglage. Bureau (Linux Wayland/X11, Windows, macOS) puis Android. | F0, débit (P1) |

| S1 | Lier le jeton OIDC à la demande (anti-rejeu : `iat` récent + `jti` à usage unique, ou DPoP) | Un jeton volé + une invitation valide permettent aujourd'hui d'enrôler un autre appareil | Keycloak ✅ |
| S2 | UI Android pour le device flow OIDC (afficher l'URL et le code, ouvrir le navigateur) | `nativeJoinInvite` ne fait encore qu'écrire le code sur stderr | Keycloak ✅ |
| S3 | Brancher le vrai Keycloak du homelab (CA privée, HTTPS) | Seul le Keycloak de test est validé | — |

Décision : **le tunnel ne compresse pas** (comme WireGuard, Tailscale et NetBird). C'est inutile sur un trafic déjà chiffré ou compressé, risqué (attaques CRIME, BREACH, VORACLE) et coûteux en CPU. La compression viendra avec F1, côté application.

---

## 4. Critères de succès du MVP (§41)

| # | Critère | État |
|:---:|---|:---:|
| 1 | Trois machines Linux forment un mesh | ✅ en namespaces, ⬜ sur de vraies machines |
| 2 | Aucun port publié sur le homelab | ⬜ |
| 3 | Un nouveau device distant atteint le bootstrap via Cloudflare | ⬜ |
| 4 | Il s'authentifie via Keycloak | ✅ e2e (Keycloak de test) |
| 5 | Il obtient une identité de membre | ✅ |
| 6 | Cloudflare sort du chemin une fois WireGuard établi | ➖ |
| 7 | Un changement de leader n'interrompt pas le trafic P2P | ⬜ |
| 8 | Un device peut en inviter un deuxième | 🟡 l'autorité seulement |
| 9 | L'invitation fonctionne via l'inviteur ou un autre seed | ✅ multi-seeds |
| 10 | Accès à un subnet privé | 🟢 |
| 11 | Utilisation d'un exit node homelab | ⬜ |
| 12 | La révocation coupe effectivement le membre | ✅ testé en e2e |
| 13 | Une perte de Cloudflare n'interrompt pas le mesh formé | ✅ par construction |

**Score : 6 critères atteints sur 13, 2 en cours.**

---

## 5. Commentaire

**Le socle est solide et léger.** Le data plane, l'identité, les certificats et la découverte via un pair rendez-vous fonctionnent de bout en bout. Le tout tient dans un binaire de 3 Mo qui consomme moins de 6 Mio de RAM. Le choix d'un WireGuard **userspace unique** (boringtun) pour les 4 OS s'écarte légèrement de la note, qui privilégiait le kernel Linux. En contrepartie, un seul code tourne partout et la compilation Windows a marché du premier coup. Le backend kernel reste une optimisation possible si les débits Linux deviennent un sujet.

**Les clients avancent en parallèle :** Windows avec un service et un systray, Android avec une UI et un APK, Docker configurable en GitOps, la CI Gitea qui pousse vers Harbor. On aura bientôt un produit utilisable au quotidien sur le LAN et entre machines joignables.

**L'essentiel de la valeur de la note reste devant nous.** Trois points doivent guider la suite :

1. **Le risque n°1 n'est pas encore levé.** La note le dit explicitement (§50) : le point à valider en premier est le P2P à travers de vrais NAT 4G/5G/CGNAT. Tous nos tests se sont faits sur un réseau simulé sans NAT. **Prochaine étape recommandée : téléphone en 4G vers le homelab, sans port ouvert.**
2. **Le critère « aucun port entrant » n'est pas atteint.** Il faut aujourd'hui un pair joignable en UDP. Il dépend du bootstrap Cloudflare (phase 2) et du hole punching coordonné (phase 4).
3. **Sécurité opérationnelle.** ✅ La révocation et le renouvellement automatique sont en place. Recommandation : des certificats de 30 jours (`mesh invite --cert-ttl 30d`).

**Ordre proposé pour les prochaines sessions :**

| Ordre | Chantier | Pourquoi |
|:---:|---|---|
| 1 | Intégration et tests (démon, Windows v2 en VM, APK) + premier push Gitea | Consolider ce qui est en cours |
| 1 bis | ~~P1.1 + P1.2~~ ✅ fait (3,4 Gbit/s). **P1.3 multi-cœurs** + batching sur les autres OS | Viser ≥ 5 Gbit/s, et un débit équivalent hors Linux |
| 2 | Test réel 4G ↔ homelab + diagnostics NAT | Lever le risque n°1 |
| 3 | Bootstrap Cloudflare + Keycloak | Critères MVP 2, 3 et 4 |
| 4 | Révocation, puis voters/Raft | Critères 7 et 12, sécurité |
| 5 | Exit node + DNS mesh + module waybar | Usage quotidien |
