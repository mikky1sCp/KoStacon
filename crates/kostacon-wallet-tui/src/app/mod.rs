//! Headless interface state machine for the KoStacon Wallet TUI.
//!
//! [`App`] owns the wallet manager, the chain client and every screen's state.
//! It has no terminal dependency: tests drive it with `console::Key` values and
//! call [`App::render`] to obtain an ANSI frame. The terminal loop in
//! [`crate::run`] is a thin wrapper around this API.
//!
//! Sensitive input (passwords, seed phrases, backup passwords) lives only in
//! [`zeroize::Zeroizing`] buffers inside [`TextField`]s, is masked in the
//! rendered frame, and is redacted from `Debug` output. The manager session
//! keeps its own password; this module never logs it.
#![forbid(unsafe_code)]

mod keys;
mod view;

use crate::input::{Form, TextField};
use crate::render::sanitize;
use crate::theme::Palette;
use console::Key;
use kostacon_wallet_core::{
    format_atomic_kst, parse_kst_to_atomic, password_strength, validate_mnemonic,
    validate_new_password, validate_send_with_fee, AddressInfo, ChainClient, Contact, ContactDraft,
    Language, PaymentUri, RpcChainClient, SendReceipt, SettingsPatch, SyncSummary, Theme,
    Translator, ValidatedSend, WalletError, WalletManager, WalletSummary, MAX_PASSWORD_LEN,
    RESTORE_ADDRESS_GAP, SEED_CONFIRM_PHRASE, SEND_CONFIRM_PHRASE,
};
use zeroize::Zeroizing;

/// Number of wallet screens reachable with the 1–8 keys.
pub const SCREEN_COUNT: usize = 8;

/// Phrase the user must type to acknowledge that the seed phrase was saved.
pub const SEED_ACK_PHRASE: &str = "SAVED";

/// Top-level screen. `Onboarding` and `Locked` are modal screens that are shown
/// before any wallet screen is available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Onboarding,
    Locked,
    Dashboard,
    Send,
    Receive,
    History,
    Subaddresses,
    Contacts,
    Settings,
    Help,
}

impl Screen {
    /// Screens reachable with 1–8 and Tab/Shift+Tab.
    pub const MAIN: [Screen; SCREEN_COUNT] = [
        Screen::Dashboard,
        Screen::Send,
        Screen::Receive,
        Screen::History,
        Screen::Subaddresses,
        Screen::Contacts,
        Screen::Settings,
        Screen::Help,
    ];

    pub fn main_index(self) -> Option<usize> {
        Self::MAIN.iter().position(|screen| *screen == self)
    }

    pub fn from_index(index: usize) -> Option<Screen> {
        Self::MAIN.get(index).copied()
    }

    pub fn is_main(self) -> bool {
        self.main_index().is_some()
    }

    /// FTL key for the localized screen name.
    pub fn title_key(self) -> &'static str {
        match self {
            Screen::Onboarding => "nav.onboarding",
            Screen::Locked => "lock.title",
            Screen::Dashboard => "nav.dashboard",
            Screen::Send => "nav.send",
            Screen::Receive => "nav.receive",
            Screen::History => "nav.history",
            Screen::Subaddresses => "nav.subaddresses",
            Screen::Contacts => "nav.contacts",
            Screen::Settings => "nav.settings",
            Screen::Help => "nav.help",
        }
    }
}

/// Onboarding sub-screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingStep {
    Welcome,
    Create,
    /// The wallet was created and is unlocked; the phrase is not visible yet.
    SeedBackup,
    /// The phrase was revealed and must be acknowledged before the dashboard.
    SeedRevealed,
    Restore,
    Import,
}

/// Stage of the send flow. Only `Sent` means a transaction was broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendStage {
    Form,
    Confirm,
    Sent,
}

/// History filter. `Received` includes spent outputs of kind `receive`, while
/// `Spent` selects every owned output that has been spent (either kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryFilter {
    All,
    Received,
    Coinbase,
    Spent,
}

impl HistoryFilter {
    pub const ALL: [HistoryFilter; 4] = [
        HistoryFilter::All,
        HistoryFilter::Received,
        HistoryFilter::Coinbase,
        HistoryFilter::Spent,
    ];

    pub fn next(self) -> Self {
        match self {
            HistoryFilter::All => HistoryFilter::Received,
            HistoryFilter::Received => HistoryFilter::Coinbase,
            HistoryFilter::Coinbase => HistoryFilter::Spent,
            HistoryFilter::Spent => HistoryFilter::All,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            HistoryFilter::All => "history.all",
            HistoryFilter::Received => "history.received",
            HistoryFilter::Coinbase => "history.coinbase",
            HistoryFilter::Spent => "history.spent",
        }
    }

    pub fn matches(self, kind: &str, spent: bool) -> bool {
        match self {
            HistoryFilter::All => true,
            HistoryFilter::Received => kind == "receive",
            HistoryFilter::Coinbase => kind == "coinbase",
            HistoryFilter::Spent => spent,
        }
    }
}

/// A filtered history row exposed to headless callers and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    pub txid: String,
    pub kind: String,
    pub amount_kst: String,
    pub height: u64,
    pub spent: bool,
    pub immature: bool,
}

/// Run-time options that are not persisted (CLI overrides).
#[derive(Clone, Debug, Default)]
pub struct AppOptions {
    /// Node URL passed with `--node`; overrides settings for this run.
    pub node_override: Option<String>,
    /// `--no-color` / `NO_COLOR` override of `settings.color`.
    pub color_override: Option<bool>,
    /// Bearer token used when rebuilding the RPC client after a node change.
    pub rpc_token: Option<kostacon_wallet_core::SecretString>,
    /// True only for the real binary: changing the node URL then rebuilds the
    /// RPC client. Tests with an in-memory chain leave this disabled.
    pub rpc_rebuild_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusKind {
    Info,
    Success,
    Error,
    Working,
}

struct OnboardingState {
    step: OnboardingStep,
    menu_index: usize,
    create: Form,
    backup: Form,
    revealed: Option<Zeroizing<String>>,
    ack: TextField,
    restore: Form,
    import: Form,
    /// v0.5.1 onboarding choice: start a local devnet after creating the
    /// wallet instead of connecting to an existing node. Off by default so
    /// headless tests and existing-node users are unaffected; `d` toggles it.
    start_devnet: bool,
}

impl OnboardingState {
    fn new() -> Self {
        Self {
            step: OnboardingStep::Welcome,
            menu_index: 0,
            create: Form::new(vec![
                TextField::new("onboarding.name", false)
                    .placeholder("main")
                    .max_chars(32),
                TextField::new("onboarding.password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("onboarding.password_confirm", true).max_chars(MAX_PASSWORD_LEN),
            ]),
            backup: Form::new(vec![
                TextField::new("onboarding.seed_confirm", false)
                    .placeholder(SEED_CONFIRM_PHRASE)
                    .max_chars(64),
                TextField::new("onboarding.password", true).max_chars(MAX_PASSWORD_LEN),
            ]),
            revealed: None,
            ack: TextField::new("generate.confirm", false)
                .placeholder(SEED_ACK_PHRASE)
                .max_chars(32),
            restore: Form::new(vec![
                TextField::new("onboarding.name", false)
                    .placeholder("main")
                    .max_chars(32),
                TextField::new("onboarding.mnemonic", true).max_chars(512),
                TextField::new("onboarding.start_height", false)
                    .placeholder("0")
                    .max_chars(20),
                TextField::new("onboarding.passphrase", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("onboarding.password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("onboarding.password_confirm", true).max_chars(MAX_PASSWORD_LEN),
            ]),
            import: Form::new(vec![
                TextField::new("onboarding.name", false)
                    .placeholder("main")
                    .max_chars(32),
                TextField::new("onboarding.backup_file", false).max_chars(512),
                TextField::new("backup.password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("onboarding.password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("onboarding.password_confirm", true).max_chars(MAX_PASSWORD_LEN),
            ]),
            start_devnet: false,
        }
    }
}

struct LockState {
    wallets: Vec<WalletSummary>,
    selected: usize,
    password: TextField,
    editing: bool,
}

impl LockState {
    fn new() -> Self {
        Self {
            wallets: Vec::new(),
            selected: 0,
            password: TextField::new("lock.password", true).max_chars(MAX_PASSWORD_LEN),
            editing: false,
        }
    }
}

struct DashboardState {
    recent_selected: usize,
}

struct SendState {
    form: Form,
    editing: bool,
    stage: SendStage,
    confirm: TextField,
    validated: Option<ValidatedSend>,
    receipt: Option<SendReceipt>,
    picker_open: bool,
    picker_index: usize,
}

impl SendState {
    fn new() -> Self {
        Self {
            form: Form::new(vec![
                TextField::new("send.recipient", false)
                    .placeholder("kst1… / ksub1…")
                    .max_chars(256),
                TextField::new("send.amount", false)
                    .placeholder("0.00")
                    .max_chars(40),
                TextField::new("send.fee", false)
                    .placeholder("0.01")
                    .max_chars(40),
                TextField::new("send.scan_uri", false)
                    .placeholder("kostacon:…")
                    .max_chars(1024),
            ]),
            editing: false,
            stage: SendStage::Form,
            confirm: TextField::new("send.confirm_phrase", false)
                .placeholder(SEND_CONFIRM_PHRASE)
                .max_chars(16),
            validated: None,
            receipt: None,
            picker_open: false,
            picker_index: 0,
        }
    }
}

struct ReceiveState {
    address: Option<AddressInfo>,
    amount_field: TextField,
    amount_atomic: Option<u64>,
    editing_amount: bool,
    ascii: bool,
}

impl ReceiveState {
    fn new() -> Self {
        Self {
            address: None,
            amount_field: TextField::new("receive.amount_optional", false)
                .placeholder("0.00")
                .max_chars(40),
            amount_atomic: None,
            editing_amount: false,
            ascii: false,
        }
    }
}

struct HistoryState {
    filter: HistoryFilter,
    selected: usize,
}

struct SubaddressState {
    items: Vec<AddressInfo>,
    selected: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContactsMode {
    View,
    Form,
    Import,
    Export,
    ConfirmRemove,
}

struct ContactsState {
    items: Vec<Contact>,
    selected: usize,
    mode: ContactsMode,
    form: Form,
    edit_id: Option<u64>,
    import_field: TextField,
    export_json: Option<String>,
    pending_remove: Option<Contact>,
}

impl ContactsState {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            selected: 0,
            mode: ContactsMode::View,
            form: Form::new(vec![
                TextField::new("contacts.name", false).max_chars(64),
                TextField::new("contacts.address", false)
                    .placeholder("kst1… / ksub1…")
                    .max_chars(256),
                TextField::new("contacts.note", false).max_chars(256),
            ]),
            edit_id: None,
            import_field: TextField::new("contacts.import", false).max_chars(4096),
            export_json: None,
            pending_remove: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsMode {
    View,
    EditNode,
    EditAutolock,
    ChangePassword,
}

const SETTINGS_ITEM_COUNT: usize = 8;

struct SettingsState {
    selected: usize,
    mode: SettingsMode,
    field: TextField,
    autolock_field: TextField,
    password_form: Form,
}

impl SettingsState {
    fn new() -> Self {
        Self {
            selected: 0,
            mode: SettingsMode::View,
            field: TextField::new("settings.node", false).max_chars(512),
            autolock_field: TextField::new("settings.autolock", false)
                .placeholder("300")
                .max_chars(20),
            password_form: Form::new(vec![
                TextField::new("settings.current_password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("settings.new_password", true).max_chars(MAX_PASSWORD_LEN),
                TextField::new("settings.password_confirm", true).max_chars(MAX_PASSWORD_LEN),
            ]),
        }
    }
}

struct HelpState {
    scroll: usize,
}

/// The complete, terminal-independent TUI state.
pub struct App {
    mgr: WalletManager,
    chain: Box<dyn ChainClient>,
    translator: Translator,
    screen: Screen,
    status: String,
    status_kind: StatusKind,
    summary: Option<SyncSummary>,
    last_error: Option<String>,
    sync_requested: bool,
    quit: bool,
    options: AppOptions,
    onboarding: OnboardingState,
    lock: LockState,
    dashboard: DashboardState,
    send: SendState,
    receive: ReceiveState,
    history: HistoryState,
    subaddresses: SubaddressState,
    contacts: ContactsState,
    settings: SettingsState,
    help: HelpState,
}

impl App {
    /// Create a headless app with default options (settings drive colour and
    /// the node; the supplied chain client is used as-is).
    pub fn new(mgr: WalletManager, chain: Box<dyn ChainClient>) -> Self {
        Self::with_options(mgr, chain, AppOptions::default())
    }

    /// Create an app with CLI-level options. The manager must already be open.
    pub fn with_options(
        mgr: WalletManager,
        chain: Box<dyn ChainClient>,
        options: AppOptions,
    ) -> Self {
        let translator = Translator::new(mgr.settings().language);
        let mut app = Self {
            mgr,
            chain,
            translator,
            screen: Screen::Dashboard,
            status: String::new(),
            status_kind: StatusKind::Info,
            summary: None,
            last_error: None,
            sync_requested: false,
            quit: false,
            options,
            onboarding: OnboardingState::new(),
            lock: LockState::new(),
            dashboard: DashboardState { recent_selected: 0 },
            send: SendState::new(),
            receive: ReceiveState::new(),
            history: HistoryState {
                filter: HistoryFilter::All,
                selected: 0,
            },
            subaddresses: SubaddressState {
                items: Vec::new(),
                selected: 0,
            },
            contacts: ContactsState::new(),
            settings: SettingsState::new(),
            help: HelpState { scroll: 0 },
        };
        app.boot();
        app
    }

    // ------------------------------------------------------------------
    // Public headless accessors
    // ------------------------------------------------------------------

    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The most recent status/error line (also shown in the TUI status bar).
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Details of the last failed operation, if any. Never contains secrets.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// True when a sync was requested and [`App::tick`] will perform it.
    pub fn sync_pending(&self) -> bool {
        self.sync_requested
    }

    pub fn summary(&self) -> Option<&SyncSummary> {
        self.summary.as_ref()
    }

    pub fn manager(&self) -> &WalletManager {
        &self.mgr
    }

    pub fn settings(&self) -> &kostacon_wallet_core::Settings {
        self.mgr.settings()
    }

    /// Effective colour setting (CLI override wins over persisted settings).
    pub fn color_enabled(&self) -> bool {
        self.effective_color()
    }

    /// Palette for the current theme.
    pub fn palette(&self) -> Palette {
        Palette::for_theme(self.mgr.settings().theme)
    }

    /// Node endpoint currently in use (override, memory chain or RPC client).
    pub fn node_endpoint(&self) -> String {
        if let Some(node) = &self.options.node_override {
            return node.clone();
        }
        self.chain
            .endpoint()
            .map(str::to_string)
            .unwrap_or_else(|| self.mgr.settings().node_url.clone())
    }

    pub fn onboarding_step(&self) -> OnboardingStep {
        self.onboarding.step
    }

    /// The revealed seed phrase, available only in the `SeedRevealed` step.
    pub fn seed_phrase(&self) -> Option<&str> {
        if self.onboarding.step == OnboardingStep::SeedRevealed {
            self.onboarding.revealed.as_deref().map(String::as_str)
        } else {
            None
        }
    }

    /// Feed one character at a time through the normal key path.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.on_key(Key::Char(ch));
        }
    }

    // ------------------------------------------------------------------
    // Boot and screen transitions
    // ------------------------------------------------------------------

    fn boot(&mut self) {
        if self.mgr.is_unlocked() {
            self.screen = Screen::Dashboard;
            self.refresh_all_lists();
            self.request_sync();
            let msg = self.t("wallet.opened");
            self.set_status(StatusKind::Success, msg);
        } else if self
            .mgr
            .list_wallets()
            .is_ok_and(|wallets| wallets.is_empty())
        {
            self.screen = Screen::Onboarding;
            self.onboarding.step = OnboardingStep::Welcome;
            self.onboarding.menu_index = 0;
            let msg = self.t("onboarding.no_wallets");
            self.set_status(StatusKind::Info, msg);
        } else {
            self.screen = Screen::Locked;
            self.refresh_lock();
            let msg = self.t("lock.enter");
            self.set_status(StatusKind::Info, msg);
        }
    }

    pub(crate) fn t(&self, key: &str) -> String {
        self.translator.t(key)
    }

    fn effective_color(&self) -> bool {
        self.options
            .color_override
            .unwrap_or(self.mgr.settings().color)
    }

    fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        let text = sanitize(&text.into());
        self.status = text.trim().to_string();
        self.status_kind = kind;
    }

    fn set_error(&mut self, text: impl Into<String>) {
        let text = sanitize(&text.into());
        self.last_error = Some(text.clone());
        self.status = text.trim().to_string();
        self.status_kind = StatusKind::Error;
    }

    fn refresh_all_lists(&mut self) {
        self.refresh_receive_address();
        self.refresh_subaddresses();
        self.refresh_contacts();
    }

    fn refresh_receive_address(&mut self) {
        if self.mgr.is_unlocked() {
            match self.mgr.current_address() {
                Ok(info) => self.receive.address = Some(info),
                Err(_) => self.receive.address = None,
            }
        }
    }

    fn refresh_subaddresses(&mut self) {
        match self.mgr.addresses() {
            Ok(items) => {
                self.subaddresses.items = items;
                self.clamp_subaddress_selection();
            }
            Err(_) => self.subaddresses.items.clear(),
        }
    }

    fn clamp_subaddress_selection(&mut self) {
        let len = self.subaddresses.items.len();
        if len == 0 {
            self.subaddresses.selected = 0;
        } else if self.subaddresses.selected >= len {
            self.subaddresses.selected = len - 1;
        }
    }

    fn refresh_contacts(&mut self) {
        match self.mgr.contacts() {
            Ok(items) => self.contacts.items = items,
            Err(_) => self.contacts.items.clear(),
        }
        let len = self.contacts.items.len();
        if len == 0 {
            self.contacts.selected = 0;
        } else if self.contacts.selected >= len {
            self.contacts.selected = len - 1;
        }
    }

    fn refresh_lock(&mut self) {
        self.lock.wallets = self.mgr.list_wallets().unwrap_or_default();
        let current = self.mgr.current_wallet_name();
        let default = self.mgr.settings().default_wallet.clone();
        let position = self
            .lock
            .wallets
            .iter()
            .position(|wallet| Some(wallet.name.as_str()) == current.as_deref())
            .or_else(|| {
                self.lock
                    .wallets
                    .iter()
                    .position(|wallet| Some(wallet.name.as_str()) == default.as_deref())
            })
            .unwrap_or(0);
        self.lock.selected = position;
        self.lock.editing = false;
        self.lock.password.clear();
    }

    /// Switch to a wallet screen by index (1–8) or by name. Only works while
    /// unlocked; use the keyboard path for onboarding and lock screens.
    pub fn go_to(&mut self, screen: Screen) {
        if !screen.is_main() || !self.mgr.is_unlocked() {
            return;
        }
        if self.screen == screen {
            self.after_enter_main(screen);
            return;
        }
        if self.screen == Screen::Send && screen != Screen::Send {
            self.reset_send_flow(false);
        }
        self.send.editing = false;
        self.send.picker_open = false;
        self.receive.editing_amount = false;
        self.contacts.mode = ContactsMode::View;
        self.settings.mode = SettingsMode::View;
        self.screen = screen;
        self.after_enter_main(screen);
    }

    fn after_enter_main(&mut self, screen: Screen) {
        match screen {
            Screen::Dashboard => self.request_sync(),
            Screen::Send => {
                if self.summary.is_none() {
                    self.request_sync();
                }
            }
            Screen::Receive => self.refresh_receive_address(),
            Screen::Subaddresses => self.refresh_subaddresses(),
            Screen::Contacts => self.refresh_contacts(),
            _ => {}
        }
    }

    fn next_screen(&mut self, delta: isize) {
        let Some(index) = self.screen.main_index() else {
            return;
        };
        let len = SCREEN_COUNT as isize;
        let next = (index as isize + delta).rem_euclid(len) as usize;
        if let Some(screen) = Screen::from_index(next) {
            self.go_to(screen);
        }
    }

    // ------------------------------------------------------------------
    // Sync, locking and unlock
    // ------------------------------------------------------------------

    /// Ask for a sync. The real loop renders the "syncing" status before
    /// [`App::tick`] performs the blocking node calls.
    fn request_sync(&mut self) {
        if self.mgr.is_unlocked() && self.screen.is_main() {
            self.sync_requested = true;
            let msg = self.t("node.syncing");
            self.set_status(StatusKind::Working, msg);
        }
    }

    /// Perform deferred work: auto-lock expiry and, if requested, a chain sync.
    /// Returns `true` when a sync ran.
    pub fn tick(&mut self) -> bool {
        if self.mgr.expire_if_idle() {
            self.enter_locked(true);
            return false;
        }
        if !self.sync_requested {
            return false;
        }
        if !self.mgr.is_unlocked() || !self.screen.is_main() {
            self.sync_requested = false;
            return false;
        }
        self.sync_requested = false;
        let result = {
            let App { mgr, chain, .. } = self;
            mgr.sync(chain.as_ref())
        };
        match result {
            Ok(summary) => {
                self.summary = Some(summary);
                self.last_error = None;
                let msg = self.t("node.synced");
                self.set_status(StatusKind::Success, msg);
            }
            Err(err) => {
                let human = kostacon_wallet_core::humanize_error(&err);
                self.last_error = Some(sanitize(&human.render()));
                let msg = format!(
                    "{} · {} {}",
                    self.t("node.offline"),
                    human.title,
                    human.hint
                );
                self.set_status(StatusKind::Error, msg);
            }
        }
        true
    }

    /// Request and immediately run a sync (headless helper).
    pub fn sync_now(&mut self) {
        self.request_sync();
        self.tick();
    }

    fn enter_locked(&mut self, auto: bool) {
        self.screen = Screen::Locked;
        self.sync_requested = false;
        self.send.form.clear_all();
        self.send.confirm.clear();
        self.reset_send_flow(true);
        self.receive.editing_amount = false;
        self.receive.amount_field.clear();
        self.contacts.mode = ContactsMode::View;
        self.contacts.pending_remove = None;
        self.settings.mode = SettingsMode::View;
        self.settings.password_form.clear_all();
        self.refresh_lock();
        let msg = if auto {
            self.t("lock.auto_locked")
        } else {
            self.t("wallet.locked")
        };
        self.set_status(StatusKind::Info, msg);
    }

    fn reset_send_flow(&mut self, clear_form: bool) {
        self.send.stage = SendStage::Form;
        self.send.validated = None;
        self.send.receipt = None;
        self.send.editing = false;
        self.send.picker_open = false;
        self.send.confirm.clear();
        if clear_form {
            self.send.form.clear_all();
        }
    }

    /// Lock the wallet now (the `l` key and Settings → Lock wallet now).
    pub fn lock_now(&mut self) {
        let _ = self.mgr.lock();
        self.enter_locked(false);
    }

    /// Unlock the selected wallet. Used by the lock screen and tests.
    pub fn unlock_with_password(&mut self, password: &str) -> Result<(), String> {
        if self.screen != Screen::Locked && self.mgr.is_unlocked() {
            return Ok(());
        }
        if self.lock.wallets.is_empty() {
            self.refresh_lock();
        }
        let Some(name) = self
            .lock
            .wallets
            .get(self.lock.selected)
            .map(|wallet| wallet.name.clone())
        else {
            let msg = self.t("wallet.not_found");
            self.set_error(msg.clone());
            return Err(msg);
        };
        match self.mgr.unlock(&name, password) {
            Ok(_) => {
                self.lock.password.clear();
                self.lock.editing = false;
                self.enter_dashboard_with("wallet.unlocked");
                Ok(())
            }
            Err(err) => {
                let msg = if matches!(err, WalletError::InvalidPassword) {
                    self.t("lock.incorrect")
                } else {
                    sanitize(&err.to_string())
                };
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Start the one-command local devnet for the freshly created wallet when
    /// the user chose it on the onboarding welcome screen. Best effort: a
    /// failure leaves the wallet usable with the configured node URL.
    fn maybe_start_local_devnet(&mut self) {
        let enabled = self.onboarding.start_devnet;
        self.onboarding.start_devnet = false;
        if !enabled || !self.options.rpc_rebuild_enabled {
            return;
        }
        let Ok(address) = self.mgr.current_address() else {
            return;
        };
        let dir = kostacon_devnet::default_devnet_dir();
        match kostacon_devnet::ensure_local_node(
            &dir,
            "127.0.0.1:18080",
            "127.0.0.1:18081",
            None,
            Some(&address.address),
            20,
        ) {
            Ok(info) => {
                let _ = self.set_node_url(&info.rpc_url);
                let msg = format!(
                    "Local devnet started: {} (height {}). Faucet: kostacon-devnet faucet {}",
                    info.rpc_url, info.height, info.address
                );
                self.set_status(StatusKind::Success, msg);
            }
            Err(err) => {
                let hint = kostacon_wallet_core::humanize_message(&err.to_string());
                self.last_error = Some(sanitize(&hint.render()));
            }
        }
    }

    fn enter_dashboard_with(&mut self, status_key: &str) {
        self.maybe_start_local_devnet();
        self.onboarding.step = OnboardingStep::Welcome;
        self.onboarding.revealed = None;
        self.onboarding.create.clear_all();
        self.onboarding.backup.clear_all();
        self.onboarding.restore.clear_all();
        self.onboarding.import.clear_all();
        self.onboarding.ack.clear();
        self.onboarding.menu_index = 0;
        self.lock.password.clear();
        self.lock.editing = false;
        self.screen = Screen::Dashboard;
        self.refresh_all_lists();
        self.request_sync();
        let msg = self.t(status_key);
        self.set_status(StatusKind::Success, msg);
    }

    // ------------------------------------------------------------------
    // Onboarding actions
    // ------------------------------------------------------------------

    fn start_onboarding_form(&mut self, step: OnboardingStep) {
        let form = match step {
            OnboardingStep::Create => &mut self.onboarding.create,
            OnboardingStep::Restore => &mut self.onboarding.restore,
            OnboardingStep::Import => &mut self.onboarding.import,
            OnboardingStep::SeedBackup => &mut self.onboarding.backup,
            _ => return,
        };
        form.clear_all();
        self.onboarding.step = step;
        self.last_error = None;
    }

    fn submit_onboarding_create(&mut self) {
        let name = self.onboarding.create.fields[0].value().trim().to_string();
        let password = Zeroizing::new(self.onboarding.create.fields[1].value().to_string());
        let confirm = Zeroizing::new(self.onboarding.create.fields[2].value().to_string());
        if password.as_str() != confirm.as_str() {
            let msg = self.t("onboarding.mismatch");
            self.set_error(msg);
            self.onboarding.create.set_focus(2);
            return;
        }
        if let Err(err) = validate_new_password(&password) {
            self.set_error(err.message);
            self.onboarding.create.set_focus(1);
            return;
        }
        match self.mgr.create_wallet(&name, password.as_str()) {
            Ok(_) => {
                self.onboarding.create.clear_all();
                self.onboarding.backup.clear_all();
                self.onboarding.step = OnboardingStep::SeedBackup;
                let msg = self.t("wallet.created");
                self.set_status(StatusKind::Success, msg);
            }
            Err(err) => {
                self.set_error(err.to_string());
                self.onboarding.create.set_focus(0);
            }
        }
    }

    fn submit_onboarding_restore(&mut self) {
        let name = self.onboarding.restore.fields[0].value().trim().to_string();
        let mnemonic = Zeroizing::new(self.onboarding.restore.fields[1].value().to_string());
        let start_height_text = self.onboarding.restore.fields[2].value().trim().to_string();
        let passphrase = Zeroizing::new(self.onboarding.restore.fields[3].value().to_string());
        let password = Zeroizing::new(self.onboarding.restore.fields[4].value().to_string());
        let confirm = Zeroizing::new(self.onboarding.restore.fields[5].value().to_string());
        if password.as_str() != confirm.as_str() {
            let msg = self.t("onboarding.mismatch");
            self.set_error(msg);
            self.onboarding.restore.set_focus(5);
            return;
        }
        if let Err(err) = validate_mnemonic(&mnemonic) {
            self.set_error(err.message);
            self.onboarding.restore.set_focus(1);
            return;
        }
        let start_height = if start_height_text.is_empty() {
            0
        } else {
            match start_height_text.parse::<u64>() {
                Ok(height) => height,
                Err(_) => {
                    let msg = "start height must be a non-negative integer".to_string();
                    self.set_error(msg);
                    self.onboarding.restore.set_focus(2);
                    return;
                }
            }
        };
        if let Err(err) = validate_new_password(&password) {
            self.set_error(err.message);
            self.onboarding.restore.set_focus(4);
            return;
        }
        match self.mgr.restore_from_mnemonic(
            &name,
            &mnemonic,
            &passphrase,
            start_height,
            password.as_str(),
            RESTORE_ADDRESS_GAP,
        ) {
            Ok(_) => {
                self.onboarding.restore.clear_all();
                self.enter_dashboard_with("wallet.restored");
            }
            Err(err) => {
                self.set_error(err.to_string());
                self.onboarding.restore.set_focus(0);
            }
        }
    }

    fn submit_onboarding_import(&mut self) {
        let name = self.onboarding.import.fields[0].value().trim().to_string();
        let path = self.onboarding.import.fields[1].value().trim().to_string();
        let backup_password = Zeroizing::new(self.onboarding.import.fields[2].value().to_string());
        let password = Zeroizing::new(self.onboarding.import.fields[3].value().to_string());
        let confirm = Zeroizing::new(self.onboarding.import.fields[4].value().to_string());
        if password.as_str() != confirm.as_str() {
            let msg = self.t("onboarding.mismatch");
            self.set_error(msg);
            self.onboarding.import.set_focus(4);
            return;
        }
        if let Err(err) = validate_new_password(&password) {
            self.set_error(err.message);
            self.onboarding.import.set_focus(3);
            return;
        }
        let backup_json = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                let msg = format!("cannot read backup file: {err}");
                self.set_error(msg);
                self.onboarding.import.set_focus(1);
                return;
            }
        };
        match self
            .mgr
            .import_backup(&name, &backup_json, &backup_password, password.as_str())
        {
            Ok(_) => {
                self.onboarding.import.clear_all();
                self.enter_dashboard_with("backup.restored");
            }
            Err(err) => {
                self.set_error(err.to_string());
                self.onboarding.import.set_focus(2);
            }
        }
    }

    fn try_reveal_seed(&mut self, phrase: &str, password: &str) -> Result<(), String> {
        if self.onboarding.step != OnboardingStep::SeedBackup {
            let msg = "the seed phrase can only be revealed during backup".to_string();
            self.set_error(msg.clone());
            return Err(msg);
        }
        if phrase.trim() != SEED_CONFIRM_PHRASE {
            let msg = format!("type '{SEED_CONFIRM_PHRASE}' exactly to reveal the seed phrase");
            self.set_error(msg.clone());
            return Err(msg);
        }
        match self.mgr.seed_export(password, phrase) {
            Ok(export) => {
                let mnemonic = export.mnemonic().unwrap_or_default().to_string();
                self.onboarding.revealed = Some(Zeroizing::new(mnemonic));
                self.onboarding.backup.clear_all();
                self.onboarding.ack.clear();
                self.onboarding.step = OnboardingStep::SeedRevealed;
                let msg = self.t("backup.seed_done");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(WalletError::InvalidPassword) => {
                let msg = self.t("lock.incorrect");
                self.set_error(msg.clone());
                Err(msg)
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Headless helper: reveal the phrase with the exact confirmation phrase and
    /// the wallet password. Mirrors the gated `SHOW SEED` form.
    pub fn reveal_seed_with(&mut self, phrase: &str, password: &str) -> Result<(), String> {
        self.try_reveal_seed(phrase, password)
    }

    fn try_ack_seed(&mut self, ack: &str) -> Result<(), String> {
        if self.onboarding.step != OnboardingStep::SeedRevealed {
            let msg = "no seed phrase is awaiting acknowledgement".to_string();
            self.set_error(msg.clone());
            return Err(msg);
        }
        if !ack.trim().eq_ignore_ascii_case(SEED_ACK_PHRASE) {
            let msg = format!("type '{SEED_ACK_PHRASE}' to confirm that you saved the seed phrase");
            self.set_error(msg.clone());
            return Err(msg);
        }
        self.onboarding.revealed = None;
        self.onboarding.ack.clear();
        self.enter_dashboard_with("wallet.created");
        Ok(())
    }

    /// Headless helper: acknowledge the revealed seed phrase with `SAVED`.
    pub fn acknowledge_seed_with(&mut self, ack: &str) -> Result<(), String> {
        self.try_ack_seed(ack)
    }

    // ------------------------------------------------------------------
    // Send actions
    // ------------------------------------------------------------------

    /// Fill the send form (recipient, amount, optional fee) for headless use.
    pub fn fill_send_form(&mut self, recipient: &str, amount_kst: &str, fee_kst: &str) {
        if self.send.stage != SendStage::Form {
            self.reset_send_flow(false);
        }
        self.send.form.fields[0].set_value(recipient.trim());
        self.send.form.fields[1].set_value(amount_kst.trim());
        self.send.form.fields[2].set_value(fee_kst.trim());
        self.send.form.fields[3].clear();
        self.send.form.set_focus(0);
        self.send.editing = true;
        self.send.picker_open = false;
    }

    pub fn send_stage(&self) -> SendStage {
        self.send.stage
    }

    pub fn send_receipt(&self) -> Option<&SendReceipt> {
        self.send.receipt.as_ref()
    }

    pub fn send_available_atomic(&self) -> u64 {
        self.summary
            .as_ref()
            .map(|summary| summary.balance.available)
            .unwrap_or(0)
    }

    /// Validate the filled send form. On success the flow moves to the
    /// `Confirm` stage; nothing is broadcast by this call.
    pub fn submit_send_form(&mut self) {
        if self.send.stage != SendStage::Form {
            return;
        }
        let recipient = self.send.form.fields[0].value().trim().to_string();
        let amount = self.send.form.fields[1].value().trim().to_string();
        let fee = self.send.form.fields[2].value().trim().to_string();
        let available = self.send_available_atomic();
        match validate_send_with_fee(
            &recipient,
            &amount,
            if fee.is_empty() {
                None
            } else {
                Some(fee.as_str())
            },
            available,
        ) {
            Ok(validated) => {
                self.send.validated = Some(validated);
                self.send.stage = SendStage::Confirm;
                self.send.editing = false;
                self.send.confirm.clear();
                let msg = self.t("send.pending");
                self.set_status(StatusKind::Info, msg);
            }
            Err(err) => {
                let focus = match err.field {
                    kostacon_wallet_core::Field::Address => 0,
                    kostacon_wallet_core::Field::Amount => 1,
                    kostacon_wallet_core::Field::Fee => 2,
                    _ => self.send.form.focus,
                };
                self.send.form.set_focus(focus);
                self.send.editing = true;
                self.set_error(err.message);
            }
        }
    }

    /// Confirm and broadcast a pending send. The phrase must be exactly
    /// `SEND`; Enter alone never reaches this function.
    pub fn confirm_send_phrase(&mut self, phrase: &str) -> Result<SendReceipt, String> {
        if self.send.stage != SendStage::Confirm {
            let msg = "there is no send awaiting confirmation".to_string();
            self.set_error(msg.clone());
            return Err(msg);
        }
        if phrase.trim() != SEND_CONFIRM_PHRASE {
            let msg = self.t("send.confirm_phrase");
            self.set_error(msg.clone());
            return Err(msg);
        }
        let Some(validated) = self.send.validated.clone() else {
            let msg = "there is no validated send awaiting confirmation".to_string();
            self.set_error(msg.clone());
            return Err(msg);
        };
        let result = {
            let App { mgr, chain, .. } = self;
            mgr.send_transaction(
                chain.as_ref(),
                &validated.address,
                validated.amount_atomic,
                Some(validated.fee_atomic),
                phrase,
            )
        };
        match result {
            Ok(receipt) => {
                self.send.receipt = Some(receipt.clone());
                self.send.stage = SendStage::Sent;
                self.send.confirm.clear();
                self.send.validated = None;
                let msg = self.t("send.success");
                self.set_status(StatusKind::Success, msg);
                self.request_sync();
                Ok(receipt)
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Parse a `kostacon:` payment URI and fill recipient and amount.
    pub fn apply_send_uri(&mut self, uri: &str) -> Result<(), String> {
        match PaymentUri::parse(uri) {
            Ok(parsed) => {
                self.send.form.fields[0].set_value(&parsed.address);
                if let Some(amount) = parsed.amount_atomic {
                    self.send.form.fields[1].set_value(&format_atomic_kst(amount));
                }
                self.send.form.fields[3].clear();
                self.send.form.set_focus(1);
                self.send.editing = true;
                let msg = self.t("send.apply_uri");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    // ------------------------------------------------------------------
    // Receive / subaddress actions
    // ------------------------------------------------------------------

    /// Current receive URI, derived from the current address and optional
    /// requested amount.
    pub fn receive_uri(&self) -> Option<String> {
        let address = self.receive.address.as_ref()?;
        let uri = PaymentUri::receive(&address.address, self.receive.amount_atomic).ok()?;
        Some(uri.to_uri())
    }

    pub fn receive_address(&self) -> Option<&str> {
        self.receive
            .address
            .as_ref()
            .map(|info| info.address.as_str())
    }

    pub fn receive_amount_atomic(&self) -> Option<u64> {
        self.receive.amount_atomic
    }

    /// Toggle the QR renderer between ANSI half blocks and plain ASCII.
    pub fn toggle_qr_ascii(&mut self) {
        self.receive.ascii = !self.receive.ascii;
    }

    /// Create a subaddress and make it the current receiving address.
    pub fn new_subaddress(&mut self) -> Result<AddressInfo, String> {
        match self.mgr.new_subaddress() {
            Ok(info) => {
                self.refresh_subaddresses();
                if let Some(position) = self
                    .subaddresses
                    .items
                    .iter()
                    .position(|entry| entry.index == info.index)
                {
                    self.subaddresses.selected = position;
                }
                self.receive.address = Some(info.clone());
                let msg = self.t("receive.new_subaddress");
                self.set_status(StatusKind::Success, msg);
                Ok(info)
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn subaddresses(&self) -> Vec<AddressInfo> {
        self.subaddresses.items.clone()
    }

    pub fn selected_subaddress(&self) -> Option<AddressInfo> {
        self.subaddresses
            .items
            .get(self.subaddresses.selected)
            .cloned()
    }

    // ------------------------------------------------------------------
    // History
    // ------------------------------------------------------------------

    pub fn set_history_filter(&mut self, filter: HistoryFilter) {
        self.history.filter = filter;
        self.history.selected = 0;
    }

    pub fn history_filter(&self) -> HistoryFilter {
        self.history.filter
    }

    fn history_rows_for(&self, filter: HistoryFilter) -> Vec<HistoryRow> {
        let Some(summary) = &self.summary else {
            return Vec::new();
        };
        let next_height = summary.height.saturating_add(1);
        summary
            .history
            .iter()
            .filter(|record| filter.matches(&record.kind, record.spent))
            .map(|record| HistoryRow {
                txid: record.txid.clone(),
                kind: record.kind.clone(),
                amount_kst: record.amount_kst.clone(),
                height: record.height,
                spent: record.spent,
                immature: record.unlock_height > next_height,
            })
            .collect()
    }

    /// Filtered rows for the current history filter (newest ordering is not
    /// applied here; the list follows chain scan order).
    pub fn visible_history(&self) -> Vec<HistoryRow> {
        self.visible_history_for(self.history.filter)
    }

    /// Filtered history rows for an explicit filter, without changing the
    /// current history-screen selection.
    pub fn visible_history_for(&self, filter: HistoryFilter) -> Vec<HistoryRow> {
        self.history_rows_for(filter)
    }

    // ------------------------------------------------------------------
    // Contacts
    // ------------------------------------------------------------------

    pub fn contacts(&self) -> Vec<Contact> {
        self.contacts.items.clone()
    }

    pub fn contacts_mode(&self) -> &'static str {
        match self.contacts.mode {
            ContactsMode::View => "view",
            ContactsMode::Form => "form",
            ContactsMode::Import => "import",
            ContactsMode::Export => "export",
            ContactsMode::ConfirmRemove => "confirm_remove",
        }
    }

    /// Add a contact through the manager's address book and refresh the list.
    pub fn add_contact(
        &mut self,
        name: &str,
        address: &str,
        note: &str,
    ) -> Result<Contact, String> {
        let draft = ContactDraft {
            name: name.to_string(),
            address: address.to_string(),
            note: note.to_string(),
        };
        match self.mgr.contacts_add(&draft) {
            Ok(contact) => {
                self.refresh_contacts();
                if let Some(position) = self
                    .contacts
                    .items
                    .iter()
                    .position(|item| item.id == contact.id)
                {
                    self.contacts.selected = position;
                }
                self.contacts.mode = ContactsMode::View;
                let msg = self.t("contacts.saved");
                self.set_status(StatusKind::Success, msg);
                Ok(contact)
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Remove a contact by id.
    pub fn remove_contact(&mut self, id: u64) -> Result<Contact, String> {
        match self.mgr.contacts_remove(id) {
            Ok(contact) => {
                self.refresh_contacts();
                self.contacts.mode = ContactsMode::View;
                self.contacts.pending_remove = None;
                let msg = self.t("contacts.removed");
                self.set_status(StatusKind::Success, msg);
                Ok(contact)
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    fn submit_contact_form(&mut self) {
        let name = self.contacts.form.fields[0].value().trim().to_string();
        let address = self.contacts.form.fields[1].value().trim().to_string();
        let note = self.contacts.form.fields[2].value().trim().to_string();
        let draft = ContactDraft {
            name: name.clone(),
            address,
            note,
        };
        let result = match self.contacts.edit_id {
            Some(id) => self.mgr.contacts_edit(id, &draft).map(|_| id),
            None => self.mgr.contacts_add(&draft).map(|contact| contact.id),
        };
        match result {
            Ok(id) => {
                self.contacts.form.clear_all();
                self.contacts.edit_id = None;
                self.contacts.mode = ContactsMode::View;
                self.refresh_contacts();
                if let Some(position) = self.contacts.items.iter().position(|item| item.id == id) {
                    self.contacts.selected = position;
                }
                let msg = self.t("contacts.saved");
                self.set_status(StatusKind::Success, msg);
            }
            Err(err) => {
                self.set_error(err.to_string());
            }
        }
    }

    fn start_contact_edit(&mut self) {
        let Some(contact) = self.contacts.items.get(self.contacts.selected).cloned() else {
            let msg = self.t("contacts.empty");
            self.set_status(StatusKind::Info, msg);
            return;
        };
        self.contacts.form.fields[0].set_value(&contact.name);
        self.contacts.form.fields[1].set_value(&contact.address);
        self.contacts.form.fields[2].set_value(&contact.note);
        self.contacts.form.set_focus(0);
        self.contacts.edit_id = Some(contact.id);
        self.contacts.mode = ContactsMode::Form;
    }

    // ------------------------------------------------------------------
    // Settings actions
    // ------------------------------------------------------------------

    pub fn set_language(&mut self, language: Language) -> Result<(), String> {
        let patch = SettingsPatch {
            language: Some(language),
            ..SettingsPatch::default()
        };
        match self.mgr.update_settings(&patch) {
            Ok(settings) => {
                self.translator.set_language(settings.language);
                let msg = self.t("settings.saved");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn set_theme(&mut self, theme: Theme) -> Result<(), String> {
        match self.mgr.set_theme(theme) {
            Ok(()) => {
                let msg = self.t("settings.saved");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn set_autolock_secs(&mut self, secs: u64) -> Result<(), String> {
        match self.mgr.set_autolock_secs(secs) {
            Ok(()) => {
                let msg = self.t("settings.saved");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn set_color(&mut self, enabled: bool) -> Result<(), String> {
        let patch = SettingsPatch {
            color: Some(enabled),
            ..SettingsPatch::default()
        };
        match self.mgr.update_settings(&patch) {
            Ok(_) => {
                let msg = self.t("settings.saved");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = sanitize(&err.to_string());
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Save a new node URL. In the real binary this also rebuilds the RPC
    /// client (unless `--node` overrides it for this run).
    pub fn set_node_url(&mut self, url: &str) -> Result<(), String> {
        let url = url.trim().to_string();
        let rebuild = self.options.rpc_rebuild_enabled && self.options.node_override.is_none();
        let client = if rebuild {
            match RpcChainClient::new(&url, self.options.rpc_token.clone()) {
                Ok(client) => Some(client),
                Err(err) => {
                    let msg = sanitize(&err.to_string());
                    self.set_error(msg.clone());
                    return Err(msg);
                }
            }
        } else {
            None
        };
        if let Err(err) = self.mgr.set_node_url(&url) {
            let msg = sanitize(&err.to_string());
            self.set_error(msg.clone());
            return Err(msg);
        }
        let rebuilt = if let Some(client) = client {
            self.chain = Box::new(client);
            true
        } else {
            false
        };
        let msg = self.t("settings.saved");
        self.set_status(StatusKind::Success, msg);
        if rebuilt {
            self.request_sync();
        }
        Ok(())
    }

    /// Change the wallet password. The manager verifies the current password
    /// and enforces the new-password policy.
    pub fn change_password(&mut self, current: &str, new: &str) -> Result<(), String> {
        match self.mgr.change_password(current, new) {
            Ok(()) => {
                self.settings.password_form.clear_all();
                self.settings.mode = SettingsMode::View;
                let msg = self.t("settings.password_changed");
                self.set_status(StatusKind::Success, msg);
                Ok(())
            }
            Err(err) => {
                let msg = if matches!(err, WalletError::InvalidPassword) {
                    self.t("lock.incorrect")
                } else {
                    sanitize(&err.to_string())
                };
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    /// Ask the node for its height to verify connectivity.
    pub fn test_connection(&mut self) -> Result<u64, String> {
        match self.chain.height() {
            Ok(height) => {
                let ok = self.t("settings.test_ok");
                let msg = format!("{ok} ({height})");
                self.set_status(StatusKind::Success, msg);
                Ok(height)
            }
            Err(err) => {
                let failed = self.t("settings.test_failed");
                let msg = format!("{failed}: {}", sanitize(&err.to_string()));
                self.set_error(msg.clone());
                Err(msg)
            }
        }
    }

    // ------------------------------------------------------------------
    // Helpers shared with the key handler
    // ------------------------------------------------------------------

    fn password_strength_hint(&self, password: &str) -> Option<(u8, String, String)> {
        if password.is_empty() {
            return None;
        }
        let strength = password_strength(password);
        let feedback = strength.feedback.first().cloned().unwrap_or_default();
        Some((
            strength.score,
            strength.label.as_str().to_string(),
            feedback,
        ))
    }

    /// Small helper used by the receive form.
    fn apply_receive_amount(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            self.receive.amount_atomic = None;
            self.receive.editing_amount = false;
            let msg = self.t("receive.title");
            self.set_status(StatusKind::Info, msg);
            return;
        }
        match parse_kst_to_atomic(text) {
            Ok(0) => {
                let msg = "amount must be greater than zero".to_string();
                self.set_error(msg);
            }
            Ok(amount) => {
                self.receive.amount_atomic = Some(amount);
                self.receive.editing_amount = false;
                let msg = self.t("receive.invoice");
                self.set_status(StatusKind::Success, msg);
            }
            Err(message) => {
                self.set_error(message);
            }
        }
    }
}

#[cfg(test)]
mod tests;
