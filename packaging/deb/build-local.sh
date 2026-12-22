#!/usr/bin/env bash
# Builds an EdgeSync .deb package and flat APT repository metadata locally
# inside an Ubuntu 24.04 LTS (glibc 2.39) container via podman or docker.
#
# Compatible with:
#   - Ubuntu 24.04 LTS (glibc 2.39, Python 3.12)
#   - Debian 13 Trixie (glibc 2.41, Python 3.13)
#   - Ubuntu 26.04.1 LTS (glibc 2.43, Python 3.14)
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT_DIR/Cargo.toml" | head -n1)"
PKG_REL="${EDGESYNC_DEB_REL:-1}"
DEB_VERSION="${VERSION}-${PKG_REL}"
DEB_NAME="edgesync_${DEB_VERSION}_amd64.deb"
RUST_VERSION="${EDGESYNC_RUST_VERSION:-1.100.0}"
BUILDER_IMAGE="${EDGESYNC_DEB_BUILDER_IMAGE:-edgesync-deb-builder:ubuntu24.04-rust${RUST_VERSION}}"

# Prefer rootless podman when available, fall back to docker.
CONTAINER_BIN="${EDGESYNC_CONTAINER_BIN:-}"
if [[ -z "$CONTAINER_BIN" ]]; then
  if command -v podman >/dev/null 2>&1; then
    CONTAINER_BIN="podman"
  elif command -v docker >/dev/null 2>&1; then
    CONTAINER_BIN="docker"
  else
    echo "Error: podman or docker is required to build .deb packages locally." >&2
    exit 1
  fi
fi

if ! "$CONTAINER_BIN" image exists "$BUILDER_IMAGE" 2>/dev/null \
   && ! "$CONTAINER_BIN" image inspect "$BUILDER_IMAGE" >/dev/null 2>&1; then
  echo "==> Building reusable Ubuntu 24.04 Rust ${RUST_VERSION} builder image (${BUILDER_IMAGE})"
  "$CONTAINER_BIN" build \
    --build-arg "RUST_VERSION=${RUST_VERSION}" \
    -t "$BUILDER_IMAGE" \
    -f "$ROOT_DIR/packaging/deb/Dockerfile.builder" \
    "$ROOT_DIR/packaging/deb"
fi

OUT_DIR="$ROOT_DIR/packaging/deb/out"
APT_DIR="$OUT_DIR/apt-repo"
if [[ -e "$OUT_DIR" ]]; then
  if ! rm -rf "$OUT_DIR" 2>/dev/null; then
    if command -v podman >/dev/null 2>&1; then
      podman unshare rm -rf "$OUT_DIR"
    else
      rm -rf "$OUT_DIR"
    fi
  fi
fi
mkdir -p "$APT_DIR"

HOST_UID="$(id -u)"
HOST_GID="$(id -g)"
# Under rootless podman, container UID 0 already maps to the host user; running
# `chown HOST_UID:HOST_GID` inside podman would remap files to a subuid!
CHOWN_OUT=1
if [[ "$(basename "$CONTAINER_BIN")" == "podman" && "$HOST_UID" -ne 0 ]]; then
  CHOWN_OUT=0
fi

echo "==> Building ${DEB_NAME} inside ${BUILDER_IMAGE} (${CONTAINER_BIN})"
"$CONTAINER_BIN" run --rm -i \
  -v "$ROOT_DIR:/src:ro" \
  -v "$OUT_DIR:/out" \
  -v "edgesync-deb-cargo-cache:/cache/cargo" \
  -v "edgesync-deb-target-cache:/cache/target" \
  -e "VERSION=${VERSION}" \
  -e "DEB_VERSION=${DEB_VERSION}" \
  -e "DEB_NAME=${DEB_NAME}" \
  -e "HOST_UID=${HOST_UID}" \
  -e "HOST_GID=${HOST_GID}" \
  -e "CHOWN_OUT=${CHOWN_OUT}" \
  "$BUILDER_IMAGE" \
  bash -euo pipefail -s <<'CONTAINER_SCRIPT'
export CARGO_HOME=/cache/cargo
export CARGO_TARGET_DIR=/cache/target
mkdir -p "$CARGO_HOME" "$CARGO_TARGET_DIR"

# Copy read-only source checkout to a writable build dir so Cargo stays clean.
BUILD_SRC=/tmp/edgesync-src
rm -rf "$BUILD_SRC"
mkdir -p "$BUILD_SRC"
cp -a /src/Cargo.toml /src/Cargo.lock /src/LICENSE /src/README.md \
      /src/src /src/helper /src/contrib /src/assets "$BUILD_SRC/"

cd "$BUILD_SRC"
cargo build --release --locked

BIN="$CARGO_TARGET_DIR/release/edgesync"
STAGE=/tmp/deb-root
rm -rf "$STAGE"

install -Dm755 "$BIN" "$STAGE/usr/bin/edgesync"
install -Dm755 helper/garmin_helper.py "$STAGE/usr/share/edgesync/garmin_helper.py"
install -Dm644 helper/garmin_requirements.txt "$STAGE/usr/share/edgesync/garmin_requirements.txt"
install -Dm755 helper/strava_helper.py "$STAGE/usr/share/edgesync/strava_helper.py"
install -Dm644 contrib/edgesync.desktop "$STAGE/usr/share/applications/edgesync.desktop"
install -Dm644 assets/edgesync.svg "$STAGE/usr/share/icons/hicolor/scalable/apps/edgesync.svg"
install -Dm644 LICENSE "$STAGE/usr/share/doc/edgesync/copyright"

INSTALLED_KB="$(du -sk "$STAGE" | cut -f1)"

mkdir -p "$STAGE/DEBIAN"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: edgesync
Version: ${DEB_VERSION}
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_KB}
Maintainer: EdgeSync Contributors <https://github.com/choyer/EdgeSync>
Homepage: https://github.com/choyer/EdgeSync
Depends: libc6 (>= 2.39), libgcc-s1, libgl1, libegl1, libwayland-client0, libxkbcommon0, libx11-6, libxcursor1, libxi6, libxrandr2, dbus-user-session | dbus-x11, curl, ca-certificates, python3 (>= 3.12), python3-venv, udisks2, xdg-utils, hicolor-icon-theme
Recommends: gvfs-backends, gvfs-fuse, libglib2.0-bin, zenity | kdialog, wl-clipboard
Suggests: xclip | xsel, gnome-shell-extension-appindicator, 1password-cli
Description: Native Linux desktop app for syncing Garmin Edge FIT activities
 Syncs .fit activities from USB Mass Storage and MTP Garmin Edge cycling
 computers to Garmin Connect and optionally directly to Strava (API v3).
EOF

dpkg-deb --root-owner-group --build "$STAGE" "/out/${DEB_NAME}"

# Build flat APT repository metadata (unsigned; signed on host with local GPG key).
cp "/out/${DEB_NAME}" "/out/apt-repo/${DEB_NAME}"
cd /out/apt-repo
dpkg-scanpackages --multiversion . | sed 's|^Filename: \./|Filename: |' > Packages
gzip -9nc Packages > Packages.gz
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin="EdgeSync" \
  -o APT::FTPArchive::Release::Label="EdgeSync" \
  -o APT::FTPArchive::Release::Suite="./" \
  -o APT::FTPArchive::Release::Architectures="amd64" \
  -o APT::FTPArchive::Release::Description="EdgeSync APT Repository (Ubuntu 24.04+, Debian 13+)" \
  release . > Release

if [[ "${CHOWN_OUT:-0}" -eq 1 ]]; then
  chown -R "${HOST_UID}:${HOST_GID}" /out 2>/dev/null || true
fi
CONTAINER_SCRIPT

cp "$OUT_DIR/$DEB_NAME" "$ROOT_DIR/packaging/deb/$DEB_NAME"
echo "Built Debian/Ubuntu package: $ROOT_DIR/packaging/deb/${DEB_NAME}"
echo "Built unsigned flat APT repo: $APT_DIR"
