#!/usr/bin/env bash
# Construit l'APK debug Android dans Docker -> dist/android/rust-mesh-debug.apk
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
IMAGE=rust-mesh-android-build

docker build -t "$IMAGE" -f docker/android-build.Dockerfile docker

CACHE="$ROOT/.cache/android-build"
mkdir -p "$CACHE/cargo" "$CACHE/gradle" "$CACHE/home" dist/android
# Registre cargo de l'hôte réutilisé en lecture seule comme amorce du cache.
if [ -d "$HOME/.cargo/registry" ] && [ ! -e "$CACHE/cargo/registry" ]; then
    cp -r "$HOME/.cargo/registry" "$CACHE/cargo/registry" 2>/dev/null || true
fi

docker run --rm \
    --user "$(id -u):$(id -g)" \
    -e HOME=/cache/home -e CARGO_HOME=/cache/cargo -e GRADLE_USER_HOME=/cache/gradle \
    -e CARGO_TARGET_DIR=/cache/target \
    -v "$ROOT:/work:z" \
    -v "$CACHE:/cache:z" \
    -w /work \
    "$IMAGE" bash -euc '
        cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 \
            -o android/app/src/main/jniLibs build --release -p mesh-android
        # Seule libmesh_android.so est chargée ; cargo-ndk copie aussi les cdylib des dépendances.
        find android/app/src/main/jniLibs -name "*.so" ! -name "libmesh_android.so" -delete
        cd android && gradle --no-daemon assembleDebug
    '

cp android/app/build/outputs/apk/debug/app-debug.apk dist/android/rust-mesh-debug.apk
ls -l dist/android/rust-mesh-debug.apk
