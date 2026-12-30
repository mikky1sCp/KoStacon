# v0.5.0/v0.5.1 Wallet & UX - architecture and implementation plan

This document records how the UX release is put together, the shared API every
frontend uses, and the order in which it was built. It is deliberately separate
from the protocol architecture in [ARCHITECTURE.md](ARCHITECTURE.md): v0.5.0
does not change consensus, storage schema, wallet format or cryptography.

## 1. Layers

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ Frontends (presentation only; no key handling or signing logic)         │
│  kostacon-wallet-cli      kostacon-wallet-tui      kostacon-wallet-gui  │
│  clap + REPL + JSON       console/ANSI + QR        loopback SPA + API   │
└──────────────────────────────────┬──────────────────────────────────────┘
                                   │ public Rust API of kostacon-wallet-core
┌──────────────────────────────────v──────────────────────────────────────┐
│ kostacon-wallet-core (new)                                              │
│  WalletManager / WalletSession  ChainClient (RPC / memory test chain)   │
│  ContactBook                    backup envelope (checksum + v3 wallet)  │
│  PaymentUri + QrCode            forms / password strength / i18n        │
└───────┬───────────────────────┬───────────────────┬─────────────────────┘
        │ unchanged Rust API    │ JSON-RPC v3       │ files ($KOSTACON_HOME)
┌───────v────────────┐   ┌──────v──────────┐   ┌────v───────────────────┐
│ kostacon-wallet    │   │ kostacon-rpc    │   │ settings.json          │
│ BIP39, Argon2id,   │   │ getblockcount   │   │ wallets/<name>/...     │
│ subaddress, scan,  │   │ getblock raw    │   └────────────────────────┘
│ tx builder, history│   │ sendrawtx       │
└───────┬────────────┘   └──────┬──────────┘
        │                       │
┌───────v───────────────────────v────────────────────────────────────────┐
│ kostacon-core / kostacon-crypto / kostacon-storage / kostacond (unchanged protocol)
└─────────────────────────────────────────────────────────────────────────┘
```

`kostacon-wallet-core` is a **composition** layer. It calls the frozen
`kostacon-wallet` functions for key derivation, addresses, scanning, balance and
transaction building. It does not reimplement or alter Ristretto255, CLSAG,
Bulletproofs, stealth/subaddress derivation, decoy selection, BIP39 or the v3
Argon2id + AES-256-GCM file format. No new network protocol is introduced.

## 2. Core traits and types

```rust
pub trait ChainClient: Send + Sync {
    fn height(&self) -> Result<u64, WalletError>;
    fn block(&self, height: u64) -> Result<Block, WalletError>; // getblock(height, 0), decoded locally
    fn send_raw_transaction(&self, tx: &Transaction) -> Result<String, WalletError>;
    fn endpoint(&self) -> Option<&str> { None }
}
```

* `RpcChainClient`: production JSON-RPC v3 client (`http://`, optional `https://`
  with CA via the `tls` feature; bearer token optional and redacted in `Debug`).
* `MemoryChain`: deterministic funded chain behind the `test-support` feature,
  used by wallet-core, CLI, TUI and GUI integration tests.
* `MemoryRpcServer` (test-support): loopback JSON-RPC test server over
  `MemoryChain`; lets integration tests exercise the real `RpcChainClient`
  without a network or full node.

`WalletManager` (the stateful API every UI calls):

```text
open / open_default / root / settings / update_settings / wallet_path
create_wallet / restore_from_mnemonic / import_backup / remove_wallet
unlock / switch_wallet / lock / close / is_locked / is_unlocked
confirm_password / change_password / seed_export / export_backup
current_wallet_name / active_wallet_name / list_wallets / set_default_wallet
sync / sync_with_progress / balance / history / rescan
send_transaction(chain, to, amount_atomic, fee_atomic, confirmation) -> SendReceipt
current_address / addresses / new_subaddress
contacts / contacts_book / contacts_add / contacts_edit / contacts_remove
contacts_export_json / contacts_import_json
expire_if_idle / check_autolock_at / autolock_remaining
```

`WalletSession` is private to the manager and stores the decrypted `Wallet`, its
name, creation time, last-activity `Instant` and the passphrase in a
`SecretString`/`Zeroizing<String>` wrapper. It is created on unlock/create and
dropped on lock/close/timeout/process exit. Its `Debug` prints only a redacted
placeholder.

Other public building blocks:

* `ContactBook` — per-wallet JSON book; `add`, `edit`, `remove`, `export_json`,
  `import_json(replace)`; validates address checksum, name/note lengths,
  duplicates; next-id is stable across reopen.
* `backup::{build_backup, create_backup, open_backup, peek_backup, BackupFile}` —
  `kostacon-wallet-backup` v1 envelope with format version and SHA-256 checksum.
* `PaymentUri` — `parse`, `to_uri`, `for_address`, `receive`; native KST only.
* `QrCode` — `encode(utf8)`, `render_ascii`, `render_ansi_half_blocks`.
* `form::{validate_send, validate_send_with_fee, validate_send_atomic,
  validate_new_password, password_strength, validate_mnemonic,
  parse_kst_to_atomic, format_atomic_kst}` — one validation policy for all UIs.
* `Translator` + `i18n::catalog` — Fluent catalogs `en.ftl`/`ru.ftl`.
* `Settings`/`SettingsPatch` — node URL, theme, language, auto-lock, colour,
  default wallet; no secrets; invalid patch leaves settings unchanged.

## 3. Key flows

**Create.** Validate name/password policy → generate 24-word BIP39 wallet with
`Wallet::new_random` (unchanged) → allocate main address → encrypt with Argon2id
+ AES-256-GCM (`wallet.v3.json`) → write public `meta.json` → persist default
wallet in settings → unlock session. Seed is not printed; disclosure is a
separate password + `SHOW SEED` action.

**Sync.** `getblockcount` → fetch blocks `0..=tip` with `getblock(height, 0)` →
decode JSON block locally → rebuild `ChainState` (outputs/key images) → scan
blocks at/after the wallet's restore height using the wallet's own view/spend
keys → compute balance/history. The in-memory cache verifies the cached tip hash
and parent links, refreshing only new blocks unless a reorg is detected. No key
or output is sent to the node.

**Send.** Require unlocked session + explicit `SEND` phrase → sync → validate
recipient/amount/fee/dust against available balance → `Wallet::build_transaction`
with the cached blocks/state (unchanged CLSAG/Bulletproofs builder) → submit the
signed transaction via `sendrawtransaction`. Balance/history update when the
transaction is mined and the wallet syncs again.

**Restore.** Seed phrase → BIP39 seed (unchanged) → pre-allocate main plus
`address_gap` subaddresses → encrypt new v3 file. Backup document → verify
format/version/checksum → decrypt v3 envelope → install as wallet. Neither path
modifies the original file on failure.

## 4. Implementation order (as built)

| Phase | Content | Verification |
|-------|---------|--------------|
| 1. Wallet core | error/security/settings, sessions, encryption wrappers, multi-wallet, sync/cache, send, rescan, contacts, settings, backup, auto-lock | unit tests + funded-chain integration scenarios |
| 2. QR/URI/forms/i18n | URI parser/builder, local QR port + reference vectors, send/password/mnemonic validation, Fluent catalogs | unit tests + proptest URI/QR suite |
| 3. CLI | clap commands, REPL with onboarding/completion, formatting, progress, JSON, confirmations | unit tests + black-box binary scenarios with real loopback RPC |
| 4. TUI | console/ANSI renderer, screen state, onboarding, QR receive, keyboard hints, headless API | renderer/input tests + headless scenario tests |
| 5. GUI | loopback server, token/Host/Origin/CSP guards, embedded SPA, EN/RU, themes, API handlers | guard/http unit tests + API integration tests against test chain |
| 6. Backup/restore | checksummed envelope, import validation order, seed + backup confirmations | wallet-core and node/RPC tests |
| 7. RPC v3 extension | contacts, backup_export/import, seed_export, admin gating, help listing | `ux_rpc.rs`; old-method shape checks |
| 8. Docs/CI | README, USER_GUIDE, SECURITY, CHANGELOG, screenshots/GIF, UX build matrix | local fmt/clippy/tests; CI workflows updated |

## 5. Trust boundaries and non-goals

* The GUI browser is a presentation client of a local server running as the user.
  The session token protects the loopback API from other web origins; it is not
  a defence against local malware. See [SECURITY.md](../SECURITY.md) §5.
* `kostacon-wallet-core` holds passwords in zeroizing memory only while a
  session is unlocked. The OS, debugger and swap are outside the threat model.
* RPC v3 additions use the unchanged node wallet for existing methods. New
  contacts/backup/seed helpers delegate to wallet-core for their formats and
  validation; the old RPC methods are not rewritten.
* The in-memory block cache/full scan targets the v0.5.0 testnet chain. A pruned
  or header-only light wallet would be a protocol/client change for later.
* Not in v0.5.0: tokens, contracts, NFTs, governance, cloud sync, telemetry,
  exchange-rate services, mobile, hardware wallets, external audit.
