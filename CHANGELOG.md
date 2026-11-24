# Journal des versions

Versions [semver](https://semver.org/lang/fr/) : un tag `vX.Y.Z` publie la release Gitea (binaires Linux, Windows, APK) et l'image `harbor.nuc.mortier.live/homelab/rust-mesh:X.Y.Z`. Tant que la version est en `0.y.z`, une version mineure peut casser la compatibilité (protocole, état).

| Incrément | Quand |
| --- | --- |
| **majeur** (X) | rupture du protocole ou du format d'état (après 1.0) |
| **mineur** (Y) | nouvelle fonction (client, commande, plan de contrôle) |
| **correctif** (Z) | correction sans changement de protocole |

## Non publié

## 0.1.0 — 2026-11-24

Première release : binaires Linux x86_64 et arm64, Windows (service + systray), DMG macOS universel (non signé, non testé sur un vrai Mac), APK Android (debug), image `harbor.nuc.mortier.live/homelab/rust-mesh:0.1.0`.

- **Release** : DMG macOS universel (cargo-zigbuild), Linux arm64, essai à blanc manuel ; démon launchd et socket `/var/run/rust-mesh` sur macOS ; `MESH_INIT_ROUTES` et `ip_forward` hérité (déploiement en pod k3s).
- **CI/CD Gitea** : dépôt `admin/homelab-vpn`, runner z640, jobs parallèles (clippy, tests, Windows, APK, image), image Harbor `homelab/rust-mesh` à chaque push sur `main`, release sur tag semver.
- **Authentification Keycloak** (OIDC device flow) à l'enrôlement.
- **Révocation** (CRL signée) et renouvellement automatique des certificats.
- **Data plane Linux** : offload TUN, UDP GSO/GRO, deux threads (~3,4 Gbit/s).
- **Clients** : Android (APK), Windows (service + systray), Docker (GitOps), démon Linux à la Tailscale.
- Socle phase 1 : certificats, invitations, découverte par seeds et hints.
