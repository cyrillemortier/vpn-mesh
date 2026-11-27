# Actions à poursuivre (état au 27/11/2026, 18 h 40)

Compagnon de [CONTEXTE-SESSION.md](CONTEXTE-SESSION.md) (synthèse de la session) et de
[SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md). Ce fichier liste ce qui est **en cours** et ce qu'il faut faire **dans chaque
dépôt** pour que l'ensemble soit opérationnel.

## 1. En cours : incident du 27/11 (mesh `homelab` de nouveau sans quorum)

Constat à 18 h 39 :

- À 17 h 26, les conteneurs `rust-mesh-0` (nuc-2) et `rust-mesh-1` (nuc-3) se sont arrêtés (code 255, raison `Unknown`,
  redémarrage du runtime) et `rust-mesh-2` a été évincé de `z640`, passé `NotReady`. Les trois répliques ont donc perdu
  leur état **en même temps** ; l'autorité n'existant qu'en mémoire, le quorum et la clé d'autorité du mesh
  `c02c4085-…` sont perdus (deuxième fois après le 26/11).
- `rust-mesh-0` est en `recovery` (« quorum perdu : récupération nécessaire », comportement voulu v15 : il ne refonde
  pas tant que l'ancre `rust-mesh-ancre` existe), `rust-mesh-1` en `joining`, `rust-mesh-2` n'est pas recréé
  (`OrderedReady` attend que 0 et 1 soient prêts).
- **Ce n'est pas la mise en `hostNetwork`** : le StatefulSet porte bien `hostNetwork: true` (révision `76d9456b6c`),
  mais aucun pod n'a encore été remplacé (la mise à jour progressive attend des pods prêts). Les pods actuels sont
  toujours sur le réseau du cluster (10.42.x).

Pour repartir (décision du propriétaire, irréversible : **tous les appareils devront se réenrôler**) :

```sh
K="ssh mc@192.168.60.22 sudo k3s kubectl -n rust-mesh"
$K get configmap rust-mesh-ancre -o yaml > ancre-c02c4085.yaml   # copie, hors dépôt
$K delete configmap rust-mesh-ancre                               # le pod 0 refonde un mesh
$K delete pod rust-mesh-0 rust-mesh-1                             # recréés en hostNetwork
# puis vérifier : 3 pods prêts, hostNetwork=true, IP = IP du nœud
$K get pods -o wide
$K exec rust-mesh-0 -- mesh status        # nouvel UUID
$K exec rust-mesh-0 -- mesh show          # Routes : 192.168.60.0/24 (MESH_INIT_ROUTES, 0.9.2)
$K exec rust-mesh-0 -- mesh grant rust-mesh-0 dns   # puis : mesh renew
$K exec rust-mesh-0 -- mesh grant <pod de sortie> exit
```

Après refondation, le **nouvel UUID** change les noms d'hôte : voir § 3 (homelab-k8s).

## 2. homelab-vpn (ce dépôt)

1. **FROST L1 (priorité haute)** : parts de secours de la clé d'autorité hors cluster (`mesh recover --with-shares`),
   pour qu'une perte simultanée des trois répliques ne détruise plus le mesh (deux incidents en deux jours).
   Envisager aussi un stockage Raft persistant chiffré (`MESH_RAFT_STORAGE` ≠ `memory`, clé hors cluster).
2. Comprendre pourquoi le pod 0 en 0.9.0 est passé en `recovery` le 26/11 alors que les pods 1 et 2 (0.7.0) tournaient
   (pod 0 hors du quorum depuis 0.7.0 ?).
3. `hostNetwork` : vérifier sur le nœud que l'interface `mesh0`, les règles `ip rule` (priorités du mesh) et la table
   nft `inet rust_mesh` cohabitent avec k3s (flannel, kube-proxy) ; vérifier la sortie Internet du pod `exit`
   (chaîne FORWARD de l'hôte). Si un problème apparaît : retirer `hostNetwork` (§ 3) — le mesh fonctionne sans.
4. Valider en vrai : lien direct IPv6 OnePlus (4G) ↔ pod, DNS partagé `*.priv.mortier.live`, accès `192.168.60.0/24`.
5. Android : multi-mesh, migration, écran de connexion Keycloak, N7 (latence en veille).
6. CI sécurité proposée (alternative à CybeDefend, audité et déconseillé) : `cargo-audit`, `cargo-deny`, `trivy fs`,
   `gitleaks`, `osv-scanner`.
7. Partage GitHub (`cyrillemortier/vpn-mesh`, privé) avec les collègues : identifiants et niveau d'accès à fournir.

## 3. homelab-k8s (GitOps ArgoCD)

1. **Après refondation** : remplacer l'UUID `c02c4085-008d-0acd-ca8b-0150872b88e0` par le nouveau dans
   `k8s/rust-mesh/rust-mesh.yaml` (`MESH_PUBLIC_URL`, `MESH_PRIVATE_URL`), `k8s/rust-mesh/portail.yaml` (règles `Host`
   et commentaires) et `k8s/gatus/gatus.yaml` (3 sondes) ; idem dans le manifeste de référence
   `homelab-vpn/rust-mesh/docker/k8s/rust-mesh.yaml`. Les noms DNS (`<uuid>.mortier.live`, `<uuid>.priv.mortier.live`)
   sont couverts par les jokers existants.
2. `hostNetwork: true` + `dnsPolicy: ClusterFirstWithHostNet` (commit `a596f64`) : la NetworkPolicy
   `rust-mesh-admission` ne s'applique plus à ces pods (ports 7400/8081–8084 sur l'IP du nœud ; Raft et admission sont
   authentifiés, la console reste liée à l'IP du nœud). À documenter ou à compléter par un pare-feu hôte si besoin.
3. Le Service `rust-mesh-relais` : son commentaire propose de revenir au seul pod 0 ; depuis 0.8.0 (relais entre
   répliques) ce n'est plus nécessaire — retirer le commentaire une fois le relais validé.
4. Annotations MetalLB dépréciées sur les Services `rust-mesh-0/1/2` (`metallb.universe.tf/*`) : passer aux
   annotations `metallb.io/*`.

## 4. terraform-homelab

1. Appliqués : `v1.2.75` (RB5009 : IPv6 en sortie, `modules/mikrotik-router/ipv6.tf`) et `v1.2.76` (CRS328 : pont
   `br-core` géré, querier IGMP/MLD, MLD v2). Rien à faire, sauf surveiller le plan suivant (pas de dérive).
2. Keycloak `proxy-sso` : retirer les URI `https://mesh.priv.mortier.live/…` (alias supprimé le 26/11).
3. Si le mode Keycloak de la fédération est voulu (`MESH_FEDERATION_REQUIRE_LOGIN=true`) : client public `rust-mesh`
   avec device flow et claim `groups`, groupe admin du mesh.

## 5. Livebox (manuel, pas de dépôt)

1. **Règle de pare-feu IPv6 à ajouter** (mode « Personnalisé » = liste des sorties autorisées) :
   « rust-mesh, UDP, ports destination 1024-65535, accepter ». Sans elle, l'UDP sortant du lab vers les téléphones est
   bloqué et les liens restent par le relais. Même règle conseillée en IPv4.
2. Délégation IPv6 en place : `2a01:cb15:858e:e6f1::/64` vers le RB5009 (préfixe `/56` de la Livebox).

## 6. homelab-architecture

1. DAT réseau : IPv6 du VLAN 60 (sortie seulement, préfixe délégué, pare-feu à états, querier du CRS328).
2. Décision `hostNetwork` pour rust-mesh (ADR dédiée ou révision d'infra-0039) et refus de la double pile k3s
   (reconstruction du cluster nécessaire).
3. Wiki `rust-mesh.md` : nouveaux noms (UUID du mesh refondé), alias `mesh.*` supprimés, incidents des 26 et 27/11.
4. Question ouverte : convention de tag pour les versions du dépôt d'architecture.

## 7. Appareils

1. Réenrôler la tablette (Core_T4), le OnePlus 9 et le portable dans le mesh refondé (APK 0.9.2 déjà installé ;
   binaire 0.9.2 à installer sur le portable).
2. OnePlus : réactiver « DNS du mesh » dans les Paramètres de l'appli, relancer le VPN.
