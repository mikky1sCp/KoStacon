# Changelog

All notable changes to KoStacon are recorded here. Severity uses
Critical / High / Medium / Low. "Test" names are Rust test functions or CI
checks that fail if the regression returns.

## [0.8.0] - 2027-01-02 - Distribution & Onboarding Release

**UNAUDITED TESTNET ONLY; NOT FOR REAL FUNDS; NO EXTERNAL AUDIT.** v0.8.0 is
the distribution, onboarding and signed-update release. It keeps the v0.7.0
protocol surface frozen (`PROTOCOL_VERSION` `0.7.0`, TX v3, block v3, P2P 3,
RPC API v4 accepting v3, storage schema `"4"`, wallet file v3) and changes only
the software/package version to `0.8.0`. It adds a release-signing/update crate
and launcher, signature-verifying one-line installers, native package recipes,
Docker image naming, expanded doctor/version UX, GUI onboarding polish,
rewritten user documentation and a static landing/status site. It adds **no**
tokens, smart contracts, VM, NFTs, governance, telemetry, cloud services,
mobile client, hardware-wallet support or mainnet mode. No external audit was
performed for this release.

### Added

* **`kostacon-dist` crate + binaries** - single source of release identity
  (`ReleaseInfo`, software `0.8.0`, frozen protocol `0.7.0`, `audit: unaudited`),
  minisign-compatible Ed25519 signing/verification (`ED` prehashed and legacy
  `Ed`), `kostacon-release` keygen/sign/verify helper, signed update manifest
  schema 1 validation, and pinned release public key
  [`keys/release-key.pub`](keys/release-key.pub) (key id `1B0AB5CC79516745`).
  Tests cover signature-before-parse verification, malformed/traversal/HTTP
  manifest rejection, protocol-mismatch refusal, channel/version decisions.
* **Unified `kostacon` launcher** - opens the GUI by default; dispatches
  `doctor`, `node`, `cli`, `tui`, `gui`, `devnet`, `update`, `verify`,
  `version`/`--version` and `help`, resolving sibling binaries in the install
  directory. `--version` prints software/protocol/schema/channel/audit status
  and the testnet warning.
* **Signed updates with rollback** - `kostacon update check|apply|auto|
  verify-manifest` fetches a signed `update-manifest.json`, verifies the
  signature with the key compiled into the client before trusting any field,
  verifies every artifact's SHA-256 and size, health-checks staged binaries with
  `--version`, replaces files atomically with `.bak` backups and rolls every
  file back on failure. Windows self-replacement uses a detached helper. Plain
  binary filenames and HTTPS/loopback/file URLs are enforced; manifests with a
  different protocol identity are refused for in-place update. Auto-updates are
  opt-out via `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1`, or the persisted
  GUI setting `auto_update=false`; `update auto` respects the setting.
* **Signature-verifying one-line installers** - `install.sh` and
  `install.ps1` support `--version`, `--component node|wallet|cli|all`,
  `--dry-run`, `--bin-dir`, `--base-url`, `--no-modify-path` / `-NoModifyPath`,
  are idempotent, verify `SHA256SUMS.minisig` **before** trusting checksums,
  verify the archive SHA-256, fail closed if signature/checksums are missing,
  and bootstrap a pinned official minisign v2.0.1 verifier with pinned SHA-256
  hashes only when `minisign` is absent. `KOSTACON_RELEASE_PUBLIC_KEY` allows a
  warned test/rotation override. `install.bat` wraps `install.ps1`.
* **Native packaging recipes (`packaging/`)** - Windows WiX v5 `.msi` builder
  with optional Authenticode (`KOSTACON_WINDOWS_CERT_PFX`/password) and
  portable `.zip` via `package_release.py`; macOS `KoStacon Wallet.app` +
  `KoStacon Node.app` app bundles, `.dmg` builder with optional Developer
  ID/notarization credentials, and Homebrew formula generator; Linux `.deb`,
  `.rpm`, AppImage builders with hardened `kostacond.service` systemd unit,
  desktop entry/icons, wrapper scripts disabling self-update; Winget and Scoop
  manifest generators. Publishing to external indexes/taps remains a separate
  maintainer step.
* **Docker distribution** - official image names `kostacon/node:0.8.0` and
  `kostacon/wallet:0.8.0` (plus compatibility testnet tag), images include the
  unified launcher and sibling binaries, run as UID/GID 10001, and bind RPC to
  loopback by default. `docker-compose.yml` and `docker-compose.testnet.yml`
  use the new names; no image is auto-pushed by Compose.
* **Expanded `kostacon-doctor`** - JSON/human reports include software version,
  frozen protocol, channel, audit status, install directory, installation
  checks, version consistency, node connectivity, chain state, optional signed
  update check (`--check-updates`, disabled by `KOSTACON_NO_AUTO_UPDATE=1`) and
  prioritized recommendations; new `--install-dir` flag.
* **GUI onboarding and accessibility polish** - welcome/create/restore/connect
  flow, seed explanation and confirmation, password-strength feedback, local
  devnet start or connect-to-testnet step, address/balance/faucet guidance,
  first-transaction checklist, persistent testnet banner, one-click local
  faucet request (10 test KST), human-readable errors with localized
  "What to do?" hints, English/Russian Fluent strings, dark/light theme and
  100-200% UI scaling for high-DPI/4K displays. Settings gained the persisted
  automatic-update opt-out (`auto_update`).
* **Release pipeline** - GitHub Actions `release` workflow builds archives for
  Windows x64, macOS x64/arm64 and Linux gnu/musl, builds the `.msi`, `.dmg`,
  `.deb`, `.rpm`, AppImage and Docker images, merges and signs `SHA256SUMS`
  (`minisign`-compatible), generates signed per-binary `update-manifest.json`
  assets, optionally pushes Docker images when registry secrets exist, and
  publishes a GitHub Release. CI gained `install-test` clean-runner smoke tests
  for Ubuntu/macOS/Windows (signature verification, checksum tampering, missing
  signature, component selection, idempotent re-run), an update-manifest
  generation/verification job, a docs/site job, and a Pages deployment workflow
  for `website/` plus the root install scripts.
* **Documentation and site** - rewritten [README.md](README.md),
  [QUICKSTART.md](QUICKSTART.md), [USER_GUIDE.md](USER_GUIDE.md),
  [FAQ.md](FAQ.md), [SECURITY.md](SECURITY.md), new
  [TROUBLESHOOTING.md](TROUBLESHOOTING.md),
  [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md) and
  [RELEASE_NOTES_TEMPLATE.md](RELEASE_NOTES_TEMPLATE.md); static landing/status
  pages under [`website/`](website/README.md) with offline link checker and
  status-logic tests; release archive packaging includes `kostacon` and
  `kostacon-release`.

### Changed

* Workspace/package version advanced from `0.7.0` to `0.8.0`; protocol, RPC,
  storage and wallet format versions are unchanged. Release assertions in
  tests and CI now check software `0.8.0` while protocol assertions remain
  `0.7.0`.
* `kostacon-testnet` reports the frozen protocol identity `0.7.0`
  independently of the software version; node CLI/tests use the package
  version for software checks.
* Doctor and wallet GUI settings JSON gained compatible optional fields
  (`auto_update`, default true); older settings files load unchanged.
* Release packaging script now builds and ships `kostacon` and
  `kostacon-release`, copies user docs and installers, and records release
  identity metadata in `RELEASE.txt`. Added `scripts/update_manifest.py` for
  signed per-binary update assets.

### Fixed

* `kostacon update verify-manifest` remains available even when automatic
  updates are disabled by `--no-auto-update` or the environment variable.
* Installer paths avoid non-ASCII output and continue to fail closed on missing
  checksum/signature files; macOS/Linux minisign bootstrap extracts the
  verified official archive layout.

### Notes and limitations

* Native installer generation (WiX `.msi`, macOS `.dmg`, `.deb`/`.rpm`/
  AppImage, Docker builds) runs in CI with the corresponding native tools and
  is **not** executed by a plain unit-test run; Authenticode/notarization are
  applied only when the release repository secrets with certificates exist.
  Without them the artifacts are explicitly unsigned (see
  [SECURITY.md](SECURITY.md) and [TROUBLESHOOTING.md](TROUBLESHOOTING.md)).
* Public testnet seed hostnames remain reserved defaults, not verified live
  services; the supported reference testnet is the local Docker rehearsal.
* No external audit was commissioned; the release remains unaudited testnet
  software and is not suitable for real funds.

## [0.7.0] - 2027-01-01 - Audit & Stabilization Release

**UNAUDITED TESTNET ONLY; NO EXTERNAL AUDIT.** v0.7.0 is an audit-readiness,
stabilization and public-testnet-software release. It fixes eight
internal-review findings (AUD-001..AUD-008), adds the `kostacon-audit` honesty
gate and formal-verification register, ships the `--network testnet` preset
with built-in seed/DNS defaults and the `kostacon-faucet`, `kostacon-explorer`
and `kostacon-testnet-health` binaries plus a Docker rehearsal, freezes the
protocol surface for v0.7.x, and updates test/CI/docs/packaging gates. It adds
**no** tokens, smart contracts, VM, NFTs, governance, proof aggregation,
algebraic batching, GPU acceleration or hardware-wallet implementation.

Release identity: workspace/software version `0.7.0`; `PROTOCOL_VERSION`
`0.7.0` (human-readable identity only); `TX_VERSION` 3, `BLOCK_VERSION` 3 and
`P2P_PROTOCOL_VERSION` 3 unchanged; RPC API v4 (`SUPPORTED_API_VERSIONS =
[4, 3]`); storage schema `"4"`; wallet file v3. **No audit finding required a
schema or RPC API migration.** v0.6.x datadirs open unchanged. See
[PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md) and
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md).

### Added

* **Audit-readiness crate (`kostacon-audit`)** - `AuditScope::v070()` covers
  cryptography, consensus, P2P, SPV, transaction policy, storage, RPC and the
  new testnet services. `AuditReport::unaudited_v070()` records
  `AuditStatus::NotCommissioned`, no auditor/report URL, posture
  `UnauditedTestnet`, the eight internal findings as `Fixed` with regression
  test names, and the fail-closed gate. `FormalVerificationHarness::v070()`
  registers FV-01..FV-08 (4 test-backed `HypothesisPassed`, 4 Kani
  `NotRun`, `is_fully_machine_checked() == false`). Tests assert the release
  identity and that an audited claim fails closed.
* **Audit/verification documents** - [docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md)
  (internal findings and honest external status), 
  [docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md) (obligations,
  inline Kani harnesses, non-applicability of Prusti and fallbacks), 
  [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md) + [BUG_BOUNTY.md](BUG_BOUNTY.md)
  (scope/process/safe harbor), [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md)
  + [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md), and updated
  [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) that states no external audit
  occurred.
* **Public testnet software (`kostacon-testnet`)** - compiled-in seed/DNS
  defaults (`seed1/2/3.testnet.kostacon.org:18080`,
  `seed.testnet.kostacon.org:18080`) with `KOSTACON_TESTNET_SEEDS` override and
  validation without DNS resolution; `kostacond --network testnet` selects the
  testnet datadir and built-in seeds (explicit `--seed`/datadir win;
  `--network mainnet` is rejected as testnet-only). New binaries:
  `kostacon-faucet` (private node RPC, address validation, per-address
  cooldown, hourly global cap, reserve-before-send state with rollback on send
  failure and fail-closed corrupt state), `kostacon-explorer` (read-only chain
  RPCs, strict selector/txid validation, response allowlist, no wallet/balance
  RPCs), `kostacon-testnet-health` (HTTP `/health`, height/peer/protocol/halt
  checks, JSON output, 0/1/2 exits). Hostnames are reserved defaults, **not
  verified live services**.
* **Docker testnet rehearsal** - `docker-compose.testnet.yml` and
  `docker/Dockerfile.testnet`: three loopback-published seed nodes plus faucet
  and explorer with throwaway local credentials; `--bootstrap-blocks` is
  documented as startup-only local rehearsal mining.
* **v0.7 regression suites** - `crates/kostacon-core/tests/v7_mempool_hardening.rs`
  (AUD-001..AUD-004), `crates/kostacon-net/tests/frame_bound_probe.rs` (frame
  bounds/preallocation), `kostacon-audit` gate/register tests,
  `kostacon-testnet` config/faucet/explorer/health/HTTP tests, RPC batch/
  connector/deadline/admin tests, SPV cache/timestamp/duplicate-ring tests,
  and node `--network testnet` preset tests.
* **CI/nightly** - CI `v7_depth` job (v7 mempool/frame/audit/testnet/RPC/SPV
  regression commands and version pins); nightly `formal` Kani job (defined but
  not executed in this environment); release packaging includes the three new
  testnet binaries and new documents.
* **Testnet operator runbook** - [docs/TESTNET.md](docs/TESTNET.md) covers
  one-line startup, Docker rehearsal, faucet/explorer/health usage, trust
  boundaries, public deployment checklist and recovery.

### Fixed (internal review findings; tests are regression evidence)

* **[High, core/mempool] AUD-001** - RBF replacement capacity eviction could
  leave partial mutations. Capacity evictions are planned before mutation and
  replacement commits atomically; failure keeps the original and mapping
  (`rbf_byte_capacity_eviction_failure_keeps_original_and_mapping`).
* **[Medium, core/mempool] AUD-002** - Persisted RBF replacement history was
  unbounded. Added `MAX_RBF_HISTORY = 1024` with deterministic lexicographic
  pruning on insertion, snapshot, restore, SQLite load and file load
  (`rbf_history_is_bounded_on_snapshot_restore_and_load`,
  `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history`).
* **[Medium, core/mempool] AUD-003** - Unknown mempool snapshot versions were
  accepted on restore/load. `from_snapshot`/`restore_snapshot_at` now reject
  unknown versions without touching live state and SQLite/file loaders return
  explicit errors (`snapshot_version_is_enforced_on_load_restore_and_from_snapshot`,
  `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history`).
* **[High, core/mempool] AUD-004** - Non-empty `replaced_by` maps failed JSON
  serialization. Added a hex-string serde adapter for map keys/values on JSON
  snapshot/storage paths; in-memory types and schema v4 are unchanged
  (`rbf_history_is_bounded_on_snapshot_restore_and_load`,
  `snapshot_version_is_enforced_on_load_restore_and_from_snapshot`,
  `mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history`).
* **[High, rpc] AUD-005** - JSON-RPC batch cost, connection count and read
  deadlines were not bounded, and wallet-read methods were missing from the
  admin mTLS list. Added `MAX_BATCH_ITEMS = 64` with per-item rate-limit
  charging, `MAX_CONCURRENT_CONNECTIONS = 64`, absolute request/TLS deadlines
  (HTTP 408 on request timeout), and wallet-read methods in `ADMIN_METHODS`
  (`batch_items_are_capped_and_charged_against_the_rate_limit`,
  `mtls_is_required_for_admin_methods_only`, `jsonrpc_single_batch_and_errors`).
* **[Medium, net/protocol] AUD-006** - Untrusted frame lengths could
  preallocate, large decoded frames pinned capacity, and `Version.listen_addr`
  was unbounded. Frame readers reserve from received bytes only, release large
  buffers after decode, and `listen_addr` is bounded to 128 bytes with
  IP/onion/DNS syntax validation without resolution
  (`version_listen_addr_length_and_format_are_enforced`,
  `frame_reader_never_preallocates_from_an_untrusted_length`,
  `frame_reader_releases_a_large_buffer_after_decoding`,
  `worst_case_block_fits_in_frame_limit`).
* **[Medium, net/transport] AUD-007** - Gossip/`ListenAddr` validation resolved
  attacker-chosen hostnames, enabling DNS lookups and per-IP-limit aliasing.
  Gossip now accepts only IP literals and valid v3 `.onion` addresses;
  hostnames remain only for operator seeds and syntactically valid listen
  announcements (`host_port_and_onion_validation`).
* **[High, spv] AUD-008** - The verified-proof cache could return success
  before re-verifying the Merkle branch/index/count. The cache is now consulted
  only after txid binding, header lookup and full Merkle verification; SPV also
  rejects future timestamps beyond the drift bound and duplicate ring members
  (`spv_syncs_headers_fetches_proof_and_recognizes_confidential_output`,
  `spv_header_rejects_timestamp_beyond_future_drift_bound`,
  `spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set`).

### Changed / gates

* Coverage gate thresholds in `scripts/check_coverage.py` raised to global
  line/branch/function `92/88/96` and `kostacon-crypto` `96/92`; mutation gate
  in `scripts/check_mutants.py` default `85`. Scripts and CI define these
  thresholds; local tool results are not claimed unless actually run (see
  Security notes).
* `scripts/check_docs.py` requires the audit/report/bug-bounty/freeze/testnet
  documents, Docker testnet files and workflows; `scripts/package_release.py`
  and `install.sh`/`install.ps1` version defaults updated to `0.7.0` and include
  `kostacon-faucet`, `kostacon-explorer`, `kostacon-testnet-health`.
* Updated v0.7.0 status/runbooks in [README.md](README.md),
  [QUICKSTART.md](QUICKSTART.md), [USER_GUIDE.md](USER_GUIDE.md),
  [FAQ.md](FAQ.md), [SECURITY.md](SECURITY.md), [docs/SPEC.md](docs/SPEC.md),
  [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md),
  [docs/INVARIANTS.md](docs/INVARIANTS.md),
  [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/TEST_PLAN.md](docs/TEST_PLAN.md), [docs/RPC.md](docs/RPC.md),
  [docs/MIGRATION.md](docs/MIGRATION.md), [docs/TESTNET.md](docs/TESTNET.md),
  [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md),
  [docs/BENCHMARKS.md](docs/BENCHMARKS.md),
  [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md) and `fuzz/README.md`.
* v0.7.0 benchmark and privacy measurements are carried forward from v0.6.0
  (no cryptographic, decoy or consensus algorithm changed); they remain
  single-host engineering/statistical evidence, not an audit.

### Security notes and verification status

* **No external audit and no machine-checked proof.** `AuditStatus` is
  `NotCommissioned`; no auditor or public report exists. Kani/Prusti were not
  run in the packaging environment; all four Kani obligations remain `NotRun`
  and `proven_count() == 0`. Property/differential/statistical suites are
  sampled evidence, not proofs.
* **No local fuzz/coverage/mutation numeric result is claimed.** The
  deterministic corpus replay/mutation test runs in the workspace suite, and
  nightly/CI workflows define fuzzing, coverage (`cargo llvm-cov`),
  mutation (`cargo mutants`) and Kani jobs; those tools were unavailable
  offline in packaging.
* **Verification performed for this tree:** `cargo test --offline --locked
  --workspace --all-targets` (log noted in release packaging) after the
  mempool/storage RBF serialization fix; `python scripts/check_docs.py`;
  `python scripts/check_lockfile.py`. Run `cargo test -p kostacon-audit` and
  the v0.7 suites listed above for the same checks in CI.
* **Testnet-only:** public testnet seed/faucet/explorer hostnames are
  reserved defaults and not verified live; local Docker rehearsal is the
  reproducible reference. Ether way, coins have no real value.
* **Protocol freeze:** v0.7.x changes to frozen formats require an explicit
  hard fork and CHANGELOG entry; see [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md).

## [0.6.0] - 2026-12-31 - Protocol Depth & Hardening Release

**Testnet only; no external audit.** v0.6.0 deepens protocol policy and
hardening: variable ring sizes, wallet-driven calibrated decoy selection,
one-time subaddresses, parallel batch verification, a persistent mempool with
RBF, peer scoring/rate limiting/bans, watch-only wallet RPCs, SPV proof
validation and header pipelining, opt-in cover traffic and storage schema v4.
It adds no new asset types, tokens, contracts, VM, NFTs or governance. It does
not implement proof aggregation, algebraic batch verification, GPU acceleration
or a hardware wallet.

Release identity: workspace/software version `0.6.0`; `PROTOCOL_VERSION`
`0.6.0` (raised from `0.3.0` as a human-readable protocol identity, not a
wire-format change); `TX_VERSION` 3, `BLOCK_VERSION` 3 and
`P2P_PROTOCOL_VERSION` 3 unchanged, so v0.5.x peers remain wire-compatible;
RPC API v4 with v3 compatibility (`SUPPORTED_API_VERSIONS = [4, 3]`); storage
schema `"4"` with an additive in-place `migrate_v3_to_v4`; wallet file v3
unchanged. Daemon agent string `kostacond/0.6.0`; SPV agent string
`kostacon-spv/0.6.0`.

Consensus now accepts ring sizes `8..=32` (v0.5.x accepted at most 16), so a
transaction with 17..=32 ring members needs v0.6.0+ validators; ring 16 and
below remain accepted by v0.5.x. Decoy-selection changes are wallet-side policy
only and are not enforced by consensus. **A separate independent audit of the
cryptographic changes (batch verification, SPV proof validation) and of the
decoy-selection and ring changes is required before any mainnet
consideration.** See [SECURITY.md](SECURITY.md) and
[docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md).

### Added

* **Variable ring sizes** - consensus accepts any per-input ring size in
  `8..=32`, signalled implicitly by `TxInput::ring.len()`; the transaction
  encoding is unchanged. The wallet default stays 16, the offered presets are
  8/16/32, and the wallet file stores the configured size (`setringsize` RPC
  and `Wallet::set_ring_size`). On a young chain the wallet degrades to the
  largest ring it can fill from mature candidates (clamped to `8..=32`) and
  errors only when fewer than 8 members exist; it never goes below 8. Ring 8 is
  consensus-valid but is a smaller anonymity set than the default 16.
* **Wallet-driven, calibrated gamma decoy selection** -
  `DecoyPolicy::calibrate` fits `Gamma(k, theta)` to the mature output-age
  distribution by method of moments (at least 256 outputs; static defaults
  below that), then samples an age from the calibrated density over the
  available ages and a uniform output within the chosen age bucket. The minimum
  decoy age is 10. The temporal window caps ages at
  `max(10, next_height / 10)` plus a per-input jitter uniform in `0..=32`;
  if the window cannot supply enough candidates the policy falls back to the
  uncapped calibrated law. `Wallet::build_transaction` now uses this
  calibrated policy; the legacy `select_decoys` helper remains only for tests
  and property tests. The cap, jitter and calibration are wallet policy, not
  consensus rules: the node only requires ring members to exist, be unlocked
  and be unique. Tests: 100,000-sample chi-square and KS comparisons of sampled
  ages against the actual output-age law, plus 4,096-subaddress
  linkability/uniformity checks (see
  [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md)).
* **One-time subaddresses** - `Wallet::allocate_one_time_subaddress` hands out
  a fresh per-index subaddress (index 0, the main address, is rejected by the
  one-time API). Every index derives its own view and spend keys, and
  subaddresses share no public key material with the main address or with each
  other, so a fresh index can be used per invoice. Address format, scan key
  derivation and the wallet-file format are unchanged.
* **Parallel batch verification** - `kostacon-crypto` adds
  `verify_clsag_batch` / `verify_range_batch`, the `BatchVerifier` trait with
  `ClsagBatchVerifier` and `RangeBatchVerifier`, which fan out the unchanged
  single-proof verifiers across
  `std::thread::scope` workers. A batch succeeds iff every independent
  verification succeeds (logical AND), reports the lowest failing index, and
  treats a worker panic as a failure. This is parallel fan-out, **not**
  randomized algebraic multi-scalar batching and **not** proof aggregation: the
  transaction format still carries one 672-byte range proof per output and no
  wire format changed. Criterion benchmarks cover N = 1, 10, 100 and 1000 for
  CLSAG and Bulletproofs; results are in
  [docs/BENCHMARKS.md](docs/BENCHMARKS.md).
* **Cover traffic (opt-in)** - a self-transfer emitter gated at compile time by
  the `cover_traffic` Cargo feature and at run time by `--cover-traffic` /
  `cover_traffic = true` (default off; period 60 s,
  `--cover-traffic-interval <SECS>` / `cover_traffic_interval_secs`). Each
  emission is a real self-transfer built with the same wallet transaction
  builder. The amount defaults to 1 KST (100,000,000 atomic units) and is
  configurable with `--cover-traffic-amount-atomic <N>` / config key
  `cover_traffic_amount_atomic` (`NodeService::set_cover_traffic_amount`);
  `0` makes every tick skip, and larger amounts require a correspondingly
  larger spendable balance. The reserve of `10 * MIN_FEE` is unchanged and,
  together with the fee and the amount, must remain spendable, otherwise the
  emission is skipped. `--cover-traffic` on a binary built without the feature
  is refused. A feature-gated statistical test compares default-amount cover
  self-transfers with ordinary wallet self-transfers (shape and age
  distribution); see [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and
  [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md) for the bounded claims.
* **Persistent mempool** - schema v4 adds `mempool`, `peer_scores` and
  `schema_migrations` tables. Pending transactions are saved as a versioned
  snapshot and restored at node start; the TTL (default 3600 s) keeps counting
  from the original arrival time. Expired, mined, invalid or conflicting
  entries are dropped on restore. A missing snapshot means an empty pool; a
  corrupt/truncated or unknown-version snapshot is an explicit load error that
  the node treats as an empty pool and logs. Node tests cover persistence,
  TTL/eviction after restore and crash/corrupt snapshot handling.
* **Replace-by-fee (RBF)** - RBF is a mempool policy, not a new RPC method.
  `sendrawtransaction` accepts a replacement only when exactly one pending
  transaction conflicts on key images, the replacement's key-image set is
  identical to that transaction's, and the replacement's public `fee_tier` is
  strictly higher. Exact fees are hidden, so a higher actual fee at the same or
  a lower public tier cannot replace. A successful replacement removes the old
  pending entry and retains the old-to-new txid mapping in the persisted
  mempool snapshot; a failed replacement leaves the old entry intact.
* **Peer scoring, bans and per-connection rate limiting** - a per-address
  reputation table in `kostacon-net` (new peer starts at 100, cap 200; valid
  message +1; handshake failure -10; malformed/invalid data and rate-limit
  excess -25). A score at or below 0 bans the address for 3600 s; the network
  loop records valid-message, handshake-failure and rate-limit events. Each
  connection has a token bucket (default 200 messages/second, burst 400);
  exhausting it counts the message, records a rate-limit event and closes that
  connection. Scores and bans are persisted in the schema v4 `peer_scores`
  table (written on explicit bans and disconnects) and loaded when the network
  attaches at startup. New RPCs: `getpeerscores` and the admin/mTLS-gated
  `banpeer` (the admin list now also includes `createwatchwallet`). A ban
  refuses new inbound connections; it does not force-close existing ones.
* **Network partition/healing and DDoS integration tests** - independently mined
  forks partition and then heal to the heaviest chain and resume sync and
  transaction propagation; peer-flood tests run a real TCP connection past the
  token bucket and check disconnect, penalties and eventual ban. Local peer
  policy, scoring and rate limiting do not change the v3 wire format.
* **Watch-only wallet RPCs** - new in-memory view-key-only wallet
  (`kostacon-wallet/src/watch_only.rs`) and node methods `createwatchwallet`
  (admin/mTLS-gated), `watchonlyaddaddress`, `watchonlyoutputs`,
  `watchonlybalance` and `watchonlysend`. A watch-only wallet scans the active
  chain and reports recognised outputs and total/available/immature balance,
  but holds no spend key: it cannot create key images or determine spent status
  (`spent` is `null`, the spent balance is 0 and every recognised output counts
  as total), and can never sign or broadcast. `watchonlysend` always fails
  (`-32012`) and never builds or submits a transaction. State is in-memory only
  and is lost on restart; each address index needs its own view key. A
  watch-only balance is gross, can overstate funds and is not a spendable
  balance.
* **SPV proof validation, caching and header pipelining** - `SPVClient`
  validates a transaction's output range proofs, fee-offset range proof and
  Pedersen balance consistency (and canonical encodings) without the UTXO set;
  it still does not verify CLSAG signatures or ring-member existence/maturity.
  Verified transaction proofs are cached by txid under
  `(block_height, block_hash, merkle_root)`; a repeated tuple is reused only
  while the transaction still hashes to the requested txid. Header requests are
  pipelined: while one batch is validated the next `GetHeaders` request is
  already in flight. Benchmark over real loopback TCP: 100,000 headers accepted;
  connect + pipelined header sync 267.9 ms
  ([docs/BENCHMARKS.md](docs/BENCHMARKS.md) section 5).
* **Fuzzing** - new `batch` fuzz target asserting that the range-proof batch
  verifier's accept/reject result equals the AND of the independent verifiers
  (up to 32 proof pairs); the RPC fuzz target now also exercises the
  watch-only and peer RPC methods (`createwatchwallet`, `watchonlyaddaddress`, `watchonlyoutputs`,
  `watchonlybalance`, `watchonlysend`, `getpeerscores`, `banpeer`); the
  deterministic corpus generator was extended accordingly.
* **CI** - new `v6_depth` matrix job (batch/ring tests, PoUW matmul
  differential, mempool persistence/RBF, watch-only/restart/partition,
  feature-gated cover-traffic statistics, wallet ring/one-time subaddress/scan
  equivalence, 100k-decoy and subaddress privacy statistics, peer scoring, SPV
  integration, and a compile check with all v6 policy features) and a `benches`
  job that compiles every Criterion benchmark (core matmul, crypto batch
  verification, wallet scanning) and runs a bounded PoUW sample.
* **Documentation** - new [docs/BENCHMARKS.md](docs/BENCHMARKS.md) (methodology
  and measured results), [docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md)
  (quantitative engineering analysis, not an assurance report) and
  [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md) (design-only hardware
  signer interface planned for a later release; **no implementation in
  v0.6.0**). Updated [docs/SPEC.md](docs/SPEC.md),
  [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md),
  [docs/INVARIANTS.md](docs/INVARIANTS.md),
  [docs/TRACEABILITY.md](docs/TRACEABILITY.md),
  [docs/MIGRATION.md](docs/MIGRATION.md), [docs/RPC.md](docs/RPC.md) and
  [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md).
* **Formal-verification status** - Kani was unavailable and was not run; no
  Kani, Prusti, Creusot or other machine-checked proof exists for v0.6.0.
  Manual proof sketches were strengthened, and property, differential and
  statistical tests were added. This is documented explicitly in
  [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md) and the invariant register.

### Changed

* Workspace/software version `0.5.1` -> `0.6.0`; daemon/SPV agent strings and
  lockfile versions updated.
* `PROTOCOL_VERSION` `0.3.0` -> `0.6.0` as the human-readable protocol
  identity. `TX_VERSION` 3, `BLOCK_VERSION` 3, `P2P_PROTOCOL_VERSION` 3,
  the `/v3` chain domains, the embedded genesis and the `/v2` wallet/crypto
  domains are unchanged; the handshake still checks protocol version 3 and the
  chain id, so v0.5.x peers remain compatible.
* RPC API version 3 -> 4 (`SUPPORTED_API_VERSIONS = [4, 3]`); v3 requests keep
  working, v1/v2 requests are rejected. `help` returns `api_version: 4`,
  `p2p_protocol_version: 3` and a `v4_additions` list; the new watch-only and
  peer methods and the schema/v4 fields are additive. A v4 request sent to a
  v0.5.x server fails because that server accepts only v3.
* Storage schema `"3"` -> `"4"`: explicit, additive in-place
  `SqliteStorage::migrate_v3_to_v4` (reached through kostacond
  `--migrate-storage`) creates the new tables in one transaction and leaves
  chain, output, key-image, finality-halt and operator metadata untouched, so
  the node keeps its chain and tip and does not resync. `migrate_v2_to_v3`
  archives the v2 chain tables and now lands directly on schema 4, providing
  the v2 -> v4 path. There is no down migration; v0.5.x cannot open schema 4.
  The old pending mempool and peer reputation are not migrated (the new tables
  start empty).
* Consensus ring-size maximum 16 -> 32; the default remains 16.
* Wallet decoy selection changed from the static gamma policy to calibrated,
  age-first gamma selection with a temporal window (and a uniform output within
  the sampled age bucket). This is a wallet privacy-policy change only;
  consensus does not validate decoy ages.
* Wallet ring selection now degrades on young chains: it uses the largest ring
  it can fill from mature candidates (clamped to 8..=32) and only errors when
  fewer than 8 members can be formed; it never goes below 8.
* Node transaction validation uses the parallel batch helpers for CLSAG and
  range proofs, with per-proof AND semantics; no proof format or
  proof-verification rule changed.
* SPV clients pipeline header requests and use the verified-proof cache; none
  of this changes the `TxProof` format.
* `kostacon-test-utils` deterministic fixtures pin the legacy ring size 8;
  tests that exercise 16/32 configure it explicitly.
* Feature flags: `cover_traffic` is a real compile-time gate plus runtime
  opt-in. `batch_verify`, `rbf` and `watch_only` are compatibility feature
  names in v0.6.0 - their functionality is always compiled in; the flags are
  accepted so existing build scripts keep working.

### Fixed

* **[Low, devnet/Windows shutdown]** `kostacon-devnet down` could fail to
  remove the devnet directory on Windows when a just-killed `kostacond` still
  held file handles (`taskkill /F` can return before handles are released).
  Removal now retries sharing/lock errors for a bounded period and, under
  restricted tokens where `taskkill` does not stop the process, falls back to
  PowerShell `Stop-Process`. Non-lock errors are not retried.
* **[Test, statistical harness]** The new decoy chi-square/KS test's KS
  upper-tail helper initially doubled/clamped the statistic and reported
  p = 1.0000. It was corrected before release; this was a test-harness bug with
  no protocol impact.

### Security notes

* **No external audit and no machine-checked proof.** v0.6.0 is testnet-only.
  Kani was unavailable and not run; no Prusti/Creusot or other mechanized
  verification was performed. Assurance rests on manual proof sketches,
  property/differential tests and statistical tests
  ([docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md),
  [docs/INVARIANTS.md](docs/INVARIANTS.md)). A separate independent audit of
  the cryptographic, decoy-selection and ring changes is required before
  mainnet; mainnet is not ready.
* **Rings:** consensus now permits ring size 8, which gives a smaller anonymity
  set than the 16 default. Ring size is chosen by the wallet (8..=32) and
  carried per input; v0.5.x validators accept at most 16. Decoy calibration
  (method of moments, >= 256 outputs), the 10-block minimum, the temporal cap
  `max(10, height/10)` + jitter `0..=32` and the unbounded fallback are
  wallet policy, not consensus rules. Real spends are not age-restricted, and
  the 100k-sample decoy tests and the 4,096-subaddress test use synthetic data
  (the latter from one seed); they are evidence for the sampler and
  calibration, not a proof of anonymity on a real chain.
* **RBF and mempool persistence:** replacement requires the identical key-image
  set and a strictly higher public fee tier; because exact fees are hidden, a
  higher actual fee at the same/lower tier cannot replace. A failed replacement
  leaves the old transaction in place. The mempool snapshot persists pending
  transactions and the old-to-new txid mapping across restarts; a
  corrupt/truncated/unknown-version snapshot is treated as an empty pool and
  logged. Peer-score crash loss is bounded by the last disconnect/operator save.
* **Peer scoring/bans:** scores and bans are local policy and do not change the
  P2P wire format. Bans block new inbound connections but do not force-close
  existing ones; an attacker can reconnect from new source ports to evade an
  address-keyed ban. The per-connection token bucket and scoring are not a
  defense against a compromised local machine.
* **Watch-only:** a view key reveals every incoming output (amount and timing)
  for the addresses it watches; treat it as sensitive. Without a spend key a
  watch-only wallet cannot see spent status, so its reported balance is gross
  and can overstate funds; it cannot spend, and `watchonlysend` never builds a
  transaction. `createwatchwallet` is an admin method; watch-only state is
  in-memory only. A node watch-only wallet is not a hardware signer.
* **Cover traffic:** off by default; requires both the `cover_traffic` compile
  feature and runtime `--cover-traffic`. By default it produces a real 1-KST
  self-transfer (`--cover-traffic-amount-atomic` changes the amount in atomic
  units; `0` skips every tick) that pays fees, requires a `10 * MIN_FEE`
  spendable reserve plus the fee and the amount, and is skipped when
  underfunded or the node is finality-halted. The statistical test compares
  default-amount cover self-transfers with ordinary 1-KST wallet self-transfers
  from the same builder on small samples; it is not a guarantee of
  unlinkability or of anonymity against network or chain analysis. A
  non-default amount changes the shape being matched.
* **SPV:** now validates output range proofs, the fee-offset proof and Pedersen
  balance consistency, but still does not verify CLSAG signatures or ring-member
  existence/maturity, follows no forks and does not hide requested txids. SPV
  clients have weaker guarantees than full nodes. Verified-proof caching is
  keyed by txid under the block height/hash/merkle-root tuple.
* **Batch verification:** parallel fan-out of the unchanged verifiers; it
  preserves per-proof semantics and soundness assumptions but provides no proof
  aggregation and no algebraic batching. A worker panic is reported as a
  failure.
* **Upgrade:** schema v4 has no down migration and v0.5.x cannot open it. Back
  up the whole datadir (including `chain.sqlite-wal` and `chain.sqlite-shm`)
  before `--migrate-storage`. The wallet file remains v3 and needs no
  migration.
* **Unchanged cryptographic core:** BIP39 derivation, view/spend key
  derivation, stealth addresses, CLSAG and Bulletproof constructions, the
  Argon2id + AES-256-GCM wallet file and the v3 transaction/block encodings are
  unchanged. No new asset types, contracts, VM, NFT or governance functionality
  was added; no hardware-wallet implementation, GPU PoUW or proof aggregation
  was added.

### Verification status

Evidence is published in the repository. Final local verification on
2026-12-31: `cargo test --offline --workspace --all-features` ran 66 test
binaries/suites with **424 passed, 0 failed, 0 ignored** (including the
devnet, cover-traffic, RBF, watch-only, SPV, migration and statistical
suites); `cargo fmt --all -- --check`, `scripts/check_docs.py` and
`scripts/check_lockfile.py` pass. Coverage, mutation and coverage-guided fuzz
campaigns run in CI and were not available as local tools in this offline
environment; see the CI workflow for their commands and gates.

* Published benchmark results ([docs/BENCHMARKS.md](docs/BENCHMARKS.md), measured
  2026-12-31 on an Intel Core i3-12100 with 8 logical CPUs, Windows 10,
  rustc 1.99.1, release profile): batch verification N = 1, 10, 100, 1000
  (CLSAG ring 16 and Bulletproofs); SPV 100,000-header pipelined sync 267.9 ms;
  wallet scanning, decoy selection and load measurements. These are
  single-machine engineering measurements, not independent certification.
* Published privacy analysis
  ([docs/PRIVACY_ANALYSIS.md](docs/PRIVACY_ANALYSIS.md)): 100,000-sample
  chi-square/KS decoy-age tests and 4,096-subaddress linkability/uniformity
  tests, with the bounded claims and non-claims stated there.
* CI depth coverage: the `v6_depth` matrix job and the Criterion compile job
  described above; see [docs/TRACEABILITY.md](docs/TRACEABILITY.md) for the
  test-to-invariant matrix and evidence status.
* Formal verification: Kani was not available and was not run; no
  machine-checked proof exists. Manual proofs plus property, differential and
  statistical tests are the assurance claimed; see
  [docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md).
* Migration and compatibility matrices: [docs/MIGRATION.md](docs/MIGRATION.md).

### Notes / known limitations

* Testnet only, no external audit. Mainnet is not ready and requires a separate
  independent audit of the cryptographic (batch verification, SPV),
  decoy-selection and ring-policy changes.
* No proof aggregation: the transaction still carries one 672-byte Bulletproof
  per output. Batch verification is parallel fan-out only and its speedup
  plateaus with available cores; N = 1 is not faster.
* No GPU acceleration: PoUW matmul remains a CPU kernel; the new parallelism
  is CPU threading in batch verification, wallet scanning and SPV paths.
* No hardware-wallet implementation.
  [docs/HARDWARE_WALLET.md](docs/HARDWARE_WALLET.md) records a design-only
  `HardwareSigner` interface plan for a later release; watch-only is a
  view-key scanner, not a hardware signer.
* Decoy calibration needs at least 256 mature outputs; before that the static
  defaults apply. Calibration, the temporal window and jitter are wallet policy;
  real spends are not age-restricted and a wallet other than this one can
  weaken them without consensus noticing. Statistical evidence comes from
  synthetic chains, not KoStacon's public testnet.
* Cover traffic is off by default, requires the compile feature and
  `--cover-traffic`, pays fees, depends on spendable volume and is tested only
  with the default 1-KST amount. A custom `--cover-traffic-amount-atomic`
  value changes the transaction amount (and therefore its public shape); `0`
  disables emission.
* Watch-only cannot know spent status, so its balance is gross; watch-only state
  is not persisted across restarts.
* RBF compares only public fee tiers and requires an identical key-image set; it
  cannot compare exact hidden fees.
* Peer bans are address-keyed, persisted locally and do not force-close existing
  connections; source-port rotation can evade them.
* The schema v3 -> v4 migration is one-way; v0.5.x cannot open schema 4, and the
  v0.5.x in-memory mempool and peer reputation are not carried over.
* The offline preparation environment did not include Kani or other formal
  tools; coverage, mutation and fuzz numeric results are produced by CI/nightly
  jobs and are not claimed here. Benchmarks are single-host measurements.

## [0.5.1] - 2026-12-30 - Distribution & UX Release

No protocol, transaction/block format, cryptography, P2P wire, storage schema,
wallet-file format, existing RPC method or consensus change.
`PROTOCOL_VERSION` remains `0.3.0`, P2P protocol 3, RPC API version 3, schema
`"3"` and wallet file v3. The software version is `0.5.1`; the daemon agent
string is `kostacond/0.5.1` and the SPV agent string `kostacon-spv/0.5.1`.
This remains a **testnet-only** release and is not audited for real funds.

### Added

* **`kostacon-devnet` crate and binary** - one-command local test network:
  * `up` spawns `kostacond` on loopback (`127.0.0.1:18080` P2P,
    `127.0.0.1:18081` RPC) with a throwaway encrypted wallet, mines 20 blocks
    (configurable), prints the wallet home, address, seed phrase once (never
    persisted) and next steps; idempotent while the node is healthy; supports
    `--blocks`, `--listen`, `--rpc`, `--dir`, `--node-bin`, `--node-url`,
    `--mine-to`, `--wallet-name` and `--json`.
  * `faucet` sends test KST from the devnet wallet and mines 10 confirmation
    blocks so the recipient can spend immediately.
  * `status` reports running state, node version, height, peers, address and
    synced wallet balance.
  * `down` asks for confirmation (or `--yes`), stops only the spawned node,
    removes only devnet-owned paths, refuses directories without a
    `devnet.json` marker, and offers `--keep-data`.
  * State lives under `$KOSTACON_HOME/devnet` (default `~/.kostacon/devnet`);
    `password.txt` holds the public throwaway devnet password (mode `0600` on
    Unix); `devnet.json` never contains the seed.
  * End-to-end integration test covers `up` -> second idempotent `up` -> seed
    non-persistence -> wallet create -> `faucet` -> user send -> `status` ->
    restart/restore check -> `down` cleanup.
* **`kostacon-doctor` binary** - diagnostics for node reachability, node vs
  wallet tool version, protocol/RPC API match, chain height, peers, wallet data
  directory/settings, and local devnet state. Prints `[OK]/[WARN]/[FAIL]/[SKIP]`
  lines, a recommendations list and `--json`; exit code 1 when any check fails
  (warnings exit 0). Unit tests cover aggregation, failure dominance and
  friendly unreachable-node output.
* **Human-readable error layer** - `kostacon_wallet_core::humanize`
  (`humanize_message`, `humanize_error`, `HumanError`, `ErrorCategory`,
  `is_node_unreachable`, `render`/`summary`) maps connection refused, RPC token
  rejection, wrong password, invalid address, insufficient funds, invalid
  mnemonic, locked/no wallet, wallet exists/not found and unknown errors to a
  title, preserved technical detail and concrete next step. Wired into CLI
  error output, TUI error paths, GUI API responses (`error.hint`) and SPA
  `friendlyError`, and `kostacon-doctor`/devnet messages.
* **Onboarding** - CLI first-run setup asks local devnet vs existing node and
  can start a devnet mined to the new wallet's address; TUI onboarding adds a
  `d` toggle to start a local devnet after wallet creation; GUI onboarding
  probes `/api/node/test`, shows a one-click **Start local devnet** card when
  the node is unreachable, and automatically faucets 10 KST after wallet
  create/restore/import when that devnet was started from onboarding.
* **GUI devnet API** - additive endpoints `GET /api/devnet/status`,
  `POST /api/devnet/up` (optional `address`), `POST /api/devnet/faucet`
  (optional `address`, `amount`). API errors gain an optional `hint` field;
  `/api/node/test`, wallet, send and backup errors attach hints.
* **Prebuilt release packaging** - `scripts/package_release.py` builds/stages
  release archives for Linux x86_64 glibc and musl, macOS Intel/ARM and Windows
  x86_64 with `kostacond`, `kostacon-node` alias, wallet CLI/TUI/GUI,
  `kostacon-devnet`, `kostacon-doctor`, README, QUICKSTART, LICENSE, platform
  installer scripts, `RELEASE.txt` and `SHA256SUMS`.
* **Installers** - `install.sh` (`curl | sh`, Linux glibc/musl auto-detection
  with `KOSTACON_LIBC` override, macOS Intel/ARM) verifies SHA-256 against
  `SHA256SUMS`, installs to `~/.local/bin` (or `--bin-dir`), updates the shell
  profile when needed and prints the next step; `install.ps1`/`install.bat`
  install the Windows zip to `%LOCALAPPDATA%\KoStacon\bin` without admin
  rights, verify SHA-256 and update the user PATH. Both support `--dry-run`/
  `-DryRun`.
* **Docker** - `docker/Dockerfile.node` and `docker/Dockerfile.wallet`
  (multi-stage, unprivileged user) for `kostacon/kostacon-node` and
  `kostacon/kostacon-wallet`, plus `docker-compose.yml` with node, wallet
  tools and faucet services, loopback-only published ports and an optional
  `FAUCET_ADDRESS` auto-send.
* **Documentation** - rewritten top-level [README.md](README.md), new
  [QUICKSTART.md](QUICKSTART.md) (5-minute walkthrough with existing GUI
  screenshots and TUI GIF) and [FAQ.md](FAQ.md); refreshed
  [USER_GUIDE.md](USER_GUIDE.md), [SECURITY.md](SECURITY.md),
  [docs/RPC.md](docs/RPC.md), `crates/kostacon-wallet-gui/README.md` and
  `crates/kostacon-wallet-gui/API.md`; comprehensive v0.5.1 changelog.
* **CI** - release workflow on `v*` tags/ manual dispatch with a 5-target build
  matrix, archive/checksum packaging, binary smoke tests (`--version`,
  `--help`), Docker image build/smoke tests and GitHub Release publishing;
  install-script job serves a locally built archive, installs via `install.sh`,
  verifies installed binaries and rejects a tampered `SHA256SUMS`; docs job runs
  `scripts/check_docs.py`; devnet job runs unit tests, the `up -> faucet ->
  send -> down` integration test and a `kostacon-doctor --json` schema check;
  `fmt` job checks installer shell syntax.

### Changed

* Workspace software version `0.5.0` -> `0.5.1`; node/SPV agent strings and
  lockfile versions updated. `kostacon-devnet` added to the workspace and
  `scripts/check_lockfile.py`.
* RPC default remains `http://127.0.0.1:18081` and P2P default
  `127.0.0.1:18080`; low-level `uri.rs` wording updated to v0.5.1.
* `scripts/check_lockfile.py` docstring updated for v0.5.1.

### Fixed

* **[Low, CLI/TUI/GUI UX]** Common failures that previously exposed raw
  transport strings (`connection refused`, `os error 111`, HTTP 401, decryption
  errors) now show a plain explanation with a next step while keeping the
  technical detail for diagnosis.
* **[Low, restore test]** Devnet end-to-end restore check now verifies the
  restored main address is present in the restored address list (restoring
  with an address gap advances `current_address` to the last pre-allocated
  subaddress); no wallet-core behavior changed.

### Security notes

* No new cryptographic, consensus or protocol invariants. The low-level
  `kostacon-wallet` encryption/derivation/transaction code is untouched.
* Devnet RPC is unauthenticated on loopback by design so onboarding needs no
  token; `up` binds loopback by default, devnet state/password files are
  private on Unix, the seed is never persisted by devnet state, `down` refuses
  to delete arbitrary directories, and warnings document that the password and
  seed are throwaway test values.
* Installers always download and verify `SHA256SUMS` and abort on mismatch or
  missing checksums. Release signing is optional and not enabled by default;
  archives document this in `RELEASE.txt`.
* Docker images run as an unprivileged user and compose publishes ports on
  `127.0.0.1` only. The compose node uses a fixed test password and no token on
  the compose network; do not expose it.
* GUI devnet endpoints remain behind the existing loopback Host/Origin/session
  token protections. No telemetry, auto-update or cloud access was added.

### Verification status

Run locally in the offline preparation environment (final v0.5.1 tree):

* `python scripts/check_lockfile.py` -> workspace `0.5.1`, serde pin/lock
  consistent, all 14 KoStacon packages locked;
* `python scripts/check_docs.py` -> required docs, installers, Docker files,
  workflows and local Markdown links pass;
* `cargo fmt --all -- --check` -> passes;
* `cargo clippy --offline --locked --workspace --all-targets --all-features --
  -D warnings` -> passes;
* `cargo test --offline --locked -p kostacon-devnet` (10 unit tests) and
  `KOSTACON_TEST_NODE_BIN=... KOSTACON_REQUIRE_DEVNET_TEST=1 cargo test --offline
  --locked -p kostacon-devnet --test devnet_flow` -> passes (full
  `up -> faucet -> send -> status -> down` flow);
* `cargo test --offline --locked -p kostacon-wallet-gui --lib` -> 34 passed
  (including humanized-error hints and devnet method guards);
* `cargo test --offline --locked --workspace --all-targets` -> 358 passed,
  0 failed;
* `python scripts/package_release.py --skip-build --target
  x86_64-pc-windows-msvc --bin-dir target/debug --out target/package-test` ->
  archive and `SHA256SUMS` produced with all expected files (validates the
  packaging path; release builds are produced by the release workflow).

## [0.5.0] - 2026-12-30 - Wallet & UX Release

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
