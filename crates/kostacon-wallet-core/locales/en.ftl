# KoStacon Wallet — English catalog (Fluent)
# Simple messages only: every key maps to one line, so the same catalog can be
# loaded by the Rust/TUI FluentBundle and by the local GUI through /api/i18n.

app-title = KoStacon Wallet

app-testnet = TESTNET ONLY — NOT FOR REAL FUNDS

app-tagline = Private, local, yours.

nav-dashboard = Dashboard

nav-send = Send

nav-receive = Receive

nav-history = History

nav-subaddresses = Subaddresses

nav-contacts = Contacts

nav-settings = Settings

nav-help = Help

nav-onboarding = Onboarding

common-back = Back

common-next = Next

common-cancel = Cancel

common-confirm = Confirm

common-save = Save

common-close = Close

common-refresh = Refresh

common-loading = Loading…

common-locked = Locked

common-unlocked = Unlocked

common-yes = Yes

common-no = No

common-error = Error

common-success = Done

common-unknown = Unknown

common-search = Search

common-show = Show

common-hide = Hide

onboarding-welcome = Welcome to KoStacon

onboarding-subtitle = A local, private wallet for the KoStacon testnet. No cloud, no telemetry.

onboarding-create = Create a new wallet

onboarding-restore = Restore from a seed phrase

onboarding-import_backup = Restore from an encrypted backup

onboarding-create_help = A new 24-word seed phrase is generated on this device. You will back it up before you can use the wallet.

onboarding-restore_help = Enter your 12–24 word BIP39 seed phrase. Start height 0 scans the full chain; a birth height makes recovery faster.

onboarding-import_help = Choose a .kbackup file created by KoStacon Wallet. Its checksum and format version are verified locally.
onboarding-local_devnet_on = Node setup: local devnet selected (press D to connect to an existing node instead). After the wallet is created, a local test node is started and mines 20 blocks to your address.
onboarding-local_devnet_off = Node setup: existing node (press D to start a local devnet instead). The wallet will use the node URL from Settings.
onboarding-devnet_title = No local node is running
onboarding-devnet_help = Start a one-command local KoStacon devnet (testnet only): it runs a local node, creates a throwaway devnet wallet and mines 20 blocks. You can stop it later with kostacon-devnet down.
onboarding-devnet_button = Start local devnet
onboarding-devnet_starting = Starting local devnet...
onboarding-devnet_started = Local devnet is running (testnet only).
onboarding-devnet_error = The local devnet could not be started.
onboarding-devnet_retry = Try again
onboarding-devnet_faucet_sent = 10 test KST sent to your wallet from the local devnet faucet.

onboarding-name = Wallet name

onboarding-name_help = 1–32 ASCII letters, digits, hyphens or underscores. Used as a folder name.

onboarding-password = Wallet password

onboarding-password_confirm = Repeat password

onboarding-password_hint = At least 8 characters. A longer passphrase with a mix of character classes is much harder to guess.

onboarding-password_strength = Password strength

onboarding-mismatch = Passwords do not match.

onboarding-seed_intro = Your seed phrase is the only way to recover this wallet. Anyone who reads it can take every coin. Never share it, never photograph it, never store it in a cloud note.

onboarding-seed_confirm_hint = Type SHOW SEED to reveal the phrase. Make sure nobody is looking at your screen or recording it.

onboarding-seed_confirm = SHOW SEED confirmation

onboarding-show_seed = Reveal seed phrase

onboarding-mnemonic = Seed phrase

onboarding-start_height = Start height

onboarding-start_height_help = Leave 0 for a full scan from genesis. Enter the block height when the wallet was created or last used to speed up recovery.

onboarding-passphrase = BIP39 passphrase (optional, advanced)

onboarding-backup_file = Backup file

onboarding-no_wallets = No wallets yet. Create a new wallet or restore an existing one.

onboarding-never_show_again = Do not show this warning again on this device

onboarding-finish = Open wallet

generate-title = Your seed phrase

generate-reveal = Show seed phrase

generate-password_prompt = Confirm your wallet password to reveal the 24-word seed phrase.

generate-warning_title = Write these words down on paper, in order

generate-warning_body = This phrase restores your wallet on any device. KoStacon cannot recover it for you. Never type it into a website, chat or cloud document.

generate-confirm = I saved the seed phrase on paper

generate-copy = Copy seed phrase

generate-copied = Seed phrase copied. Clipboard managers and other apps may read it — clear the clipboard when done.

generate-done = Continue

generate-missing = Your seed phrase has not been shown or saved yet.

dashboard-balance = Total balance

dashboard-available = Available

dashboard-immature = Immature

dashboard-spent = Spent

dashboard-recent = Recent transactions

dashboard-no_transactions = No transactions yet. Receive coins to your address to get started.

dashboard-node = Node

dashboard-height = Chain height

dashboard-locked_title = Wallet is locked

dashboard-locked_help = Unlock with your password to see balances and send. Auto-lock is enabled.

dashboard-status = Sync status

dashboard-address = Receiving address

dashboard-copy = Copy address

send-title = Send KST

send-recipient = Recipient address

send-amount = Amount (KST)

send-fee = Fee (KST)

send-fee_hint = Leave empty for the base fee of 0.01 KST.

send-note = Note to self (optional, stored only in history metadata on this device)

send-available = Available to spend

send-confirm = Review and send

send-warning = Transactions are irreversible. Check the address and amount before confirming.

send-success = Transaction submitted

send-submit = Confirm and send

send-confirm_phrase = Type SEND to confirm

send-confirm_help = This is a testnet wallet. The transaction will be broadcast to your configured node.

send-recipient_required = Recipient address is required.

send-invalid = Please fix the highlighted fields.

send-no_balance = You have no spendable coins yet. Mine or receive some first.

send-dust = Amount is below the 0.01 KST wallet dust limit.

send-insufficient = Amount plus fee exceeds your available balance.

send-scan_uri = Paste a kostacon: payment URI to fill this form

send-apply_uri = Apply URI

send-pending = Pending confirmation

send-txid = Transaction ID

receive-title = Receive KST

receive-subtitle = Share this address or QR code. Each payment you expect can use a fresh subaddress.

receive-address = Your address

receive-qr = Payment QR

receive-copy_address = Copy address

receive-copy_warning = Clipboard warning: other apps and clipboard managers can read copied addresses. Verify the address after pasting.

receive-new_subaddress = New subaddress

receive-uri = Payment URI

receive-amount_optional = Requested amount (optional)

receive-invoice = Payment request

receive-main = Main address

receive-subaddress = Subaddress

receive-current = Current receiving address

history-title = Transactions

history-all = All

history-received = Received

history-coinbase = Coinbase

history-spent = Spent

history-txid = TXID

history-kind = Type

history-amount = Amount (KST)

history-height = Height

history-status = Status

history-empty = No transactions match this filter.

history-filter = Filter

history-confirmed = Confirmed

history-immature = Immature

history-output = Output

history-address_index = Address #

history-export = Export CSV

history-export_json = Export JSON

subaddresses-title = Subaddresses

subaddresses-subtitle = Deterministic addresses derived from the same seed. Use a fresh one for each payer.

subaddresses-new = Create subaddress

subaddresses-index = Index

subaddresses-address = Address

subaddresses-type = Type

subaddresses-main = Main

subaddresses-sub = Subaddress

subaddresses-empty = No addresses yet.

subaddresses-copy = Copy

contacts-title = Address book

contacts-subtitle = Names and notes stay on this device. Always verify the full address before sending.

contacts-add = Add contact

contacts-edit = Edit contact

contacts-remove = Remove

contacts-name = Name

contacts-address = Address

contacts-note = Note

contacts-empty = No contacts yet. Add someone you pay often.

contacts-import = Import contacts

contacts-export = Export contacts

contacts-saved = Contact saved.

contacts-removed = Contact removed.

contacts-imported = Contacts imported

contacts-merge = Merge with existing book

contacts-replace = Replace the whole book

contacts-confirm_remove = Remove this contact?

settings-title = Settings

settings-subtitle = Preferences for every KoStacon interface on this device.

settings-node = Node RPC URL

settings-node_help = Local node by default: http://127.0.0.1:18081. Credentials are not stored in the URL; use the KOSTACON_RPC_TOKEN environment variable.

settings-theme = Theme

settings-language = Language

settings-autolock = Auto-lock after (seconds)

settings-autolock_help = 0 disables auto-lock. 300 seconds is the default. Locked wallets cannot send or reveal the seed.

settings-color = Colour output (CLI/TUI)

settings-password = Change wallet password

settings-current_password = Current password

settings-new_password = New password

settings-password_confirm = Repeat new password

settings-password_changed = Wallet password changed.

settings-saved = Settings saved.

settings-disabled = Disabled

settings-dark = Dark

settings-light = Light

settings-english = English

settings-russian = Русский

settings-test_connection = Test connection

settings-test_ok = Node is reachable.

settings-test_failed = Node is not reachable.

settings-never = Never

settings-lock_now = Lock wallet now

settings-reset_ui = Reset interface preferences

help-title = Help

help-about = About KoStacon Wallet

help-about_text = KoStacon v0.8.0 is a privacy-focused proof-of-work network, currently TESTNET ONLY and unaudited. The wallet is fully local: keys are derived and transactions are signed on this device. The frozen v0.7.0 protocol (tx/block v3, P2P v3, RPC API v4, storage schema 4, wallet file v3) is unchanged in this distribution release.

help-keys = Keyboard shortcuts

help-keys_tui = Tab / Shift+Tab: next or previous screen. 1–8: jump to a screen. Arrow keys: move in lists. Enter: open or submit. Esc: cancel editing. r: refresh from node. l: lock. ?: help. q: quit.

help-keys_gui = Use the sidebar to switch screens. Ctrl+L locks the wallet. Esc closes dialogs. Tab moves between form fields.

help-security = Security rules

help-security_text = Your password encrypts the wallet with Argon2id and AES-256-GCM. It is never written to disk. The seed phrase is only revealed after password re-entry and an explicit confirmation. Never share your seed, and remember that KoStacon v0.8.0 is unaudited and testnet-only: its coins have no real value.

help-docs = Documentation

help-docs_text = README.md covers installation. USER_GUIDE.md walks through create, receive, send and restore. SECURITY.md explains how to protect your seed and what to do if a device is compromised.

help-version = Version

help-testnet = Testnet only

help-protocol = Protocol / API

help-offline = Everything works locally; the only network call is JSON-RPC to your node.

lock-title = Unlock wallet

lock-password = Wallet password

lock-unlock = Unlock

lock-lock = Lock

lock-auto_locked = Wallet locked automatically after inactivity.

lock-incorrect = Incorrect password.

lock-weak = Password is too weak.

lock-enter = Enter your password to unlock this wallet.

backup-title = Backup

backup-export = Export encrypted backup

backup-import = Import backup

backup-password = Backup password

backup-password_confirm = Repeat backup password

backup-file = Backup file

backup-warning = The backup is encrypted with its own password and protected by a SHA-256 checksum. Store it offline. Anyone with the file and password can spend your funds.

backup-success = Encrypted backup written.

backup-restored = Wallet restored from backup.

backup-checksum = Checksum verified

backup-seed_export = Export seed phrase

backup-seed_confirm = Type SHOW SEED to reveal the phrase

backup-seed_warning = Anyone who sees this phrase can spend all your coins. Write it on paper and keep it offline.

backup-seed_done = Seed phrase revealed. It is not stored in logs or settings.

backup-copy = Copy seed phrase

backup-copy_warning = The seed phrase is in your clipboard. Clear the clipboard after use and do not paste it into websites or chats.

backup-export_seed_hint = Only use this when creating a paper backup or migrating to another device.

wallet-created = Wallet created.

wallet-restored = Wallet restored.

wallet-opened = Wallet opened.

wallet-closed = Wallet closed.

wallet-locked = Wallet locked.

wallet-unlocked = Wallet unlocked.

wallet-exists = A wallet with this name already exists.

wallet-not_found = Wallet not found.

wallet-switching = Switch wallet

wallet-select = Select wallet

node-not_running = The node is not reachable. Start kostacond or change the node URL in Settings.

node-syncing = Syncing from node…

node-synced = Synced with the node.

node-connected = Node connected

node-offline = Node offline

status-ready = Ready

status-syncing = Syncing

status-offline = Offline

web-title = KoStacon Wallet

web-subtitle = Local desktop wallet served on loopback

web-getting_started = Getting started

web-unlock_title = Unlock your wallet

web-wallet = Wallet

web-unlock = Unlock

web-new_wallet = New wallet or restore

web-no_wallets = No wallets found. Create your first wallet.

web-local_only = Local only. No telemetry. Testnet funds have no real value.

web-auto_lock_notice = For your safety this wallet locks itself after a period of inactivity.

web-session_locked = Session locked. Enter your password to continue.

web-dashboard_greeting = Your private balance

web-recent_activity = Recent activity

web-quick_actions = Quick actions

web-network = Network

web-syncing_hint = Sync runs on this device by fetching blocks through your node's RPC.

web-clean_clipboard = Clear clipboard

web-clipboard_cleared = Clipboard cleared.

web-confirm = Confirm

web-dismiss = Dismiss

web-open_wallet = Open wallet

web-back_to_dashboard = Back to dashboard

web-no_node = Node unavailable — balances may be stale.

errors-what_to_do = What to do:
errors-hint_generic = Check the details and try again. If the problem persists, run kostacon-doctor.
errors-hint_weak_password = Choose a longer passphrase (12+ characters) mixing letters, digits and symbols.
errors-hint_wallet_exists = Pick a different wallet name or unlock the existing wallet.
errors-hint_node = Start a local devnet with "kostacon-devnet up" or run "kostacond --network testnet", then check Settings -> Node URL.
errors-hint_insufficient_funds = Claim test coins from the faucet or reduce the amount.
errors-hint_locked = Unlock the wallet again with your password.
errors-hint_invalid_address = Check that the address starts with kst1 and has no typos.
errors-hint_invalid_mnemonic = Enter a valid 12-24 word BIP39 seed phrase separated by spaces.
errors-hint_invalid_node_url = Use http://127.0.0.1:18081 (local) or another http(s) URL without credentials.
onboarding-node_connected = Node reachable. Create or restore a wallet to continue.
onboarding-connect_button = Use existing / testnet node
onboarding-connect_title = Node connection
onboarding-connect_help = Already running kostacond? Connect to it instead of starting a local devnet. The node URL is configured in Settings (default http://127.0.0.1:18081).
dashboard-faucet = Claim test KST
dashboard-faucet_help = Get test coins from the local faucet (testnet only, no real value).
dashboard-faucet_sent = Test coins requested from the faucet. Balance refreshes in a moment.
dashboard-getting_started = Getting started
dashboard-step_address = Your address: open Receive
dashboard-step_faucet = Claim test KST from the faucet
dashboard-step_send = Make your first transaction: open Send
settings-ui_scale = Interface scale
settings-ui_scale_help = Use 125-200% on high-DPI or 4K displays.
settings-scale_100 = 100%
settings-scale_125 = 125%
settings-scale_150 = 150%
settings-scale_200 = 200%
settings-auto_update = Allow automatic updates
settings-auto_update_help = Lets scheduled "kostacon update auto" install signed releases. Manual update commands still work when unchecked. Use --no-auto-update or KOSTACON_NO_AUTO_UPDATE=1 for a one-off override.
