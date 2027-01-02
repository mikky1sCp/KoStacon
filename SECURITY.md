# KoStacon Security Guide (v0.8.0)

> **UNAUDITED TESTNET ONLY; NOT FOR REAL FUNDS.** No external audit has been
> commissioned or completed for v0.8.0 (`audit: unaudited`), and no
> machine-checked proof is claimed. v0.8.0 is the Distribution & Onboarding
> Release; it keeps the v0.7.0 frozen protocol and adds signing, updates,
> packaging and onboarding. **A separate independent audit is required before
> any mainnet consideration.** Testnet coins have no value.

Release identity: software/package `0.8.0`; protocol identity `0.7.0`;
transaction/block v3; P2P protocol 3; RPC API v4 (v3 accepted); storage schema
`"4"`; wallet file v3; network `testnet` only. See
[docs/AUDIT_REPORT.md](docs/AUDIT_REPORT.md),
[docs/FORMAL_VERIFICATION.md](docs/FORMAL_VERIFICATION.md),
[docs/PROTOCOL_FREEZE.md](docs/PROTOCOL_FREEZE.md) and
[docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).

## 1. Scope and security claims

Unchanged from v0.7.0:

- BIP39 seed derivation, view/spend keys, subaddresses, stealth outputs, CLSAG
  ring signatures, Bulletproofs and consensus validation (rings 8..=32,
  default 16, calibrated wallet-side decoys).
- Argon2id (m = 64 MiB, t = 3, p = 4) + AES-256-GCM for v3 wallet files with
  per-file random salt/nonce; legacy v2 files remain read-only-compatible and
  upgrade on next save.
- v3 transaction/block encodings, `/v3` chain hash domains, embedded genesis
  and `/v2` wallet/crypto domains.
- Sessions hold the decrypted wallet and a zeroizing passphrase wrapper in
  process memory; seeds are revealed only after password re-entry and an
  explicit confirmation phrase; backups are encrypted envelopes with their own
  passphrase, format version and SHA-256 checksum.
- The GUI server is loopback-only, token-gated, Host/Origin-checked and serves
  only embedded assets. The local devnet uses loopback RPC and a throwaway
  wallet password; its seed is printed once and not persisted by the tooling.
- Internal findings AUD-001..AUD-008 are fixed with regression tests; the
  `kostacon-audit` gate records posture `UnauditedTestnet` and
  `AuditStatus::NotCommissioned`.

Added in v0.8.0:

- **Signed releases**: every release publishes `SHA256SUMS` plus a detached
  minisign-compatible `SHA256SUMS.minisig` produced with the release key whose
  public key is committed at [`keys/release-key.pub`](keys/release-key.pub)
  (key id `1B0AB5CC79516745`). The public key is pinned in the installers, the
  `kostacon` launcher and `kostacon-dist`; the secret key is kept outside the
  repository and supplied to the release workflow as an encrypted secret.
- **Signed update manifests**: `update-manifest.json.minisig` is verified with
  the compiled-in public key **before** trusting the manifest version, URLs,
  hashes or compatibility fields. Manifest validation rejects non-HTTPS
  artifact URLs (loopback/file allowed only for local testing), path traversal
  in binary names, duplicate entries and malformed hashes. A manifest for a
  different protocol identity is refused for in-place update.
- **Atomic updates with rollback**: downloaded artifacts are SHA-256 and
  size-checked, staged binaries must pass `<binary> --version`, existing files
  are backed up as `<name>.bak`, replacement is atomic per file and any
  failure rolls all replaced files back. On Windows a short-lived helper waits
  for the parent process to exit before replacing `kostacon.exe`.
- **Opt-out automatic updates**: automatic updates are testnet-only and opt-out
  via `--no-auto-update`, `KOSTACON_NO_AUTO_UPDATE=1`, or the GUI setting
  `auto_update=false` in `settings.json`. `update auto` respects the saved
  setting; manual update checks/applies remain available. Package-managed
  installs (deb/rpm/Homebrew/AppImage) disable self-replacement so the package
  manager owns upgrades.
- **Installer verification**: `install.sh` and `install.ps1` verify the
  signature of `SHA256SUMS` before using its hashes, then verify the archive
  SHA-256; they fail closed if any artifact or signature is missing or invalid.
  If `minisign` is absent, the installer downloads the official minisign
  v2.0.1 build for the platform and checks its pinned SHA-256 (macOS/Windows
  and Linux archive hashes are embedded) before executing it.
- **No telemetry and no cloud**: no analytics, crash reporting, tracking or
  background cloud service. The landing/status site is static.
- **GUI hardening carried forward**: onboarding errors are humanized with
  localized "What to do?" hints; UI scale and theme are local preferences; the
  faucet button only calls the local devnet faucet endpoint; the testnet banner
  is persistent.

## 2. Trust boundaries and operator responsibilities

- **Testnet only.** Never use real funds, real passwords or valuable seeds.
  Treat every wallet as disposable.
- **Node RPC is powerful.** Anyone who can reach the node RPC may read chain or
  wallet state and, where enabled, submit transactions. Keep RPC bound to
  loopback or a private network; enable bearer tokens/TLS/mTLS as documented in
  [docs/TESTNET.md](docs/TESTNET.md). `kostacon-faucet` must use a privately
  reachable node RPC and holds no keys; `kostacon-explorer` is read-only.
- **Faucet and explorer exposure.** Do not expose the faucet RPC or devnet to
  the public internet. Rate limits are best-effort local protection, not a
  security boundary.
- **Packaging trust.** Windows Authenticode signing and Apple Developer ID
  notarization are applied only when build credentials exist in the release
  pipeline. Without them, MSI/DMG artifacts are unsigned and SmartScreen or
  Gatekeeper may warn. Verify the release checksums and minisign signature and
  use documented per-file workarounds without disabling OS security (see
  [TROUBLESHOOTING.md](TROUBLESHOOTING.md)).
- **Package managers.** Deb/rpm/Homebrew/AppImage installs are upgraded through
  the package manager; their wrappers set `KOSTACON_NO_AUTO_UPDATE=1`.
- **Local data.** Wallet files, `settings.json`, seeds and backups are stored
  under `$KOSTACON_HOME` or `~/.kostacon` by default. Protect file permissions
  and encrypt backups; never commit keys, seeds or `keys/*.key` secrets.

## 3. Release signing and key management

- Public key file: [`keys/release-key.pub`](keys/release-key.pub)
  (`RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4`).
- Signatures use minisign's prehashed `ED` format (Ed25519 over
  Blake2b-512(content)) and are verified by the Rust implementation and by the
  official minisign 2.0.1 verifier. The verifier also accepts legacy `Ed`.
- The secret key is a 64-character hex Ed25519 seed. It is never committed and
  is supplied to the release workflow as the encrypted repository secret
  `KOSTACON_RELEASE_KEY`. Rotating it requires a client release containing the
  new pinned public key and updating the installers' pinned key.
- Local verification tools: `kostacon-release` (included in release archives)
  and `kostacon verify`. Manual minisign/OpenSSL verification is documented in
  [docs/VERIFY_RELEASES.md](docs/VERIFY_RELEASES.md).
- The pinned `minisign` bootstrap archives used only when `minisign` is absent
  are official minisign v2.0.1 GitHub release artifacts with pinned SHA-256
  hashes in `install.sh`/`install.ps1`.

## 4. What was not validated in-repo

The repository includes build scripts, manifests and CI jobs for Windows MSI,
macOS DMG, Linux deb/rpm/AppImage, Docker images and package-manager manifests,
but producing or publishing those artifacts requires their native tools/toolchains
(WiX, macOS/hdiutil, dpkg/rpm/AppImage tooling, Docker) and, for external
indexes, maintainer accounts. The release workflow is the source of truth for
whether a given tagged release produced and signed them. Never infer that an
unsigned artifact was signed: check the attached signatures and checksums.

## 5. Reporting a vulnerability

Follow [BUG_BOUNTY.md](BUG_BOUNTY.md) / [docs/BUG_BOUNTY.md](docs/BUG_BOUNTY.md)
and use GitHub's private security advisory for the repository. Do not open a
public issue for an unpatched vulnerability. No bounty is guaranteed. Never
include live seed phrases, private keys or passwords in a report; use
throwaway testnet credentials. Security fixes are made on the `main` branch and
released with new signed artifacts.
