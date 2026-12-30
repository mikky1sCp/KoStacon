# KoStacon Wallet Security Guide (v0.5.1)

> **Testnet only.** v0.5.1 has not been independently audited and must not hold
> real value. The release adds distribution artifacts, a local test devnet,
> diagnostics, onboarding and error presentation; it introduces no new
> cryptographic, consensus, protocol or wallet-format invariants. It does add
> local software that handles seeds, passwords, installation and test-network
> processes. This guide explains how to use it safely and what the code does
> and does not protect against.

## 1. Scope and security claims

Unchanged from v0.4.0:

* Protocol `0.3.0`, transaction/block format v3, P2P protocol 3, storage schema
  `"3"`, RPC API version 3, wallet file format v3.
* BIP39 seed derivation, view/spend key derivation, subaddresses, stealth
  outputs, CLSAG ring signatures, Bulletproofs, range proofs, decoy selection
  and transaction validation.
* Argon2id (m = 64 MiB, t = 3, p = 4) + AES-256-GCM for v3 wallet files, with
  per-file random salt and nonce. Legacy v2 PBKDF2 wallet files remain
  read-only-compatible and are upgraded on the next save.

Wallet UX introduced in v0.5.0 and extended in v0.5.1 (not cryptography):

* `kostacon-wallet-core` composes the existing low-level wallet primitives into
  user sessions. It does not implement its own cryptographic primitives.
* Sessions hold the decrypted wallet and a zeroizing passphrase wrapper in
  process memory; `lock`/`close`, auto-lock and process exit drop them.
* Seed phrases are revealed only after password re-entry plus an explicit
  confirmation phrase, with a warning, and never written to logs, settings,
  metadata, QR codes, payment URIs or browser storage by the wallet.
* CLI/TUI/GUI use the same validation and confirmation policies.
* Backups are encrypted envelopes with their own passphrase, format version and
  SHA-256 checksum.
* The GUI server is loopback-only, token-gated, Host/Origin-checked and serves
  only embedded assets.
* v0.5.1 adds a local devnet (`kostacon-devnet`) that runs a loopback node with
  an unauthenticated RPC, a public throwaway wallet password and a seed that is
  printed once and never persisted by the tooling. It is strictly for test
  coins on one machine; see section 5 for devnet-specific controls.
* v0.5.1 installers verify SHA-256 against the published `SHA256SUMS` before
  installing; release signing is optional and not enabled by default.

Not claimed:

* No protection against a compromised operating system, kernel, hypervisor,
  debugger, clipboard monitor, keylogger, screen recorder or malicious browser
  extension. If the machine is compromised while the wallet is unlocked, the
  attacker can use the unlocked session.
* No external audit, no hardware-wallet support, no mobile secure enclave.
* No guarantee for testnet coins (they have no intended real-world value).
* No protection if you give the seed phrase or wallet/backup password to
  someone, store it in a cloud note/chat/screenshot, or reuse a weak password.

## 2. What is stored where

Under the data directory (`$KOSTACON_HOME`, default `~/.kostacon`, or `--home`):

```text
settings.json                 node URL, theme, language, auto-lock seconds, colour, default wallet
wallets/<name>/wallet.v3.json Argon2id + AES-256-GCM encrypted wallet (seed, mnemonic, next index, birth height, ring size)
wallets/<name>/meta.json      public metadata: name, timestamps, restore height, address count, network
wallets/<name>/contacts.json  address book: names, addresses, notes (plaintext, local)
```

* **Wallet password:** never stored. It is supplied interactively, via
  `KOSTACON_WALLET_PASSWORD`, `--password-file`/`--password-stdin` (CLI) or the
  GUI/TUI password field. The unlocked session keeps it in a `Zeroizing<String>`
  wrapper only to auto-save newly allocated addresses; it is zeroized and dropped
  on lock/close/auto-lock.
* **Seed phrase:** stored only inside the encrypted `wallet.v3.json` (and inside
  an encrypted `.kbackup` if you create one). A plaintext dev export is created
  only by an explicit `export` after re-entering the password and typing
  `SHOW SEED`; CLI file exports are written with mode 0600 on Unix.
* **Backup passphrase:** never stored. It protects a `.kbackup` independently of
  the wallet password and is required to import that file.
* **Node RPC token:** not stored in settings; supplied via
  `KOSTACON_RPC_TOKEN`/`--rpc-token` or the GUI launch environment. It is
  redacted from `Debug` output. URLs containing credentials are rejected.
* **Address book:** names, addresses and notes are stored as plaintext JSON so
  contacts remain usable while the wallet is locked. Treat it as public
  metadata; do not put seeds, passwords or other secrets in notes.
* **No telemetry, analytics, cloud sync or exchange-rate calls.** The only
  outbound connection is JSON-RPC to your configured node (plus the optional
  HTTPS CA file read). The GUI browser loads assets only from the loopback
  server it was started with.

On Unix the wallet/backup/seed files created by the CLI/core are written with
mode 0600. Directory permissions still depend on your umask; keep your home
directory private. On Windows, file permissions follow the user profile ACLs.

## 3. Protecting the seed phrase (the most important section)

The seed phrase (and the optional BIP39 passphrase) is the wallet. Anyone who
has it can derive your keys and spend your coins, including a restored copy of
your wallet on their machine. KoStacon cannot reverse a transaction or recover
a seed phrase.

1. **Write it on paper, offline**, in order. Consider a second copy in a
   separate secure location or a properly managed metal backup.
2. **Never** store it in a cloud note, password-manager "notes" that sync to an
   untrusted account, email, chat, issue tracker, screenshot, photo roll or
   terminal scrollback. Do not paste it into a website. No legitimate support
   person will ever ask for it.
3. **Do not photograph or type it into an online service.** CLI/onboarding input
   is hidden, but a compromised terminal or screen recorder can still capture
   it. Use a trusted, malware-free machine.
4. If you write the optional **BIP39 passphrase**, remember it separately from
   the seed phrase. Losing either loses access; an attacker with both has your
   funds.
5. After creating a wallet, use `export --out seed.txt --confirm "SHOW SEED"`
   (CLI) or the GUI/TUI flow to verify that the phrase you wrote down is the one
   that restores the wallet. Then delete the temporary export file and clear
   shell history if you displayed the phrase on screen.
6. Verify a backup by restoring it into a **new wallet name** in a throwaway data
   directory before relying on it. Check that the address matches and, once
   synced, that the balance/history match.

The onboarding flow intentionally does not reveal the seed until you choose
`SHOW SEED` and confirm you saved it. That is a safety gate, not a guarantee
that nobody is watching your screen.

## 4. Passwords and auto-lock

* **Wallet password:** at least 8 characters; the onboarding policy requires at
  least a "fair" strength score and recommends a longer passphrase with mixed
  character classes. Use a unique passphrase stored in a reputable password
  manager, not a password you reuse elsewhere. A weak password makes offline
  guessing of a stolen wallet file cheaper.
* **Backup passphrase:** independent of the wallet password. It should be
  strong and different. If you lose it, the `.kbackup` cannot be restored;
  nobody can reset it for you. Keeping it with the backup file defeats its
  purpose, but keeping it nowhere loses your coins.
* **Confirmation phrases:** the wallet requires typing `SEND` before broadcast,
  `SHOW SEED` (plus the wallet password) before revealing the seed, `BACKUP`
  before writing a backup, and `DELETE` before deleting a wallet. These are
  intentional friction against accidental clicks and automation mistakes.
  `--yes` is the explicit non-interactive equivalent (except for seed export,
  which always requires `SHOW SEED` and password re-entry).
* **Auto-lock:** idle sessions lock after the configured timeout (default 300
  seconds; 0 disables it). A locked session cannot sync, send, allocate
  addresses, export the seed or reveal balances through the wallet API. Lock
  manually with `l` (TUI), `lock`/`close` (CLI), "Lock now" (GUI), or Ctrl+L in
  the GUI. Auto-lock only limits use of the in-memory session; it does **not**
  erase disk data or stop a process with debugger access from reading memory
  while unlocked.

## 5. v0.5.1 threat review (UX, devnet and distribution)

| Risk | Control in v0.5.1 | Residual risk |
|------|--------------------|---------------|
| Password logged or shown in arguments | No `--password` flag; prompts mask input; env/file sources; `SecretString` Debug prints `[REDACTED]`; config/meta traversal tests | Environment variables can be read by same-user processes; prefer prompts/files for high-value use |
| Password persisted | Only Argon2id-encrypted wallet; settings/meta contain no password; tests scan the data tree | Memory dumps of the running process; swap/hibernation files |
| Seed leaked via logs/UI | Redacted `Debug`, zeroizing export type, no seed in URI/QR/settings/meta; explicit `SHOW SEED` + password; CLI refuses seed without confirmation | Terminal scrollback after explicit reveal, shoulder surfing, malicious clipboard/screen tools |
| Seed copied to clipboard | Seed is never copied automatically; copy buttons require an explicit click and show a warning; GUI never stores it in browser storage | User may copy anyway; clipboard managers/history can retain it |
| Seed export file left behind | 0600 mode on Unix, explicit path, refuses to overwrite, warning to delete | Backups, filesystem snapshots, sync folders (do not put it in one) |
| Accidental send / wrong recipient | Core validates address checksum, dust, fee and available balance; UI shows review; requires `SEND` confirmation | User can still approve a wrong but valid address; verify with the recipient out of band |
| Backup corrupted/tampered/wrong format | Version + format checks, SHA-256 over envelope, AEAD authentication; backup imported before mutating existing state; tests cover tamper/wrong-password/future-version/legacy formats | A stolen backup can be brute-forced if its passphrase is weak |
| Multi-wallet/path confusion | Strict wallet-name allow-list, names resolved under `wallets/`; no path separators; duplicate-name protection | A malicious same-user process can still modify files |
| Address book leakage | Public metadata stored separately from keys; never requires password; excluded from seed/backup claims | Addresses/names/notes are visible to anyone who can read the data directory |
| GUI exposed to the network | Bind only `127.0.0.1`; random per-process token for `/api/*`; constant-time token check; Host/Origin checks; CSP/no CORS/no external resources; body limit | Malware on the local machine or a malicious browser extension can act after unlocking |
| CSRF/DNS rebinding against the GUI | Token header, Host allow-list, Origin validation for POST, JSON-only API, no CORS | Browser zero-days / local proxies not mitigated |
| RPC exposure | Existing bearer/mTLS/TLS controls; `backup_export`, `backup_import`, `seed_export` added to `ADMIN_METHODS`; old API v3 unchanged | Operators must actually enable token/TLS; never expose RPC to untrusted networks |
| Wrong-network or stale state | Testnet banner on every interface; sync errors shown without hiding balances; no exchange/price metadata; rescan progress | User can still mistake an old testnet backup for a current one; label your files |
| Protocol confusion from UX | No token/contract/NFT/governance functionality; URI parser rejects non-KST tokens/unknown parameters; unknown backup versions rejected | None known |
| Local devnet RPC has no bearer token | Node is bound to loopback (`127.0.0.1` defaults), devnet state/wallet files are private (`0600` on Unix), and docs/CLI warn it is test-only. A hostile local process can already read/use the same user's wallet files or talk to the node | Do not bind devnet `--rpc` to a non-loopback interface or expose it through a proxy. Any local process can spend test coins or call admin RPCs without a token while the devnet runs |
| Devnet seed/password exposure | The devnet password is fixed and public by design; the seed is printed only on the first `up` and is never written to `devnet.json`, logs or state; the wallet is encrypted with that throwaway password | The devnet has no value. Never reuse its password or seed, and never point devnet tooling at a wallet/data directory you care about |
| Devnet `down` deletes files | Requires confirmation interactively (or explicit `--yes`), only removes known devnet paths, and refuses to delete a directory lacking `devnet.json`; `--keep-data` keeps files | A user who passes `--yes` on a custom `--dir` deletes the devnet-managed files there; keep unrelated files out of the devnet directory |
| Docker compose exposes RPC/P2P | Compose publishes ports on `127.0.0.1` only; containers run as an unprivileged user; images contain only the binaries and volume data | The compose node has no RPC token on the container network; do not publish/attach it to untrusted networks or change the port binding to `0.0.0.0` |
| Tampered download / installer | Install scripts require `SHA256SUMS` and abort on checksum mismatch; archives include checksums; CI builds from locked dependencies and runs binary `--version`/`--help` smoke tests | Checksums are fetched from the same GitHub release over HTTPS. No detached signature is published by default; verify the checksum independently or build from tagged source if you need stronger provenance |
| Path/PATH manipulation from installers | Default install directories are under the user's home (`~/.local/bin`, `%LOCALAPPDATA%\\KoStacon\\bin`); `--bin-dir` is explicit; installers do not require admin/root | Installing into a directory earlier in PATH that is writable by other users is unsafe (standard PATH hygiene) |
| Onboarding auto-starting a devnet | GUI/CLI/TUI only start a devnet on explicit user action or explicit onboarding choice; `kostacon-devnet down` cleans up; server-side devnet endpoints still require the GUI session token and are loopback-only | A user can start a devnet unintentionally if they click the onboarding button; it is visible in onboarding and stops with `kostacon-devnet down` |

No protocol, schema, RPC API, wallet-file format or cryptographic change is in
scope for v0.5.1. If you find a security defect in these UX, devnet,
distribution or installer paths, report it privately to the maintainer (see
the repository profile) before opening a public issue. Include the
version/commit, reproduction on a throwaway data directory, and whether
secrets could have left the machine. Do not attach real seed phrases or
passwords.

## 6. Backups: what can go wrong and how to test yours

A `.kbackup` (`kostacon-wallet-backup`, format version 1) contains:

* format/version metadata, creation timestamp and wallet-name hint;
* the unchanged v3 encrypted wallet envelope (Argon2id + AES-256-GCM);
* a SHA-256 checksum over the envelope fields (except the checksum itself).

Import verifies format/version/cipher/KDF/checksum **before** decrypting. A bad
checksum, a future format version, a legacy bare `exportwallet` envelope passed
to `backup_import`, a wrong passphrase, or a tampered ciphertext all fail
without changing an existing wallet. AES-GCM authenticates the decrypted payload
as a second layer.

Recommended periodic drill:

1. Create a `.kbackup` to an offline location and write down its passphrase
   separately.
2. In a throwaway data directory, import it under a **different** wallet name
   and with a new wallet password. Confirm the address and, after syncing, the
   balance/history.
3. Restore from the seed phrase with an adequate `--address-gap` as a second,
   independent check.
4. Delete the temporary test directory and test backup when finished.

If you use more subaddresses than the discovery gap (default 20, maximum 500),
a default restore may not see outputs on the higher indices. Restore with a
larger gap and rescan; this is a discovery limitation, not lost coins, as long
as you still have the correct seed phrase. A non-zero start height can miss
outputs created earlier; use `0` for a full scan when unsure.

## 7. If something is compromised

**Device lost/stolen or malware suspected**

1. On a different, trusted machine, restore the wallet from the seed phrase.
2. Create a new wallet/seed phrase and move testnet funds there (do not reuse
   the old seed phrase if it may have been exposed).
3. Treat the old wallet as compromised: do not use it to receive or send
   anything of value. Testnet coins have no intended real value, but your
   addresses, balances and metadata may still be sensitive.
4. On the compromised machine, do not type seeds or passwords; if you must
   inspect the old data directory, copy only the encrypted wallet/`.kbackup`
   files to trusted media for analysis.
5. If a backup file and its passphrase were both exposed, abandon that backup.

**Seed phrase exposed** (screenshot, chat, cloud note, shoulder surfing)

* Assume all keys derived from it are compromised. Create a fresh wallet with a
  new seed and transfer any testnet funds; stop using the old addresses.
* The wallet cannot "revoke" a seed phrase or freeze an address. There is no
  recovery service. Changing the wallet password does **not** change the seed or
  addresses and does not protect against an attacker who already has the seed.
* If the exposure was only a wallet password (seed not exposed), change the
  password in Settings/`change-password` on a trusted machine and consider
  re-encrypting from a fresh backup. If the encrypted wallet and weak password
  were both exposed, prefer a new seed.

**Lost seed phrase but the device or backup is intact**

* Restore from your `.kbackup` (using its passphrase) or use the encrypted
  wallet file with the wallet password. If both are gone and the seed is gone,
  the wallet cannot be recovered by anyone.
* A forgotten BIP39 passphrase is equivalent to a lost seed phrase.

**Suspicious wallet/GUI/RPC behavior**

* Stop the process, disconnect it from the network, and preserve logs/data for
  diagnosis. Do not enter your seed into the suspicious interface. Report
  privately with reproduction steps and no secrets.

## 8. Safe operating checklist

- [ ] Download/build from a reviewed commit or release; verify the version
      (`0.5.1`), SHA-256 checksum and testnet-only banner.
- [ ] Never reuse the public devnet password or devnet seed for a wallet you
      care about; keep the devnet RPC on loopback.
- [ ] Use a dedicated data directory for experiments; back up the seed first.
- [ ] Use a unique strong wallet password and a different backup passphrase.
- [ ] Keep the node RPC bound to loopback or protect it with the bearer token
      and TLS/mTLS; never port-forward the RPC or the GUI.
- [ ] Verify the recipient address in full before typing `SEND`.
- [ ] Keep auto-lock enabled in shared/untrusted physical environments.
- [ ] Lock the wallet and close the TUI/GUI/CLI when done.
- [ ] Store seed/backup copies offline, separate from their passphrases.
- [ ] Rehearse restore before you need it.
- [ ] Remember: testnet only, no real funds, no external audit of v0.5.1.
