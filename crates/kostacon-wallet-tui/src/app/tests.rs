//! Unit tests for the headless app, keyboard routing and state transitions.
//! These tests use temporary directories and the deterministic in-memory chain;
//! no terminal is required.

use super::*;
use crate::render::{strip_ansi, visible_width};
use console::Key;
use kostacon_wallet_core::{
    ChainClient, Language, MemoryChain, Theme, Translator, WalletError, WalletManager,
    SEED_CONFIRM_PHRASE,
};
use tempfile::TempDir;

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";

fn en() -> Translator {
    Translator::new(Language::En)
}

fn ru() -> Translator {
    Translator::new(Language::Ru)
}

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("invalid hex digit"),
    }
}

fn seed_from_hex(hex: &str) -> [u8; 32] {
    let bytes = hex.as_bytes();
    assert_eq!(bytes.len(), 64);
    let mut seed = [0u8; 32];
    for (index, slot) in seed.iter_mut().enumerate() {
        *slot = (nibble(bytes[index * 2]) << 4) | nibble(bytes[index * 2 + 1]);
    }
    seed
}

fn create_manager(dir: &TempDir) -> WalletManager {
    WalletManager::open(dir.path().join("data")).unwrap()
}

/// A wallet created by the manager plus a memory chain that pays its address 0.
fn funded_app() -> (TempDir, App, MemoryChain) {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = create_manager(&dir);
    mgr.create_wallet("main", PASSWORD).unwrap();
    let export = mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE).unwrap();
    let seed = seed_from_hex(export.seed_hex());
    let chain = MemoryChain::from_seed(seed, 20);
    let mut app = App::new(mgr, Box::new(chain.clone()));
    assert!(app.tick(), "boot should have requested a sync");
    (dir, app, chain)
}

/// An empty data directory: the app must start on the welcome screen.
fn onboarding_app() -> (TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let mgr = create_manager(&dir);
    let chain = MemoryChain::from_seed([9u8; 32], 0);
    (dir, App::new(mgr, Box::new(chain)))
}

fn assert_frame_shape(frame: &str, width: usize, height: usize) {
    let lines: Vec<&str> = frame.split('\n').collect();
    assert_eq!(
        lines.len(),
        height,
        "frame must have exactly {height} lines"
    );
    for (index, line) in lines.iter().enumerate() {
        let plain = strip_ansi(line);
        assert_eq!(
            visible_width(&plain),
            width,
            "line {index} is not {width} cells wide: {plain:?}"
        );
    }
}

fn backspace_n(app: &mut App, count: usize) {
    for _ in 0..count {
        app.on_key(Key::Backspace);
    }
}

struct OfflineChain;

impl ChainClient for OfflineChain {
    fn height(&self) -> Result<u64, WalletError> {
        Err(WalletError::Chain("simulated node outage".to_string()))
    }

    fn block(&self, _height: u64) -> Result<kostacon_core::types::Block, WalletError> {
        Err(WalletError::Chain("simulated node outage".to_string()))
    }

    fn send_raw_transaction(
        &self,
        _tx: &kostacon_core::types::Transaction,
    ) -> Result<String, WalletError> {
        Err(WalletError::Chain("simulated node outage".to_string()))
    }
}

#[test]
fn keyboard_navigation_uses_tabs_numbers_help_and_quit() {
    let (_dir, mut app, _chain) = funded_app();
    assert_eq!(app.screen(), Screen::Dashboard);

    let sequence = [
        (Key::Tab, Screen::Send),
        (Key::Char('3'), Screen::Receive),
        (Key::BackTab, Screen::Send),
        (Key::Char('8'), Screen::Help),
        (Key::Escape, Screen::Dashboard),
        (Key::Char('?'), Screen::Help),
        (Key::Char('7'), Screen::Settings),
        (Key::Char('1'), Screen::Dashboard),
        (Key::Char('5'), Screen::Subaddresses),
        (Key::Char('4'), Screen::History),
        (Key::Char('6'), Screen::Contacts),
        (Key::Char('2'), Screen::Send),
    ];
    for (key, expected) in sequence {
        app.on_key(key);
        assert_eq!(app.screen(), expected);
    }
    assert!(!app.quit_requested());
    app.on_key(Key::Char('q'));
    assert!(app.quit_requested());
}

#[test]
fn dashboard_frame_shows_balance_and_fills_the_terminal() {
    let (_dir, mut app, _chain) = funded_app();
    let summary = app.summary().cloned().expect("sync produced a summary");
    assert!(summary.balance.total > 0);
    assert!(summary.balance.available > 0, "funds should be spendable");

    let frame = app.render(100, 30);
    assert_frame_shape(&frame, 100, 30);
    let plain = strip_ansi(&frame);
    assert!(plain.contains(&en().t("nav.dashboard")));
    assert!(plain.contains(&format_atomic_kst(summary.balance.total)));
    assert!(plain.contains(&en().t("dashboard.node")));
    assert!(plain.contains("r refresh"));
    assert!(plain.contains("q quit"));
    // The old balance must not be shown when there is no summary yet.
    let fresh_dir = tempfile::tempdir().unwrap();
    let mut mgr = create_manager(&fresh_dir);
    mgr.create_wallet("main", PASSWORD).unwrap();
    let mut unsynced = App::new(mgr, Box::new(MemoryChain::from_seed([3u8; 32], 0)));
    let frame = unsynced.render(100, 30);
    assert!(strip_ansi(&frame).contains(&en().t("web.no_node")));
}

#[test]
fn every_screen_renders_with_exact_dimensions_in_both_themes() {
    let (_dir, mut app, _chain) = funded_app();
    for theme in [Theme::Dark, Theme::Light] {
        app.set_theme(theme).unwrap();
        for screen in Screen::MAIN {
            app.go_to(screen);
            assert_eq!(app.screen(), screen);
            for (width, height) in [(120usize, 50usize), (80, 24), (41, 13)] {
                let frame = app.render(width as u16, height as u16);
                assert_frame_shape(&frame, width, height);
            }
        }
    }
}

#[test]
fn colour_can_be_disabled_and_no_escape_sequence_is_emitted() {
    let (_dir, mut app, _chain) = funded_app();
    app.set_color(false).unwrap();
    app.go_to(Screen::Dashboard);
    let frame = app.render(80, 24);
    assert!(!frame.contains('\x1b'), "plain mode must not emit ANSI");
    assert_frame_shape(&frame, 80, 24);
    app.go_to(Screen::Receive);
    // The ASCII renderer uses two characters per module and needs a taller
    // window than the ANSI half-block renderer.
    let frame = app.render(140, 80);
    assert!(!frame.contains('\x1b'));
    assert!(frame.contains("##"), "QR falls back to the ASCII renderer");
    app.set_color(true).unwrap();
    app.go_to(Screen::Dashboard);
    assert!(app.render(80, 24).contains('\x1b'));
}

#[test]
fn locked_screen_masks_passwords_and_unlocks_with_the_right_password() {
    let (_dir, mut app, _chain) = funded_app();
    app.on_key(Key::Char('l'));
    assert_eq!(app.screen(), Screen::Locked);
    assert!(!app.manager().is_unlocked());
    let frame = app.render(100, 20);
    assert!(!strip_ansi(&frame).contains(PASSWORD));

    app.on_key(Key::Enter);
    app.type_text("Wrong-Password-1!");
    let masked = app.render(100, 24);
    assert!(!masked.contains("Wrong-Password-1!"));
    assert!(!strip_ansi(&masked).contains("Wrong-Password-1!"));
    assert!(strip_ansi(&masked).contains('•'));
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Locked);
    assert_eq!(app.status(), en().t("lock.incorrect"));
    assert!(!app.manager().is_unlocked());

    app.type_text(PASSWORD);
    let frame = app.render(100, 24);
    assert!(!frame.contains(PASSWORD));
    assert!(strip_ansi(&frame).contains('•'));
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Dashboard);
    assert!(app.manager().is_unlocked());
    app.tick();
    assert!(app.summary().is_some());
}

#[test]
fn onboarding_create_validates_and_gates_seed_reveal_and_acknowledgement() {
    let (_dir, mut app) = onboarding_app();
    assert_eq!(app.screen(), Screen::Onboarding);
    assert_eq!(app.onboarding_step(), OnboardingStep::Welcome);
    let welcome = strip_ansi(&app.render(100, 34));
    assert!(welcome.contains(&en().t("onboarding.welcome")));
    let seed_intro = en().t("onboarding.seed_intro");
    assert!(welcome.contains(&seed_intro[..40]));

    // Welcome -> Create.
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::Create);

    // A weak password is rejected and nothing is written.
    app.type_text("main");
    app.on_key(Key::Tab);
    app.type_text("short");
    app.on_key(Key::Tab);
    app.type_text("short");
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::Create);
    assert!(app.manager().list_wallets().unwrap().is_empty());

    // The weak-password error focused the password field (1). Clear both
    // password fields, then return to field 1 with Shift+Tab.
    backspace_n(&mut app, "short".chars().count());
    app.on_key(Key::Tab);
    backspace_n(&mut app, "short".chars().count());
    app.on_key(Key::BackTab);

    // Mismatched strong passwords are rejected.
    app.type_text(PASSWORD);
    app.on_key(Key::Tab);
    app.type_text("Different-Password-99!");
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::Create);
    assert_eq!(app.status(), en().t("onboarding.mismatch"));
    let create_frame = app.render(110, 44);
    assert!(!create_frame.contains(PASSWORD));
    assert!(!create_frame.contains("Different-Password-99!"));

    // Correct the confirmation and create the wallet.
    backspace_n(&mut app, "Different-Password-99!".chars().count());
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.screen(), Screen::Onboarding);
    assert!(app.manager().is_unlocked());
    assert_eq!(app.manager().list_wallets().unwrap().len(), 1);
    assert_eq!(app.seed_phrase(), None, "phrase is hidden before SHOW SEED");
    let before = strip_ansi(&app.render(110, 50));
    assert!(before.contains(&en().t("onboarding.seed_confirm_hint")));
    assert!(!before.contains(PASSWORD));

    // Reveal requires the exact phrase and the password.
    assert!(app.reveal_seed_with("show seed", PASSWORD).is_err());
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert!(app
        .reveal_seed_with(SEED_CONFIRM_PHRASE, "Wrong-Password-123!")
        .is_err());
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.seed_phrase(), None);
    assert!(app.reveal_seed_with(SEED_CONFIRM_PHRASE, PASSWORD).is_ok());
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedRevealed);
    let phrase = app.seed_phrase().expect("revealed phrase").to_string();
    assert_eq!(phrase.split_whitespace().count(), 24);
    assert!(
        !before.contains(&phrase),
        "the phrase must not appear before reveal"
    );

    let shown = strip_ansi(&app.render(120, 50));
    for word in phrase.split_whitespace() {
        assert!(
            shown.contains(word),
            "revealed phrase word {word} is missing"
        );
    }
    assert!(shown.contains(SEED_ACK_PHRASE));

    // Acknowledgement is explicit; anything else keeps the user on the screen.
    assert!(app.acknowledge_seed_with("yes").is_err());
    assert_eq!(app.screen(), Screen::Onboarding);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedRevealed);
    assert!(app.seed_phrase().is_some());
    assert!(app.acknowledge_seed_with(SEED_ACK_PHRASE).is_ok());
    assert_eq!(app.screen(), Screen::Dashboard);
    assert_eq!(app.onboarding_step(), OnboardingStep::Welcome);
    assert_eq!(app.seed_phrase(), None);
    assert!(!app.manager().is_locked());
    app.tick();
    assert!(app.summary().is_some());
}

#[test]
fn onboarding_seed_backup_can_be_completed_with_keys_only() {
    let (_dir, mut app) = onboarding_app();
    app.on_key(Key::Enter); // Create
    app.type_text("keys");
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);

    // Wrong confirmation phrase first, then clear it and use the real one.
    app.type_text("show seed");
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.onboarding.backup.focus, 0);
    backspace_n(&mut app, "show seed".chars().count());
    app.type_text(SEED_CONFIRM_PHRASE);
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedRevealed);
    assert!(app.seed_phrase().is_some());

    // Typing a bad acknowledgement and pressing Enter does not leave the screen.
    app.type_text("no");
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Onboarding);
    backspace_n(&mut app, 2);
    app.type_text(SEED_ACK_PHRASE);
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Dashboard);
    assert_eq!(app.seed_phrase(), None);
}

#[test]
fn send_form_checks_address_dust_funds_and_requires_send_phrase() {
    let (_dir, mut app, chain) = funded_app();
    let recipient = app.known_receive_address();

    app.fill_send_form("not-an-address", "1", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);
    assert!(app.last_error().is_some());

    app.fill_send_form(&recipient, "0.001", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);
    let error = app
        .last_error()
        .map(str::to_string)
        .unwrap_or_default()
        .to_lowercase();
    assert!(error.contains("dust"), "unexpected error: {error}");

    app.fill_send_form(&recipient, "999999", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);

    app.fill_send_form(&recipient, "1", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Confirm);
    assert!(app.send_receipt().is_none());
    assert_eq!(chain.pending_len(), 0, "validation must not broadcast");

    // Lowercase or partial confirmation phrases are rejected.
    assert!(app.confirm_send_phrase("send").is_err());
    assert_eq!(app.send_stage(), SendStage::Confirm);
    assert_eq!(chain.pending_len(), 0);
    assert_eq!(app.send_receipt(), None);
}

#[test]
fn history_filter_logic_matches_kinds_and_spent_flag() {
    assert!(HistoryFilter::All.matches("coinbase", false));
    assert!(HistoryFilter::All.matches("receive", true));
    assert!(HistoryFilter::Received.matches("receive", false));
    assert!(HistoryFilter::Received.matches("receive", true));
    assert!(!HistoryFilter::Received.matches("coinbase", false));
    assert!(HistoryFilter::Coinbase.matches("coinbase", false));
    assert!(!HistoryFilter::Coinbase.matches("receive", false));
    assert!(HistoryFilter::Spent.matches("coinbase", true));
    assert!(HistoryFilter::Spent.matches("receive", true));
    assert!(!HistoryFilter::Spent.matches("coinbase", false));
    let mut filter = HistoryFilter::All;
    for _ in 0..4 {
        filter = filter.next();
    }
    assert_eq!(filter, HistoryFilter::All);
    let _ = ru();
}

#[test]
fn history_filters_and_scrolling_use_synced_records() {
    let (_dir, mut app, _chain) = funded_app();
    let all = app.visible_history();
    assert!(!all.is_empty());
    assert!(all.iter().all(|row| row.kind == "coinbase"));
    app.set_history_filter(HistoryFilter::Coinbase);
    assert_eq!(app.visible_history().len(), all.len());
    app.set_history_filter(HistoryFilter::Received);
    assert!(app.visible_history().is_empty());
    app.set_history_filter(HistoryFilter::Spent);
    assert!(app.visible_history().is_empty());

    // The `f` key cycles the filter and resets the selection.
    app.set_history_filter(HistoryFilter::All);
    app.go_to(Screen::History);
    app.on_key(Key::Char('f'));
    assert_eq!(app.history_filter(), HistoryFilter::Received);
    let frame = strip_ansi(&app.render(100, 30));
    assert!(frame.contains(&en().t("history.empty")));
    app.on_key(Key::Char('f'));
    assert_eq!(app.history_filter(), HistoryFilter::Coinbase);
    let frame = strip_ansi(&app.render(100, 30));
    assert!(frame.contains(&en().t("history.coinbase")));
    assert!(!frame.contains(&en().t("history.empty")));
    app.on_key(Key::ArrowDown);
    app.on_key(Key::End);
    let frame = app.render(100, 30);
    assert_frame_shape(&frame, 100, 30);
}

#[test]
fn receive_screen_renders_a_half_block_qr_and_the_address() {
    let (_dir, mut app, _chain) = funded_app();
    app.on_key(Key::Char('3'));
    assert_eq!(app.screen(), Screen::Receive);
    let address = app
        .receive_address()
        .expect("address available")
        .to_string();
    assert!(
        address.starts_with("kst1"),
        "unexpected main address {address}"
    );
    let uri = app.receive_uri().expect("receive URI");
    assert!(uri.starts_with("kostacon:"));
    assert!(uri.contains(&address));
    assert!(uri.contains("token=kst"));

    // Addresses are 132 characters long; a 160-column terminal shows the full
    // address, URI and QR without wrapping.
    let frame = app.render(160, 60);
    assert_frame_shape(&frame, 160, 60);
    assert!(frame.contains(&address));
    assert!(
        frame.contains('▀') || frame.contains('▄') || frame.contains('█'),
        "half-block QR glyphs are missing"
    );

    app.toggle_qr_ascii();
    let ascii = app.render(160, 80);
    assert_frame_shape(&ascii, 160, 80);
    assert!(ascii.contains("##"));
    assert!(!ascii.contains('▀'));
    assert!(!ascii.contains("▄"));
    assert!(!ascii.contains('█'));
}

#[test]
fn offline_node_is_reported_gracefully_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let mut mgr = create_manager(&dir);
    mgr.create_wallet("main", PASSWORD).unwrap();
    let mut app = App::new(mgr, Box::new(OfflineChain));
    assert_eq!(app.screen(), Screen::Dashboard);
    assert!(app.tick(), "the deferred sync should have run");
    assert_eq!(app.screen(), Screen::Dashboard);
    let detail = app.last_error().expect("offline error is recorded");
    assert!(detail.contains("simulated node outage"));
    assert!(app.status().contains(&en().t("node.offline")));
    assert_frame_shape(&app.render(100, 30), 100, 30);
}

#[test]
fn settings_can_toggle_theme_language_colour_and_autolock() {
    let (dir, mut app, _chain) = funded_app();
    app.go_to(Screen::Settings);
    assert_eq!(app.settings().theme, Theme::Dark);

    // Item 1: Theme.
    app.on_key(Key::ArrowDown);
    app.on_key(Key::Enter);
    assert_eq!(app.settings().theme, Theme::Light);
    assert_eq!(app.palette(), crate::theme::Palette::light());

    // Item 2: Language.
    app.on_key(Key::ArrowDown);
    app.on_key(Key::Enter);
    assert_eq!(app.settings().language, Language::Ru);
    let frame = app.render(110, 30);
    assert!(frame.contains(&ru().t("nav.settings")));
    assert!(frame.contains(&ru().t("settings.theme")));

    // Back to English for readable status messages in the rest of the test.
    app.set_language(Language::En).unwrap();
    app.set_autolock_secs(120).unwrap();
    assert_eq!(app.settings().autolock_secs, 120);

    // Item 4: Colour. Effective colour follows the persisted setting.
    app.go_to(Screen::Settings);
    app.on_key(Key::Home);
    for _ in 0..4 {
        app.on_key(Key::ArrowDown);
    }
    app.on_key(Key::Enter);
    assert!(!app.settings().color);
    assert!(!app.color_enabled());
    assert!(!app.render(80, 24).contains('\x1b'));
    app.set_color(true).unwrap();
    assert!(app.color_enabled());

    // Node URLs are validated and persisted. No RPC rebuild happens in this
    // headless app because `rpc_rebuild_enabled` is false and a custom chain
    // is attached.
    app.set_node_url("http://127.0.0.1:18082").unwrap();
    assert_eq!(app.settings().node_url, "http://127.0.0.1:18082");
    assert!(app.set_node_url("ftp://not-http").is_err());

    let reopened = WalletManager::open(dir.path().join("data")).unwrap();
    assert_eq!(reopened.settings().language, Language::En);
    assert_eq!(reopened.settings().theme, Theme::Light);
    assert_eq!(reopened.settings().autolock_secs, 120);
    assert_eq!(reopened.settings().node_url, "http://127.0.0.1:18082");
}

#[test]
fn help_screen_lists_shortcuts_security_version_and_testnet_warning() {
    let (_dir, mut app, _chain) = funded_app();
    app.go_to(Screen::Help);
    let frame = app.render(110, 60);
    assert_frame_shape(&frame, 110, 60);
    let plain = strip_ansi(&frame);
    for key in [
        "help.about",
        "help.keys",
        "help.security",
        "help.docs",
        "help.version",
        "help.testnet",
    ] {
        assert!(plain.contains(&en().t(key)), "missing {key}");
    }
    assert!(plain.contains(env!("CARGO_PKG_VERSION")));
    assert!(plain.contains("TESTNET"));
}

#[test]
fn receive_amount_updates_the_payment_uri() {
    let (_dir, mut app, _chain) = funded_app();
    app.go_to(Screen::Receive);
    app.on_key(Key::Char('a'));
    app.type_text("1.25");
    app.on_key(Key::Enter);
    assert_eq!(app.receive_amount_atomic(), Some(125_000_000));
    let uri = app.receive_uri().unwrap();
    assert!(uri.contains("amount=1.25"), "uri was {uri}");
    assert!(uri.contains("token=kst"));

    // Invalid edits stay in the editor and leave the previous amount intact.
    app.on_key(Key::Char('a'));
    backspace_n(&mut app, 4);
    app.type_text("1.000000001");
    app.on_key(Key::Enter);
    assert_eq!(app.receive_amount_atomic(), Some(125_000_000));
    assert!(app.last_error().is_some());
    app.on_key(Key::Escape);
}

#[test]
fn contacts_and_subaddresses_can_be_managed_headlessly() {
    let (_dir, mut app, _chain) = funded_app();
    let addresses_before = app.subaddresses().len();
    let created = app.new_subaddress().unwrap();
    assert!(created.is_subaddress);
    assert!(created.is_current);
    assert_eq!(app.subaddresses().len(), addresses_before + 1);
    assert_eq!(app.receive_address(), Some(created.address.as_str()));

    let contact = app.add_contact("Alice", &created.address, "rent").unwrap();
    assert_eq!(app.contacts().len(), 1);
    app.go_to(Screen::Contacts);
    let frame = strip_ansi(&app.render(110, 30));
    assert!(frame.contains("Alice"));
    let removed = app.remove_contact(contact.id).unwrap();
    assert_eq!(removed.id, contact.id);
    assert!(app.contacts().is_empty());
    let frame = strip_ansi(&app.render(110, 30));
    assert!(frame.contains(&en().t("contacts.empty")));

    // Invalid contacts are reported instead of written.
    assert!(app.add_contact("Bad", "not-an-address", "").is_err());
    assert!(app.contacts().is_empty());
}

/// Convenience used by tests that need a valid address from the wallet.
trait AppTestExt {
    fn known_receive_address(&mut self) -> String;
}

impl AppTestExt for App {
    fn known_receive_address(&mut self) -> String {
        if self.receive.address.is_none() {
            self.refresh_receive_address();
        }
        self.receive
            .address
            .as_ref()
            .map(|info| info.address.clone())
            .expect("wallet has a current address")
    }
}
