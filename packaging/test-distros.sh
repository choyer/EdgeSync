#!/usr/bin/env bash
# Local container smoke tests verifying built EdgeSync packages install cleanly
# and pass dynamic linking + Python 3.12+/venv checks across Arch, Debian 13,
# Ubuntu 24.04 LTS, and Ubuntu 26.04 LTS.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT_DIR/Cargo.toml" | head -n1)"

CONTAINER_BIN="${EDGESYNC_CONTAINER_BIN:-}"
if [[ -z "$CONTAINER_BIN" ]]; then
  if command -v podman >/dev/null 2>&1; then
    CONTAINER_BIN="podman"
  elif command -v docker >/dev/null 2>&1; then
    CONTAINER_BIN="docker"
  else
    echo "Error: podman or docker is required for distro smoke tests." >&2
    exit 1
  fi
fi

DEB_FILE="${1:-$(ls -t "$ROOT_DIR"/packaging/deb/edgesync_"${VERSION}"-*_amd64.deb 2>/dev/null | head -n1 || true)}"
ARCH_PKG="${2:-$(ls -t "$ROOT_DIR"/packaging/arch/edgesync-"${VERSION}"-*-x86_64.pkg.tar.zst 2>/dev/null | head -n1 || true)}"

run_deb_test() {
  local image="$1"
  echo "==> Smoke testing .deb on ${image}"
  "$CONTAINER_BIN" run --rm -i \
    -v "$DEB_FILE:/tmp/edgesync.deb:ro" \
    -e "TEST_IMAGE=${image}" \
    "$image" \
    bash -euo pipefail -s <<'CONTAINER_SCRIPT'
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends /tmp/edgesync.deb
edgesync --version
ldd /usr/bin/edgesync
if ldd /usr/bin/edgesync | grep -q "not found"; then
  echo "Missing shared library!" >&2
  exit 1
fi
test -f /usr/share/edgesync/garmin_helper.py
test -f /usr/share/edgesync/garmin_requirements.txt
test -f /usr/share/edgesync/strava_helper.py
test -f /usr/share/applications/edgesync.desktop
test -f /usr/share/icons/hicolor/scalable/apps/edgesync.svg
python3 -c 'import sys; assert sys.version_info >= (3, 12), sys.version'
python3 -m venv /tmp/test-venv
/tmp/test-venv/bin/python3 -m pip --version
python3 -m py_compile /usr/share/edgesync/garmin_helper.py /usr/share/edgesync/strava_helper.py
echo "PASS: ${TEST_IMAGE}"
CONTAINER_SCRIPT
}

run_arch_test() {
  local image="archlinux:latest"
  echo "==> Smoke testing .pkg.tar.zst on ${image}"
  "$CONTAINER_BIN" run --rm -i \
    -v "$ARCH_PKG:/tmp/edgesync.pkg.tar.zst:ro" \
    "$image" \
    bash -euo pipefail -s <<'CONTAINER_SCRIPT'
pacman -Sy --noconfirm --needed >/dev/null
pacman -U --noconfirm /tmp/edgesync.pkg.tar.zst
edgesync --version
ldd /usr/bin/edgesync
if ldd /usr/bin/edgesync | grep -q "not found"; then
  echo "Missing shared library!" >&2
  exit 1
fi
test -f /usr/share/edgesync/garmin_helper.py
test -f /usr/share/edgesync/garmin_requirements.txt
test -f /usr/share/edgesync/strava_helper.py
test -f /usr/share/edgesync/omarchy/edgesync.json.tpl
test -f /usr/share/edgesync/omarchy/edgesync-theme
test -f /usr/share/applications/edgesync.desktop
test -f /usr/share/icons/hicolor/scalable/apps/edgesync.svg
python3 -c 'import sys; assert sys.version_info >= (3, 12), sys.version'
python3 -m venv /tmp/test-venv
/tmp/test-venv/bin/python3 -m pip --version
python3 -m py_compile /usr/share/edgesync/garmin_helper.py /usr/share/edgesync/strava_helper.py
echo "PASS: archlinux:latest"
CONTAINER_SCRIPT
}

TESTED=0
if [[ -n "$DEB_FILE" && -f "$DEB_FILE" ]]; then
  for img in ubuntu:24.04 ubuntu:26.04 debian:13; do
    run_deb_test "$img"
    TESTED=1
  done
else
  echo "Note: No .deb found for v${VERSION} (run ./packaging/deb/build-local.sh first)."
fi

if [[ -n "$ARCH_PKG" && -f "$ARCH_PKG" ]]; then
  run_arch_test
  TESTED=1
else
  echo "Note: No Arch .pkg.tar.zst found for v${VERSION} (run ./packaging/arch/build-local.sh first)."
fi

if [[ "$TESTED" -eq 0 ]]; then
  echo "Error: No packages found to smoke test." >&2
  exit 1
fi

echo "==> All distro smoke tests passed!"
