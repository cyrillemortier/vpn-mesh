# Installation de rust-mesh

Le binaire principal s'appelle `mesh` (`cargo build --release -p mesh-agent`). Des paquets prêts à l'emploi pour Linux (`x86_64` et `arm64`), Windows (`x86_64`), macOS (`Universal2` DMG) et Android (`APK`) sont publiés à chaque version sur les **Releases GitHub** (`cyrillemortier/vpn-mesh`) et **Releases Gitea** (avec sommes `SHA256SUMS` et SBOM CycloneDX).

Le binaire `mesh` joue deux rôles : le **démon** (`mesh daemon`, privilèges root/administrateur, géré par `systemd` / `launchd` / `mesh-service.exe` / container) et le **client CLI** (`mesh up|down|status|join|invite|exit|dns|ipv6|tag|share|files|ssh|screen|meshes|federation|frost|leave`, via IPC : socket Unix `/run/rust-mesh/meshd.sock` ou pipe `\\.\pipe\rust-mesh`, surchargeable par `MESH_SOCKET`).

## Parcours rapide (façon Tailscale)

1. **Premier nœud (autorité)** : démon lancé avec `MESH_INIT_MESH_NAME=MON_MESH` (voir `/etc/default/rust-mesh` ou Docker/k3s), puis `mesh invite --ttl 1h --uses 1` (ou console locale / QR code).
2. **Nouvel appareil** : `mesh join <lien-https-ou-rminv1>` puis `mesh status`.
3. **Gestion quotidienne** : `mesh down` / `mesh up`, `mesh exit use auto`, `mesh ipv6 on|off`, `mesh dns status`, `mesh meshes`, `mesh leave [<nom|uuid>]`.

Le parcours hors-ligne reste disponible : `mesh init`, `mesh request`, `mesh admit`, `mesh apply`.

Variables d'environnement du démon : voir [docker/README.md](../docker/README.md) et [docs/CONTRACTS.md](../docs/CONTRACTS.md).

## Linux (`systemd`)

```sh
# Depuis les sources (ou décompresser rust-mesh-vX.Y.Z-linux-x86_64.tar.gz)
cargo build --release -p mesh-agent
sudo packaging/linux/install.sh        # copie /usr/local/bin/mesh, crée le groupe rust-mesh,
                                       # y ajoute $SUDO_USER, installe et active l'unité systemd
mesh join "<lien-d-invitation>"        # (après reconnexion pour le groupe rust-mesh)
journalctl -u rust-mesh -f
sudo packaging/linux/install.sh --uninstall
```

- État : `/var/lib/rust-mesh` (multi-mesh dans `meshes/<uuid>/`).
- Socket IPC : `/run/rust-mesh/meshd.sock` (`0660`, groupe `rust-mesh`).
- Options persistantes (ex. `MESH_INIT_MESH_NAME`, `RUST_MESH_WORKERS`) : `/etc/default/rust-mesh`.
- Le rôle routeur de sous-réseau ou nœud de sortie (IPv4 + NAT66 IPv6) utilise `nft`, `ip` (et `iptables`/`ip6tables` si Docker positionne `FORWARD DROP`) ainsi que `/proc/sys` (déjà autorisés dans `rust-mesh.service`).

## macOS (`launchd`)

Le plus simple : télécharger le DMG universel (`rust-mesh-vX.Y.Z-macos-universal.dmg`, Intel et Apple Silicon) depuis les Releases, puis double-cliquer sur `Installer.command`. L'application n'étant pas notarisée Apple : Réglages Système > Confidentialité et sécurité > « Ouvrir quand même ».

Installation manuelle :

```sh
sudo install -m 0755 mesh /usr/local/bin/mesh
sudo install -m 0644 packaging/macos/com.rustmesh.agent.plist /Library/LaunchDaemons/
sudo launchctl bootstrap system /Library/LaunchDaemons/com.rustmesh.agent.plist
```

- Socket du démon : `/var/run/rust-mesh/meshd.sock` (groupe `rust-mesh`, créé par `Installer.command`).
- État : `/Library/Application Support/rust-mesh`. Journaux : `/var/log/rust-mesh.log`.
- Supporte le DNS du mesh (`/etc/resolver/<suffixe>`), les DNS partagés, l'IPv6 ULA et le mode client de sortie Internet (`mesh exit use`, Contrats v36).

## Windows (`x86_64`)

L'archive `rust-mesh-vX.Y.Z-windows-x86_64.zip` contient l'ensemble complet prêt à installer :
- `mesh.exe` (CLI avec console UTF-8 automatique `CP65001`),
- `mesh-service.exe` (service Windows natif `RustMesh` via SCM),
- `mesh-tray.exe` (icône de zone de notification),
- `wintun.dll` (pilote TUN signé `0.14.1`),
- `install.ps1` et `uninstall.ps1`.

Installation (PowerShell administrateur) :

```powershell
.\install.ps1
mesh join "<lien-d-invitation>"
mesh status
```

Détails complets, diagnostic (`%ProgramData%\rust-mesh\service.log`), mode console et cross-compilation MinGW : voir [packaging/windows/README.md](windows/README.md).
