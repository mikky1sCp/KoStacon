# KoStacon v0.7.0 — Testnet Guide and Operator Runbook

> **TESTNET ONLY — UNAUDITED.** Coins have no real value. v0.7.0 has no mainnet
> preset (`--network mainnet` is rejected) and no external audit. Public
> hostnames below are compiled-in **reserved defaults**; a public deployment
> must provision DNS, seed hosts and TLS and verify them with
> `kostacon-testnet-health`. Do not expose node RPC publicly.

## 1. What v0.7.0 provides

v0.7.0 adds the testnet infrastructure needed for a public test network while
keeping the frozen protocol formats (transaction/block v3, P2P v3, RPC API v4,
storage schema v4):

* **One-line bootstrap**: `kostacond --network testnet` sets a separate
  default datadir (`kostacond-testnet-data`) and supplies built-in seed/DNS-seed
  peers, so no `--seed` is required.
* **Built-in bootstrap defaults** (compiled into `kostacon-testnet`):
  * static seeds: `seed1.testnet.kostacon.org:18080`,
    `seed2.testnet.kostacon.org:18080`,
    `seed3.testnet.kostacon.org:18080`;
  * DNS seed: `seed.testnet.kostacon.org:18080`;
  * operator override: `KOSTACON_TESTNET_SEEDS` (comma/semicolon/whitespace
    separated `host:port` list, replacing the built-in list).
* **Faucet** (`kostacon-faucet`): separately deployed HTTP service that asks a
  **privately reachable** node wallet to `sendtoaddress`, persists per-address
  cooldown and hourly global cap state, and never holds keys or exposes the
  node RPC token.
* **Explorer** (`kostacon-explorer`): read-only public explorer that calls only
  chain-public RPCs and allowlists response fields. It deliberately avoids
  wallet/balance RPCs; address balances are unsupported.
* **Seed health probe** (`kostacon-testnet-health`): checks one or more node
  `/health` endpoints and exits 0 only when every target is healthy.
* **Docker rehearsal** (`docker-compose.testnet.yml`,
  `docker/Dockerfile.testnet`): three node seeds plus faucet and explorer on
  one host using separate published loopback ports.

**Deployment reality:** these names and endpoints are reserved software
defaults. Whether `seed*.testnet.kostacon.org`,
`faucet.testnet.kostacon.org` or `explorer.testnet.kostacon.org` resolve and
serve traffic is an operational property and is **not verified by the test
suite**. Treat the public testnet as not guaranteed live until an operator
deploys it and health checks pass. The local Docker rehearsal is the
reproducible reference deployment.

## 2. One-line node on the testnet preset

```sh
# Wallet password is required for the encrypted node wallet.
KOSTACOND_WALLET_PASSWORD='choose-a-strong-test-password' \
  kostacond --network testnet
```

This starts P2P on `127.0.0.1:18080` and RPC on `127.0.0.1:18081`, with the
default datadir `kostacond-testnet-data` and the built-in seed list. Use
explicit flags to bind publicly on a seed host:

```sh
KOSTACOND_WALLET_PASSWORD='...' \
  kostacond --network testnet \
    --datadir /var/lib/kostacon-testnet \
    --listen 0.0.0.0:18080 \
    --rpc 127.0.0.1:18081
```

To use a custom deployment list (for example a LAN rehearsal), set
`KOSTACON_TESTNET_SEEDS=node-a:18080,node-b:18080` or pass repeated `--seed`
flags. Explicit `--seed`/config `seeds` values win over the preset; an empty
`KOSTACON_TESTNET_SEEDS` falls back to the built-in list. If you provide
`--datadir` explicitly, the default testnet datadir is not forced.

Config file keys are documented in `kostacond --help` and
[SPEC.md](SPEC.md). Secrets (`KOSTACOND_WALLET_PASSWORD` or explicit
`--no-encryption`, `KOSTACOND_RPC_TOKEN`) are never read from the config file.
`kostacond --network mainnet` fails with an explicit "testnet-only" error.
Keep RPC loopback/private unless you deliberately configure TLS, token and
mTLS admin gating.

## 3. Local three-seed Docker rehearsal

```sh
docker compose -f docker-compose.testnet.yml up -d --build
```

The compose file builds `kostacon/kostacon-testnet:0.7.0` and starts:

| Service | Internal endpoints | Host loopback mapping | Notes |
|---|---|---|---|
| `node-a` | P2P 18080, RPC 18081 | P2P `127.0.0.1:28080`, RPC `127.0.0.1:28181` | Funded faucet node; holds test wallet |
| `node-b` | P2P 18080, RPC 18081 | P2P `127.0.0.1:28082`, RPC `127.0.0.1:28182` | Seed peer |
| `node-c` | P2P 18080, RPC 18081 | P2P `127.0.0.1:28084`, RPC `127.0.0.1:28184` | Seed peer |
| `faucet` | HTTP 18082 | `127.0.0.1:28183` | `kostacon-faucet --rpc http://node-a:18081 --bootstrap-blocks 30` |
| `explorer` | HTTP 18083 | `127.0.0.1:28185` | `kostacon-explorer --rpc http://node-a:18081` |

Check services:

```sh
curl http://127.0.0.1:28183/        # faucet page (testnet warning)
curl http://127.0.0.1:28183/status  # faucet config/rate-limit state
curl http://127.0.0.1:28185/        # explorer page
curl http://127.0.0.1:28185/api/status
curl http://127.0.0.1:28185/health

kostacon-testnet-health \
  --target a=http://127.0.0.1:28181 \
  --target b=http://127.0.0.1:28182 \
  --target c=http://127.0.0.1:28184
kostacon-testnet-health --json --target explorer=http://127.0.0.1:28185
```

Request test coins (JSON body; amount is fixed by service configuration):

```sh
curl -fsS -X POST http://127.0.0.1:28183/faucet \
  -H 'content-type: application/json' \
  -d '{"address":"kst1..."}'
```

The faucet's default is 10 KST (`1000000000` atomic; 1 KST = 100000000
atomic), 3600 s per-address cooldown and 60 grants/hour global cap. It returns
HTTP 429 with `Retry-After` when limited, and fails closed on corrupt state or
backend errors. The state is persisted (default `~/.kostacon/faucet-state.json`
or `KOSTACON_FAUCET_STATE`, override with `--state-file`). `--bootstrap-blocks`
is **startup-only mining for local rehearsal**: it mines spendable coins to
node-a's wallet on every faucet start that passes the flag. Keep it `0` for a
retained deployment and fund the faucet wallet separately.

Stop and remove rehearsal data:

```sh
docker compose -f docker-compose.testnet.yml down -v
```

The compose credentials are throwaway local values (`rehearsal-node-*-password-2026`
and the image's default `change-me-local-node-testnet`); never reuse them
publicly. RPC is not published on a public interface in the rehearsal profile.

## 4. Public deployment checklist

1. **Hosts and DNS**: provision at least three seed hosts and create
   `seed1/2/3.testnet.kostacon.org` plus the DNS seed
   `seed.testnet.kostacon.org`. Publish P2P on TCP 18080. Do not publish node
   RPC; keep it on a private network/loopback.
2. **Node startup**: run `kostacond --network testnet` with an explicit datadir,
   a strong unique `KOSTACOND_WALLET_PASSWORD`, `--listen 0.0.0.0:18080`,
   `--rpc 127.0.0.1:18081` (or a private address), and a funded wallet only on
   the faucet node. Set `KOSTACON_TESTNET_SEEDS` if using a custom peer list.
3. **Faucet**: deploy `kostacon-faucet` behind a TLS-terminating reverse proxy.
   Point `--rpc` at a **private** node RPC, set `KOSTACOND_RPC_TOKEN` if the
   node requires it, keep `--bootstrap-blocks 0`, choose amount/cooldown/global
   cap, and keep the state file on persistent storage. Never expose the node
   RPC or token.
4. **Explorer**: deploy `kostacon-explorer` behind TLS. It needs only
   chain-public RPC access (`getblockcount`, `getbestblockhash`, `getblock`,
   `getrawtransaction`, `getpeers`, `getmempoolinfo`, `gethealth`) and never
   requests wallet balance data. Address balances are intentionally
   unsupported.
5. **Monitoring**: run `kostacon-testnet-health` from a monitoring host
   against each node's `/health` (private/loopback or tunneled) and alert on
   non-zero exit. It checks HTTP health plus reported height, peer count,
   protocol and optional halted state.
6. **TLS**: node RPC TLS is optional (feature `tls`); public HTTP services
   should be terminated by a hardened reverse proxy. Enable `--tls-*`,
   `KOSTACOND_RPC_TOKEN` and `--require-mtls-admin` as appropriate for any RPC
   exposure you accept; admin/wallet-read methods require mTLS when enabled.
7. **Publication truth**: update README/docs only after endpoints are actually
   deployed and verified. Until then keep the statement that the hostnames are
   reserved defaults/not verified live.

## 5. Faucet and explorer trust boundaries

* The faucet is not a wallet and holds no keys. It calls a node with an
  embedded wallet via private JSON-RPC, validates the destination with
  `validateaddress`, and persists rate-limit reservations **before** sending
  so a crash does not grant unlimited coins. A failed send rolls back the
  reservation; a mining failure keeps the grant (coins may be pending) and
  reports a warning.
* Request bodies and addresses are not logged. Public errors avoid internal
  paths, tokens and backend details.
* The explorer is read-only (`POST` is rejected), performs strict selector/txid
  validation before backend calls, and rebuilds public responses from an
  allowlist so accidental owner/wallet fields cannot pass through. It does
  not support address balances (they are not public on a RingCT-style chain).
* Do not point the faucet at a node RPC that is reachable from untrusted
  clients; anyone who can call `sendtoaddress`/`generateblocks` can drain the
  test wallet.

## 6. Health probe

```sh
kostacon-testnet-health --target seed1=http://127.0.0.1:18081 \
  --target faucet=http://127.0.0.1:18082 --target explorer=http://127.0.0.1:18083
```

`--target NAME=URL` is repeatable; `--timeout-ms` is 1..=60000 (default 3000);
`--json` prints a JSON array. The probe calls `<URL>/health` (it expects plain
HTTP or a local TLS terminator; HTTPS behind a reverse proxy should be probed
through a local/tunneled endpoint or the proxy's own health check). Exit code:
`0` all healthy, `1` at least one unhealthy, `2` usage error. A node reporting
`halted = true` is unhealthy even if HTTP returns 200.

## 7. Node/RPC operation and recovery

* **RPC**: default `127.0.0.1:18081`; API v4 accepts v3 requests. `GET /health`
  is unauthenticated; `POST /` and `GET /metrics`/`/ready` require the bearer
  token when configured. Full method reference: [RPC.md](RPC.md).
* **Finality halt**: a deep reorg beyond the finality window or conflicting
  finality state triggers a persistent halt. Investigate first: check the
  node's halt record/logs, compare the active chain against independent nodes,
  and back up the datadir. Only after deciding which chain to continue, call
  `resetfinalityhalt` with the exact confirmation phrase
  `RESET_FINALITY_HALT` (see the RPC reference and code constant
  `FINALITY_HALT_RESET_PHRASE`). The node stays on its current active chain
  after reset; verify chain state before accepting funds or mining.
* **Backups**: stop the node or use SQLite-consistent backup; include
  `chain.sqlite`, `-wal`/`-shm` and the wallet file. Never copy only the main
  database while writes are in flight.
* **Upgrades**: v0.7.x does not change schema v4. For v0.5→v0.6 schema v3→v4
  migration, follow [MIGRATION.md](MIGRATION.md) and back up first.

## 8. Testnet limitations

* Testnet coins have no monetary value. There is no token, smart contract,
  governance, exchange integration or mainnet mode.
* No external audit or machine-checked proof is claimed; see
  [AUDIT_REPORT.md](AUDIT_REPORT.md) and
  [FORMAL_VERIFICATION.md](FORMAL_VERIFICATION.md).
* Public seed/faucet/explorer hostnames are reserved defaults, not verified
  live services; the local Docker rehearsal is the tested reference.
* Rehearsal and public nodes are still `v0.7.0` unaudited software. Use them
  for testing only and report issues via [BUG_BOUNTY.md](BUG_BOUNTY.md).
