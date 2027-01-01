#!/bin/sh
# KoStacon one-line installer for Linux and macOS.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
#   sh install.sh --version 0.7.0 --bin-dir "$HOME/.local/bin"
#
# The script downloads the release archive for this OS/architecture from GitHub
# Releases, verifies its SHA-256 checksum against the published SHA256SUMS,
# installs the binaries into ~/.local/bin (or --bin-dir), adds that directory
# to PATH when needed, and prints the next command to run.
#
# KoStacon is TESTNET ONLY. No telemetry, no auto-update.
set -eu

REPO="mikky1sCp/KoStacon"
VERSION="${KOSTACON_VERSION:-0.7.0}"
BIN_DIR="${KOSTACON_INSTALL_DIR:-$HOME/.local/bin}"
BASE_URL="${KOSTACON_BASE_URL:-https://github.com/$REPO/releases/download}"
NO_MODIFY_PATH="${KOSTACON_NO_MODIFY_PATH:-0}"
DRY_RUN=0

usage() {
    cat <<'EOF'
Install KoStacon prebuilt binaries (testnet only).

Options:
  --version <v>    Release version without or with leading v (default: 0.7.0)
  --bin-dir <dir>  Install directory (default: ~/.local/bin)
  --base-url <u>   Override release download base URL (default: GitHub Releases)
  --dry-run        Print the detected target and URLs without installing
  --no-modify-path Do not add the install directory to shell rc files
  -h, --help       Show this help

Environment: KOSTACON_VERSION, KOSTACON_INSTALL_DIR, KOSTACON_BASE_URL,
KOSTACON_NO_MODIFY_PATH. On Linux, KOSTACON_LIBC=glibc|musl overrides the
automatic glibc/musl detection.
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version)
            [ $# -ge 2 ] || { echo "error: --version requires a value" >&2; exit 2; }
            VERSION="$2"
            shift 2
            ;;
        --bin-dir)
            [ $# -ge 2 ] || { echo "error: --bin-dir requires a value" >&2; exit 2; }
            BIN_DIR="$2"
            shift 2
            ;;
        --base-url)
            [ $# -ge 2 ] || { echo "error: --base-url requires a value" >&2; exit 2; }
            BASE_URL="$2"
            shift 2
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        --no-modify-path)
            NO_MODIFY_PATH=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

VERSION="${VERSION#v}"

is_musl() {
    case "${KOSTACON_LIBC:-auto}" in
        musl) return 0 ;;
        glibc|gnu) return 1 ;;
    esac
    if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
        return 0
    fi
    # Alpine and other musl systems ship the musl loader instead of ld-linux.
    if ls /lib/ld-musl-*.so.1 >/dev/null 2>&1; then
        return 0
    fi
    return 1
}

detect_target() {
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os" in
        Linux)
            case "$arch" in
                x86_64|amd64)
                    if is_musl; then
                        echo "x86_64-unknown-linux-musl"
                    else
                        echo "x86_64-unknown-linux-gnu"
                    fi
                    ;;
                *)
                    echo "error: unsupported Linux architecture '$arch' (prebuilt builds are x86_64)" >&2
                    exit 1
                    ;;
            esac
            ;;
        Darwin)
            case "$arch" in
                x86_64) echo "x86_64-apple-darwin" ;;
                arm64|aarch64) echo "aarch64-apple-darwin" ;;
                *)
                    echo "error: unsupported macOS architecture '$arch'" >&2
                    exit 1
                    ;;
            esac
            ;;
        *)
            echo "error: unsupported OS '$os'. On Windows use install.ps1 or install.bat." >&2
            exit 1
            ;;
    esac
}

TARGET="$(detect_target)"
RELEASE_BASE="${BASE_URL}/v${VERSION}"
ARCHIVE="kostacon-v${VERSION}-${TARGET}.tar.gz"
ARCHIVE_URL="${RELEASE_BASE}/${ARCHIVE}"
SUMS_URL="${RELEASE_BASE}/SHA256SUMS"

echo "KoStacon installer (TESTNET ONLY — never use with real funds)"
echo "  version:  $VERSION"
echo "  target:   $TARGET"
echo "  bin dir:  $BIN_DIR"
echo "  download: $ARCHIVE_URL"

if [ "$DRY_RUN" -eq 1 ]; then
    exit 0
fi

need_cmd() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "error: required command '$1' was not found" >&2
        exit 1
    }
}

need_cmd uname
need_cmd mkdir
need_cmd tar
need_cmd mktemp

download() {
    url="$1"
    dest="$2"
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$url" -o "$dest"
    elif command -v wget >/dev/null 2>&1; then
        wget -q "$url" -O "$dest"
    else
        echo "error: curl or wget is required to download $url" >&2
        exit 1
    fi
}

# SHA-256 verification is mandatory when sha256sum/shasum is available.
compute_sha256() {
    file="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$file" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$file" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$file" | awk '{print $NF}'
    else
        echo "error: no SHA-256 tool found (need sha256sum, shasum or openssl)" >&2
        exit 1
    fi
}

verify_checksum() {
    file="$1"
    name="$2"
    sums="$3"
    expected="$(awk -v n="$name" '$2 == n || $2 == "*" n {print $1; exit}' "$sums")"
    if [ -z "$expected" ]; then
        # Some generators prefix paths (./name); fall back to suffix match.
        expected="$(awk -v n="$name" '{p=$2; sub(/^\.\//,"",p); if (p == n) {print $1; exit}}' "$sums")"
    fi
    if [ -z "$expected" ]; then
        echo "error: $name is missing from SHA256SUMS" >&2
        exit 1
    fi
    actual="$(compute_sha256 "$file")"
    if [ "$actual" != "$expected" ]; then
        echo "error: SHA-256 mismatch for $name" >&2
        echo "  expected: $expected" >&2
        echo "  actual:   $actual" >&2
        exit 1
    fi
    echo "SHA-256 verified: $name"
}

TMP_DIR="$(mktemp -d)"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT INT TERM

echo "Downloading $ARCHIVE ..."
download "$ARCHIVE_URL" "$TMP_DIR/$ARCHIVE"
echo "Downloading SHA256SUMS ..."
if download "$SUMS_URL" "$TMP_DIR/SHA256SUMS"; then
    verify_checksum "$TMP_DIR/$ARCHIVE" "$ARCHIVE" "$TMP_DIR/SHA256SUMS"
else
    echo "error: SHA256SUMS could not be downloaded; refusing to install an unverified binary" >&2
    exit 1
fi

mkdir -p "$TMP_DIR/extract"
tar -xzf "$TMP_DIR/$ARCHIVE" -C "$TMP_DIR/extract"
SRC_DIR="$TMP_DIR/extract"
# Archives created by scripts/package_release.py have files at the root; accept
# a single top-level directory too.
if [ ! -f "$SRC_DIR/kostacond" ] && [ ! -f "$SRC_DIR/kostacon-node" ]; then
    SUB="$(find "$SRC_DIR" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
    if [ -n "$SUB" ]; then
        SRC_DIR="$SUB"
    fi
fi

mkdir -p "$BIN_DIR"
installed=""
for name in kostacond kostacon-node kostacon-wallet-cli kostacon-wallet-tui kostacon-wallet-gui kostacon-devnet kostacon-doctor kostacon-faucet kostacon-explorer kostacon-testnet-health; do
    if [ -f "$SRC_DIR/$name" ]; then
        cp "$SRC_DIR/$name" "$BIN_DIR/$name"
        chmod 755 "$BIN_DIR/$name"
        installed="$installed $name"
    fi
done
if [ -z "$installed" ]; then
    echo "error: the archive did not contain KoStacon binaries" >&2
    exit 1
fi
echo "Installed:$installed"
echo "  into: $BIN_DIR"

case ":$PATH:" in
    *":$BIN_DIR:"*)
        ;;
    *)
        if [ "$NO_MODIFY_PATH" != "1" ]; then
            SHELL_NAME="$(basename "${SHELL:-sh}")"
            case "$SHELL_NAME" in
                zsh) RC="$HOME/.zshrc" ;;
                bash) RC="$HOME/.bashrc" ;;
                *) RC="$HOME/.profile" ;;
            esac
            LINE="export PATH=\"$BIN_DIR:\$PATH\""
            if [ -w "$RC" ] || [ -w "$(dirname "$RC")" ]; then
                if ! grep -F "$BIN_DIR" "$RC" >/dev/null 2>&1; then
                    # shellcheck disable=SC2016
                    printf '\n# Added by KoStacon installer\n%s\n' "$LINE" >> "$RC"
                    echo "Added $BIN_DIR to PATH in $RC"
                fi
            else
                echo "Add this line to your shell profile: $LINE"
            fi
        fi
        echo "For this terminal, run: export PATH=\"$BIN_DIR:\$PATH\""
        ;;
esac

echo
echo "Next step: start a local test devnet and create your first wallet:"
echo "  kostacon-devnet up"
echo "Then open the GUI with the printed --home path, or run QUICKSTART.md."
echo "Diagnostics: kostacon-doctor"
echo "KoStacon is TESTNET ONLY — coins have no real value."
