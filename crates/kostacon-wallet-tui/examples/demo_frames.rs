//! Generates real headless TUI frames for the v0.5.0 demo GIF.
//!
//! Run with:
//! `cargo run --offline --locked -p kostacon-wallet-tui --example demo_frames -- <out-dir>`
//!
//! The output files are ANSI terminal frames rendered by the same `App::render`
//! used by the real TUI. `scripts/tui_frames_to_gif.py` turns them into a GIF
//! using Pillow (no terminal recorder required). The wallet and chain are
//! deterministic test fixtures in a temporary directory; no real keys or funds
//! are involved.

use console::Key;
use kostacon_wallet_core::{Language, MemoryChain, Theme, WalletManager, SEED_CONFIRM_PHRASE};
use kostacon_wallet_tui::{App, HistoryFilter, Screen};
use std::path::PathBuf;

const PASSWORD: &str = "Correct-Horse-Battery-Staple-42!";
const WIDTH: u16 = 150;
const HEIGHT: u16 = 48;

fn decode_hex32(text: &str) -> [u8; 32] {
    fn nibble(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => panic!("invalid hex digit in seed"),
        }
    }
    let bytes = text.as_bytes();
    assert_eq!(bytes.len(), 64, "seed hex must be 64 characters");
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = (nibble(bytes[i * 2]) << 4) | nibble(bytes[i * 2 + 1]);
    }
    out
}

fn write_frame(dir: &std::path::Path, name: &str, frame: &str) {
    let path = dir.join(format!("{name}.ansi"));
    std::fs::write(&path, frame).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    let plain = kostacon_wallet_tui::render::strip_ansi(frame);
    std::fs::write(dir.join(format!("{name}.txt")), plain).unwrap();
    println!("wrote {}", path.display());
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/tui-demo-frames"));
    std::fs::create_dir_all(&out).expect("create frame output directory");

    let temp = tempfile::tempdir().expect("temp data dir");
    let data = temp.path().join("data");
    let mut mgr = WalletManager::open(&data).expect("open manager");
    mgr.create_wallet("main", PASSWORD).expect("create wallet");
    let export = mgr
        .seed_export(PASSWORD, SEED_CONFIRM_PHRASE)
        .expect("export seed for deterministic funding fixture");
    let seed = decode_hex32(export.seed_hex());
    let chain = MemoryChain::from_seed(seed, 20);
    let mut app = App::new(mgr, Box::new(chain.clone()));
    app.sync_now();
    write_frame(&out, "00-dashboard", &app.render(WIDTH, HEIGHT));

    // Receive: current main address + terminal QR.
    app.go_to(Screen::Receive);
    write_frame(&out, "01-receive", &app.render(WIDTH, HEIGHT));

    // A fresh subaddress is also the self-transfer recipient for the demo.
    let recipient = app.new_subaddress().expect("new subaddress");
    app.go_to(Screen::Send);
    app.fill_send_form(&recipient.address, "5", "");
    app.submit_send_form();
    write_frame(&out, "02-send-review", &app.render(WIDTH, HEIGHT));

    // Confirm with the explicit phrase, exactly like the interactive flow.
    let receipt = app
        .confirm_send_phrase("SEND")
        .expect("send transaction with SEND confirmation");
    app.tick();
    write_frame(&out, "03-send-sent", &app.render(WIDTH, HEIGHT));

    // Mine the pending transaction, resync, and show the new balance/history.
    let _mined = chain.mine_pending().expect("pending send is mined");
    app.sync_now();
    app.go_to(Screen::Dashboard);
    write_frame(&out, "04-dashboard-after", &app.render(WIDTH, HEIGHT));

    app.go_to(Screen::History);
    app.set_history_filter(HistoryFilter::All);
    write_frame(&out, "05-history", &app.render(WIDTH, HEIGHT));
    app.set_history_filter(HistoryFilter::Coinbase);
    write_frame(&out, "06-history-coinbase", &app.render(WIDTH, HEIGHT));
    app.set_history_filter(HistoryFilter::All);

    // Address book entry for the demo (real wallet-core call).
    app.add_contact("Bob", &recipient.address, "rent")
        .expect("add demo contact");
    app.go_to(Screen::Contacts);
    write_frame(&out, "07-contacts", &app.render(WIDTH, HEIGHT));

    // Localized light-theme settings screen (shows EN/RU + theme support).
    app.set_language(Language::Ru).expect("set Russian");
    app.set_theme(Theme::Light).expect("set light theme");
    app.go_to(Screen::Settings);
    write_frame(&out, "08-settings-ru-light", &app.render(WIDTH, HEIGHT));

    // Help in Russian/light theme, then prove that the same key events used by
    // the real TUI return to the dashboard.
    app.go_to(Screen::Help);
    write_frame(&out, "09-help-ru-light", &app.render(WIDTH, HEIGHT));
    app.on_key(Key::Char('1'));
    assert_eq!(app.screen(), Screen::Dashboard);

    println!(
        "frame receipt txid: {} (status {})",
        receipt.txid, receipt.status
    );
}
