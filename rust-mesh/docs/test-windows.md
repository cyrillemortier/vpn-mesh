# Test du client Windows

> **Historique : test de la version 0.1 en VM (23/11/2026), complété par les évolutions jusqu'à la 1.0.0.** Les releases GitHub et Gitea publient désormais l'archive complète `rust-mesh-vX.Y.Z-windows-x86_64.zip` (`mesh.exe`, `mesh-service.exe`, `mesh-tray.exe`, `wintun.dll`, `install.ps1`, `uninstall.ps1`). Depuis la v36/1.0.0, Windows supporte le client de sortie Internet (`mesh exit use`), le DNS NRPT, l'IPv6 ULA, la console UTF-8 (`CP65001`) et la désactivation automatique des codes ANSI hors terminal. Voir [packaging/windows/README.md](../packaging/windows/README.md) et [README.md](README.md).

**Date :** 23 novembre 2026 (mis à jour le 1er décembre 2026)
**Banc :** [`dist/test-windows/`](../dist/test-windows/), non versionné. Le principe est décrit ci-dessous.

## Montage

```mermaid
flowchart LR
    subgraph host[Poste Fedora - Docker]
        subgraph net[réseau docker meshnet 172.30.0.0/24]
            L[mesh-linux<br/>Fedora 44<br/>autorité 10.73.0.1<br/>172.30.0.10]
            W[mesh-windows<br/>dockurr/windows<br/>VM KVM Windows 10 LTSC<br/>10.73.0.2]
        end
    end
    W <-->|WireGuard + Hello UDP| L
    W -->|HTTP PUT rapport toutes les 20 s<br/>via le tunnel| L
```

- **Nœud Linux** : container Fedora (`NET_ADMIN`, `/dev/net/tun`) qui fait tourner `mesh` en autorité, avec un récepteur HTTP écoutant sur l'IP mesh `10.73.0.1:8080`.
- **Nœud Windows** : VM Windows 10 LTSC (évaluation) lancée par `dockurr/windows`, qui s'installe sans intervention. Le script OEM `install.bat` fait trois choses :
  - il copie `mesh.exe` et `wintun.dll` (0.14.1, SHA-256 vérifié) ;
  - il ouvre le pare-feu (UDP 51821, ICMP et TCP depuis 10.73.0.0/16) ;
  - il lance `mesh up` en tâche planifiée SYSTEM.
- **Enrôlement** : fait hors ligne côté Linux (`init` / `request` / `admit` / `join`). Le state dir est copié tel quel dans la VM, ce qui montre que l'état est portable entre OS.
- **Preuve de connectivité** : la VM envoie toutes les 20 s, via `curl.exe` **à travers le tunnel**, un rapport contenant `mesh status`, ping, `ipconfig`, routes et logs.

## Résultats

| Vérification | Résultat |
|---|:---:|
| Création de l'adaptateur wintun `rust-mesh` | ✅ `10.73.0.2/255.255.0.0` |
| Route du mesh ajoutée automatiquement | ✅ `10.73.0.0/16 On-link` |
| Hello + handshake WireGuard avec le nœud Linux | ✅ « pair connecté » en ~130 ms |
| Ping Windows → Linux (10.73.0.1) | ✅ 0 % de perte, < 1 ms |
| Ping Linux → Windows (10.73.0.2) | ✅ 0 % de perte, ~1,4 ms |
| TCP (HTTP PUT) Windows → Linux via le tunnel | ✅ un rapport reçu toutes les 20 s |
| `mesh status` sous Windows | ✅ le pair `linux-a` est vu `connected` |
| Endpoint observé (≈ STUN) | ✅ `172.30.0.20:51821` |
| Binaire autonome | ✅ aucune DLL MinGW, seulement des DLL système et `wintun.dll` |

## Points corrigés (résolus en 1.0.0)

- ✅ **Accents mal affichés** dans la console Windows (codepage 850) : corrigé en `1.0.0` par appel à `SetConsoleOutputCP(65001)` au démarrage de `mesh` (`crates/mesh-agent/src/main.rs`).
- ✅ **Codes couleur ANSI** dans les fichiers de log : corrigé en `1.0.0` via `.with_ansi(std::io::stderr().is_terminal())` dans `mesh-agent` (et `.with_ansi(false)` dans `mesh-winsvc`).

## Évolutions livrées depuis le banc 0.1 (à rejouer en VM optionnellement)

Les composants suivants sont implémentés, cross-compilés et packagés en CI (`x86_64-pc-windows-gnu`) dans l'archive release `1.0.0` :
- service Windows SCM (`mesh-service.exe install|uninstall|run|console`) ;
- icône systray (`mesh-tray.exe`) et IPC par named pipe (`\\.\pipe\rust-mesh`) ;
- scripts `packaging/windows/install.ps1` et `uninstall.ps1` ;
- DNS NRPT, IPv6 ULA et mode client de sortie Internet (`mesh exit use`, Contrats v36).
