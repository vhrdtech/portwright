//! `pw-bringup`: see [portwright_bench::bringup].

use std::io;
use std::process::ExitCode;
use std::sync::Arc;

use portwright_bench::bringup::cli::{self, Bench};
use portwright_bench::bringup::site::Pc;
use portwright_core::first_flash::Boards;

#[tokio::main]
async fn main() -> ExitCode {
    cli::complete_if_asked();
    portwright_core::set_client_kind(portwright_core::ClientKind::Cli);
    let stop = match cli::signals() {
        Ok(stop) => stop,
        Err(e) => {
            eprintln!("error: watching for Ctrl-C: {e}");
            return ExitCode::FAILURE;
        }
    };
    let bench = Bench {
        site: Arc::new(Pc),
        boards: Boards::Usb,
        stop,
        lock_dir: None,
        progress: Box::new(io::stderr()),
    };
    let args = std::env::args_os().collect();
    cli::main(args, bench, &mut io::stdout()).await.into()
}
