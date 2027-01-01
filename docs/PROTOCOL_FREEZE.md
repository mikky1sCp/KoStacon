# KoStacon v0.7.0 — Protocol Freeze

> **Effective with v0.7.0.** The protocol surface listed below is frozen for the
> v0.7.x line. v0.7.0 remains **testnet-only and unaudited**. Freezing the format
> is not a security certification and does not make testnet coins valuable.

## 1. Frozen identity

| Item | Frozen value in v0.7.0 | Notes |
|---|---|---|
| Workspace/release version | `0.7.0` | Software version; v0.7.x patch releases may advance it |
| `PROTOCOL_VERSION` | `"0.7.0"` | Human-readable identity in RPC/diagnostics; not a wire-format bump |
| `TX_VERSION` | `3` | Transaction encoding unchanged from v0.3.0/v0.6.0 |
| `BLOCK_VERSION` | `3` | Block/header encoding unchanged |
| `P2P_PROTOCOL_VERSION` | `3` | Length-prefixed JSON P2P messages; handshake rejects other protocol values |
| RPC API current version | `4` | `RPC_API_VERSION = 4` |
| RPC API accepted versions | `[4, 3]` | v3 requests remain accepted for compatibility |
| Storage schema | `"4"` | SQLite schema v4; no v0.7.0 migration added |
| Wallet file format | `v3` (`wallet.v3.json`) | Argon2id + AES-256-GCM encrypted wallet |
| Testnet network identifier | `testnet` | `mainnet` is rejected by `--network`; `local` is only the local devnet preset |
| Mempool snapshot version | `MEMPOOL_SNAPSHOT_VERSION` (2) | Schema v4 persistence; RBF history encoded as hex strings on JSON paths |

These constants are asserted by tests and by `kostacon-audit`
(`AuditScope::v070`). A patch release must not silently change them.

## 2. Frozen protocol components

The following are frozen in behavior and encoding for v0.7.x unless changed by
the hard-fork process in §3:

* **Hash domains and transaction/block encodings**: `/v3` chain-visible
  domains and `/v2` primitive hash-to-point/scalar domains (see
  [SPEC.md](SPEC.md) §4.8). No domain reuse or silent renames.
* **Consensus**: SHA-256 PoW and PoUW matmul engine parameters, LWMA /
  cost-aware LWMA rules, subsidy schedule, coinbase maturity (10), fee tiers
  (`MIN_FEE`..`MAX_FEE_TIER`), block size/frame bounds and finality-halt
  semantics.
* **Transaction/block validation**: ring-size policy `8..=32` (accepted by
  consensus; wallet default 16), CLSAG/Bulletproof/commitment/fee-proof
  verification, duplicate-ring-member rejection, key-image uniqueness,
  unlock/maturity rules and coinbase proof binding.
* **Mempool/RBF and snapshot policy**: bounded capacity/eviction, RBF
  same-key-image plus strictly higher fee-tier rule, bounded
  `MAX_RBF_HISTORY = 1024` and versioned snapshots. The v0.7.0 fixes for
  AUD-001..AUD-004 harden these paths without changing schema v4 or normal
  transaction format. The JSON encoding of the RBF replacement map is part of
  the persisted snapshot representation.
* **P2P v3**: framed messages, headers-first sync, Dandelion++ messages,
  gossip address rules (IP literals and `.onion` only; hostnames only as
  operator seeds/syntactically valid listen announcements), peer scoring,
  bans and per-connection token bucket.
* **RPC API v4**: method names, authentication/bearer/mTLS admin rules,
  rate-limit/batch caps, health/ready/metrics endpoints and v3 compatibility.
  Adding a new RPC method is a v0.8.0+ change; security-hardening internal
  limits in v0.7.x may tighten but must not remove compatibility.
* **Storage schema v4**: table/column semantics, migration v3→v4 and archival
  v2→v4 paths. No implicit schema change in a patch release.
* **Address/wallet formats**: `kst1`/`ksub1` address encoding, BIP39 seed
  handling, per-index subaddress key derivation domains (`/subaddress/v2` for
  m, `/v2` address domains) and wallet v3 file schema.
* **Testnet bootstrap defaults**: compiled-in seed list
  (`seed1/2/3.testnet.kostacon.org:18080` plus
  `seed.testnet.kostacon.org:18080`), ports 18080/18081/18082/18083 and the
  `KOSTACON_TESTNET_SEEDS` operator override. The names are reserved defaults,
  not a guarantee of live hosting.

The following are **not** part of the frozen consensus protocol and may be
fixed/hardened without a hard fork: non-consensus rate-limit constants,
internal thread counts, log wording, UI text, documentation, test harnesses,
packaging scripts and fetchable non-consensus services (faucet/explorer).

## 3. Change process after the freeze

Any change to a frozen item is allowed only as an explicit, documented
**hard fork**:

1. **Open a protocol-change proposal** describing the motivation,
   security/audit finding or bug, affected frozen items, activation rule and
   compatibility/migration plan.
2. **Raise the protocol identity** (`PROTOCOL_VERSION` and/or the actual
   `TX_VERSION`/`BLOCK_VERSION`/`P2P_PROTOCOL_VERSION`/RPC/schema versions as
   appropriate) and update `AuditScope`; do not reuse an old version number.
3. **Add a `CHANGELOG.md` entry** under a new unreleased/release section
   stating: why the freeze is broken, old vs new value, activation height or
   date, migration/resync instructions and audit impact.
4. **Update the specification and audit package**:
   [SPEC.md](SPEC.md), [INVARIANTS.md](INVARIANTS.md),
   [TRACEABILITY.md](TRACEABILITY.md), [AUDIT_PACKAGE.md](AUDIT_PACKAGE.md),
   and [MIGRATION.md](MIGRATION.md), plus [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md)
   itself.
5. **Add tests** for old/new behavior, rejection of incompatible peers/data,
   rollback/recovery and migration. Run the full test, property, fuzz, coverage
   and mutation gates defined in [TEST_PLAN.md](TEST_PLAN.md).
6. **Obtain review**: no frozen-format change merges based on a single
   unrecorded decision. External audit status must be updated honestly; a
   hard fork does not retroactively make prior releases audited.
7. **Release notes and compatibility matrix** must state which nodes/wallets
   can interoperate and whether a resync/backup is required.

For v0.7.x patch releases, the default is **no protocol change**. A bug fix
that would require changing a frozen format must either wait for v0.8.0+ or
follow the hard-fork process above.

## 4. Versioning rules

* **Patch (0.7.x)**: security/stability fixes, test/CI/doc changes and
  non-consensus limits only; protocol identity and frozen encodings remain
  unchanged. If an audit finding forces a migration, that is a breaking
  change and must follow §3 and the CHANGELOG.
* **Minor (0.8.0+)**: may add features on top of this frozen baseline, but any
  change to frozen bytes/meaning still needs a hard fork and version bump.
* **Pre-release/post-freeze builds** must not reuse `v0.7.0` artifacts with
  different behavior. Build metadata must be traceable to the commit.

## 5. Audit finding exception

If a Critical/High audit or bug-bounty finding reveals that a frozen item is
unsafe, security wins: implement the fix, follow §3 (including the explicit
hard fork and CHANGELOG entry), and record the finding/remediation/regression
test in [AUDIT_REPORT.md](AUDIT_REPORT.md). Do not hide a format change as an
"internal refactor". Schema or RPC migration is allowed only when the finding
requires it, with backup/migration documentation and explicit version bumps.

## 6. Verification checklist

Before tagging a v0.7.x release or changing a frozen item:

- [ ] `PROTOCOL_VERSION`, `TX_VERSION`, `BLOCK_VERSION`,
      `P2P_PROTOCOL_VERSION`, RPC API and storage schema match this document
      and `AuditScope::v070()`.
- [ ] Tests assert version pins (`cargo test -p kostacon-audit`).
- [ ] No new transaction/block/P2P/RPC/schema format was introduced without
      a hard-fork entry in CHANGELOG.
- [ ] `docs/SPEC.md`, `docs/INVARIANTS.md`, `docs/TRACEABILITY.md`,
      `docs/AUDIT_PACKAGE.md`, `docs/MIGRATION.md` are synchronized.
- [ ] Test/fuzz/coverage/mutation/formal status in docs reflects what actually
      ran; no unexecuted proof or audit is claimed.
- [ ] README/SECURITY retain the "testnet only; unaudited" warning.
- [ ] `python scripts/check_docs.py` passes.

## 7. Related documents

* [SPEC.md](SPEC.md) — format and consensus specification.
* [MIGRATION.md](MIGRATION.md) — datadir/wallet compatibility and migrations.
* [AUDIT_PACKAGE.md](AUDIT_PACKAGE.md) and [AUDIT_REPORT.md](AUDIT_REPORT.md)
  — audit status and findings.
* [TEST_PLAN.md](TEST_PLAN.md) — gates a hard-fork change must pass.
* [../CHANGELOG.md](../CHANGELOG.md) — release history and change process.
