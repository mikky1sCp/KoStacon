# KoStacon v0.6.0 — Benchmark Results

> **Testnet-only.** These numbers are engineering measurements on one
> development machine, not independent performance certification and not an
> audit. They cover the v0.6.0 candidate at `PROTOCOL_VERSION = 0.6.0`.
>
> **v0.7.0 status (Audit & Stabilization Release, unaudited testnet).** No new
> benchmark campaign was run for v0.7.0 because no consensus, cryptographic,
> wire or algorithm changed; the v0.6.0 measurements below are carried forward
> unchanged as single-host evidence. v0.7.0's hardening (RPC/P2P/SPV bounds,
> atomic RBF, bounded history) adds no measured throughput path. The protocol
> surface is frozen for v0.7.x; see [PROTOCOL_FREEZE.md](PROTOCOL_FREEZE.md).

Measured: **2026-12-31** (Asia/Krasnoyarsk). Machine: Intel Core i3-12100,
4 physical cores / 8 logical processors, ~3.3 GHz; Windows 10 Pro 22H2
(19045), x86-64. Toolchain: `rustc 1.99.1` (58cf8f9c3 2026-10-13),
`cargo 1.99.1`. Profile: `release` (`opt-level = 3`, `lto = "thin"`).
All builds used `--offline`; the dependency versions are pinned by
`Cargo.lock` and `scripts/check_lockfile.py`.

## 1. What is and is not claimed

* **Batch verification is parallel fan-out.** `BatchVerifier` checks every
  proof with the unchanged single-proof verifier and reports the lowest
  failing index. It is not randomized algebraic multi-scalar batching, and it
  does not change soundness assumptions. With 8 logical CPUs the speedup
  plateaus at roughly 4.5x; N=1 is intentionally not faster.
* **Range-proof aggregation (one proof for N outputs) is not implemented.**
  The transaction format still carries one 672-byte proof per output. The
  batch path verifies independent proofs faster; it does not shrink the wire
  format. This is a documented v0.7+ item, not a v0.6.0 deliverable.
* **PoUW matmul** is bit-identical to the v0.5.0 schoolbook kernel. The
  optimization is cache-transposition plus 4-way accumulation; it uses no
  `unsafe`, no explicit SIMD intrinsics and no GPU. Multithreading is used by
  the batch verifiers and wallet/SPV paths, not inside the 32×32 consensus
  kernel.
* Numbers are medians shown by Criterion (with its bracketed confidence
  interval). Different CPUs, load, SQLite cache state and disk speed will
  change them.

## 2. Batch verification (CLSAG ring 16 and Bulletproofs)

Command (bounded run for the published table):

```text
cargo bench -p kostacon-crypto --bench batch_verify -- \
  --warm-up-time 1 --measurement-time 2
```

The benchmark builds 1000 items once, then benchmarks prefixes of length
1, 10, 100 and 1000. `independent` is a sequential loop of the single
verifier; `batch` is `verify_clsag_batch` / `verify_range_batch` using
`std::thread::scope` workers across all 8 logical CPUs. Lower is better.

### CLSAG (ring 16)

| N | Independent median | Batch median | Speedup |
|---:|---:|---:|---:|
| 1 | 3.255 ms | 3.313 ms | 0.98x |
| 10 | 30.921 ms | 10.281 ms | 3.01x |
| 100 | 305.28 ms | 76.383 ms | 4.00x |
| 1000 | 3.0787 s | 675.35 ms | 4.56x |

At N=1000 the batch path sustains about **1481 CLSAG verifications/s**
(single-thread independent path: about 325/s). A worker panic is treated as a
failed batch item (never as success), and a batch returns `Ok` iff every
single verification returns `Ok`.

### Bulletproof range proofs (64-bit, one proof per output)

| N | Independent median | Batch median | Speedup |
|---:|---:|---:|---:|
| 1 | 10.892 ms | 10.923 ms | 1.00x |
| 10 | 113.64 ms | 33.781 ms | 3.36x |
| 100 | 1.0901 s | 255.76 ms | 4.26x |
| 1000 | 12.313 s | 2.7044 s | 4.55x |

At N=1000 the batch path sustains about **370 range-proof verifications/s**
(independent: about 81/s). The proof size remains 672 bytes; no aggregation
or wire-format change is claimed.

### Cross-check from the node harness

`cargo run --release -p kostacon-node --features pouw --example v6_bench`
on the same machine (a separate run):

| Workload | Sequential | Parallel batch | Speedup |
|---|---:|---:|---:|
| CLSAG ring 16, N=48 | 151.00 ms | 31.79 ms | 4.75x |
| Range proof, N=24 | 251.68 ms | 71.46 ms | 3.52x |

## 3. PoUW matmul (32×32, 64×64, 128×128)

Command: `cargo bench -p kostacon-core --features pouw --bench matmul --
  --warm-up-time 1 --measurement-time 2 --sample-size 20`.

| Matrix size | v0.5.0 schoolbook | v0.6.0 optimized | Speedup |
|---:|---:|---:|---:|
| 32×32 | 65.063 µs | 21.925 µs | 2.97x |
| 64×64 | 568.58 µs | 179.40 µs | 3.17x |
| 128×128 | 4.7228 ms | 1.7753 ms | 2.66x |

The consensus dimension remains **32×32** (`POUW_MATRIX_DIM`). The 64 and
128 cases are stress/headroom measurements of the same kernel; they are not
consensus parameters. Each output is compared with the independent
schoolbook reference in tests and bench setup. CPU utilization is one
physical thread for `matmul_mod`; batch verification and scanning are the
multi-threaded parts of this release. GPU acceleration was not implemented
(optional in the brief).

## 4. Wallet scanning over 100,000 outputs

Command: `cargo bench -p kostacon-wallet --bench scanning --
  --warm-up-time 1 --measurement-time 2`.

The benchmark builds a synthetic chain of 6250 blocks × 16 outputs = 100,000
outputs paid to an unrelated wallet; the scanning wallet has one address and
finds zero outputs. This isolates ECDH/view-key scanning cost. The views are
cached once per scan (the v0.6.0 `CachedScanKeys` optimization); all 100k
outputs are checked against that address.

| Mode | Median | Speedup / notes |
|---|---:|---|
| Sequential, 100k | 8.8474 s | baseline |
| Parallel, 100k | 2.4386 s | **3.63x** on 8 logical CPUs |
| Incremental, 1600 new outputs | 135.02 ms | only blocks above the cursor |
| Incremental, nothing new | 2.1345 µs | cursor check returns immediately |

### Memory

`cargo run --release -p kostacon-wallet --example scan_memory` builds the
same 100,000-output synthetic chain (6,250 blocks, 34,000,000 bytes of
serialized-equivalent transaction weight) and scans it once. External
working-set sampling (100 ms interval plus the process peak counter) gave
**peak working set 48.49 MiB**. Building the synthetic chain took 21.25 s
and is excluded from the scan number; the chain and the result vector are
held for 3 s after the scan so the peak is observable. This is process-level
memory, not a heap profiler; SQLite, a real wallet index and a full node
would add their own overhead.

### Node-harness incremental/parallel cross-check

`v6_bench` on a 200-block source chain (100 outputs owned by the scanning
wallet):

| Mode | Time | Speedup |
|---|---:|---:|
| Full scan, sequential | 27.23 ms | baseline |
| Full scan, parallel | 5.47 ms | 4.97x |
| Incremental, 100 new blocks | 15.31 ms sequential / 3.14 ms parallel | — |
| Incremental, no new blocks | 0.40 µs | — |

## 5. SPV

### 100,000-header sync over real loopback TCP

Command: `cargo run --release -p kostacon-spv --example spv_sync_100k`
(default 100,000 headers).

| Measurement | Result |
|---|---:|
| Blocks accepted | 100,000 |
| Connect + pipelined header sync | **267.9 ms** |
| Effective rate | **373,264 headers/s** |
| `GetHeaders` rounds | 1,564 |
| Pre-building a valid PoW/LWMA header chain (excluded from sync time) | 162,151.6 ms |

The client is the real `SPVClient`: it validates version, height, parent
hash, timestamp, expected LWMA difficulty, proof of work and non-zero Merkle
root for every header. The in-process peer speaks real framed P2P over
loopback. Header batches are 64 (`SPV_HEADER_BATCH`); one request is kept in
flight while the previous batch is validated (v0.6.0 pipelining). A 2,000-
header smoke run measured 19.6 ms (101,901 headers/s), consistent with the
large run after fixed per-batch costs. Network conditions on the public
Internet will dominate real-world latency; this measures client/validation
overhead and pipelining, not WAN throughput.

### SPV transaction validation (range proofs + commitments)

`v6_bench` validates 8 wallet-built transactions through
`kostacon_spv::validate_spv_transaction` (output range proofs, fee-offset
range proof, Pedersen balance consistency and canonical encodings) in
112.35 ms total, about **14.04 ms/tx** on this machine. SPV proof caching is
covered by `SPVClient::verified_proof_count` and the integration test; it is
not included in that per-tx validation figure.

## 6. Decoy selection

`v6_bench`, ring 16 from 5,000 candidate outputs with the default calibrated
policy: **0.225 ms** per selection (builds the eligible age buckets and draws
15 unique decoys). The new 100k-sample statistical tests (χ²/KS) are the
correctness/privacy evidence, not a performance benchmark; their measured
values are in [PRIVACY_ANALYSIS.md](PRIVACY_ANALYSIS.md).

## 7. Load / throughput (single-host, bounded)

Command: `cargo run --release -p kostacon-node --example v6_load`.

| Workload | Operations | Wall time | Throughput | Caveat |
|---|---:|---:|---:|---|
| RBF | 16 replacements | 586.52 ms | **27.3 replacements/s** | default ring 16; each item is full validation of the old tier-1 tx and the tier-2 replacement plus eviction; excludes transaction construction |
| Cover-traffic generation | 16 self-transfers | 1512.64 ms | **10.58 tx/s** | same wallet builder as `emit_cover_traffic`; excludes mining, propagation and the mempool insertion; single-threaded |

Batch-verification TPS from Section 2: **~1481 CLSAG/s** and **~370
Bulletproof/s** at N=1000 on this host. These load figures are not
end-to-end network TPS and should not be compared with public-chain
throughput.

### DDoS / flooding behaviour

Flooding tests are functional and deterministic rather than throughput
benchmarks:

* `kostacon-net/tests/scoring.rs`: a TCP peer handshakes and floods frames
  past the token bucket; the node disconnects it, increments
  `rate_limited_messages`, penalises reputation and eventually bans it; a
  disabled limiter allows bursts; bans persist and expire.
* `kostacon-node/tests/v6_features.rs`: a bad peer cannot prevent block
  acceptance or leave the node unable to serve RPC; partition/healing is
  tested between independently mined forks.
* RPC rate limits, body limits and timeouts remain covered by the existing
  RPC integration tests (v0.5.x suites), not re-measured here.

No CPU/GPU utilization telemetry was recorded for the PoUW kernel in this
release beyond wall-clock timings; an optional GPU backend was not built or
benchmarked.

## 8. Reproducing

```bash
cargo bench --locked -p kostacon-core --features pouw --bench matmul
cargo bench --locked -p kostacon-crypto --bench batch_verify
cargo bench --locked -p kostacon-wallet --bench scanning
SPV_BENCH_HEADERS=100000 cargo run --locked --release -p kostacon-spv --example spv_sync_100k
cargo run --locked --release -p kostacon-node --features pouw --example v6_bench
cargo run --locked --release -p kostacon-node --example v6_load
cargo run --locked --release -p kostacon-wallet --example scan_memory
```

On a slow or shared machine, reduce Criterion sampling, e.g.
`-- --warm-up-time 1 --measurement-time 1 --sample-size 10`. The
`batch_verify` and `scanning` benches deliberately cap `sample_size` at 10
because N=1000 proofs and 100,000-output scans are large per iteration.

## 9. Raw evidence in this workspace

The run logs used for these tables are generated artifacts (not committed):
`target/bench-batch.log`, `target/bench-matmul.log`, `target/bench-scan.log`,
`target/bench-spv-sync.log`, `target/v6-bench.log`, `target/v6-load.log`.
Re-run the commands above to regenerate them; Criterion also writes
machine-readable estimates under `target/criterion/`.
