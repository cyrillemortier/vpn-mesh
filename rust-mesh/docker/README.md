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
| `RUST_LOG` | niveau de journalisation |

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
