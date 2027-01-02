#!/usr/bin/env bash
# Build a macOS .dmg containing KoStacon Wallet.app and KoStacon Node.app.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd -P)"

usage() {
  cat <<'EOF'
Usage: packaging/macos/build-dmg.sh [OPTIONS]

Build kostacon-v<version>-<rust-target>.dmg on macOS (requires hdiutil).

Options:
  --version VERSION   Release version (default: workspace version)
  --arch ARCH         x86_64 or arm64 (default: host uname -m)
  --bin-dir DIR       Directory with macOS release binaries
  --out-dir DIR       Output directory (default: <repo>/dist)
  --no-codesign       Skip optional ad-hoc codesign of apps
  -h, --help          Show this help

Codesigning/notarization with an Apple Developer ID is optional and runs only
when the corresponding Apple credentials exist in the environment; otherwise
the DMG is unsigned and NOT notarized. See README.md for Gatekeeper guidance.
EOF
}

VERSION=""
ARCH="$(uname -m)"
BIN_DIR=""
OUT_DIR="$REPO_ROOT/dist"
CODESIGN_ARG=()
while (($#)); do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --version=*) VERSION="${1#*=}"; shift ;;
    --arch) ARCH="${2:?--arch needs a value}"; shift 2 ;;
    --arch=*) ARCH="${1#*=}"; shift ;;
    --bin-dir) BIN_DIR="${2:?--bin-dir needs a value}"; shift 2 ;;
    --bin-dir=*) BIN_DIR="${1#*=}"; shift ;;
    --out-dir) OUT_DIR="${2:?--out-dir needs a value}"; shift 2 ;;
    --out-dir=*) OUT_DIR="${1#*=}"; shift ;;
    --no-codesign) CODESIGN_ARG+=(--no-codesign); shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: build-dmg.sh must run on macOS (hdiutil is required)" >&2
  exit 1
fi
command -v hdiutil >/dev/null 2>&1 || { echo "error: hdiutil not found" >&2; exit 1; }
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
  x86_64|amd64) ARCH="x86_64"; TARGET="x86_64-apple-darwin" ;;
  arm64|aarch64) ARCH="arm64"; TARGET="aarch64-apple-darwin" ;;
  *) echo "error: --arch must be x86_64 or arm64" >&2; exit 2 ;;
esac

WORK="$(mktemp -d "${TMPDIR:-/tmp}/kostacon-dmg.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT INT TERM
app_args=(--version "$VERSION" --arch "$ARCH" --out-dir "$WORK/apps")
if [[ -n "$BIN_DIR" ]]; then
  app_args+=(--bin-dir "$BIN_DIR")
fi
if ((${#CODESIGN_ARG[@]})); then
  app_args+=("${CODESIGN_ARG[@]}")
fi
"$SCRIPT_DIR/build-apps.sh" "${app_args[@]}" >/dev/null

STAGE="$WORK/dmg"
mkdir -p "$STAGE"
cp -R "$WORK/apps/KoStacon Wallet.app" "$STAGE/"
cp -R "$WORK/apps/KoStacon Node.app" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
cat > "$STAGE/README.txt" <<EOF
KoStacon v$VERSION ($ARCH) - UNAUDITED TESTNET ONLY
Coins have no real value. Do not use with real funds.

1. Open KoStacon Wallet.app (first run starts onboarding).
2. Optional: copy both apps to Applications.
3. Verify the DMG/archive SHA-256 and minisign signature from the release page.

This build is not Developer ID signed or notarized unless Apple credentials were
supplied to the release pipeline. If macOS blocks the first launch, use
System Settings > Privacy & Security > Open Anyway (do not disable Gatekeeper).
EOF

mkdir -p "$OUT_DIR"
OUT="$OUT_DIR/kostacon-v${VERSION}-${TARGET}.dmg"
rm -f "$OUT"
hdiutil create -quiet -volname "KoStacon $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$OUT"
if [[ -n "${KOSTACON_MACOS_NOTARY_PROFILE:-}" ]] && command -v xcrun >/dev/null 2>&1; then
  xcrun notarytool submit "$OUT" --keychain-profile "$KOSTACON_MACOS_NOTARY_PROFILE" --wait
  xcrun stapler staple "$OUT"
else
  echo "warning: no notarization credentials (KOSTACON_MACOS_NOTARY_PROFILE); DMG is NOT notarized." >&2
fi
echo "$OUT"
