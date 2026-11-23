# Client Android rust-mesh

Application Kotlin (vues classiques, sans Compose) + bibliothèque Rust `mesh-android`
(JNI, `libmesh_android.so`) qui embarque le moteur WireGuard userspace.
L'APK se compile, mais n'a pas été testé sur un appareil.

## Versions

- Android Gradle Plugin 8.7.3, Kotlin 2.0.21, Gradle 8.9+ (wrapper à générer : `gradle wrapper`)
- JDK 17, compileSdk/targetSdk 35, minSdk 26
- `androidx.core:core-ktx:1.15.0`

## Compilation

Tout est fait dans Docker (image `docker/android-build.Dockerfile` : Rust, NDK r27, SDK 35, Gradle 8.10) :

```
scripts/build-android.sh
```

Le script construit l'image (en cache), compile `libmesh_android.so` pour arm64-v8a, armeabi-v7a et
x86_64 (`cargo ndk`), puis `gradle assembleDebug`. Résultat : `dist/android/rust-mesh-debug.apk`
(signé avec la clé debug). Caches dans `.cache/android-build/`.

Installation sur un téléphone (débogage USB activé) :

```
adb install -r dist/android/rust-mesh-debug.apk
```

Sans Docker : `cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release -p mesh-android`
puis `cd android && gradle assembleDebug` (NDK et SDK requis).

## Utilisation

1. Sur une machine du mesh, créer une invitation (`rminv1.…`).
2. Sur le téléphone, ouvrir l'application puis « Rejoindre un réseau » :
   - coller l'invitation, ou
   - la partager vers « Rust Mesh » (partage de texte Android), ou
   - ouvrir un lien `rustmesh://join?invite=rminv1.…`.
   Le nom de l'appareil est pré-rempli avec le modèle du téléphone.
3. « Connecter » (autorisation VPN système au premier lancement). L'écran principal affiche l'état,
   le nom du réseau, l'IP du mesh, le nombre de pairs et la liste des pairs (rafraîchie toutes les 2 s).
4. « Déconnecter » dans l'application ou depuis la notification.

Les données (clés, certificat) sont dans `filesDir/rust-mesh`.
L'ancien flux manuel demande/admission (`nativeRequest`/`nativeJoin`) n'est plus dans l'interface
mais reste disponible côté JNI.

## Limitations

- Pas de traversée de NAT au-delà de la phase 1 (Hello, hints, perforation simple).
- Les routes de sous-réseaux annoncées par des pairs ne sont pas appliquées dynamiquement
  (`NoRoutes`) : seule la plage d'adresses du mesh est routée à l'établissement ;
  pour de nouvelles routes de pairs il faut ré-établir le VPN (Déconnecter/Connecter).
- Batterie : keepalive WireGuard à 25 s et Hello périodiques ; le service reste au premier plan.
- Pas de reconnexion automatique au changement de réseau (le socket UDP est lié à 0.0.0.0, le roaming
  des pairs est géré par le moteur).
- IPv6 ignoré. Pas de journaux dans logcat (pas d'`android_logger`).
- `nativeRequest` renvoie `ERROR: …` en cas d'échec.
