#!/usr/bin/env bash
# Build the KoStacon Debian package from already-built Linux ELF binaries.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
KOSTACON_LINUX_DIR="$SCRIPT_DIR"
KOSTACON_REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd -P)"
# shellcheck source=packaging/linux/common.sh
source "$SCRIPT_DIR/common.sh"

usage() {
  cat <<'EOF'
Usage: packaging/linux/build_deb.sh [OPTIONS]

Build a KoStacon .deb containing the unified launcher, every sibling binary,
systemd unit, desktop entry, icons and the repository license.

Options:
  --version VERSION   Numeric MAJOR.MINOR.PATCH package version (default: workspace version)
  --bin-dir DIR       Directory containing built Linux release binaries
                      (default: target/<rust-triple>/release for --arch)
  --out-dir DIR       Output directory (default: <repo>/dist)
  --arch ARCH         amd64/x86_64 (default) or arm64/aarch64; must match the ELFs
  -h, --help          Show this help

Environment:
  KOSTACON_DEFAULT_VERSION  Override the workspace version used when --version is omitted

Requires Ubuntu packages: dpkg-dev (dpkg-deb and dpkg-shlibdeps).
Example:
  packaging/linux/build_deb.sh --version 0.8.0 --arch amd64 \
    --bin-dir target/x86_64-unknown-linux-gnu/release --out-dir dist
Output:
  <out-dir>/kostacon_<version>_<debian-arch>.deb
EOF
}

parse_common_args "$@"
ARCH="${ARCH:-amd64}"
case "$ARCH" in
  amd64|x86_64)
    DEB_ARCH=amd64
    ELF_ARCH=x86_64
    RUST_TRIPLE=x86_64-unknown-linux-gnu
    ;;
  arm64|aarch64)
    DEB_ARCH=arm64
    ELF_ARCH=aarch64
    RUST_TRIPLE=aarch64-unknown-linux-gnu
    ;;
  *)
    die "--arch must be amd64/x86_64 or arm64/aarch64 for a .deb package, got '$ARCH'"
    ;;
esac

resolve_io_dirs "$KOSTACON_REPO_ROOT/target/$RUST_TRIPLE/release"
require_command dpkg-deb dpkg-shlibdeps install od mktemp sed awk du sha256sum
validate_binary_dir "$ELF_ARCH"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/kostacon-deb.XXXXXX")"
cleanup() { rm -rf -- "$WORK_DIR"; }
trap cleanup EXIT

STAGE="$WORK_DIR/root"
install -d -m 0755 "$STAGE" "$STAGE/DEBIAN"

# Real binaries stay together in one directory so `kostacon` can locate every
# sibling. The /usr/bin entries are thin wrappers, not copies of the payload.
install_binaries "$STAGE/usr/lib/kostacon"
install_package_wrappers "$STAGE/usr/bin"
install_linux_assets "$STAGE"

# Ask dpkg-dev which runtime libraries this particular build really needs.
# This avoids hard-coding a glibc floor that could be wrong for the build host.
SHLIBS_DIR="$WORK_DIR/shlibs"
install -d -m 0755 "$SHLIBS_DIR/debian"
cat > "$SHLIBS_DIR/debian/control" <<'EOF'
Source: kostacon
Section: net
Priority: optional
Maintainer: KoStacon Release Engineering <release@kostacon.org>
Standards-Version: 4.6.2

Package: kostacon
Architecture: any
Description: temporary package for runtime dependency discovery
EOF
shlibs_args=()
for name in "${KOSTACON_BINARIES[@]}"; do
  shlibs_args+=("-e$STAGE/usr/lib/kostacon/$name")
done
if ! SHLIBS_OUTPUT="$(cd -- "$SHLIBS_DIR" && dpkg-shlibdeps -O "${shlibs_args[@]}")"; then
  die "dpkg-shlibdeps could not resolve the runtime libraries for the supplied binaries"
fi
SHLIBS_DEPS=""
while IFS= read -r line; do
  case "$line" in
    shlibs:Depends=*) SHLIBS_DEPS="${line#shlibs:Depends=}" ;;
  esac
done <<< "$SHLIBS_OUTPUT"
SHLIBS_DEPS="${SHLIBS_DEPS%,}"
DEPENDENCY_PATTERN='^[A-Za-z0-9._:+,()<>=~| -]+$'
if [[ -n "$SHLIBS_DEPS" && ! "$SHLIBS_DEPS" =~ $DEPENDENCY_PATTERN ]]; then
  die "dpkg-shlibdeps returned an unexpected dependency string: $SHLIBS_DEPS"
fi
DEPENDS="ca-certificates, curl"
if [[ -n "$SHLIBS_DEPS" ]]; then
  DEPENDS="$SHLIBS_DEPS, $DEPENDS"
fi

# Debian policy copyright file: metadata paragraph plus the full upstream
# Apache-2.0 text (encoded as a Debian license paragraph).
COPYRIGHT="$STAGE/usr/share/doc/kostacon/copyright"
cat > "$COPYRIGHT" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: KoStacon
Upstream-Contact: KoStacon contributors
Source: https://github.com/mikky1sCp/KoStacon
Comment: Packaged from the repository root LICENSE (Apache-2.0).

Files: *
Copyright: KoStacon contributors
License: Apache-2.0

License: Apache-2.0
EOF
sed -e 's/^$/./' -e 's/^/ /' "$KOSTACON_REPO_ROOT/LICENSE" >> "$COPYRIGHT"
chmod 0644 "$COPYRIGHT"

INSTALLED_SIZE="$(du -sk "$STAGE/usr" | awk '{print $1}')"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: kostacon
Version: ${VERSION}
Architecture: ${DEB_ARCH}
Maintainer: KoStacon Release Engineering <release@kostacon.org>
Installed-Size: ${INSTALLED_SIZE}
Depends: ${DEPENDS}
Recommends: xdg-utils
Section: net
Priority: optional
Homepage: https://github.com/mikky1sCp/KoStacon
Description: KoStacon testnet full node and wallet (testnet only)
 KoStacon is a private proof-of-work blockchain testnet with a full node,
 encrypted wallet, local web wallet, CLI and terminal UI. This package
 installs the unified kostacon launcher and all sibling tools.
 .
 Version ${VERSION} is unaudited and TESTNET ONLY; coins have no monetary
 value. Package-managed installs update through apt, not the launcher's
 built-in self-replacement path.
EOF
chmod 0644 "$STAGE/DEBIAN/control"

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e

if [ "$1" = "configure" ]; then
  if ! getent group kostacon >/dev/null; then
    groupadd --system kostacon
  fi
  if ! getent passwd kostacon >/dev/null; then
    useradd --system --gid kostacon --home-dir /var/lib/kostacon --no-create-home \
      --shell /usr/sbin/nologin --comment "KoStacon testnet node" kostacon
  fi
  install -d -m 0750 -o kostacon -g kostacon /var/lib/kostacon
  install -d -m 0750 -o root -g kostacon /etc/kostacon
  if [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
    if systemctl is-active --quiet kostacond.service; then
      systemctl try-restart kostacond.service >/dev/null 2>&1 || true
    fi
  fi
fi

exit 0
EOF

cat > "$STAGE/DEBIAN/prerm" <<'EOF'
#!/bin/sh
set -e

if [ "$1" = "remove" ] || [ "$1" = "deconfigure" ]; then
  if [ -d /run/systemd/system ]; then
    systemctl stop kostacond.service >/dev/null 2>&1 || true
  fi
fi

exit 0
EOF

cat > "$STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e

if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
  if [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi
fi

exit 0
EOF
chmod 0755 "$STAGE/DEBIAN/postinst" "$STAGE/DEBIAN/prerm" "$STAGE/DEBIAN/postrm"

ARTIFACT="kostacon_${VERSION}_${DEB_ARCH}.deb"
CANDIDATE="$WORK_DIR/$ARTIFACT"
dpkg-deb --root-owner-group --build "$STAGE" "$CANDIDATE"
dpkg-deb --info "$CANDIDATE" >/dev/null
dpkg-deb --contents "$CANDIDATE" >/dev/null
install -m 0644 "$CANDIDATE" "$OUT_DIR/$ARTIFACT"

printf 'Built: %s\n' "$OUT_DIR/$ARTIFACT"
printf 'SHA256: %s\n' "$(sha256sum "$OUT_DIR/$ARTIFACT" | awk '{print $1}')"
