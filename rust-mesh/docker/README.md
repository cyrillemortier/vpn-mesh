# rust-mesh en container (Docker / GitOps)

Le container exécute `mesh daemon`. Toute la configuration passe par des variables d'environnement.

Image publiée par la CI Gitea (`.gitea/workflows/`) sur Harbor :

| Tag | Publié par |
|---|---|
| `harbor.nuc.mortier.live/homelab/rust-mesh:latest`, `:main-<sha7>` | chaque push sur `main` (tous les jobs CI verts) |
| `harbor.nuc.mortier.live/homelab/rust-mesh:X.Y.Z`, `:stable` | tag `vX.Y.Z` (avec la release Gitea : binaires Linux/Windows + APK) |

| Variable | Rôle |
|---|---|
| `MESH_INVITE` | invitation `rminv1.…` ; utilisée uniquement tant que le nœud n'a pas de mesh |
| `MESH_NODE_NAME` | nom du nœud (défaut : nom d'hôte) |
| `MESH_LISTEN_PORT` | port UDP (défaut 51820) |
| `MESH_SEEDS` | seeds supplémentaires `hôte:port`, séparés par des virgules |
| `MESH_AUTO_UP` | `true` : démarre le mesh au lancement (défaut : après un join/init réussi, ou état précédent) |
| `MESH_INIT_MESH_NAME`, `MESH_INIT_CIDR` | crée un nouveau mesh (ce nœud devient l'autorité) |
| `MESH_INIT_ROUTES` | avec `MESH_INIT_*` : sous-réseaux routés par le nœud fondateur, séparés par des virgules (ex. `192.168.60.0/24`) |
| `MESH_STATE_DIR` | état persistant (défaut de l'image : `/var/lib/rust-mesh`, à monter en volume) |
| `MESH_SOCKET` | socket IPC (défaut `/run/rust-mesh/meshd.sock`) |
| `MESH_WEB` | `off` : désactive la page de statut (sinon servie sur `<IP mesh>:MESH_WEB_PORT`, réservée aux clients du mesh) |
| `MESH_WEB_PORT` | port de la page de statut (défaut 8080) |
| `MESH_PORTAL_ADDR` | autorité : adresse d'écoute du portail d'enrôlement (ex. `0.0.0.0:8081`) ; absent = désactivé |
| `MESH_PUBLIC_URL`, `MESH_PRIVATE_URL` | URLs publique / privée du portail (ex. `https://mesh.mortier.live`, `https://mesh.priv.mortier.live`) : contenu des QR et liens, `/api/info` |
| `MESH_ANDROID_CERT_SHA256` | empreinte(s) SHA-256 du certificat de signature de l'app Android (`/.well-known/assetlinks.json`) |
| `MESH_PORTAL_ADMIN_GROUP` | groupe voyant/révoquant tous les liens (défaut `admins`) |
| `MESH_RELAY_ADDR` | tout nœud : relais d'enrôlement (ex. `0.0.0.0:8081`), routes publiques relayées à l'autorité par le mesh (Contrats v7) |
| `RUST_LOG` | niveau de journalisation |

## Déployer un mesh : nom public propre à chaque mesh

Aucun nom d'hôte n'est écrit dans le code : l'URL publique d'un mesh vient du déploiement (`MESH_PUBLIC_URL`, `MESH_PRIVATE_URL`), puis voyage dans le lien
d'invitation, le bundle d'admission et le Hello de l'autorité (`relay_url`). Convention retenue : **`https://<uuid du mesh>.mortier.live`** (l'UUID rend le nom
unique et non devinable). `mesh.mortier.live` n'est que le nom du déploiement homelab actuel.

1. Créer le mesh (premier démarrage de l'autorité), puis lire son UUID : `mesh status` (ligne `UUID :`), `mesh status --json` (`mesh.mesh_uuid`) ou `GET /api/info`
   (`mesh_uuid`, plus `mesh_id` en hexadécimal). Le même UUID se lit dans le manifeste du mesh créé.
2. Écrire (GitOps) l'hôte `<uuid>.mortier.live` dans `MESH_PUBLIC_URL` et dans la route publique ; redéployer.
3. Route publique : une IngressRoute portant le label `cloudflare-tunnel.mortier.live/public: "true"` (le réconciliateur Cloudflare Tunnel publie alors l'hôte) vers le Service
   des pods (relais d'entrée, port 8082) ; le portail privé reste sur un autre hôte derrière oauth2-proxy.

```yaml
# Exemple (à adapter) : remplacer <uuid> par la valeur lue à l'étape 1
- name: MESH_PUBLIC_URL
  value: https://<uuid>.mortier.live
- name: MESH_PRIVATE_URL
  value: https://<uuid>.priv.mortier.live
---
apiVersion: traefik.io/v1alpha1
kind: IngressRoute
metadata:
  name: rust-mesh-public
  namespace: rust-mesh
  labels:
    cloudflare-tunnel.mortier.live/public: "true"
spec:
  entryPoints: [web]
  routes:
    - match: Host(`<uuid>.mortier.live`) && (PathPrefix(`/j/`) || PathPrefix(`/api/enroll`) || PathPrefix(`/api/info`) || PathPrefix(`/.well-known/`) || PathPrefix(`/relay`))
      kind: Rule
      services:
        - name: rust-mesh-portail
          port: 8082
```

L'application Android ouvre tout `https://*.mortier.live/j/…` (App Link) ; pour un autre domaine, adapter l'hôte du filtre d'intention de `AndroidManifest.xml`.

## Autorité répliquée (0.4.0, Contrats v11)

| Variable | Rôle |
|---|---|
| `MESH_RAFT=on` | active Raft sur ce nœud (il doit porter le rôle `authority`) |
| `MESH_RAFT_PEERS` | noms des répliques (`rust-mesh-0,rust-mesh-1,rust-mesh-2`) ; fixe aussi le nombre de répliques |
| `MESH_RAFT_ADDR` | écoute du transport Raft (défaut `0.0.0.0:7400`), annoncé sur l'IP mesh |
| `MESH_STATE_KEY_FILE` | fichier secret (32 octets, hex ou base64) : obligatoire dès 2 répliques |
| `MESH_K8S_LEADER_LABEL=on` | le label `rust-mesh.mortier.live/leader=true` suit le leader Raft (remplace `MESH_K8S_LEADER_LEASE`) |

Migration d'une autorité unique : démarrer le pod fondateur avec `MESH_RAFT=on` + `MESH_STATE_KEY_FILE` (et `MESH_RAFT_PEERS`) sur le MÊME volume : l'état est importé, rien à réenrôler.
Créer les autres répliques par invitation `mesh invite --role authority --ttl 7d --uses 2` ; le leader les ajoute seul.

## Portail d'enrôlement (Contrats v5)

Sur l'autorité : `MESH_PORTAL_ADDR=0.0.0.0:8081`. Le portail fait confiance aux en-têtes `X-Forwarded-Email/User/Groups` posés par oauth2-proxy :
**le port ne doit être joignable que par oauth2-proxy et Traefik** (NetworkPolicy). Route publique (Cloudflare Tunnel) : uniquement `/j/`, `/api/enroll`, `/api/info`,
`/.well-known/`, directement vers le portail, avec suppression des en-têtes `X-Forwarded-Email/User/Groups` ; le reste (`/`, `/api/qr`, `/api/codes`) seulement en privé
derrière oauth2-proxy. La page de statut (port 8080 sur l'IP mesh) n'est pas publiée : elle n'est joignable que depuis le mesh.
Client : `mesh join https://mesh.mortier.live/j/<code>#ak=<empreinte>` (ou `MESH_INVITE` avec ce lien).

## Relais d'enrôlement : une seule URL publique, plusieurs pods (Contrats v7)

`MESH_RELAY_ADDR=0.0.0.0:8081` sur **n'importe quel nœud** (les 2 membres k3s, en plus de l'autorité qui garde `MESH_PORTAL_ADDR=0.0.0.0:8081`) démarre un relais
qui n'expose que `/j/<code>`, `/api/info`, `/api/enroll` et `/.well-known/assetlinks.json` et les transmet à l'autorité par le mesh
(`http://<IP mesh de l'autorité>:8080`, découverte via le statut ; 503 tant que le mesh n'est pas établi). Il ne lit ni n'ajoute aucune identité
(seuls `Content-Type`, `Accept` et `X-Forwarded-For` sont transmis), garde la limite de débit (10 enrôlements / min / IP) et répond 404 à tout le reste
(jamais `/api/mesh/*`, `/api/codes`, `/`).

Pour que `mesh.mortier.live` reste disponible si un pod tombe : un **Service unique** dont le sélecteur couvre l'autorité et les 2 membres
(même label sur les 3 pods), port 8081 -> 8081, derrière l'IngressRoute / le Cloudflare Tunnel public. Quel que soit le pod atteint, la demande arrive à l'autorité par le tunnel mesh.
Seule l'autorité porte `MESH_PUBLIC_URL`/`MESH_PRIVATE_URL` (c'est elle qui répond à `/api/info`). Sur les membres, le port 8081 ne doit être joignable que par Traefik / le tunnel
(NetworkPolicy), comme celui du portail. Le portail privé (`/`, `/api/qr`, `/api/codes`) reste réservé à l'autorité derrière oauth2-proxy.

L'API d'invitation par le mesh (`POST /api/mesh/codes`) est servie par l'autorité sur son IP mesh, port `MESH_WEB_PORT` (8080), aux seuls membres dont le certificat porte le droit d'inviter ;
elle n'est pas publiée. Droit d'inviter : `mesh invite --role invite` (nœud admis par invitation en ligne) ou case « peut inviter » du portail (administrateurs).

## Relais WSS et pod leader (0.3.0, Contrats v8)

- `MESH_RELAY_WS=on` : sert la route publique `/relay` (WebSocket) sur le serveur `MESH_RELAY_ADDR` (obligatoire). Premier message dans les 2 s :
  certificat de membre + défi signé ; sinon fermeture immédiate (code 1008), sans session. Limite par IP (`CF-Connecting-IP`), 2 sessions par nœud.
- `MESH_K8S_LEADER_LEASE=<nom>` : élection par Lease Kubernetes (bail 15 s, renouvellement 5 s). Le leader pose le label
  `rust-mesh.mortier.live/leader=true` sur son pod, les autres le retirent (un Service peut le sélectionner pour la route publique).
  Variables : `POD_NAMESPACE`, `POD_NAME` (downward API) ; compte de service monté (`/var/run/secrets/kubernetes.io/serviceaccount`).
- RBAC minimal (dans le namespace du déploiement) :

```yaml
kind: Role
rules:
  - apiGroups: ["coordination.k8s.io"]
    resources: ["leases"]
    verbs: ["get", "create", "update"]
  - apiGroups: [""]
    resources: ["pods"]
    verbs: ["get", "patch"]
```

## Prérequis

`cap_add: NET_ADMIN`, périphérique `/dev/net/tun`, volume pour `/var/lib/rust-mesh`
(les clés d'identité et le certificat y vivent : sans volume, le nœud perd son identité à chaque recréation),
et le port UDP 51820 publié si le nœud doit être joignable. Voir `compose.example.yml`.

## Usage GitOps

1. Sur l'autorité (service systemd ou container avec `MESH_INIT_MESH_NAME`) : `mesh invite --ttl 1h --uses 1`
   (ou `docker exec <ctr> mesh invite`).
2. Stocker l'invitation comme secret (SOPS, sealed-secrets, …) et la passer en `MESH_INVITE`.
3. Au premier démarrage, le container rejoint le mesh en ligne et persiste son certificat dans le volume ;
   aux démarrages suivants `MESH_INVITE` est ignorée (l'invitation peut donc expirer ou être épuisée sans effet).
4. Les invitations ont une durée de vie et un nombre d'usages bornés : générez-en une par nœud.

## Build

```sh
docker build -f docker/Dockerfile -t rust-mesh .     # depuis la racine de rust-mesh
docker exec rust-mesh mesh status
```

## Déploiement k3s

Manifestes : `homelab-k8s/k8s/rust-mesh/` (Application ArgoCD `rust-mesh`). Nœud fondateur du mesh `homelab`, routeur de `192.168.60.0/24`, seed sur la VIP MetalLB `192.168.60.207:51820` (UDP). Réseau du pod, `NET_ADMIN` et `/dev/net/tun` ; `ip_forward` hérité du nœud (le démon ne l'écrit pas s'il vaut déjà 1, `/proc/sys` étant en lecture seule dans un pod). État et clé d'autorité sur un volume Longhorn.

## Nœud de sortie Internet (pod ou conteneur)

Un nœud peut offrir une sortie Internet (Contrats v12) : rôle `exit` accordé par l'autorité (`mesh grant <nœud> exit`, puis `mesh renew` sur le nœud, ou `mesh invite --role exit` à l'enrôlement) et opt-in `MESH_EXIT_NODE=on` (optionnel : `MESH_EXIT_DNS=<ip>`, résolveur annoncé aux clients).
Prérequis du conteneur : `NET_ADMIN` et `/dev/net/tun` (comme pour le subnet router), `ip_forward` actif (hérité du nœud k8s, le démon ne l'écrit pas s'il vaut déjà 1), outils `nft` et `ip` (présents dans l'image : `nftables`, `iproute2`). Le démon crée la table nft `inet rust_mesh` (forward + masquerade du CIDR du mesh vers tout ce qui n'est pas `mesh0`) et la retire à l'arrêt.
Un pod exit ne doit pas lui-même choisir une sortie. Docker positionne la policy FORWARD à DROP : ajouter une règle `DOCKER-USER` si les paquets ne sortent pas.
