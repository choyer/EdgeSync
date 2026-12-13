#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT_DIR/Cargo.toml" | head -n1)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

STAGE="$WORK_DIR/EdgeSync-$VERSION"
mkdir -p "$STAGE"
cp -a "$ROOT_DIR/Cargo.toml" "$ROOT_DIR/Cargo.lock" "$ROOT_DIR/LICENSE" \
      "$ROOT_DIR/README.md" "$ROOT_DIR/src" "$ROOT_DIR/helper" \
      "$ROOT_DIR/contrib" "$ROOT_DIR/assets" "$STAGE/"

tar -czf "$WORK_DIR/edgesync-$VERSION.tar.gz" -C "$WORK_DIR" "EdgeSync-$VERSION"
cp "$ROOT_DIR/packaging/arch/PKGBUILD" "$WORK_DIR/PKGBUILD"
sed -i "s|^pkgver=.*|pkgver=$VERSION|" "$WORK_DIR/PKGBUILD"
sed -i "s|^source=.*|source=(\"edgesync-$VERSION.tar.gz\")|" "$WORK_DIR/PKGBUILD"

for cmd in cargo rustc makepkg; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Error: required command '$cmd' not found on PATH." >&2
    exit 1
  fi
done

# Pass --nodeps so makepkg uses the active PATH toolchain (e.g. mise-managed cargo)
# instead of requiring the pacman 'cargo' package while PKGBUILD keeps makedepends=('cargo' 'git').
(cd "$WORK_DIR" && makepkg --noconfirm --nodeps)

OUT_PKG="$(ls "$WORK_DIR"/edgesync-"$VERSION"-*.pkg.tar.zst)"
cp "$OUT_PKG" "$ROOT_DIR/packaging/arch/"
echo "Built Arch package: $ROOT_DIR/packaging/arch/$(basename "$OUT_PKG")"
