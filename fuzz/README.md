# Fuzzing KoStacon v0.3.0

The offline test suite does not depend on `cargo-fuzz`, `libfuzzer-sys` or
`arbitrary` (those crates are not in the offline registry used by this
workspace). It ships a deterministic corpus and replay/mutation harness that
runs with every default `cargo test`, plus optional coverage-guided targets in
this separate workspace for environments with network access.

## Deterministic corpus

`fuzz/corpus/` contains v0.3.0 artifacts:

* `chain/blocks.json` — a v3 fixture chain (genesis + mined blocks, including
  `pouw_root` fields) that the corpus transaction validates against;
* `tx/private_tx_raw.json` — a real private transaction with CLSAG (ring 8) and
  single-value Bulletproofs in internal serde form;
* `tx/private_tx_formatted.json` — the same transaction in the RPC display form
  accepted by `sendrawtransaction`;
* `tx/coinbase_genesis_raw.json` — the confidential genesis coinbase with its
  Schnorr subsidy-equality proof;
* `block/genesis.json` — the embedded v3 genesis;
* `frame/*.bin` — length-prefixed P2P v3 frames: `version`, `getheaders`,
  `headers`, `getblocks`, `getblock`, `getpeers`, `peers`, `ping`, `pong`,
  `stemtx`, `flufftx`, `gettxproof`, `txproof_some`, `txproof_none`.

`crates/kostacon-node/tests/fuzz_corpus.rs` replays every artifact through the
real parsers and applies deterministic mutations (Xorshift64*):

* `serde` into `Transaction`/`Block`/`RangeProof`/`RingSignature`;
* `NodeRpcBackend::call("sendrawtransaction")` (RPC parse + full consensus
  validation);
* `validate_regular_transaction`/`validate_block` against the fixture chain;
* Bulletproofs verification for outputs/fee and CLSAG parsing;
* `FrameReader` for all frame types including `GetHeaders`/`Headers` and
  `GetTxProof`/`TxProof`, with partial/split reads and adversarial length
  prefixes (0, cap+1, `u32::MAX`);
* JSON-aware key/array/leaf mutations and byte flips/truncation/insertion;
* schema-v3 storage: mutated stored block images with plausible SQLite
  metadata are inserted directly and must make `load_all_blocks` and
  `check_integrity` return errors instead of panicking or accepting data.

Tests assert malformed input yields an error/rejected proof and never a panic;
P2P frames cannot decode to a payload larger than their input. The storage
case supplements the dedicated schema/migration/integrity tests in
`crates/kostacon-storage/tests/sqlite.rs`.

Run:

```powershell
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
```

Regenerate/extend the corpus after format changes (fresh randomness rewrites
the fixture chain and transactions):

```powershell
$env:KOSTACON_DUMP_CORPUS = "1"
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
Remove-Item Env:KOSTACON_DUMP_CORPUS
```

The corpus targets transactions, blocks, P2P frames and stored rows; it does
not contain an HTTP server fuzz target. RPC parsing is exercised via the
backend `call` path. Mutation is deterministic, not a coverage-guided
campaign; repeated runs use the same PRNG seed, and mutation failures are not
minimized automatically.

## Optional coverage-guided cargo-fuzz targets

`fuzz/Cargo.toml` and `fuzz/fuzz_targets/` contain standard cargo-fuzz targets
(`tx_json`, `block_json`, `frame`) for continuous fuzzing where network access
is available. The directory is excluded from the main workspace (it is its own
`[workspace]`), so the offline build never fetches `libfuzzer-sys`.

```bash
cargo install cargo-fuzz            # needs network access
cd fuzz
cargo fuzz run tx_json   corpus/tx
cargo fuzz run block_json corpus/block
cargo fuzz run frame     corpus/frame
```

The targets feed bytes into the same parsers:

* `tx_json` — `serde_json::from_slice::<Transaction>`, `txid()`,
  `weight_bytes()`, `is_coinbase()`, `sighash()`;
* `block_json` — `serde_json::from_slice::<Block>`, `hash()`, `txids()`, txids;
* `frame` — pushes bytes into `FrameReader` and drains complete frames
  (checking the 4-byte length prefix, `MAX_FRAME_BYTES` cap and JSON decode).

Seed with copies of `corpus/tx/*.json`, `corpus/block/*.json` and
`corpus/frame/*.bin`. There is no coverage-guided storage target; schema/row
robustness is covered by the deterministic test above and the storage test
suite. A coverage-guided run was **not** performed for this release candidate;
CI uses the offline corpus replay. See `docs/AUDIT_PACKAGE.md` and
`docs/TRACEABILITY.md` for the verification-gap register.
