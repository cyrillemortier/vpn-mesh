# Client Android rust-mesh

Application native Kotlin (vues classiques sans Compose, ergonomie façon Tailscale Admin Console) + bibliothèque Rust `mesh-android` (JNI, `libmesh_android.so`) embarquant le moteur WireGuard userspace (`boringtun`).

**Validée en conditions réelles** (tablette Core-T4 et OnePlus 9 `LE2113` sous Android 16 / OxygenOS en 4G seule) : bascule automatique relais WSS → **UDP IPv6 direct (~32–61 ms)**, routage LAN (`192.168.60.0/24`), DNS interne et partagés (`*.priv.mortier.live`, `*.nuc.mortier.live`, `*.lab.mortier.live`) et nœud de sortie double pile IPv4/IPv6.

## Versions et prérequis

- Android Gradle Plugin `8.7.3`, Kotlin `2.0.21`, Gradle `8.10.2`
- JDK 17, `compileSdk = 35`, `targetSdk = 35` (edge-to-edge géré via `WindowInsets`), `minSdk = 26` (Android 8.0+)
- ABI embarquées : `arm64-v8a`, `armeabi-v7a`, `x86_64`
- Dépendances :
  - `androidx.core:core-ktx:1.15.0`
  - `com.google.android.gms:play-services-code-scanner:16.1.0` (scanner QR Google Play Services avec installation à la demande `ModuleInstall`, sans permission caméra)

## Compilation

### Via Docker (recommandé)

L'image `docker/android-build.Dockerfile` embarque Rust, NDK r27, SDK 35 et Gradle :

```sh
scripts/build-android.sh
```

Le script compile `libmesh_android.so` pour les 3 ABI (`cargo ndk`), puis exécute `gradle assembleDebug`. Résultat : `dist/android/rust-mesh-debug.apk` (caches dans `.cache/android-build/`).

Installation par USB :

```sh
adb install -r dist/android/rust-mesh-debug.apk
```

### Sans Docker

```sh
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o android/app/src/main/jniLibs build --release -p mesh-android
cd android && gradle assembleDebug
```

Les releases GitHub et Gitea publient l'APK précompilé et signé (`rust-mesh-vX.Y.Z-android.apk`).

## Fonctionnalités

- **Interface façon Tailscale (`MainActivity.kt`)** : palette claire explicite indépendante du thème sombre système, bandeau de barre d'état edge-to-edge (`statusBarSpacer` + `WindowInsets`), barre supérieure 9 points, onglets compacts `Machines | Trafic & Carte | Fichiers | Ce réseau`, bouton `Add device ▾`, bandeau `Cet appareil` + sélecteur rapide `Exit Node ▾`, recherche instantanée + `Filters ▾`, table `MACHINE / ADDRESSES / VERSION / •••` avec pastilles `tag:<nom>` et badges (`Expiry disabled`, `Subnets`, `Exit Node`, `Authority`, `DNS`, `SSH`, `Files`).
- **Enrôlement multi-modes** :
  - Scan QR code (Google Play Services, avec dialogue d'aide si GMS absent).
  - Lien d'invitation `https://<uuid>.mortier.live/j/<code>#ak=<empreinte>` (App Link ou bouton `intent://` schéma `rustmesh://join?url=…`), invitation `rminv1.…` collée ou partagée.
  - **Bluetooth LE** (`BlePairing.kt`, Contrats v19) : partage et réception d'un lien d'invitation avec code de vérification à 4 chiffres.
  - **Device flow OIDC / Keycloak** (`nativeJoinPrompt` / `nativeJoinCancel`, Contrats v37) : fenêtre « Connexion Keycloak requise » pour les invitations `require_login`.
  - **Connexion VPN automatique** dès la fin d'un `join()` ou `createMesh()`.
- **Créer un réseau local depuis le téléphone (`Ce réseau`, Contrats v27)** : autorité locale à un votant, plage `/16` aléatoire dans `10.64.0.0/10`, invitations sur Wi-Fi local (QR / lien / BLE) sans URL publique, gestion des rôles (`invite`, `exit`) et révocation.
- **Connectivité et routage** :
  - Double pile UDP (`[::]`, `IPV6_V6ONLY=0`) avec `VpnService.protect()` sur le socket WireGuard, les sondes `local_endpoints` (`probe4`/`probe6`) et le client relais WSS.
  - Bascule automatique relais WSS → **UDP IPv6 direct** en 4G (perçage simultané des pare-feu stateful) et affichage du diagnostic NAT (`nat_type`, `public_endpoints`).
  - **Routes de sous-réseaux dynamiques (`AndroidRoutes` + `peer-routes.txt`)** : les sous-réseaux annoncés par les pairs (`192.168.60.0/24`) sont automatiquement routés dans `tun0` (et protégés de `allow_lan = true`) sans perte à la reconstruction du `VpnService`.
  - **Nœud de sortie** : fixe, élection automatique (`auto`) ou répartition par flux, IPv4 + IPv6 (Android 13+ `excludeRoute` scindant `fc00::/7` autour du `/48` ULA).
  - **DNS du mesh et DNS partagés** : résolution `<nom>.<mesh>.mesh` et domaines internes annoncés (`*.priv.mortier.live`) via `10.73.255.254` dès que l'une des deux options est active.
  - **Veille et redémarrage** : `WifiLock` `WIFI_MODE_FULL_LOW_LATENCY` (permission `WAKE_LOCK`, configurable dans les Paramètres) et relance automatique du VPN après redémarrage ou mise à jour de l'APK (`StartReceiver.kt`).
- **Capacités pair-à-pair** : explorateur et transfert de fichiers (`FilesActivity.kt`, partage de dossier optionnel), copie de commande `mesh ssh` et ouverture d'écran distant (`vnc://` / `rdp://`).
- **Journaux** : journalisation Rust intégrée vers `logcat` (`adb logcat -s rust-mesh`).

## App Links et empreinte du certificat

Pour ouvrir directement les liens d'invitation dans l'application, le portail sert `/.well-known/assetlinks.json` avec `MESH_ANDROID_CERT_SHA256` et un bouton de repli `intent://` (`rustmesh://`). L'empreinte fixe utilisée par la CI et le build local est :

`22:FD:18:ED:FF:A9:1E:5E:8D:81:B1:B2:D9:F5:E8:FD:BB:C9:E9:20:23:86:79:4F:71:54:2F:1A:2C:BC:20:48`

Pour inspecter un keystore local :

```sh
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$PWD/.cache/android-build/home/.android:/ks:z" rust-mesh-android-build \
  keytool -list -v -keystore /ks/debug.keystore -storepass android | grep SHA256
```

## Limites connues

- **Mono-mesh** : l'application Android gère un réseau à la fois (`VpnService` unique) ; le multi-mesh simultané et la migration automatique entre meshes restent spécifiques au démon desktop/serveur (Contrats v31/v35).
- **Partage d'écran** : Android peut ouvrir l'écran d'un pair (`vnc://` / `rdp://`), mais n'expose pas son propre écran (`MediaProjection` hors périmètre).
- **App Links sur domaine joker** : Android vérifie le domaine parent pour `*.mortier.live` ; le bouton « Ouvrir dans l'app » de `/j/<code>` contourne cette limite via `intent://`.
