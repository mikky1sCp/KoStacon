# KoStacon v0.7.0 — Bug Bounty and Vulnerability Disclosure

> **Testnet only.** KoStacon v0.7.0 is an unaudited test network. Coins have no
> real value. Reports about mainnet custody, exchange integration or tokens
> are out of scope because those features do not exist.

## 1. Program status

This is the public **v0.7.0 testnet bug-bounty/disclosure program**. There is
no funded mainnet bounty pool, no guaranteed monetary payment and no promise
that every report is eligible for a reward. Rewards, if offered, are
discretionary testnet credits or public acknowledgement agreed with the
reporter. The primary goal is to find and remediate security defects before
any future audited release.

The program runs alongside the internal finding register in
[AUDIT_REPORT.md](AUDIT_REPORT.md). Reports received here are added to the
finding register with `source = BugBounty` once triaged and disclosed.

## 2. Scope

In scope (v0.7.0 code in this repository):

* `kostacon-crypto`: CLSAG, Bulletproofs, Pedersen commitments, stealth,
  subaddress derivation, key images, batch verification.
* `kostacon-core`: transaction/block parsing, consensus/PoUW/LWMA, validation,
  fee/coinbase rules, mempool/RBF/snapshot handling.
* `kostacon-storage`: schema v4, migrations, persistence, crash/corruption
  handling.
* `kostacon-net`: P2P framing, handshake, gossip/address validation, peer
  scoring/bans, Dandelion++, optional Tor transport.
* `kostacon-rpc`: HTTP/TLS transport, JSON-RPC methods, auth/mTLS admin gating,
  batch/rate-limit accounting, request deadlines, privacy of responses.
* `kostacon-spv`: header validation, proof validation, proof cache and
  pipelining.
* `kostacon-wallet*`, `kostacon-node`, `kostacon-devnet`,
  `kostacon-audit`: key handling, scanning, transaction construction,
  watch-only semantics, cover traffic, CLI/TUI/GUI loops, devnet tooling.
* `kostacon-testnet`: `--network testnet` bootstrap defaults, faucet and its
  rate-limit persistence, explorer allowlists, seed health checks.
* Packaging/install scripts and Docker/release workflows.

In scope **only on the test network**: consensus splits, double-spend or
inflation attempts, P2P isolation/DoS, faucet abuse, explorer data leaks,
RPC auth bypass and privacy weaknesses. Testnet consensus bugs are still
valuable, but do not risk real funds (there are none).

Out of scope:

* Mainnet operation, real-value custody, exchange listings, tokens, smart
  contracts, VM, NFTs, governance (not implemented in v0.7.0).
* Proof aggregation/algebraic batch verification, GPU acceleration, hardware
  wallet firmware (design only), auto-update, mobile apps.
* Hosting/DNS/TLS perimeter of a deployment not operated by the project.
* Issues that require a compromised local machine, malicious browser
  extension, keylogger, stolen wallet password/seed, or physical access.
* Social engineering, spam, automated scanner noise, missing security headers
  without a concrete impact, and reports about intentionally documented
  limitations (e.g. no external audit, 10-block maturity, testnet-only).
* Third-party dependency vulnerabilities already publicly known and not
  reachable through KoStacon.

## 3. Severity guide

| Severity | Examples (testnet context) |
|---|---|
| Critical | Direct theft/inflation/double-spend of test coins, remote unauthenticated RPC admin bypass leading to wallet spend, consensus forgery, catastrophic privacy break (e.g. recoverable spend keys from public data) |
| High | Targeted remote crash/DoS with low effort, bypass of CLSAG/Bulletproof verification, mempool/RBF state corruption on restart, SPV accepting a forged proof, faucet bypass granting unlimited test coins, explorer leaking wallet/owner data |
| Medium | Local/limited DoS, resource exhaustion with constraints, peer-ban/gossip bypass, rate-limit bypass, storage corruption in a narrow path, linkability weakness in a documented mechanism |
| Low | Minor information disclosure, UX/security misconfiguration with low impact, non-exploitable panic in a tool, hardening gap |
| Informational | Documentation errors, best-practice suggestions, non-security bugs |

Severity is judged by impact and exploitability in the v0.7.0 testnet
deployment, not by a CVSS calculator alone.

## 4. How to report

Please report privately first. Do **not** open a public issue or PR for an
unfixed vulnerability.

* Preferred: GitHub Security Advisory for `mikky1sCp/KoStacon`
  (`https://github.com/mikky1sCp/KoStacon/security/advisories/new`).
* Alternative: email `security@kostacon.org` with the subject
  `KoStacon v0.7.0 security report`.

Include:

1. affected component, commit/tag (v0.7.0) and build/feature flags;
2. environment (OS, toolchain, Docker or native, testnet/local);
3. clear description of the vulnerability and impact;
4. minimal reproduction steps, input or proof-of-concept;
5. whether wallet keys/funds/testnet coins or third-party data are at risk;
6. any suggested fix or mitigation;
7. whether you intend to publish, and your preferred credit/contact.

Never include real seed phrases, private keys, production credentials or
other people's personal data. Use throwaway test wallets only.

## 5. Process and timelines

| Stage | Target |
|---|---|
| Acknowledgement | Within 5 business days |
| Initial triage and severity | Within 10 business days |
| Fix/decision for Critical/High | As soon as practical; release blocker |
| Reporter update | At least every 14 days while open |
| Coordinated disclosure | After fix/release, by mutual agreement; default 90 days |

The maintainers will:

* reproduce and classify the report;
* add it to the internal register with a finding ID, severity, source and
  status;
* require regression tests for every fixed Critical/High finding;
* credit the reporter if desired and agreed;
* publish a sanitized advisory/report where appropriate.

The maintainers may close a report as `FalsePositive`, `NotApplicable`,
`AcceptedRisk` or `Deferred` with a written disposition note. A Medium or
higher open finding blocks any "audited" claim in `kostacon-audit`.

## 6. Safe harbor and testnet rules

We will not pursue legal action or report you for good-faith research that:

* targets only your own local or testnet nodes/wallets;
* avoids privacy violations, data destruction, service disruption beyond a
  minimal proof, and social engineering;
* does not access other users' data or interfere with public infrastructure;
* respects the disclosure timeline and does not exploit a finding for profit
  beyond testnet coins.

Do not mine at scale, flood public RPC/faucet/explorer endpoints, or attack
third-party hosting/DNS providers. When in doubt, test on a local node or the
Docker rehearsal network (`docker compose -f docker-compose.testnet.yml`).

## 7. Out-of-scope vulnerabilities and known limitations

The following are already documented and generally not bounty-eligible unless
you demonstrate a concrete new impact:

* v0.7.0 is unaudited testnet software; see [AUDIT_REPORT.md](AUDIT_REPORT.md).
* No external audit or machine-checked proof has been completed; see
  [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md).
* Public testnet seed/faucet/explorer hostnames are reserved defaults and are
  not guaranteed to be live; see [TESTNET.md](TESTNET.md).
* Decoy selection, subaddresses, cover traffic and watch-only have bounded
  residual risks documented in [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md).
* The hardware-wallet interface is a design document only
  ([HARDWARE_WALLET.md](HARDWARE_WALLET.md)).

## 8. Reward and acknowledgement policy

Because this is a testnet-only project, rewards are not guaranteed. For
eligible, previously unknown, high-impact findings the maintainers may offer:

* testnet coins from the public faucet (no real value);
* public credit in CHANGELOG/release notes and, with permission, in the
  finding register;
* prioritized review of a proposed fix.

Any reward is decided after triage and remediation. Reports that are out of
scope, duplicates, already known, or generated by automated scanners without
a concrete reproducible impact are not eligible.

## 9. Post-release follow-up

Every accepted report is tracked in
[AUDIT_REPORT.md](AUDIT_REPORT.md) and referenced from the relevant
`CHANGELOG.md` entry. The release gate in `kostacon-audit` must remain able to
show that no Critical/High finding is open and that every fixed Critical/High
finding has regression tests. After a report is fixed, the reporter is asked
to confirm the fix on the next testnet build where practical.

## 10. Related documents

* [../SECURITY.md](../SECURITY.md) — safe-use and threat guidance.
* [AUDIT_REPORT.md](AUDIT_REPORT.md) — current internal register and audit status.
* [AUDIT_PACKAGE.md](AUDIT_PACKAGE.md) — audit package.
* [TESTNET.md](TESTNET.md) — safe testnet deployment/rehearsal.
* [CHANGELOG.md](../CHANGELOG.md) — fixes and acknowledgements.
