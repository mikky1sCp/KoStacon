#!/usr/bin/env bash
# Build the KoStacon Wallet.app and KoStacon Node.app bundles from release ELFs.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
PACKAGING_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd -P)"
REPO_ROOT="$(cd -- "$PACKAGING_DIR/.." && pwd -P)"

usage() {
  cat <<'EOF'
Usage: packaging/macos/build-apps.sh [OPTIONS]

Build "KoStacon Wallet.app" and "KoStacon Node.app" for macOS.

Options:
  --version VERSION   Version string written to Info.plist (default: workspace version)
  --bin-dir DIR       Directory with macOS release binaries for the selected --arch
                      (default: target/<target>/release)
  --arch ARCH         x86_64 or arm64 (default: host uname -m)
  --out-dir DIR       Output directory for the bundles (default: <repo>/dist/macos-apps)
  --no-codesign       Skip the optional ad-hoc codesign step
  -h, --help          Show this help

The bundles are NOT notarized and NOT Developer ID signed unless the CI job
runs the optional signing/notarization steps with real Apple credentials.
All binaries are copied into Contents/MacOS so the unified launcher finds its
siblings. KoStacon is UNAUDITED TESTNET ONLY software.
EOF
}

VERSION=""
BIN_DIR=""
ARCH="$(uname -m)"
OUT_DIR="$REPO_ROOT/dist/macos-apps"
CODESIGN=1
while (($#)); do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --version=*) VERSION="${1#*=}"; shift ;;
    --bin-dir) BIN_DIR="${2:?--bin-dir needs a value}"; shift 2 ;;
    --bin-dir=*) BIN_DIR="${1#*=}"; shift ;;
    --arch) ARCH="${2:?--arch needs a value}"; shift 2 ;;
    --arch=*) ARCH="${1#*=}"; shift ;;
    --out-dir) OUT_DIR="${2:?--out-dir needs a value}"; shift 2 ;;
    --out-dir=*) OUT_DIR="${1#*=}"; shift ;;
    --no-codesign) CODESIGN=0; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  VERSION="$(awk '
    /^\[/ { in_pkg = ($0 == "[workspace.package]"); next }
    in_pkg && /^version[[:space:]]*=/ {
      value = $0
      sub(/^[^=]*=[[:space:]]*/, "", value)
      gsub(/["[:space:]]/, "", value)
      print value
      exit
    }' "$REPO_ROOT/Cargo.toml")"
fi
VERSION="${VERSION#v}"
case "$ARCH" in
  x86_64|amd64) TARGET="x86_64-apple-darwin"; ARCH="x86_64" ;;
  arm64|aarch64) TARGET="aarch64-apple-darwin"; ARCH="arm64" ;;
  *) echo "error: --arch must be x86_64 or arm64" >&2; exit 2 ;;
esac
if [[ -z "$BIN_DIR" ]]; then
  BIN_DIR="$REPO_ROOT/target/$TARGET/release"
fi
if [[ ! -d "$BIN_DIR" ]]; then
  echo "error: binary directory not found: $BIN_DIR" >&2
  exit 1
fi

MACOS_BINS=(
  kostacon kostacon-release kostacond kostacon-node
  kostacon-wallet-gui kostacon-wallet-cli kostacon-wallet-tui
  kostacon-devnet kostacon-doctor kostacon-faucet kostacon-explorer
  kostacon-testnet-health
)
for name in "${MACOS_BINS[@]}"; do
  if [[ "$name" == "kostacon-node" && ! -e "$BIN_DIR/$name" ]]; then
    continue
  fi
  if [[ ! -f "$BIN_DIR/$name" ]]; then
    echo "error: missing macOS binary: $BIN_DIR/$name" >&2
    exit 1
  fi
done

ICON="$PACKAGING_DIR/common/assets/kostacon.icns"
[[ -f "$ICON" ]] || { echo "error: missing icon: $ICON" >&2; exit 1; }
mkdir -p "$OUT_DIR"

make_bundle() {
  local app_name="$1" plist_template="$2" extra_launcher="$3"
  local app="$OUT_DIR/$app_name.app"
  rm -rf "$app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  sed "s/__VERSION__/$VERSION/g" "$plist_template" > "$app/Contents/Info.plist"
  printf 'APPL????' > "$app/Contents/PkgInfo"
  cp "$ICON" "$app/Contents/Resources/AppIcon.icns"
  for name in "${MACOS_BINS[@]}"; do
    if [[ "$name" == "kostacon-node" && ! -e "$BIN_DIR/$name" ]]; then
      cp "$BIN_DIR/kostacond" "$app/Contents/MacOS/kostacon-node"
    elif [[ -f "$BIN_DIR/$name" ]]; then
      cp "$BIN_DIR/$name" "$app/Contents/MacOS/$name"
    fi
    if [[ -f "$app/Contents/MacOS/$name" ]]; then
      chmod 0755 "$app/Contents/MacOS/$name"
    fi
  done
  if [[ -n "$extra_launcher" ]]; then
    cat > "$app/Contents/MacOS/kostacon-node-launcher" <<'LAUNCHER'
#!/bin/sh
# Launch the testnet-only node in Terminal so users can see logs and stop it.
set -eu
DIR="$(cd -- "$(dirname -- "$0")" && pwd -P)"
exec "$DIR/kostacon-node" --network testnet "$@"
LAUNCHER
    chmod 0755 "$app/Contents/MacOS/kostacon-node-launcher"
  fi
  if [[ "$CODESIGN" -eq 1 ]] && command -v codesign >/dev/null 2>&1; then
    if [[ -n "${KOSTACON_MACOS_SIGN_IDENTITY:-}" ]]; then
      # Developer ID signing (hardened runtime) when the release pipeline has
      # a certificate; notarization is performed separately by build-dmg.sh.
      codesign --force --deep --timestamp --options runtime \
        --sign "${KOSTACON_MACOS_SIGN_IDENTITY}" "$app"
    else
      # Ad-hoc signature keeps the local build runnable; it is not notarization.
      codesign --force --deep --sign - "$app" >/dev/null 2>&1 || true
    fi
  fi
}

make_bundle "KoStacon Wallet" "$SCRIPT_DIR/Info-wallet.plist" ""
make_bundle "KoStacon Node" "$SCRIPT_DIR/Info-node.plist" "launcher"

printf '%s\n' "$OUT_DIR/KoStacon Wallet.app" "$OUT_DIR/KoStacon Node.app"
if [[ -n "${KOSTACON_MACOS_SIGN_IDENTITY:-}" ]] && [[ "$CODESIGN" -eq 1 ]]; then
  echo "Built Developer ID-signed macOS app bundles for KoStacon $VERSION ($ARCH); notarization is handled by build-dmg.sh when configured."
else
  echo "Built unsigned/not-notarized macOS app bundles for KoStacon $VERSION ($ARCH)."
fi
