# homelab-vpn — rust-mesh

VPN mesh pair à pair (WireGuard en espace utilisateur, `boringtun`) écrit en Rust, auto-hébergé : chaque nœud parle directement aux autres, une autorité signe les certificats de membre, l'enrôlement humain passe par Keycloak (OIDC device flow).

**État : en développement / test, pas en production.** Avancement détaillé : [SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md). Décision d'architecture : ADR `infra-0037` du référentiel ([archi.priv.mortier.live](https://archi.priv.mortier.live/)), page de wiki `rust-mesh`.

| Client | Forme | Doc |
| --- | --- | --- |
| Linux | service systemd `rust-mesh` + CLI `mesh` (comme Tailscale), module waybar/polybar | [packaging/README.md](rust-mesh/packaging/README.md) |
| Windows | service `mesh-service.exe` + systray `mesh-tray.exe` (wintun) | [docs/test-windows.md](rust-mesh/docs/test-windows.md) |
| macOS | `mesh` + launchd (non testé) | [packaging/README.md](rust-mesh/packaging/README.md) |
| Android | APK (VpnService), rejoindre par lien `rustmesh://join?invite=` | [android/README.md](rust-mesh/android/README.md) |
| Docker | `mesh daemon` configuré par variables d'environnement (GitOps) | [docker/README.md](rust-mesh/docker/README.md) |

Réseau : un seul port **UDP 51820** (WireGuard et plan de contrôle multiplexés).

## Arborescence

| Chemin | Contenu |
| --- | --- |
| `rust-mesh/crates/` | workspace Rust (core, crypto, proto, dataplane, platform, node, daemon, ipc, oidc, agent, winsvc, tray, android) |
| `rust-mesh/docs/` | note de cadrage, contrats d'API, benchmarks, tests |
| `rust-mesh/scripts/` | tests bout en bout en netns, bancs de débit, builds (Android, CI) |
| `rust-mesh/docker/` | image du démon, images de build (Windows, Android), Keycloak de test |
| `.gitea/workflows/` | CI/CD |
| `system-hooks/` | outils du poste de développement (hors produit) |

## Développer

```sh
cd rust-mesh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
unshare -rn bash scripts/bench-throughput.sh   # banc de débit, sans root
bash scripts/build-android.sh                  # APK dans dist/android/
```

## CI/CD

Gitea Actions sur le runner **z640** (allumé à la demande : le job `reveil-z640`, sur gmktec, l'allume par Wake-on-LAN), jobs en parallèle :

| Déclencheur | Ce qui se passe |
| --- | --- |
| pull request, push `main` | clippy, tests, build Windows, APK, image Docker + test de fumée |
| push `main`, tout vert | image `harbor.nuc.mortier.live/homelab/rust-mesh:latest` et `:main-<sha7>` |
| tag `vX.Y.Z` | release Gitea (Linux, Windows, APK) et image `:X.Y.Z`, `:stable` |

Secret : `HARBOR_PASSWORD`, synchronisé depuis Vaultwarden (ligne `sync-targets` `gitea:homelab-vpn:HARBOR_PASSWORD=password` sur l'élément Harbor). Versions : [CHANGELOG.md](CHANGELOG.md).
