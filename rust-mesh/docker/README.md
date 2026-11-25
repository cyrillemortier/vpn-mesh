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

## Déployer un mesh à 3 votants en mémoire (0.5.0, Contrats v13)

Trois pods identiques (StatefulSet, anti-affinité), **sans volume** : l'état de l'autorité vit en RAM (`emptyDir` en mémoire) et se réplique par le quorum (2 pods sur 3). Le pod 0 fonde le mesh (`MESH_INIT_*`, réservé au pod nommé par `MESH_INIT_NODE`) ; les deux autres rejoignent avec **une invitation normale** (le seul secret, `rust-mesh-invite`), puis sont **promus par le quorum** (`mesh grant <pod> authority`) : le leader les ajoute apprenants puis votants. Aucune clé d'état (`MESH_STATE_KEY_FILE`), aucune invitation `authority`, aucun PVC.

| Variable | Rôle |
|---|---|
| `MESH_RAFT_STORAGE=memory` | défaut avec `MESH_RAFT=on` : journal, vote et instantanés en RAM ; `disk` : magasin scellé (`MESH_STATE_KEY_FILE`) |
| `MESH_INIT_NODE=<nom>` | seul ce nœud fonde le mesh, et seulement sans `MESH_INVITE` (sinon il rejoint : jamais de nouveau mesh après une perte d'état) |

Étapes (détail dans l'en-tête du manifeste) : appliquer ; créer l'invitation sur `rust-mesh-0` (`mesh invite --ttl 7d --uses 20`) et la ranger dans Vaultwarden (`k8s:rust-mesh/rust-mesh-invite:MESH_INVITE=password`) ; redémarrer les pods 1 et 2 ; `mesh grant rust-mesh-1 authority` et `rust-mesh-2` ; `mesh grant rust-mesh-0 exit` pour offrir la sortie (pris en compte sans redémarrage). Chaque redémarrage de pod consomme une utilisation de l'invitation et l'invitation expire : la renouveler avant (`mesh invite` sur un pod).
Perte d'un pod : il repart vide, rejoint avec l'invitation (nouvelle identité, l'ancienne est révoquée puis retirée du quorum), puis est promu de nouveau. Perte de **tous** les pods : l'état est perdu (voir Contrats v13, « Limites »).

Le dossier d'état est en RAM : la clé d'autorité et l'IPAM n'atteignent jamais un disque ; la limite mémoire du pod (384 Mi) compte ce stockage. Manifeste complet (`homelab-k8s/k8s/rust-mesh/rust-mesh.yaml`, à appliquer après suppression de l'ancien Deployment, du StatefulSet `rust-mesh-membre` et du PVC `rust-mesh-state`) :

```yaml
# rust-mesh 0.5.0 : mesh « homelab », quorum Raft de 3 pods identiques, état en mémoire (ADR infra-0039).
# Aucun volume : l'état de l'autorité (IPAM, révocations, clé, journal Raft) vit en RAM (emptyDir Memory) ;
# la durabilité est celle du quorum (2 pods sur 3). Le contexte signé du mesh est aussi porté par chaque appareil.
#
# Démarrage :
#   1. Appliquer ce fichier. Le pod 0 (MESH_INIT_NODE) fonde le mesh ; les pods 1 et 2 attendent une invitation.
#   2. K="ssh mc@192.168.60.22 sudo k3s kubectl"
#      $K -n rust-mesh exec rust-mesh-0 -- mesh invite --ttl 7d --uses 20
#      -> la ranger dans Vaultwarden (« rust-mesh invitation membres »), sync-targets :
#         k8s:rust-mesh/rust-mesh-invite:MESH_INVITE=password
#   3. $K -n rust-mesh delete pod rust-mesh-1 rust-mesh-2     (ils lisent MESH_INVITE et rejoignent comme membres)
#   4. $K -n rust-mesh exec rust-mesh-0 -- mesh grant rust-mesh-1 authority
#      $K -n rust-mesh exec rust-mesh-0 -- mesh grant rust-mesh-2 authority
#      (promotion par le quorum : chaque pod renouvelle son certificat, redémarre son moteur, rejoint Raft)
#   5. $K -n rust-mesh exec rust-mesh-0 -- mesh grant rust-mesh-0 exit    (le moteur recharge son certificat tout de suite)
# Une fois le Secret créé, un pod qui perd son état REJOINT (jamais de nouveau mesh) : renouveler l'invitation avant
# son expiration, chaque redémarrage de pod consomme une utilisation.
apiVersion: v1
kind: Namespace
metadata:
  name: rust-mesh
---
# Service sans IP : identité réseau stable des pods du StatefulSet (rust-mesh-0.rust-mesh-raft…). Le transport Raft
# (port 7400) passe en réalité par l'IP mesh, dans le tunnel WireGuard ; ce Service documente le port et sert de serviceName.
apiVersion: v1
kind: Service
metadata:
  name: rust-mesh-raft
  namespace: rust-mesh
spec:
  clusterIP: None
  publishNotReadyAddresses: true
  selector:
    app: rust-mesh
  ports:
    - name: raft
      port: 7400
      targetPort: 7400
      protocol: TCP
---
apiVersion: apps/v1
kind: StatefulSet
metadata:
  name: rust-mesh
  namespace: rust-mesh
spec:
  serviceName: rust-mesh-raft
  replicas: 3
  podManagementPolicy: Parallel
  selector:
    matchLabels:
      app: rust-mesh
  template:
    metadata:
      labels:
        app: rust-mesh
        rust-mesh.mortier.live/portail: "true"
    spec:
      enableServiceLinks: false
      nodeSelector:
        kubernetes.io/arch: amd64
      affinity:
        podAntiAffinity:
          requiredDuringSchedulingIgnoredDuringExecution:
            - topologyKey: kubernetes.io/hostname
              labelSelector:
                matchLabels:
                  app: rust-mesh
      containers:
        - name: rust-mesh
          image: harbor.nuc.mortier.live/homelab/rust-mesh:0.5.0
          imagePullPolicy: IfNotPresent
          env:
            - name: MESH_NODE_NAME
              valueFrom:
                fieldRef:
                  fieldPath: metadata.name # rust-mesh-0, -1, -2
            # Fondation : réservée au pod 0, et seulement s'il n'a pas d'invitation (sinon il rejoint le mesh existant).
            - name: MESH_INIT_NODE
              value: rust-mesh-0
            - name: MESH_INIT_MESH_NAME
              value: homelab
            - name: MESH_INIT_CIDR
              value: 10.73.0.0/16
            - name: MESH_INIT_ROUTES
              value: 192.168.60.0/24
            # Invitation normale (étape 2), seul secret nécessaire. Absente au tout premier démarrage.
            - name: MESH_INVITE
              valueFrom:
                secretKeyRef:
                  name: rust-mesh-invite
                  key: MESH_INVITE
                  optional: true
            - name: MESH_LISTEN_PORT
              value: "51820"
            # Un seed par pod (VIP MetalLB .207/.208/.209) : les clients gardent un seed si un pod tombe.
            - name: MESH_SEEDS
              value: 192.168.60.207:51820,192.168.60.208:51820,192.168.60.209:51820
            - name: MESH_AUTO_UP
              value: "true"
            # Portail d'enrôlement (portail.yaml) et entrée publique : servis par tout pod devenu autorité.
            - name: MESH_PORTAL_ADDR
              value: 0.0.0.0:8081
            - name: MESH_PUBLIC_URL
              value: https://mesh.mortier.live
            - name: MESH_PRIVATE_URL
              value: https://mesh.priv.mortier.live
            - name: MESH_RELAY_ADDR
              value: 0.0.0.0:8082
            - name: MESH_RELAY_WS
              value: "on"
            - name: MESH_ANDROID_CERT_SHA256
              value: "22:FD:18:ED:FF:A9:1E:5E:8D:81:B1:B2:D9:F5:E8:FD:BB:C9:E9:20:23:86:79:4F:71:54:2F:1A:2C:BC:20:48"
            # Quorum Raft en mémoire (Contrats v13) : pas de MESH_STATE_KEY_FILE, pas de volume.
            - name: MESH_RAFT
              value: "on"
            - name: MESH_RAFT_STORAGE
              value: memory
            - name: MESH_RAFT_ADDR
              value: 0.0.0.0:7400
            - name: MESH_RAFT_PEERS
              value: rust-mesh-0,rust-mesh-1,rust-mesh-2
            - name: MESH_RAFT_REPLICAS
              value: "3"
            # Nœud de sortie : offert dès que `mesh grant <pod> exit` a été fait (rechargement à chaud du certificat).
            - name: MESH_EXIT_NODE
              value: "on"
            - name: RUST_LOG
              value: info
            - name: TZ
              value: Europe/Paris
          ports:
            - name: wireguard
              containerPort: 51820
              protocol: UDP
            - name: raft
              containerPort: 7400
              protocol: TCP
            - name: portail
              containerPort: 8081
              protocol: TCP
            - name: entree
              containerPort: 8082
              protocol: TCP
          securityContext:
            capabilities:
              add: [NET_ADMIN]
          volumeMounts:
            - name: state
              mountPath: /var/lib/rust-mesh
            - name: tun
              mountPath: /dev/net/tun
          readinessProbe:
            exec:
              command: [mesh, status]
            periodSeconds: 30
          resources:
            requests:
              cpu: 20m
              memory: 64Mi
            limits:
              memory: 384Mi # l'état en RAM (emptyDir Memory) compte dans la limite du pod
      volumes:
        - name: state
          emptyDir:
            medium: Memory
            sizeLimit: 64Mi
        - name: tun
          hostPath:
            path: /dev/net/tun
            type: CharDevice
---
# Une VIP UDP par pod (les pairs doivent joindre CHAQUE pod, pas un équilibrage entre eux).
apiVersion: v1
kind: Service
metadata:
  name: rust-mesh-0
  namespace: rust-mesh
  annotations:
    metallb.universe.tf/address-pool: homelab-pool
    metallb.universe.tf/loadBalancerIPs: 192.168.60.207
spec:
  type: LoadBalancer
  externalTrafficPolicy: Local
  selector:
    statefulset.kubernetes.io/pod-name: rust-mesh-0
  ports:
    - name: wireguard
      port: 51820
      targetPort: 51820
      protocol: UDP
---
apiVersion: v1
kind: Service
metadata:
  name: rust-mesh-1
  namespace: rust-mesh
  annotations:
    metallb.universe.tf/address-pool: homelab-pool
    metallb.universe.tf/loadBalancerIPs: 192.168.60.208
spec:
  type: LoadBalancer
  externalTrafficPolicy: Local
  selector:
    statefulset.kubernetes.io/pod-name: rust-mesh-1
  ports:
    - name: wireguard
      port: 51820
      targetPort: 51820
      protocol: UDP
---
apiVersion: v1
kind: Service
metadata:
  name: rust-mesh-2
  namespace: rust-mesh
  annotations:
    metallb.universe.tf/address-pool: homelab-pool
    metallb.universe.tf/loadBalancerIPs: 192.168.60.209
spec:
  type: LoadBalancer
  externalTrafficPolicy: Local
  selector:
    statefulset.kubernetes.io/pod-name: rust-mesh-2
  ports:
    - name: wireguard
      port: 51820
      targetPort: 51820
      protocol: UDP
```

## Autorité répliquée (0.4.0, Contrats v11)

| Variable | Rôle |
|---|---|
| `MESH_RAFT=on` | active Raft sur ce nœud (il doit porter le rôle `authority`) |
| `MESH_RAFT_PEERS` | noms des répliques (`rust-mesh-0,rust-mesh-1,rust-mesh-2`) ; fixe aussi le nombre de répliques |
| `MESH_RAFT_ADDR` | écoute du transport Raft (défaut `0.0.0.0:7400`), annoncé sur l'IP mesh |
| `MESH_STATE_KEY_FILE` | fichier secret (32 octets, hex ou base64) : obligatoire dès 2 répliques en `MESH_RAFT_STORAGE=disk` ; inutile en `memory` (0.5.0) |
| `MESH_K8S_LEADER_LABEL=on` | le label `rust-mesh.mortier.live/leader=true` suit le leader Raft (remplace `MESH_K8S_LEADER_LEASE`) |

Migration d'une autorité unique : démarrer le pod fondateur avec `MESH_RAFT=on` + `MESH_STATE_KEY_FILE` (et `MESH_RAFT_PEERS`) sur le MÊME volume : l'état est importé, rien à réenrôler.
Créer les autres répliques par invitation `mesh invite --role authority --ttl 7d --uses 2` ; le leader les ajoute seul. **Depuis 0.5.0** : invitation normale puis `mesh grant <nœud> authority` (voir ci-dessus).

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
