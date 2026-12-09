//! The `pw` of a script that a bench runs ([portwright_bench::script]): sends its arguments to the bench and prints
//! what `pw` printed there, with its exit code.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(unix)]
fn main() -> ExitCode {
    use portwright_bench::script::{SOCKET_ENV, call};

    let Some(socket) = std::env::var_os(SOCKET_ENV).map(PathBuf::from) else {
        eprintln!("bench_pw: {SOCKET_ENV} is not set: run it from a bench script");
        return ExitCode::FAILURE;
    };
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    args.insert(0, "pw".to_owned());
    match call(&socket, &args) {
        Ok(reply) => {
            // a closed stdout or stderr is the script's business, as with the real pw
            _ = std::io::stdout().write_all(&reply.stdout);
            _ = std::io::stderr().write_all(&reply.stderr);
            ExitCode::from(reply.code)
        }
        Err(e) => {
            eprintln!("bench_pw: the bench at {}: {e}", socket.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("bench_pw: bench scripts need a Unix socket");
    ExitCode::FAILURE
}
