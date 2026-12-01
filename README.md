# vpn-mesh — rust-mesh

VPN mesh pair à pair (WireGuard en espace utilisateur, `boringtun`) écrit en Rust, auto-hébergé et sans control plane SaaS : chaque nœud parle directement aux autres ; une autorité répliquée par Raft en mémoire avec signatures à seuil **FROST 2-sur-3** signe les certificats de membre ; un appareil rejoint le mesh par QR code, lien d'invitation ou Bluetooth LE, même en 4G (relais WSS aveugle par tunnel Cloudflare puis bascule automatique en **UDP IPv6 direct ~32 ms**, aucun port entrant ouvert).

**État : version 1.0.0 stable, déployée et validée dans le homelab (k3s 3 réplicas, Linux, Android 4G).**

- Site vitrine & téléchargements : **[cyrillemortier.github.io/vpn-mesh](https://cyrillemortier.github.io/vpn-mesh/)**
- Avancement et feuille de route : **[SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md)**
- Index de la documentation : **[rust-mesh/docs/README.md](rust-mesh/docs/README.md)**
- Contrats d'API et de protocole (v1 à v37) : **[rust-mesh/docs/CONTRACTS.md](rust-mesh/docs/CONTRACTS.md)**
- Historique des versions : **[CHANGELOG.md](CHANGELOG.md)**
- Décisions d'architecture : ADR `infra-0037` à `infra-0041` ([archi.priv.mortier.live](https://archi.priv.mortier.live/))

| Client | Forme | Doc |
| --- | --- | --- |
| Linux (`x86_64`, `arm64`) | service systemd `rust-mesh` + CLI `mesh` (façon Tailscale), multi-mesh, module waybar/polybar | [packaging/README.md](rust-mesh/packaging/README.md) |
| Windows (`x86_64`) | CLI `mesh.exe` + service `mesh-service.exe` + systray `mesh-tray.exe` (`wintun.dll`), sortie cliente | [packaging/windows/README.md](rust-mesh/packaging/windows/README.md) · [docs/test-windows.md](rust-mesh/docs/test-windows.md) |
| macOS (`Universal2` Intel + Apple Silicon) | DMG universel `mesh` + `launchd`, sortie cliente | [packaging/README.md](rust-mesh/packaging/README.md) |
| Android (API 26–35) | APK natif Kotlin + JNI Rust : UI façon Tailscale, QR/App Links/BLE, direct IPv6 4G, nœud de sortie, fichiers/SSH/écran, création de réseau local, OIDC | [android/README.md](rust-mesh/android/README.md) |
| Docker / Kubernetes (k3s) | `mesh daemon` configuré par variables d'environnement (GitOps), StatefulSet Raft 3 réplicas en RAM + admission `TokenReview` | [docker/README.md](rust-mesh/docker/README.md) |

Réseau : un seul port **UDP 51820** (WireGuard et plan de contrôle Ed25519 multiplexés sur le même socket).

## Fonctionnalités clés

- **Data plane rapide** : WireGuard userspace (`boringtun` + `tun-rs`), ~3,4 Gbit/s sous Linux (~95 % du noyau) via `sendmmsg`/`recvmmsg`, TSO/GSO/GRO et chiffrement multi-cœurs par pair (`CryptoPool`).
- **Résilience sans secret persistant** : autorité répliquée Raft en mémoire (`openraft`), admission Kubernetes par `TokenReview`, ancre publique (`ConfigMap`), signatures à seuil **FROST 2-sur-3** (`frost-ed25519`) et récupération sans réenrôlement par parts de secours RTS (`mesh recover --with-shares`).
- **Joignabilité & double pile IPv4/IPv6** : relais WSS aveugle (`/relay`), perçage direct IPv6 en 4G (~32 ms), IPv6 ULA interne (`/48` dérivé du `mesh_id`), nœuds de sortie IPv4 + NAT66 IPv6 (fixe, élection `auto`, répartition par flux), routeurs de sous-réseaux et DNS interne (`<nom>.<mesh>.mesh`) + DNS partagés (`*.priv.mortier.live`).
- **Capacités & fédération** : partage de fichiers pair-à-pair (HTTP 206 reprise `.part`), accès SSH (`mesh ssh`), bureau à distance VNC/RDP (`mesh screen`) filtrés par propriétaire ou étiquettes `tag:<nom>` ; multi-mesh Linux, accords de fédération co-signés, confiance croisée, sorties partagées `nom@mesh`, relais inter-mesh, migration à chaud et Keycloak OIDC optionnel.

## Arborescence

| Chemin | Contenu |
| --- | --- |
| `rust-mesh/crates/` | workspace Rust (15 crates : `core`, `crypto`, `proto`, `dataplane`, `platform`, `node`, `daemon`, `ipc`, `oidc`, `web`, `raft`, `agent`, `winsvc`, `tray`, `android`) |
| `rust-mesh/docs/` | index, contrats d'API et de protocole (v1 à v37), note de cadrage, PKI interne, bancs de débit, tests ([README](rust-mesh/docs/README.md)) |
| `rust-mesh/scripts/` | tests bout en bout en netns, bancs de débit, builds (Android, Linux ARM64, macOS DMG, CI) |
| `rust-mesh/docker/` | image du démon, manifeste k3s de référence, images de build (Windows, Android), Keycloak de test |
| `docs/site/` | site vitrine statique publié sur GitHub Pages |
| `.github/workflows/` | pipelines GitHub Actions : `ci.yml`, `release.yml` (multi-plateforme + SBOM CycloneDX), `pages.yml`, `security.yml` (`cargo-audit`, `cargo-deny`, `gitleaks`, Trivy) |
| `.gitea/workflows/` | pipelines Gitea Actions (CI + publication Harbor `harbor.nuc.mortier.live/homelab/rust-mesh`) |
| `system-hooks/` | outils du poste de développement (hors produit) |

## Développer et vérifier

```sh
cd rust-mesh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
unshare -rn bash scripts/bench-throughput.sh   # banc de débit, sans root
bash scripts/build-android.sh                  # APK dans dist/android/
```

## CI/CD et sécurité

Deux chaînes complémentaires tournent en parallèle :

### GitHub Actions (`.github/workflows/`)

| Workflow | Déclencheur | Ce qui se passe |
| --- | --- | --- |
| `ci.yml` | PR, push `main` | `cargo fmt`, `clippy -D warnings`, `cargo test --workspace`, cross-check Windows (`x86_64-gnu`), macOS (`arm64`) et Android (`cargo-ndk`) |
| `security.yml` | PR, push `main`, hebdomadaire | `cargo-audit`, `cargo-deny` (`rust-mesh/deny.toml`), `gitleaks`, Trivy FS |
| `release.yml` | tag `vX.Y.Z`, manuel | binaires Linux (`amd64`/`arm64`), Windows (`zip` + `exe`), macOS (`arm64` + Universal DMG), APK Android signé, SBOM CycloneDX (`.cdx.json`), `SHA256SUMS` et GitHub Release |
| `pages.yml` | push `main`, manuel | publication automatique de `docs/site/` sur GitHub Pages |

### Gitea Actions (`.gitea/workflows/`, homelab)

| Déclencheur | Ce qui se passe |
| --- | --- |
| pull request, push `main` | clippy, tests, build Windows, APK, image Docker + test de fumée |
| push `main`, tout vert | image `harbor.nuc.mortier.live/homelab/rust-mesh:latest` et `:main-<sha7>` |
| tag `vX.Y.Z` | release Gitea (Linux `x86_64`/`arm64`, Windows, DMG macOS, APK) et image `:X.Y.Z`, `:stable` |
| manuel (Actions > release > Run workflow) | essai à blanc de la release : tout est construit, rien n'est publié |

Secret Harbor : `HARBOR_PASSWORD`, hérité du niveau global de Gitea (rien à déclarer dans le dépôt).

### Signature de l'APK (secret `ANDROID_KEYSTORE_B64`)

Sans secret, la CI signe l'APK avec une clé debug aléatoire : il ne s'installe pas par-dessus l'application déjà présente et la vérification Android App Links (`assetlinks.json`, `MESH_ANDROID_CERT_SHA256`) échoue. Pour signer avec la clé fixe (`22:FD:18…:20:48`, générée par `scripts/build-android.sh` dans `rust-mesh/.cache/android-build/home/.android/debug.keystore`, ignoré par Git) :

```bash
base64 -w0 rust-mesh/.cache/android-build/home/.android/debug.keystore; echo
```

La valeur est rangée dans **Vaultwarden** (élément « rust-mesh keystore APK (debug) », champ `sync-targets` = `gitea:vpn-mesh:ANDROID_KEYSTORE_B64=notes`) et synchronisée dans les secrets Actions (Gitea et GitHub). Secrets optionnels : `ANDROID_KEYSTORE_PASSWORD` (défaut `android`), `ANDROID_KEY_ALIAS` (défaut `androiddebugkey`), `ANDROID_KEY_PASSWORD`. La release vérifie l'empreinte SHA-256 contre `ANDROID_CERT_SHA256` et échoue en cas d'écart.

## Licence

Copyright (C) 2026 Cyrille Mortier.

Ce programme est un logiciel libre : vous pouvez le redistribuer et/ou le modifier selon les termes de la
[GNU General Public License](LICENSE) publiée par la Free Software Foundation, version 3 de la licence, ou
(à votre choix) toute version ultérieure (`GPL-3.0-or-later`). Il est distribué SANS AUCUNE GARANTIE.
Les dépendances gardent leur propre licence (MIT, Apache-2.0, BSD, ISC, Zlib : vérifiées par `cargo-deny` et compatibles GPL v3).
