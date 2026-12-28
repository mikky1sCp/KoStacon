# KoStacon v0.3.0 — Test Network Operator Runbook

v0.3.0 is a development/test network release candidate and has **not** been
audited. Do not use real funds. This runbook covers a two-node private test
network, PoW and matmul PoUW, subaddress payments, wallet export/restore,
cover traffic, Tor transport, TLS/mTLS RPC, SPV and finality-halt recovery.

All PowerShell examples assume the repository root, Windows PowerShell 5+,
`curl.exe` (the real executable, not the `curl` alias), and ports
`18080/18081` (node A), `18082/18083` (node B), `19080/19081` (PoUW examples).
Change them if occupied. Run each node in its own terminal.

## 1. Build and preflight

```powershell
cargo --version
rustc --version

# Default SHA-256 PoW build plus tests/tools.
cargo test --offline --workspace --all-targets

# PoUW build support (pow remains compiled by default; runtime selects pouw).
cargo test --offline -p kostacon-core --no-default-features --features pouw
cargo test --offline -p kostacon-node --no-default-features --features pouw

# Optional feature checks.
cargo test --offline -p kostacon-net --features tor
cargo test --offline -p kostacon-rpc --features tls
cargo test --offline -p kostacon-node --features tls --test tls_integration
cargo test --offline -p kostacon-node --features cover_traffic --test v2_features cover_traffic
```

Secrets are read from the environment, never command-line flags:

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "correct horse battery staple"   # required by default
$env:KOSTACOND_RPC_TOKEN = "change-me-to-a-long-random-token"   # optional but recommended
```

Use distinct wallet passwords/tokens per node in a real test topology. Clear
them from the environment when finished (`Remove-Item Env:KOSTACOND_WALLET_PASSWORD`).

The daemon refuses to start a new/existing encrypted wallet without the password.
`--no-encryption` is the explicit, loudly warned dev-only opt-in to a plaintext
wallet; never use it with anything valuable.

## 2. Start two PoW nodes

Terminal A:

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "node-a-password"
$env:KOSTACOND_RPC_TOKEN = "node-a-rpc-token"
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-a --listen 127.0.0.1:18080 --rpc 127.0.0.1:18081
```

Terminal B (seeded with A; B does not mine initially):

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "node-b-password"
$env:KOSTACOND_RPC_TOKEN = "node-b-rpc-token"
cargo run --offline -p kostacon-node --bin kostacond -- `
    --datadir node-b --listen 127.0.0.1:18082 --rpc 127.0.0.1:18083 `
    --seed 127.0.0.1:18080
```

Useful startup flags (also available as config-file keys; see `--help` and
`src/main.rs`): `--config FILE`, `--consensus pow|pouw`, `--transport tcp|tor`,
`--tor-proxy ADDR`, `--max-outbound`, `--max-inbound`,
`--max-outbound-per-ip`, `--no-dandelion`, `--stem-hops`,
`--per-hop-fluff`, `--fluff-probability`, `--epoch-secs`, `--epoch-blocks`,
`--rpc-rate-limit`, `--rpc-burst`, `--tls-cert`, `--tls-key`,
`--tls-client-ca`, `--require-mtls-admin`, `--cover-traffic`,
`--cover-traffic-interval`, `--no-encryption`, `--migrate-storage`.

Health and readiness:

```powershell
curl.exe -s http://127.0.0.1:18081/health
curl.exe -s -H "Authorization: Bearer node-a-rpc-token" http://127.0.0.1:18081/ready
curl.exe -s -H "Authorization: Bearer node-a-rpc-token" http://127.0.0.1:18081/metrics
```

`/health` is unauthenticated and returns 503 with `status: "halted"` after a
deep-reorg halt. `/ready` is authenticated when a token is configured and also
returns 503 while halted or when the storage integrity/readiness check fails.

## 3. First confidential payment to a subaddress

On A allocate the main address (index 0), then mine 20 blocks. Every output is
locked for 10 blocks, so at next height 21 A has 11 mature coinbases, enough
for ring 8.

```powershell
$H = @{ "Authorization" = "Bearer node-a-rpc-token"; "Content-Type" = "application/json" }
$A = "http://127.0.0.1:18081/"
$B = "http://127.0.0.1:18083/"
$HB = @{ "Authorization" = "Bearer node-b-rpc-token"; "Content-Type" = "application/json" }

curl.exe -s -X POST $A -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST $A -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"generateblocks","params":[20]}'

# On B allocate main + one subaddress; the second call returns ksub1...
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"getnewaddress","params":[]}'
```

Copy B's `ksub1...` address and send 5 KST from A (amount is atomic units,
`500000000` = 5 KST):

```powershell
curl.exe -s -X POST $A -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"sendtransaction","params":{"to":"ksub1...","amount":500000000}}'
curl.exe -s -X POST $A -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"generateblocks","params":[1]}'
```

Wait for B to sync (`getblockcount` equals A's 21) and inspect:

```powershell
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":5,"method":"getbalance","params":[]}'
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":6,"method":"getwalletoutputs","params":[]}'
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":7,"method":"getrawtransaction","params":["<txid>"]}'
```

Chain-facing `getblock` / `getrawtransaction` responses do not contain plaintext
amounts, recipients or keys; the owner wallet sees them only through wallet
RPCs. The wallet history methods require owner authorization and should be
protected like `getseed`:

```powershell
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":8,"method":"gethistory","params":{"format":"csv"}}'
curl.exe -s -X POST $B -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":9,"method":"getsubaddresses","params":[]}'
```

Wallet encryption is on by default. To rotate/encrypt an existing plaintext
wallet after an explicit `--no-encryption` dev run, call the admin method
`encryptwallet` with the new password, stop, unset conflicting options, and
restart with `KOSTACOND_WALLET_PASSWORD`; see `docs/MIGRATION.md` §4.2.

## 4. Matmul PoUW node (two-node sync)

Build with `pouw` and select it at runtime. With both `pow` (default) and
`pouw` compiled, `pow` remains the default unless `--consensus pouw` or
`consensus = "pouw"` is set. Do not mix PoW and PoUW nodes on one chain: their
block predicates differ.

Terminal A:

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "pouw-node-a-password"
cargo run --offline -p kostacon-node --features pouw --bin kostacond -- `
    --datadir pouw-a --listen 127.0.0.1:19080 --rpc 127.0.0.1:19081 --consensus pouw
```

Terminal B:

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "pouw-node-b-password"
cargo run --offline -p kostacon-node --features pouw --bin kostacond -- `
    --datadir pouw-b --listen 127.0.0.1:19082 --rpc 127.0.0.1:19083 `
    --seed 127.0.0.1:19080 --consensus pouw
```

The equivalent `node-pouw.toml`:

```toml
datadir = "pouw-a"
listen = "127.0.0.1:19080"
rpc = "127.0.0.1:19081"
consensus = "pouw"
transport = "tcp"
```

The password/token remain environment variables; they are not config keys.

Mine and check the engine and sync:

```powershell
curl.exe -s -X POST http://127.0.0.1:19081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getnewaddress","params":[]}'
curl.exe -s -X POST http://127.0.0.1:19081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"generateblocks","params":[2]}'
curl.exe -s -X POST http://127.0.0.1:19081/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"getinfo","params":[]}'
curl.exe -s -X POST http://127.0.0.1:19083/ -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"getbestblockhash","params":[]}'
```

`getinfo.engine` must be `pouw-matmul-gf2p31m1-v3`, `engine_pouw` true, and
both nodes must converge on the same `getbestblockhash`. PoUW mining is
CPU-bound; two blocks at testnet initial bits are quick, but expect a
time-varying target (10 s) once timestamps advance normally. `pouw` requires
the compile-time feature: without it, `--consensus pouw` is an explicit startup
error, not a fallback to PoW.

## 5. Dandelion++ and cover traffic

Defaults are enabled Dandelion++ with `stem_hops=4`, origin/p_fluff 10%, epochs
600 s or 300 blocks. To explicitly observe a deterministic stem path in a
5-node test, use `--stem-hops 2 --fluff-probability 0 --per-hop-fluff 0` with a
line topology and `--max-outbound 1`; see
`v2_features::dandelion_stem_chain_then_fluff_hides_origin`.

Cover traffic:

```powershell
# Build with the feature, start a funded node, wait for mature outputs, then
# call emit once via a small Rust caller, or let the explicit background thread
# run with --cover-traffic.
cargo run --offline -p kostacon-node --features cover_traffic --bin kostacond -- `
    --datadir cover-node --listen 127.0.0.1:18084 --rpc 127.0.0.1:18085 `
    --cover-traffic --cover-traffic-interval 60
```

Runtime opt-in is required even when compiled. The self-transfer is 1 KST back
to the latest wallet address and requires mature spendable funds covering
`COVER_TRAFFIC_RESERVE + fee + 1 KST`; otherwise it skips. It is off by default
and no automatic thread starts with just the feature. Observe only aggregate
counters:

```powershell
curl.exe -s http://127.0.0.1:18085/metrics | Select-String "cover_traffic|finality|stem|fluff"
```

The feature is camouflage, not a guarantee; see threat model §4.5.

## 6. Tor transport (feature `tor`)

Install/run Tor or arti externally and expose a local SOCKS5 proxy (default
`127.0.0.1:9050`). The node does not embed a Tor client. For inbound `.onion`
reachability, configure a hidden service that forwards to the node's local
listen address, for example in `torrc`:

```text
HiddenServiceDir C:\tor\kostacon-hs
HiddenServicePort 18080 127.0.0.1:18080
```

Use the resulting `<56-char>.onion:18080` address as a seed; `.onion` hosts and
ports are validated. Outbound `.onion` peers go through SOCKS5 with ATYP=domain;
clearnet peers still use direct TCP. To keep a node from using clearnet P2P,
configure only `.onion` seeds and firewall its direct peer traffic as needed;
the node itself still binds a local TCP listener.

```powershell
$env:KOSTACON_TOR_PROXY = "127.0.0.1:9050"
cargo run --offline -p kostacon-node --features tor --bin kostacond -- `
    --datadir tor-node --listen 127.0.0.1:18086 --rpc 127.0.0.1:18087 `
    --transport tor --seed "<56-char-onion>.onion:18080"
```

The node does not currently provide an `--announce-onion` option; peer gossip
carries each node's listen address, so inbound onion announcement is an
operator/deployment limitation. Bootstrap via a configured onion seed is
supported and tested with a mock SOCKS5 proxy:

```powershell
cargo test --offline -p kostacon-net --features tor `
    tor_transport_bootstraps_and_connects_to_onion_seed_through_mock_socks5
```

Tor hides peer IPs from other peers but does not defeat a global passive Tor
observer, traffic correlation, malicious onion peers or local leaks; see
threat model §4.5.

## 7. TLS and mTLS RPC

Generate a development certificate/key with OpenSSL (subjectAltName must match
the host you dial, e.g. `localhost` or `127.0.0.1`):

```powershell
openssl req -x509 -newkey rsa:2048 -nodes -keyout rpc.key -out rpc.crt -days 365 `
  -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1"
```

Build and run with TLS (requires `--features tls`, cert and key together):

```powershell
$env:KOSTACOND_WALLET_PASSWORD = "tls-node-password"
$env:KOSTACOND_RPC_TOKEN = "tls-node-token"
cargo run --offline -p kostacon-node --features tls --bin kostacond -- `
    --datadir tls-node --listen 127.0.0.1:18088 --rpc 127.0.0.1:18089 `
    --tls-cert rpc.crt --tls-key rpc.key
```

Call HTTPS (curl trusts the provided CA; `--cacert` must match the SAN):

```powershell
curl.exe -s --cacert rpc.crt -X POST https://127.0.0.1:18089/ `
  -H "Authorization: Bearer tls-node-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"api_version":3,"method":"getblockcount","params":[]}'
```

Plain HTTP against that port fails. For admin mTLS, create a CA, a server
certificate and a client certificate signed by that CA, pass
`--tls-client-ca ca.pem --require-mtls-admin`, and supply the client certificate
in requests. The Rust helpers `call_https_with_token` /
`call_https_raw_with_token` accept `ca_cert_path` and an optional
`(client_cert, client_key)` pair; `kostacon-node` tests contain a complete
rcgen-based mTLS example (`tests/tls_integration.rs` and
`crates/kostacon-rpc/src/lib.rs` tests). Without `require_mtls_admin`, a client
CA only makes presented client certificates verifiable; admin methods rely on
bearer auth.

Rate limiting defaults to 100 req/s and burst 200 per IP; configure
`--rpc-rate-limit N --rpc-burst M`, or 0 to disable. Health/ready probes are
not rate-limited. Keep RPC on loopback unless TLS+token (+mTLS for admin) is
properly configured and firewalled.

## 8. Wallet export, seed disclosure and restore

```powershell
# Encrypted portable backup (Argon2id, independent backup password); protect it.
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"exportwallet","params":{"password":"backup-password"}}'

# Password-confirmed seed reveal; never log/share the response.
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":2,"method":"getseed","params":{"password":"node-a-password"}}'

# Import the backup into another node (node password still controls its file):
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":3,"method":"importwallet","params":{"backup":"<backup JSON string>","password":"backup-password"}}'

# Restore from the 24-word BIP39 phrase with a birth height (0 = full scan):
curl.exe -s -X POST http://127.0.0.1:18083/ -H "Authorization: Bearer node-b-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":4,"method":"restorewallet","params":{"mnemonic":"<24 words>","passphrase":"","start_height":0}}'
```

`getseed` on an encrypted wallet requires the node wallet password, not the
backup password. On a plaintext dev wallet it requires `"confirmation":
"SHOW_SEED"`. Restore replaces the embedded wallet; export any current wallet
first. Subaddresses are deterministic; after restore call `getnewaddress`
until the indices you need have been re-allocated (restore starts with only the
main address allocated). `getnewaddress` allocates index 0 for the first call
on a fresh wallet, then `ksub1` subaddresses (0,1), (0,2), ...

For a full scan choose `start_height = 0`; a later start height skips older
blocks and misses outputs before it. The restored `restore_height` is persisted
and used by subsequent scans.

## 9. SPV client

SPV is a library plus a runnable example (it is not a daemon flag). It stores
headers only, fetches one transaction+Merkle proof, and scans with view keys.
The example currently uses the SHA-256 PoW engine and embedded v3 genesis; the
SPV library accepts any `Arc<dyn ConsensusEngine>`.

1. Get a confirmed txid from the full node:

```powershell
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getblock","params":[1,1]}'
```

2. Sync headers and optionally view-scan that tx with the owner's phrase (the
   first N deterministic addresses are allocated in memory only):

```powershell
cargo run --offline -p kostacon-spv --example spv_sync -- `
    --peer 127.0.0.1:18080 --txid <64-hex-txid> `
    --mnemonic "word1 word2 ... word24" --addresses 20
```

The example prints `headers accepted=...`, `inclusion proof verified:
height=...`, and `recognized_outputs=[...]`. Without `--mnemonic` it verifies
the proof but prints no owned outputs; without `--txid` it performs header sync
only. The SPV data path is plain TCP; use a local Tor proxy/other network
wrapper outside the client if you need to hide the peer address. Limitations
(no CLSAG/UTXO checks, no fork following, txid requests visible to the peer) are
listed in `docs/THREAT_MODEL.md` §4.12 and `docs/SPEC.md` §10.

## 10. Finality halt: detection and recovery runbook

A reorg deeper than `FINALITY_DEPTH = 12` does not switch the active chain. It
persists a halt record, stops accepting blocks/transactions and stops mining.
The halt survives process restart. **Do not blindly call reset.**

Detection:

```powershell
curl.exe -s -i http://127.0.0.1:18081/health
curl.exe -s -H "Authorization: Bearer node-a-rpc-token" http://127.0.0.1:18081/ready
curl.exe -s -H "Authorization: Bearer node-a-rpc-token" http://127.0.0.1:18081/metrics | Select-String "finality_halt"
curl.exe -s -X POST http://127.0.0.1:18081/ -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
  -d '{"jsonrpc":"2.0","id":1,"method":"getfinalityhalt","params":[]}'
```

The record contains the reason, the candidate block hash/height (if known), and
`detected_at` (Unix seconds). The reason names the old active tip and candidate
tip. `/health` is HTTP 503 with `status: "halted"` and `finality_halt`;
`/metrics` has `kostacon_finality_halted 1`.

Procedure:

1. **Stop mining and do not send transactions** from this node. Do not delete
   the datadir or SQLite halt row. Copy the datadir/SQLite files for
   investigation.
2. **Identify the safe branch independently.** Compare the old active tip hash
   (from `getbestblockhash`/the halt record/log) and candidate tip hash/height
   against independent nodes, trusted operators, and (for a testnet) the
   expected chain. A longer chain is not automatically honest; majority work
   can reorganize within/attack the finality window. If you cannot establish
   which branch is canonical, keep the node halted and investigate rather
   than resetting.
3. **If the current active chain is the branch you trust** (the common case:
   the attempted deep fork was an attack), clear the halt with the exact
   confirmation phrase using an authorized admin call:

   ```powershell
   curl.exe -s -X POST http://127.0.0.1:18081/ -H "Authorization: Bearer node-a-rpc-token" -H "Content-Type: application/json" `
     -d '{"jsonrpc":"2.0","id":1,"method":"resetfinalityhalt","params":{"confirm":"RESET_FINALITY_HALT"}}'
   ```

   This is in `ADMIN_METHODS`; with `--require-mtls-admin` it additionally needs
   the client certificate. A wrong/missing phrase (for example `"RESET"`) is
   rejected and leaves the halt in place. The node stays on its current active
   chain. Refused blocks are not automatically re-requested; reconnect/sync
   against trusted peers, confirm the chain, then resume mining/transactions.
   The reset persists across restart.
4. **If the competing branch is the one you trust**, do not reset and keep
   mining on the old branch. Treat the active datadir as unsafe for automatic
   recovery. Safest: stop the node, preserve it for forensics, start a fresh
   datadir with verified v0.3.0 genesis, and sync from trusted peers /
   independently verified chain data. A manual chain replacement is an
   operator incident procedure, not an RPC.
5. Document the incident: halt record, old/candidate tips, decisions, reset
   time, peer sources, and hash evidence. After recovery run
   `getdiagnostics`/`check_integrity` and privacy/version smoke checks.

What is persisted: the active chain and all known blocks (including side
branches that were validated and archived), outputs, key images, mempool is
in-memory only, and the finality halt row/meta. The active chain is never
replaced by the halting branch. `resetfinalityhalt` clears only the halt; it
does not select a branch, roll back archived side blocks, or replay refused
blocks.

## 11. Suggested test scenarios and expected outcomes

| Scenario | Steps | Expected |
|----------|-------|----------|
| Version isolation | Start v0.2.0 node and v0.3.0 node / send API v2 header | Handshake/RPC version rejection with explicit text |
| Default wallet encryption | Start without password, then with password, restart without/with wrong password | Startup errors; encrypted file lacks plaintext seed; correct password opens |
| Subaddress privacy | Pay `ksub1`, inspect `getblock`/`getrawtransaction` | No plaintext recipient/amount; wallet sees owned output at index 1 |
| Double spend | Submit two txs spending same output | Memos reject second key image; no block includes both |
| Decoy exclusions | Build tx with ring >=8 and inspect rings | Every ring member age >=10, unique, exactly one real input, no ring contains another real input as decoy |
| Dandelion | 5-node line, deterministic p=0/stem=2, submit at A | B/C see stem, D fluffs at limit, E only fluff; A does not receive its own stem |
| Epoch rotation | Run unit tests or set short `--epoch-blocks` and mine | `epoch_rotations` increases, stem order redraws, no source/txid logged |
| PoUW | Two `--features pouw --consensus pouw` nodes, mine on A | B syncs, `engine_pouw=true`, PoUW roots nonzero, target valid |
| PoUW at the wrong engine | PoW node receives PoUW block or vice versa | Explicit rejection, no chain switch |
| Tor mock | `cargo test -p kostacon-net --features tor` | Two real networks connect through mock SOCKS5 with `.onion` request |
| TLS/mTLS | TLS listener with token, admin mTLS | HTTPS works, plain HTTP fails, admin without client cert denied, with cert allowed |
| Rate limit | Set low rpm/burst, burst RPC/metrics | 429 with Retry-After; `/health` and `/ready` bypass |
| Finality halt | Deep fork >12, restart | 503/ready false/metric 1, imports refused; wrong reset rejected; correct phrase clears and persists |
| SPV | Run example against node with confirmed txid | Headers sync, proof valid, owned outputs recognized; tampered proof fails |
| Migration | On a copy of a v2 DB run `--migrate-storage` | Archives tables, fresh v3 empty chain, metadata preserved; resync from v3 genesis |
| Failure modes | Request unavailable feature (pouw/tor/tls/cover) | Explicit startup error, never silent fallback |

## 12. Teardown and cleanup

Stop nodes with Ctrl-C, remove only test datadirs and generated secrets/keys.
Before deleting, export or back up any test wallet phrase worth keeping. Do
not reuse test tokens/passwords. `Remove-Item Env:KOSTACOND_WALLET_PASSWORD`,
`Remove-Item Env:KOSTACOND_RPC_TOKEN`, and `Remove-Item Env:KOSTACON_TOR_PROXY`
when finished. This release is unaudited test software; do not point these
commands at real-value keys or a production RPC endpoint.
