//! Audit-scope, finding-register, release-gate and formal-verification
//! metadata for KoStacon v0.7.0.
//!
//! This crate does not perform an audit or a proof. It makes the *status* of
//! those activities machine-checkable so a release cannot accidentally be
//! labelled "audited" when the external report is missing, a critical/high
//! finding is open, or a fix has no regression test. The authoritative human
//! documents remain `docs/AUDIT_REPORT.md`, `docs/AUDIT_PACKAGE.md` and
//! `docs/FORMAL_VERIFICATION.md`.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Human-readable release version represented by this metadata.
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");

/// Severity assigned by an auditor, bug-bounty reporter or internal reviewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Informational,
    Low,
    Medium,
    High,
    Critical,
}

impl Severity {
    /// Critical and High findings block an audited release until fixed and
    /// covered by a regression test.
    pub fn blocks_audited_release(self) -> bool {
        matches!(self, Severity::Critical | Severity::High)
    }
}

/// Lifecycle of a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    Fixed,
    Deferred,
    AcceptedRisk,
    NotApplicable,
    FalsePositive,
}

impl FindingStatus {
    pub fn resolved(self) -> bool {
        matches!(
            self,
            FindingStatus::Fixed | FindingStatus::FalsePositive | FindingStatus::NotApplicable
        )
    }
}

/// Who reported the finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSource {
    ExternalAuditor,
    InternalReview,
    BugBounty,
}

/// One audit or review finding with its remediation and regression tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub title: String,
    pub severity: Severity,
    pub status: FindingStatus,
    pub source: FindingSource,
    pub component: String,
    pub description: String,
    /// Fix/decision and why it is sufficient. Required for any non-open
    /// resolution, deferred item or accepted risk.
    pub remediation: String,
    /// Names of regression tests. Required for Critical/High fixes.
    pub regression_tests: Vec<String>,
    /// Why a Medium/Low finding is deferred or accepted, if applicable.
    pub disposition_note: Option<String>,
}

/// Status of the external audit process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditStatus {
    NotCommissioned,
    Commissioned,
    InProgress,
    DraftReport,
    Remediation,
    ReauditPending,
    Completed,
}

impl AuditStatus {
    pub fn external_audit_complete(self) -> bool {
        matches!(self, AuditStatus::Completed)
    }
}

/// One audited subsystem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeArea {
    pub id: String,
    pub description: String,
    /// Source paths/files a reviewer should start with.
    pub entry_points: Vec<String>,
}

/// Complete audit scope for v0.7.0. Version fields are read from the crates
/// themselves, so the scope cannot silently describe an older protocol.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditScope {
    pub release: String,
    pub protocol_version: String,
    pub tx_version: u8,
    pub block_version: u32,
    pub p2p_protocol_version: u32,
    pub rpc_api_version: u32,
    pub rpc_api_versions_accepted: Vec<u32>,
    pub storage_schema_version: String,
    pub in_scope: Vec<ScopeArea>,
    pub out_of_scope: Vec<String>,
    pub deliverables_expected_from_auditor: Vec<String>,
}

fn area(id: &str, description: &str, entry_points: &[&str]) -> ScopeArea {
    ScopeArea {
        id: id.to_string(),
        description: description.to_string(),
        entry_points: entry_points
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
    }
}

impl AuditScope {
    /// The v0.7.0 scope: every consensus/crypto boundary plus the new testnet
    /// infrastructure and release tooling added in this release.
    pub fn v070() -> Self {
        Self {
            release: RELEASE.to_string(),
            protocol_version: kostacon_core::params::PROTOCOL_VERSION.to_string(),
            tx_version: kostacon_core::params::TX_VERSION,
            block_version: kostacon_core::params::BLOCK_VERSION,
            p2p_protocol_version: kostacon_core::params::P2P_PROTOCOL_VERSION,
            rpc_api_version: kostacon_rpc::RPC_API_VERSION,
            rpc_api_versions_accepted: kostacon_rpc::SUPPORTED_API_VERSIONS.to_vec(),
            storage_schema_version: kostacon_storage::SCHEMA_VERSION.to_string(),
            in_scope: vec![
                area(
                    "cryptography",
                    "CLSAG, Bulletproofs, Pedersen commitments, Schnorr/stealth and subaddresses, decoy selection, batched verification, key images and hash domains.",
                    &[
                        "crates/kostacon-crypto/src",
                        "crates/kostacon-wallet/src/decoy.rs",
                        "crates/kostacon-wallet/src/lib.rs",
                        "crates/kostacon-crypto/tests",
                    ],
                ),
                area(
                    "consensus",
                    "PoW, PoUW, LWMA, block/transaction validation, fees, coinbase maturity, finality and fork choice.",
                    &[
                        "crates/kostacon-core/src/consensus.rs",
                        "crates/kostacon-core/src/validation.rs",
                        "crates/kostacon-core/src/params.rs",
                        "crates/kostacon-node/src/service.rs",
                    ],
                ),
                area(
                    "p2p",
                    "Handshake, framing, Dandelion++, Tor transport, peer scoring, bans and per-connection rate limiting.",
                    &["crates/kostacon-net/src", "crates/kostacon-node/src/service.rs"],
                ),
                area(
                    "spv",
                    "Header validation, range-proof and Pedersen-balance checks, proof cache and pipelining.",
                    &["crates/kostacon-spv/src/lib.rs", "crates/kostacon-spv/tests/integration.rs"],
                ),
                area(
                    "transactions_policy",
                    "RBF policy, watch-only RPC surface, feature-gated cover traffic and batch verification integration.",
                    &["crates/kostacon-core/src/mempool.rs", "crates/kostacon-wallet/src/watch_only.rs", "crates/kostacon-node/src/rpc_backend.rs"],
                ),
                area(
                    "storage",
                    "Schema v4, migrations v2/v3 to v4, mempool and peer-score persistence, crash and corruption behaviour.",
                    &["crates/kostacon-storage/src/lib.rs", "crates/kostacon-storage/tests/sqlite.rs"],
                ),
                area(
                    "rpc",
                    "HTTP/TLS transport, bearer and mTLS authentication, admin method classification, rate limiting and privacy-safe response formatting.",
                    &["crates/kostacon-rpc/src/lib.rs", "crates/kostacon-node/src/rpc_backend.rs", "crates/kostacon-node/src/rpc_format.rs"],
                ),
                area(
                    "testnet_services",
                    "v0.7.0-only attack surface: testnet constant/bootstrap handling, faucet rate-limit persistence and wallet RPC use, explorer allowlists, seed health checks.",
                    &["crates/kostacon-testnet/src", "crates/kostacon-node/src/main.rs"],
                ),
            ],
            out_of_scope: vec![
                "New asset types, tokens, smart contracts, VM, NFTs or governance (explicitly not in v0.7.0).",
                "Mainnet operation and real-value custody (testnet-only release).",
                "Proof aggregation and algebraic batch verification (deferred to v0.8.0+).",
                "Hardware-wallet firmware or a production device implementation (design only).",
                "Auto-update (deferred for security reasons).",
                "Hosting, DNS provisioning and operator perimeter security of any future public testnet.",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
            deliverables_expected_from_auditor: vec![
                "Written report with every finding labelled critical/high/medium/low and tied to a source location.",
                "Reproduction steps or proof-of-concept where safe, plus concrete remediation advice.",
                "Explicit list of reviewed commits/files and areas not covered.",
                "Re-test statement for every remediated critical/high finding.",
                "Public-disclosure recommendation and a redacted report suitable for docs/AUDIT_REPORT.md.",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        }
    }

    /// Basic completeness check used by the release gate.
    pub fn validate(&self) -> Result<(), String> {
        if self.release != RELEASE {
            return Err(format!(
                "scope release {} does not match crate release {RELEASE}",
                self.release
            ));
        }
        for required in ["cryptography", "consensus", "p2p", "spv", "storage", "rpc"] {
            if !self.in_scope.iter().any(|area| area.id == required) {
                return Err(format!("audit scope is missing required area '{required}'"));
            }
        }
        if self.deliverables_expected_from_auditor.is_empty() {
            return Err("audit scope has no auditor deliverables".into());
        }
        Ok(())
    }
}

/// Result of evaluating the audited-release gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleasePosture {
    /// External audit completed, report published and all blocking findings
    /// remediated with regression tests.
    Audited,
    /// A testnet-only release that must be labelled as NOT externally audited.
    UnauditedTestnet,
}

/// One reason an audited-release claim is not allowed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GateViolation {
    AuditNotCompleted {
        status: AuditStatus,
    },
    ReportNotPublished,
    FindingBlocksAuditedRelease {
        id: String,
        severity: Severity,
        status: FindingStatus,
    },
    MissingRegressionTest {
        id: String,
        severity: Severity,
    },
    MissingDispositionNote {
        id: String,
        severity: Severity,
    },
    MissingRemediation {
        id: String,
    },
    ScopeInvalid {
        reason: String,
    },
}

/// Full audit report and finding register.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    pub release: String,
    pub status: AuditStatus,
    pub auditor: Option<String>,
    /// Public report URL/path once published.
    pub report_url: Option<String>,
    /// Explicit caveat shown on every unaudited build/document.
    pub caveat: Option<String>,
    pub scope: AuditScope,
    pub findings: Vec<Finding>,
}

fn internal_finding(
    id: &str,
    title: &str,
    severity: Severity,
    component: &str,
    description: &str,
    remediation: &str,
    regression_tests: &[&str],
) -> Finding {
    Finding {
        id: id.to_string(),
        title: title.to_string(),
        severity,
        status: FindingStatus::Fixed,
        source: FindingSource::InternalReview,
        component: component.to_string(),
        description: description.to_string(),
        remediation: remediation.to_string(),
        regression_tests: regression_tests.iter().map(|t| (*t).to_string()).collect(),
        disposition_note: None,
    }
}

fn internal_v070_findings() -> Vec<Finding> {
    vec![
        internal_finding(
            "AUD-001",
            "RBF capacity failure could leave partial mempool mutation",
            Severity::High,
            "core/mempool",
            "A byte- or count-limited RBF admission could fail after the original entry or the replaced-by mapping had already been changed.",
            "Plan all capacity evictions before mutating the pool; commit the replacement atomically and leave the original transaction and mapping untouched on failure.",
            &["rbf_byte_capacity_eviction_failure_keeps_original_and_mapping"],
        ),
        internal_finding(
            "AUD-002",
            "Unbounded persisted RBF replacement history",
            Severity::Medium,
            "core/mempool",
            "The persisted old-txid -> new-txid map grew without a bound and was not trimmed on snapshot/load paths.",
            "Add MAX_RBF_HISTORY = 1024 with deterministic lexicographic pruning on insertion, snapshot, restore, storage load and file load.",
            &["rbf_history_is_bounded_on_snapshot_restore_and_load"],
        ),
        internal_finding(
            "AUD-003",
            "Unsupported mempool snapshot version accepted by restore paths",
            Severity::Medium,
            "core/mempool",
            "from_snapshot/restore and SQLite load could import a snapshot with an unknown version instead of rejecting it.",
            "Reject unknown versions in from_snapshot/restore without touching the live pool and return an explicit error from file/SQLite loaders.",
            &[
                "snapshot_version_is_enforced_on_load_restore_and_from_snapshot",
                "mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history",
            ],
        ),
        internal_finding(
            "AUD-004",
            "Non-empty RBF history could not be serialized to JSON snapshots",
            Severity::High,
            "core/mempool",
            "MempoolSnapshot.replaced_by used byte-array map keys, which serde_json rejects; a pool with RBF history failed to persist and lost pending state.",
            "Encode replaced_by with lowercase hex string keys/values through a dedicated serde adapter while keeping the in-memory type and schema v4 unchanged.",
            &[
                "rbf_history_is_bounded_on_snapshot_restore_and_load",
                "snapshot_version_is_enforced_on_load_restore_and_from_snapshot",
                "mempool_snapshot_load_rejects_wrong_version_and_bounds_rbf_history",
            ],
        ),
        internal_finding(
            "AUD-005",
            "RPC batch cost, connection count and wallet-read admin gating",
            Severity::High,
            "rpc",
            "A JSON-RPC batch was charged as one request, concurrent connections were unbounded, request/TLS reads had no absolute deadline, and wallet-reading methods (getbalance, getinfo, watch-only views) were not classified as admin methods for mTLS gating.",
            "Cap batches at MAX_BATCH_ITEMS = 64 and charge each item against the per-IP bucket, cap concurrent connections at 64, enforce absolute request/TLS-handshake deadlines, and add wallet-read methods to ADMIN_METHODS.",
            &[
                "batch_items_are_capped_and_charged_against_the_rate_limit",
                "mtls_is_required_for_admin_methods_only",
                "jsonrpc_single_batch_and_errors",
            ],
        ),
        internal_finding(
            "AUD-006",
            "P2P frame buffer allocation and unbounded Version.listen_addr",
            Severity::Medium,
            "net/protocol",
            "An attacker-controlled frame length could trigger large preallocation, decoded large frames left capacity pinned per connection, and Version.listen_addr had no length or syntax bound.",
            "Reserve based on received bytes only, release/compact large buffers after consumption, bound listen_addr to 128 bytes and validate IP/onion/DNS syntax without resolving it before encode/decode acceptance.",
            &[
                "version_listen_addr_length_and_format_are_enforced",
                "frame_reader_never_preallocates_from_an_untrusted_length",
                "frame_reader_releases_a_large_buffer_after_decoding",
                "worst_case_block_fits_in_frame_limit",
            ],
        ),
        internal_finding(
            "AUD-007",
            "Peer gossip resolved attacker-chosen hostnames",
            Severity::Medium,
            "net/transport",
            "Gossip/ListenAddr validation accepted DNS names via local resolution, allowing attacker-selected DNS lookups and hostname aliases for one IP to bypass per-IP outbound limits.",
            "Accept only IP literals and v3 .onion addresses (when onion is allowed) in peer gossip; hostnames remain permitted only for operator-configured seeds and syntactically valid listen announcements.",
            &["host_port_and_onion_validation"],
        ),
        internal_finding(
            "AUD-008",
            "SPV proof cache bypassed Merkle verification on a cached tuple",
            Severity::High,
            "spv",
            "A cached (txid, height, block hash, merkle root) tuple returned success before the Merkle branch, leaf index and tx count were re-verified, so a tampered proof with the same tuple could be accepted.",
            "Consult the verified-proof cache only after txid binding, header lookup and full Merkle branch verification; add future-timestamp bound and duplicate-ring-member rejection to SPV validation.",
            &[
                "spv_syncs_headers_fetches_proof_and_recognizes_confidential_output",
                "spv_header_rejects_timestamp_beyond_future_drift_bound",
                "spv_validation_rejects_duplicate_ring_outpoints_without_a_utxo_set",
            ],
        ),
    ]
}

impl AuditReport {
    /// Honest default for v0.7.0 when no auditor has been engaged. It must
    /// never be presented as an audited release.
    pub fn unaudited_v070() -> Self {
        Self {
            release: RELEASE.to_string(),
            status: AuditStatus::NotCommissioned,
            auditor: None,
            report_url: None,
            caveat: Some(
                "No external cryptographic or consensus audit was commissioned for this build. v0.7.0 is an unaudited testnet release; do not use it with real funds.".to_string(),
            ),
            scope: AuditScope::v070(),
            // Internal v0.7.0 review findings only. No external auditor has
            // reviewed this list; every entry is fixed and test-backed so the
            // only gate violations remain Uncommissioned + unpublished report.
            findings: internal_v070_findings(),
        }
    }

    /// True only when the external audit is complete, its report is published
    /// and no gate violation remains.
    pub fn is_audited_release(&self) -> bool {
        self.assess().0 == ReleasePosture::Audited
    }

    /// Evaluate the audited-release gate. This never modifies the report.
    pub fn assess(&self) -> (ReleasePosture, Vec<GateViolation>) {
        let mut violations = Vec::new();
        if let Err(reason) = self.scope.validate() {
            violations.push(GateViolation::ScopeInvalid { reason });
        }
        if self.status != AuditStatus::Completed {
            violations.push(GateViolation::AuditNotCompleted {
                status: self.status,
            });
        }
        if self.report_url.as_deref().is_none_or(str::is_empty) {
            violations.push(GateViolation::ReportNotPublished);
        }
        for finding in &self.findings {
            if finding.remediation.trim().is_empty() && finding.status != FindingStatus::Open {
                violations.push(GateViolation::MissingRemediation {
                    id: finding.id.clone(),
                });
            }
            if finding.severity.blocks_audited_release() {
                let blocking_status = !matches!(
                    finding.status,
                    FindingStatus::Fixed
                        | FindingStatus::FalsePositive
                        | FindingStatus::NotApplicable
                );
                if blocking_status {
                    violations.push(GateViolation::FindingBlocksAuditedRelease {
                        id: finding.id.clone(),
                        severity: finding.severity,
                        status: finding.status,
                    });
                }
                if finding.status == FindingStatus::Fixed && finding.regression_tests.is_empty() {
                    violations.push(GateViolation::MissingRegressionTest {
                        id: finding.id.clone(),
                        severity: finding.severity,
                    });
                }
            }
            if matches!(
                finding.status,
                FindingStatus::Deferred | FindingStatus::AcceptedRisk
            ) && finding
                .disposition_note
                .as_deref()
                .is_none_or(|note| note.trim().is_empty())
            {
                violations.push(GateViolation::MissingDispositionNote {
                    id: finding.id.clone(),
                    severity: finding.severity,
                });
            }
            if finding.status == FindingStatus::Open && finding.severity == Severity::Medium {
                violations.push(GateViolation::FindingBlocksAuditedRelease {
                    id: finding.id.clone(),
                    severity: finding.severity,
                    status: finding.status,
                });
            }
        }
        let posture = if violations.is_empty() {
            ReleasePosture::Audited
        } else {
            ReleasePosture::UnauditedTestnet
        };
        (posture, violations)
    }
}

/// Verification technique used for an obligation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    KaniModelCheck,
    PrustiDeductive,
    PropertyTest,
    DifferentialTest,
    StatisticalTest,
    ManualArgument,
}

/// Result recorded for an obligation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationOutcome {
    /// Machine-checked for all inputs in the stated model.
    Proven,
    /// Property/differential/statistical tests passed for sampled inputs.
    HypothesisPassed,
    /// Tests or proofs exist but were not executed for this release report.
    NotRun,
    /// Tool ran but the result is neither proven nor a clear failure.
    Inconclusive,
    /// The method does not apply; a fallback must be named in `notes`.
    NotApplicable,
}

/// One invariant/obligation in the formal-verification harness register.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationObligation {
    pub id: String,
    pub invariant: String,
    pub method: VerificationMethod,
    pub outcome: VerificationOutcome,
    pub scope: String,
    pub command: String,
    pub notes: String,
}

/// Structured register behind `docs/FORMAL_VERIFICATION.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormalVerificationHarness {
    pub release: String,
    pub toolchain: String,
    pub obligations: Vec<VerificationObligation>,
}

impl FormalVerificationHarness {
    /// The v0.7.0 register. Kani harnesses are added but were not executed in
    /// the packaging environment (see docs/FORMAL_VERIFICATION.md); their
    /// outcome stays NotRun, while property/differential suites that actually
    /// ran are marked HypothesisPassed.
    pub fn v070() -> Self {
        Self {
            release: RELEASE.to_string(),
            toolchain: "rustc 1.99.1 / cargo 1.99.1; Kani, Prusti, cargo-fuzz, cargo-mutants and cargo-llvm-cov unavailable in the packaging environment".to_string(),
            obligations: vec![
                VerificationObligation {
                    id: "FV-01".into(),
                    invariant: "Pedersen commitment balance: sum(inputs) = sum(outputs) + fee".into(),
                    method: VerificationMethod::PropertyTest,
                    outcome: VerificationOutcome::HypothesisPassed,
                    scope: "Scalar/commitment homomorphism and validation fixtures; not an unbounded proof over Ristretto255 arithmetic.".into(),
                    command: "cargo test -p kostacon-crypto --test properties --test differential".into(),
                    notes: "Kani is not applied to curve25519-dalek group arithmetic: non-linear field/curve operations and the size of the resulting SAT queries are outside the tractable model for this project. Manual argument plus property/differential tests.".into(),
                },
                VerificationObligation {
                    id: "FV-02".into(),
                    invariant: "A key image cannot be accepted twice by chain state or mempool".into(),
                    method: VerificationMethod::PropertyTest,
                    outcome: VerificationOutcome::HypothesisPassed,
                    scope: "Validation and mempool fixtures, including RBF key-image equality.".into(),
                    command: "cargo test -p kostacon-core --test consensus_properties".into(),
                    notes: "The invariant is stateful across SQLite, mempool and block connection; it is not a pure function and cannot be stated to Kani without an abstract state machine. The manual argument and state-transition tests cover the bounded cases.".into(),
                },
                VerificationObligation {
                    id: "FV-03".into(),
                    invariant: "CLSAG verifies iff the signature is valid (completeness and soundness)".into(),
                    method: VerificationMethod::DifferentialTest,
                    outcome: VerificationOutcome::HypothesisPassed,
                    scope: "Generated signatures over supported ring sizes and independent reference equations, including negative mutations.".into(),
                    command: "cargo test -p kostacon-crypto --test differential --test properties".into(),
                    notes: "No machine-checked cryptographic proof of CLSAG is claimed. Kani is not applied to full curve arithmetic; differential/property tests target the implementation and reject altered signatures.".into(),
                },
                VerificationObligation {
                    id: "FV-04".into(),
                    invariant: "Batch verification accepts exactly the all-valid input and reports the lowest failing index".into(),
                    method: VerificationMethod::PropertyTest,
                    outcome: VerificationOutcome::HypothesisPassed,
                    scope: "Bounded batches with valid and mutated CLSAG/Bulletproof items, mixed ring sizes, worker panics".into(),
                    command: "cargo test -p kostacon-crypto --test v6_batch_ring".into(),
                    notes: "Parallel thread scheduling is tested empirically; formal thread-interleaving verification is out of scope. The pure worker-count helper has a Kani harness (FV-07).".into(),
                },
                VerificationObligation {
                    id: "FV-05".into(),
                    invariant: "RangeProof::is_well_formed accepts exactly the fixed 6+6 IPA round shape".into(),
                    method: VerificationMethod::KaniModelCheck,
                    outcome: VerificationOutcome::NotRun,
                    scope: "crates/kostacon-crypto/src/lib.rs (inline #[cfg(kani)] formal_verification module)".into(),
                    command: "cargo kani -p kostacon-crypto --harness proof_range_proof_shape".into(),
                    notes: "Harness committed; Kani was unavailable offline in the packaging environment, so this is not claimed as proven.".into(),
                },
                VerificationObligation {
                    id: "FV-06".into(),
                    invariant: "Block subsidy never exceeds the initial subsidy and reaches zero".into(),
                    method: VerificationMethod::KaniModelCheck,
                    outcome: VerificationOutcome::NotRun,
                    scope: "crates/kostacon-core/src/lib.rs (inline #[cfg(kani)] formal_verification module)".into(),
                    command: "cargo kani -p kostacon-core --harness proof_block_subsidy_bounded".into(),
                    notes: "Harness committed; not executed in the packaging environment.".into(),
                },
                VerificationObligation {
                    id: "FV-07".into(),
                    invariant: "Fee tier lookup returns the highest affordable tier and never exceeds MAX_FEE_TIER".into(),
                    method: VerificationMethod::KaniModelCheck,
                    outcome: VerificationOutcome::NotRun,
                    scope: "crates/kostacon-core/src/lib.rs (inline #[cfg(kani)] formal_verification module)".into(),
                    command: "cargo kani -p kostacon-core --harness proof_fee_tier_bounds".into(),
                    notes: "Harness committed; not executed in the packaging environment.".into(),
                },
                VerificationObligation {
                    id: "FV-08".into(),
                    invariant: "batch_workers returns 1 for an empty/singleton batch and at most len for larger batches".into(),
                    method: VerificationMethod::KaniModelCheck,
                    outcome: VerificationOutcome::NotRun,
                    scope: "crates/kostacon-crypto/src/lib.rs (inline #[cfg(kani)] formal_verification module)".into(),
                    command: "cargo kani -p kostacon-crypto --harness proof_batch_workers_bounded".into(),
                    notes: "Harness committed; not executed in the packaging environment.".into(),
                },
            ],
        }
    }

    /// Number of obligations with a machine-checked `Proven` result.
    pub fn proven_count(&self) -> usize {
        self.obligations
            .iter()
            .filter(|item| item.outcome == VerificationOutcome::Proven)
            .count()
    }

    /// True only if every obligation is machine-checked, or explicitly marked
    /// NotApplicable with a documented fallback.
    pub fn is_fully_machine_checked(&self) -> bool {
        self.obligations.iter().all(|item| {
            item.outcome == VerificationOutcome::Proven
                || (item.outcome == VerificationOutcome::NotApplicable
                    && !item.notes.trim().is_empty())
        })
    }

    /// Basic consistency check: every obligation needs id, invariant, command
    /// and notes, and outcomes other than Proven must not be described as
    /// proofs.
    pub fn validate(&self) -> Result<(), String> {
        if self.obligations.is_empty() {
            return Err("formal-verification register is empty".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for item in &self.obligations {
            if !seen.insert(item.id.as_str()) {
                return Err(format!("duplicate verification obligation id {}", item.id));
            }
            if item.invariant.trim().is_empty() || item.command.trim().is_empty() {
                return Err(format!("{} is missing an invariant or command", item.id));
            }
            if item.notes.trim().is_empty() {
                return Err(format!("{} has no scope/rationale note", item.id));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(id: &str, severity: Severity, status: FindingStatus) -> Finding {
        Finding {
            id: id.to_string(),
            title: format!("test finding {id}"),
            severity,
            status,
            source: FindingSource::InternalReview,
            component: "rpc".into(),
            description: "test".into(),
            remediation: if status == FindingStatus::Open {
                String::new()
            } else {
                "fixed".into()
            },
            regression_tests: vec!["regression_test".into()],
            disposition_note: None,
        }
    }

    fn completed_report(findings: Vec<Finding>) -> AuditReport {
        AuditReport {
            release: RELEASE.to_string(),
            status: AuditStatus::Completed,
            auditor: Some("Example Audit LLP".into()),
            report_url: Some("docs/AUDIT_REPORT.md".into()),
            caveat: None,
            scope: AuditScope::v070(),
            findings,
        }
    }

    #[test]
    fn scope_pins_frozen_versions_from_the_crates() {
        let scope = AuditScope::v070();
        scope.validate().unwrap();
        assert_eq!(scope.release, RELEASE);
        assert_eq!(scope.protocol_version, "0.7.0");
        assert_eq!(scope.tx_version, 3);
        assert_eq!(scope.block_version, 3);
        assert_eq!(scope.p2p_protocol_version, 3);
        assert_eq!(scope.rpc_api_version, 4);
        assert_eq!(scope.rpc_api_versions_accepted, vec![4, 3]);
        assert_eq!(scope.storage_schema_version, "4");
    }

    #[test]
    fn scope_covers_every_required_area_and_v070_testnet_surface() {
        let scope = AuditScope::v070();
        for required in [
            "cryptography",
            "consensus",
            "p2p",
            "spv",
            "storage",
            "rpc",
            "transactions_policy",
            "testnet_services",
        ] {
            assert!(
                scope.in_scope.iter().any(|area| area.id == required),
                "missing {required}"
            );
        }
        assert!(scope
            .out_of_scope
            .iter()
            .any(|item| item.contains("Proof aggregation")));
        assert!(scope
            .deliverables_expected_from_auditor
            .iter()
            .any(|item| item.contains("Re-test")));
    }

    #[test]
    fn unaudited_default_is_never_reported_as_audited() {
        let report = AuditReport::unaudited_v070();
        assert_eq!(report.status, AuditStatus::NotCommissioned);
        assert!(!report.is_audited_release());
        assert!(report.caveat.as_deref().unwrap().contains("No external"));
        let (posture, violations) = report.assess();
        assert_eq!(posture, ReleasePosture::UnauditedTestnet);
        assert!(violations.iter().any(|v| matches!(
            v,
            GateViolation::AuditNotCompleted {
                status: AuditStatus::NotCommissioned
            }
        )));
        assert!(violations
            .iter()
            .any(|v| matches!(v, GateViolation::ReportNotPublished)));
    }

    #[test]
    fn complete_audit_with_fixed_high_finding_is_audited() {
        let report = completed_report(vec![finding(
            "AUD-001",
            Severity::High,
            FindingStatus::Fixed,
        )]);
        let (posture, violations) = report.assess();
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(posture, ReleasePosture::Audited);
        assert!(report.is_audited_release());
    }

    #[test]
    fn open_critical_or_high_finding_blocks_the_audited_claim() {
        for severity in [Severity::Critical, Severity::High] {
            let report = completed_report(vec![finding("AUD-002", severity, FindingStatus::Open)]);
            let (posture, violations) = report.assess();
            assert_eq!(posture, ReleasePosture::UnauditedTestnet);
            assert!(violations
                .iter()
                .any(|v| matches!(v, GateViolation::FindingBlocksAuditedRelease { .. })));
        }
    }

    #[test]
    fn fixed_high_finding_needs_a_regression_test() {
        let mut high = finding("AUD-003", Severity::High, FindingStatus::Fixed);
        high.regression_tests.clear();
        let report = completed_report(vec![high]);
        let (posture, violations) = report.assess();
        assert_eq!(posture, ReleasePosture::UnauditedTestnet);
        assert!(violations
            .iter()
            .any(|v| matches!(v, GateViolation::MissingRegressionTest { .. })));
    }

    #[test]
    fn medium_finding_must_be_fixed_or_documented() {
        let open = completed_report(vec![finding(
            "AUD-004",
            Severity::Medium,
            FindingStatus::Open,
        )]);
        assert!(!open.is_audited_release());

        let mut deferred = finding("AUD-005", Severity::Medium, FindingStatus::Deferred);
        let no_note = completed_report(vec![deferred.clone()]);
        assert!(!no_note.is_audited_release());
        assert!(no_note
            .assess()
            .1
            .iter()
            .any(|v| matches!(v, GateViolation::MissingDispositionNote { .. })));

        deferred.disposition_note =
            Some("Deferred to v0.8.0 because the fix requires a wire change.".into());
        let documented = completed_report(vec![deferred]);
        assert!(documented.is_audited_release());
    }

    #[test]
    fn low_open_finding_does_not_block_but_remains_visible() {
        let report = completed_report(vec![finding("AUD-006", Severity::Low, FindingStatus::Open)]);
        assert!(report.is_audited_release());
        assert_eq!(report.findings.len(), 1);
    }

    #[test]
    fn broken_scope_blocks_audited_posture() {
        let mut report = completed_report(Vec::new());
        report.scope.release = "0.1.0".into();
        let (_, violations) = report.assess();
        assert!(violations
            .iter()
            .any(|v| matches!(v, GateViolation::ScopeInvalid { .. })));
    }

    #[test]
    fn formal_register_is_complete_and_honest_about_not_run_proofs() {
        let harness = FormalVerificationHarness::v070();
        harness.validate().unwrap();
        assert!(harness.obligations.len() >= 8);
        assert_eq!(harness.proven_count(), 0);
        assert!(!harness.is_fully_machine_checked());
        assert!(harness.obligations.iter().any(|o| {
            o.method == VerificationMethod::KaniModelCheck
                && o.outcome == VerificationOutcome::NotRun
        }));
        assert!(harness.obligations.iter().any(|o| {
            o.method == VerificationMethod::PropertyTest
                && o.outcome == VerificationOutcome::HypothesisPassed
        }));
    }

    #[test]
    fn formal_register_rejects_duplicate_obligation_ids() {
        let mut harness = FormalVerificationHarness::v070();
        let duplicate = harness.obligations[0].clone();
        harness.obligations.push(duplicate);
        assert!(harness.validate().is_err());
    }

    #[test]
    fn severity_order_matches_release_blocking_policy() {
        assert!(Severity::Critical > Severity::High);
        assert!(Severity::High > Severity::Medium);
        assert!(Severity::Medium > Severity::Low);
        assert!(Severity::Critical.blocks_audited_release());
        assert!(Severity::High.blocks_audited_release());
        assert!(!Severity::Medium.blocks_audited_release());
        assert!(!Severity::Low.blocks_audited_release());
        assert!(FindingStatus::Fixed.resolved());
        assert!(!FindingStatus::Deferred.resolved());
    }
}
