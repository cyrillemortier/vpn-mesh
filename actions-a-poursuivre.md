# Actions hors dépôt à poursuivre (état au 1er décembre 2026 — v1.0.0)

Compagnon de [CONTEXTE-SESSION.md](CONTEXTE-SESSION.md) et [SUIVI-AVANCEMENT.md](SUIVI-AVANCEMENT.md).

L'ensemble du code, des tests (unitaires, intégration, fuzzing protocole, partition réseau Raft), des pipelines CI/CD/sécurité et de la documentation dans le dépôt **`vpn-mesh`** est finalisé en **version 1.0.0**. Ce fichier recense uniquement les actions d'exploitation dans les dépôts compagnons du homelab ou sur matériel physique.

## 1. Dépôt `vpn-mesh` — ✅ Terminé (v1.0.0)

- ✅ Incident du 27/11 résolu : mesh refondé sous l'UUID `6448624b-50fc-321b-3906-490dfca8a7b2`, 3 pods en `hostNetwork: true` opérationnels.
- ✅ Perçage direct IPv6 en 4G validé (`protect_fd`, `FWMARK 0x1274`, ~32–61 ms sur OnePlus `LE2113`) + accès `192.168.60.0/24` et DNS `*.priv/lab/nuc.mortier.live` validés sur Linux et Android.
- ✅ FROST 2-sur-3 branché à l'autorité (`AuthCmd::PreSigned`, `mesh frost dkg|backup-share|status`, `mesh recover --with-shares`).
- ✅ Android : UI Tailscale, SDK 35 edge-to-edge, correctif Android 16, `WifiLock`, OIDC device flow, `AndroidRoutes`, connexion auto.
- ✅ CI sécurité (`cargo-audit`, `cargo-deny` + `deny.toml`, `gitleaks`, Trivy), SBOM CycloneDX, correction `pages.yml`, fuzzing protocole, test de partition Raft, UTF-8/ANSI Windows CLI, manifeste `metallb.io/*`, documentation synchronisée.
- ⏭️ **Action manuelle lors de la mise en ligne** : créer et pousser le tag `v1.0.0` après fusion de la PR pour déclencher la GitHub Release et l'image Harbor `:1.0.0`.

## 2. `homelab-k8s` (GitOps ArgoCD)

1. Mettre à jour l'image du StatefulSet `rust-mesh` vers `harbor.nuc.mortier.live/homelab/rust-mesh:1.0.0` (aligné avec le manifeste de référence `rust-mesh/docker/k8s/rust-mesh.yaml`).
2. Migrer les annotations MetalLB dépréciées (`metallb.universe.tf/*` → `metallb.io/*`) sur les Services `rust-mesh-0/1/2` (déjà fait dans le manifeste de référence).
3. Vérifier/nettoyer le commentaire obsolète sur le Service `rust-mesh-relais` (le relais inter-répliques est actif depuis `0.8.0`).
4. **Recommandé (résilience)** : basculer l'autorité en mode FROST 2-sur-3 (`mesh frost dkg`) et archiver 2 parts de secours (`mesh frost backup-share`) hors cluster afin qu'une coupure simultanée des 3 nœuds k3s permette une restauration sans réenrôlement (`mesh recover --with-shares`).

## 3. `terraform-homelab`

1. Keycloak `proxy-sso` : retirer les anciennes URI `https://mesh.priv.mortier.live/…` (alias supprimé).
2. Optionnel : si le mode Keycloak pour la fédération ou les invitations `require_login` est activé (`MESH_FEDERATION_REQUIRE_LOGIN=true`), provisionner le client public `rust-mesh` (device flow + claim `groups`).

## 4. `homelab-architecture`

1. DAT réseau : documenter l'IPv6 du VLAN 60 (délégation Livebox `/64`, pare-feu à états RB5009, querier MLD v2 CRS328).
2. Mettre à jour l'ADR `infra-0039` / `infra-0041` avec le choix `hostNetwork: true` + `FWMARK 0x1274` pour le perçage direct IPv6.
3. Mettre à jour le wiki `rust-mesh.md` (UUID `6448624b-50fc-321b-3906-490dfca8a7b2`, v1.0.0, lien vers GitHub Pages).

## 5. Matériel & essais complémentaires (optionnels)

1. Mettre à jour les appareils existants (`latitude7330`, `Core-T4`, `OnePlus LE2113`) vers les binaires / APK `1.0.0`.
2. Essais terrain optionnels :
   - client macOS (`rust-mesh-v1.0.0-macos-universal.dmg`) sur un Mac physique ;
   - banc Windows complet (`install.ps1`, `mesh-service.exe`, `mesh-tray.exe`, `mesh exit use`) ;
   - fédération réelle entre deux clusters distincts ;
   - partage de fichiers / SSH / écran entre PC Linux et Android.
