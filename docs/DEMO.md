# Screenshots and demo assets (v0.5.0)

All assets in this directory are generated **offline from the real v0.5.0
binaries**, using throw-away testnet data in an OS temporary directory. No real
seed phrase, password or funds are used. The demo password in the scripts is
public and only protects temporary test wallets.

## GUI screenshots

`docs/screenshots/gui-*.png` are real captures of the embedded SPA served by
`kostacon-wallet-gui` on `127.0.0.1`, driven through a headless Chromium/Edge
DevTools session. The script:

1. builds and starts the real `kostacond` on a free loopback RPC port with a
   disposable data directory;
2. starts the real `kostacon-wallet-gui` with a disposable wallet directory,
   `--port 0` and `--no-open`;
3. reads the session token from the served bootstrap meta tag (the token never
   appears in the URL);
4. captures the first-run onboarding welcome and create form;
5. creates a wallet through the GUI API, funds it by mining 20 testnet blocks
   to its address through the real node, and syncs;
6. creates a subaddress and a contact, then captures Dashboard, Receive (QR),
   Send, History and Contacts;
7. switches the persisted settings to Russian + light theme via the API,
   reloads, and captures Settings;
8. removes its temporary data directory and terminates the processes.

### Reproduce

```powershell
# Build the two binaries used by the capture script (debug build is enough).
cargo build --offline --locked -p kostacon-node --bin kostacond
cargo build --offline --locked -p kostacon-wallet-gui

# Node.js >= 22 and Edge/Chrome are required. Pillow is only needed for TUI GIF.
node scripts/gui_screenshots.mjs --out docs/screenshots
```

Options: `--browser <path>` (auto-detects Edge/Chrome), `--width <px>`
(default 1440), `--height <px>` (default 960), `--keep-open` (leave the demo
running; useful for manual inspection, press Ctrl+C to stop), `--out <dir>`.
If a browser is not installed the script fails with a clear message; the
committed PNGs can still be used for documentation.

Captured screens:

| File | Contents |
|------|----------|
| `gui-onboarding.png` | First-run welcome: create wallet / restore seed / import backup, testnet and local-only notices |
| `gui-onboarding-create.png` | Create form with name, masked password/confirmation, strength meter and hints |
| `gui-dashboard.png` | Balance buckets, chain height, recent coinbase transactions, quick actions, sidebar |
| `gui-receive.png` | Current subaddress, payment URI and locally generated QR canvas |
| `gui-send.png` | Send form with recipient/amount/fee, available balance, URI apply and contact picker |
| `gui-history.png` | History table with filters, statuses and export actions |
| `gui-contacts.png` | Address book with the contact added through the API |
| `gui-settings-light-ru.png` | Settings in Russian and light theme, including backup/seed/password controls |

The GUI deliberately shows a persistent **TESTNET ONLY** banner. The screenshots
reflect the actual local-web-GUI design (see [README.md](../README.md) and
`crates/kostacon-wallet-gui/README.md`), not an egui/tauri mock-up.

## TUI demo GIF

`docs/demo/tui-demo.gif` and `docs/demo/tui-dashboard.png` are built from frames
rendered by the real headless TUI state machine (`App::render`), not from a
hand-drawn mock-up or an external screen recorder. The example uses a temporary
wallet and the deterministic `MemoryChain` funded fixture:

1. Dashboard (synced balance, chain height, recent transactions);
2. Receive (address, payment URI, ANSI half-block QR);
3. Send form → review → typed `SEND` confirmation → receipt;
4. mining the pending transaction + resync → updated dashboard and history;
5. coinbase-filtered history, contacts, Russian/light-theme Settings and Help;
6. a key event (`1`) returns from Help to Dashboard, proving the demo uses the
   same state machine as the interactive TUI.

### Reproduce

```powershell
# 1) Real TUI frames (ANSI + plain text) from the wallet-core test chain.
cargo run --offline --locked -p kostacon-wallet-tui --example demo_frames -- target/tui-demo-frames

# 2) Convert frames to a terminal-style GIF and poster with Pillow.
python scripts/tui_frames_to_gif.py target/tui-demo-frames `
    --out docs/demo/tui-demo.gif --poster docs/demo/tui-dashboard.png
```

`scripts/tui_frames_to_gif.py` parses the SGR subset emitted by the TUI, draws
it with a monospace system font (Consolas on Windows; DejaVu Sans Mono / Menlo
fallbacks on Linux/macOS; pass `--font` to override), and writes a looping GIF.
It also draws `▀▄█` geometrically so QR modules stay crisp. Pillow is a
development-only tool for asset generation and is not a wallet dependency.

Frames are generated with a 150×48 cell target so the 132-character main
address, 197-character subaddress and the QR fit. In a smaller terminal the TUI
wraps addresses and instructs you to enlarge the window or toggle the ASCII QR
rather than cropping the code silently.

## Reproducibility notes

* Both generators use only loopback sockets and local files; they do not upload
  images or contact external services.
* The GUI capture is a development tool, not part of the wallet runtime. Do not
  reuse its demo password or temporary data for anything other than testnet
  demonstration.
* Clear browser profiles/temp directories created by the scripts as usual. The
  scripts remove their own OS temp directories on exit.
* If you regenerate assets, commit the resulting images under `docs/` so the
  README renders without running any browser.
