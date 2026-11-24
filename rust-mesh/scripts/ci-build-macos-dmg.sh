#!/usr/bin/env bash
# CI : binaire macOS universel (x86_64 + arm64) par cargo-zigbuild depuis Linux, puis DMG (genisoimage).
#   ci-build-macos-dmg.sh <dossier de sortie> [nom]
# Pas de SDK Apple nécessaire (aucun framework lié). DMG non signé ni notarisé.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:?dossier de sortie}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
NAME="${2:-rust-mesh-macos-universal}"
ZIG_VERSION=${ZIG_VERSION:-0.17.1}
export PATH="$HOME/.cargo/bin:$HOME/.local/zig:$PATH"
"$ROOT/scripts/ci-rust.sh" x86_64-apple-darwin aarch64-apple-darwin
if ! command -v zig >/dev/null || [ "$(zig version)" != "$ZIG_VERSION" ]; then
  rm -rf "$HOME/.local/zig"; mkdir -p "$HOME/.local/zig"
  curl -fsSL "https://ziglang.org/download/${ZIG_VERSION}/zig-x86_64-linux-${ZIG_VERSION}.tar.xz" \
    | tar -xJ -C "$HOME/.local/zig" --strip-components=1
fi
command -v cargo-zigbuild >/dev/null || cargo install --locked cargo-zigbuild
command -v genisoimage >/dev/null || { apt-get update -qq && apt-get install -y -qq --no-install-recommends genisoimage xz-utils >/dev/null; }
cd "$ROOT"
cargo zigbuild --release --target universal2-apple-darwin -p mesh-agent
STAGE=$(mktemp -d)/rust-mesh
mkdir -p "$STAGE"
cp target/universal2-apple-darwin/release/mesh "$STAGE/"
cp packaging/macos/com.rustmesh.agent.plist packaging/macos/*.command "$STAGE/"
cat > "$STAGE/LISEZMOI.txt" <<TXT
rust-mesh pour macOS (Intel et Apple Silicon).
1. Double-cliquer sur Installer.command (clic droit > Ouvrir si macOS bloque : application non signée).
2. Dans un terminal : mesh join <invitation>, puis mesh status.
Désinstaller : Desinstaller.command.
TXT
genisoimage -quiet -V rust-mesh -D -R -apple -no-pad -o "$OUT/$NAME.dmg" "$STAGE"
file target/universal2-apple-darwin/release/mesh || true
ls -l "$OUT"
