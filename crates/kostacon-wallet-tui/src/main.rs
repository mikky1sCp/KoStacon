use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    kostacon_wallet_tui::run::main_with_args(args)
}
