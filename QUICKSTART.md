# KoStacon v0.8.0 - Quick Start (5 minutes)

This walkthrough takes you from a clean machine to a funded test wallet and a
first test transaction. Everything runs locally; **KoStacon is UNAUDITED
TESTNET ONLY software, has no external audit, and coins have no real value.**

Release identity: software `0.8.0`, frozen protocol `0.7.0`, transaction/block
v3, P2P 3, RPC API v4 (v3 accepted), storage schema `"4"`, wallet file v3.
v0.8.0 adds distribution, signing, updates and onboarding polish; it does not
change protocol or wallet formats. See [SECURITY.md](SECURITY.md) and
[docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).

## 1. Install (about 30 seconds)

### Linux and macOS

```sh
curl -fsSL https://get.kostacon.org/install.sh | sh
```

If the custom domain is not live yet, use the GitHub-hosted script:

```sh
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
```

The installer detects your OS/architecture (Linux x86_64 glibc or musl, macOS
Intel or Apple Silicon), downloads `SHA256SUMS` and `SHA256SUMS.minisig`, and
verifies the signature with the pinned KoStacon release key. If `minisign` is
not installed, it downloads a pinned, SHA-256-checked minisign binary from the
official minisign release. It then verifies the archive SHA-256, installs the
selected binaries into `~/.local/bin`, and adds that directory to your shell
profile when needed.

Useful options:

```sh
curl -fsSL https://get.kostacon.org/install.sh | sh -s -- --dry-run
curl -fsSL https://get.kostacon.org/install.sh | sh -s -- --component wallet
curl -fsSL https://get.kostacon.org/install.sh | sh -s -- --version 0.8.0 --bin-dir "$HOME/.local/bin"
```

`--component` accepts `node`, `wallet`, `cli` or `all`. Re-running is safe;
existing binaries are replaced after verification.

### Windows (PowerShell 5+ or PowerShell 7)

```powershell
irm https://get.kostacon.org/install.ps1 | iex
```

GitHub fallback:

```powershell
irm https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.ps1 | iex
```

No administrator rights are required; binaries go to
`%LOCALAPPDATA%\KoStacon\bin` and that directory is added to the user `PATH`.
The script uses the pinned minisign verifier (already installed or downloaded
with a pinned SHA-256), checks `SHA256SUMS.minisig`, then checks the zip hash
before extracting. If you downloaded the archive manually, run
`install.bat` from the release zip/folder.

### Native packages and Docker

- **Windows**: `kostacon-v0.8.0-x86_64-pc-windows-msvc.msi` (WiX installer) or
  the portable `kostacon-v0.8.0-x86_64-pc-windows-msvc.zip`.
- **macOS**: `kostacon-v0.8.0-aarch64-apple-darwin.dmg` or
  `kostacon-v0.8.0-x86_64-apple-darwin.dmg` (contains `KoStacon Wallet.app` and
  `KoStacon Node.app`). If Gatekeeper blocks an unsigned build, right-click the
  app and choose **Open**, or use System Settings -> Privacy & Security ->
  **Open Anyway**. Do not disable Gatekeeper.
- **Linux**: `kostacon_0.8.0_amd64.deb`, `kostacon-0.8.0-1.x86_64.rpm` or
  `KoStacon_Wallet-0.8.0-x86_64.AppImage`. Package installs place binaries in
  `/usr/lib/kostacon` with wrappers in `/usr/bin` and disable self-update
  (`KOSTACON_NO_AUTO_UPDATE=1`) so `apt`/`dnf` owns upgrades. The node systemd
  unit is `kostacond.service`.
- **Docker**:

  ```sh
  docker pull kostacon/node:0.8.0
  docker pull kostacon/wallet:0.8.0
  docker compose up -d
  docker compose -f docker-compose.testnet.yml up -d
  ```

  Images published by the release workflow are only available after a tagged
  release is published; use the local `docker/` Dockerfiles otherwise.

Package-manager recipes: Winget and Scoop manifest generators live in
[`packaging/winget/`](packaging/winget/README.md) and
[`packaging/scoop/`](packaging/scoop/README.md); the Homebrew formula generator
is in [`packaging/homebrew/`](packaging/macos/README.md). Publishing to those
external indexes/taps is a separate maintainer step.

## 2. Verify the installation

Open a new terminal (or run `export PATH="$HOME/.local/bin:$PATH"` on
Linux/macOS) and check:

```sh
kostacon --version
kostacon-doctor
```

`kostacon --version` prints the software version `0.8.0`, frozen protocol
`0.7.0`, RPC/storage/wallet versions, channel `stable`, `audit: unaudited` and
the testnet warning. `kostacon-doctor` checks the installation, tools, version,
node connectivity, chain state and update status and prints recommendations.
Use `kostacon-doctor --json` for machine-readable output.

## 3. Choose a test network

### Option A - local devnet (simplest, fully local)

```sh
kostacon-devnet up
kostacon-devnet status
```

This starts a loopback node, creates an encrypted throwaway wallet, mines 20
blocks and prints the wallet home, address, seed phrase once and next steps.
Claim test coins from the faucet with the GUI button or:

```sh
kostacon-devnet faucet <your-kst1-address>
```

### Option B - guided GUI onboarding

```sh
kostacon
```

On first run the GUI opens onboarding:

1. **Welcome** - choose **Create a new wallet**, **Restore**, or **Connect** to
   a node/testnet.
2. **Wallet + password** - set a name and password; the strength meter warns
   about weak passwords. Confirm the password.
3. **Seed backup** - read why the 24-word seed is the only recovery method,
   re-enter the password, type `SHOW SEED`, write down the words and confirm.
4. **Node** - start a local devnet from the banner or connect to an existing
   node/testnet RPC URL (configured in Settings; default
   `http://127.0.0.1:18081`).
5. **Receive + faucet** - view your `kst1...` address, copy it, and click
   **Claim test KST** (local faucet) to get spendable test coins.
6. **First transaction** - open **Send**, enter a recipient and amount, confirm
   and review the result in History.

A persistent banner reminds you that this is testnet-only software. Settings
offers dark/light theme, English/Русский, UI scale (100/125/150/200% for 4K
displays) and the automatic-update opt-out.

The public testnet preset (`kostacond --network testnet`) has reserved seed
hostnames (`seed1/2/3.testnet.kostacon.org:18080`, DNS seed
`seed.testnet.kostacon.org:18080`) which are **not verified live services**.
The supported reference testnet is the local three-seed Docker rehearsal in
[docs/TESTNET.md](docs/TESTNET.md).

## 4. Send your first test transaction

In the GUI use **Send**, or with the CLI (see [USER_GUIDE.md](USER_GUIDE.md)):

```sh
kostacon cli --home <wallet-home> --node http://127.0.0.1:18081 send \
  --to <recipient-kst1-address> --amount 1
```

Check the transaction in **History** or via `kostacon-doctor`/RPC. Coins are
testnet-only and have no monetary value.

## 5. Updates and shutdown

```sh
kostacon update check
kostacon update apply --yes
kostacon-devnet down
```

- `kostacon update check` verifies the signed manifest with the key compiled
  into the client.
- `kostacon update apply --yes` verifies signature, SHA-256 and size, runs a
  `--version` health check on staged files, replaces files atomically and rolls
  back all files if any health check fails.
- `kostacon update auto` is the non-interactive mode for a user-created timer.
  Opt out with `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1`, or by clearing
  **Allow automatic updates** in GUI Settings.

Do not leave a devnet running; `kostacon-devnet down` stops it. For manual
node setup and systemd usage see [USER_GUIDE.md](USER_GUIDE.md) and
[TROUBLESHOOTING.md](TROUBLESHOOTING.md).
