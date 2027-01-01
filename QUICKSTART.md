# KoStacon v0.7.0 - Quick Start (5 minutes)

This walkthrough takes you from a fresh install to a funded test wallet, one
test transaction and a clean shutdown. Everything runs locally against a
throwaway devnet; **KoStacon is TESTNET ONLY, has no external audit, and coins
have no real value**. v0.7.0 is the Audit & Stabilization Release: it fixes
internal-review findings, freezes the protocol for v0.7.x and ships the
public-testnet software (`--network testnet`, faucet, explorer, health probe
and Docker rehearsal). Wallets use ring sizes 8..=32 (default 16) and
wallet-side calibrated decoy selection carried from v0.6.0; see
[SECURITY.md](SECURITY.md), [docs/TESTNET.md](docs/TESTNET.md),
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md) and
[docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md).

## 1. Install (about 30 seconds)

### Linux / macOS

```sh
curl -fsSL https://raw.githubusercontent.com/mikky1sCp/KoStacon/main/install.sh | sh
```

The script detects your OS/architecture (Linux x86_64 glibc or musl, macOS
Intel or Apple Silicon), verifies the archive against `SHA256SUMS`, installs
the binaries into `~/.local/bin`, adds that directory to your shell profile if
needed, and prints the next step.

If `~/.local/bin` is not in your current shell yet, either open a new terminal
or run:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

### Windows

Download the release zip or run from the repository:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

`install.bat` does the same thing from an extracted archive. The installer
places the binaries in `%LOCALAPPDATA%\KoStacon\bin`, checks SHA-256, updates
your user PATH, and needs no administrator rights. Open a new terminal so PATH
is refreshed.

### Check the install

```sh
kostacond --version
kostacon-wallet-gui --version
kostacon-devnet --version
kostacon-doctor --version
```

All should print `0.7.0`. If a binary is missing, see [FAQ.md](FAQ.md). Release
archives also include `kostacon-faucet`, `kostacon-explorer` and
`kostacon-testnet-health`; check them with `--version` as well. To upgrade an
existing v0.5.x node datadir (schema v3 -> v4), follow
[docs/MIGRATION.md](docs/MIGRATION.md) (back up first; the migration is
explicit and one-way). A v0.6.x datadir needs no migration.

## 2. Start a local devnet (about 20 seconds)

```sh
kostacon-devnet up
```

This starts one `kostacond` node on loopback (P2P `127.0.0.1:18080`, RPC
`127.0.0.1:18081`), creates a throwaway encrypted devnet wallet, mines 20
blocks to it, and prints something like:

```text
KoStacon local devnet is running (testnet only, coins have no value).

  Node RPC:      http://127.0.0.1:18081
  Devnet dir:    /home/you/.kostacon/devnet
  Chain height:  20
  Wallet:        devnet (home: /home/you/.kostacon/devnet/wallet)
  Address:       kst1...
  Balance:       20.00000000 KST available (20.00000000 KST total)
  Wallet password: Devnet-test-pass!2026 (also in /home/you/.kostacon/devnet/password.txt)
  Seed phrase:   word1 word2 ... word24
                 Test-only seed: never use it for anything of value.
```

Copy the printed **wallet home** path, the **address** and the **seed phrase**
for the next steps. The seed is shown only on the first `up` and is never
written by the devnet tooling; the password is a public throwaway value. Do
not reuse that password for a real wallet.

Check the node whenever you want:

```sh
kostacon-devnet status
```

## 3. Open the GUI (about 1 minute)

```sh
# Use the exact wallet home printed by `kostacon-devnet up`
kostacon-wallet-gui --home ~/.kostacon/devnet/wallet
```

On Windows use the path printed by `up`, for example:
`kostacon-wallet-gui --home "$env:USERPROFILE\.kostacon\devnet\wallet"`.

The binary prints a `http://127.0.0.1:<port>/` URL and opens your browser. The
server is loopback-only and uses a random per-process session token; no data
leaves your machine.

![GUI onboarding](docs/screenshots/gui-onboarding.png)

If you open the GUI with a fresh `--home` that has no wallets and no running
node, the onboarding screen detects that the node is unreachable and shows a
**Start local devnet** button. It starts the node and, after you create or
restore a wallet, sends 10 test KST from the devnet faucet to your first
address automatically.

For the devnet home created above, unlock the `devnet` wallet with the printed
password (`Devnet-test-pass!2026`). You should see the devnet balance on the
dashboard after the first sync.

![GUI dashboard](docs/screenshots/gui-dashboard.png)

## 4. Get test coins (about 30 seconds)

With the devnet running, send test KST from the faucet to any address you
control:

```sh
kostacon-devnet faucet <your-kst1-address>
```

The faucet sends 10 test KST from the devnet wallet and mines 10 confirmation
blocks (all wallet outputs unlock after 10 blocks), so the coins are
immediately spendable. Output looks like:

```text
Faucet sent 10.00000000 KST (test coins, no value)
  To:      kst1...
  Txid:    ...
  Block:   40
  Faucet balance: ... KST available
The transaction is confirmed and 10 blocks were mined so the coins are immediately spendable.
```

In the GUI, click **Sync** on the dashboard (or wait for the next automatic
sync) to see the new balance. The receive screen shows your address and a
locally generated QR code:

![GUI receive](docs/screenshots/gui-receive.png)

### CLI and TUI alternatives

The same devnet wallet works in the terminal interfaces. The devnet home is
the directory printed by `up`, and the password is in `password.txt`:

```sh
# CLI: balance and address
kostacon-wallet-cli --home ~/.kostacon/devnet/wallet \
  --password-file ~/.kostacon/devnet/password.txt balance
kostacon-wallet-cli --home ~/.kostacon/devnet/wallet \
  --password-file ~/.kostacon/devnet/password.txt address

# TUI
kostacon-wallet-tui --home ~/.kostacon/devnet/wallet
```

![TUI demo](docs/demo/tui-demo.gif)

In the TUI, unlock the wallet, use the dashboard to sync, and press `?` for
keyboard help. If you start the TUI with a fresh home and no node, onboarding
lets you press `d` to toggle **start a local devnet** before creating the
wallet.

## 5. Send a test transaction (about 1 minute)

1. In the GUI open **Receive**, click **New address**, and copy the fresh
   `ksub1...` subaddress.
2. Open **Send**, paste the address, enter `1` KST, and review the fee and
   total.
3. Type `SEND` when prompted and confirm. The wallet signs locally and
   broadcasts the raw transaction to the devnet node.
4. Confirm it by triggering a block. A faucet call mines 10 confirmation
   blocks; send the test coins back to the devnet wallet's own address (shown
   as `Address:` by `kostacon-devnet status`) so your balance is unchanged:

   ```sh
   kostacon-devnet faucet <devnet-address-from-status>
   ```

5. Return to the dashboard and click **Sync**. The self-transfer is confirmed
   and history shows the transaction.

![GUI send](docs/screenshots/gui-send.png)

CLI equivalent for the send step (after copying the new subaddress):

```sh
kostacon-wallet-cli --home ~/.kostacon/devnet/wallet \
  --password-file ~/.kostacon/devnet/password.txt \
  send --to <ksub1-address> --amount 1 --yes
```

`--yes` skips the interactive `SEND` confirmation; never use it blindly.

## 6. Run diagnostics (about 15 seconds)

```sh
kostacon-doctor
```

Example healthy output while the devnet is running:

```text
KoStacon doctor v0.7.0 (TESTNET ONLY)
Node: http://127.0.0.1:18081
[OK]   Node reachable     getinfo answered (height 40, 0 peers)
[OK]   Version            node 0.7.0, wallet tools 0.7.0; protocol 0.7.0 (expected 0.7.0), RPC API v4
[OK]   RPC API            api_version=4, protocol_version=0.7.0
[OK]   Chain height       height 40, mempool 0 transaction(s)
[WARN] Peers              0 connected peer(s)
[OK]   Wallet             1 wallet(s) in ~/.kostacon/devnet/wallet; default: devnet; saved node URL: http://127.0.0.1:18081
[OK]   Local devnet       state in ~/.kostacon/devnet: ...
Overall: WARN (exit 0)
```

`0 peers` is normal for a single-node local devnet. `kostacon-doctor --json`
prints the same report as JSON. A failed check exits with code 1 and lists a
recommendation.

If the node is stopped, the report says so and recommends `kostacon-devnet up`
or starting `kostacond`. Most wallet errors also include a "What to do" hint
(for example "Run 'kostacon-devnet up' ..." on connection refused).

## 7. Stop and clean up (about 10 seconds)

Close the GUI/TUI window, then:

```sh
kostacon-devnet down
```

Type `y` to confirm, or use `kostacon-devnet down --yes` in scripts. This stops
the devnet node and deletes the devnet directory (`node/`, `wallet/`, state,
log and password file). Use `--keep-data` to stop the node but keep the files.
Nothing outside the devnet directory is touched.

## What next?

* Read [USER_GUIDE.md](USER_GUIDE.md) for backup/restore, subaddresses,
  contacts, auto-lock, settings and the CLI/TUI/GUI reference.
* Read [FAQ.md](FAQ.md) for common questions and error fixes.
* Read [SECURITY.md](SECURITY.md) before using KoStacon with anything you care
  about (and remember: testnet coins have no real value). The v0.6.0 features
  carried into v0.7.0 (rings as small as 8, calibrated decoys, RBF, watch-only
  RPCs, peer scoring, opt-in cover traffic) and the v0.7.0 hardening limits are
  listed there.
* To use the public testnet preset instead of a local devnet, start a node
  with `KOSTACOND_WALLET_PASSWORD=... kostacond --network testnet` and point
  the wallet at `http://127.0.0.1:18081`. The compiled-in seed hostnames are
  reserved defaults and are not verified live; see [docs/TESTNET.md](docs/TESTNET.md)
  for the Docker three-seed rehearsal, faucet, explorer and health probe.
* v0.7.0 is unaudited testnet-only software: no external audit or
  machine-checked proof has been completed. See
  [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md),
  [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md) and
  [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md).
* To connect to an existing node instead of the devnet, set the node URL in
  **Settings** or pass `--node <URL>`; if the node requires a bearer token, set
  `KOSTACON_RPC_TOKEN`.
* To watch addresses without a spend key, use the node's watch-only RPCs
  (`createwatchwallet`, `watchonlyaddaddress`, `watchonlyoutputs`,
  `watchonlybalance`); `watchonlysend` always refuses. A watch-only balance is
  gross because spent status is unknown. See [docs/RPC.md](docs/RPC.md).
* Latest recorded (v0.6.0, carried forward unchanged) measurements are in
  [docs/BENCHMARKS.md](docs/BENCHMARKS.md), privacy evidence in
  [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md), and the audit-readiness
  package in [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) (no external audit
  has been performed).
