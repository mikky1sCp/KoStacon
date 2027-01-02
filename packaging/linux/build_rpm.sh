#!/usr/bin/env bash
# Build the KoStacon RPM from already-built Linux ELF binaries.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
KOSTACON_LINUX_DIR="$SCRIPT_DIR"
KOSTACON_REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd -P)"
# shellcheck source=packaging/linux/common.sh
source "$SCRIPT_DIR/common.sh"

usage() {
  cat <<'EOF'
Usage: packaging/linux/build_rpm.sh [OPTIONS]

Build a KoStacon .rpm containing the unified launcher, every sibling binary,
systemd unit, desktop entry, icons and the repository license.

Options:
  --version VERSION   Numeric MAJOR.MINOR.PATCH package version (default: workspace version)
  --bin-dir DIR       Directory containing built Linux release binaries
                      (default: target/<rust-triple>/release for --arch)
  --out-dir DIR       Output directory (default: <repo>/dist)
  --arch ARCH         x86_64/amd64 (default) or aarch64/arm64; must match the ELFs
  -h, --help          Show this help

Environment:
  KOSTACON_DEFAULT_VERSION  Override the workspace version used when --version is omitted

Requires Ubuntu package: rpm (rpmbuild).
Example:
  packaging/linux/build_rpm.sh --version 0.8.0 --arch x86_64 \
    --bin-dir target/x86_64-unknown-linux-gnu/release --out-dir dist
Output:
  <out-dir>/kostacon-<version>-1.<rpm-arch>.rpm
EOF
}

parse_common_args "$@"
ARCH="${ARCH:-x86_64}"
case "$ARCH" in
  x86_64|amd64)
    RPM_ARCH=x86_64
    ELF_ARCH=x86_64
    RUST_TRIPLE=x86_64-unknown-linux-gnu
    ;;
  aarch64|arm64)
    RPM_ARCH=aarch64
    ELF_ARCH=aarch64
    RUST_TRIPLE=aarch64-unknown-linux-gnu
    ;;
  *)
    die "--arch must be x86_64/amd64 or aarch64/arm64 for an .rpm package, got '$ARCH'"
    ;;
esac

resolve_io_dirs "$KOSTACON_REPO_ROOT/target/$RUST_TRIPLE/release"
require_command rpmbuild install od mktemp awk cp sha256sum
validate_binary_dir "$ELF_ARCH"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/kostacon-rpm.XXXXXX")"
cleanup() { rm -rf -- "$WORK_DIR"; }
trap cleanup EXIT

STAGE="$WORK_DIR/stage"
RPM_TOP="$WORK_DIR/rpmbuild"
install -d -m 0755 "$STAGE" \
  "$RPM_TOP/BUILD" "$RPM_TOP/BUILDROOT" "$RPM_TOP/RPMS" "$RPM_TOP/SOURCES" \
  "$RPM_TOP/SPECS" "$RPM_TOP/SRPMS" "$WORK_DIR/tmp"

install_binaries "$STAGE/usr/lib/kostacon"
install_package_wrappers "$STAGE/usr/bin"
install_linux_assets "$STAGE"
# These directories are owned by the RPM, so rpm creates them from these
# attributes. The service account itself is created by the scriptlet below.
install -d -m 0750 "$STAGE/var/lib/kostacon" "$STAGE/etc/kostacon"

SPEC="$WORK_DIR/kostacon.spec"
cat > "$SPEC" <<EOF
%global debug_package %{nil}
%global kostacon_stage ${STAGE}
%define _build_id_links none

Name:           kostacon
Version:        ${VERSION}
Release:        1
Summary:        KoStacon testnet full node and wallet (testnet only)
License:        Apache-2.0
URL:            https://github.com/mikky1sCp/KoStacon
BuildArch:      ${RPM_ARCH}
Requires:       ca-certificates
Requires:       curl
Recommends:     xdg-utils

%description
KoStacon is a private proof-of-work blockchain testnet with a full node,
encrypted wallet, local web wallet, CLI and terminal UI. This package installs
the unified kostacon launcher and all sibling tools.

Version ${VERSION} is unaudited and TESTNET ONLY; coins have no monetary value.
The node's systemd unit binds JSON-RPC to loopback only. Package-managed
installs update through dnf/yum/zypper, not the launcher's self-update path.

%pre
if ! getent group kostacon >/dev/null; then
    groupadd --system kostacon || exit 1
fi
if ! getent passwd kostacon >/dev/null; then
    useradd --system --gid kostacon --home-dir /var/lib/kostacon --no-create-home \
        --shell /usr/sbin/nologin --comment "KoStacon testnet node" kostacon || exit 1
fi
exit 0

%post
if [ \$1 -eq 1 ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || :
fi
exit 0

%preun
if [ \$1 -eq 0 ] && [ -d /run/systemd/system ]; then
    systemctl stop kostacond.service >/dev/null 2>&1 || :
fi
exit 0

%postun
if [ \$1 -eq 0 ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || :
fi
exit 0

%install
cp -a "%{kostacon_stage}/." "%{buildroot}/"

%files
%license /usr/share/doc/kostacon/LICENSE
%dir %attr(0750,kostacon,kostacon) /var/lib/kostacon
%dir %attr(0750,root,kostacon) /etc/kostacon
%dir /usr/lib/kostacon
/usr/lib/kostacon/kostacon
/usr/lib/kostacon/kostacond
/usr/lib/kostacon/kostacon-node
/usr/lib/kostacon/kostacon-wallet-gui
/usr/lib/kostacon/kostacon-wallet-cli
/usr/lib/kostacon/kostacon-wallet-tui
/usr/lib/kostacon/kostacon-devnet
/usr/lib/kostacon/kostacon-doctor
/usr/lib/kostacon/kostacon-faucet
/usr/lib/kostacon/kostacon-explorer
/usr/lib/kostacon/kostacon-testnet-health
/usr/bin/kostacon
/usr/bin/kostacond
/usr/bin/kostacon-node
/usr/bin/kostacon-wallet-gui
/usr/bin/kostacon-wallet-cli
/usr/bin/kostacon-wallet-tui
/usr/bin/kostacon-devnet
/usr/bin/kostacon-doctor
/usr/bin/kostacon-faucet
/usr/bin/kostacon-explorer
/usr/bin/kostacon-testnet-health
/usr/lib/systemd/system/kostacond.service
/usr/share/applications/kostacon-wallet.desktop
/usr/share/icons/hicolor/scalable/apps/kostacon-wallet.svg
/usr/share/icons/hicolor/64x64/apps/kostacon-wallet.png
/usr/share/icons/hicolor/128x128/apps/kostacon-wallet.png
/usr/share/icons/hicolor/256x256/apps/kostacon-wallet.png
/usr/share/icons/hicolor/512x512/apps/kostacon-wallet.png

%changelog
* Thu Jan 01 2026 KoStacon Release Engineering <release@kostacon.org> - ${VERSION}-1
- Package KoStacon ${VERSION} for testnet distribution.
EOF

# Use explicit scriptlets instead of distro-specific systemd RPM macros so the
# same noarch-style spec also builds on Ubuntu CI's vanilla rpm package.
rpmbuild --define "_topdir ${RPM_TOP}" \
  --define "_tmppath ${WORK_DIR}/tmp" \
  --define "_build_id_links none" \
  -bb "$SPEC"

ARTIFACT="kostacon-${VERSION}-1.${RPM_ARCH}.rpm"
BUILT="$RPM_TOP/RPMS/$RPM_ARCH/$ARTIFACT"
[[ -f "$BUILT" ]] || die "rpmbuild succeeded but '$BUILT' was not produced"
install -m 0644 "$BUILT" "$OUT_DIR/$ARTIFACT"

printf 'Built: %s\n' "$OUT_DIR/$ARTIFACT"
printf 'SHA256: %s\n' "$(sha256sum "$OUT_DIR/$ARTIFACT" | awk '{print $1}')"
