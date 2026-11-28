# Suivi d'avancement — rust-mesh

**Page unique de l'avancement et du reste à faire.** Mise à jour : 27 novembre 2026.

| Pour… | Voir |
| --- | --- |
| Ce qui a changé, version par version | [CHANGELOG.md](CHANGELOG.md) |
| Les décisions d'architecture | ADR [infra-0037](https://archi.priv.mortier.live/) (rust-mesh), infra-0038 (portail et relais par le tunnel), infra-0039 (réplicas, FROST, nom public par mesh), infra-0040 (fédération, Keycloak optionnel), infra-0041 (cluster k3s double pile IPv4/IPv6 ULA) |
| Les protocoles et formats (v1 à v37) | [rust-mesh/docs/CONTRACTS.md](rust-mesh/docs/CONTRACTS.md) |
| Le journal technique (choix, tests, mesures) | [rust-mesh/PROGRESS.md](rust-mesh/PROGRESS.md) |
| Toute la documentation | [rust-mesh/docs/README.md](rust-mesh/docs/README.md) |

Légende : ✅ fait et testé en vrai · 🟢 fait, testé seulement en automatique · 🟡 en cours · ⬜ pas commencé

---

## 1. Où on en est

**Dernière version publiée : 0.10.6** (28/11/2026, dépôt renommé **`admin/vpn-mesh`** sur Gitea pour cohérence avec GitHub `cyrillemortier/vpn-mesh`) : **suppression de l'espace vide sous la barre supérieure Android et connexion VPN automatique dès `join`/`createMesh` (`MainActivity.kt`)**, **correctif crash Android 16/OxygenOS au démarrage (`MainActivity.kt` : `window.insetsController` après `setContentView`)**, **pipelines GitHub Actions (`ci.yml`, `release.yml`, `pages.yml`) et site vitrine GitHub Pages**, **bandeau de barre d'état Android edge-to-edge (SDK 35) corrigé**, **ouverture automatique d'`iptables`/`ip6tables FORWARD` sur `mesh0` (corrigeant le blocage Docker sur `gen8` / `rust-mesh-1`)**, **attribution de `192.168.60.0/24` et des zones DNS internes (`priv.mortier.live`, `lab.mortier.live`, `nuc.mortier.live`, `MESH_EXIT_DNS=192.168.60.201`) aux 3 répliques `rust-mesh-0/1/2`**, **bascule automatique relais WSS → IPv6 direct validée de bout en bout en 4G sur OnePlus `LE2113` (`[2a01:cb16:...]:51820`, RTT ~32 ms) avec accès direct aux ressources internes (`*.priv.mortier.live`, `*.nuc.mortier.live`, `*.lab.mortier.live`, `192.168.60.0/24`)**, **correction de la collision `FWMARK` (`0x5274` → `0x1274`) avec `KUBE-MARK-MASQ` (`0x4000`)**, **fusion des mises à jour Renovate**, **interface mobile Android refondue à l'identique de Tailscale**, **FROST 2 sur 3 branché à l'autorité**, **sortie IPv6 NAT66** et fédération IPv6, **étiquettes `tag:<nom>`**, **data plane Linux multi-cœurs**, **reprise de téléchargement** ; **console d'administration accessible seulement depuis le réseau local** (`https://6448624b-50fc-321b-3906-490dfca8a7b2.priv.mortier.live/`).

| Où | Version | État |
| --- | --- | --- |
| k3s : StatefulSet `rust-mesh-0/1/2` (3 votants Raft en mémoire en `hostNetwork: true`, nœuds de sortie double pile IPv4 + NAT66 IPv6 et routeurs `192.168.60.0/24`, GUA SLAAC `2a01:...` annoncée dans `local_endpoints`) | **0.10.4** | ✅ en service, console Tailscale-like sur le port 8084 (`6448624b-50fc-321b-3906-490dfca8a7b2.priv.mortier.live`), VIP MetalLB double pile `192.168.60.207–209` / `fd13:8e97:ae60:60::207–209` (`externalTrafficPolicy: Cluster`), DNS partagés `priv/lab/nuc.mortier.live=192.168.60.201` et `MESH_EXIT_DNS=192.168.60.201` |
| PC `latitude7330` (Linux, systemd) | **0.10.4** | ✅ `10.73.0.5` (`fd02:404c:5d2f::a49:5`), résolution `*.priv.mortier.live` via `mesh0` opérationnelle |
| Tablette Core-T4 (Android) | **0.10.6** | ✅ `10.73.0.6` (`fd02:404c:5d2f::a49:6`), connecté sans boucle de reconnexion, accès validé `archi.priv.mortier.live`, `gitea.nuc.mortier.live`, `ilo-gen8.lab.mortier.live` et `google.com` |
| OnePlus LE2113 (Android) | **0.10.6** | ✅ `10.73.0.7` (`fd02:404c:5d2f::a49:7`), connecté en **Direct IPv6** en 4G (`[2a01:cb16:...]:51820`, ~61 ms) avec accès complet à `*.priv.mortier.live`, `*.nuc.mortier.live`, `*.lab.mortier.live` et `google.com` |
| Windows, macOS | 0.4.1 (release) | 🟢 Windows testé en VM ; macOS jamais testé |

**Validé en conditions réelles le 24/11 :** tablette et téléphone **en 4G seule** enrôlés par `https://mesh.mortier.live`, joignables depuis le PC par le relais WSS (≈ 80 et 190 ms). Aucun port ouvert.

---

## 2. Avancement par domaine

| Domaine | Avancement | État | Ce qui est fait | Ce qui manque |
| --- | --- | :---: | --- | --- |
| Data plane | `██████████` 95 % | ✅ | WireGuard userspace (boringtun), 3,4 Gbit/s sous Linux (≈ 95 % du noyau), 6 Mio de RAM, chiffrement parallèle multi-cœurs par pair (`CryptoPool`, P1.3, contrats v37) | lots hors Linux |
| Identité, certificats, révocation | `██████████` 100 % | ✅ | Ed25519, CRL signée, renouvellement auto, une identité par appareil (0.3.2), étiquettes `tag:<nom>` par appareil (`mesh tag`, contrats v37) | — |
| Enrôlement | `██████████` 95 % | ✅ | codes 130 bits, QR, liens par mail, entrées `lan=` / `pub=`, inviter depuis Android, console locale (QR, rôles, révocation), rôles par défaut, fail fast, UI Android du device flow OIDC (contrats v37) | essai réel Bluetooth, royaume Keycloak dédié |
| Joignabilité (NAT, relais) | `████████░░` 80 % | ✅ | relais WSS par le tunnel, amorçage d'un appareil neuf, perçage coordonné, underlay IPv6 double pile, diagnostic NAT (affiché aussi sur Android, v37), reprise du direct à recul exponentiel | retour en direct jamais observé en 4G (CGNAT) : à essayer sur deux Android (IPv6 d'abord) |
| Résilience (Raft, FROST) | `█████████░` 90 % | 🟢 | Raft 3 réplicas **en mémoire**, promotion des votants, contexte signé porté par chaque appareil, **FROST 2 sur 3 branché à la signature de l'autorité** (`AuthCmd::PreSigned`, aucune clé complète dans l'instantané), `mesh frost dkg|backup-share|status`, `mesh recover --with-shares` (contrats v37) | essai réel à 3 votants avec rotation de la clé du mesh `homelab` |
| Routage | `█████████░` 90 % | ✅ | sous-réseau `192.168.60.0/24` ✅ ; nœud de sortie ✅ Linux et ✅ Android (testés le 25/11 par `homelab-k3s`), IPv6 par la sortie (NAT66, répartition, fédération) et client de sortie Windows/macOS 🟢 (contrats v36) | essais réels DNS mesh, IPv6 et Windows/macOS |
| Clients | `████████░░` 80 % | ✅ | Linux, Android (testé en 4G, `WifiLock` faible latence en veille et interrupteur IPv6, contrats v37), k3s/Docker ; Windows en VM | macOS réel |
| Livraison | `██████████` 100 % | ✅ | CI parallèle (z640 + gmktec), releases 4 OS, image Harbor, ArgoCD, APK signé par le keystore de Vaultwarden | — |
| Capacités (fichiers, écran, SSH) | `██████░░░░` 60 % | 🟡 | F0 (`node.toml`, `mesh share`), F1 (fichiers : serveur sur l'IP mesh, CLI `mesh files` avec reprise automatique `.part` HTTP 206, écran Android, filtrage `tag:<nom>`), F3 (SSH : annonce, filtre, `mesh ssh`) et F4 (écran : VNC/RDP, `ServiceGuard`, `mesh screen`, bouton Android) en code (0.9.0 / v37) | essais réels, écran d'Android (MediaProjection) |
| Fédération de meshes | `████████░░` 80 % | 🟢 | F1 multi-mesh (`meshes/<uuid>/`, état de migration dans `mesh meshes`, v37), F2 accords signés + console, F3 confiance croisée + F4 sorties partagées (IPv4 et IPv6 v36), F5 flux + F6 Keycloak optionnel, F7 migration + relais WSS inter-mesh (0.9.0 / v36 / v37) | essai réel entre deux autorités / deux ingress |

```mermaid
%%{init: {"theme": "neutral"}}%%
xychart-beta
    title "Avancement par domaine (%)"
    x-axis ["Data plane", "Identité", "Enrôlement", "NAT/relais", "Résilience", "Routage", "Clients", "Livraison", "Capacités", "Fédération"]
    y-axis "%" 0 --> 100
    bar [95, 100, 95, 80, 90, 90, 80, 100, 60, 80]
```

---

## 3. Reste à faire

### 3.1 À faire par Cyrille (bloquant)

| # | Action | Pourquoi | Comment |
| :---: | --- | --- | --- |
| U1 | ✅ Révoquer les identités mortes | fait le 25/11/2026 : 5 identités révoquées (`908812f3`, `1e0028d6`, `065f83e2`, `ea8651ed`, `97ff8a9a`) | — |
| U2 | ✅ Secret `ANDROID_KEYSTORE_B64` | rangé dans Vaultwarden, synchronisé vers Gitea (`sync-targets`) | — |
| U3 | ✅ OnePlus réenrôlé le 25/11 (`10.73.0.6`) | — | — |
| U4 | ✅ Décidé : quorum Raft **en mémoire** + contexte de membres signé porté par chaque appareil + FROST avec parts de secours sur les appareils du propriétaire | travail 0.5.0 | voir § 3.2 |
| U5 | ❌ Supprimé par U4 | plus de clé d'état, plus d'invitation `authority` : promotion des votants par le quorum | — |
| U6 | ✅ Clos | le propriétaire a désinstallé l'application lui-même | — |

### 3.2 Prochaine version (0.5.0)

| # | Tâche | État | Dépend de |
| :---: | --- | :---: | --- |
| N1 | Déployer 0.4.1 sur l'autorité (Raft à un votant, import de l'état), instantané Longhorn `rust-mesh-avant-raft` pris | ✅ déployé ; instantané + sauvegarde `rust-mesh-avant-raft` terminés vers le Gen8 le 25/11 | image 0.4.0 |
| N2 | État Raft **en mémoire** répliqué par le quorum (`MESH_RAFT_STORAGE=memory`, tmpfs, sans volume) ; le contexte du mesh signé porté par chaque appareil remplace l'instantané de secours | 🟢 code et tests (0.5.0), pas déployé | U4 ✅ |
| N3 | Votants 2 et 3 : StatefulSet de 3 pods identiques (anti-affinité), promotion par le quorum ; retrait des membres et du Lease. Manifeste versionné : [rust-mesh/docker/k8s/rust-mesh.yaml](rust-mesh/docker/k8s/rust-mesh.yaml) ; **depuis 0.5.1 les pods 1 et 2 s'admettent seuls (N8) : plus de `kubectl exec`, plus d'invitation ni de Secret** ; **depuis 0.5.3 : ancre publique du mesh (ConfigMap), `OrderedReady`, `mesh ready`, PDB `minAvailable: 2` (voir incident du 2026-11-25, §4)** | 🟢 promotion et admission par jeton testées en cluster simulé ; manifeste à appliquer | N1, N2 |
| N4 | Tester le nœud de sortie : `homelab-k3s` en sortie, PC puis Android (`mesh exit use`) | ✅ Linux, ✅ Android | testé le 25/11 : `homelab-k3s` (0.4.1, après `mesh grant homelab-k3s exit` + redémarrage du pod) offre la sortie ; **PC** `latitude7330` : route `1.1.1.1 dev mesh0` table 5274, HTTPS 200 en 0,11 s, IP de sortie = IP publique du domicile, `mesh exit off` rétablit la route directe ; **tablette Android** (0.4.1) : sortie listée en ligne, direct, 31 ms, choisie, routes VPN `0.0.0.0/5…` (complémentaires, réseau local exclu) via `tun0`, ping 1.1.1.1 et 9.9.9.9 sans perte à travers la sortie, puis retour à aucune. L'auto-attribution du rôle avait demandé un redémarrage du pod, corrigé en 0.5.0 (rechargement du certificat) |
| N8 | Admission k8s par jeton de pod : les pods du StatefulSet s'admettent seuls avec leur jeton de compte de service projeté (TokenReview, audience `rust-mesh`, rôle `authority`, même nom et même IP après redémarrage, le fondateur relancé rejoint au lieu de fonder). Aucun secret stocké : plus de `MESH_INVITE`, plus de Secret, plus de Vaultwarden pour les pods (règle du propriétaire ; seul secret protégé futur : Keycloak). Contrats v14 | 🟢 code et tests (0.5.1, 3 votants + pod 0 relancé en cluster simulé) ; reste l'essai réel dans k3s (RBAC `tokenreviews`, DNS headless, NetworkPolicy) | N3 |
| N5 | Nom public `<uuid>.mortier.live` pour le mesh `homelab` (`MESH_PUBLIC_URL`, `MESH_PRIVATE_URL`) ; `mesh.mortier.live` et `mesh.priv.mortier.live` gardés en alias tant que des liens anciens circulent | ✅ 25/11 (homelab-k8s `portail.yaml`, sondes Gatus) | — |
| N9 | **Console d'administration réservée au réseau local** (0.6.0, contrats v17) : `MESH_CONSOLE_ADDR` sur l'IP du pod (jamais l'IP mesh, jamais `0.0.0.0`), refus de toute requête venue du tunnel (`Cf-Connecting-Ip`) ou d'une adresse mesh, en-tête anti-CSRF sur les écritures, route Traefik sur les seuls noms `*.priv.mortier.live`, NetworkPolicy qui n'ouvre le port 8084 qu'à Traefik. Invitations (QR), carte, nœuds en ligne, rôles `invite` / `exit`, révocation | ✅ déployée et testée le 25/11 (200 en interne, 404 sur les noms publics et avec un en-tête Cloudflare forgé, 403 sans en-tête anti-CSRF) | — |
| N10 | Rôles par défaut propres au réseau (`MESH_DEFAULT_ROLES`, 0.5.6) ; étiquettes (`tag:<nom>`) par appareil (`mesh tag`, filtrage des capacités et exports de fédération, contrats v37) | ✅ `member, invite` ; 🟢 étiquettes (`tag:<nom>`, v37) | — |
| N6 | Durcissement : un code d'enrôlement n'est consommé qu'une fois par appareil (réessai idempotent, même adresse), demande vérifiée avant consommation du code (contrats v18) | 🟢 code et tests (0.6.3) | — |
| N7 | Android : latence en veille (Doze, Wi-Fi en économie) : `WifiLock` `WIFI_MODE_FULL_LOW_LATENCY` pendant que le VPN est actif + interrupteur dans les Paramètres (contrats v37) | 🟢 code (0.9.3), mesure écran éteint à refaire | — |

### 3.3 Ensuite

| # | Tâche | Version visée |
| :---: | --- | :---: |
| L1 | FROST 2 sur 3 **branché** à la signature de l'autorité (`AuthCmd::PreSigned`, aucune clé complète dans l'instantané Raft ; `mesh frost dkg`, `mesh frost backup-share`, `mesh frost status`, `mesh recover --with-shares` reconstruisant l'autorité depuis `context.toml` sans réenrôler, contrats v37) ; reste : rotation de la clé du mesh `homelab` | 🟢 code et tests (0.9.3) |
| L2 | Capacités par nœud (F0 🟡 code 0.9.0, contrats v28) : transfert de fichiers et exploration de dossiers (F1 🟡 code 0.9.0, reprise de téléchargement `.part` HTTP 206 et filtrage `tag:<nom>` en v37, essai PC ↔ Android à faire), SSH (F3 🟡 code 0.9.0, contrats v29 : annonce du port et de la clé d'hôte, accès filtré par le moteur avec support `tag:<nom>`, `mesh ssh` ; reste : essai réel, certificats SSH courts signés par le mesh), écran (F4 🟡 code 0.9.0, contrats v30 : annonce du protocole VNC/RDP et du port, filtrage générique des services protégés, `mesh screen`, « Ouvrir l'écran » sur Android ; reste : essai réel, écran d'Android hors périmètre) | 0.8+ |
| L3 | Fédération ([infra-0040](https://archi.priv.mortier.live/), acceptée le 25/11) : F1 multi-mesh sur l'appareil (🟡 code 0.9.0, Linux, contrats v31 : `meshes/<uuid>/`, une TUN par mesh, `mesh join`/`meshes`/`leave`/`--mesh`, état de migration affiché dans `mesh meshes` en v37), F2 accord signé par les deux autorités + onglet Fédérations de la console (🟡 code 0.9.0, contrats v32), F3 confiance croisée filtrée et F4 sorties partagées IPv4 et IPv6 + routes ULA `/64` des voisins (🟡 code 0.9.0 / v36, contrats v33/v36), F5 flux par accord et F6 mode Keycloak (🟡 code 0.9.0, contrats v34), F7 migration et relais entre meshes (🟡 code 0.9.0, contrats v35) | 0.8+ |
| L4 | Royaume Keycloak dédié : protège l'ajout d'un membre (S1 : invitations `require_login` v34, S2 : UI Android du device flow `nativeJoinPrompt`/`nativeJoinCancel` livrée en v37) | 🟢 code S1/S2 (0.9.3), royaume dédié homelab à créer |
| L5 | PKI interne step-ca (CA Devices, CA SSH) qui ancre la clé de l'autorité ; HTTPS des navigateurs reste public. Note : [pki-interne.md](rust-mesh/docs/pki-interne.md) | — |
| L6 | Mesh créé depuis l'application mobile (un votant, réglages du mesh dans l'app, invitation Wi-Fi / QR / Bluetooth depuis le téléphone autorité, sans URL publique ; contrats v27) | 🟡 code (0.9.0), essai tablette + OnePlus à faire ; reste : parts de secours FROST, invitation par un membre vers un téléphone autorité |
| L7 | Enrôlement par Bluetooth LE (Android) : l'invitant annonce le lien, le nouvel appareil scanne et rejoint, code de vérification à 4 chiffres (contrats v19) | 🟡 code (0.7.0), essai entre deux appareils à faire |
| L8 | DNS mesh (`<nom>.<suffixe>`, résolveur dans le moteur, activable par mesh et par appareil, contrats v20 ; DNS partagés annoncés par les nœuds, rôle `dns`, `*.priv.mortier.live` depuis un téléphone en 4G, contrats v25) | 🟡 code (0.7.0, DNS partagés 0.7.1), essai sur appareils à faire |
| L9 | IPv6 dans le mesh (adresse ULA déduite du `mesh_id`, routage, AAAA, interface sur chaque OS, `mesh ipv6 on|off|status`, interrupteur Android, contrats v21/v36/v37) | 🟡 code (0.7.0, CLI et Android 0.9.3), essai sur appareils à faire |
| L10 | Relais entre répliques d'autorité (un appareil en 4G accroché à une réplique joint les autres, contrats v26) | 🟡 code (0.8.0), essai 4G à faire, retirer le contournement GitOps `/relay` -> `rust-mesh-0` ensuite |
| L11 | Sorties Internet multiples : choix par nom, élection (`auto`), répartition par flux, `mesh exit mode/status`, Android (contrats v26) | 🟡 code (0.8.0), essai à deux sorties à faire |
| L12 | Purge des identités révoquées (`MESH_PRUNE_REVOKED_DAYS`, contrats v26) | 🟡 code (0.8.0) |
| L9 (suite) | IPv6 vers Internet par le nœud de sortie (NAT66, `::/0`, répartition de flux IPv6, sorties partagées et routes ULA des voisins en fédération) et client de sortie Windows/macOS (contrats v36) | 🟢 code et tests (0.9.3), essai réel à faire |
| L9 (P1.3) | Data plane multi-cœurs Linux (`CryptoPool`, partitionnement par pair, `RUST_MESH_WORKERS`, contrats v37) ; reste : lots Windows/macOS/Android | 🟢 code Linux (0.9.3) |
| L10 | Durcissement : fuzzing du protocole, tests de partition, SBOM, binaires signés, macOS testé sur un vrai Mac | — |

---

## 4. Problèmes connus

| Problème | Effet | Suite |
| --- | --- | --- |
| App Links sur `*.mortier.live` non vérifiés | Android vérifie le domaine parent `mortier.live` pour un joker ; il ne répond pas (état 1024 sur le OnePlus), le lien reste dans le navigateur | **contourné en 0.6.3** : le bouton de la page d'invitation ouvre l'app par `intent://` (schéma `rustmesh`). Pour une vérification complète : servir `/.well-known/assetlinks.json` sur `mortier.live` (décision DNS/tunnel à prendre) |
| **Incident k3s du 2026-11-25 02:25** (mise à jour 0.5.1 → 0.5.2) : `Parallel` a relancé 2 pods sur 3 à 3 s d'intervalle, quorum et état en mémoire perdus ; panique `btree/search.rs:121` sur le pod 0 ; le pod 0 relancé a fondé un NOUVEAU mesh, PC et tablette restés sur le mesh mort | **corrigé en 0.5.3** : panique du journal, ancre publique (ConfigMap `rust-mesh-ancre`, plus de fondation silencieuse), `OrderedReady` + `mesh ready` + PDB. Les appareils enrôlés dans le mesh mort doivent se réenrôler dans le mesh courant (une seule fois) | N3 |
| **0.5.3 déployée le 2026-11-25** : mise à jour progressive validée en vrai (StatefulSet recréé en `OrderedReady` sans supprimer les pods, puis un pod à la fois avec `mesh ready` et `minReadySeconds`) : même mesh (UUID `87a940a0…`), ancre `rust-mesh-ancre` écrite, PC et tablette reconnectés sans réenrôlement | ✅ | — |
| **Sauvegardes Longhorn supervisées depuis le 25/11** (homelab-k8s `k8s/longhorn-backup/supervision.yaml`) : Prometheus lit les 4 `longhorn-manager` (NetworkPolicy ouverte au port 9500), alertes ntfy `LonghornSauvegardeEnRetard` (> 36 h sur un volume attaché), `LonghornSauvegardeEnErreur`, `LonghornMetriquesAbsentes` | ✅ 25 volumes attachés, plus ancienne sauvegarde 7 h | — |
| ~~Rôle `exit` de `rust-mesh-0` perdu à chaque mise à jour~~ | corrigé en 0.6.2 : la nouvelle identité d'un pod reprend `exit` et `invite` de l'ancienne | — |
| ~~Android : rôles accordés jamais reçus~~ | corrigé en 0.5.5 (renouvellement au démarrage du VPN) puis 0.6.1 (une seule demande par essai) | — |
| ~~VPN Android arrêté après une mise à jour de l'APK~~ | corrigé en 0.6.1 : relance au démarrage et après mise à jour si le VPN était actif | — |
| ~~`mesh invite` refusé dans les pods (403 « nœud révoqué »)~~ | corrigé en 0.5.4 : l'identité non révoquée d'une IP mesh est retenue (pod remplacé = ancienne identité révoquée, même IP) | — |
| ~~ArgoCD `rust-mesh` toujours « OutOfSync »~~ | corrigé le 25/11 : `rollingUpdate.maxUnavailable` retiré du manifeste (effacé par l'API sans la feature gate `MaxUnavailableStatefulSet`) | — |
| ~~Android : « Sortie choisie (null…) » sans sortie~~ | corrigé en 0.5.0 : le champ JSON `null` était lu comme la chaîne « null » | — |
| Retour en direct en 4G | les liens restent sur le relais (CGNAT) | 🟡 contrats v22 écrits et testés en mémoire (IPv6 de l'underlay, `nat_type`, prédiction de port bornée) ; à observer sur deux Android en 4G, `mesh status` donne le NAT |

---

## 5. Critères de succès du MVP

| # | Critère | État |
| :---: | --- | :---: |
| 1 | Trois machines Linux forment un mesh | ✅ pods k3s + PC |
| 2 | Aucun port publié sur le homelab | ✅ tunnel Cloudflare seulement |
| 3 | Un appareil distant atteint l'enrôlement par Cloudflare | ✅ tablette et téléphone en 4G |
| 4 | Il s'authentifie par Keycloak | 🟡 validé sur un Keycloak de test ; royaume dédié plus tard |
| 5 | Il obtient une identité de membre | ✅ |
| 6 | Cloudflare sort du chemin une fois WireGuard établi | 🟡 oui en direct ; en 4G le trafic reste sur le relais |
| 7 | Un changement de leader n'interrompt pas le trafic | 🟢 Raft, cluster simulé |
| 8 | Un appareil en invite un autre | ✅ bouton Android, rôle `invite` |
| 9 | L'invitation marche par l'inviteur ou un autre seed | ✅ entrées `lan=`, `pub=`, URL |
| 10 | Accès à un sous-réseau privé | ✅ `192.168.60.0/24` |
| 11 | Nœud de sortie du homelab | ✅ Linux et Android (testé le 25/11) |
| 12 | La révocation coupe le membre | ✅ |
| 13 | Une panne de Cloudflare ne coupe pas le mesh formé | ✅ |

**Score : 10 critères atteints sur 13, 3 en cours** (le critère 11 est maintenant atteint sur Linux et Android).

---

## 6. Versions

| Version | Date | Contenu principal |
| --- | --- | --- |
| 0.1.0 | 24/11 | première release 4 OS, image Harbor, déploiement k3s |
| 0.2.0 | 24/11 | page de statut, portail d'enrôlement, carte du mesh |
| 0.2.1 | 24/11 | inviter depuis Android, liens multi-entrées |
| 0.3.0 | 24/11 | relais WSS, fail fast, élection par Lease |
| 0.3.1 | 24/11 | relais fiable en 4G, journaux Android, URL du relais annoncée, entrée `pub=` |
| 0.3.2 | 24/11 | une identité par appareil, pairs hors ligne, nom public par mesh |
| 0.4.0 | 24/11 | Raft 3 réplicas chiffré, nœud de sortie, APK à clé fixe (release macOS en échec) |
| 0.4.1 | 25/11 | correctif : Raft exclu de macOS, release complète |
| 0.5.0 | 25/11 (code) | quorum en mémoire, contexte du mesh signé, promotion des votants, FROST en bibliothèque, rechargement du certificat ; déploiement à 3 votants à faire |
| 0.5.1 | 25/11 (code) | admission des pods du StatefulSet par jeton de compte de service Kubernetes (sans secret stocké), remplacement d'identité par nom de pod, fondateur qui rejoint un quorum existant, manifeste `docker/k8s/rust-mesh.yaml` |
| 0.5.2 | 25/11 | relais et portail identiques sur chaque réplique, `mesh invite` dans le pod fondateur |
| 0.5.3 | 25/11 | ancre publique du mesh, `mesh ready`, mise à jour un pod à la fois, panique du journal Raft corrigée |
| 0.5.4 | 25/11 | invitation depuis un pod d'autorité remplacé |
| 0.5.5 | 25/11 | Android : renouvellement du certificat au démarrage du VPN (rôles accordés reçus) |
| 0.5.6 | 25/11 | rôles par défaut du réseau (`MESH_DEFAULT_ROLES`) |
| 0.6.0 | 25/11 | console d'administration réservée au réseau local, nom public par mesh |
| 0.6.1 | 25/11 | une demande de renouvellement par essai ; Android relance le VPN après redémarrage ou mise à jour |
| 0.6.2 | 25/11 | un pod relancé garde ses rôles `exit` et `invite` |
| 0.6.3 | 25/11 | réessai d'enrôlement idempotent (N6), lien d'invitation qui ouvre l'app Android par `intent://`, console élargie |
| 0.7.0 | 25/11 | DNS du mesh (`<nom>.homelab.mesh`), IPv6 dans le mesh, appairage Bluetooth LE (Android), invitation demandée à une autorité connectée, licence GPL v3 |
| 0.7.1 | 25/11 | chemins directs (underlay IPv6, diagnostic NAT, perçage borné), DNS partagés annoncés par les nœuds (`priv.mortier.live`), URL de relais suivie depuis l'autorité, correctif du second cluster Raft |
| 0.8.0 | 26/11 | relais entre répliques d'autorité, sorties Internet multiples (choix par nom, élection automatique, répartition de charge), purge des identités révoquées |
| 0.9.0 | 26/11 | création de réseau depuis Android, capacités (fichiers, SSH, écran), fédération de meshes F1–F7 (multi-mesh Linux, accords signés, confiance croisée, sorties partagées, flux, Keycloak optionnel, migration, relais entre meshes) |
| 0.9.1 | 26/11 | Android : installation du module de scanner QR avant le scan, aide en cas d'échec |
| 0.9.2 | 26/11 | routes du pod reprises à chaque nouvelle identité (accès LAN et DNS partagé), compilation Android sans avertissement |
| 0.9.3 | 27/11 | sortie IPv6 NAT66 + fédération IPv6, FROST 2 sur 3 branché à l'autorité (`mesh frost dkg\|backup-share\|status`, `mesh recover --with-shares`), étiquettes `tag:<nom>`, data plane multi-cœurs Linux, reprise de téléchargement HTTP 206, optimisations Android (`WifiLock`, OIDC device flow, interrupteur IPv6, diagnostic NAT) |
| 0.10.0 | 27/11 | déploiement k3s double pile IPv4/IPv6 sans `hostNetwork` (VIP MetalLB `.207–209` / `fd13:8e97:ae60:60::207–209`), renommage du dépôt Gitea `admin/vpn-mesh` (cohérent avec GitHub `cyrillemortier/vpn-mesh`) |
