# Journal des versions

Versions [semver](https://semver.org/lang/fr/) : un tag `vX.Y.Z` publie la release Gitea (binaires Linux, Windows, APK) et l'image `harbor.nuc.mortier.live/homelab/rust-mesh:X.Y.Z`. Tant que la version est en `0.y.z`, une version mineure peut casser la compatibilité (protocole, état).

| Incrément | Quand |
| --- | --- |
| **majeur** (X) | rupture du protocole ou du format d'état (après 1.0) |
| **mineur** (Y) | nouvelle fonction (client, commande, plan de contrôle) |
| **correctif** (Z) | correction sans changement de protocole |

## Non publié

- **CI/CD Gitea** : dépôt `admin/homelab-vpn`, runner z640, jobs parallèles (clippy, tests, Windows, APK, image), image Harbor `homelab/rust-mesh` à chaque push sur `main`, release sur tag semver.
- **Authentification Keycloak** (OIDC device flow) à l'enrôlement.
- **Révocation** (CRL signée) et renouvellement automatique des certificats.
- **Data plane Linux** : offload TUN, UDP GSO/GRO, deux threads (~3,4 Gbit/s).
- **Clients** : Android (APK), Windows (service + systray), Docker (GitOps), démon Linux à la Tailscale.
- Socle phase 1 : certificats, invitations, découverte par seeds et hints.
