# Installation de rust-mesh

Le binaire s'appelle `mesh` (`cargo build --release -p mesh-agent`). Le démon
(`mesh up`) exige les droits root / administrateur.

Le binaire `mesh` joue deux rôles : le **démon** (`mesh daemon`, root, géré par
systemd / service Windows / container) et le **client** (`mesh up|down|status|join|invite|leave`,
via IPC : socket Unix `/run/rust-mesh/meshd.sock` ou pipe `\\.\pipe\rust-mesh`, surchargeable par `MESH_SOCKET`).

Parcours « Tailscale-like » :

1. Premier nœud (autorité) : démon lancé avec `MESH_INIT_MESH_NAME=MON_MESH` (voir `/etc/default/rust-mesh`),
   puis `mesh invite --ttl 1h --uses 1` affiche une invitation `rminv1.…`.
2. Chaque nouveau nœud : `mesh join <rminv1…>` (en ligne : contacte les seeds de l'invitation), puis `mesh status`.
3. `mesh down` / `mesh up` ; `mesh leave` oublie le mesh (les clés sont conservées).

Le parcours hors-ligne reste disponible : `mesh init`, `mesh request`, `mesh admit`, `mesh apply`.

Variables d'environnement du démon : `MESH_STATE_DIR`, `MESH_SOCKET`, `MESH_INVITE`, `MESH_NODE_NAME`,
`MESH_LISTEN_PORT`, `MESH_SEEDS` (virgules), `MESH_AUTO_UP`, `MESH_INIT_MESH_NAME`, `MESH_INIT_CIDR`, `RUST_LOG`.
Voir aussi `docker/README.md`.

## Linux (systemd)

```sh
cargo build --release -p mesh-agent
sudo packaging/linux/install.sh        # copie /usr/local/bin/mesh, crée le groupe rust-mesh,
                                       # y ajoute $SUDO_USER, installe et active l'unité
mesh join <rminv1...>                  # (après reconnexion pour le groupe)
journalctl -u rust-mesh -f
sudo packaging/linux/install.sh --uninstall
```

État : `/var/lib/rust-mesh`. Socket : `/run/rust-mesh/meshd.sock` (0660, groupe `rust-mesh`).
Options persistantes (ex. `MESH_INIT_MESH_NAME`) : `/etc/default/rust-mesh`. Le rôle
subnet router nécessite `nft` et l'accès en écriture à `/proc/sys` (déjà autorisé par l'unité).

## macOS (launchd)

Le plus simple : le DMG de la release Gitea (`rust-mesh-vX.Y.Z-macos-universal.dmg`, Intel et Apple Silicon), puis double-clic sur `Installer.command`. Non signé : si macOS bloque, Réglages Système > Confidentialité et sécurité > « Ouvrir quand même ». À la main :

```sh
sudo install -m 0755 mesh /usr/local/bin/mesh
sudo install -m 0644 packaging/macos/com.rustmesh.agent.plist /Library/LaunchDaemons/
sudo launchctl bootstrap system /Library/LaunchDaemons/com.rustmesh.agent.plist
```

Socket du démon : `/var/run/rust-mesh/meshd.sock` (groupe `rust-mesh`, créé par `Installer.command`).

État : `/Library/Application Support/rust-mesh`. Journaux : `/var/log/rust-mesh.log`.

## Windows

1. Placer `mesh.exe` et `wintun.dll` (https://www.wintun.net) dans le même dossier.
2. Dans PowerShell administrateur : `.\packaging\windows\install-service.ps1`
3. `Start-Service rust-mesh`

État : `%ProgramData%\rust-mesh`. Limite connue : `mesh.exe` n'implémente pas
encore le gestionnaire de contrôle de service Windows (TODO) ; en attendant,
lancer `mesh.exe up` depuis une console administrateur.
