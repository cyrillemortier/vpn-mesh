# Contexte du projet `vpn-mesh` (`rust-mesh`) — 1er décembre 2026

Synthèse de référence de l'état du projet en version **1.0.0**. L'avancement détaillé est dans [SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md), l'historique dans [CHANGELOG.md](CHANGELOG.md), les contrats dans [rust-mesh/docs/CONTRACTS.md](rust-mesh/docs/CONTRACTS.md) (v1 à v37) et les opérations externes dans [actions-a-poursuivre.md](actions-a-poursuivre.md).

## Dépôts et publication

| Dépôt | Rôle | Remarque |
| --- | --- | --- |
| `cyrillemortier/vpn-mesh` (GitHub) & `admin/vpn-mesh` (Gitea, anciennement `homelab-vpn`) | code `rust-mesh`, app Android, site GitHub Pages, docs | CI/Release/Pages/Security sur GitHub Actions ; CI + Harbor `harbor.nuc.mortier.live/homelab/rust-mesh` sur Gitea Actions |
| `homelab-k8s` | GitOps ArgoCD (`k8s/rust-mesh/rust-mesh.yaml`, `portail.yaml`, Gatus) | synchronisation automatique ArgoCD |
| `terraform-homelab` | RB5009 (IPv6 DHCPv6-PD), CRS328 (querier MLD v2), Keycloak, Gitea | plan `plan-*`, apply `v1.2.x` |
| `homelab-architecture` | ADR, DAT, wiki | ADR `infra-0037` à `infra-0041` |

Licence : `GPL-3.0-or-later` (vérifiée automatiquement par `cargo-deny` dans `rust-mesh/deny.toml`).

## Versions clés jusqu'à la 1.0.0

| Version | Contenu principal |
| --- | --- |
| 0.8.0 | relais entre répliques, sorties multiples (`fixe`/`auto`/`repartition`), purge des révoqués (v26) |
| 0.9.0 | création de réseau depuis Android (v27), capacités fichiers/SSH/écran (v28–v30), fédération F1–F7 (v31–v35) |
| 0.10.0 | sortie IPv6 NAT66 + fédération IPv6 (v36), FROST 2-sur-3 branché (`mesh frost`, `mesh recover`), étiquettes `tag:<nom>`, data plane multi-cœurs Linux, reprise HTTP 206, optimisations Android (`WifiLock`, OIDC, NAT, v37) |
| 0.10.1–0.10.4 | perçage direct IPv6 4G (`protect_fd`, `hostNetwork`, `FWMARK 0x1274`), routes LAN Android dynamiques (`AndroidRoutes`), `iptables`/`ip6tables FORWARD ACCEPT`, refonte UI Tailscale (Web & Android), edge-to-edge SDK 35 |
| 0.10.5–0.10.6 | correctif Android 16/OxygenOS (`insetsController`), barre d'onglets compacte, connexion auto après join, pipelines GitHub Actions & site GitHub Pages |
| **1.0.0** | **finalisation** : CI sécurité (`cargo-audit`, `cargo-deny`, `gitleaks`, Trivy), SBOM CycloneDX, fix `pages.yml`, fuzzing protocole `mesh-proto`, test partition Raft `mesh-raft`, UTF-8/ANSI Windows CLI, annotations `metallb.io/*`, documentation complète |

Procédure de publication d'une release :
1. Mettre à jour la version dans `rust-mesh/Cargo.toml` et `rust-mesh/android/app/build.gradle.kts`, l'image dans `rust-mesh/docker/k8s/rust-mesh.yaml`, exécuter `cargo update -w --offline`.
2. Vérifier `cargo clippy --workspace --all-targets -- -D warnings` et `cargo test --workspace`.
3. Mettre à jour `CHANGELOG.md`, `SUIVI-AVANCEMENT.md`, `rust-mesh/docs/CONTRACTS.md`, `rust-mesh/PROGRESS.md` et `docs/site/index.html`.
4. Poser le tag semver `vX.Y.Z` et pousser : GitHub Actions publie automatiquement la Release multi-plateforme + SBOM + `SHA256SUMS` et met à jour GitHub Pages sur `main` ; Gitea Actions publie l'image Harbor.

## État du déploiement homelab

- **Mesh `homelab` actif** : UUID `6448624b-50fc-321b-3906-490dfca8a7b2`, plage IPv4 `10.73.0.0/16`, préfixe ULA `fd02:404c:5d2f::/48`.
- **Noms publics et internes** :
  - Public (Cloudflare Tunnel) : `https://6448624b-50fc-321b-3906-490dfca8a7b2.mortier.live`
  - Console locale (LAN uniquement) : `https://6448624b-50fc-321b-3906-490dfca8a7b2.priv.mortier.live`
- **Cluster k3s** : StatefulSet `rust-mesh-0/1/2` en `hostNetwork: true` (3 votants Raft en mémoire, `OrderedReady`, `mesh ready`, PDB `minAvailable: 2`), VIP MetalLB `.207–.209`, route `192.168.60.0/24` sur les 3 répliques, DNS partagés `priv/lab/nuc.mortier.live=192.168.60.201`, `MESH_EXIT_DNS=192.168.60.201`.
- **Réseau IPv6** : Livebox délègue `2a01:cb15:858e:e6f1::/64` au RB5009 (`v1.2.75`), querier MLD v2 actif sur CRS328 (`v1.2.76`). Chaque pod annonce sa GUA IPv6 SLAAC dans `Hello.local_endpoints` avec `FWMARK 0x1274` (hors `KUBE-MARK-MASQ`).
- **Appareils validés** : PC `latitude7330` (`10.73.0.5`), tablette `Core-T4` (`10.73.0.6`), OnePlus 9 `LE2113` (`10.73.0.7`, direct IPv6 en 4G ~32–61 ms, accès complet LAN/DNS/Internet).

## Règles de travail

- Voir [AGENTS.md](AGENTS.md) : toujours exécuter `cargo clippy --workspace --all-targets -- -D warnings` et `cargo test --workspace` avant push, et maintenir `CHANGELOG.md`, `SUIVI-AVANCEMENT.md`, `rust-mesh/docs/CONTRACTS.md` et `rust-mesh/PROGRESS.md`.
- Aucun secret en clair dans Git ni dans des Secrets Kubernetes pour l'autorité ; les clés d'appareil restent sur les appareils.
