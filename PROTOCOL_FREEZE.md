# Protocol Freeze (v0.7.0)

Effective with v0.7.0 «Audit & Stabilization Release», the KoStacon protocol
surface is **frozen** for the v0.7.x line. v0.7.0 is testnet-only and
unaudited; a freeze is not a security certification.

## Frozen values

| Item | Value |
|---|---|
| `PROTOCOL_VERSION` | `"0.7.0"` (human-readable identity only) |
| `TX_VERSION` / `BLOCK_VERSION` | `3` / `3` |
| P2P wire protocol | `3` |
| RPC API | v4, accepting v3 |
| Storage schema | `"4"` |
| Wallet file format | v3 |
| Network | `testnet` (and local devnet preset); `mainnet` rejected |
| Testnet ports | P2P 18080, RPC 18081, faucet 18082, explorer 18083 |
| Testnet seed defaults | `seed1/2/3.testnet.kostacon.org:18080`, `seed.testnet.kostacon.org:18080`; override `KOSTACON_TESTNET_SEEDS` |

Frozen: hash domains, transaction/block encoding, consensus/PoUW/LWMA and
subsidy rules, coinbase maturity, fee tiers, ring policy `8..=32`, validation
and key-image rules, mempool/RBF and snapshot semantics, P2P v3 messages/gossip
rules, RPC v4 method/auth/limit semantics, storage schema v4 and migrations,
address/subaddress/wallet formats, testnet bootstrap defaults. Non-consensus
limits, docs, tests and packaging tooling may be hardened without a hard fork.

## Changing a frozen item

Changes are allowed only via an explicit **hard fork**:

1. open a protocol-change proposal with motivation, affected frozen items,
   activation rule and compatibility/migration plan;
2. raise the appropriate protocol/wire/RPC/schema version; never reuse a
   frozen version;
3. add a `CHANGELOG.md` entry stating why the freeze is broken, old vs new
   values, activation and migration/resync steps;
4. update `docs/SPEC.md`, `docs/INVARIANTS.md`, `docs/TRACEABILITY.md`,
   `docs/AUDIT_PACKAGE.md`, `docs/MIGRATION.md` and this document;
5. add old/new compatibility and migration tests and pass the full gates in
   `docs/TEST_PLAN.md` (tests, property, fuzz, coverage, mutation, formal
   status);
6. complete review and record honest audit status — a hard fork does not make
   prior releases audited.

**Audit-finding exception:** if a Critical/High finding requires changing a
frozen item, security wins, but the fix must still follow the hard-fork process
above and be recorded in `docs/AUDIT_REPORT.md`. No hidden format changes.

## Verification

`cargo test -p kostacon-audit` asserts the release/protocol/wire/RPC/schema
identity and `docs/PROTOCOL_FREEZE.md` is checked by `scripts/check_docs.py`.

The full specification, rationale, change checklist and related documents are
in [docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md).
