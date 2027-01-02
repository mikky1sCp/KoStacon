#!/usr/bin/env bash
# Shared, side-effect-free helpers for the KoStacon Linux package builders.
# shellcheck shell=bash

# Every name that must exist inside a package/AppDir. `kostacon-node` is a
# byte-for-byte convenience alias for `kostacond`, matching the release archive.
KOSTACON_BINARIES=(
  kostacon
  kostacond
  kostacon-node
  kostacon-wallet-gui
  kostacon-wallet-cli
  kostacon-wallet-tui
  kostacon-devnet
  kostacon-doctor
  kostacon-faucet
  kostacon-explorer
  kostacon-testnet-health
)

KOSTACON_PRIMARY_BINARIES=(
  kostacon
  kostacond
  kostacon-wallet-gui
  kostacon-wallet-cli
  kostacon-wallet-tui
  kostacon-devnet
  kostacon-doctor
  kostacon-faucet
  kostacon-explorer
  kostacon-testnet-health
)

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

require_command() {
  local name
  for name in "$@"; do
    command -v "$name" >/dev/null 2>&1 || die "required command '$name' was not found (install it and re-run)"
  done
}

workspace_version() {
  awk '
    /^\[/ { in_pkg = ($0 == "[workspace.package]"); next }
    in_pkg && /^version[[:space:]]*=/ {
      value = $0
      sub(/^[^=]*=[[:space:]]*/, "", value)
      gsub(/["[:space:]]/, "", value)
      print value
      exit
    }
  ' "$KOSTACON_REPO_ROOT/Cargo.toml"
}

# Sets VERSION, BIN_DIR, OUT_DIR and ARCH. Remaining path defaults are resolved
# by resolve_io_dirs after the caller has mapped ARCH to its package format.
# The helper intentionally runs in the caller's shell (not in a subshell).
parse_common_args() {
  VERSION="${KOSTACON_DEFAULT_VERSION:-$(workspace_version)}"
  BIN_DIR=""
  OUT_DIR=""
  ARCH=""

  while (($#)); do
    case "$1" in
      --version)
        (($# >= 2)) || die "--version requires a value"
        VERSION="$2"
        shift 2
        ;;
      --version=*)
        VERSION="${1#*=}"
        shift
        ;;
      --bin-dir)
        (($# >= 2)) || die "--bin-dir requires a value"
        BIN_DIR="$2"
        shift 2
        ;;
      --bin-dir=*)
        BIN_DIR="${1#*=}"
        shift
        ;;
      --out-dir)
        (($# >= 2)) || die "--out-dir requires a value"
        OUT_DIR="$2"
        shift 2
        ;;
      --out-dir=*)
        OUT_DIR="${1#*=}"
        shift
        ;;
      --arch)
        (($# >= 2)) || die "--arch requires a value"
        ARCH="$2"
        shift 2
        ;;
      --arch=*)
        ARCH="${1#*=}"
        shift
        ;;
      -h|--help)
        usage
        exit 0
        ;;
      *)
        die "unknown argument '$1' (try --help)"
        ;;
    esac
  done

  [[ -n "$VERSION" ]] || die "package version is empty"
  if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    die "--version must be a numeric MAJOR.MINOR.PATCH release version (for example 0.8.0), got '$VERSION'"
  fi
}

# Resolve existing input and output directories to absolute paths. Relative
# arguments are interpreted from the caller's working directory, as expected.
resolve_io_dirs() {
  local default_bin_dir="$1"
  [[ -n "$BIN_DIR" ]] || BIN_DIR="$default_bin_dir"
  [[ -n "$OUT_DIR" ]] || OUT_DIR="$KOSTACON_REPO_ROOT/dist"

  [[ -d "$BIN_DIR" ]] || die "--bin-dir '$BIN_DIR' does not exist or is not a directory"
  BIN_DIR="$(cd -- "$BIN_DIR" && pwd -P)" || die "cannot resolve --bin-dir '$BIN_DIR'"

  mkdir -p -- "$OUT_DIR" || die "cannot create --out-dir '$OUT_DIR'"
  OUT_DIR="$(cd -- "$OUT_DIR" && pwd -P)" || die "cannot resolve --out-dir '$OUT_DIR'"
}

hex_of_bytes() {
  local count="$1" offset="$2" file="$3"
  od -An -tx1 -j "$offset" -N "$count" -- "$file" | tr -d '[:space:]'
}

validate_elf_file() {
  local file="$1" expected_arch="$2" expected_machine
  [[ -f "$file" ]] || die "missing binary '$file'"
  [[ -x "$file" ]] || die "binary '$file' is not executable"
  [[ "$(hex_of_bytes 4 0 "$file")" == "7f454c46" ]] || die "'$file' is not an ELF executable"
  [[ "$(hex_of_bytes 1 4 "$file")" == "02" ]] || die "'$file' is not a 64-bit ELF executable"
  case "$expected_arch" in
    x86_64) expected_machine="3e00" ;;
    aarch64) expected_machine="b700" ;;
    *) die "internal error: unsupported ELF architecture '$expected_arch'" ;;
  esac
  [[ "$(hex_of_bytes 2 18 "$file")" == "$expected_machine" ]] || \
    die "'$file' is not a $expected_arch Linux ELF binary (check --arch and --bin-dir)"
}

# Validate the ten primary executables and an optional prebuilt node alias.
# If the alias is absent, packaging uses kostacond as the predicate for the
# alias copy, exactly like scripts/package_release.py does for release zips.
validate_binary_dir() {
  local expected_arch="$1" name
  for name in "${KOSTACON_PRIMARY_BINARIES[@]}"; do
    validate_elf_file "$BIN_DIR/$name" "$expected_arch"
  done
  if [[ -e "$BIN_DIR/kostacon-node" ]]; then
    validate_elf_file "$BIN_DIR/kostacon-node" "$expected_arch"
  fi
}

# Print the source file for a packaged binary name. The node alias may be
# supplied by the release pipeline; otherwise it is copied from kostacond.
binary_source() {
  local name="$1"
  if [[ "$name" == "kostacon-node" && ! -e "$BIN_DIR/$name" ]]; then
    printf '%s\n' "$BIN_DIR/kostacond"
  else
    printf '%s\n' "$BIN_DIR/$name"
  fi
}

install_binaries() {
  local destination="$1" source name
  install -d -m 0755 "$destination"
  for name in "${KOSTACON_BINARIES[@]}"; do
    source="$(binary_source "$name")"
    install -m 0755 "$source" "$destination/$name"
  done
}

# Thin /usr/bin wrappers keep the real binaries together in /usr/lib/kostacon,
# which is the sibling layout the unified launcher expects. Package-managed
# installs must be upgraded by the package manager, never by the launcher's
# self-replacement path (which cannot update dpkg/rpm ownership correctly).
write_package_wrapper() {
  local name="$1" destination="$2"
  cat > "$destination" <<EOF
#!/bin/sh
# Generated by the KoStacon package build. Upgrade with your package manager.
KOSTACON_NO_AUTO_UPDATE=1
export KOSTACON_NO_AUTO_UPDATE
exec /usr/lib/kostacon/${name} "\$@"
EOF
  chmod 0755 "$destination"
}

install_package_wrappers() {
  local destination="$1" name
  install -d -m 0755 "$destination"
  for name in "${KOSTACON_BINARIES[@]}"; do
    write_package_wrapper "$name" "$destination/$name"
  done
}

# Install the shared desktop assets, license and systemd unit. The caller is
# responsible for creating $stage/usr and for the DEBIAN directory/spec files.
install_linux_assets() {
  local stage="$1" linux_dir="$KOSTACON_LINUX_DIR" size
  install -d -m 0755 \
    "$stage/usr/lib/systemd/system" \
    "$stage/usr/share/applications" \
    "$stage/usr/share/icons/hicolor/scalable/apps" \
    "$stage/usr/share/doc/kostacon"

  install -m 0644 "$linux_dir/kostacond.service" "$stage/usr/lib/systemd/system/kostacond.service"
  install -m 0644 "$linux_dir/kostacon-wallet.desktop" "$stage/usr/share/applications/kostacon-wallet.desktop"
  install -m 0644 "$linux_dir/icons/kostacon-wallet.svg" \
    "$stage/usr/share/icons/hicolor/scalable/apps/kostacon-wallet.svg"
  for size in 64 128 256 512; do
    install -d -m 0755 "$stage/usr/share/icons/hicolor/${size}x${size}/apps"
    install -m 0644 "$linux_dir/icons/kostacon-wallet-${size}.png" \
      "$stage/usr/share/icons/hicolor/${size}x${size}/apps/kostacon-wallet.png"
  done
  install -m 0644 "$KOSTACON_REPO_ROOT/LICENSE" "$stage/usr/share/doc/kostacon/LICENSE"
}
