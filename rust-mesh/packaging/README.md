# Installation de rust-mesh

Le binaire s'appelle `mesh` (`cargo build --release -p mesh-agent`). Le démon
(`mesh up`) exige les droits root / administrateur.

Parcours d'enrôlement (commun à tous les OS) :

1. Sur le premier nœud : `sudo mesh init --mesh-name MON_MESH`
2. Sur chaque nouveau nœud : `mesh request --name MON_NOEUD` (affiche un token `rmjoin1.`)
3. Sur l'autorité : `sudo mesh admit <rmjoin1...>` (affiche un token `rmadmit1.`)
4. Sur le nouveau nœud : `mesh join <rmadmit1...>`
5. Démarrer le démon, puis `mesh status`.

Le répertoire d'état par défaut dépend de l'OS (surcharge : `--state-dir` ou
variable `RUST_MESH_DIR`).

## Linux (systemd)

```sh
sudo install -m 0755 target/release/mesh /usr/local/bin/mesh
sudo install -m 0644 packaging/linux/rust-mesh.service /etc/systemd/system/
sudo systemctl daemon-reload
# configurer d'abord le nœud (init ou request/join), avec RUST_MESH_DIR=/var/lib/rust-mesh
sudo systemctl enable --now rust-mesh
journalctl -u rust-mesh -f
```

État : `/var/lib/rust-mesh`. Le rôle subnet router nécessite `nft` et l'accès
en écriture à `/proc/sys` (déjà autorisé par l'unité).

## macOS (launchd)

```sh
sudo install -m 0755 target/release/mesh /usr/local/bin/mesh
sudo install -m 0644 packaging/macos/com.rustmesh.agent.plist /Library/LaunchDaemons/
sudo launchctl load -w /Library/LaunchDaemons/com.rustmesh.agent.plist
```

État : `/Library/Application Support/rust-mesh`. Journaux : `/var/log/rust-mesh.log`.

## Windows

1. Placer `mesh.exe` et `wintun.dll` (https://www.wintun.net) dans le même dossier.
2. Dans PowerShell administrateur : `.\packaging\windows\install-service.ps1`
3. `Start-Service rust-mesh`

État : `%ProgramData%\rust-mesh`. Limite connue : `mesh.exe` n'implémente pas
encore le gestionnaire de contrôle de service Windows (TODO) ; en attendant,
lancer `mesh.exe up` depuis une console administrateur.
