# vpn-mesh — rust-mesh

VPN mesh pair à pair (WireGuard en espace utilisateur, `boringtun`) écrit en Rust, auto-hébergé : chaque nœud parle directement aux autres ; une autorité (répliquée par Raft depuis 0.4) signe les certificats de membre ; un appareil rejoint le mesh par QR code ou lien d'invitation, même en 4G (relais WSS par le tunnel Cloudflare, aucun port ouvert).

**État : en test, déployé dans le homelab (k3s, PC, Android).** Avancement et reste à faire : **[SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md)**. Documentation : [rust-mesh/docs/README.md](rust-mesh/docs/README.md). Versions : [CHANGELOG.md](CHANGELOG.md). Décisions : ADR `infra-0037`, `infra-0038`, `infra-0039` du référentiel ([archi.priv.mortier.live](https://archi.priv.mortier.live/)), page de wiki `rust-mesh`.

| Client | Forme | Doc |
| --- | --- | --- |
| Linux | service systemd `rust-mesh` + CLI `mesh` (comme Tailscale), module waybar/polybar | [packaging/README.md](rust-mesh/packaging/README.md) |
| Windows | service `mesh-service.exe` + systray `mesh-tray.exe` (wintun) | [docs/test-windows.md](rust-mesh/docs/test-windows.md) |
| macOS | `mesh` + launchd (non testé) | [packaging/README.md](rust-mesh/packaging/README.md) |
| Android | APK (VpnService) : rejoindre par QR code ou lien `https://…/j/…`, inviter, carte du mesh, nœud de sortie | [android/README.md](rust-mesh/android/README.md) |
| Docker | `mesh daemon` configuré par variables d'environnement (GitOps) | [docker/README.md](rust-mesh/docker/README.md) |

Réseau : un seul port **UDP 51820** (WireGuard et plan de contrôle multiplexés).

## Arborescence

| Chemin | Contenu |
| --- | --- |
| `rust-mesh/crates/` | workspace Rust (core, crypto, proto, dataplane, platform, node, daemon, ipc, oidc, web, raft, agent, winsvc, tray, android) |
| `rust-mesh/docs/` | index, contrats d'API (v1 à v12), note de cadrage, PKI interne, bancs, tests ([README](rust-mesh/docs/README.md)) |
| `rust-mesh/scripts/` | tests bout en bout en netns, bancs de débit, builds (Android, CI) |
| `rust-mesh/docker/` | image du démon, images de build (Windows, Android), Keycloak de test |
| `.gitea/workflows/` | CI/CD |
| `system-hooks/` | outils du poste de développement (hors produit) |

## Développer

```sh
cd rust-mesh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
unshare -rn bash scripts/bench-throughput.sh   # banc de débit, sans root
bash scripts/build-android.sh                  # APK dans dist/android/
```

## CI/CD

Gitea Actions sur le runner `ubuntu-latest` (gmktec) ; jobs indépendants, parallèles dès que le runner a plusieurs emplacements :

| Déclencheur | Ce qui se passe |
| --- | --- |
| pull request, push `main` | clippy, tests, build Windows, APK, image Docker + test de fumée |
| push `main`, tout vert | image `harbor.nuc.mortier.live/homelab/rust-mesh:latest` et `:main-<sha7>` |
| tag `vX.Y.Z` | release Gitea (Linux x86_64 et arm64, Windows, DMG macOS, APK) et image `:X.Y.Z`, `:stable` |
| manuel (Actions > release > Run workflow) | essai à blanc de la release : tout est construit, rien n'est publié |

Secret : `HARBOR_PASSWORD`, hérité du niveau global de Gitea (rien à déclarer dans le dépôt).

### Signature de l'APK (secret `ANDROID_KEYSTORE_B64`)

Sans secret, la CI signe l'APK avec une clé debug aléatoire : il ne s'installe pas par-dessus l'application déjà présente et la vérification Android App Links (assetlinks du portail, `MESH_ANDROID_CERT_SHA256`) échoue. Pour signer avec la clé fixe : le keystore debug des builds locaux, créé par `scripts/build-android.sh` dans le cache Docker `rust-mesh/.cache/android-build/home/.android/` (ignoré par Git), empreinte `22:FD:18…:20:48` :

```bash
base64 -w0 rust-mesh/.cache/android-build/home/.android/debug.keystore; echo    # copier la sortie
```

La valeur est rangée dans **Vaultwarden** (compte homelab@, élément « rust-mesh keystore APK (debug) », valeur sur une seule ligne dans les notes) avec le champ personnalisé `sync-targets` = `gitea:vpn-mesh:ANDROID_KEYSTORE_B64=notes` (alias `gitea:homelab-vpn:ANDROID_KEYSTORE_B64=notes` supporté) : le réconciliateur `vault-secrets-sync` (homelab-k8s) écrit le secret Gitea Actions à chaque passage. Ne pas saisir le secret à la main dans Gitea (il serait écrasé). Tout futur dépôt qui construit un APK ajoute sa propre ligne `gitea:<dépôt>:ANDROID_KEYSTORE_B64=notes`. Secrets optionnels, si le keystore n'est pas le debug standard : `ANDROID_KEYSTORE_PASSWORD` (défaut `android`), `ANDROID_KEY_ALIAS` (défaut `androiddebugkey`), `ANDROID_KEY_PASSWORD` (défaut : mot de passe du keystore). Le keystore est décodé dans un fichier temporaire hors dépôt puis copié dans un conteneur éphémère qui re-signe l'APK avec `apksigner` : il n'entre dans aucune couche d'image. Le journal CI affiche l'empreinte SHA-256 du signataire ; la release échoue si un keystore est fourni et que l'empreinte diffère de `ANDROID_CERT_SHA256` (déclarée dans `release.yml`). Sans le secret (forks), le comportement reste celui d'avant. Versions : [CHANGELOG.md](CHANGELOG.md).

## Licence

Copyright (C) 2026 Cyrille Mortier.

Ce programme est un logiciel libre : vous pouvez le redistribuer et/ou le modifier selon les termes de la
[GNU General Public License](LICENSE) publiée par la Free Software Foundation, version 3 de la licence, ou
(à votre choix) toute version ultérieure (`GPL-3.0-or-later`). Il est distribué SANS AUCUNE GARANTIE.
Les dépendances gardent leur propre licence (MIT, Apache-2.0, BSD-3-Clause : compatibles avec la GPL v3).
