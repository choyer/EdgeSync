#!/usr/bin/env bash
# Builds, locally GPG-signs, and publishes a versioned Arch/Omarchy release to GitHub.
# Your GPG private key never leaves this machine.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REPO_SLUG="choyer/EdgeSync"
KEY_ID="${EDGESYNC_GPG_KEY:-}"
PUBLISH=1

usage() {
  cat <<'EOF'
Usage: ./packaging/arch/release-local.sh [OPTIONS]

Options:
  --key <FPR>      GPG key fingerprint/ID to sign with (default: auto-detect or $EDGESYNC_GPG_KEY)
  --no-publish     Build and sign into dist/ without uploading to GitHub Releases
  -h, --help       Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --key)
      KEY_ID="${2:?--key requires a GPG key fingerprint or ID}"
      shift 2
      ;;
    --no-publish)
      PUBLISH=0
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT_DIR/Cargo.toml" | head -n1)"
TAG="v${VERSION}"

# Resolve GPG signing key
if [[ -z "$KEY_ID" ]]; then
  mapfile -t FPRS < <(gpg --list-secret-keys --with-colons | awk -F: '/^fpr:/ { print $10 }')
  # Filter to primary/first key per secret key block if needed; prefer an "EdgeSync" key if present.
  EDGESYNC_FPR="$(gpg --list-secret-keys --with-colons "EdgeSync" 2>/dev/null | awk -F: '/^fpr:/ { print $10; exit }' || true)"
  if [[ -n "$EDGESYNC_FPR" ]]; then
    KEY_ID="$EDGESYNC_FPR"
  elif [[ ${#FPRS[@]} -ge 1 ]]; then
    KEY_ID="${FPRS[0]}"
  else
    cat >&2 <<'EOF'
No local GPG secret key found. Create a dedicated Ed25519 release signing key first:

  gpg --quick-generate-key "EdgeSync Release Signing <carl@hoyer.ca>" ed25519 sign 2y

Then re-run: mise run release
EOF
    exit 1
  fi
fi

echo "==> Preflight checks (fmt, clippy, Python helpers)"
(
  cd "$ROOT_DIR"
  cargo fmt --all --check
  cargo clippy --all-targets -- -D warnings
  python3 -m py_compile helper/garmin_helper.py helper/strava_helper.py
)

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

echo "==> Packaging EdgeSync ${VERSION} via makepkg"
STAGE="$WORK_DIR/EdgeSync-${VERSION}"
mkdir -p "$STAGE"
cp -a "$ROOT_DIR/Cargo.toml" "$ROOT_DIR/Cargo.lock" "$ROOT_DIR/LICENSE" \
      "$ROOT_DIR/README.md" "$ROOT_DIR/src" "$ROOT_DIR/helper" \
      "$ROOT_DIR/contrib" "$ROOT_DIR/assets" "$STAGE/"

TARBALL="$WORK_DIR/edgesync-${VERSION}.tar.gz"
tar -czf "$TARBALL" -C "$WORK_DIR" "EdgeSync-${VERSION}"
TARBALL_SHA="$(sha256sum "$TARBALL" | awk '{print $1}')"

cp "$ROOT_DIR/packaging/arch/PKGBUILD" "$WORK_DIR/PKGBUILD"
sed -i "s|^pkgver=.*|pkgver=${VERSION}|" "$WORK_DIR/PKGBUILD"
sed -i "s|^url=.*|url=\"https://github.com/${REPO_SLUG}\"|" "$WORK_DIR/PKGBUILD"
sed -i "s|^source=.*|source=(\"edgesync-${VERSION}.tar.gz\")|" "$WORK_DIR/PKGBUILD"

(cd "$WORK_DIR" && makepkg --noconfirm)

DIST_DIR="$ROOT_DIR/dist"
rm -rf "$DIST_DIR"
mkdir -p "$DIST_DIR"

PKG_SRC="$(ls "$WORK_DIR"/edgesync-"${VERSION}"-*-x86_64.pkg.tar.zst)"
PKG_NAME="$(basename "$PKG_SRC")"
PKG_DST="$DIST_DIR/$PKG_NAME"
cp "$PKG_SRC" "$PKG_DST"

echo "==> Signing ${PKG_NAME} locally with GPG key ${KEY_ID}"
gpg --yes --local-user "$KEY_ID" --detach-sign --no-armor --output "${PKG_DST}.sig" "$PKG_DST"
gpg --verify "${PKG_DST}.sig" "$PKG_DST"
gpg --armor --export "$KEY_ID" > "$DIST_DIR/edgesync-release.asc"

cp "$ROOT_DIR/packaging/arch/PKGBUILD" "$DIST_DIR/PKGBUILD"
sed -i "s|^pkgver=.*|pkgver=${VERSION}|" "$DIST_DIR/PKGBUILD"
sed -i "s|^url=.*|url=\"https://github.com/${REPO_SLUG}\"|" "$DIST_DIR/PKGBUILD"
sed -i "s|^sha256sums=.*|sha256sums=('${TARBALL_SHA}')|" "$DIST_DIR/PKGBUILD"

(cd "$DIST_DIR" && sha256sum "$PKG_NAME" "${PKG_NAME}.sig" > SHA256SUMS.txt)

echo "==> Built signed release artifacts in ${DIST_DIR}:"
ls -lh "$DIST_DIR"

if [[ "$PUBLISH" -eq 0 ]]; then
  echo "==> --no-publish set; skipping GitHub Release upload."
  exit 0
fi

echo "==> Publishing signed artifacts to GitHub Release ${TAG} (${REPO_SLUG})"
if gh release view "$TAG" --repo "$REPO_SLUG" >/dev/null 2>&1; then
  gh release upload "$TAG" --repo "$REPO_SLUG" --clobber \
    "$PKG_DST" \
    "${PKG_DST}.sig" \
    "$DIST_DIR/edgesync-release.asc" \
    "$DIST_DIR/SHA256SUMS.txt" \
    "$DIST_DIR/PKGBUILD"
else
  gh release create "$TAG" --repo "$REPO_SLUG" --generate-notes \
    "$PKG_DST" \
    "${PKG_DST}.sig" \
    "$DIST_DIR/edgesync-release.asc" \
    "$DIST_DIR/SHA256SUMS.txt" \
    "$DIST_DIR/PKGBUILD"
fi

echo "==> Done! Release ${TAG} is signed and live."
