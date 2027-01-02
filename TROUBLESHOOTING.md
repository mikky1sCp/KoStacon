# KoStacon v0.8.0 - Troubleshooting

KoStacon is **UNAUDITED TESTNET ONLY** software; coins have no value. Run
`kostacon-doctor` first - it checks installation, tools, version, node
connectivity, chain state and updates, and prints recommendations. For
machine-readable output and support reports use `kostacon-doctor --json`.
Never paste seed phrases, passwords, private keys or node tokens into an issue.

## Installer problems

### "signature verification failed" / "SHA256SUMS.minisig could not be downloaded"

- The release must contain both `SHA256SUMS` and `SHA256SUMS.minisig`; the
  installer refuses to install if either is missing. Do not disable this check.
- Check your network/proxy did not modify the download or block GitHub
  releases. Delete temporary files and retry from a trusted connection.
- On Linux/macOS ensure `curl` or `wget`, `tar` and a SHA-256 tool (`sha256sum`,
  `shasum` or `openssl`) exist. On Windows PowerShell 5.1+ is required.
- If you set `KOSTACON_RELEASE_PUBLIC_KEY`, the installer prints a warning;
  unset it unless you are deliberately testing or rotating keys.
- Verify manually with [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).

### "pinned minisign bootstrap archive checksum mismatch"

The installer tried to download the official minisign verifier because
`minisign` was not installed, and the downloaded file did not match the pinned
SHA-256. This usually means a proxy or network filter modified the download.
Retry on a clean connection, or install `minisign` from your OS package manager
(`apt install minisign`, `brew install minisign`, `winget install minisign`,
`scoop install minisign`) and rerun.

### "minisign signature verification failed for SHA256SUMS"

The signature does not match the pinned release key or the checksum file was
modified. Do not bypass it. Ensure you are using the official installer/release
assets (`keys/release-key.pub` key id `1B0AB5CC79516745`) and retry. If it
persists, report it as a security issue if you suspect tampering.

### "required command '...' was not found"

Install the missing basic tool (`tar`, `curl`/`wget`, `sha256sum`/`shasum`/
`openssl`, `unzip` on macOS if `tar` cannot read the zip) and rerun. Windows
PowerShell uses built-in `Expand-Archive`/`Get-FileHash` and downloads the
pinned minisign verifier with `Invoke-WebRequest`.

### `kostacon: command not found` / `kostacon-devnet` not recognized

Open a new terminal after installation. Linux/macOS default bin dir is
`~/.local/bin`:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

Add that line to `~/.bashrc`, `~/.zshrc` or `~/.profile` if needed, or reinstall
with `--bin-dir <dir> --no-modify-path`. Windows uses
`%LOCALAPPDATA%\KoStacon\bin` on the user `PATH`; sign out/in or open a new
PowerShell window. `kostacon-doctor --install-dir <dir>` checks a custom
location.

### Installer re-run or partial install

Re-run the official installer; it is idempotent and replaces binaries only
after verifying the signed checksums. Use `--dry-run` to see detected
target/version/URLs without downloading. `--component node`, `wallet`, `cli` or
`all` installs a subset; components share the `kostacon` launcher.

### Windows SmartScreen / macOS Gatekeeper warnings

Release MSI/DMG artifacts are Authenticode/notarized only when release signing
credentials exist. Otherwise:

- Windows: verify the archive/checksum and signature first. If you trust the
  verified file, choose **More info -> Run anyway**, or use the signed installer
  scripts (`install.ps1`/`install.bat`) which require no admin rights. Do not
  disable SmartScreen globally.
- macOS: after verifying the DMG/archive, right-click the app and choose
  **Open**, or System Settings -> Privacy & Security -> **Open Anyway**. Do not
  disable Gatekeeper or remove quarantine globally. The CLI install via
  `install.sh` avoids app-bundle approval.

## Network, node and devnet

### GUI says the node is unreachable

1. Run `kostacon-doctor`.
2. Start the local devnet with `kostacon-devnet up`, or start `kostacond` with
   matching `--rpc` (default wallet expects `http://127.0.0.1:18081`).
3. In the GUI open **Settings -> Node** and use **Test connection**; save a
   reachable URL, or launch `kostacon --node http://127.0.0.1:18081`.
4. If the node requires a bearer token, set `KOSTACON_RPC_TOKEN` in the
   environment for the wallet process; do not put credentials in the node URL.
5. For HTTPS RPC, provide the CA certificate with `--rpc-ca`/`--rpc-ca` on CLI
   and configure the GUI process accordingly.

### `kostacon-devnet up` fails

- Check whether ports `18080`/`18081` are already in use; stop the other node
  or `kostacon-devnet down` and retry.
- Ensure the data directory is writable and you are not inside a restricted
  sandbox. Run with `--help` for custom data directory/ports.
- Inspect logs printed by the command or `kostacon-devnet status`; include the
  sanitized error in a bug report.

### Faucet rejected / "cooldown" or "rate limit"

The local devnet faucet limits requests per address and globally per hour, and
is testnet-only. Wait for the cooldown or use a fresh devnet wallet/address.
`kostacon-devnet faucet <address>` shows the reason. Never send real funds.

### "insufficient funds"

Claim test coins from the GUI **Claim test KST** button or
`kostacon-devnet faucet <your-address>`, or reduce the send amount/fee. Check
that the wallet is synced and the coins are confirmed in History.

### Public testnet seeds unreachable

The compiled-in hostnames (`seed1/2/3.testnet.kostacon.org:18080`,
`seed.testnet.kostacon.org:18080`) are reserved defaults, not verified live
services. Use the local Docker rehearsal
(`docker compose -f docker-compose.testnet.yml up -d`) or your own node, and
override seeds with `KOSTACON_TESTNET_SEEDS` if you operate your own.

## Wallet and GUI

### Password rejected, locked session or auto-lock

Passwords are case-sensitive. Auto-lock locks the session after the configured
idle time (default 300s; `0` disables it in Settings/CLI). Unlock again with
your password. If you forgot the password there is no recovery; restore from
your written seed phrase or encrypted backup.

### Seed phrase invalid on restore

Use the 12-24 BIP39 words in order, separated by spaces, lowercase is fine.
Check for typos, extra spaces or missing words. Restore from a `.kbackup`
envelope requires its separate backup passphrase.

### GUI stuck on loading / browser page blank

Check the terminal where `kostacon` is running for the printed loopback URL and
token; open it in a current browser. A stale browser tab after restarting the
GUI uses an old token: reload the current printed URL. Try `--no-open` and copy
the URL manually. Ensure no other process occupies the GUI port.

### UI tiny or huge on a 4K/HiDPI display

Open **Settings -> Interface scale** and choose 125%, 150% or 200%. Use
**Reset UI preferences** to return to 100%. Theme and language are also in
Settings (English/Русский).

### Seed reveal / export does nothing or errors

Seed reveal requires re-entering the wallet password and typing `SHOW SEED`.
For backup envelopes the confirmation is `BACKUP`. On CLI, `--confirm "SHOW
SEED"` must match exactly. This gate is intentional; errors explain what to do.

## Updates

### "Update checks are disabled by KOSTACON_NO_AUTO_UPDATE=1"

Unset `KOSTACON_NO_AUTO_UPDATE` for this command, avoid `--no-auto-update`, or
enable **Allow automatic updates** in GUI Settings for scheduled
`kostacon update auto`. Manual commands are still blocked while the environment
variable is `1`; remove it when you want to update manually.

### "Automatic updates are disabled in the GUI settings"

`auto_update` is false in `<wallet home>/settings.json`. Re-enable it in the
GUI, or run `kostacon update check` / `kostacon update apply --yes` manually.

### Update manifest verification fails / protocol mismatch

Manifest signatures are checked with the pinned release key. A corrupt or
tampered manifest fails closed. If the manifest targets a different protocol
version, in-place update is intentionally refused: follow the release's manual
migration notes instead. Package-managed installs (deb/rpm/Homebrew/AppImage)
should update through the package manager; their wrappers disable self-update.

### Update failed and files were rolled back

The updater keeps `.bak` files and rolls back all replaced binaries if any
staged binary fails its `--version` health check. Keep the error output
(staging path may be retained) and verify your install with
`kostacon-doctor`. Re-run the official installer if the install directory is
inconsistent.

## Diagnostic reports

```sh
kostacon --version
kostacon-doctor
kostacon-doctor --json > doctor.json
```

Redact paths/usernames if desired, and never include seeds, passwords, private
keys or RPC tokens. Report bugs via
[GitHub Issues](https://github.com/mikky1sCp/KoStacon/issues); report security
issues privately per [SECURITY.md](SECURITY.md). See also [FAQ.md](FAQ.md) and
[docs/TESTNET.md](docs/TESTNET.md).
