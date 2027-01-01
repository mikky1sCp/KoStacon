# Bug Bounty and Vulnerability Disclosure (v0.7.0)

KoStacon v0.7.0 is a **testnet-only, unaudited** release. Coins have no real
value and there is no funded mainnet bounty pool.

## Reporting

Please report suspected vulnerabilities privately:

* GitHub Security Advisory:
  <https://github.com/mikky1sCp/KoStacon/security/advisories/new>
* Email: `security@kostacon.org` (subject `KoStacon v0.7.0 security report`).

Do not open a public issue for an unfixed vulnerability. Include the affected
component/commit, environment, impact, minimal reproduction steps, and whether
any testnet keys or coins are affected. Never include real seeds, private keys
or third-party personal data.

## Scope

In scope: cryptography (CLSAG, Bulletproofs, commitments, stealth,
subaddresses, key images, batch verification), consensus/PoUW/LWMA, validation,
mempool/RBF/snapshots, storage schema v4 and migrations, P2P framing/gossip/
scoring/Dandelion++/Tor, RPC HTTP/TLS auth/admin/rate limits/deadlines, SPV
validation/cache, wallet and node key handling/scanning/transactions/watch-only
/cover traffic, the v0.7.0 `--network testnet` services (bootstrap defaults,
faucet, explorer, health checks), and release/install/Docker tooling.

Out of scope: mainnet custody, tokens/contracts/VM/NFTs/governance, proof
aggregation/batching, hardware-wallet firmware, GPU acceleration, auto-update,
hosting/DNS/TLS perimeter of deployments we do not operate, social engineering,
physical access, automated scanner noise without reproducible impact, and
already-documented limitations.

## Severity and process

Critical/High: consensus forgery, inflation/double-spend, direct theft of test
coins, RPC admin bypass, CLSAG/Bulletproof/SPV verification bypass, remote
low-effort crash/DoS, faucet unlimited bypass, explorer leaking wallet/owner
data. Medium: constrained DoS/resource exhaustion, gossip/ban/rate-limit bypass,
narrow storage corruption, linkability weakness. Low: minor info disclosure or
non-exploitable tool panic. Informational: docs/hardening.

We aim to acknowledge within 5 business days, triage within 10 business days,
and update at least every 14 days. Coordinated disclosure defaults to 90 days
after a fix. Critical/High findings block any "audited" release claim until
fixed with regression tests; Medium/Low open/deferred items need a documented
disposition. Accepted reports are tracked in
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md) and release notes.

## Rewards and safe harbor

Rewards are discretionary and not guaranteed (testnet faucet coins, public
credit, prioritized fix review). Good-faith research on your own local or
testnet nodes is welcome; do not mine at scale, flood public services, attack
third parties, access others' data or destroy data. Test locally or with the
Docker rehearsal network first.

## Full policy

The complete program policy (scope, severity, report template, timelines,
safe harbor, eligibility and follow-up) is in
[docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md). See also
[docs/AUDIT_PACKAGE.md](docs/AUDIT_PACKAGE.md),
[docs/TESTNET.md](docs/TESTNET.md) and [SECURITY.md](SECURITY.md).
