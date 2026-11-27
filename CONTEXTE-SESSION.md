# Contexte de session rust-mesh (24 → 27 novembre 2026)

Synthèse de la session de travail, pour reprendre sans relire la conversation. L'avancement détaillé est dans
[SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md), l'historique des versions dans [CHANGELOG.md](CHANGELOG.md), les contrats
dans [rust-mesh/docs/CONTRACTS.md](rust-mesh/docs/CONTRACTS.md) (v1 à v35).

## Dépôts et publication

| Dépôt | Rôle | Remarque |
| --- | --- | --- |
| `homelab-vpn` (Gitea `origin`, GitHub `github` privé `cyrillemortier/vpn-mesh`) | code rust-mesh, app Android, docs | `main` suit `origin/main` ; GitHub : `git push github main --tags` (PAT lu par un assistant d'identifiants local, jamais écrit dans la config) |
| `homelab-k8s` | GitOps ArgoCD (`k8s/rust-mesh/rust-mesh.yaml`, `portail.yaml`, gatus) | ArgoCD synchronise automatiquement ; `refresh=hard` par annotation pour hâter |
| `terraform-homelab` | RB5009, CRS328, Keycloak, Gitea… | plan : tag `plan-*` (plan.txt sur la branche `ci-plan`) ; apply : tag `v1.2.x` ; tfstate commité par la CI |
| `homelab-architecture` | ADR, DAT, wiki | ADR infra-0037 à 0040 pour rust-mesh |

Licence GPL-3.0-or-later. Partage GitHub avec des collègues : en attente de leurs identifiants et du niveau d'accès.

## Versions publiées pendant la session

| Version | Contenu principal |
| --- | --- |
| 0.8.0 | relais entre répliques, sorties Internet multiples (choix, élection, répartition), purge des révoqués (v26) |
| 0.9.0 | création de réseau depuis Android (v27), capacités fichiers / SSH / écran (v28–v30), fédération F1–F7 (v31–v35 : multi-mesh Linux, accords signés, confiance croisée, sorties partagées, flux, Keycloak optionnel, migration, relais entre meshes) |
| 0.9.1 | Android : installation du module de scanner QR de Play Services avant le scan, aide en cas d'échec |
| 0.9.2 | un pod relancé garde ses routes (héritage + `MESH_INIT_ROUTES` pour le fondateur) ; compilation Android sans avertissement |

Procédure de publication : version dans `rust-mesh/Cargo.toml` (ligne 22) et `android/app/build.gradle.kts`, image du
manifeste de référence, `cargo update -w --offline`, CHANGELOG `## Non publié` → `## X — date`, tableau du SUIVI,
commits `chore: version X` puis `chore(release): X` (vide), tag `vX`, push Gitea et GitHub avec les tags, suivi de la CI
Gitea (`publish:success`), puis image dans homelab-k8s.

## État du déploiement (27/11)

- **Mesh `homelab` refondé** le 26/11 : UUID `c02c4085-008d-0acd-ca8b-0150872b88e0`, plage `10.73.0.0/16` inchangée.
  Cause : StatefulSet recréé, les 3 répliques arrêtées ensemble, état de l'autorité en mémoire seulement → quorum et clé
  perdus. Ancre `rust-mesh-ancre` supprimée avec l'accord du propriétaire (copie de l'ancienne ancre gardée hors dépôt).
  **Tous les appareils sont à réenrôler.** Leçon : FROST (L1, parts de secours) devient prioritaire.
- Noms : `https://c02c4085-008d-0acd-ca8b-0150872b88e0.mortier.live` (public, tunnel Cloudflare) et
  `https://c02c4085-008d-0acd-ca8b-0150872b88e0.priv.mortier.live` (réseau local, console). Alias `mesh.*` supprimés.
- Cluster : 3 pods 0.9.2 ; `rust-mesh-0` a les rôles `authority, dns` et la route `192.168.60.0/24` ; DNS partagé
  `priv.mortier.live=192.168.60.200`. Routes `/api/federation/` publiées sur le portail.
- **27/11 : pods passés en `hostNetwork`** (IPv4 + IPv6 du nœud) pour les liens directs vers les appareils en 4G.
- Appareils : APK 0.9.2 installé sur la tablette (Core_T4) et le OnePlus 9 (adb). Sur le OnePlus, l'interrupteur
  « DNS du mesh » était désactivé : à réactiver, puis relancer le VPN.

## Réseau : IPv6 en sortie (26–27/11)

But : liens directs rust-mesh entre le lab et les téléphones en 4G (Orange, IPv6 + CGNAT IPv4), le nœud du lab envoyant
le premier vers l'IPv6 de l'appareil ; aucune ouverture entrante (infra-0004 respecté).

- **Livebox** : préfixe `2a01:cb15:858e:e600::/56`, délègue `2a01:cb15:858e:e6f1::/64` au RB5009. Pare-feu en mode
  « Personnalisé » = liste de sorties autorisées : **ajouter la règle IPv6 « rust-mesh, UDP, ports 1024-65535,
  accepter »** (sinon l'UDP sortant vers les téléphones est bloqué ; même règle utile en IPv4).
- **RB5009** (terraform `v1.2.75`, `modules/mikrotik-router/ipv6.tf`) : client DHCPv6-PD sur `ether1`, `/64` sur
  `vlan60` seulement (SLAAC), annonces sans DNS (résolution inchangée : AdGuard en IPv4), pare-feu IPv6 à états
  (rien n'entre sans avoir été demandé, autres VLAN sans IPv6).
- **CRS328** (terraform `v1.2.76`, pont `br-core` repris dans l'état) : `igmp-snooping` sans querier bloquait le
  multicast IPv6 (`ff02::1`, annonces de routeur) vers les machines ; **querier activé, MLD v2**. RouterOS refuse une
  entrée MDB statique pour `ff02::1`.
- Vérifié : nuc-2 a `2a01:cb15:858e:e6f1:f64d:30ff:fe65:1864`, sortie IPv6 OK, IPv4 / DNS / portail inchangés.
- k3s ne peut pas passer en double pile sans reconstruction du cluster → choix du `hostNetwork` pour les seuls pods
  rust-mesh. Les routes du mesh sont dans une table dédiée avec `suppress_prefixlength 0` sur la table principale :
  la route annoncée `192.168.60.0/24` ne peut pas capturer le LAN du nœud.

## Fonctions livrées (rappel court)

- DNS du mesh (`<nœud>.homelab.mesh` via `10.73.255.254`), DNS partagés (rôle `dns`), IPv6 ULA du mesh.
- NAT : classification, prédiction de ports, ordre LAN > IPv6 > IPv4 > relais.
- Appairage Bluetooth LE (validé), invitation QR / lien / Bluetooth, création de réseau depuis Android.
- Capacités : `mesh share` / `mesh files`, `mesh ssh` (clés d'hôte publiées, accès même propriétaire), `mesh screen`
  (VNC/RDP du système) ; services protégés filtrés dans le plan de données.
- Fédération : `mesh meshes`, `--mesh`, onglet Fédérations de la console (offre → acceptation → contresignature),
  `mesh federation ls`, sorties `nom@mesh`, Keycloak optionnel (`MESH_FEDERATION_REQUIRE_LOGIN`), migration
  (campagne d'accueil), relais entre meshes (`MESH_FEDERATION_RELAY_URL`).

## Reste à faire

1. Vérifier la mise à jour `hostNetwork` (3 pods prêts, quorum, sortie Internet du pod `exit`, lien direct IPv6 avec
   le OnePlus en 4G après la règle Livebox).
2. Réenrôler les appareils (tablette, OnePlus, portable 0.9.2) dans le nouveau mesh.
3. FROST L1 (parts de secours de la clé d'autorité) : éviter une nouvelle perte du mesh.
4. Comprendre pourquoi le pod 0 en 0.9.0 est passé en `recovery` alors que les pods 1 et 2 (0.7.0) tournaient.
5. Android multi-mesh (et donc migration sur Android), écran de connexion Keycloak sur Android, N7 (latence en veille).
6. Documenter l'IPv6 du lab dans homelab-architecture (DAT réseau) et la décision `hostNetwork` (ADR ou mise à jour d'infra-0039).
7. Partage GitHub avec les collègues ; convention de tag pour homelab-architecture (question ouverte).
8. CybeDefend (audité le 26/11) : déconseillé pour l'instant ; alternative proposée : cargo-audit, cargo-deny, trivy,
   gitleaks, osv-scanner en CI.

## Règles de travail retenues

- Commits en français, préfixés, **jamais de ligne Co-Authored-By** ; CHANGELOG, SUIVI, CONTRACTS et docs à chaque changement.
- `rtk proxy cargo clippy --workspace --all-targets -- -D warnings` et `rtk proxy cargo test --workspace` avant de pousser.
- Aucun secret créé dans le coffre ni par `kubectl create secret` ; mots de passe générés sur les appareils ; ne jamais lire de clé privée.
- Sous-agents un à la fois ; surveiller les limites d'usage (fichier d'état souvent périmé).
