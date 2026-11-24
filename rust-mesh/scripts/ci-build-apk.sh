#!/usr/bin/env bash
# CI : construit l'APK via docker build (sans montage) et le copie dans $1 (défaut : out/).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/../out}"
TAG="ci-${GITHUB_RUN_ID:-local}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"   # absolu : le cd qui suit ne doit pas changer la cible
cd "$ROOT"
docker build -t rust-mesh-android-build -f docker/android-build.Dockerfile docker
docker build --build-arg BUILDER=rust-mesh-android-build -f docker/android-apk.Dockerfile -t "rust-mesh-apk:$TAG" .
cid=$(docker create "rust-mesh-apk:$TAG")
trap 'docker rm -f "$cid" >/dev/null; docker rmi "rust-mesh-apk:$TAG" >/dev/null || true' EXIT
docker cp "$cid:/work/android/app/build/outputs/apk/debug/app-debug.apk" "$OUT/${APK_NAME:-rust-mesh-debug.apk}"
ls -l "$OUT"
