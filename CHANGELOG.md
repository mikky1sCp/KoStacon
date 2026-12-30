# Changelog

All notable changes to KoStacon are recorded here. Severity uses
Critical / High / Medium / Low. "Test" names are Rust test functions or CI
checks that fail if the regression returns.

## [0.5.0] — 2026-12-30 — Wallet & UX Release

No protocol, transaction/block format, cryptography, P2P wire, storage schema,
wallet-file format or existing RPC API change. `PROTOCOL_VERSION` remains
`0.3.0`, P2P protocol 3, RPC API version 3, schema `"3"` and wallet file v3.
The software version is `0.5.0`; the daemon agent string is `kostacond/0.5.0`
and the SPV agent string `kostacon-spv/0.5.0`. This remains a **testnet-only**
release and is not audited for real funds.

### Added

* **`kostacon-wallet-core`** — shared local wallet engine used by every new
  frontend. It composes the unchanged `kostacon-wallet` crypto/wallet layer and
  adds: create/open/lock/unlock sessions, multi-wallet directories, current and
  new subaddresses, local chain sync over JSON-RPC with a reorg-safe block
  cache, balance/history, local transaction building and broadcast, rescan
  progress, checksummed backup export/import, mnemonic restore with birth
  height/address gap, password change, per-wallet address book, settings,
  zeroized/redacted session secrets, configurable auto-lock, payment URI
  parser/builder, local QR encoder, send/password/mnemonic validation and
  EN/RU Fluent catalogs.
* **`kostacon-wallet-cli`** — scriptable clap commands plus a REPL with
  first-run onboarding, command completion, optional ANSI colour, tables,
  progress bar and `--json`. Commands: `create`, `open`, `close`, `lock`,
  `unlock`, `wallets`, `balance`, `address`, `subaddress new|list`, `history`,
  `send`, `rescan`, `export`, `import`, `backup`, `contacts
  add|list|edit|remove|import|export`, `settings`, `change-password`, `delete`,
  `repl`.
* **`kostacon-wallet-tui`** — interactive terminal wallet with Dashboard, Send,
  Receive (terminal QR), History, Subaddresses, Contacts, Settings, Help,
  lock/unlock and onboarding screens; keyboard navigation with on-screen hints.
* **`kostacon-wallet-gui`** — local loopback web GUI (embedded HTML/CSS/JS SPA
  served on `127.0.0.1` with a per-run token) with onboarding, dashboard,
  send/review, receive QR, history filters/export, subaddresses, contacts,
  settings, help, dark/light themes, EN/RU localization, auto-lock, backup and
  seed-export flows.
* **QR/URI** — `kostacon:<address>?amount=<KST>&token=kst&label=<name>&message=<text>`
  with strict validation (address checksum, 8-decimal KST, native `kst` token
  only, duplicate/unknown parameters rejected, UTF-8 labels/messages) and a
  dependency-free QR Model 2 encoder (byte mode, EC level M, versions 1–40),
  verified against reference encoder matrix hashes.
* **Backup/restore** — `.kbackup` documents in the `kostacon-wallet-backup`
  version 1 format: encrypted v3 wallet envelope + SHA-256 envelope checksum +
  explicit format/version checks. Import verifies before decrypting/replacing.
  Full cycle tests: create → backup → delete → import → compare balance/history.
* **Onboarding/help** — first-run create/restore flows, seed explanation and
  warning, password-strength meter, auto-generated seed backup gate with
  "saved on paper" acknowledgement, built-in Help in TUI/GUI, CLI help.
* **Security UX** — zeroizing session passphrase and seed-export buffers,
  redacted `Debug`, no plaintext password on disk/logs, no seed in QR/URI/
  settings/meta, configurable auto-lock, `SEND`/`SHOW SEED`/`BACKUP`/`DELETE`
  confirmations, clipboard warnings, file exports mode 0600 on Unix, loopback
  GUI token/Host/Origin/CSRF/CSP protections.
* **RPC v3 UX methods** — `contacts_add`, `contacts_list`, `contacts_edit`,
  `contacts_remove`, `backup_export`, `backup_import`, `seed_export`. The new
  secret-bearing methods are added to `ADMIN_METHODS`. `help` gains a
  `v3_ux_additions` list. Existing methods and `api_version: 3` are unchanged.
* **Tests** — wallet-core unit/property/integration suites (funded deterministic
  chain, full lifecycle, backup tamper/version/password, auto-lock, zeroized
  redaction, forms, URI, QR reference vectors, Fluent catalogs, RPC client);
  CLI black-box binary scenarios; TUI headless/component/scenario tests; GUI
  server/API and frontend asset tests; node RPC tests
  (`crates/kostacon-node/tests/ux_rpc.rs`); URI property suite.
* **Documentation** — rewritten README, new [USER_GUIDE.md](USER_GUIDE.md) and
  [SECURITY.md](SECURITY.md), updated [docs/RPC.md](docs/RPC.md), v0.5.0
  changelog, GUI screenshots and TUI demo (see `docs/DEMO.md`), archived
  v0.4.0 README.
* **CI** — formatting, clippy (`-D warnings`), existing feature/property matrix,
  new wallet-core `--features test-support` and GUI test entries, a
  Ubuntu/macOS/Windows build check for all three UX binaries, the retained
  v0.4.0 coverage gate for protocol/crypto/node/storage/SPV/low-level wallet
  crates, and a separate informational UX coverage report.

### Changed

* Workspace software version `0.4.0` → `0.5.0`; `kostacond` agent and SPV agent
  strings updated. Protocol/API/schema constants are untouched.
* `ADMIN_METHODS` (additive) now also lists `backup_export`, `backup_import`,
  `seed_export`. Operators who enable `--require-mtls-admin` must present a
  client certificate for these, just like `getseed`/`exportwallet`.
* README was rewritten for the UX release; the v0.4.0 README is preserved at
  `docs/README_v0.4.0.md`.

### Fixed

* **[Low, address book/UX]** Contact ids skipped after reopening a
  `contacts.json` (the next-id field was incremented again on load). Reopening
  now preserves the next id; regression tests cover add → reopen → add
  (`contacts::tests::add_edit_remove_roundtrip` and the RPC contacts test).

### Security notes

* No new cryptographic invariants were introduced. The low-level
  `kostacon-wallet` encryption/derivation/transaction-builder code was not
  modified.
* UX security tests cover redacted secrets, zeroized session wrappers,
  auto-lock, absence of passwords/seeds in the data tree, backup tamper/
  version/wrong-password handling, confirmation gates and loopback GUI auth/
  Host checks. See `SECURITY.md` §5 for the threat/control table.

### Verification status

Run locally in the offline preparation environment (final v0.5.0 tree):

* `cargo test --offline --locked --workspace --all-targets` → **336 passed,
  0 failed** (46 test binaries/groups, including wallet-core integration via
  dev-dependency feature unification, CLI black-box scenarios, TUI headless
  flows, GUI server/API tests and the node UX RPC suite);
* `cargo test --offline --locked -p kostacon-wallet-core --features test-support`
  → 43 unit + 6 URI/QR property + 7 funded-chain integration tests passed;
* `cargo clippy --offline --locked --workspace --all-targets --all-features --
  -D warnings` → passes; `cargo fmt --all -- --check` → passes;
* `python scripts/check_lockfile.py` → all 13 workspace packages at `0.5.0`,
  serde pin/lock consistent;
* GUI screenshots were captured from the real `kostacond` +
  `kostacon-wallet-gui` + headless Edge run, and the TUI GIF was generated from
  real headless `App::render` frames (`docs/DEMO.md`).

Local Cargo did not have `cargo-llvm-cov`, so coverage/mutation/fuzz numeric
results are not claimed here; CI/nightly artifacts produce them. The v0.4.0
security coverage gate is retained for the protocol/crypto/node/storage/SPV/
low-level-wallet crates; UX crates have a separate informational coverage job.

### Notes / known limitations

* The offline cache did not contain `ratatui`, `crossterm`, `egui`, `qrcode` or
  `rustyline`. The TUI therefore uses the cached `console` crate plus a local
  ANSI renderer, the GUI is a local loopback web app (no egui/tauri), and the
  CLI uses `clap` + `dialoguer`. This is a deliberate, documented stack
  deviation, not a stub: all declared workflows are implemented and tested.
* Restoring from a seed discovers outputs only on allocated addresses within the
  configured gap (default 20 subaddresses + main, maximum 500). Addresses beyond
  the gap require a larger gap or an explicit rescan after allocation.
* The local wallet sync fetches active-chain blocks and keeps them in memory
  for the session; this is intended for the small testnet chain of v0.5.0, not
  a pruned/light-client production wallet.
* Tokens, contracts, NFTs, governance, mobile, hardware wallets, cloud sync,
  telemetry and exchange-rate services remain out of scope.

## [0.4.0] — 2026-12-30 — Test Coverage & Hardening

No protocol, transaction/block format, RPC API, P2P wire protocol, storage
schema or wallet format change. `PROTOCOL_VERSION` remains `0.3.0`, P2P
protocol 3, RPC API 3, schema `"3"` and wallet file v3. The software version is
`0.4.0`; the daemon agent string is `kostacond/0.4.0`.

### Fixed

* **[High, build/reproducibility]** Offline build could not resolve the
  workspace. No `Cargo.lock` was committed and the pinned
  `serde = "=1.0.229"` was yanked from crates.io, so a clean offline build
  failed before compiling any crate. Updated the pin to the available
  `1.0.230`, committed `Cargo.lock`, and made CI use `--locked` for tests,
  checks, coverage and load builds. Regression check:
  `scripts/check_lockfile.py` (CI `fmt` job) fails if the lockfile is missing,
  the serde pin and lock disagree, or a workspace package version is not
  locked; all CI cargo jobs also use `--locked`. No protocol/API impact.
* **[Low, decoy selection/numerical]** Gamma weights underflowed to zero for
  old mature outputs. `gamma_pdf` computed `exp(log_p)` without handling
  underflow; at `k = 19.28` the weight became exactly `0.0` around age 830,
  so `select_decoys` silently dropped mature outputs from the eligible pool.
  A finite log-density now clamps to the smallest positive `f64`, preserving
  strict positivity and the documented gamma support. Regression tests:
  `old_mature_decoy_weights_do_not_underflow_to_zero`,
  `prop_mature_weights_are_positive_finite_and_bounded`. Probability of such
  outputs being selected remains numerically negligible; no protocol change.
* **[Medium, P2P privacy/DoS]** Malformed `.onion` peer names fell through to
  DNS resolution. `is_valid_peer_addr` only special-cased syntactically valid
  v3 onion hosts; an invalid `.onion` label was treated like a clearnet DNS
  name, causing a resolver lookup (potential leak/stall) instead of a local
  rejection. Any host ending in `.onion` is now accepted only if it is a
  valid v3 onion and onion support is enabled; no DNS is attempted otherwise.
  Regression test: `prop_invalid_onion_labels_are_rejected`. No protocol/API
  change.

### Added

* Shared `kostacon-test-utils` crate with `TestFixture`, `MockStorage`,
  `MockTransport`, `PropertyTestHarness`, `FuzzCorpus` and contract tests.
* Property suites: crypto hardening (13), consensus (8 default + 5 PoUW),
  core parsers (10), P2P/onion parsers (10), decoy (11 properties + 5
  statistical/regression tests).
* Differential verifiers for CLSAG, Bulletproofs, Pedersen and Schnorr
  (independent equation-level implementations, valid + tampered cases).
* Regression/security integration tests for ring policy (8/16 accepted, 1/32
  rejected), duplicate ring members, forged range/fee/balance, mempool
  key-image double spend, extra coinbase, bad Merkle root, wrong difficulty
  and timestamp, RPC method registration and malformed params.
* Fuzz targets for RPC, storage, SPV and `.onion` (alongside existing
  tx/block/frame), deterministic 1,000-seed-per-target corpus generator and
  nightly one-hour fuzz jobs.
* `cargo-llvm-cov` coverage workflow with line/branch/function gates and
  Codecov badge/upload; `cargo-mutants` nightly campaigns with a >= 80% score
  gate; bounded release load job.
* `docs/TEST_PLAN.md`; updated invariant, traceability, threat-model and audit
  package documents for v0.4.0.

### Verification status

Local offline verification: full workspace tests (**162 passed, 0 failed**),
feature-gated suites and new hardening/property/differential tests pass;
rustfmt/clippy pass locally and run in CI.
Coverage, mutation and fuzz-campaign numeric results are produced only by the
nightly/CI jobs and are not claimed here. See `docs/TEST_PLAN.md` §2.

## [0.3.0] — Audit-ready release candidate

See the v0.3.0 audit package in `docs/AUDIT_PACKAGE.md` and
`docs/MIGRATION.md`. Major features: gamma decoys, Dandelion++ epochs,
optional Tor transport, matmul PoUW, persistent finality halt, SPV client,
RPC API v3 TLS/mTLS and storage schema v3.
