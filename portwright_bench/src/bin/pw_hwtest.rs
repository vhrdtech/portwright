//! `pw-hwtest`: see [portwright_bench::hwtest].

// the futures of a whole board test nest deeper than the default 128
#![recursion_limit = "256"]

use std::io;
use std::process::ExitCode;

use portwright_bench::bringup::cli::signals;
use portwright_bench::hwtest::cli::{self, Bench};
use portwright_bench::hwtest::operator::Style;

#[tokio::main]
async fn main() -> ExitCode {
    cli::complete_if_asked();
    portwright_core::set_client_kind(portwright_core::ClientKind::Cli);
    let stop = match signals() {
        Ok(stop) => stop,
        Err(e) => {
            eprintln!("error: watching for Ctrl-C: {e}");
            return ExitCode::FAILURE;
        }
    };
    let bench = Bench {
        // TODO(CORE-31): the driver of the real jig
        rig: None,
        stop,
        operator: Box::new(io::stderr()),
        style: Style::of_stderr,
    };
    let args = std::env::args_os().collect();
    cli::main(args, bench, &mut io::stdout()).await.into()
}
