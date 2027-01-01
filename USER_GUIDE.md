# KoStacon Wallet — User Guide (v0.7.0)

This guide walks through real wallet workflows in the CLI, TUI and GUI. All
three use the same `kostacon-wallet-core` engine, so balances, addresses,
history, contacts and backups are interchangeable between them.

> **Testnet only.** Do not use v0.7.0 for real funds. The release has no external
> audit. The UI stack is documented in [README.md](README.md): the TUI is a
> console/ANSI application and the GUI is a local-only web app served on
> loopback. See [SECURITY.md](SECURITY.md) before creating a wallet you care
> about (even on testnet).

## What changed in v0.7.0

v0.7.0 is the **Audit & Stabilization Release** (testnet only, no external
audit). Wallet and chain formats do not change: wallet file v3, transaction
v3 and storage schema v4 open unchanged from v0.6.0. v0.7.0 fixes internal
mempool/RPC/P2P/SPV findings, freezes the protocol for v0.7.x, adds the
audit/report/freeze/bug-bounty documents and ships the public-testnet software
(`--network testnet`, faucet, explorer, health probe, Docker rehearsal). See
[README.md](README.md), [CHANGELOG.md](CHANGELOG.md),
[docs/TESTNET.md](docs/TESTNET.md) and [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).
Upgrading from v0.5.x (schema v3 -> v4)? Follow
[docs/MIGRATION.md](docs/MIGRATION.md).

## 1. Before you start

The fastest path for a first run is the local test network: install the
prebuilt binaries with [QUICKSTART.md](QUICKSTART.md), run
`kostacon-devnet up`, and point the wallet at the printed devnet home. The
manual setup below is for connecting to your own node or building from source.

1. Install a stable Rust toolchain and build the binaries from the repository
   (see [README.md](README.md)):
   `kostacond`, `kostacon-wallet-cli`, `kostacon-wallet-tui`,
   `kostacon-wallet-gui`, `kostacon-devnet`, `kostacon-doctor`.
2. Start a node, or connect the wallet to a node you trust:

   ```powershell
   $env:KOSTACOND_WALLET_PASSWORD = "node-wallet-password-123!"
   cargo run --offline --locked -p kostacon-node --bin kostacond -- `
       --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
   ```

   The wallet uses RPC `getblockcount`, `getblock(height, 0)` and
   `sendrawtransaction`. A bearer token is optional: if you set
   `KOSTACOND_RPC_TOKEN` on the node, set the same value in `KOSTACON_RPC_TOKEN`
   for the wallet process. The examples below assume no token for brevity.
3. Choose a wallet data directory. Use `--home <dir>` per command or set
   `KOSTACON_HOME`; otherwise `~/.kostacon` is used. Keep it local and private.
4. Never pass a wallet password as a command-line argument. The CLI reads it
   from a hidden prompt, `KOSTACON_WALLET_PASSWORD`, `--password-file` or
   `--password-stdin`.

For the examples, `target\release\kostacon-wallet-cli.exe` is abbreviated as
`wallet` and `$home = ".\wallet-data"`. On Unix use `./target/release/...`
without `.exe` and substitute shell syntax.

## 2. Create a wallet and back up the seed phrase

### CLI (non-interactive)

```powershell
$env:KOSTACON_WALLET_PASSWORD = "my-wallet-passphrase-123!"
wallet --home $home create --name main
```

This generates a fresh 24-word BIP39 seed, allocates the main `kst1...`
address, encrypts the wallet with Argon2id + AES-256-GCM (wallet file v3) and
writes public metadata. **The seed is not printed automatically.** The output
tells you to export it explicitly:

```powershell
wallet --home $home export --out .\main.seed --confirm "SHOW SEED"
```

`export` asks for the wallet password again (the CLI re-verifies it) and requires
the exact phrase `SHOW SEED` in addition to any confirmation prompt. The file is
written with mode 0600 on Unix and the command refuses to overwrite an existing
path. Write the words on paper in order, verify them, then delete the temporary
file. To print to the terminal instead, omit `--out`; the phrase will then be in
your scrollback, so use that option only on a trusted, private screen.

The interactive alternative is the first-run onboarding: run `wallet --home
$home` (REPL) with no wallets. It explains the seed, asks for a password (typed
twice), shows a strength meter, asks you to type `SHOW SEED` to reveal the
24 words, and requires the "I have written down ..." acknowledgement. The REPL
also supports Tab completion for command names; `quit`/`exit` leaves and locks
the session.

### TUI

Run `kostacon-wallet-tui --home .\wallet-data --node http://127.0.0.1:18081`.
With no wallets, onboarding starts:

1. Choose **Create a new wallet**.
2. Enter a name and a password twice. The strength indicator and warnings use
   the shared policy (minimum 8 characters; the onboarding policy rejects weak
   passwords).
3. Read the seed warning. The phrase is not visible yet.
4. Choose to reveal it and type `SHOW SEED`; re-enter the wallet password when
   prompted. Write down all 24 words.
5. Type `SAVED` (the confirmation phrase shown on screen) to continue. Escape or
   Enter alone cannot bypass this gate. The TUI deliberately does not provide a
   second seed-reveal screen; use the CLI export or restore from your paper
   backup if you need another copy. (The GUI has a password-gated seed export
   in Settings.)

### GUI

Start `kostacon-wallet-gui --home .\wallet-data --node http://127.0.0.1:18081`.
The URL printed is loopback-only; the browser opens automatically unless you
pass `--no-open`. On first launch:

1. On the onboarding welcome choose **Create a new wallet**.
2. Enter a wallet name and password. The meter shows password strength; repeat
   the password and submit. Validation errors appear inline next to the field.
3. The seed backup screen explains that the phrase is the only way to recover
   the wallet. Confirm your password and type `SHOW SEED` to reveal the 24 words.
4. Copy (an explicit button with a clipboard warning) or write the phrase down.
   Tick/click **I saved the seed phrase on paper** and continue. The dashboard
   does not open until this acknowledgement is recorded. The phrase is never
   stored in browser storage or URLs and is cleared from page memory when you
   leave onboarding/lock.

Do not postpone the backup. A wallet without a verified seed/backup is one lost
laptop away from being unrecoverable.

## 3. Receive testnet coins

### CLI

```powershell
# Current receiving address, or create a fresh subaddress first
wallet --home $home address
wallet --home $home --json subaddress new

# On a local testnet node, mine 20 blocks to your address (testnet helper)
$addr = "kst1..."   # paste your address, or pipe the JSON field
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"generateblocks\",\"params\":[20,\"$addr\"]}"

# Scan the chain locally and show balances
wallet --home $home balance --node http://127.0.0.1:18081
```

The wallet fetches blocks, scans them with your keys locally and reports four
buckets: **total** (unspent), **available** (spendable at the next height),
**immature** (still locked) and **spent**. In v0.7.0 every output, coinbase or
regular, is locked for `COINBASE_MATURITY = 10` blocks, matching consensus. If
you mine 20 blocks in the single call above, some early coinbases are already
mature at the next height; `available` may be non-zero immediately. If you mine
one block at a time, wait at least 10 further blocks before spending the newest
outputs. `history --filter coinbase` shows each subsidy.

On a shared testnet, ask the sender for a payment using your address, or paste
your `kostacon:` URI (see next section) into their Send screen.

### TUI

Press `3` or navigate to **Receive**. The screen shows the current address, the
payment URI and a scannable QR rendered with ANSI half-blocks. Keys: `n` creates
a fresh subaddress and makes it current; `z` toggles the ANSI/plain ASCII QR
renderer (use ASCII if colours are disabled or the terminal does not render
blocks); `a` or `Enter` lets you add an optional amount to the QR/URI. Widen or
heighten the terminal if the QR cannot fit; the app never crops a QR silently.

### GUI

Open **Receive** in the sidebar. It shows:

* the current address (the latest allocated subaddress is marked current);
* a QR drawn on a local canvas from the `kostacon:` URI, with the four-module
  quiet zone;
* the URI in a selectable field;
* an optional amount field to produce a payment-request URI with `amount=`;
* **Copy address** (shows the clipboard warning modal), and **New subaddress**.

Copy/paste the address or show the QR to the payer. The QR is generated locally
by the Rust server; no external QR service is contacted. Scanning the QR with
your phone is only a convenience for reading the text — KoStacon v0.7.0 has no
mobile wallet.

### Payment URI format

```text
kostacon:<address>?amount=<KST>&token=kst&label=<name>&message=<text>
```

* `address`: checksum-valid `kst1...` or `ksub1...`.
* `amount`: KST decimal, up to 8 places, greater than zero, e.g. `1.25`.
* `token`: only native `kst` in v0.7.0. Tokens are not implemented; any other
  asset is rejected.
* `label`/`message`: optional UTF-8 text, percent-encoded, limits 100/500
  characters. Control characters, unknown parameters and duplicate keys are
  rejected.

CLI `send --uri "<uri>"` fills the recipient and amount (and detects conflicts
with explicit `--to`/`--amount`). TUI Send has a URI field/helper. GUI Send has
a payment-URI field with an **Apply** action. The wallet never includes a seed
or private key in a URI.

## 4. Send KST

Transactions are built and signed **locally** by the `kostacon-wallet` builder
(CLSAG ring 8–32 with a default of 16, Bulletproofs, wallet-driven calibrated
gamma decoys, stealth outputs, fee range proof). The node receives only the signed
transaction via `sendrawtransaction`. The send form validates:

* recipient checksum and address format;
* amount > 0, at most 8 decimal places, and at least the wallet **dust limit**
  of 0.01 KST (a UX policy, not a consensus rule);
* fee at least 0.01 KST (the base fee; empty field = default);
* amount + fee ≤ **available** balance.

After mining, sync again to see the change output and updated history. A
transaction in the mempool is not yet reflected in the balance; the CLI prints a
clear note about this.

### CLI

```powershell
# Review + SEND confirmation. Without --yes an interactive terminal is required.
wallet --home $home send --to "ksub1..." --amount 5 --node http://127.0.0.1:18081

# Scripted confirmation (only use after verifying the review output yourself)
wallet --home $home send --to "ksub1..." --amount 5 --fee 0.01 `
    --node http://127.0.0.1:18081 --yes

# Include the transaction in a block, then resync
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"generateblocks","params":[1]}'
wallet --home $home balance --node http://127.0.0.1:18081
wallet --home $home history --node http://127.0.0.1:18081
```

The CLI prints a review table (recipient, amount, fee, total, available) before
asking for `SEND`; in non-interactive mode the command fails unless `--yes` is
present. `--json` returns the receipt `{txid, recipient, amount_atomic,
fee_atomic, built_at_height, status}`. Recipient/amount/fee errors are reported
before any signature or broadcast. A failed node connection or rejected
transaction does not create a pending wallet entry.

### TUI

1. Go to **Send** (`2` or Tab). Fill recipient, amount and optional fee. You can
   paste/enter a payment URI using the URI helper, or pick a saved contact with
   `c`.
2. Submit (`Enter`/`e`). Validation errors are shown inline and focus stays on
   the offending field.
3. The review stage repeats recipient, amount, fee and total and warns that the
   transaction is irreversible.
4. Type `SEND` and confirm. The receipt page shows the txid and marks the send as
   submitted; pressing `r` refreshes/syncs. The Send screen never broadcasts on a
   bare Enter press from the form.

### GUI

1. Open **Send** in the sidebar. The available balance is shown at the top.
2. Paste a `kostacon:` URI and click **Apply URI** (optional), or paste the
   recipient address. Choose a contact from the quick list if you have one.
3. Enter the amount in KST and optionally a fee. Inline validation comes from the
   same wallet-core rules. The form shows dust/insufficient/invalid-address
   errors per field.
4. Click **Review and send**, check the confirmation summary (recipient, amount,
   fee, total), then type `SEND` and confirm. The success panel shows the txid.
5. Use Dashboard **Refresh** / History to sync after the transaction is mined.

Never approve a transaction solely because a UI asked you to; confirm the full
recipient and amount out of band for anything you care about.

## 5. History, subaddresses and contacts

**History.** CLI:
`wallet --home $home history --node ... [--filter all|received|coinbase|spent] [--limit N] [--csv|--json]`.
Records are newest first (height, then output index). A record is `confirmed`,
`immature` or `spent`; `spent` is derived from on-chain key images, so history is
reconstructed correctly after a seed restore. `--csv` columns:
`txid,output_index,address_index,kind,amount_atomic,amount_kst,height,unlock_height,spent,key_image`.
TUI History (`4`) shows the same records; `f` cycles filters. GUI History has
filter buttons, status chips, empty states and CSV/JSON export downloads.

**Subaddresses.** Index 0 is the main `kst1...` address; each allocated index
> 0 is a deterministic `ksub1...` subaddress from the same seed. Create fresh
ones with `subaddress new` (CLI), `n` on Receive/Subaddresses (TUI) or **New
subaddress** (GUI). The latest allocated address is the current receiving
address. The address book lists all of them with index/type/current markers.

**Contacts.** Contacts are per-wallet, stored in `contacts.json`, and are
available while the wallet is locked. Addresses pass the same checksum
validation; duplicate addresses are rejected. CLI:

```powershell
wallet --home $home contacts add Alice "kst1..." --note "rent"
wallet --home $home contacts list
wallet --home $home contacts edit 1 --name "Alice B." --note "updated"
wallet --home $home contacts remove 1
wallet --home $home contacts export --out .\contacts.json
wallet --home $home contacts import .\contacts.json          # merge; duplicates skipped
wallet --home $home contacts import .\contacts.json --replace # replace the whole book
```

TUI Contacts (`6`): `a` add, `e` edit, `d` remove (with confirmation), `i`
import JSON (merge), `x` export view. GUI Contacts: add/edit/remove, import via
JSON textarea with merge/replace, export JSON. A contact note is public metadata
— never store a seed, password, backup passphrase or other secret in it.

## 6. Backup and restore

There are two backups for different purposes:

| Backup | What it is | Restore with |
|--------|------------|--------------|
| **Seed phrase** (paper) | 12–24 BIP39 words (+ optional passphrase) | Import from seed in any interface |
| **Encrypted `.kbackup`** | checksummed JSON envelope containing the v3 encrypted wallet; own passphrase | Import backup |

The seed phrase is the ultimate backup: it restores the keys even if every file
is lost. The `.kbackup` is convenient and safer to store than a plaintext seed
if its passphrase is strong and stored separately.

### Encrypted backup — CLI

```powershell
# A separate backup passphrase is used (KOSTACON_BACKUP_PASSWORD or prompt/file).
$env:KOSTACON_BACKUP_PASSWORD = "separate-backup-passphrase-99!"
wallet --home $home backup --out .\main.kbackup --yes

# Restore (format version, checksum, cipher/KDF and password are verified first)
wallet --home $home import --name from-backup --backup-file .\main.kbackup
wallet --home $home balance --node http://127.0.0.1:18081
```

`backup` asks for a `BACKUP` confirmation (or `--yes` in scripts). It refuses to
overwrite an existing file. The backup passphrase is independent of the wallet
password; importing with `import --name <new>` uses the normal password source
as the new wallet-file password. The backup passphrase is not adopted as the
wallet password. Wrong password, checksum mismatch, unsupported version/format,
or a legacy bare `exportwallet` envelope are rejected **before** an existing
wallet is replaced.

TUI Settings has no separate backup screen in v0.7.0; create `.kbackup` with the
CLI or GUI. GUI Settings → **Backup**: enter a backup passphrase twice, export
the encrypted backup as a download. GUI Settings → **Export seed phrase**
requires your password and `SHOW SEED`; it is for paper backup/migration only.
Import backup is available from the GUI lock/onboarding screen.

### Seed restore

```powershell
# Save the 24 words in a private file (mode 0600) for the import command.
wallet --home $home import --name restored --mnemonic-file .\main.seed `
    --start-height 0 --address-gap 20
wallet --home $home balance --node http://127.0.0.1:18081 --json
```

* `--start-height 0` scans from genesis (full scan); a birth height skips blocks
  below it and is faster. The height must not be above the first block that
  contains one of the wallet's outputs or those outputs will be missed.
* `--address-gap N` pre-allocates the main address plus N subaddresses (default
  20, maximum 500). The restore finds outputs only on allocated addresses. If
  the original wallet used more than N subaddresses before the backup, restore
  with a larger gap. This does not lose coins as long as the seed is correct;
  it is a discovery-policy limitation.
* Optional BIP39 passphrase: `--passphrase-file <file>` reads its first line;
  it is not stored. Losing it makes the seed+passphrase combination
  unrecoverable, just like losing the seed.
* The restored wallet is saved encrypted under the password source used for the
  import, becomes the default, and is unlocked for that process. Use
  `--json`/`balance` to verify address, balance and history against the
  original; integration tests do exactly this.

Seed phrase input in the TUI/GUI is accepted on the restore screen along with
start height, optional passphrase and (where shown) the discovery gap. The
onboarding restore flow does not display the phrase again.

### Verification drill (recommended)

1. Create the wallet, receive some coins, send a small transaction and mine it.
2. `balance` and `history --json`; record the total/available and history.
3. Create a `.kbackup` and export the seed to a private temporary file.
4. In a **new data directory**, import from the backup under a new name and
   confirm checksum/info, address, balance and history.
5. In another new data directory, restore from the seed with the same gap and
   compare balance/history.
6. Delete temporary test files/directories. Store the paper seed and backup
   offline, separately from passphrases.

The integration tests implement this cycle (wallet-core and CLI), including a
delete→restore comparison.

## 7. Settings, auto-lock and password change

CLI: `wallet --home $home settings` shows values; options update and persist:
`--node <url>`, `--theme dark|light`, `--language en|ru`, `--autolock <secs>`
(0 disables), `--color on|off`. Example:
`settings --node http://127.0.0.1:18081 --theme light --language ru --autolock 120`.
The node URL is validated (`http://`/`https://`, no embedded credentials). Use
`--node` per command to override without saving; HTTPS requires `--rpc-ca`/`KOSTACON_RPC_CA`.

TUI Settings: node URL, theme, language, auto-lock seconds, colour output,
change password, test connection and lock now. Tab/arrows move focus; Enter
edits/toggles or activates. Saved values persist via wallet-core.

GUI Settings: node URL + **Test connection**, theme (dark/light), language
(English/Русский), auto-lock seconds, password change, **Lock now**, encrypted
backup export and seed export. Language/theme persist on the device. Russian
localization covers navigation, onboarding, forms, buttons, toasts and
validation; backend error codes have EN/RU friendly messages with the server
detail appended.

Password change asks for the current password and a new one twice. On success
the wallet file is re-encrypted with Argon2id + AES-256-GCM under the new
password. The old password no longer decrypts the file; update your password
manager. Changing the password does not change the seed or addresses.

**Auto-lock.** Default 300 seconds of inactivity. CLI/REPL, TUI and GUI sessions
lock (drop/zeroize decrypted session state) after the timeout; locked wallets
cannot sync, send, allocate addresses, reveal balances via authenticated calls
or export seeds. TUI shows a lock screen; GUI shows the unlock screen, optionally
with an "auto-locked" notice; CLI REPL prompts for the password on the next
command that needs keys. Set 0 to disable, or a shorter time on shared screens.
Auto-lock is not disk encryption and does not protect against malware running as
your user.

## 8. GUI details and loopback security

* `kostacon-wallet-gui --home <dir> --node <url> --port <0..65535> --no-open`.
  Default port 0 chooses a free ephemeral port; the URL is printed. It binds
  only `127.0.0.1` and is not reachable from other machines unless you create an
  unsafe tunnel yourself (don't).
* The page and assets are embedded in the binary. No CDN, external font, remote
  image, analytics or telemetry is used. A strict CSP is served.
* At startup a random 256-bit session token is generated. It is injected into
  the served HTML's `kostacon-token` meta tag and required as `X-Kostacon-Token`
  on every `/api/*` request. API calls from other web origins/DNS-rebinding
  hostnames are rejected by Host/Origin checks. Reloading the page in the same
  server process keeps the token; restarting the GUI invalidates it.
* Closing/killing the process ends the HTTP server and drops the unlocked
  session. If you close only the browser tab, the process keeps running until
  you stop it (Ctrl+C in its terminal); use **Lock now** first if others can
  access the machine.
* Downloads (CSV/JSON history, contacts, backup) are produced by the page from
  API responses. Check your browser's download location for sensitive data,
  especially seed exports and backups.

## 9. TUI keyboard reference

Normal screens: `Tab`/`Shift+Tab` switch screens; `1`–`8` jump to Dashboard,
Send, Receive, History, Subaddresses, Contacts, Settings, Help; arrows move;
`Enter` activates/opens; `Esc` goes back/Dashboard; `r` refreshes/syncs; `l`
locks; `?` opens Help; `q` quits; `Ctrl+C` always quits.

While editing: `Tab`/`Shift+Tab`/arrows move focus between fields, `Enter`
submits, `Esc` leaves editing and returns to navigation. `←/→`, `Home`/`End`,
`Backspace` and `Del` edit text; Unicode characters are accepted. On the lock
screen press `Enter` to start typing a password (so `q`/`l` can be part of the
password); `Ctrl+C` quits. Receive: `n` new subaddress, `z` QR ANSI/ASCII toggle,
`a`/`Enter` amount. History: `f` filter. Subaddresses: `n`; Contacts:
`a/e/d/i/x`; Settings: Enter to edit/toggle.

The TUI requires a VT-capable terminal (Windows Terminal, modern Linux/macOS
terminals). If `--no-color` or `NO_COLOR` is active, the ASCII QR renderer is
used; it is taller and may need a larger window. QR codes are never cropped
silently — an instruction appears if the window is too small. Footer hints and
some strength/advisory strings are English literals even in Russian mode; screen
titles, labels, buttons and toasts use the FTL catalogs.

## 10. CLI REPL and automation notes

* Starting the CLI with no subcommand opens the REPL. Global flags (`--home`,
  `--node`, `--rpc-token`, `--rpc-ca`, `--json`, `--no-color`,
  `--password-file`, `--password-stdin`, `--backup-password-file`) are read at
  startup; a line entered inside the REPL is parsed as a command, not as new
  global flags.
* REPL commands use the same grammar as non-interactive commands. `Tab`
  completes unambiguous command prefixes. `help` prints the command help; `?`
  prints a short help/tips. `quit`/`exit` lock and leave.
* `--password-stdin` consumes stdin; it cannot be combined with the interactive
  REPL on the same input. Prefer `KOSTACON_WALLET_PASSWORD` for test scripts and
  a hidden prompt on real machines. Passwords are never accepted as
  `--password`.
* `--json` applies to commands that support structured output (create/open,
  address, subaddress list/new, balance, history, send, rescan, export, import,
  backup, contacts, settings, wallets, delete, password change). The testnet
  banner goes to stderr, leaving JSON on stdout clean on success. On failure the
  exit code is non-zero and the error is on stderr.
* `send`/`backup`/`delete` require `--yes` (or an explicit confirmation phrase
  for `backup`) when not interactive. `export` always requires `SHOW SEED`
  (`--confirm "SHOW SEED"` in scripts, hidden prompt interactively) and password
  re-entry; there is no bypass flag.
* `rescan [--from H]` defaults to a full scan from 0 and uses the explicit
  height for that run only; it does not change the wallet's stored birth height.
  The core integration tests expect a progress callback ending at
  `(total, total)`; the CLI shows a progress bar on interactive stderr.

## 11. Troubleshooting

| Symptom | Likely cause / action |
|---------|-----------------------|
| `The KoStacon node is not running or cannot be reached.` (was `node/chain error: connect RPC ...`) | Node not running, wrong `--node`/settings URL, or HTTP/HTTPS mismatch. Run `kostacon-doctor`, start a local devnet with `kostacon-devnet up`, or fix the node URL in Settings. In v0.7.0 HTTPS with a custom CA is wired for the **CLI** (`--rpc-ca`/`KOSTACON_RPC_CA`); the TUI and GUI currently expect an `http://` node URL (use a local node or a loopback TLS terminator). |
| HTTP 401 from node / `The node rejected the RPC token.` | Set `KOSTACON_RPC_TOKEN` in the wallet process to the node's `KOSTACOND_RPC_TOKEN`. A devnet node started by `kostacon-devnet up` needs no token. |
| `invalid wallet password` | Wrong password. Caps Lock/locale? Restore from seed/backup if forgotten; no reset exists. |
| `insufficient spendable balance` | `available` excludes immature outputs and already-spent outputs; wait/mine more blocks or check history. Total can be larger than available. |
| `not enough mature outputs for a ring of 8` | The chain needs at least 7 mature decoy outputs in addition to your inputs. Mine more blocks. |
| Restored balance is lower | Restore used a start height above the first owned block, or an address gap smaller than the highest used subaddress. Rescan from 0 / restore with a larger gap. |
| QR not shown / clipped | Enlarge the terminal; TUI needs enough width/height. Use `z` ASCII toggle. GUI needs the canvas visible and browser JS enabled. |
| GUI page cannot reach API / 401 | The server was restarted (new token) or page cached from another origin. Reopen the printed URL. Do not use a different hostname than 127.0.0.1/localhost. |
| Browser did not open | Use `--no-open`, then open the printed loopback URL manually. A desktop session/browser may be unavailable on headless servers. |
| `backup` fails "refusing to overwrite" | Choose another `--out`; existing backup files are never overwritten. |
| Restore backup says unsupported format/version/checksum | File is corrupted, tampered, or not a v0.7.0 `.kbackup`. Use the legacy `importwallet` (node RPC) only for the old bare encrypted-wallet export. |
| Weak password rejected | Use at least 8 characters with a mix, or a longer passphrase. `change-password`/import also enforce this for the new encryption. |
| Testnet coins have no value / faucet? | v0.7.0 is unaudited testnet-only software; coins have no value and there is no exchange integration. Use `kostacon-devnet faucet <address>` for a local devnet, or the testnet operator stack `kostacon-faucet` / `kostacon-explorer` in [docs/TESTNET.md](docs/TESTNET.md) (the compiled-in public hostnames are reserved defaults, not verified live). You can also mine locally with `generateblocks` to your address. |

## 12. Local devnet, diagnostics and onboarding (v0.7.0)

### Local devnet (`kostacon-devnet`)

`kostacon-devnet up` starts a loopback `kostacond` node (P2P `127.0.0.1:18080`,
RPC `127.0.0.1:18081`), creates a throwaway encrypted wallet, mines 20 blocks
and prints the wallet home, address, seed phrase once and throwaway password.
Use `--blocks N`, `--listen`, `--rpc`, `--dir`, `--node-url`, `--mine-to` or
`--wallet-name` to customize it. `up` is idempotent while the node is healthy
and hides the seed on subsequent runs.

`kostacon-devnet faucet <address> [--amount KST]` sends test KST from the
devnet wallet and mines 10 confirmation blocks so the recipient can spend
immediately. `kostacon-devnet status` shows node state, height, peers, address
and balance. `kostacon-devnet down` asks for confirmation, stops the node and
deletes only devnet-owned files; `--yes` skips the prompt and `--keep-data`
keeps the files. Every command supports `--json`.

The devnet is throwaway: never reuse its public password or seed.

### Diagnostics (`kostacon-doctor`)

`kostacon-doctor` checks node reachability, version/protocol/RPC compatibility,
chain height, peers, wallet directory/settings and local devnet state, then
prints `[OK]`, `[WARN]`, `[FAIL]` or `[SKIP]` lines and a recommendations list.
`--json` produces structured output; exit code 1 means at least one failed
check. Run it first whenever a wallet command fails.

### Onboarding and human-readable errors

The CLI/TUI onboarding flows let you create or restore a wallet and optionally
start a local devnet (CLI asks local devnet vs existing node; TUI toggles with
`d`). The GUI onboarding probes the node and shows a **Start local devnet**
card when it is unreachable; if you start the devnet there, it automatically
faucets 10 KST to the first wallet address after creation/restore/import.

All interfaces map common failures to a plain title plus a concrete next step:
connection refused (start the node/devnet), wrong password (case-sensitive;
restore if forgotten), invalid address (check `kst1`/`ksub1` checksum), and
insufficient funds (10-block unlock). The GUI API also returns the hint in the
`error.hint` field.

## 13. What v0.7.0 does not do

Tokens, smart contracts, NFTs, governance, mobile wallets, hardware wallets,
cloud sync, telemetry, exchange rates, price charts, mainnet, automatic
updates and release auto-updaters are intentionally out of scope. v0.7.0 ships
testnet operator software (`kostacon-faucet`, `kostacon-explorer`,
`kostacon-testnet-health`, `--network testnet`), not a guaranteed hosted public
testnet: compiled-in hostnames are reserved defaults and public DNS/hosting/TLS
is an operator responsibility. There is also no exchange integration. Protocol
version 0.7.0, transaction/block format v3, wallet file v3 and the cryptography
are carried forward; storage schema is v4 and RPC API is v4 (v3 requests still
accepted). RBF is a fee-tier replacement policy, watch-only wallets cannot
spend, and batch verification is parallel fan-out with per-proof semantics,
not algebraic batching or proof aggregation. The release has **no external
audit** and no machine-checked proof; do not use it with real funds. See
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md) and
[docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md).
