# KoStacon Wallet - User Guide (v0.8.0)

This guide covers everyday wallet workflows in the GUI, TUI and CLI, the local
devnet, connecting to a node/testnet, diagnostics and signed updates. All three
wallets share `kostacon-wallet-core`, so balances, addresses, history, contacts
and backups are interchangeable.

> **UNAUDITED TESTNET ONLY - NOT FOR REAL FUNDS.** v0.8.0 has no external audit
> (`audit: unaudited`). Testnet coins have no value. The protocol identity stays
> `0.7.0` with transaction/block v3, P2P 3, RPC API v4 (v3 accepted), storage
> schema `"4"` and wallet file v3. See [SECURITY.md](SECURITY.md) and
> [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).

## 1. Install and verify

Follow [QUICKSTART.md](QUICKSTART.md) or install with a native package. After
installing, run:

```sh
kostacon --version
kostacon-doctor
```

`kostacon --version` shows the software version `0.8.0`, channel, protocol
`0.7.0`, RPC/storage/wallet versions, testnet warning and `audit: unaudited`.
`kostacon-doctor` checks the install directory, required tools, node
connectivity, chain height and update status, and ends with recommendations.
Use `kostacon-doctor --json` for scripts or `kostacon-doctor --install-dir DIR`
when binaries live somewhere unusual. The doctor only contacts the update
manifest when explicitly asked with `--check-updates`; `KOSTACON_NO_AUTO_UPDATE=1`
also disables that check.

## 2. Start a local test network

```sh
kostacon-devnet up
kostacon-devnet status
```

`kostacon-devnet up` starts a loopback node, creates an encrypted throwaway
wallet, mines 20 blocks and prints the wallet home, address, seed phrase once,
password and next steps. Coins are test coins only. Claim more with:

```sh
kostacon-devnet faucet <your-kst1-address>
```

Stop and clean up with `kostacon-devnet down`. The devnet uses loopback-only
RPC and a throwaway password; do not reuse its password or seed for anything
you care about.

## 3. GUI onboarding

Start the GUI with `kostacon` (or `kostacon gui`). The server binds to loopback
and opens your browser; pass `--no-open` to suppress the browser, `--home <dir>`
for a custom wallet directory, or `--node <url>` to point at an existing node.

On a fresh wallet directory:

1. **Welcome** - choose **Create a new wallet**, **Restore from seed**, or
   **Connect** to an existing node/testnet. The welcome banner checks whether a
   local node is reachable and offers **Start local devnet** or **Use existing /
   testnet node**.
2. **Create wallet** - enter a wallet name and password twice. The strength
   meter and inline hints warn about short or weak passwords; onboarding rejects
   weak passwords. Passwords are never logged or stored in plaintext.
3. **Seed explanation and confirmation** - read why the 24-word BIP39 seed is
   the only recovery method. Re-enter the wallet password, type `SHOW SEED` to
   reveal the words, write them down in order, then confirm you saved them. The
   seed is not printed automatically and is not recoverable from the password.
4. **Node connection** - start a local devnet from the banner or connect to an
   existing/testnet node. The node URL is configured in **Settings** (default
   `http://127.0.0.1:18081`); **Test connection** verifies reachability before
   saving.
5. **Address and faucet** - open **Receive** to see and copy your `kst1...`
   address (with QR). On a local devnet use **Claim test KST** to request 10
   test KST from the local faucet. The faucet is testnet-only and has no value.
6. **First transaction** - open **Send**, paste a recipient address, enter an
   amount, review fee/change and confirm. The dashboard shows a getting-started
   checklist until you have received coins and sent a transaction; History
   tracks pending and confirmed transactions.
7. **Done** - Explorer link (when configured), Receive and faucet remain
   available from the dashboard. A persistent banner reminds you this is
   unaudited testnet software.

### Settings

- **Node URL** and **Test connection** (`GET /api/node/test` through the GUI).
- **Theme**: dark or light.
- **Language**: English or Русский (all UI strings, including errors and "What
  to do?" hints, are translated).
- **Interface scale**: 100%, 125%, 150% or 200% for high-DPI/4K displays.
  Stored in the browser for the GUI origin; reset with **Reset UI preferences**.
- **Auto-lock**: idle seconds before the unlocked session locks (`0` disables).
- **Allow automatic updates**: opt-out for scheduled `kostacon update auto`
  (saved in `settings.json`). Manual update commands still work when off.
- **Change password**, **Backup wallet** (encrypted envelope) and **Export seed**
  (password + confirmation gate).

### Human-readable errors

Failed actions show a message plus a **What to do?** hint. For example a node
connection error suggests starting `kostacon-devnet up` or checking the node URL
in Settings, and an insufficient-funds error suggests claiming test KST from
the faucet. In the CLI/TUI the same error codes map to short actionable text.

## 4. TUI

```sh
kostacon tui --home ./wallet-data --node http://127.0.0.1:18081
```

With no wallets, onboarding starts in the terminal: create a wallet, enter a
password twice with the strength indicator, read the seed warning, reveal the
seed with `SHOW SEED` and re-enter the password, then type `SAVED` after writing
the 24 words down. The TUI intentionally does not show the seed a second time;
use CLI export or the GUI's password-gated export if needed. Navigation uses
arrow/Tab keys and `Enter`; `Esc` goes back or closes a dialog.

## 5. CLI

Use `--home <dir>` or `KOSTACON_HOME` (default `~/.kostacon`). The CLI reads
passwords from a hidden prompt, `KOSTACON_WALLET_PASSWORD`,
`--password-file` or `--password-stdin`; never pass a password on the command
line or reuse a real password.

```sh
export KOSTACON_HOME="$HOME/.kostacon"
kostacon cli create --name main
kostacon cli wallets
kostacon cli open --name main
kostacon cli balance
kostacon cli address
```

The CLI keeps an unlocked session for the current process; in script mode pass
`open --name main` before commands that need an unlocked wallet, or use the REPL
(`kostacon cli repl` / no subcommand) where the session stays open.

### Back up and export the seed

`create` generates the wallet and prints the address; the seed is not printed
automatically. Export it explicitly (asks for the password again and requires
the exact confirmation phrase):

```sh
kostacon cli export --out ./main.seed --confirm "SHOW SEED"
```

Store the file offline, verify the words, then delete it. To print to a private
terminal instead, omit `--out` (the seed will be in scrollback).

Create an encrypted wallet backup envelope (`.kbackup`, separate passphrase,
format version and checksum; prompts for the backup passphrase unless provided
through `KOSTACON_BACKUP_PASSWORD` or `--backup-password-file`):

```sh
kostacon cli backup --out ./main.kbackup --confirm BACKUP
kostacon cli import --name restored --backup-file ./main.kbackup
```

Restore from a seed phrase file:

```sh
kostacon cli import --name restored --mnemonic-file ./seed.txt
```

### Receive, send and history

```sh
kostacon cli address
kostacon cli address --new
kostacon cli send --to <kst1-address> --amount 1
kostacon cli history --limit 20
```

`send` verifies the address, checks available balance and fee, asks for
confirmation with `SEND` (or accepts `--yes` for automation), broadcasts via
the node RPC and prints the txid. Transactions are irreversible once mined.
Test coins have no value.

### Settings and contacts

```sh
kostacon cli settings --node http://127.0.0.1:18081 --theme dark --language en
kostacon cli contacts list
kostacon cli contacts add alice <kst1-address>
```

RPC authentication: if the node sets `KOSTACOND_RPC_TOKEN`, export the same
value as `KOSTACON_RPC_TOKEN` for the wallet process. Do not expose node RPC
publicly; see [docs/TESTNET.md](docs/TESTNET.md) and [SECURITY.md](SECURITY.md).

## 6. Running or connecting to a node

Start a node you control:

```sh
KOSTACOND_WALLET_PASSWORD='node-wallet-password-123!' \
  kostacond --datadir node-data --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
```

The wallet calls `getblockcount`, `getblock(height, 0)` and
`sendrawtransaction`. For local testnet-style operation use the compiled-in
preset:

```sh
kostacond --network testnet
```

This selects the testnet datadir and seed defaults
(`seed1/2/3.testnet.kostacon.org:18080`, DNS seed
`seed.testnet.kostacon.org:18080`; override with `KOSTACON_TESTNET_SEEDS`).
Those hostnames are reserved defaults, **not verified live services**. The
supported reference testnet is the local three-seed Docker rehearsal:

```sh
docker compose -f docker-compose.testnet.yml up -d
```

`--network mainnet` is rejected: v0.8.0 is testnet-only. Package-managed node
installs use the `kostacond.service` systemd unit on Linux (see
[packaging/linux/README.md](packaging/linux/README.md)); on macOS the
`KoStacon Node.app` bundle launches `kostacond --network testnet`.

## 7. Updates and verification

KoStacon has no telemetry and does not update silently in the background unless
you schedule `kostacon update auto` yourself. The update manifest is signed with
the pinned release key; the manifest is verified before any URL or checksum in
it is trusted.

```sh
kostacon update check
kostacon update apply --yes
kostacon verify ./kostacon-v0.8.0-x86_64-pc-windows-msvc.zip
```

`kostacon update apply` checks the manifest protocol (a protocol-changing
update is refused for manual migration), downloads each installed component,
verifies SHA-256 and size, runs `<binary> --version` on the staged file, keeps a
`.bak` of the old file, swaps atomically, and rolls every replaced file back if
any health check fails. Package-manager installs (deb/rpm/Homebrew/AppImage)
disable self-replacement so the package manager owns upgrades.

Opt out of automatic updates with `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1`
or the GUI **Allow automatic updates** setting. Verify downloads manually as
described in [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).

## 8. Security basics

- Treat testnet seeds and passwords as disposable; never reuse real credentials.
- Never share seed words, private keys, wallet passwords or RPC tokens; support
  will never ask for them.
- Back up the seed offline; the password cannot recover a lost seed.
- Prefer the official installers/packages and verify signatures/checksums.
- The GUI binds to loopback with a per-run token; do not expose the GUI or node
  RPC to the internet.
- Report security issues privately per [SECURITY.md](SECURITY.md).
