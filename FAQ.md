# KoStacon v0.7.0 - Frequently Asked Questions

KoStacon is **testnet only and unaudited**. v0.7.0 ships software for a public
testnet preset plus a local Docker rehearsal, but the compiled-in public
hostnames are reserved defaults and are not verified live services. There are
no tokens or token sale, no VM or smart contracts, no NFTs, no governance, no
telemetry and no auto-update. Coins have no real value. See
[SECURITY.md](SECURITY.md) and [docs/TESTNET.md](docs/TESTNET.md) before doing
anything beyond local testing.

## What changed in v0.7.0

v0.7.0 is the **Audit & Stabilization Release**, still testnet-only and
without an external audit. It fixes internal-review findings AUD-001..AUD-008
in mempool/RBF, RPC, P2P and SPV code with regression tests; adds the
`kostacon-audit` honesty gate and [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md),
[docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md) (0 proven, 4 Kani
harnesses not run) and [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md);
and ships `--network testnet`, `kostacon-faucet`, `kostacon-explorer`,
`kostacon-testnet-health` and a Docker rehearsal. It adds no new chain
features and keeps RPC API v4 (v3 accepted), storage schema v4, wire formats
v3 and wallet file v3. The v0.6.0 features (rings 8..=32, calibrated decoys,
watch-only, RBF, batch verification) are carried forward. See
[README.md](README.md) and [CHANGELOG.md](CHANGELOG.md); v0.6.x datadirs need
no migration (v0.5.x schema v3 -> v4 follows [docs/MIGRATION.md](docs/MIGRATION.md)).

## Getting started

### Do I need to build from source?

No. Download a prebuilt archive or run the installer (see
[QUICKSTART.md](QUICKSTART.md)). Rust is only needed if you want to build
yourself or contribute.

### Which platforms have prebuilt binaries?

Linux x86_64 (glibc and musl), macOS Intel (`x86_64-apple-darwin`), macOS
Apple Silicon (`aarch64-apple-darwin`) and Windows x86_64. Each archive contains
`kostacond`, `kostacon-node`, `kostacon-wallet-cli`, `kostacon-wallet-tui`,
`kostacon-wallet-gui`, `kostacon-devnet`, `kostacon-doctor`,
`kostacon-faucet`, `kostacon-explorer` and `kostacon-testnet-health`.

### How do I verify a download?

Every release publishes `SHA256SUMS`. The install scripts download both the
archive and `SHA256SUMS`, and refuse to install if the digest does not match.
To verify manually:

```sh
sha256sum -c SHA256SUMS --ignore-missing --strict
# macOS: shasum -a 256 -c SHA256SUMS
# Windows PowerShell: (Get-FileHash -Algorithm SHA256 archive.zip).Hash
```

Release signing is optional and not enabled by default in v0.7.0; if no
detached signature is published, HTTPS and the checksum are the available
integrity check.

### The installer does not add `kostacon-devnet` to my PATH

Open a new terminal after installing. On Linux/macOS the default install
directory is `~/.local/bin`, which some shells do not include by default; run
`export PATH="$HOME/.local/bin:$PATH"` or add that line to your shell profile.
You can also pass `--bin-dir <dir>` to `install.sh`. On Windows the default is
`%LOCALAPPDATA%\KoStacon\bin`; sign out/in or open a new terminal.

### How do I start a local test network?

```sh
kostacon-devnet up
```

It starts a loopback node, creates a throwaway encrypted wallet, mines 20
blocks and prints the wallet home, address, seed phrase (once), password and
next steps. Use `kostacon-devnet status`, `kostacon-devnet faucet <address>`
and `kostacon-devnet down`. See [QUICKSTART.md](QUICKSTART.md).

### Can I connect to a public testnet or another node?

v0.7.0 has a `--network testnet` preset with compiled-in seed defaults
(`seed1/2/3.testnet.kostacon.org:18080`, DNS seed
`seed.testnet.kostacon.org:18080`; override with `KOSTACON_TESTNET_SEEDS`).
**Those hostnames are reserved defaults, not verified live services**; the
supported reference testnet is the local three-seed Docker rehearsal in
[docs/TESTNET.md](docs/TESTNET.md). You can also connect to any node you run
or trust by setting its URL in **Settings** / `--node <URL>` and
`--network local` or the default local mode. If that node sets
`KOSTACOND_RPC_TOKEN`, provide the same token through `KOSTACON_RPC_TOKEN` or
`--rpc-token`. `--network mainnet` is rejected: v0.7.0 is testnet-only.

## Errors and troubleshooting

### "The KoStacon node is not running or cannot be reached."

The wallet could not open a connection to its configured RPC URL (default
`http://127.0.0.1:18081`). Fixes:

1. Run `kostacon-doctor` to see exactly what is reachable.
2. Start a local devnet with `kostacon-devnet up`, or start `kostacond`
   yourself and confirm `--rpc` matches the wallet's node URL.
3. If you are using `--node <URL>` in a terminal, make sure it is passed to
   the same command; the saved URL lives in Settings.

### "The node rejected the RPC token."

The node has `KOSTACOND_RPC_TOKEN` set, but the wallet sent no token or a
different one. Set `KOSTACON_RPC_TOKEN` to the same value (or pass
`--rpc-token`). Avoid putting tokens on the command line in shared shell
history; environment variables or the GUI launch environment are better.
Devnet nodes started by `kostacon-devnet up` do not require a token.

### "Incorrect wallet password."

Passwords are case-sensitive and are not stored anywhere. Check Caps Lock and
keyboard layout. If you forgot the password, you cannot decrypt the wallet
file; restore the wallet from your seed phrase or an encrypted `.kbackup`
(import creates a new wallet name). The devnet uses the public throwaway
password printed by `kostacon-devnet up`.

### "That address is not valid."

KoStacon addresses start with `kst1` (main address) or `ksub1` (subaddress) and
contain a checksum. Copy the full address again or scan the QR code; a single
missing character or line break makes it invalid. Never edit an address by
hand. Payment URIs must use `kostacon:<address>?amount=<KST>&token=kst`.

### "Not enough spendable coins."

Every wallet output, including received payments and coins from the devnet
faucet, unlocks after **10 confirmations**. The block reward from local mining
also needs 10 blocks to mature. On a devnet, run
`kostacon-devnet faucet <your-address>`; it sends 10 test KST and mines 10
confirmation blocks so the funds are immediately spendable. Then sync the
wallet. On a normal node, wait for 10 blocks after receiving.

### `kostacon-devnet up` says another node is already answering

Something is already listening on `127.0.0.1:18081` (or the `--rpc` port).
Stop the other node, run `kostacon-devnet down` if it was a previous devnet, or
choose other ports:

```sh
kostacon-devnet up --listen 127.0.0.1:18082 --rpc 127.0.0.1:18083
```

Then point the wallet at `http://127.0.0.1:18083` (Settings or `--node`).

### I forgot the devnet seed phrase

The seed is shown once by the first `kostacon-devnet up` and is never saved by
the devnet tooling (the encrypted wallet is in `<devnet-dir>/wallet`). The
devnet is disposable: run `kostacon-devnet down --yes` and `kostacon-devnet up`
to create a fresh one. Do not use the devnet for anything you want to keep.

### `kostacon-devnet down` asks for confirmation

That is intentional; it stops the node and deletes the devnet directory. Use
`y`/`yes` interactively, or `--yes` in scripts. `--keep-data` stops the node but
keeps the files. It refuses to delete a directory that has no `devnet.json`
marker.

### My transaction is stuck or history looks wrong

Sync the wallet (dashboard **Sync**, TUI sync key, or run `balance`/`history`
in the CLI). A transaction stays pending until a block includes it. On a
single-node devnet there is no automatic miner; run
`kostacon-devnet faucet <devnet-address>` to mine 10 blocks. If the node was
restarted, `kostacon-doctor` shows whether it is reachable and whether the
wallet's saved node URL differs.

### `kostacon-doctor` exits with code 1

Exit code 1 means at least one check is `FAIL` (for example the node is
unreachable or protocol/RPC versions do not match). Read the `Recommendations`
section at the bottom and fix the listed item. `WARN` checks (such as 0 peers
on a local devnet) still exit 0.

## Wallets, backups and security

### Where are my wallet files?

Under `$KOSTACON_HOME` (default `~/.kostacon`), or `--home <dir>`. Each wallet
lives in `wallets/<name>/` with an Argon2id + AES-256-GCM encrypted
`wallet.v3.json`, public `meta.json` and `contacts.json`. See
[SECURITY.md](SECURITY.md).

### How do I back up a wallet?

Use **Backup** in the GUI/TUI or `kostacon-wallet-cli backup` to create an
encrypted, checksummed `.kbackup` with its own passphrase. Also write down the
seed phrase on paper. The backup passphrase is independent of the wallet
password and is never stored. Test a restore into a new wallet name in a
throwaway directory before relying on it.

### Does the GUI send my seed or password anywhere?

No. The GUI server binds `127.0.0.1` only, requires a random per-request token
for `/api/*`, validates Host/Origin, serves only embedded assets and has no
telemetry or external requests. Passwords and seeds are kept in memory, not in
browser storage, URLs, cookies or logs. A compromised machine or browser
extension can still observe an unlocked session; see [SECURITY.md](SECURITY.md).

### Is `Devnet-test-pass!2026` safe?

It is intentionally public and only for throwaway local devnet wallets. Never
use it (or a devnet seed) for a wallet holding anything of value. The devnet
RPC is unauthenticated on loopback so wallets work without configuration; do
not expose it beyond loopback.

## Docker, builds and development

### How do I run the Docker devnet?

```sh
docker compose up -d
docker compose exec faucet kostacon-devnet --dir /devnet/devnet faucet <kst1-address>
docker compose down -v
```

The local compose file builds `kostacon/kostacon-node:0.7.0` and
`kostacon/kostacon-wallet:0.7.0` from `docker/Dockerfile.node` and
`docker/Dockerfile.wallet`. Node ports are published on `127.0.0.1` only. The
wallet container includes the CLI, TUI, GUI, devnet and doctor binaries; run
them with `docker compose exec wallet ...`. For the v0.7.0 three-seed testnet
rehearsal (nodes + faucet + explorer), use
`docker compose -f docker-compose.testnet.yml up -d --build`; see
[docs/TESTNET.md](docs/TESTNET.md).

### Why doesn't the installer support ARM Linux or 32-bit systems?

v0.7.0 publishes prebuilt binaries for the platforms listed above. On other
platforms build from source with a stable Rust toolchain.

### Did the protocol or wallet format change in v0.7.0?

No wire, RPC API or schema format changed in v0.7.0. `PROTOCOL_VERSION` is
`0.7.0` (human-readable identity only); transactions/blocks remain v3, P2P
wire remains 3, RPC API remains v4 (v3 requests accepted), storage schema
remains `"4"` and wallet files remain v3, so v0.6.x datadirs and wallets open
unchanged. The v0.7.0 changes are security/stability fixes (mempool/RBF,
RPC/P2P/SPV), audit/freeze process, testnet services and gates; see
[docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md). If upgrading from v0.5.x
(schema v3 -> v4), back up the datadir first and run
`kostacond --migrate-storage`; there is no down migration. Ring sizes
(8..=32), calibrated decoys, watch-only, RBF and batch verification are
unchanged from v0.6.0. See [docs/MIGRATION.md](docs/MIGRATION.md) and
[docs/SPEC.md](docs/SPEC.md).

### Does KoStacon auto-update or collect telemetry?

No. There is no update service, analytics or telemetry. Check the releases
page manually if you want a newer version.

### What is a faucet/explorer in v0.7.0?

Separate operator binaries, not part of the wallet: `kostacon-faucet` must
talk to a privately reachable node RPC and never holds keys; `kostacon-explorer`
is read-only and only calls chain-public RPCs (no wallet/balance RPCs); both
are exercised in `docker-compose.testnet.yml`. They are testnet services with
no real value and no hosted public guarantee. See
[docs/TESTNET.md](docs/TESTNET.md) and [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md).
