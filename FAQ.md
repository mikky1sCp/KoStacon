# KoStacon v0.8.0 - Frequently Asked Questions

KoStacon is **UNAUDITED TESTNET ONLY software**. No external security audit has
been completed (`audit: unaudited`); coins have no real value. There are no
tokens or token sale, no VM or smart contracts, no NFTs, no governance, no
mobile client, no hardware wallet support, no telemetry and no cloud service.
See [SECURITY.md](SECURITY.md), [docs/TESTNET.md](docs/TESTNET.md) and
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).

## Release and platforms

### What changed in v0.8.0?

v0.8.0 is the **Distribution & Onboarding Release**. Software version is
`0.8.0`; the frozen protocol identity remains `0.7.0` (transaction/block v3,
P2P 3, RPC API v4 with v3 accepted, storage schema `"4"`, wallet file v3).
v0.8.0 adds signed installers and one-liners, native packages (MSI, DMG, deb,
rpm, AppImage), Docker images, the unified `kostacon` launcher, signed opt-out
updates with rollback, expanded `kostacon-doctor`, GUI onboarding improvements
(faucet, error hints, UI scaling, EN/RU, dark/light), rewritten docs and the
static landing/status site. There are no new chain features. See
[CHANGELOG.md](CHANGELOG.md).

### Which platforms are supported?

| Platform | Prebuilt archive | Native package | Package manager | Docker |
|----------|------------------|----------------|-----------------|--------|
| Windows x86_64 | `.zip` | `.msi` (WiX) | Winget/Scoop manifests (generated at release) | - |
| macOS Apple Silicon | `.tar.gz`, `.dmg` | `.dmg` with two `.app` bundles | Homebrew formula (generated at release) | - |
| macOS Intel | `.tar.gz`, `.dmg` | `.dmg` with two `.app` bundles | Homebrew formula (generated at release) | - |
| Linux x86_64 glibc | `.tar.gz` | `.deb`, `.rpm`, `.AppImage` | APT/RPM package files, Homebrew formula | `kostacon/node:0.8.0`, `kostacon/wallet:0.8.0` |
| Linux x86_64 musl | `.tar.gz` | - | - | - |

Native packages and images are built by the release workflow
(`.github/workflows/release.yml`) and attached to the GitHub release. Publishing
to external indexes (Winget, Scoop, a Homebrew tap) and pushing images to a
registry are separate maintainer steps; the repository contains the generators
and build scripts in [`packaging/`](packaging) and [`docker/`](docker). Hosted
APT/RPM repositories, Flatpak packages and Snap packages are not shipped or
published in v0.8.0 (install the `.deb`/`.rpm` files directly); they are optional
future infrastructure work. If a release is not published yet, build from
source or use the local Dockerfiles.

### Do I need Rust or any other tools to install?

No. The one-line installers need `sh`, `curl` or `wget`, `tar`, `sha256sum`/
`shasum`/`openssl` on Linux/macOS, and built-in PowerShell + `Expand-Archive` on
Windows. If `minisign` is not already installed, the installer downloads a
pinned official minisign build and verifies its SHA-256 before using it. The
package manager/OS package handles native installers. Rust is only needed to
build from source.

### Can I use KoStacon with real money or on mainnet?

No. `--network mainnet` is rejected and every binary/UI prints the testnet-only
unaudited warning. A separate independent audit and protocol review would be
required before any mainnet consideration.

## Installation and verification

### How do I verify a download?

Every release publishes `SHA256SUMS` and `SHA256SUMS.minisig` signed with the
pinned release key (`keys/release-key.pub`, key id `1B0AB5CC79516745`). The
installers verify the signature before trusting `SHA256SUMS`, then verify the
archive SHA-256 before extracting. Manual steps (minisign or `kostacon verify`
or OpenSSL) are in [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).

```sh
minisign -V -m SHA256SUMS -x SHA256SUMS.minisig \
  -P RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4
sha256sum -c SHA256SUMS --ignore-missing --strict
```

`kostacon-release verify --key release-key.pub --signature FILE.minisig FILE`
is also included in release archives.

### Why does the installer say a signature failed?

The download may be truncated, redirected/proxied, or the release is not signed
with the pinned key. Do not bypass verification. Delete the temporary files and
retry from a trusted network; check that the release has `SHA256SUMS.minisig`
and that you are using the official installer. Report persistent failures at
[GitHub Issues](https://github.com/mikky1sCp/KoStacon/issues) without pasting
secrets. `KOSTACON_RELEASE_PUBLIC_KEY` can override the pinned key for testing
or planned rotation only; the installer prints a warning when it is set.

### Why is my Windows installer / macOS app flagged by SmartScreen or Gatekeeper?

Windows Authenticode signing and Apple Developer ID notarization are only
applied when the release pipeline has the corresponding certificates/secrets.
Without them the MSI/DMG are unsigned and Windows SmartScreen or macOS
Gatekeeper may warn. Do not disable security:

- Windows: verify the MSI/zip checksum and `SHA256SUMS.minisig`; choose **More
  info -> Run anyway** only if you trust the verified file, or use
  `install.ps1`/`install.bat`.
- macOS: after verifying the DMG/archive, right-click the app and choose
  **Open**, or use System Settings -> Privacy & Security -> **Open Anyway**.
  The DMG includes both `KoStacon Wallet.app` and `KoStacon Node.app`.

### The installer did not add binaries to my PATH

Open a new terminal. Linux/macOS installs to `~/.local/bin`; run
`export PATH="$HOME/.local/bin:$PATH"` or add it to your shell profile, or
re-run with `--bin-dir <dir>`. Windows uses `%LOCALAPPDATA%\KoStacon\bin` and
updates the user `PATH`; sign out/in or open a new terminal. `--no-modify-path`
skips profile edits.

### How do I install only the node or only the wallet?

Use `--component node`, `--component wallet`, `--component cli` or
`--component all` (default). On Windows PowerShell use
`install.ps1 -Component node -DryRun` etc. Native packages install all tools;
Docker separates node and wallet images.

## Wallet, node and testnet

### How do I start a local test network?

```sh
kostacon-devnet up
kostacon-devnet status
kostacon
```

The devnet starts a loopback node, creates a throwaway wallet, mines 20 blocks
and prints the wallet home, address, seed phrase once and next steps. Claim
coins from the GUI faucet button or
`kostacon-devnet faucet <your-kst1-address>`. Stop with `kostacon-devnet down`.
See [QUICKSTART.md](QUICKSTART.md).

### Can I connect to a public testnet?

`kostacond --network testnet` selects the public-testnet preset with compiled-in
seed defaults (`seed1/2/3.testnet.kostacon.org:18080`, DNS seed
`seed.testnet.kostacon.org:18080`, override with `KOSTACON_TESTNET_SEEDS`).
Those hostnames are reserved defaults and are **not verified live services**.
The supported reference testnet is the three-seed Docker rehearsal in
[docs/TESTNET.md](docs/TESTNET.md). You can also point the wallet at any node
you run or trust via Settings or `--node <URL>`. If that node sets
`KOSTACOND_RPC_TOKEN`, set the same value in `KOSTACON_RPC_TOKEN`.

### How does the GUI faucet work?

On a local devnet the dashboard shows **Claim test KST**; it calls the local
devnet faucet for 10 test KST (testnet only, no value). If no local faucet is
reachable, the error hint explains how to start `kostacon-devnet up` or use the
CLI faucet. Testnet faucets are rate-limited and hold no user keys. Never send
real funds to any faucet or testnet address.

### Where are my wallet files and what do I need to back up?

The default data directory is `$KOSTACON_HOME` or `~/.kostacon`. Back up the
**24-word seed phrase** (offline, in order); it is the only way to recover the
wallet. You can also create an encrypted `.kbackup` envelope with
`kostacon cli backup --confirm BACKUP`. Passwords, seeds and private keys are
never stored in `settings.json` or logs. Losing both the seed and the backup
means the funds are unrecoverable, even if you remember the password.

### How do I update?

```sh
kostacon update check
kostacon update apply --yes
```

The client verifies the manifest signature with the baked-in release public key,
then checks each artifact's SHA-256 and size, runs `--version` on staged files,
replaces files atomically and rolls back on any failure. `kostacon update auto`
is for a user-created timer and respects the GUI **Allow automatic updates**
setting. Opt out with `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1`, or the
GUI setting. There is no background telemetry and no cloud service.

### Does KoStacon collect telemetry?

No. There is no telemetry, analytics, crash reporting or cloud dependency. The
GUI binds to loopback, the landing/status site is static and makes no tracking
requests, and the only network calls are explicit node/RPC/update requests you
configure or run.

## Errors, security and support

### The node is not running or cannot be reached

Run `kostacon-doctor` to see what is reachable, start `kostacon-devnet up`, or
check the node URL in Settings (`http://127.0.0.1:18081` by default). More
fixes are in [TROUBLESHOOTING.md](TROUBLESHOOTING.md).

### Why did automatic updates stop working?

Check whether `KOSTACON_NO_AUTO_UPDATE=1` is set, whether `--no-auto-update`
was passed, or whether **Allow automatic updates** is unchecked in GUI
Settings. A signed manifest for a different protocol is deliberately refused
for manual migration, and package-managed installs disable self-update so the
package manager upgrades them.

### Where do I report a bug or security issue?

- Bugs/usage questions: [GitHub Issues](https://github.com/mikky1sCp/KoStacon/issues)
  or [GitHub Discussions](https://github.com/mikky1sCp/KoStacon/discussions) if
  enabled.
- Security issues: private GitHub security advisory, per [SECURITY.md](SECURITY.md)
  and [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md). Do not open a public issue for
  an unpatched vulnerability. No bounty is guaranteed.
- Never post seed phrases, passwords, private keys or node tokens.
