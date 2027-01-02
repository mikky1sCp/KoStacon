#!/usr/bin/env bash
# Build the KoStacon Wallet x86_64 AppImage from already-built Linux ELFs.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
KOSTACON_LINUX_DIR="$SCRIPT_DIR"
KOSTACON_REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd -P)"
# shellcheck source=packaging/linux/common.sh
source "$SCRIPT_DIR/common.sh"

# Pinned appimagetool release asset and SHA-256 (AppImage/appimagetool
# "continuous" release built from commit 11d54c9acc7f246df1398050a4b880314ac76862).
# Override the executable with --appimagetool PATH; APPIMAGETOOL_SHA256 (or
# --appimagetool-sha256) overrides the pinned digest (still verified).
APPIMAGETOOL_RELEASE="continuous"
APPIMAGETOOL_ARCH="x86_64"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_RELEASE}/appimagetool-${APPIMAGETOOL_ARCH}.AppImage"
APPIMAGETOOL_DEFAULT_SHA256="e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03"

usage() {
  cat <<'EOF'
Usage: packaging/linux/build_appimage.sh [OPTIONS]

Build KoStacon_Wallet-<version>-x86_64.AppImage. The AppDir contains the
unified launcher with every sibling binary, thin symlinks, desktop metadata,
icons and the repository license. The AppRun sets KOSTACON_NO_AUTO_UPDATE=1.

Required/common options:
  --version VERSION            Numeric MAJOR.MINOR.PATCH package version
                               (default: workspace version)
  --bin-dir DIR                Built Linux binaries (default:
                               target/x86_64-unknown-linux-gnu/release)
  --out-dir DIR                Output directory (default: <repo>/dist)
  --arch ARCH                  x86_64/amd64 (the only pinned AppImage tool)
  -h, --help                   Show this help

AppImage tool options:
  --appimagetool PATH          Use an existing executable instead of downloading
  --appimagetool-sha256 HEX    Override the pinned SHA-256 (env: APPIMAGETOOL_SHA256)

If --appimagetool is omitted, the tool is downloaded from the pinned URL below
and checked against the pinned SHA-256 by default. Network/HTTP failures and
digest mismatches abort; no stub or partial AppImage is written to --out-dir.
EOF
  printf '  Pinned URL: %s\n' "$APPIMAGETOOL_URL"
  printf '  Pinned SHA-256: %s\n' "$APPIMAGETOOL_DEFAULT_SHA256"
  cat <<'EOF'

Requires: curl or wget, coreutils, sha256sum; x86_64 Linux host. appimagetool
is run with APPIMAGE_EXTRACT_AND_RUN=1 so FUSE is not required on the build host.
Example:
  packaging/linux/build_appimage.sh --version 0.8.0 \
    --arch x86_64 --bin-dir target/x86_64-unknown-linux-gnu/release --out-dir dist
Output:
  <out-dir>/KoStacon_Wallet-<version>-x86_64.AppImage
EOF
}

# Pull the AppImage-specific optional flags out before common argument parsing.
APPIMAGETOOL_PATH=""
APPIMAGETOOL_SHA256="${APPIMAGETOOL_SHA256:-$APPIMAGETOOL_DEFAULT_SHA256}"
remaining=()
while (($#)); do
  case "$1" in
    --appimagetool)
      (($# >= 2)) || die "--appimagetool requires a path"
      APPIMAGETOOL_PATH="$2"
      shift 2
      ;;
    --appimagetool=*)
      APPIMAGETOOL_PATH="${1#*=}"
      shift
      ;;
    --appimagetool-sha256)
      (($# >= 2)) || die "--appimagetool-sha256 requires a 64-character hex digest"
      APPIMAGETOOL_SHA256="$2"
      shift 2
      ;;
    --appimagetool-sha256=*)
      APPIMAGETOOL_SHA256="${1#*=}"
      shift
      ;;
    *)
      remaining+=("$1")
      shift
      ;;
  esac
done
set -- ${remaining[@]+"${remaining[@]}"}
parse_common_args "$@"

ARCH="${ARCH:-x86_64}"
case "$ARCH" in
  x86_64|amd64) APPIMAGE_ARCH=x86_64 ;;
  *)
    die "--arch '$ARCH' is not supported for this AppImage build; v0.8.0 pins appimagetool for x86_64 only"
    ;;
esac

resolve_io_dirs "$KOSTACON_REPO_ROOT/target/x86_64-unknown-linux-gnu/release"
require_command install od mktemp awk wc head chmod ln readlink sha256sum
validate_binary_dir x86_64

if [[ "$(uname -m 2>/dev/null || true)" != "x86_64" ]]; then
  die "this AppImage build needs an x86_64 build host to run appimagetool (found '$(uname -m 2>/dev/null || true)')"
fi

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/kostacon-appimage.XXXXXX")"
cleanup() { rm -rf -- "$WORK_DIR"; }
trap cleanup EXIT

APPDIR="$WORK_DIR/disk/KoStacon_Wallet.AppDir"
install -d -m 0755 \
  "$APPDIR/usr/lib/kostacon" "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
  "$APPDIR/usr/share/icons/hicolor/256x256/apps" \
  "$APPDIR/usr/share/doc/kostacon"

# All real binaries stay in the same usr/lib/kostacon directory. The /usr/bin
# names are relative symlinks to those real files, so `kostacon` resolves its
# siblings through the AppDir even when invoked via a symlink from AppRun.
install_binaries "$APPDIR/usr/lib/kostacon"
for name in "${KOSTACON_BINARIES[@]}"; do
  link="$APPDIR/usr/bin/$name"
  ln -s "../lib/kostacon/$name" "$link"
  [[ -L "$link" ]] || die "failed to create AppDir symlink '$link'"
  [[ "$(readlink "$link")" == "../lib/kostacon/$name" ]] || die "unexpected AppDir symlink target for '$name'"
  [[ -x "$link" && "$(readlink -f "$link")" == "$APPDIR/usr/lib/kostacon/$name" ]] || \
    die "AppDir symlink '$link' does not resolve to its packaged binary"
done

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
# AppImage launcher: set PATH and make the read-only mount use release-file
# updates instead of the launcher's in-place updater.
set -eu
APPDIR="${APPDIR:-$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)}"
export APPDIR
export PATH="$APPDIR/usr/bin${PATH:+:$PATH}"
KOSTACON_NO_AUTO_UPDATE=1
export KOSTACON_NO_AUTO_UPDATE
exec "$APPDIR/usr/lib/kostacon/kostacon" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

install -m 0644 "$KOSTACON_LINUX_DIR/kostacon-wallet.desktop" "$APPDIR/kostacon-wallet.desktop"
install -m 0644 "$KOSTACON_LINUX_DIR/kostacon-wallet.desktop" \
  "$APPDIR/usr/share/applications/kostacon-wallet.desktop"
install -m 0644 "$KOSTACON_LINUX_DIR/icons/kostacon-wallet-512.png" "$APPDIR/kostacon-wallet.png"
ln -s "kostacon-wallet.png" "$APPDIR/.DirIcon"
install -m 0644 "$KOSTACON_LINUX_DIR/icons/kostacon-wallet.svg" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps/kostacon-wallet.svg"
install -m 0644 "$KOSTACON_LINUX_DIR/icons/kostacon-wallet-256.png" \
  "$APPDIR/usr/share/icons/hicolor/256x256/apps/kostacon-wallet.png"
install -m 0644 "$KOSTACON_REPO_ROOT/LICENSE" "$APPDIR/LICENSE"
install -m 0644 "$KOSTACON_REPO_ROOT/LICENSE" "$APPDIR/usr/share/doc/kostacon/LICENSE"

if [[ -n "$APPIMAGETOOL_PATH" ]]; then
  [[ -f "$APPIMAGETOOL_PATH" && -x "$APPIMAGETOOL_PATH" ]] || \
    die "--appimagetool '$APPIMAGETOOL_PATH' must be an existing executable file"
  APPIMAGETOOL_PATH="$(cd -- "$(dirname -- "$APPIMAGETOOL_PATH")" && pwd -P)/$(basename -- "$APPIMAGETOOL_PATH")"
  TOOL="$APPIMAGETOOL_PATH"
else
  if command -v curl >/dev/null 2>&1; then
    DOWNLOADER=curl
  elif command -v wget >/dev/null 2>&1; then
    DOWNLOADER=wget
  else
    die "downloading appimagetool needs curl or wget; install one or pass --appimagetool PATH"
  fi
  TOOL="$WORK_DIR/appimagetool-${APPIMAGETOOL_ARCH}.AppImage"
  printf 'Downloading pinned appimagetool release %s: %s\n' "$APPIMAGETOOL_RELEASE" "$APPIMAGETOOL_URL"
  if [[ "$DOWNLOADER" == curl ]]; then
    if ! curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 --max-time 300 \
        "$APPIMAGETOOL_URL" -o "$TOOL"; then
      die "appimagetool download failed (network/HTTP error); no AppImage was produced. Supply --appimagetool PATH when offline"
    fi
  else
    if ! wget -q --tries=3 --timeout=20 -O "$TOOL" "$APPIMAGETOOL_URL"; then
      die "appimagetool download failed (network/HTTP error); no AppImage was produced. Supply --appimagetool PATH when offline"
    fi
  fi
  if [[ -z "$APPIMAGETOOL_SHA256" ]]; then
    printf '%s\n' "warning: the pinned SHA-256 was explicitly cleared; downloaded appimagetool is trusted over TLS only" >&2
  fi
fi

if [[ -n "$APPIMAGETOOL_SHA256" ]]; then
  [[ "$APPIMAGETOOL_SHA256" =~ ^[0-9A-Fa-f]{64}$ ]] || \
    die "appimagetool SHA-256 must be exactly 64 hexadecimal characters"
  ACTUAL_TOOL_SHA256="$(sha256sum "$TOOL" | awk '{print $1}')"
  if [[ "${ACTUAL_TOOL_SHA256,,}" != "${APPIMAGETOOL_SHA256,,}" ]]; then
    die "appimagetool SHA-256 mismatch: expected ${APPIMAGETOOL_SHA256,,}, got $ACTUAL_TOOL_SHA256; refusing to run it"
  fi
fi

[[ "$(hex_of_bytes 4 0 "$TOOL")" == "7f454c46" ]] || \
  die "appimagetool artifact is not an ELF executable (download/HTML failure?); no AppImage was produced"
chmod 0755 "$TOOL"

ARTIFACT="KoStacon_Wallet-${VERSION}-${APPIMAGE_ARCH}.AppImage"
CANDIDATE="$WORK_DIR/$ARTIFACT"
if ! APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$APPIMAGE_ARCH" VERSION="$VERSION" \
    "$TOOL" --no-appstream "$APPDIR" "$CANDIDATE"; then
  die "appimagetool failed; no AppImage was written to '$OUT_DIR'"
fi

[[ -s "$CANDIDATE" ]] || die "appimagetool exited successfully but produced no output; no AppImage was written"
[[ "$(hex_of_bytes 4 0 "$CANDIDATE")" == "7f454c46" ]] || \
  die "appimagetool output is not an ELF AppImage; no artifact was written"
CANDIDATE_SIZE="$(wc -c < "$CANDIDATE" | tr -d '[:space:]')"
(( CANDIDATE_SIZE > 1048576 )) || die "appimagetool output is unexpectedly small (${CANDIDATE_SIZE} bytes); refusing to publish it"
install -m 0755 "$CANDIDATE" "$OUT_DIR/$ARTIFACT"

printf 'Built: %s\n' "$OUT_DIR/$ARTIFACT"
printf 'SHA256: %s\n' "$(sha256sum "$OUT_DIR/$ARTIFACT" | awk '{print $1}')"
