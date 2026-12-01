# Documentation de rust-mesh

Point d'entrée de tous les documents du dossier `docs/`. **L'avancement global est synthétisé sur une seule page :** [SUIVI-AVANCEMENT.md](../../SUIVI-AVANCEMENT.md).

| Document | Rôle | Statut | Mise à jour |
| --- | --- | --- | --- |
| [CONTRACTS.md](CONTRACTS.md) | Contrats d'API et de protocole entre crates, **v1 à v37** (formats, messages, variables d'environnement, limites). Référence normative | **à jour**, cumulatif | **1.0.0** |
| [note-de-cadrage.md](note-de-cadrage.md) | Vision, principes, architecture cible, critères du MVP | **document d'origine** (23/11) ; les écarts décidés depuis sont listés en tête | 1.2 + écarts |
| [pki-interne.md](pki-interne.md) | Proposition de PKI interne du homelab (`step-ca`, racine hors ligne) | **proposition** : machines seulement, HTTPS des navigateurs public | 25/11 |
| [benchmark-debit.md](benchmark-debit.md) | Banc de débit rust-mesh contre WireGuard noyau, méthode et résultats | **à jour** (3,4 Gbit/s sous Linux + P1.3 multi-cœurs) | 01/12 |
| [spike-perf-dataplane.md](spike-perf-dataplane.md) | Spike d'optimisation du data plane (variantes v1 à v4) | **historique** : ce qui a été retenu est dans le produit et dans le banc de débit | 23/11 |
| [test-windows.md](test-windows.md) | Test du client Windows en VM (0.1) et évolutions jusqu'à 1.0.0 | **historique + à jour** (service, tray, sortie cliente, UTF-8, ANSI) | 01/12 |

## Autres documents du dépôt

| Document | Rôle |
| --- | --- |
| [README.md](../../README.md) | présentation générale, fonctionnalités 1.0.0, compilation, CI/CD GitHub & Gitea |
| [SUIVI-AVANCEMENT.md](../../SUIVI-AVANCEMENT.md) | avancement par domaine, état du déploiement, critères du MVP, historique des versions |
| [CHANGELOG.md](../../CHANGELOG.md) | journal détaillé de chaque version (`0.1.0` → `1.0.0`) |
| [PROGRESS.md](../PROGRESS.md) | journal technique daté : choix, tests, mesures, par session |
| [CONTEXTE-SESSION.md](../../CONTEXTE-SESSION.md) | synthèse opérationnelle du déploiement et des dépôts |
| [actions-a-poursuivre.md](../../actions-a-poursuivre.md) | actions hors dépôt (GitOps `homelab-k8s`, `terraform-homelab`, `homelab-architecture`, essais physiques) |
| [docs/site/index.html](../../docs/site/index.html) | site vitrine statique publié sur GitHub Pages |
| [docker/README.md](../docker/README.md) | image Docker, variables `MESH_*`, déploiement Kubernetes/k3s (Raft RAM, FROST 2/3, `hostNetwork`, DNS partagés) |
| [packaging/README.md](../packaging/README.md), [packaging/windows/README.md](../packaging/windows/README.md), [android/README.md](../android/README.md) | installer et utiliser les clients Linux, macOS, Windows et Android |

## Décisions d'architecture (référentiel `homelab-architecture`)

| ADR | Décision |
| --- | --- |
| `infra-0037` | `rust-mesh` : VPN mesh pair à pair maison en Rust |
| `infra-0038` | portail d'enrôlement et relais WSS publiés par le tunnel Cloudflare, Keycloak optionnel |
| `infra-0039` | trois réplicas Raft en mémoire, FROST 2-sur-3, nom public `<uuid>.mortier.live` par mesh, aucun séquestre de clés |
| `infra-0040` | fédération inter-mesh (multi-mesh, accords co-signés, confiance croisée, sorties partagées, relais inter-mesh, migration, Keycloak optionnel) |
| `infra-0041` | cluster k3s double pile IPv4/IPv6 ULA et `hostNetwork` pour le perçage direct IPv6 GUA en 4G |

## Règles de maintenance

- Tout changement fonctionnel met à jour dans le même commit : `CONTRACTS.md` (si le protocole ou les interfaces évoluent), `CHANGELOG.md`, `SUIVI-AVANCEMENT.md` et `PROGRESS.md` (voir [AGENTS.md](../../AGENTS.md)).
- Un document dépassé n'est pas supprimé : il reçoit un bandeau « historique » renvoyant au document de référence à jour.
