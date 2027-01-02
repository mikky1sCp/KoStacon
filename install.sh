#!/bin/sh
# KoStacon one-line installer for Linux and macOS.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
#   sh install.sh --version 0.8.0 --bin-dir "$HOME/.local/bin"
#
# The script downloads the release archive for this OS/architecture from GitHub
# Releases, verifies SHA256SUMS.minisig with the pinned KoStacon minisign key,
# checks the archive SHA-256 against the signed SHA256SUMS, installs the selected
# component binaries into ~/.local/bin (or --bin-dir), adds that directory to
# PATH when needed, and prints the next command to run.
#
# KoStacon is TESTNET ONLY. No telemetry. Updates are always signature-verified.
set -eu

REPO="mikky1sCp/KoStacon"
VERSION="${KOSTACON_VERSION:-0.8.0}"
BIN_DIR="${KOSTACON_INSTALL_DIR:-$HOME/.local/bin}"
BASE_URL="${KOSTACON_BASE_URL:-https://github.com/$REPO/releases/download}"
NO_MODIFY_PATH="${KOSTACON_NO_MODIFY_PATH:-0}"
DRY_RUN=0
COMPONENT="${KOSTACON_COMPONENT:-all}"
DEFAULT_RELEASE_PUBLIC_KEY="RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4"
RELEASE_PUBLIC_KEY="${KOSTACON_RELEASE_PUBLIC_KEY:-$DEFAULT_RELEASE_PUBLIC_KEY}"
MINISIGN_VERSION="2.0.1"
MINISIGN_LINUX_SHA256="a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d"
MINISIGN_MACOS_SHA256="ee31659a00637be255009ebfe056a3cd99d7fce08bc4e48dfdabf7e89c95aea6"

usage() {
    cat <<'EOF'
Install KoStacon prebuilt binaries (testnet only).

Options:
  --version <v>    Release version without or with leading v (default: 0.8.0)
  --bin-dir <dir>  Install directory (default: ~/.local/bin)
  --component <c>  What to install: node, wallet, cli or all (default: all)
  --base-url <u>   Override release download base URL (default: GitHub Releases)
  --dry-run        Print the detected target and URLs without installing
  --no-modify-path Do not add the install directory to shell rc files
  -h, --help       Show this help

Environment: KOSTACON_VERSION, KOSTACON_COMPONENT, KOSTACON_INSTALL_DIR,
KOSTACON_BASE_URL, KOSTACON_NO_MODIFY_PATH. On Linux, KOSTACON_LIBC=glibc|musl overrides the
automatic glibc/musl detection. KOSTACON_RELEASE_PUBLIC_KEY overrides the pinned release
verification key (testing/key rotation only; the default is compiled into this script).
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
        --component)
            [ $# -ge 2 ] || { echo "error: --component requires a value" >&2; exit 2; }
            COMPONENT="$2"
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
case "$COMPONENT" in
    all|node|wallet|cli) ;;
    *) echo "error: unknown component '$COMPONENT' (expected node, wallet, cli or all)" >&2; exit 2 ;;
esac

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

echo "KoStacon installer (TESTNET ONLY - never use with real funds)"
echo "  version:  $VERSION"
echo "  target:   $TARGET"
echo "  component: $COMPONENT"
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

verify_pinned_minisign_archive() {
    archive="$1"
    expected="$2"
    actual="$(compute_sha256 "$archive")"
    if [ "$actual" != "$expected" ]; then
        echo "error: pinned minisign bootstrap archive checksum mismatch" >&2
        echo "  expected: $expected" >&2
        echo "  actual:   $actual" >&2
        exit 1
    fi
}

resolve_minisign() {
    if command -v minisign >/dev/null 2>&1; then
        MINISIGN_BIN="minisign"
        return
    fi
    echo "minisign was not found; downloading the pinned minisign v${MINISIGN_VERSION} verifier ..."
    case "$TARGET" in
        *linux*)
            archive="$TMP_DIR/minisign-linux.tar.gz"
            download "https://github.com/jedisct1/minisign/releases/download/${MINISIGN_VERSION}/minisign-${MINISIGN_VERSION}-linux.tar.gz" "$archive"
            verify_pinned_minisign_archive "$archive" "$MINISIGN_LINUX_SHA256"
            mkdir -p "$TMP_DIR/minisign"
            tar -xzf "$archive" -C "$TMP_DIR/minisign"
            case "$(uname -m)" in
                x86_64|amd64) MINISIGN_BIN="$TMP_DIR/minisign/minisign-linux/x86_64/minisign" ;;
                *) echo "error: no pinned minisign bootstrap for this Linux architecture" >&2; exit 1 ;;
            esac
            ;;
        *darwin*)
            archive="$TMP_DIR/minisign-macos.zip"
            download "https://github.com/jedisct1/minisign/releases/download/${MINISIGN_VERSION}/minisign-${MINISIGN_VERSION}-macos.zip" "$archive"
            verify_pinned_minisign_archive "$archive" "$MINISIGN_MACOS_SHA256"
            mkdir -p "$TMP_DIR/minisign"
            if command -v unzip >/dev/null 2>&1; then
                unzip -q "$archive" -d "$TMP_DIR/minisign"
            else
                tar -xf "$archive" -C "$TMP_DIR/minisign"
            fi
            MINISIGN_BIN="$TMP_DIR/minisign/minisign"
            ;;
        *)
            echo "error: no pinned minisign bootstrap for target $TARGET" >&2
            exit 1
            ;;
    esac
    if [ ! -f "$MINISIGN_BIN" ]; then
        echo "error: pinned minisign bootstrap did not contain the expected binary" >&2
        exit 1
    fi
    chmod 755 "$MINISIGN_BIN"
}

TMP_DIR="$(mktemp -d)"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT INT TERM
if [ "$RELEASE_PUBLIC_KEY" != "$DEFAULT_RELEASE_PUBLIC_KEY" ]; then
    echo "warning: using non-default KOSTACON_RELEASE_PUBLIC_KEY override for signature verification" >&2
fi
resolve_minisign

echo "Downloading $ARCHIVE ..."
download "$ARCHIVE_URL" "$TMP_DIR/$ARCHIVE"
echo "Downloading SHA256SUMS ..."
if download "$SUMS_URL" "$TMP_DIR/SHA256SUMS"; then
    echo "Downloading SHA256SUMS.minisig ..."
    if ! download "${SUMS_URL}.minisig" "$TMP_DIR/SHA256SUMS.minisig"; then
        echo "error: SHA256SUMS.minisig could not be downloaded; refusing to install without a verified signature" >&2
        exit 1
    fi
    if ! "$MINISIGN_BIN" -V -m "$TMP_DIR/SHA256SUMS" -x "$TMP_DIR/SHA256SUMS.minisig" -P "$RELEASE_PUBLIC_KEY"; then
        echo "error: minisign signature verification failed for SHA256SUMS; refusing to install" >&2
        exit 1
    fi
    echo "minisign signature verified: SHA256SUMS"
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

component_bins() {
    case "$COMPONENT" in
        all) printf '%s\n' kostacon kostacond kostacon-node kostacon-wallet-gui kostacon-wallet-cli kostacon-wallet-tui kostacon-devnet kostacon-doctor kostacon-faucet kostacon-explorer kostacon-testnet-health kostacon-release ;;
        node) printf '%s\n' kostacon kostacond kostacon-node kostacon-doctor ;;
        wallet) printf '%s\n' kostacon kostacon-wallet-gui kostacon-wallet-cli kostacon-wallet-tui kostacon-devnet kostacon-doctor ;;
        cli) printf '%s\n' kostacon kostacon-wallet-cli kostacon-wallet-tui kostacon-devnet kostacon-doctor kostacon-faucet kostacon-explorer kostacon-testnet-health kostacon-release ;;
    esac
}
mkdir -p "$BIN_DIR"
installed=""
for name in $(component_bins); do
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
echo "Next step: open the wallet with 'kostacon' (first run starts onboarding)."
echo "For a throwaway local test network, run 'kostacon-devnet up', then 'kostacon'."
echo "Diagnostics: kostacon-doctor"
echo "KoStacon is TESTNET ONLY - coins have no real value."
