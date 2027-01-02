# KoStacon v0.8.0 - Distribution & Onboarding Release

[![CI](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/mikky1sCp/KoStacon/branch/main/graph/badge.svg)](https://codecov.io/gh/mikky1sCp/KoStacon)
[![Docs](https://github.com/mikky1sCp/KoStacon/actions/workflows/pages.yml/badge.svg)](https://github.com/mikky1sCp/KoStacon/actions/workflows/pages.yml)

> **UNAUDITED TESTNET ONLY - NOT FOR REAL FUNDS.**
> No external security audit has been commissioned or completed (`audit: unaudited`).
> All coins are valueless testnet coins. KoStacon has no token sale, no telemetry,
> no cloud dependency and no mainnet mode. Software updates are signed and
> opt-out; see [SECURITY.md](SECURITY.md) and [PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md).

KoStacon is a privacy-focused proof-of-work blockchain and wallet written in Rust.
**v0.8.0 is the Distribution & Onboarding Release**: it keeps the frozen protocol
from v0.7.0 and makes KoStacon installable and usable by non-developers:
signed installers and one-liners, native packages for Windows/macOS/Linux,
Docker images, a guided GUI onboarding flow, a unified `kostacon` launcher,
signed opt-out updates, an expanded doctor, user documentation and a static
landing/status site.

Release identity for v0.8.0:

| Item | Value |
|------|-------|
| Software/package version | `0.8.0` |
| Protocol identity (frozen) | `0.7.0` |
| Transaction / block version | `3` / `3` |
| P2P protocol / RPC API | `3` / `v4` (accepts `v3`) |
| Storage schema / wallet file | `"4"` / `v3` |
| Network | `testnet` only |
| Audit status | `unaudited` |
| Release channel | `stable` |

No protocol, transaction, block, P2P, RPC, storage-schema or wallet-file format
changed in v0.8.0. Existing v0.7.0 datadirs and wallets open unchanged. See
[PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md), [MIGRATION.md](docs/MIGRATION.md)
and [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).

## Platform availability

| Platform | Prebuilt archive | Native package | Package manager | Docker |
|----------|------------------|----------------|-----------------|--------|
| Windows x86_64 | `.zip` | `.msi` (WiX) | `install.ps1` / `install.bat`; Winget and Scoop manifests generated per release | - |
| macOS Apple Silicon | `.tar.gz`, `.dmg` with two `.app` bundles | `.dmg` | `install.sh`; Homebrew formula generated per release | - |
| macOS Intel | `.tar.gz`, `.dmg` with two `.app` bundles | `.dmg` | `install.sh`; Homebrew formula generated per release | - |
| Linux x86_64 (glibc) | `.tar.gz` | `.deb`, `.rpm`, `.AppImage`, systemd unit | `install.sh`; APT/RPM package files; Homebrew formula | `kostacon/node:0.8.0`, `kostacon/wallet:0.8.0` |
| Linux x86_64 (musl) | `.tar.gz` | - | `install.sh` | - |

Release archives and native files are covered by `SHA256SUMS` +
`SHA256SUMS.minisig` signed with the pinned key in
[`keys/release-key.pub`](keys/release-key.pub). Native MSI/DMG artifacts are
built by [`.github/workflows/release.yml`](.github/workflows/release.yml) when
tagged; Authenticode and Apple Developer ID/notarization are applied only when
the corresponding certificate secrets are configured, otherwise those files are
unsigned and Gatekeeper/SmartScreen guidance in
[TROUBLESHOOTING.md](TROUBLESHOOTING.md) applies. Winget/Scoop/Homebrew
publication (including a Homebrew tap), hosted APT/RPM repositories, and
optional Flatpak/Snap packages are external distribution steps and are **not**
shipped or published by this repository in v0.8.0; the `.deb`/`.rpm` files can
be installed directly and the manifest/formula generators live in
[`packaging/`](packaging). Docker Hub pushes happen only from the release
workflow when `DOCKERHUB_USERNAME`/`DOCKERHUB_TOKEN` secrets are configured.

## What is new in v0.8.0

- **One-line installers** with component selection (`node`, `wallet`, `cli`,
  `all`), `--dry-run`, idempotent re-runs and mandatory **signature + SHA-256**
  verification before any file is installed. If `minisign` is missing, the
  installer downloads a pinned, checksum-verified minisign build.
- **Signed releases and updates**: `SHA256SUMS.minisig` signed with the pinned
  release key in [`keys/release-key.pub`](keys/release-key.pub), a signed
  `update-manifest.json`, and a client that verifies signature, SHA-256 and size
  before staging, health-checks staged binaries, replaces files atomically and
  rolls back on failure.
- **Unified launcher** `kostacon` for the GUI, node, CLI, TUI, devnet, doctor,
  update and verification commands.
- **Expanded `kostacon-doctor`**: installation, version/protocol/channel/audit
  status, node connectivity, chain state, update status and actionable
  recommendations.
- **GUI onboarding polish**: welcome, create/restore/connect testnet, seed
  explanation and confirmation, password strength, local node or testnet
  connection, address/balance/faucet step, first transaction, persistent testnet
  banner, faucet button, human-readable errors with "What to do?", EN/RU
  translations, dark/light theme and 100-200% UI scaling for 4K displays.
- **Native distribution**: Windows `.msi` + portable `.zip` (WiX), macOS `.dmg`
  with `KoStacon Wallet.app` and `KoStacon Node.app`, Linux `.deb`/`.rpm`/
  `.AppImage` with a hardened `kostacond.service` systemd unit, Docker
  `kostacon/node:0.8.0` and `kostacon/wallet:0.8.0`, Winget/Scoop manifest
  generators and a Homebrew formula generator.
- **Docs and site**: rewritten README/QUICKSTART/USER_GUIDE/FAQ/SECURITY, new
  [TROUBLESHOOTING.md](TROUBLESHOOTING.md) and
  [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md), release-notes template,
  and a static landing/status site in [`website/`](website/README.md).

## 5-minute quick start

### 1. Install

Linux / macOS (installs into `~/.local/bin` by default):

```sh
curl -fsSL https://get.kostacon.org/install.sh | sh
```

Windows PowerShell (no admin rights required):

```powershell
irm https://get.kostacon.org/install.ps1 | iex
```

`https://get.kostacon.org` is the landing page; the installer scripts are served
at `/install.sh` and `/install.ps1` once the GitHub Pages site is deployed from
[`.github/workflows/pages.yml`](.github/workflows/pages.yml). Until the custom
domain is live, use the GitHub-hosted copies:

```sh
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
```

```powershell
irm https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.ps1 | iex
```

Options: `--version <v>`, `--component node|wallet|cli|all`, `--dry-run`,
`--bin-dir <dir>`, `--base-url <url>`, `--help`. Both scripts verify
`SHA256SUMS.minisig` with the pinned key and then verify the archive SHA-256.
See [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md) for manual verification.

Other install paths:

- **Windows MSI / portable ZIP**: download from
  [GitHub Releases](https://github.com/mikky1sCp/KoStacon/releases).
- **macOS DMG**: download `kostacon-v0.8.0-aarch64-apple-darwin.dmg` or
  `kostacon-v0.8.0-x86_64-apple-darwin.dmg`. Unsigned builds require
  right-click Open or System Settings -> Privacy & Security -> Open Anyway.
- **Linux `.deb`, `.rpm`, AppImage**: download from Releases; verify checksums
  and signatures first.
- **Docker**:

  ```sh
  docker pull kostacon/node:0.8.0
  docker pull kostacon/wallet:0.8.0
  docker compose up -d          # local devnet
  docker compose -f docker-compose.testnet.yml up -d   # 3-seed testnet rehearsal
  ```

  Image publishing is performed by the release workflow when a release tag is
  pushed; the local Dockerfiles build the same images.
- **Package managers**: Winget/Scoop manifests and a Homebrew formula are
  generated from release checksums by scripts in [`packaging/`](packaging);
  publishing to the external package indexes/taps is a separate step documented
  there.

### 2. Verify the install and open onboarding

```sh
kostacon --version
kostacon-doctor
kostacon
```

`kostacon --version` prints the software version, frozen protocol/schema
versions, channel and `audit: unaudited` status. `kostacon` launches the GUI;
on first run the onboarding flow creates or restores a wallet and connects to a
local devnet or an existing testnet node.

For a throwaway local network from the command line:

```sh
kostacon-devnet up
kostacon
```

Claim test KST in the GUI (**Claim test KST**) or with
`kostacon-devnet faucet <your-kst1-address>`, then send your first test
transaction. Stop with `kostacon-devnet down`.

### 3. Updates

```sh
kostacon update check          # verify signed manifest and show availability
kostacon update apply --yes    # verify, stage, health-check, atomic replace with rollback
kostacon update auto           # non-interactive apply for a user-created timer
```

Automatic updates are opt-out: pass `--no-auto-update`, set
`KOSTACON_NO_AUTO_UPDATE=1`, or clear **Allow automatic updates** in GUI
Settings. Manual update commands remain available when automatic updates are
disabled. `kostacon update auto` reads the saved GUI setting and does nothing
when it is off. Manifests are signed with the pinned key compiled into the
client; every artifact is SHA-256 checked; a failed `--version` health check
rolls all replaced files back.

## Screenshots

![KoStacon onboarding](docs/screenshots/gui-onboarding-create.png)

![KoStacon wallet dashboard](docs/screenshots/gui-dashboard.png)

More screenshots and the TUI demo live in [`docs/screenshots/`](docs/screenshots)
and [`docs/demo/`](docs/demo).

## Documentation

- [QUICKSTART.md](QUICKSTART.md) - install to first test transaction in 5 minutes.
- [USER_GUIDE.md](USER_GUIDE.md) - GUI, TUI and CLI wallet workflows.
- [FAQ.md](FAQ.md) - common questions, testnet status and support channels.
- [TROUBLESHOOTING.md](TROUBLESHOOTING.md) - install, signature, network and
  wallet errors with fixes.
- [SECURITY.md](SECURITY.md) - threat model, trust boundaries, audit status,
  update security and what to do before real funds.
- [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md) - checksum and minisign
  signature verification, key fingerprint and rotation policy.
- [docs/TESTNET.md](docs/TESTNET.md) - public testnet presets, faucet, explorer
  and operator notes.
- [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md),
  [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md),
  [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md) - audit posture and frozen
  formats.
- [CHANGELOG.md](CHANGELOG.md) - full release history.
- [RELEASE_NOTES_TEMPLATE.md](RELEASE_NOTES_TEMPLATE.md) - template for release
  notes.
- [website/README.md](website/README.md) - landing/status site source and
  deployment notes.

## Support

KoStacon is a small, unaudited testnet project. There is no paid support and
no telemetry. Use:

- **Bugs and feature requests**: [GitHub Issues](https://github.com/mikky1sCp/KoStacon/issues).
- **Questions and usage help**: [GitHub Discussions](https://github.com/mikky1sCp/KoStacon/discussions)
  (if Discussions is enabled on the repository; otherwise open an issue).
- **Security problems**: follow [SECURITY.md](SECURITY.md) and use a private
  GitHub security advisory instead of a public issue. See
  [BUG_BOUNTY.md](BUG_BOUNTY.md) for scope; no bounty is promised.
- **Testnet status**: [status page](https://get.kostacon.org/status.html) once
  the Pages site is deployed and an operator publishes a status snapshot.

Never post seed phrases, private keys, wallet passwords or node tokens in any
public channel.

## Build from source

Requires a recent stable Rust toolchain. The workspace is pinned by `Cargo.lock`.

```sh
cargo build --locked --release --workspace
cargo test --locked --workspace --all-targets
```

The release archives contain `kostacon`, `kostacon-release`, `kostacond`,
`kostacon-node`, `kostacon-wallet-gui`, `kostacon-wallet-cli`,
`kostacon-wallet-tui`, `kostacon-devnet`, `kostacon-doctor`, `kostacon-faucet`,
`kostacon-explorer` and `kostacon-testnet-health`, plus the docs and install
scripts. See [packaging/](packaging) for MSI, DMG, deb, rpm, AppImage, Winget,
Scoop and Homebrew recipes.

## Not in v0.8.0

No tokens or token sale, no smart contracts or VM, no NFTs, no governance, no
mobile client, no hardware wallet support, no telemetry, no cloud services and
no mainnet mode.

## License

Apache-2.0. See [LICENSE](LICENSE).
