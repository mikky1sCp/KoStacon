# KoStacon Wallet Security Guide (v0.7.0)

> **UNAUDITED TESTNET ONLY; NOT FOR REAL FUNDS.** No external audit has been
> commissioned or completed for v0.7.0 (`AuditStatus::NotCommissioned`), and no
> machine-checked proof exists (all four Kani harnesses are `NotRun`; Prusti
> was not applied). v0.7.0 is the Audit & Stabilization Release: it fixes
> internal-review findings AUD-001..AUD-008, freezes the protocol for v0.7.x
> and ships testnet operator software. It does not add new chain features and
> keeps transaction/block v3, P2P 3, RPC API v4 (v3 accepted), storage schema
> v4 and wallet file v3. **A separate independent audit is required before any
> mainnet consideration.** This guide explains how to use v0.7.0 safely and
> what the code does and does not protect against. See
> [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md),
> [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md) and
> [docs/TESTNET.md](docs/TESTNET.md).

## 1. Scope and security claims

Release identity: `PROTOCOL_VERSION` `0.7.0` (human-readable protocol
identity only); transaction/block format v3; P2P protocol 3; RPC API v4 (v3
requests accepted); storage schema `"4"`; wallet file v3. Consensus accepts
ring sizes `8..=32` with wallet default 16 and presets 8/16/32. Decoy
selection is wallet-driven and calibrated. There are no new asset types,
tokens, contracts, VM, NFTs or governance in v0.7.0.

Unchanged from v0.5.x:

* BIP39 seed derivation, view/spend key derivation, subaddresses, stealth
  outputs, CLSAG ring signatures, Bulletproofs, range proofs and transaction
  validation rules (other than the ring-size maximum and the new verification
  code paths).
* Argon2id (m = 64 MiB, t = 3, p = 4) + AES-256-GCM for v3 wallet files, with
  per-file random salt and nonce. Legacy v2 PBKDF2 wallet files remain
  read-only-compatible and are upgraded on the next save. The wallet file is
  still v3 and needs no migration.
* The v3 transaction/block encodings, the `/v3` chain hash domains, the embedded
  genesis and the `/v2` wallet/crypto domains.
* Wallet UX from v0.5.0/v0.5.1: `kostacon-wallet-core` composes the existing
  low-level primitives and does not implement its own cryptographic primitives;
  sessions hold the decrypted wallet and a zeroizing passphrase wrapper in
  process memory; seed phrases are revealed only after password re-entry plus an
  explicit confirmation phrase; backups are encrypted envelopes with their own
  passphrase, format version and SHA-256 checksum; the GUI server is
  loopback-only, token-gated, Host/Origin-checked and serves only embedded
  assets.
* v0.5.1's local devnet (`kostacon-devnet`) still runs a loopback node with an
  unauthenticated RPC, a public throwaway wallet password and a seed printed
  once and never persisted by the tooling; installers still verify SHA-256
  against the published `SHA256SUMS` before installing, and release signing is
  optional and not enabled by default.

Changed or added in v0.7.0 (see [CHANGELOG.md](CHANGELOG.md) for the full list):

* **Internal findings AUD-001..AUD-008 fixed** with regression tests: RBF
  capacity replacement is atomic, RBF history is bounded (`MAX_RBF_HISTORY =
  1024`), unknown mempool snapshot versions are rejected, RBF snapshot JSON
  uses hex keys/values; RPC batches are capped at 64 and charged per item,
  concurrent connections capped at 64, request/TLS reads have absolute
  deadlines, and wallet-read methods are admin/mTLS-gated; P2P frames no
  longer preallocate from untrusted lengths and release large buffers;
  `listen_addr` is bounded to 128 bytes; gossip accepts only IP literals and
  `.onion` addresses (no hostname resolution); SPV checks the cache only after
  full Merkle verification and rejects future timestamps and duplicate ring
  members. See [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).
* **Audit/freeze/testnet surface:** new `kostacon-audit` gate (posture
  `UnauditedTestnet`, 0 proven), [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md),
  [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md), `--network testnet`
  preset with compiled-in seed/DNS defaults (reserved hostnames, not verified
  live) and `KOSTACON_TESTNET_SEEDS`, plus `kostacon-faucet`,
  `kostacon-explorer`, `kostacon-testnet-health` and the Docker testnet
  rehearsal ([docs/TESTNET.md](docs/TESTNET.md)).
* **Testnet services trust boundary:** `kostacon-faucet` holds no keys and
  must use a privately reachable node RPC (it calls `validateaddress` and
  `sendtoaddress`); anyone who can reach that RPC can drain the faucet wallet.
  It persists rate-limit state before sending and rolls back on send failure.
  `kostacon-explorer` is read-only and never calls wallet/balance RPCs.
  Do not expose node RPC publicly; enable bearer token/TLS/mTLS as documented.

Carried forward from v0.6.0 (unchanged in v0.7.0):

* **Ring sizes:** consensus accepts `8..=32` per input; the wallet default is
  16, presets are 8/16/32, and the wallet degrades on young chains but never
  below 8. Rings 17..=32 need v0.6.0+ validators. Ring 8 is consensus-valid
  but is a smaller anonymity set.
* **Decoy selection:** wallet-side calibrated gamma over available output ages
  (method of moments, at least 256 outputs), age-first sampling with a uniform
  output inside the selected age bucket, minimum age 10, temporal cap
  `max(10, height/10)` plus per-input jitter `0..=32`, and an unbounded
  fallback. Wallet policy only; the node does not validate decoy ages.
* **One-time subaddresses:** one fresh subaddress per index with independent
  view/spend keys; the main address is not part of the one-time API.
* **Batch verification:** parallel fan-out of the unchanged single-proof
  verifiers; a batch succeeds iff every independent check succeeds, and a worker
  panic is a failure. Not algebraic batching; no proof aggregation.
* **Persistent mempool and RBF:** schema v4 `mempool`/`peer_scores`/
  `schema_migrations` tables; pending transactions and the old-to-new RBF txid
  mapping survive restarts (TTL/eviction applied on restore); RBF requires an
  identical key-image set and a strictly higher public fee tier.
* **Peer scoring and rate limiting:** per-address reputation, per-connection
  token bucket, persisted bans, `getpeerscores` and admin `banpeer`.
* **Watch-only RPCs:** `createwatchwallet` (admin/mTLS-gated),
  `watchonlyaddaddress`, `watchonlyoutputs`, `watchonlybalance` and
  `watchonlysend` (always refused). View-key-only, in-memory; sees outputs and
  gross balance, cannot know spent status and cannot spend.
* **SPV:** validates output range proofs, the fee-offset proof and Pedersen
  balance consistency; adds a verified-proof cache and pipelined header
  requests. It still does not verify CLSAG signatures or ring-member
  existence/maturity.
* **Cover traffic:** opt-in at compile time (`cover_traffic`) **and** at run
  time (`--cover-traffic`). A real self-transfer from the same wallet builder,
  default 1 KST (100,000,000 atomic units), configurable with
  `--cover-traffic-amount-atomic <N>` / `cover_traffic_amount_atomic`
  (`0` skips every tick), default interval 60 s, reserve `10 * MIN_FEE`
  unchanged.
* **Upgrade from v0.5.x:** storage schema `"3"` -> `"4"` is an explicit
  additive `migrate_v3_to_v4` with no down migration; v0.5.x cannot open
  schema 4. Upgrading v0.6.x -> v0.7.0 needs no migration.

Not claimed:

* No protection against a compromised operating system, kernel, hypervisor,
  debugger, clipboard monitor, keylogger, screen recorder or malicious browser
  extension. If the machine is compromised while the wallet is unlocked, the
  attacker can use the unlocked session.
* No external audit, no independent cryptographic review, **no machine-checked
  proof** (Kani was unavailable and not run; no Prusti/Creusot or other
  mechanized verification was performed), no production soak test.
* No hardware-wallet implementation. [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md)
  records a design-only interface plan for a later release; watch-only is a
  view-key scanner, not a hardware signer.
* No GPU acceleration (PoUW remains a CPU kernel), no proof aggregation and no
  algebraic batch verification (the transaction still carries one 672-byte
  Bulletproof per output), no mobile secure enclave.
* No guarantee for testnet coins (they have no intended real-world value), no
  mainnet readiness, and no token/contract/NFT/governance functionality.
* No protection if you give the seed phrase or wallet/backup password to
  someone, store it in a cloud note/chat/screenshot, or reuse a weak password.

## 2. What is stored where

Under the wallet data directory (`$KOSTACON_HOME`, default `~/.kostacon`, or
`--home`):

```text
settings.json                 node URL, theme, language, auto-lock seconds, colour, default wallet
wallets/<name>/wallet.v3.json Argon2id + AES-256-GCM encrypted wallet (seed, mnemonic, next index, birth height, ring size)
wallets/<name>/meta.json      public metadata: name, timestamps, restore height, address count, network
wallets/<name>/contacts.json  address book: names, addresses, notes (plaintext, local)
```

The layout and format are unchanged from v0.5.1. The wallet file records the
configured ring size (default 16) but is still the v3 encrypted envelope.

Under the node data directory (`--datadir`, e.g. `~/.kostacon/data` or a
devnet's `node/`):

```text
chain.sqlite                  SQLite schema "4": chain, outputs, key images, finality halt,
                              mempool (pending transactions), peer_scores (reputation/bans),
                              schema_migrations (migration audit rows)
wallet.json                   node-embedded wallet (format unchanged)
```

* **Pending transactions and the mempool snapshot:** pending transactions are
  persisted in schema v4 so they can be restored after a restart. The snapshot
  is unencrypted node data, contains pending transaction data and the old-to-new
  RBF txid mapping, and is governed by the mempool TTL (default 3600 s) and
  eviction limits. A corrupt, truncated or unknown-version snapshot is treated
  as an empty pool and logged; expired, mined, invalid or conflicting entries
  are dropped on restore. Pending transactions are visible to peers before
  mining as before; persistence does not add privacy.
* **Peer reputation:** scores and bans are stored in `peer_scores`, written on
  explicit bans and peer disconnects and loaded at startup. A crash can lose
  updates since the last save. These rows are unencrypted and local; they are
  not a global ban list.
* **Watch-only state:** in-memory only. A node restart removes the watch-only
  wallet; view keys supplied through the watch-only RPCs are not restored from
  disk by that feature.
* **Schema migration rows:** `schema_migrations` records the additive schema
  upgrade. The migration is one-way; back up the datadir before running it (see
  section 5 and [docs/MIGRATION.md](docs/MIGRATION.md)).

Wallet secrets:

* **Wallet password:** never stored. It is supplied interactively, via
  `KOSTACON_WALLET_PASSWORD`, `--password-file`/`--password-stdin` (CLI) or the
  GUI/TUI password field. The unlocked session keeps it in a `Zeroizing<String>`
  wrapper only to auto-save newly allocated addresses; it is zeroized and dropped
  on lock/close/auto-lock.
* **Seed phrase:** stored only inside the encrypted `wallet.v3.json` (and inside
  an encrypted `.kbackup` if you create one). A plaintext dev export is created
  only by an explicit `export` after re-entering the password and typing
  `SHOW SEED`; CLI file exports are written with mode 0600 on Unix.
* **Backup passphrase:** never stored. It protects a `.kbackup` independently of
  the wallet password and is required to import that file.
* **Node RPC token:** not stored in settings; supplied via
  `KOSTACON_RPC_TOKEN`/`--rpc-token` or the GUI launch environment. It is
  redacted from `Debug` output. URLs containing credentials are rejected.
* **View keys (`view_key` for watch-only RPCs):** sensitive. They are not
  persisted by the node's watch-only feature, but they travel over the RPC
  transport and authorize viewing every incoming output (amount and timing) for
  the watched addresses. Use loopback or TLS, a bearer token, and never expose
  the RPC to an untrusted network.
* **Address book:** names, addresses and notes are stored as plaintext JSON so
  contacts remain usable while the wallet is locked. Treat it as public
  metadata; do not put seeds, passwords or other secrets in notes.
* **No telemetry, analytics, cloud sync or exchange-rate calls.** The only
  outbound connection is JSON-RPC to your configured node (plus the optional
  HTTPS CA file read). The GUI browser loads assets only from the loopback
  server it was started with. Optional cover traffic, when compiled and enabled,
  broadcasts real self-transfers to the node/network like any other transaction.

On Unix the wallet/backup/seed files created by the CLI/core are written with
mode 0600. Directory permissions still depend on your umask; keep your home
directory private. On Windows, file permissions follow the user profile ACLs.
Node storage (chain, mempool snapshot, peer scores) is not encrypted at rest.

## 3. Protecting the seed phrase (the most important section)

The seed phrase (and the optional BIP39 passphrase) is the wallet. Anyone who
has it can derive your keys and spend your coins, including a restored copy of
your wallet on their machine. KoStacon cannot reverse a transaction or recover
a seed phrase.

1. **Write it on paper, offline**, in order. Consider a second copy in a
   separate secure location or a properly managed metal backup.
2. **Never** store it in a cloud note, password-manager "notes" that sync to an
   untrusted account, email, chat, issue tracker, screenshot, photo roll or
   terminal scrollback. Do not paste it into a website. No legitimate support
   person will ever ask for it.
3. **Do not photograph or type it into an online service.** CLI/onboarding input
   is hidden, but a compromised terminal or screen recorder can still capture
   it. Use a trusted, malware-free machine.
4. If you write the optional **BIP39 passphrase**, remember it separately from
   the seed phrase. Losing either loses access; an attacker with both has your
   funds.
5. After creating a wallet, use `export --out seed.txt --confirm "SHOW SEED"`
   (CLI) or the GUI/TUI flow to verify that the phrase you wrote down is the one
   that restores the wallet. Then delete the temporary export file and clear
   shell history if you displayed the phrase on screen.
6. Verify a backup by restoring it into a **new wallet name** in a throwaway data
   directory before relying on it. Check that the address matches and, once
   synced, that the balance/history match.

The onboarding flow intentionally does not reveal the seed until you choose
`SHOW SEED` and confirm you saved it. That is a safety gate, not a guarantee
that nobody is watching your screen.

## 4. Passwords and auto-lock

* **Wallet password:** at least 8 characters; the onboarding policy requires at
  least a "fair" strength score and recommends a longer passphrase with mixed
  character classes. Use a unique passphrase stored in a reputable password
  manager, not a password you reuse elsewhere. A weak password makes offline
  guessing of a stolen wallet file cheaper.
* **Backup passphrase:** independent of the wallet password. It should be
  strong and different. If you lose it, the `.kbackup` cannot be restored;
  nobody can reset it for you. Keeping it with the backup file defeats its
  purpose, but keeping it nowhere loses your coins.
* **Confirmation phrases:** the wallet requires typing `SEND` before broadcast,
  `SHOW SEED` (plus the wallet password) before revealing the seed, `BACKUP`
  before writing a backup, and `DELETE` before deleting a wallet. These are
  intentional friction against accidental clicks and automation mistakes.
  `--yes` is the explicit non-interactive equivalent (except for seed export,
  which always requires `SHOW SEED` and password re-entry).
* **Auto-lock:** idle sessions lock after the configured timeout (default 300
  seconds; 0 disables it). A locked session cannot sync, send, allocate
  addresses, export the seed or reveal balances through the wallet API. Lock
  manually with `l` (TUI), `lock`/`close` (CLI), "Lock now" (GUI), or Ctrl+L in
  the GUI. Auto-lock only limits use of the in-memory session; it does **not**
  erase disk data or stop a process with debugger access from reading memory
  while unlocked.

## 5. v0.7.0 threat review

| Risk | Control in v0.7.0 | Residual risk |
|------|--------------------|---------------|
| Mempool RBF partial mutation / unbounded history / unknown snapshot / JSON failure | Atomic capacity planning, `MAX_RBF_HISTORY = 1024`, unknown-version rejection without mutating live state, hex-string JSON RBF map; regression tests `v7_mempool_hardening.rs` and storage `sqlite.rs` | Single-process mempool policy; no power-loss injection between chain commit and snapshot commit; no external audit |
| RPC batch/connection/read-DoS and admin gating gaps | `MAX_BATCH_ITEMS = 64` charged per item, `MAX_CONCURRENT_CONNECTIONS = 64`, absolute request/TLS read deadlines (HTTP 408), wallet-read methods in `ADMIN_METHODS`; tests in `kostacon-rpc` | Limits are per-process/per-IP, not global bandwidth fairness; operators must still configure token/TLS/mTLS and firewall; not externally audited |
| P2P frame preallocation/buffer pinning/`listen_addr`/gossip DNS aliasing | Reserve from received bytes only, compact/release large buffers, `listen_addr` <=128 bytes with syntax-only validation, gossip accepts only IP literals and valid v3 `.onion` addresses | Hostnames remain allowed for operator seeds and syntactically valid listen announcements; local peer table/rate limits are not Sybil-proof |
| SPV cache bypass / future timestamp / duplicate ring members | Cache consulted only after txid binding, header lookup and full Merkle verification; future-header drift bound; duplicate ring members rejected without UTXO set | SPV still trusts peer headers/PoW and does not verify CLSAG/ring maturity or forks; weaker than a full node |
| Public testnet services (faucet/explorer/health) | Faucet validates address, enforces persisted per-address cooldown/hourly cap, reserves before send, rolls back on send failure, fails closed on corrupt state, holds no keys, calls private node RPC; explorer is read-only, validates selectors/txids, allowlists public fields and makes no wallet/balance RPCs; health checks reported halted/protocol | Public DNS/TLS/hosting is operator-managed; compiled-in hostnames are reserved defaults, not verified live; faucet can be abused if its node RPC is exposed; explorer/faucet state files are not encrypted; no public deployment guarantee |
| Protocol freeze drift | Frozen identity/wire/RPC/schema rules in [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md); changes require explicit hard fork + CHANGELOG; `kostacon-audit` asserts version pins | Process discipline and review, not a technical enforcement; future contributors can still violate the process |
| Smaller ring sizes / anonymity set | Consensus accepts `8..=32`; wallet default stays 16; presets 8/16/32; ring size is explicit per input; wallet never silently goes below 8 | Ring 8 materially reduces anonymity; a user can select it via `setringsize`; v0.5.x validators accept at most 16, so rings 17..=32 need v0.7.0+ nodes; privacy is wallet policy, not consensus-enforced |
| Calibrated decoy selection and temporal window | Age-first gamma calibrated to mature output ages (method of moments, >= 256 outputs), uniform output within the age bucket, minimum age 10, cap `max(10, height/10)` + jitter `0..=32`, unbounded fallback; 100k-sample chi-square/KS tests | Wallet policy only; real spends are not age-restricted, so an old real input can stand out; tests use synthetic chains; another wallet implementation can weaken decoys and the network still accepts rings; age-first sampling fixes a supply-normalisation bias but is not a proof of anonymity; separate independent audit required before mainnet |
| One-time subaddress reuse/linkage | Fresh per-index subaddresses with independent view/spend keys; main address excluded from the one-time API; 4,096-address linkability and byte-uniformity tests | Address reuse, view-key disclosure or wallet bugs can still link payments; statistical tests are empirical evidence, not unlinkability proofs |
| Batch verification correctness | Parallel fan-out of the unchanged single-proof verifiers; batch == logical AND; lowest failing index reported; worker panic = failure; differential/property tests | It is not algebraic batching and gives no proof aggregation or size reduction; new concurrency code still needs independent review and audit |
| RBF fee/replacement abuse | Replacement only when exactly one pending transaction conflicts, the key-image set is identical and the public `fee_tier` is strictly higher; failed replacement leaves the old entry; old-to-new mapping persisted | Exact fees are hidden, so a higher actual fee at the same/lower public tier cannot replace; the replacement is a mempool policy, not a consensus rule; replacement relays reveal timing like any propagation |
| Mempool persistence and crash/corruption | Versioned snapshot with TTL (default 3600 s), eviction limits; expired/mined/invalid/conflicting entries dropped on restore; corrupt/truncated/unknown-version snapshots treated as empty and logged; tests cover crash/corrupt cases | Pending transactions and the txid mapping persist in unencrypted node storage; before mining they are visible to peers as before; a crash can lose recent mempool or peer-score updates |
| Peer scoring, bans and rate limiting | Per-address reputation (start 100, cap 200; valid +1, handshake -10, violation/rate-limit -25; ban at <= 0 for 3600 s); per-connection token bucket (default 200 msg/s, burst 400); persisted bans loaded at startup; admin `banpeer` | Address-keyed and local, so source-port rotation and Sybil peers evade it; a ban does not force-close existing connections; scores/bans are unencrypted; not a defense against a local process |
| Watch-only view-key leakage / false balance | In-memory view-key-only wallet; `createwatchwallet` admin/mTLS-gated; no spend key; key image/spend status unavailable (`spent: null`, spent balance 0); output accepted only when ECDH opening matches the commitment and the range proof verifies; `watchonlysend` always refuses | A view key reveals every incoming output (amount and timing) for the watched addresses; the balance is gross and can overstate funds because spends are invisible; state is not persisted; RPC exposure of view keys requires bearer/TLS protection; not a hardware signer |
| Cover traffic cost/identifiability | Off by default; requires the `cover_traffic` compile feature and runtime `--cover-traffic`; real self-transfer through the same wallet builder; default 1 KST, configurable in atomic units via `--cover-traffic-amount-atomic` (0 skips every tick); reserve `10 * MIN_FEE` plus fee plus amount; skipped when underfunded or finality-halted; statistical tests vs 1-KST wallet self-transfers | Pays fees and needs spendable volume; periodic timing and shape patterns remain visible; a non-default amount changes the public shape being matched; on a small testnet there may be no meaningful anonymity set; not a guarantee against network or chain analysis |
| SPV proof validation and cache | Output range proofs, fee-offset range proof and Pedersen balance consistency validated; verified proofs cached by txid under (block height, hash, Merkle root) and reused only while the transaction still hashes to the requested txid; pipelined header requests | SPV still does not verify CLSAG signatures or ring-member existence/maturity, follows no forks, trusts headers/PoW and peer-provided data and does not hide requested txids; weaker guarantees than a full node |
| Upgrade to storage schema v4 | Explicit additive `migrate_v3_to_v4` in one SQLite transaction; chain, outputs, key images, finality-halt record and operator metadata preserved; v2 uses the explicit archival migration that lands on schema 4; no resync needed | No down migration; v0.5.x cannot open schema 4; the old mempool and peer reputation are not carried over; rollback requires a pre-migration backup of the whole datadir including WAL/SHM |
| Formal-verification gap | Eight-obligation register in [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md): FV-01..FV-04 test-backed hypotheses, FV-05..FV-08 committed inline Kani harnesses but **`NotRun`** (0 proven); Prusti non-applicability documented; fallback property/differential/statistical tests | Kani/Prusti were not executed in packaging; no machine-checked proof exists; assurance rests on manual review and sampled tests; independent audit required before mainnet |
| Hardware-wallet expectations | [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md) is a design-only interface plan; watch-only is explicitly not a signer | No hardware-wallet implementation, no GPU PoUW acceleration and no proof aggregation in v0.7.0; do not treat the plan or watch-only as a substitute |
| Password logged or shown in arguments | No `--password` flag; prompts mask input; env/file sources; `SecretString` Debug prints `[REDACTED]`; config/meta traversal tests | Environment variables can be read by same-user processes; prefer prompts/files for high-value use |
| Password persisted | Only Argon2id-encrypted wallet; settings/meta contain no password; tests scan the data tree | Memory dumps of the running process; swap/hibernation files |
| Seed leaked via logs/UI | Redacted `Debug`, zeroizing export type, no seed in URI/QR/settings/meta; explicit `SHOW SEED` + password; CLI refuses seed without confirmation | Terminal scrollback after explicit reveal, shoulder surfing, malicious clipboard/screen tools |
| Seed copied to clipboard | Seed is never copied automatically; copy buttons require an explicit click and show a warning; GUI never stores it in browser storage | User may copy anyway; clipboard managers/history can retain it |
| Seed export file left behind | 0600 mode on Unix, explicit path, refuses to overwrite, warning to delete | Backups, filesystem snapshots, sync folders (do not put it in one) |
| Accidental send / wrong recipient | Core validates address checksum, dust, fee and available balance; UI shows review; requires `SEND` confirmation | User can still approve a wrong but valid address; verify with the recipient out of band |
| Backup corrupted/tampered/wrong format | Version + format checks, SHA-256 over envelope, AEAD authentication; backup imported before mutating existing state; tests cover tamper/wrong-password/future-version/legacy formats | A stolen backup can be brute-forced if its passphrase is weak |
| Multi-wallet/path confusion | Strict wallet-name allow-list, names resolved under `wallets/`; no path separators; duplicate-name protection | A malicious same-user process can still modify files |
| Address book leakage | Public metadata stored separately from keys; never requires password; excluded from seed/backup claims | Addresses/names/notes are visible to anyone who can read the data directory |
| GUI exposed to the network | Bind only `127.0.0.1`; random per-process token for `/api/*`; constant-time token check; Host/Origin checks; CSP/no CORS/no external resources; body limit | Malware on the local machine or a malicious browser extension can act after unlocking |
| CSRF/DNS rebinding against the GUI | Token header, Host allow-list, Origin validation for POST, JSON-only API, no CORS | Browser zero-days / local proxies not mitigated |
| RPC exposure | Existing bearer/mTLS/TLS controls; new admin methods `createwatchwallet` and `banpeer` are gated like other admin methods; v3 requests remain accepted under API v4; watch-only state is in-memory; old API v3 clients keep working | Operators must actually enable token/TLS; never expose RPC to untrusted networks; a local RPC caller with admin access can install a watch-only wallet or ban peers |
| Wrong-network or stale state | Testnet banner on every interface; sync errors shown without hiding balances; no exchange/price metadata; rescan progress; v0.7.0 protocol identity is `0.7.0` | User can still mistake an old testnet backup or a v0.5.x node for a compatible one; label your files and check versions |
| Protocol confusion from UX | No token/contract/NFT/governance functionality; URI parser rejects non-KST tokens/unknown parameters; unknown backup versions rejected | None known |
| Local devnet RPC has no bearer token | Node is bound to loopback (`127.0.0.1` defaults), devnet state/wallet files are private (`0600` on Unix), and docs/CLI warn it is test-only. A hostile local process can already read/use the same user's wallet files or talk to the node | Do not bind devnet `--rpc` to a non-loopback interface or expose it through a proxy. Any local process can spend test coins or call admin RPCs without a token while the devnet runs |
| Devnet seed/password exposure | The devnet password is fixed and public by design; the seed is printed only on the first `up` and is never written to `devnet.json`, logs or state; the wallet is encrypted with that throwaway password | The devnet has no value. Never reuse its password or seed, and never point devnet tooling at a wallet/data directory you care about |
| Devnet `down` deletes files | Requires confirmation interactively (or explicit `--yes`), only removes known devnet paths, and refuses to delete a directory lacking `devnet.json`; `--keep-data` keeps files; Windows retries transient file locks and falls back to PowerShell `Stop-Process` | A user who passes `--yes` on a custom `--dir` deletes the devnet-managed files there; keep unrelated files out of the devnet directory |
| Docker compose exposes RPC/P2P | Compose publishes ports on `127.0.0.1` only; containers run as an unprivileged user; images contain only the binaries and volume data | The compose node has no RPC token on the container network; do not publish/attach it to untrusted networks or change the port binding to `0.0.0.0` |
| Tampered download / installer | Install scripts require `SHA256SUMS` and abort on checksum mismatch; archives include checksums; CI builds from locked dependencies and runs binary `--version`/`--help` smoke tests | Checksums are fetched from the same GitHub release over HTTPS. No detached signature is published by default; verify the checksum independently or build from tagged source if you need stronger provenance |
| Path/PATH manipulation from installers | Default install directories are under the user's home (`~/.local/bin`, `%LOCALAPPDATA%\KoStacon\bin`); `--bin-dir` is explicit; installers do not require admin/root | Installing into a directory earlier in PATH that is writable by other users is unsafe (standard PATH hygiene) |
| Onboarding auto-starting a devnet | GUI/CLI/TUI only start a devnet on explicit user action or explicit onboarding choice; `kostacon-devnet down` cleans up; server-side devnet endpoints still require the GUI session token and are loopback-only | A user can start a devnet unintentionally if they click the onboarding button; it is visible in onboarding and stops with `kostacon-devnet down` |

v0.7.0 fixes internal-review findings in mempool/RBF, RPC, P2P and SPV,
freezes the v0.7.x protocol surface and adds the audit/verification process
and testnet operator software described above. It does not change
transaction/block encodings, the P2P wire format, the RPC API version, the
storage schema, the wallet-file format or the underlying CLSAG/Bulletproof
constructions from v0.6.0. **No external audit was performed.** To report a
security defect, follow [BUG_BOUNTY.md](BUG_BOUNTY.md) /
[docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md) (GitHub Security Advisory or
`security@kostacon.org`) and do not open a public issue first. Include the
version/commit, a reproduction on a throwaway data directory, and whether
secrets could have left the machine. Do not attach real seed phrases or
passwords.

## 6. Backups: what can go wrong and how to test yours

A `.kbackup` (`kostacon-wallet-backup`, format version 1) contains:

* format/version metadata, creation timestamp and wallet-name hint;
* the unchanged v3 encrypted wallet envelope (Argon2id + AES-256-GCM);
* a SHA-256 checksum over the envelope fields (except the checksum itself).

Import verifies format/version/cipher/KDF/checksum **before** decrypting. A bad
checksum, a future format version, a legacy bare `exportwallet` envelope passed
to `backup_import`, a wrong passphrase, or a tampered ciphertext all fail
without changing an existing wallet. AES-GCM authenticates the decrypted payload
as a second layer.

Recommended periodic drill:

1. Create a `.kbackup` to an offline location and write down its passphrase
   separately.
2. In a throwaway data directory, import it under a **different** wallet name
   and with a new wallet password. Confirm the address and, after syncing, the
   balance/history.
3. Restore from the seed phrase with an adequate `--address-gap` as a second,
   independent check.
4. Delete the temporary test directory and test backup when finished.

If you use more subaddresses than the discovery gap (default 20, maximum 500),
a default restore may not see outputs on the higher indices. Restore with a
larger gap and rescan; this is a discovery limitation, not lost coins, as long
as you still have the correct seed phrase. A non-zero start height can miss
outputs created earlier; use `0` for a full scan when unsure.

A watch-only RPC wallet is not a backup and cannot restore spending ability.
Node datadir backups (schema v4 `chain.sqlite`) are separate from wallet
backups; take one before the schema migration (section 5 and
[docs/MIGRATION.md](docs/MIGRATION.md)).

## 7. If something is compromised

**Device lost/stolen or malware suspected**

1. On a different, trusted machine, restore the wallet from the seed phrase.
2. Create a new wallet/seed phrase and move testnet funds there (do not reuse
   the old seed phrase if it may have been exposed).
3. Treat the old wallet as compromised: do not use it to receive or send
   anything of value. Testnet coins have no intended real value, but your
   addresses, balances and metadata may still be sensitive.
4. On the compromised machine, do not type seeds or passwords; if you must
   inspect the old data directory, copy only the encrypted wallet/`.kbackup`
   files to trusted media for analysis.
5. If a backup file and its passphrase were both exposed, abandon that backup.

**Seed phrase exposed** (screenshot, chat, cloud note, shoulder surfing)

* Assume all keys derived from it are compromised. Create a fresh wallet with a
  new seed and transfer any testnet funds; stop using the old addresses.
* The wallet cannot "revoke" a seed phrase or freeze an address. There is no
  recovery service. Changing the wallet password does **not** change the seed or
  addresses and does not protect against an attacker who already has the seed.
* If the exposure was only a wallet password (seed not exposed), change the
  password in Settings/`change-password` on a trusted machine and consider
  re-encrypting from a fresh backup. If the encrypted wallet and weak password
  were both exposed, prefer a new seed.

**View key exposed** (watch-only RPC key leaked, watch-only node compromised)

* A view key lets the holder see every incoming output, its amount and its
  timing for the watched addresses. It does **not** let the holder spend.
* Stop using the watched addresses for privacy-sensitive receipts and move to
  fresh addresses; restart the node to clear its in-memory watch-only wallet and
  rotate the RPC token if it may have leaked. This does not protect funds if the
  spend key or seed phrase is also exposed.

**Lost seed phrase but the device or backup is intact**

* Restore from your `.kbackup` (using its passphrase) or use the encrypted
  wallet file with the wallet password. If both are gone and the seed is gone,
  the wallet cannot be recovered by anyone.
* A forgotten BIP39 passphrase is equivalent to a lost seed phrase. Watch-only
  keys and node datadirs cannot recover funds.

**Suspicious wallet/GUI/RPC behavior**

* Stop the process, disconnect it from the network, and preserve logs/data for
  diagnosis. Do not enter your seed into the suspicious interface. Report
  privately with reproduction steps and no secrets.

## 8. Safe operating checklist

- [ ] Download/build from a reviewed commit or release; verify the version
      (`0.7.0`), SHA-256 checksum and testnet-only banner; confirm the daemon
      reports protocol `0.7.0` and RPC API v4.
- [ ] Before upgrading a v0.5.x datadir, back it up (including
      `chain.sqlite-wal` and `chain.sqlite-shm`); the schema v3 -> v4 migration
      is explicit and one-way, and v0.5.x cannot open schema 4. v0.6.x datadirs
      upgrade to v0.7.0 without a schema migration.
- [ ] If you operate the v0.7.0 testnet services, keep node RPC private
      (faucet calls `sendtoaddress`), run faucet/explorer behind TLS, set a
      strong unique node wallet password and never expose the RPC token; treat
      `seed*.testnet.kostacon.org`/faucet/explorer hostnames as reserved
      defaults unless you have deployed and health-checked them yourself.
- [ ] Choose the ring size deliberately: default 16; ring 8 is a smaller
      anonymity set; rings 17..=32 require v0.7.0+ validators. Decoys and ring
      size are wallet policy, not consensus-enforced.
- [ ] Do not rely on cover traffic for anonymity: it is off by default, requires
      a feature-enabled build and `--cover-traffic`, costs fees and is tested
      only against default 1-KST wallet self-transfers.
- [ ] Treat view keys as sensitive; a watch-only balance is gross, can overstate
      funds and cannot be spent; watch-only state is in-memory only and is not a
      hardware wallet.
- [ ] Never reuse the public devnet password or devnet seed for a wallet you
      care about; keep the devnet RPC on loopback.
- [ ] Use a dedicated data directory for experiments; back up the seed first.
- [ ] Use a unique strong wallet password and a different backup passphrase.
- [ ] Keep the node RPC bound to loopback or protect it with the bearer token
      and TLS/mTLS; never port-forward the RPC or the GUI.
- [ ] Verify the recipient address in full before typing `SEND`.
- [ ] Keep auto-lock enabled in shared/untrusted physical environments.
- [ ] Lock the wallet and close the TUI/GUI/CLI when done.
- [ ] Store seed/backup copies offline, separate from their passphrases.
- [ ] Rehearse restore before you need it.
- [ ] Remember: testnet only, no real funds, no external audit and no
      machine-checked proof of v0.7.0 (0 proven; 4 Kani obligations `NotRun`);
      a separate independent audit is required before mainnet. See
      [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).
