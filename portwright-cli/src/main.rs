use portwright_cli::{completion, host::Host};

fn main() -> std::process::ExitCode {
    completion::complete_if_asked();
    // also under `watch` or a script: a pw that holds the dongle hands it to the ww hub when another program asks
    portwright_core::set_client_kind(portwright_core::ClientKind::Cli);
    portwright_cli::run(std::env::args_os(), &Host::process()).into()
}
