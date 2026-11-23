# Client Android rust-mesh

Application Kotlin (vues classiques, sans Compose) + bibliothèque Rust `mesh-android`
(JNI, `libmesh_android.so`) qui embarque le moteur WireGuard userspace.
Le code n'a pas pu être compilé ni testé sur Android lors de sa rédaction.

## Versions

- Android Gradle Plugin 8.7.3, Kotlin 2.0.21, Gradle 8.9+ (wrapper à générer : `gradle wrapper`)
- JDK 17, compileSdk/targetSdk 35, minSdk 26
- `androidx.core:core-ktx:1.15.0`

## Compilation

1. Outils Rust :
   ```
   cargo install cargo-ndk
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   ```
   (le NDK doit être installé, `ANDROID_NDK_HOME` défini)
2. Bibliothèque native, depuis la racine du workspace :
   ```
   cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release -p mesh-android
   ```
   Ajouter `-t armeabi-v7a -t x86_64` pour les autres ABI.
3. Application : ouvrir `android/` dans Android Studio, ou `cd android && gradle assembleDebug`.

## Enrôlement

1. Sur le téléphone : « Générer demande » -> token `rmjoin1.…` (copié, partage possible).
2. Sur l'autorité : `mesh admit <token>` -> token `rmadmit1.…`.
3. Coller ce token dans l'application, « Rejoindre ».
4. « Connecter » (autorisation VPN système au premier lancement).

Les données (clés, certificat) sont dans `filesDir/rust-mesh`.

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
