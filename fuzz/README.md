# Fuzzing KoStacon

KoStacon's offline test-suite does not depend on `cargo-fuzz`, `libfuzzer-sys`
or `arbitrary` (those crates are not available in the offline registry used by
this workspace). Instead it ships a deterministic corpus and replay/mutation
harness that runs with every `cargo test`:

* Corpus: `fuzz/corpus/`
  * `chain/blocks.json` — the fixture chain (v0.2.0 genesis + 12 mined blocks)
    that the corpus transaction is valid against;
  * `tx/private_tx_raw.json` — a real CLSAG (ring 8) + Bulletproofs private
    transaction in internal serde form;
  * `tx/private_tx_formatted.json` — the same transaction in RPC/JSON display
    form accepted by `sendrawtransaction`;
  * `tx/coinbase_genesis_raw.json` — the confidential coinbase of genesis
    (Schnorr subsidy-equality proof);
  * `block/genesis.json` — the embedded genesis block;
  * `frame/*.bin` — length-prefixed P2P frames (`version`, `getheaders`,
    `headers`, `getblocks`, `getblock`, `getpeers`, `peers`, `ping`, `pong`,
    `stemtx`, `flufftx`).
* Harness: `crates/kostacon-node/tests/fuzz_corpus.rs`
  * replays every corpus artefact through the real parsers: `serde` into
    `Transaction`/`Block`, `NodeRpcBackend::call("sendrawtransaction")`,
    `validate_regular_transaction`/`validate_block` against the replayed
    fixture chain, Bulletproofs verification (outputs and fee),
    `RingSignature` parsing and `FrameReader`;
  * applies several thousand deterministic mutations (Xorshift64* seeded): byte flips,
    truncation, insertion, deletion, block copies, and JSON-aware key/array/
    leaf mutations (delete/duplicate/replace/swap, hex digit flips, type
    confusion, oversized numbers/strings);
  * asserts that malformed input always yields an error or a rejected
    proof/signature — never a panic, never a false `verified` — and that P2P
    frames cannot decode to something larger than their input.

Run it (offline):

```powershell
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
```

Regenerate the corpus after a format change (fresh randomness, rewrites every
file including the fixture chain):

```powershell
$env:KOSTACON_DUMP_CORPUS = "1"
cargo test --offline -p kostacon-node --test fuzz_corpus -- --nocapture
Remove-Item Env:KOSTACON_DUMP_CORPUS
```

## Optional: coverage-guided cargo-fuzz targets

`fuzz/Cargo.toml` and `fuzz/fuzz_targets/` contain standard cargo-fuzz targets
(`tx_json`, `block_json`, `frame`) for continuous fuzzing where network access
is available. The `fuzz` directory is excluded from the main workspace (it is
its own `[workspace]`), so the offline build never tries to fetch `libfuzzer-sys`.

```bash
cargo install cargo-fuzz            # needs network access
cd fuzz
cargo fuzz run tx_json   corpus/tx
cargo fuzz run block_json corpus/block
cargo fuzz run frame     corpus/frame
```

The targets simply feed bytes into the same parsers as the deterministic
harness:

* `tx_json` — `serde_json::from_slice::<Transaction>`, `txid()`, `weight_bytes()`;
* `block_json` — `serde_json::from_slice::<Block>`, `hash()`, `txids()`;
* `frame` — pushes bytes into `FrameReader` and drains complete frames
  (checking the 4-byte length prefix, `MAX_FRAME_BYTES` cap and JSON decode).

Initial seeds can be copied from `corpus/tx/*.json`, `corpus/block/*.json` and
`corpus/frame/*.bin`.
