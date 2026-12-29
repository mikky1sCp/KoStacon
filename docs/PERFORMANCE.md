# KoStacon v0.4.0 — Load and Performance Measurements

> **v0.4.0 note.** No consensus parameter or transaction format changed, so
> the v0.3.0 measurements below remain the reference baseline. v0.4.0 adds a
> bounded `CI / load` job that runs the same release benchmark for PoW and
> PoUW with a 10-minute timeout per engine. The numbers below are from the
> recorded Windows workstation, not from the CI runner; rerun the commands at
> the end on the target host before making capacity claims.

These are **single-machine engineering measurements** of the v0.3.0 release
candidate. They are not a mainnet capacity guarantee, not a comparison with
Pearl or Monero, and not a substitute for a multi-host load test. The raw
reports are checked in under [`docs/bench/`](bench/) and every number below can
be reproduced with the commands at the end.

## 1. Environment and build

| Item | Value |
|------|-------|
| Machine | Intel Core i3-12100 (12th Gen, 4 cores / 8 logical processors, ~3.3 GHz) |
| OS | Windows 10 Pro 22H2, build 19045.6456 |
| Architecture | x86-64 |
| Toolchain | `rustc 1.99.1`, `cargo 1.99.1` |
| Profile | `--release` (`opt-level = 3`, thin LTO) |
| Build | `cargo build --release -p kostacon-node --features pouw --example bench` |
| Datadir | Local temporary SSD-backed directory, SQLite WAL |
| Host load | Interactive workstation during measurement; no CPU pinning, no frequency locking |

The benchmark is one process. The node has no multi-threaded miner: the
wall-clock work is single-threaded CPU work plus SQLite. The CPU and memory
sample was taken with PowerShell `Get-Process` while the benchmark held its
allocated state for 3 seconds after writing the report. CPU utilization is
`TotalProcessorTime / workload_wall_time` on the 8-logical-CPU host.

## 2. What was measured

For both engines, using `crates/kostacon-node/examples/bench.rs`:

1. **Raw engine latency** — five fresh headers at the engine's initial
   difficulty, timing `ConsensusEngine::mine` and `verify_pow` separately.
2. **Node block-production cost** — 18 real blocks produced by
   `NodeService::mine_one_at` through the full path (block construction,
   confidential coinbase, validation, SQLite persistence, chain-state update),
   using synthetic timestamps exactly one target interval apart so difficulty
   stays at its initial value. This is *not* an equilibrium block interval and
   includes no P2P relay or transaction traffic.
3. **Confidential transaction validation throughput** — one real wallet-built
   transaction (one input, two outputs, ring size 8, two single-value
   Bulletproofs, 2,016 proof bytes, 2,876 estimated transaction bytes), fully
   validated 200 times against the same chain state in one thread. This is a
   consensus-validation microbenchmark, not a mempool or network TPS result.
4. **Resource use** — sampled separately during the 200-validation workload.

The benchmark is intentionally conservative: zero transactions per block for
the block-production phase, a small chain, initial (low) difficulty, no P2P
peers, no reorgs, and no concurrent RPC load.

## 3. Results

### 3.1 Headline medians (three repeated release runs)

Each repeat used `--blocks 18 --validations 200`. The table reports the median
of the three repeats. Individual runs are in [`docs/bench/`](bench/).

| Metric | SHA-256 PoW | Matmul PoUW |
|--------|-------------|-------------|
| Difficulty in benchmark | 12 leading zero bits | 8 leading zero bits |
| Target block time (consensus) | 2 s | 10 s |
| Raw `mine` latency, initial difficulty (median) | **2.094 ms** | **8.989 ms** |
| Node block-production cost, 18 blocks (median average/block) | **38.018 ms** | **50.453 ms** |
| Implied block-production rate at initial difficulty | ~26.3 blocks/s | ~19.8 blocks/s |
| Full consensus validation throughput, ring-8 1-in/2-out tx (median) | **29.99 tx/s** | **30.25 tx/s** |
| Expected attempts at initial difficulty (geometric mean) | 4,096 SHA-256 EVALs | 256 matmul EVALs |
| Implied raw work rate (derived, approximate) | ~1.96 M SHA-256 header attempts/s | ~28.5 k matmul attempts/s ≈ 0.93 G field multiplications/s |

The work-rate row is derived from the expected geometric number of attempts
and the median observed latency; it is not a separately counted attempt rate.
PoW raw verification is a single SHA-256 evaluation (sub-microsecond timing
resolution in the sample); PoUW verification is one 32×32 matrix product plus
hashes (about 0.05 ms in the sampled run).

The 30 tx/s figure means a maximum-size 256-transaction block costs roughly
8.5 s of single-threaded full-validation CPU. This is the key throughput
constraint exposed by this first measurement: PoW's 2 s target and PoUW's 10 s
target are both shorter than sequential validation of a maximum-size block at
this transaction shape. No claim of mainnet TPS is made; batching, parallel
verification, larger rings, or more inputs/outputs will change it.

### 3.2 Resource use during the validation workload

Sampled run (`docs/bench/pow-sampled.txt`, `pouw-sampled.txt`):

| Resource | SHA-256 PoW | Matmul PoUW |
|----------|-------------|-------------|
| Workload wall time | 7.839 s | 7.830 s |
| CPU time consumed at sample | 7.500 s | 7.734 s |
| Single-core utilization (CPU time / wall time) | **95.7 %** | **98.8 %** |
| Working set at sample | **6.4 MiB** | **6.4 MiB** |
| Peak working set | **6.4 MiB** | **6.4 MiB** |

The process stayed on one CPU core; the host has eight logical CPUs. Memory is
the process working set reported by Windows for this small-chain benchmark and
excludes some shared system/DLL pages from the process view. It should not be
extrapolated directly to a long-lived mainnet node with a large chain, many
peers and a large mempool; that measurement remains to be done. SQLite
disk-file growth was not separately profiled.

### 3.3 Run-to-run observations

The three no-hold repeats showed:

| Run | PoW raw mine (ms) | PoW node block (ms) | PoW validation (tx/s) | PoUW raw mine (ms) | PoUW node block (ms) | PoUW validation (tx/s) |
|-----|-------------------|---------------------|-----------------------|--------------------|----------------------|------------------------|
| 1 | 2.845 | 38.018 | 29.52 | 8.989 | 51.091 | 29.94 |
| 2 | 1.894 | 38.749 | 30.39 | 8.969 | 50.453 | 30.25 |
| 3 | 2.094 | 37.690 | 29.99 | 9.059 | 50.122 | 30.39 |

The spread illustrates the limits of a single workstation without CPU pinning.
The PoUW raw-mining latency is about 4.3× the PoW raw-mining latency at the
chosen testnet parameters; a matmul attempt does much more work than one
SHA-256 compression. Node block cost is closer between engines because
non-mining overhead (block assembly, wallet coinbase, validation and SQLite
commit) is shared. Memory and CPU samples in the table above come from the
separate sampled run; the two engines were not sampled simultaneously.

### 3.4 What this does not establish

* Not a TPS claim for the P2P network, RPC, mempool admission under flood, or
  multi-node operation. The SPV, TLS, Dandelion, Tor and wallet-RPC acceptance
  tests are functional, not capacity tests.
* Not a PoW/PoUW security measurement. "Useful work" here is the deterministic
  matmul circuit described in `docs/SPEC.md`; no ML training benefit is claimed.
* PoUW's testnet matrix is only 32×32. Production parameters would change
  mining cost, verification cost and the retarget unit and require a new
  protocol/genesis.
* No GPU, SIMD-specific, BLAS, multi-thread or ASIC/FPGA implementation was
  benchmarked. The kernel is portable scalar Rust with compiler optimization.
* Memory was not sampled under a long-running chain or 64 MiB Argon2id wallet
  derivation. Wallet creation/opening has a deliberate memory-hard cost.
* No long-duration soak or fuzz-campaign runtime was measured.

### 3.5 v0.4.0 verification run

After the version bump and test-infrastructure changes, one fresh release run
per engine was executed on the same workstation with
`--blocks 18 --validations 200`; raw reports are
[`bench/bench-pow-v040.txt`](bench/bench-pow-v040.txt) and
[`bench/bench-pouw-v040.txt`](bench/bench-pouw-v040.txt). Protocol parameters
and consensus code are unchanged from v0.3.0, so these numbers differ from the
medians above only by run-to-run variation.

| Metric (single run) | SHA-256 PoW | Matmul PoUW |
|---|---:|---:|
| Raw mine average at initial difficulty | 1.641 ms | 9.846 ms |
| Raw verify average | <0.001 ms | 0.046 ms |
| Node block-production average, 18 blocks | 39.478 ms | 49.210 ms |
| Node block-production rate | 25.33 blocks/s | 20.32 blocks/s |
| Full validation throughput, ring-8 1-in/2-out tx | 28.47 tx/s | 27.43 tx/s |
| Workload wall time | 7.879 s | 8.361 s |

Separate hold-mode samples (raw reports
[`bench-pow-sampled-v040.txt`](bench/bench-pow-sampled-v040.txt),
[`bench-pouw-sampled-v040.txt`](bench/bench-pouw-sampled-v040.txt)) gave:

| Resource | SHA-256 PoW | Matmul PoUW |
|---|---:|---:|
| CPU time at sample / workload wall time | 7.641 s / 7.792 s = 98.1% of one core | 7.641 s / 7.682 s = 99.5% of one core |
| Working set at sample (peak) | 6.43 MiB | 6.45 MiB |

The CPU and memory samples are single-host, small-chain measurements taken
while the process was holding its state; they are not mainnet or long-soak
capacity claims. The CI `load` job repeats the no-hold scenario under a
10-minute timeout per engine and uploads the reports as artifacts.

## 4. Reproduce

```powershell
# Build once with both engines and the benchmark example.
cargo build --offline --release -p kostacon-node --features pouw --example bench

# Run three times per engine (Windows binary shown; on Linux use target/release/examples/bench).
foreach ($engine in "pow", "pouw") {
    1..3 | ForEach-Object {
        & target\release\examples\bench.exe --engine $engine --blocks 18 `
            --validations 200 --report "target\bench-$engine-run$_.txt"
    }
}

# Resource sample: write a report and hold the process for 3 s while sampling
# it externally (for example with Get-Process in PowerShell).
& target\release\examples\bench.exe --engine pow --blocks 18 --validations 200 `
    --report target\bench-pow-sampled.txt --hold-ms 3000
```

For a source-only build without the optional PoUW engine, omit
`--features pouw`; only the `pow` benchmark will run. The benchmark defaults to
18 blocks because that gives the wallet enough mature outputs for a ring of
eight; it is not a network parameter. Every reported number in the tables above
is from the checked-in raw reports generated on the machine described in §1.
