# KoStacon vX.Y.Z Release Notes

<!--
Copy this template for each release (for example docs/releases/v0.8.0.md or
the GitHub Release body). Fill in every section; do not claim audits, platform
signing or live services that did not happen. Keep the testnet warning first.
-->

> **UNAUDITED TESTNET ONLY - NOT FOR REAL FUNDS.** Coins have no real value.
> No external security audit has been completed (`audit: unaudited`) unless
> this release explicitly states otherwise with a report link.

- **Release date**: YYYY-MM-DD
- **Software version**: X.Y.Z
- **Protocol identity (frozen)**: 0.7.0 (TX v3, block v3, P2P 3, RPC API v4
  accepting v3, storage schema "4", wallet file v3)
- **Channel**: stable
- **Release key id**: `1B0AB5CC79516745`
- **Protocol/wallet migration required**: No / Yes (describe)

## Highlights

- ...

## Added

- ...

## Changed

- ...

## Fixed

- ...

## Security

- Audit status: `unaudited` (or link the external audit report if completed).
- Known issues and limitations: ...
- Signing status per platform:
  - Release checksums + minisign signature: yes/no
  - Windows Authenticode MSI: signed with certificate / unsigned
  - macOS Developer ID + notarization: notarized / unsigned/not-ad-hoc
  - Linux packages/Docker images: ...

## Downloads and verification

List the exact assets attached to this release:

| Platform | Archive / package | Native package | Docker |
|----------|-------------------|----------------|--------|
| Windows x86_64 | `kostacon-vX.Y.Z-x86_64-pc-windows-msvc.zip` | `.msi` | - |
| macOS Apple Silicon | `kostacon-vX.Y.Z-aarch64-apple-darwin.tar.gz` | `.dmg` | - |
| macOS Intel | `kostacon-vX.Y.Z-x86_64-apple-darwin.tar.gz` | `.dmg` | - |
| Linux x86_64 glibc | `kostacon-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | `.deb`/`.rpm`/AppImage | `kostacon/node:X.Y.Z`, `kostacon/wallet:X.Y.Z` |
| Linux x86_64 musl | `kostacon-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` | - | - |

Verify before installing (see [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md)):

```sh
minisign -V -m SHA256SUMS -x SHA256SUMS.minisig \
  -P RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4
sha256sum -c SHA256SUMS --ignore-missing --strict
```

Install:

```sh
curl -fsSL https://get.kostacon.org/install.sh | sh
# Windows PowerShell: irm https://get.kostacon.org/install.ps1 | iex
```

## Upgrade notes

- From v0.7.0: datadirs and wallets open unchanged; no schema migration.
- From older versions: see [docs/MIGRATION.md](docs/MIGRATION.md).
- Automatic updates: `kostacon update check`, `kostacon update apply --yes`;
  opt out with `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1` or the GUI
  setting.

## Checksums / signatures

`SHA256SUMS` and `SHA256SUMS.minisig` are attached to the release, together
with `update-manifest.json`, `update-manifest.json.minisig` and the per-binary
update assets it references. List any deviations explicitly.

## Thanks / support

- Report bugs via GitHub Issues, security issues via a private advisory
  ([SECURITY.md](SECURITY.md)), and never share seed phrases or passwords.
