# Suivi d'avancement — rust-mesh (`vpn-mesh`)

**Page unique de l'avancement et du reste à faire.** Mise à jour : 1er décembre 2026 (version **1.0.0**).

| Pour… | Voir |
| --- | --- |
| Ce qui a changé, version par version | [CHANGELOG.md](CHANGELOG.md) |
| Les décisions d'architecture | ADR [infra-0037](https://archi.priv.mortier.live/) (`rust-mesh`), `infra-0038` (portail et relais par le tunnel), `infra-0039` (réplicas, FROST, nom public par mesh), `infra-0040` (fédération, Keycloak optionnel), `infra-0041` (cluster k3s double pile IPv4/IPv6 ULA) |
| Les protocoles et formats (v1 à v37) | [rust-mesh/docs/CONTRACTS.md](rust-mesh/docs/CONTRACTS.md) |
| Le journal technique (choix, tests, mesures) | [rust-mesh/PROGRESS.md](rust-mesh/PROGRESS.md) |
| Toute la documentation | [rust-mesh/docs/README.md](rust-mesh/docs/README.md) |
| Site vitrine & téléchargements | [cyrillemortier.github.io/vpn-mesh](https://cyrillemortier.github.io/vpn-mesh/) |

Légende : ✅ fait et testé en vrai · 🟢 fait, testé en automatique · 🟡 en cours · ⬜ pas commencé

---

## 1. Où on en est

**Version 1.0.0 — projet finalisé** (1er décembre 2026, dépôt `cyrillemortier/vpn-mesh` sur GitHub et `admin/vpn-mesh` sur Gitea) :

- **Data plane & réseau** : WireGuard userspace (`boringtun`) multi-cœurs Linux (`CryptoPool`, TSO/GSO/GRO, `sendmmsg`/`recvmmsg`, ~3,4 Gbit/s ≈ 95 % du noyau), `FWMARK = 0x1274` sans collision `KUBE-MARK-MASQ`, règles `iptables`/`ip6tables FORWARD ACCEPT` automatiques sur `mesh0`, filtrage strict des préfixes overlay hors candidats underlay, perçage direct IPv6 en 4G validé de bout en bout (~32–61 ms RTT), routage LAN `192.168.60.0/24` sur les 3 répliques, nœud de sortie double pile IPv4 + NAT66 IPv6 (fixe, `auto`, répartition par flux) et DNS interne + partagés (`priv/lab/nuc.mortier.live`).
- **Autorité & résilience** : StatefulSet k3s de 3 votants Raft **en mémoire** (`hostNetwork: true`, admission `TokenReview` sans aucun Secret ni PVC, ancre `ConfigMap`, `OrderedReady`, `mesh ready`, PDB `minAvailable: 2`), **FROST 2-sur-3** branché à la signature (`AuthCmd::PreSigned`, `mesh frost dkg|backup-share|status`, `mesh recover --with-shares`), console d'administration Tailscale-like réservée au réseau local (`6448624b-50fc-321b-3906-490dfca8a7b2.priv.mortier.live`).
- **Clients & capacités** : Linux (`systemd` + CLI `mesh` multi-mesh), Windows (`mesh.exe` UTF-8 + `mesh-service.exe` + `mesh-tray.exe` + sortie cliente), macOS (`Universal2 DMG` + `launchd` + sortie cliente), Android (UI façon Tailscale, edge-to-edge SDK 35, connexion auto après enrôlement, `WifiLock`, OIDC device flow, BLE, fichiers/SSH/écran, création de réseau local).
- **Durcissement & livraison 1.0.0** : pipelines GitHub Actions (`ci.yml`, `release.yml` 4 OS + SBOM CycloneDX + `SHA256SUMS`, `pages.yml`, `security.yml` avec `cargo-audit`, `cargo-deny`, `gitleaks`, Trivy), fuzzing déterministe du protocole (`mesh-proto`), test de partition réseau Raft (`mesh-raft`), annotations `metallb.io/*` et documentation complète synchronisée.

| Où | Version | État |
| --- | --- | --- |
| k3s : StatefulSet `rust-mesh-0/1/2` (3 votants Raft en mémoire en `hostNetwork: true`, sorties IPv4 + NAT66 IPv6, routeurs `192.168.60.0/24`, GUA SLAAC `2a01:...`) | **0.10.4** (manifeste prêt **1.0.0**) | ✅ en service, console Tailscale-like port 8084 (`6448624b-50fc-321b-3906-490dfca8a7b2.priv.mortier.live`), VIP MetalLB `192.168.60.207–209` / `fd13:8e97:ae60:60::207–209`, DNS partagés `priv/lab/nuc.mortier.live=192.168.60.201` |
| PC `latitude7330` (Linux, systemd) | **0.10.4** (release **1.0.0**) | ✅ `10.73.0.5` (`fd02:404c:5d2f::a49:5`), résolution `*.priv.mortier.live` via `mesh0` opérationnelle |
| Tablette Core-T4 (Android) | **0.10.6** (APK **1.0.0**) | ✅ `10.73.0.6` (`fd02:404c:5d2f::a49:6`), accès validé `archi.priv.mortier.live`, `gitea.nuc.mortier.live`, `ilo-gen8.lab.mortier.live` et Internet |
| OnePlus LE2113 (Android 16) | **0.10.6** (APK **1.0.0**) | ✅ `10.73.0.7` (`fd02:404c:5d2f::a49:7`), connecté en **Direct IPv6** en 4G (`[2a01:cb16:...]:51820`, ~32–61 ms) avec accès complet LAN/DNS/Internet |
| Windows (`x86_64`) & macOS (`Universal2`) | **1.0.0** (GitHub/Gitea Release) | 🟢 Windows testé en VM (`0.1`), cross-check & packaging CI verts (`mesh`, `mesh-service`, `mesh-tray`, DMG) ; macOS non testé sur Mac physique |

---

## 2. Avancement par domaine

| Domaine | Avancement | État | Ce qui est fait | Notes / Hors périmètre v1.0 |
| --- | --- | :---: | --- | --- |
| Data plane | `██████████` 95 % | ✅ | WireGuard userspace (`boringtun`), 3,4 Gbit/s sous Linux (~95 % du noyau), 6 Mio RAM, chiffrement multi-cœurs par pair (`CryptoPool`, P1.3), `FWMARK 0x1274`, filtrage strict underlay | batching hors Linux (optimisation future) |
| Identité, certificats, révocation | `██████████` 100 % | ✅ | Ed25519, CRL signée, renouvellement auto, une identité par appareil, purge des révoqués, étiquettes `tag:<nom>` (`mesh tag`) | — |
| Enrôlement | `██████████` 95 % | ✅ | Codes 130 bits idempotents, QR, liens multi-entrées (`lan=`/`pub=`), inviter depuis Android, console locale sécurisée, rôles par défaut, BLE, OIDC device flow (CLI + UI Android) | royaume Keycloak dédié homelab (infra externe) |
| Joignabilité (NAT, relais) | `██████████` 95 % | ✅ | Relais WSS aveugle par le tunnel, relais inter-répliques, perçage coordonné, underlay IPv6 double pile, diagnostic NAT, **bascule directe IPv6 validée en 4G (~32 ms)** | essai direct entre deux Android en 4G |
| Résilience (Raft, FROST) | `██████████` 95 % | ✅ | Raft 3 réplicas en mémoire, admission Kubernetes `TokenReview`, ancre publique, `OrderedReady` + `mesh ready` + PDB, **test de partition réseau**, **FROST 2/3 branché** (`AuthCmd::PreSigned`, `mesh frost`, `mesh recover --with-shares`) | rotation FROST opérationnelle sur le cluster homelab |
| Routage | `██████████` 95 % | ✅ | Sous-réseau `192.168.60.0/24` multi-répliques ✅, nœud de sortie Linux & Android ✅, sorties multiples (`fixe`/`auto`/`repartition`), NAT66 IPv6, DNS du mesh et DNS partagés ✅, sortie cliente Windows/macOS 🟢 | essai réel NAT66 et sortie cliente Windows/macOS |
| Clients | `█████████░` 90 % | ✅ | Linux `systemd`, Android 16 (UI Tailscale, SDK 35, `WifiLock`, `AndroidRoutes`), k3s/Docker, Windows (`mesh-service`, `mesh-tray`, UTF-8 CP65001), macOS DMG | essai physique sur un Mac |
| Livraison & Sécurité | `██████████` 100 % | ✅ | GitHub Actions (`ci`, `release` 4 OS + SBOM CycloneDX + `SHA256SUMS`, `pages`, `security` `cargo-audit`/`cargo-deny`/`gitleaks`/Trivy), Gitea Actions + Harbor, APK à clé fixe, fuzzing protocole | signature/notarisation Apple (compte développeur) |
| Capacités (fichiers, écran, SSH) | `████████░░` 80 % | 🟢 | F0 (`mesh share`), F1 (fichiers HTTP 206 reprise `.part`, écran Android, `tag:<nom>`), F3 (`mesh ssh`, `ServiceGuard`), F4 (`mesh screen`, VNC/RDP, Android) livrés et testés en auto | essais manuels PC ↔ Android ; écran d'Android hors périmètre |
| Fédération de meshes | `█████████░` 90 % | 🟢 | F1 multi-mesh (`meshes/<uuid>/`, `mesh meshes`), F2 accords co-signés + console, F3 confiance croisée, F4 sorties partagées IPv4/IPv6, F5 flux, F6 Keycloak optionnel, F7 migration + relais WSS inter-mesh | essai réel entre deux clusters/autorités distincts ; multi-mesh Android hors périmètre v1.0 |

```mermaid
%%{init: {"theme": "neutral"}}%%
xychart-beta
    title "Avancement par domaine — v1.0.0 (%)"
    x-axis ["Data plane", "Identité", "Enrôlement", "NAT/relais", "Résilience", "Routage", "Clients", "Livraison", "Capacités", "Fédération"]
    y-axis "%" 0 --> 100
    bar [95, 100, 95, 95, 95, 95, 90, 100, 80, 90]
```

---

## 3. Jalons accomplis et opérations hors dépôt

### 3.1 Jalons du dépôt `vpn-mesh` — tous clôturés pour la 1.0.0

| # | Domaine / Tâche | État | Version |
| :---: | --- | :---: | --- |
| U1–U6 | Révocation identités mortes, `ANDROID_KEYSTORE_B64`, réenrôlement, décision Raft RAM + FROST | ✅ | 0.5.0 |
| N1–N10 | Quorum Raft RAM 3 votants, admission `TokenReview`, ancre ConfigMap, `OrderedReady`/`mesh ready`/PDB, sortie Linux & Android, nom `<uuid>.mortier.live`, console locale, rôles par défaut, `tag:<nom>`, enrôlement idempotent, `WifiLock` Android | ✅ | 0.5.0–0.10.4 |
| L1 | FROST 2-sur-3 branché (`AuthCmd::PreSigned`, `mesh frost dkg\|backup-share\|status`, `mesh recover --with-shares`) | ✅ | 0.10.0 |
| L2 | Capacités par nœud : fichiers (HTTP 206 `.part`), SSH (`mesh ssh`), écran (`mesh screen`, `ServiceGuard`) | ✅ | 0.9.0–0.10.0 |
| L3–L4 | Fédération F1–F7 (multi-mesh, accords, confiance croisée, sorties IPv4/IPv6, flux, Keycloak, migration, relais inter-mesh) + UI Android OIDC | ✅ | 0.9.0–0.10.0 |
| L6–L12 | Création de mesh sur Android, Bluetooth LE, DNS du mesh & DNS partagés, IPv6 ULA & NAT66, relais inter-répliques, sorties multiples, purge des révoqués, multi-cœurs Linux (`CryptoPool`) | ✅ | 0.7.0–0.10.4 |
| P1–P4 | Perçage direct IPv6 4G (`FWMARK 0x1274`, `hostNetwork`, `protect_fd`), routage LAN 4G multi-répliques, refonte UI Tailscale (Web + Android), correctifs Android 15/16 | ✅ | 0.10.1–0.10.6 |
| F1–F4 | CI sécurité (`cargo-audit`, `cargo-deny`, `gitleaks`, Trivy), SBOM CycloneDX, fuzzing protocole (`mesh-proto`), test de partition réseau Raft (`mesh-raft`), UTF-8/ANSI Windows CLI, `metallb.io/*`, correction `pages.yml`, documentation complète | ✅ | **1.0.0** |

### 3.2 Opérations externes / essais physiques (hors code `vpn-mesh`)

Les points restants relèvent uniquement de l'exploitation du homelab ou de matériel physique (détail dans [actions-a-poursuivre.md](actions-a-poursuivre.md)) :

| # | Action externe | Dépôt / Lieu |
| :---: | --- | --- |
| O1 | Déployer l'image `1.0.0` et migrer les annotations `metallb.io/*` dans GitOps | `homelab-k8s` |
| O2 | Exécuter la rotation FROST 2-sur-3 (`mesh frost dkg` + `backup-share` hors cluster) sur le mesh `homelab` | cluster k3s |
| O3 | Créer un royaume Keycloak dédié (si mode OIDC activé) et retirer l'ancien alias `mesh.priv.mortier.live` de `proxy-sso` | `terraform-homelab` |
| O4 | Mettre à jour le DAT réseau IPv6, l'ADR `hostNetwork` et le wiki `rust-mesh.md` | `homelab-architecture` |
| O5 | Essais physiques optionnels : client macOS sur un vrai Mac, fédération réelle entre 2 clusters, transfert fichiers/SSH/écran PC ↔ Android, PKI interne `step-ca` ([pki-interne.md](rust-mesh/docs/pki-interne.md)) | matériel physique |

---

## 4. Problèmes connus et résolus

| Problème | Effet | État / Suite |
| --- | --- | --- |
| App Links sur `*.mortier.live` non vérifiés | Android vérifie le domaine parent `mortier.live` pour un joker | **Contourné (0.6.3)** : le bouton de `/j/<code>` ouvre l'app par `intent://` (`rustmesh://`). Vérification complète possible en servant `/.well-known/assetlinks.json` sur `mortier.live` |
| ~~Retour en direct en 4G (CGNAT)~~ | Les liens restaient sur le relais WSS | **Résolu (0.10.1–0.10.3)** : `protect_fd` sur `probe4`/`probe6`, `hostNetwork: true`, `FWMARK 0x1274` hors `KUBE-MARK-MASQ`, sondage IPv6 continu — bascule relais → IPv6 direct validée en 4G (~32 ms) |
| ~~Incident k3s du 2026-11-25 (perte de quorum en `Parallel`)~~ | `rust-mesh-0` fondait un nouveau mesh | **Résolu (0.5.3)** : `OrderedReady`, ancre `ConfigMap`, `mesh ready`, PDB `minAvailable: 2`, et parts de secours FROST (0.10.0) |
| ~~Crash Android 16 / OxygenOS et espace vide sous la barre supérieure~~ | NPE `insetsController` et onglets étirés | **Résolu (0.10.4–0.10.6)** : `statusBarSpacer` `WindowInsets`, `insetsController` après `setContentView`, onglets compacts, connexion auto |
| ~~Workflow `Pages` en échec sur les tags `v*.*.*`~~ | Protection d'environnement `github-pages` limitée à `main` | **Résolu (1.0.0)** : retrait du déclencheur `tags` dans `.github/workflows/pages.yml` |
| ~~Accents cassés (CP850) et codes ANSI dans les logs Windows~~ | Sortie CLI illisible sous Windows/redirection | **Résolu (1.0.0)** : `SetConsoleOutputCP(65001)` et `.with_ansi(stderr().is_terminal())` dans `mesh-agent` |

---

## 5. Critères de succès du MVP

| # | Critère | État |
| :---: | --- | :---: |
| 1 | Trois machines Linux forment un mesh | ✅ pods k3s + PC |
| 2 | Aucun port publié sur le homelab | ✅ tunnel Cloudflare seulement |
| 3 | Un appareil distant atteint l'enrôlement par Cloudflare | ✅ tablette et téléphone en 4G |
| 4 | Il s'authentifie par Keycloak | 🟡 validé sur Keycloak de test + device flow CLI/Android ; royaume dédié homelab optionnel |
| 5 | Il obtient une identité de membre | ✅ |
| 6 | Cloudflare sort du chemin une fois WireGuard établi | ✅ direct LAN, direct IPv4 et **direct IPv6 en 4G (~32 ms)** |
| 7 | Un changement de leader n'interrompt pas le trafic | ✅ Raft failover, rolling update `OrderedReady` et test de partition réseau |
| 8 | Un appareil en invite un autre | ✅ bouton Android, rôle `invite`, CLI, console |
| 9 | L'invitation marche par l'inviteur ou un autre seed | ✅ entrées `lan=`, `pub=`, URL, BLE |
| 10 | Accès à un sous-réseau privé | ✅ `192.168.60.0/24` (Linux et Android en 4G) |
| 11 | Nœud de sortie du homelab | ✅ Linux et Android (IPv4 + NAT66 IPv6) |
| 12 | La révocation coupe le membre | ✅ |
| 13 | Une panne de Cloudflare ne coupe pas le mesh formé | ✅ |

**Score : 12 critères atteints sur 13** (le critère 4 est implémenté de bout en bout et validé en banc Keycloak, seul le royaume Keycloak de production du homelab reste optionnel).

---

## 6. Historique des versions

| Version | Date | Contenu principal |
| --- | --- | --- |
| 0.1.0 | 24/11 | première release 4 OS, image Harbor, déploiement k3s |
| 0.2.0 | 24/11 | page de statut, portail d'enrôlement, carte du mesh |
| 0.2.1 | 24/11 | inviter depuis Android, liens multi-entrées |
| 0.3.0 | 24/11 | relais WSS, fail fast, élection par Lease |
| 0.3.1 | 24/11 | relais fiable en 4G, journaux Android, URL du relais annoncée, entrée `pub=` |
| 0.3.2 | 24/11 | une identité par appareil, pairs hors ligne, nom public par mesh |
| 0.4.0 | 24/11 | Raft 3 réplicas chiffré, nœud de sortie, APK à clé fixe |
| 0.4.1 | 25/11 | correctif : Raft exclu de macOS, release complète |
| 0.5.0 | 25/11 | quorum en mémoire, contexte du mesh signé, promotion des votants, FROST en bibliothèque, rechargement du certificat |
| 0.5.1 | 25/11 | admission des pods du StatefulSet par jeton Kubernetes (`TokenReview`), remplacement d'identité par nom de pod |
| 0.5.2 | 25/11 | relais et portail identiques sur chaque réplique, `mesh invite` dans le pod fondateur |
| 0.5.3 | 25/11 | ancre publique du mesh, `mesh ready`, mise à jour `OrderedReady`, panique du journal Raft corrigée |
| 0.5.4 | 25/11 | invitation depuis un pod d'autorité remplacé |
| 0.5.5 | 25/11 | Android : renouvellement du certificat au démarrage du VPN |
| 0.5.6 | 25/11 | rôles par défaut du réseau (`MESH_DEFAULT_ROLES`) |
| 0.6.0 | 25/11 | console d'administration réservée au réseau local, nom public par mesh |
| 0.6.1 | 25/11 | une demande de renouvellement par essai ; Android relance le VPN après redémarrage ou mise à jour |
| 0.6.2 | 25/11 | un pod relancé garde ses rôles `exit` et `invite` |
| 0.6.3 | 25/11 | réessai d'enrôlement idempotent, lien d'invitation `intent://` Android, console élargie |
| 0.7.0 | 25/11 | DNS du mesh (`<nom>.homelab.mesh`), IPv6 ULA, appairage Bluetooth LE Android, licence GPL v3 |
| 0.7.1 | 25/11 | underlay IPv6, diagnostic NAT, DNS partagés (`priv.mortier.live`), URL de relais suivie depuis l'autorité |
| 0.8.0 | 26/11 | relais entre répliques d'autorité, sorties Internet multiples (`fixe`/`auto`/`repartition`), purge des révoqués |
| 0.9.0 | 26/11 | création de réseau depuis Android, capacités (fichiers, SSH, écran), fédération de meshes F1–F7 |
| 0.9.1 | 26/11 | Android : installation à la demande du module de scanner QR Play Services |
| 0.9.2 | 26/11 | routes du pod reprises à chaque nouvelle identité (`MESH_INIT_ROUTES`), compilation Android sans avertissement |
| 0.10.0 | 27/11 | sortie IPv6 NAT66 + fédération IPv6, FROST 2-sur-3 branché (`mesh frost`, `mesh recover`), étiquettes `tag:<nom>`, data plane multi-cœurs Linux, reprise HTTP 206, optimisations Android (`WifiLock`, OIDC, NAT) |
| 0.10.1 | 27/11 | perçage direct IPv6 en 4G (`protect_fd`, `hostNetwork`), routes LAN dynamiques Android (`AndroidRoutes`), refonte UI/UX façon Tailscale (Web & Android) |
| 0.10.2 | 28/11 | refonte complète UI Android style Tailscale, filtrage strict des adresses overlay hors candidats underlay |
| 0.10.3 | 28/11 | correction collision `FWMARK 0x1274` hors `KUBE-MARK-MASQ`, perçage IPv6 continu, DNS partagé Android, mises à jour Renovate |
| 0.10.4 | 28/11 | bandeau barre d'état Android edge-to-edge SDK 35, `iptables`/`ip6tables FORWARD ACCEPT` sur `mesh0`, routage `192.168.60.0/24` multi-répliques, conservation `peer-routes.txt` et `WAKE_LOCK` |
| 0.10.5 | 28/11 | correctif crash Android 16/OxygenOS (`insetsController` après `setContentView`), pipelines GitHub Actions (`ci`, `release`, `pages`) et site vitrine |
| 0.10.6 | 28/11 | barre d'onglets Android compacte sans espace vide et connexion VPN automatique après `join`/`createMesh` |
| **1.0.0** | **01/12** | **finalisation v1.0.0** : CI sécurité (`cargo-audit`, `cargo-deny` + `deny.toml`, `gitleaks`, Trivy), SBOM CycloneDX dans les releases, correction déclencheur `pages.yml`, fuzzing déterministe `mesh-proto`, test de partition réseau Raft `mesh-raft`, UTF-8 CP65001 & ANSI non-TTY sur `mesh`, annotations `metallb.io/*`, mise à jour complète de toute la documentation et du site vitrine |
