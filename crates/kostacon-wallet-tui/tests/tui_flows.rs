//! Integration tests for the headless TUI state machine. They use temporary
//! directories, the real `WalletManager` and the deterministic `MemoryChain`
//! from wallet-core's test-support feature; no terminal is required.

use console::Key;
use kostacon_wallet_core::{
    format_atomic_kst, Language, MemoryChain, Theme, Translator, WalletManager, SEED_CONFIRM_PHRASE,
};
use kostacon_wallet_tui::render::{strip_ansi, visible_width};
use kostacon_wallet_tui::{App, HistoryFilter, OnboardingStep, Screen, SendStage, SEED_ACK_PHRASE};
use tempfile::TempDir;

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";
/// Standard BIP39 test vector for 256 bits of zero entropy (24 words).
const TEST_MNEMONIC: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("invalid hex digit"),
    }
}

fn decode_seed(hex: &str) -> [u8; 32] {
    let bytes = hex.as_bytes();
    assert_eq!(bytes.len(), 64);
    let mut seed = [0u8; 32];
    for (index, slot) in seed.iter_mut().enumerate() {
        *slot = (nibble(bytes[index * 2]) << 4) | nibble(bytes[index * 2 + 1]);
    }
    seed
}

fn data_dir(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("data")
}

/// Create a real wallet, derive a funded memory chain from its seed, and
/// construct the headless app. The boot sync is still pending on return.
fn funded_app(dir: &TempDir) -> (App, MemoryChain) {
    let mut mgr = WalletManager::open(data_dir(dir)).unwrap();
    mgr.create_wallet("main", PASSWORD).unwrap();
    let export = mgr.seed_export(PASSWORD, SEED_CONFIRM_PHRASE).unwrap();
    let seed = decode_seed(export.seed_hex());
    let chain = MemoryChain::from_seed(seed, 20);
    let app = App::new(mgr, Box::new(chain.clone()));
    (app, chain)
}

fn assert_frame_shape(frame: &str, width: usize, height: usize) {
    let lines: Vec<&str> = frame.split('\n').collect();
    assert_eq!(lines.len(), height);
    for line in &lines {
        assert_eq!(visible_width(&strip_ansi(line)), width);
    }
}

fn backspace_n(app: &mut App, count: usize) {
    for _ in 0..count {
        app.on_key(Key::Backspace);
    }
}

#[test]
fn dashboard_sync_uses_the_chain_and_shows_balance() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    assert_eq!(app.screen(), Screen::Dashboard);
    assert!(app.sync_pending(), "boot requests a sync");
    assert!(app.summary().is_none());

    // `r` shows the syncing state before the blocking work is done by tick().
    app.on_key(Key::Char('r'));
    let t = Translator::new(Language::En);
    assert!(app.sync_pending());
    let syncing_frame = strip_ansi(&app.render(100, 30));
    assert!(syncing_frame.contains(&t.t("node.syncing")));

    assert!(app.tick(), "the deferred sync should run");
    assert!(!app.sync_pending());
    let summary = app.summary().cloned().expect("summary after sync");
    assert!(summary.balance.total > 0);
    assert!(summary.balance.available > 0);
    assert_eq!(
        summary.history.len(),
        19,
        "20 funding blocks include genesis"
    );
    assert!(app.status().contains(&t.t("node.synced")));

    let frame = app.render(100, 30);
    assert_frame_shape(&frame, 100, 30);
    let plain = strip_ansi(&frame);
    assert!(plain.contains(&format_atomic_kst(summary.balance.total)));
    assert!(plain.contains(&t.t("dashboard.balance")));
    assert!(plain.contains(&t.t("dashboard.node")));
    assert!(plain.contains(&t.t("dashboard.recent")));
    assert!(plain.contains("r refresh"));
    assert!(plain.contains("q quit"));
}

#[test]
fn receive_screen_shows_the_address_uri_and_scannable_qr() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    app.sync_now();

    app.on_key(Key::Char('3'));
    assert_eq!(app.screen(), Screen::Receive);
    let address = app.receive_address().expect("receive address").to_string();
    let uri = app.receive_uri().expect("receive URI");
    assert_eq!(
        uri,
        format!("kostacon:{address}?token=kst"),
        "a plain receive URI carries the explicit native token"
    );
    assert!(address.starts_with("kst1"));

    // 160 columns is wide enough to show the 132-character address without
    // wrapping; the QR code is emitted as ANSI half-block rows.
    let frame = app.render(160, 60);
    assert_frame_shape(&frame, 160, 60);
    assert!(frame.contains(&address));
    assert!(strip_ansi(&frame).contains(&uri));
    assert!(strip_ansi(&frame).contains(&Translator::new(Language::En).t("receive.title")));
    assert!(
        frame.contains('▀') || frame.contains('▄') || frame.contains('█'),
        "QR half-block glyphs are missing"
    );
    assert!(
        frame.contains("\x1b[30;47m"),
        "QR keeps its own SGR colours"
    );

    // A fresh subaddress changes the address and therefore the rendered QR.
    let new_address = app.new_subaddress().unwrap().address;
    assert_ne!(new_address, address);
    // Subaddresses are 197 characters long, so a 210-column frame is needed to
    // show one without wrapping.
    let frame = app.render(210, 70);
    assert_frame_shape(&frame, 210, 70);
    assert!(frame.contains(&new_address));
    assert!(!frame.contains(&address));
    let uri = app.receive_uri().unwrap();
    assert!(uri.contains(&new_address));
    assert!(uri.contains("token=kst"));

    // Optional requested amount is reflected in the URI and QR payload.
    app.on_key(Key::Char('a'));
    app.type_text("2.5");
    app.on_key(Key::Enter);
    assert_eq!(app.receive_amount_atomic(), Some(250_000_000));
    let uri = app.receive_uri().unwrap();
    assert!(uri.contains("amount=2.5"));
    assert!(uri.contains("token=kst"));
    let frame = app.render(160, 60);
    assert!(frame.contains('▀') || frame.contains('▄') || frame.contains('█'));
}

#[test]
fn send_flow_validates_confirms_broadcasts_and_resyncs() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, chain) = funded_app(&dir);
    app.sync_now();
    let height_before = app.summary().unwrap().height;
    let available_before = app.summary().unwrap().balance.available;
    assert!(available_before > 100_000_000);

    // A distinct recipient subaddress of the same wallet makes the resulting
    // output observable as a received history record after mining.
    let recipient = app.new_subaddress().unwrap().address;

    app.on_key(Key::Char('2'));
    assert_eq!(app.screen(), Screen::Send);

    // The form is validated with the shared wallet-core rules.
    app.fill_send_form("not-a-valid-address", "1", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);
    assert!(app.last_error().is_some());

    app.fill_send_form(&recipient, "0.001", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);
    assert!(app
        .last_error()
        .unwrap_or_default()
        .to_lowercase()
        .contains("dust"));

    app.fill_send_form(&recipient, "999999", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Form);
    assert!(app
        .last_error()
        .unwrap_or_default()
        .to_lowercase()
        .contains("insufficient"));

    // A valid form only advances to the confirmation stage; nothing is sent.
    app.fill_send_form(&recipient, "1", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Confirm);
    assert!(app.send_receipt().is_none());
    assert_eq!(chain.pending_len(), 0);
    let frame = strip_ansi(&app.render(210, 50));
    assert!(frame.contains(&recipient));
    assert!(frame.contains("SEND"));
    assert!(frame.contains("1 KST"));

    // Enter alone cannot broadcast: the exact phrase is required.
    assert!(app.confirm_send_phrase("send").is_err());
    assert!(app.confirm_send_phrase("SEND!").is_err());
    assert_eq!(app.send_stage(), SendStage::Confirm);
    assert_eq!(chain.pending_len(), 0);

    let receipt = app.confirm_send_phrase("SEND").expect("broadcast succeeds");
    assert!(!receipt.txid.is_empty());
    assert_eq!(receipt.recipient, recipient);
    assert_eq!(receipt.amount_atomic, 100_000_000);
    assert_eq!(receipt.fee_atomic, 1_000_000);
    assert_eq!(app.send_stage(), SendStage::Sent);
    assert_eq!(
        app.send_receipt().map(|r| r.txid.as_str()),
        Some(receipt.txid.as_str())
    );
    assert_eq!(chain.pending_len(), 1, "the signed transaction is pending");
    let sent_frame = strip_ansi(&app.render(120, 40));
    assert!(sent_frame.contains(&receipt.txid));

    // Mine the pending transaction and re-sync: height and balance advance.
    assert!(chain.mine_pending().is_some());
    assert_eq!(chain.pending_len(), 0);
    app.sync_now();
    let summary = app.summary().unwrap();
    assert_eq!(summary.height, height_before + 1);
    assert!(
        summary.balance.spent > 0,
        "the spent coinbase output is tracked"
    );
    assert!(summary.balance.total > 0);
    assert!(app
        .visible_history_for(HistoryFilter::All)
        .iter()
        .any(|row| row.spent));
    assert!(app
        .visible_history_for(HistoryFilter::Received)
        .iter()
        .any(|row| row.kind == "receive" && !row.spent));
    assert!(!app.visible_history_for(HistoryFilter::Spent).is_empty());

    // The receipt screen closes with Enter and returns to the empty form.
    app.on_key(Key::Enter);
    assert_eq!(app.send_stage(), SendStage::Form);
    assert!(app.send_receipt().is_none());

    // A completely fresh send after the receipt was closed still requires
    // validation and the SEND phrase.
    app.fill_send_form(&recipient, "1", "");
    app.submit_send_form();
    assert_eq!(app.send_stage(), SendStage::Confirm);
    assert_eq!(chain.pending_len(), 0);
    app.confirm_send_phrase("SEND").unwrap();
    assert_eq!(chain.pending_len(), 1);
}

#[test]
fn history_filters_count_coinbase_outputs_correctly() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    app.sync_now();
    let all = app.visible_history();
    assert_eq!(all.len(), 19);
    assert!(all.iter().all(|row| row.kind == "coinbase"));

    app.set_history_filter(HistoryFilter::Coinbase);
    assert_eq!(app.visible_history().len(), all.len());
    app.set_history_filter(HistoryFilter::Received);
    assert!(app.visible_history().is_empty());
    app.set_history_filter(HistoryFilter::Spent);
    assert!(app.visible_history().is_empty());

    // Start the screen on the empty Received filter so `f` advances to Coinbase.
    app.set_history_filter(HistoryFilter::Received);
    app.go_to(Screen::History);
    let frame = strip_ansi(&app.render(110, 30));
    assert!(frame.contains(&Translator::new(Language::En).t("history.empty")));

    // The `f` key cycles through the filters and ends on Coinbase again.
    app.on_key(Key::Char('f')); // Received -> Coinbase
    assert_eq!(app.history_filter(), HistoryFilter::Coinbase);
    let frame = strip_ansi(&app.render(110, 30));
    assert!(!frame.contains(&Translator::new(Language::En).t("history.empty")));
    assert!(frame.contains("Coinbase"));

    // Move the selection to the end and make sure rendering does not panic.
    for _ in 0..30 {
        app.on_key(Key::ArrowDown);
    }
    assert_frame_shape(&app.render(110, 30), 110, 30);
    app.on_key(Key::End);
    app.on_key(Key::Home);
    assert_frame_shape(&app.render(110, 30), 110, 30);
}

#[test]
fn subaddresses_contacts_and_settings_behave_like_the_real_wallet() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    app.sync_now();
    assert_eq!(app.subaddresses().len(), 1);
    assert!(app.subaddresses()[0].is_current);

    // Create a subaddress with the `n` key on the Subaddresses screen.
    app.go_to(Screen::Subaddresses);
    app.on_key(Key::Char('n'));
    let addresses = app.subaddresses();
    assert_eq!(addresses.len(), 2);
    assert!(addresses[1].is_subaddress);
    assert!(addresses[1].is_current);
    assert!(!addresses[0].is_current);
    assert_eq!(app.selected_subaddress().map(|a| a.index), Some(1));
    let subaddress = addresses[1].address.clone();
    let frame = app.render(240, 30);
    assert_frame_shape(&frame, 240, 30);
    assert!(frame.contains(&subaddress));
    assert!(frame.contains('●'), "the current-address marker is shown");

    // Contacts: add, render, remove.
    let contact = app
        .add_contact("Alice", &subaddress, "monthly rent")
        .unwrap();
    assert_eq!(app.contacts().len(), 1);
    app.go_to(Screen::Contacts);
    let frame = strip_ansi(&app.render(240, 30));
    assert!(frame.contains("Alice"));
    assert!(frame.contains(&subaddress));
    assert!(frame.contains("monthly rent"));
    app.remove_contact(contact.id).unwrap();
    assert!(app.contacts().is_empty());
    let frame = strip_ansi(&app.render(160, 30));
    assert!(frame.contains(&Translator::new(Language::En).t("contacts.empty")));

    // Contact key handling: `a` opens the form and Escape cancels it.
    app.on_key(Key::Char('a'));
    assert_eq!(app.contacts_mode(), "form");
    app.on_key(Key::Escape);
    assert_eq!(app.contacts_mode(), "view");

    // Settings: language (live translator), theme and auto-lock.
    app.set_language(Language::Ru).unwrap();
    assert_eq!(app.settings().language, Language::Ru);
    let frame = strip_ansi(&app.render(110, 30));
    assert!(frame.contains(&Translator::new(Language::Ru).t("nav.contacts")));
    assert!(frame.contains(&Translator::new(Language::Ru).t("contacts.title")));
    app.set_language(Language::En).unwrap();

    app.set_theme(Theme::Light).unwrap();
    assert_eq!(app.settings().theme, Theme::Light);
    app.set_autolock_secs(120).unwrap();
    assert_eq!(app.settings().autolock_secs, 120);
    assert!(app.set_autolock_secs(86_401).is_err());
    assert_eq!(app.settings().autolock_secs, 120);

    // The settings screen reflects them and the values persist on disk.
    app.go_to(Screen::Settings);
    let frame = strip_ansi(&app.render(110, 40));
    assert!(frame.contains("120"));
    assert!(frame.contains(&Translator::new(Language::En).t("settings.light")));
    drop(app);
    let reopened = WalletManager::open(data_dir(&dir)).unwrap();
    assert_eq!(reopened.settings().language, Language::En);
    assert_eq!(reopened.settings().theme, Theme::Light);
    assert_eq!(reopened.settings().autolock_secs, 120);
}

#[test]
fn help_screen_documents_shortcuts_security_and_testnet() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    app.sync_now();
    app.on_key(Key::Char('?'));
    assert_eq!(app.screen(), Screen::Help);
    let frame = app.render(110, 60);
    assert_frame_shape(&frame, 110, 60);
    let plain = strip_ansi(&frame);
    let t = Translator::new(Language::En);
    for key in [
        "help.about",
        "help.keys",
        "help.security",
        "help.docs",
        "help.version",
        "help.testnet",
    ] {
        assert!(plain.contains(&t.t(key)), "help is missing {key}");
    }
    assert!(plain.contains("TESTNET"));
    assert!(plain.contains(env!("CARGO_PKG_VERSION")));
    assert!(plain.contains("Tab / Shift+Tab"));

    // Scrolling does not panic and Escape returns to the dashboard.
    app.on_key(Key::PageDown);
    assert_frame_shape(&app.render(110, 20), 110, 20);
    app.on_key(Key::Escape);
    assert_eq!(app.screen(), Screen::Dashboard);
}

#[test]
fn first_run_onboarding_creates_a_wallet_and_gates_seed_reveal() {
    let dir = tempfile::tempdir().unwrap();
    let mgr = WalletManager::open(data_dir(&dir)).unwrap();
    let chain = MemoryChain::from_seed([5u8; 32], 0);
    let mut app = App::new(mgr, Box::new(chain));
    assert_eq!(app.screen(), Screen::Onboarding);
    assert_eq!(app.onboarding_step(), OnboardingStep::Welcome);
    let t = Translator::new(Language::En);
    let frame = strip_ansi(&app.render(110, 34));
    assert!(frame.contains(&t.t("onboarding.welcome")));
    assert!(frame.contains(&t.t("onboarding.no_wallets")));

    // Welcome -> Create -> fill the name and two matching strong passwords.
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::Create);
    app.type_text("fresh");
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    let typing_frame = app.render(110, 44);
    assert!(!typing_frame.contains(PASSWORD), "passwords are masked");
    assert!(strip_ansi(&typing_frame).contains('•'));
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.screen(), Screen::Onboarding);
    assert!(app.manager().is_unlocked());
    let wallets = app.manager().list_wallets().unwrap();
    assert_eq!(wallets.len(), 1);
    assert_eq!(wallets[0].name, "fresh");
    assert_eq!(app.seed_phrase(), None);
    assert!(dir
        .path()
        .join("data/wallets/fresh/wallet.v3.json")
        .is_file());

    // The phrase cannot be revealed without the exact phrase and password.
    assert!(app.reveal_seed_with("show seed", PASSWORD).is_err());
    assert!(app.reveal_seed_with("SHOW SEED!", PASSWORD).is_err());
    assert!(app
        .reveal_seed_with(SEED_CONFIRM_PHRASE, "wrong-password-1!")
        .is_err());
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.seed_phrase(), None);
    let hidden_frame = strip_ansi(&app.render(110, 50));
    assert!(!hidden_frame.contains(PASSWORD));

    // The keyboard path requires the same gate.
    app.type_text("show seed");
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedBackup);
    assert_eq!(app.seed_phrase(), None);
    backspace_n(&mut app, "show seed".chars().count());
    app.type_text(SEED_CONFIRM_PHRASE);
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedRevealed);
    let phrase = app.seed_phrase().expect("phrase is revealed").to_string();
    assert_eq!(phrase.split_whitespace().count(), 24);
    let revealed_frame = strip_ansi(&app.render(120, 50));
    for word in phrase.split_whitespace() {
        assert!(revealed_frame.contains(word), "missing seed word {word}");
    }
    assert!(revealed_frame.contains(&t.t("generate.warning_title")));

    // Acknowledgement is mandatory: Enter with the wrong text does not leave.
    app.type_text("done");
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Onboarding);
    assert_eq!(app.onboarding_step(), OnboardingStep::SeedRevealed);
    assert!(app.seed_phrase().is_some());
    backspace_n(&mut app, 4);
    app.type_text(SEED_ACK_PHRASE);
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Dashboard);
    assert_eq!(app.onboarding_step(), OnboardingStep::Welcome);
    assert_eq!(app.seed_phrase(), None, "the phrase is zeroized on leaving");
    assert!(app.manager().is_unlocked());

    // The new wallet works with the chain client.
    app.tick();
    let summary = app.summary().expect("the dashboard syncs");
    assert_eq!(summary.balance.total, 0);
}

#[test]
fn onboarding_restore_allocates_the_default_gap() {
    let dir = tempfile::tempdir().unwrap();
    let mgr = WalletManager::open(data_dir(&dir)).unwrap();
    let chain = MemoryChain::from_seed([0u8; 32], 0);
    let mut app = App::new(mgr, Box::new(chain));
    assert_eq!(app.screen(), Screen::Onboarding);

    // Welcome -> Restore.
    app.on_key(Key::ArrowDown);
    app.on_key(Key::Enter);
    assert_eq!(app.onboarding_step(), OnboardingStep::Restore);

    // Fields: name, mnemonic, start height, passphrase, password, confirm.
    app.type_text("restored");
    app.on_key(Key::Tab);
    app.type_text(TEST_MNEMONIC);
    app.on_key(Key::Tab);
    app.type_text("0");
    app.on_key(Key::Tab);
    app.on_key(Key::Tab); // empty BIP39 passphrase
    app.type_text(PASSWORD);
    app.on_key(Key::Tab);
    app.type_text(PASSWORD);
    app.on_key(Key::Enter);

    assert_eq!(app.screen(), Screen::Dashboard);
    assert!(app.manager().is_unlocked());
    let wallets = app.manager().list_wallets().unwrap();
    assert_eq!(wallets.len(), 1);
    assert_eq!(wallets[0].name, "restored");
    assert!(wallets[0].has_mnemonic);
    assert_eq!(wallets[0].address_count, 21, "main address plus gap 20");
    assert_eq!(app.subaddresses().len(), 21);
    assert_eq!(app.subaddresses().last().map(|a| a.index), Some(20));
    assert!(app.subaddresses().last().is_some_and(|a| a.is_current));
}

#[test]
fn lock_screen_requires_the_password_and_autolock_uses_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _chain) = funded_app(&dir);
    app.sync_now();
    app.set_autolock_secs(600).unwrap();

    // Re-open the data directory: the wallet exists but is locked.
    drop(app);
    let mgr = WalletManager::open(data_dir(&dir)).unwrap();
    assert!(!mgr.is_unlocked());
    assert_eq!(mgr.list_wallets().unwrap().len(), 1);
    let mut app = App::new(mgr, Box::new(MemoryChain::from_seed([1u8; 32], 0)));
    assert_eq!(app.screen(), Screen::Locked);
    let t = Translator::new(Language::En);
    let frame = strip_ansi(&app.render(100, 24));
    assert!(frame.contains(&t.t("lock.title")));
    assert!(frame.contains("main"));

    // Enter starts editing; a wrong password is rejected.
    app.on_key(Key::Enter);
    app.type_text("definitely-wrong-1!");
    let frame = app.render(100, 24);
    assert!(!frame.contains("definitely-wrong-1!"));
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Locked);
    assert_eq!(app.status(), t.t("lock.incorrect"));

    app.type_text(PASSWORD);
    let frame = app.render(100, 24);
    assert!(!frame.contains(PASSWORD));
    app.on_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Dashboard);
    assert!(app.manager().is_unlocked());
    app.tick();
    assert!(app.summary().is_some());
}
