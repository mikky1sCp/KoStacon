# KoStacon website (`get.kostacon.org`)

Static, dependency-free landing page and testnet status page for KoStacon v0.8.0.
It is published to GitHub Pages from the `website/` directory by
[`.github/workflows/pages.yml`](../.github/workflows/pages.yml), which also copies
the root `install.sh` and `install.ps1` next to the site. No build step, CDN,
analytics or external font is used.

## Preview locally

```sh
python3 -m http.server 8080 --directory website
# open http://127.0.0.1:8080/
```

Node is only needed for the optional logic tests (18 assertions):

```sh
node website/tests/status_logic.test.js
python3 website/check_links.py
```

## Pages

| File | Purpose |
|------|---------|
| `index.html` | What KoStacon is, download buttons, 5-minute quick start, network facts, support links |
| `status.html` | Operator-published testnet snapshot (height, peers, health) with explicit not-configured/unavailable states |
| `404.html` | Static not-found page |
| `assets/config.js` | The only place for deployment-specific values |
| `assets/app.js` | Shared landing/config/link hardening, no network requests |
| `assets/status.js` | Status snapshot validation, timeout, freshness and rendering |
| `check_links.py` | Offline link/asset/anchor checker (never fetches external URLs) |
| `tests/status_logic.test.js` | Node tests for payload validation and freshness logic |

## Configuration (`assets/config.js`)

`window.KOSTACON_CONFIG` has honest empty defaults because no production
infrastructure is provisioned by this repository:

- `repoUrl` / `releasesUrl`: GitHub repository and Releases page. Each platform
  button falls back to `releasesUrl`; set `downloads.windows`, `downloads.macos`,
  `downloads.linux` to concrete `https://...` asset URLs after a release is
  actually published. Only absolute http(s) URLs are accepted.
- `explorerUrl`: a public read-only KoStacon testnet explorer. When empty the UI
  says the explorer is not configured; it never invents a live link.
- `discussionsUrl`: optional support channel. When empty the UI links to GitHub
  Issues and states that Discussions is not enabled.
- `statusEndpoint`: URL returning the status JSON described below. It may be
  same-origin (`/status.json`) or cross-origin https. Empty means the status page
  shows "Monitoring endpoint not configured".
- `statusTimeoutMs`, `statusStaleAfterMs`, `statusRefreshMs`: fetch timeout,
  stale threshold and auto-refresh interval, clamped to safe ranges.

## Status JSON contract (schema 1)

```json
{
  "schema": 1,
  "network": "testnet",
  "version": "0.8.0",
  "chain_height": 12345,
  "peer_count": 3,
  "synced": true,
  "health": "ok",
  "updated_at": "2027-01-02T03:59:00Z"
}
```

- `chain_height`, `peer_count`: non-negative safe integers (required).
- `synced`: boolean (required).
- `health`: `ok`, `degraded` or `down` (required, case-insensitive).
- `updated_at`: ISO 8601 date-time with timezone (required).
- `schema`, `network`, `version`: optional for compatibility; when present they
  must be `1`, `testnet` and a non-empty printable string of at most 64 chars.
  Unknown fields are ignored. Responses are capped at 65,536 characters,
  credentials in URLs are rejected, and cross-origin endpoints must send CORS
  headers for `get.kostacon.org`.

The snapshot must come from a real operator/monitoring service. Nothing in this
repository fabricates chain height, peer count or uptime.

## Deployment notes

- `CNAME` is set to `get.kostacon.org`; the custom domain only resolves after
  its DNS records are configured and GitHub Pages is enabled for this repository.
- GitHub Pages cannot rewrite `/` to `/install.sh` server-side. The literal
  command `curl -fsSL https://get.kostacon.org | sh` therefore needs a
  one-line edge redirect (for example a Cloudflare Worker or reverse proxy)
  from `/` to `/install.sh` for `curl`/shell user agents. Without that edge
  rule use `https://get.kostacon.org/install.sh` or the raw GitHub URL in README.
- Cross-origin status endpoints must allow the site origin in
  `Access-Control-Allow-Origin`; the page sends no credentials and never uses
  `innerHTML` with fetched data.
- The pages intentionally contain no installer binaries and no secrets.

## What was verified

- `python3 website/check_links.py` - 0 issues.
- `node website/tests/status_logic.test.js` - 18/18 tests pass (run directly
  with `node`; `node --test` spawns a child process that is blocked in some
  sandboxes, hence the direct invocation).
- Browser rendering was not visually verified in a real browser from this
  environment; HTML/JS syntax and offline logic are checked.
