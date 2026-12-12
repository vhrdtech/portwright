//! Shell scripts against a bench: [Bench::script] runs a script with `bash`, and every `pw` it starts reaches the
//! bench, so a script on a book page is tested the way its `pw` lines are.
//!
//! The `pw` a script finds on its `PATH` is the binary `bench_pw`, a stand-in. It sends its arguments to the bench
//! over a Unix socket (`PORTWRIGHT_BENCH_SOCKET`), the bench runs them with [Bench::run_args], and the stand-in prints
//! what `pw` printed and exits with its code. Lines run one at a time, in the order the script starts them.
//!
//! The protocol, one connection per `pw` line: the stand-in writes each argument followed by a NUL byte and closes
//! its side; the bench answers with the exit code and the stdout length on a line each, then stdout, then stderr. A
//! connection without arguments tells the bench that the script has ended.

use std::io::{self, Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

use crate::{Bench, Run};

/// The variable that tells the stand-in where the bench listens.
pub const SOCKET_ENV: &str = "PORTWRIGHT_BENCH_SOCKET";

/// Longest request: a `pw` command line a script starts.
const REQUEST_BYTES_MAX: u64 = 64 * 1024;

/// Longest reply: what one `pw` line prints.
const REPLY_BYTES_MAX: u64 = 16 * 1024 * 1024;

/// Most a whole script may print; the bench stops reading there and the script sees a broken pipe.
const OUTPUT_BYTES_MAX: u64 = 16 * 1024 * 1024;

/// What one `pw` line printed, as the stand-in gets it.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    /// The exit code.
    pub code: u8,
    /// Everything on stdout.
    pub stdout: Vec<u8>,
    /// Everything on stderr.
    pub stderr: Vec<u8>,
}

/// Runs `args`, the first of them `pw`, on the bench listening at `socket`: the stand-in's side.
///
/// # Errors
///
/// When the bench cannot be reached or answers something that is not a reply.
pub fn call(socket: &Path, args: &[String]) -> io::Result<Reply> {
    let mut stream = UnixStream::connect(socket)?;
    let mut request = Vec::new();
    for arg in args {
        request.extend_from_slice(arg.as_bytes());
        request.push(0);
    }
    stream.write_all(&request)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.take(REPLY_BYTES_MAX).read_to_end(&mut reply)?;
    parse_reply(&reply)
}

fn parse_reply(reply: &[u8]) -> io::Result<Reply> {
    let invalid =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("bench reply: {what}"));
    let mut lines = reply.splitn(3, |b| *b == b'\n');
    let mut number = |what: &str| -> io::Result<usize> {
        let line = lines.next().ok_or_else(|| invalid(what))?;
        std::str::from_utf8(line)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid(what))
    };
    let code = u8::try_from(number("exit code")?).map_err(|_| invalid("exit code over 255"))?;
    let stdout_len = number("stdout length")?;
    let rest = lines.next().unwrap_or_default();
    if rest.len() < stdout_len {
        return Err(invalid("stdout shorter than its length"));
    }
    let (stdout, stderr) = rest.split_at(stdout_len);
    Ok(Reply {
        code,
        stdout: stdout.to_vec(),
        stderr: stderr.to_vec(),
    })
}

fn encode_reply(run: &Run) -> Vec<u8> {
    let mut reply = format!("{}\n{}\n", run.code.code(), run.stdout.len()).into_bytes();
    reply.extend_from_slice(run.stdout.as_bytes());
    reply.extend_from_slice(run.stderr.as_bytes());
    reply
}

/// The arguments of one request; empty for the end of the script.
fn read_request(stream: &mut UnixStream) -> io::Result<Vec<String>> {
    let mut request = Vec::new();
    stream.take(REQUEST_BYTES_MAX).read_to_end(&mut request)?;
    request
        .split(|b| *b == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| {
            String::from_utf8(arg.to_vec())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        })
        .collect()
}

impl Bench {
    /// Runs the script `file` with `bash` and `args` in an empty directory, and answers as a terminal shows it:
    /// `$ ` and `shown`, what the script printed on stdout and stderr in the order it printed it, and `[exit N]`
    /// when it failed. Every `pw` the script starts runs on this bench, given by `stand_in`, the path of the `bench_pw`
    /// binary (`env!("CARGO_BIN_EXE_bench_pw")` in this crate's tests).
    ///
    /// The script sees only `PATH` (the stand-in, then `/usr/bin` and `/bin`), `HOME` (the directory it runs in)
    /// and `LC_ALL=C`.
    ///
    /// # Panics
    ///
    /// When the scratch directory, the socket or `bash` cannot be set up, a `pw` line fails as in [Bench::run], or
    /// the script prints something that is not UTF-8.
    pub fn script(&self, stand_in: &Path, shown: &str, file: &Path, args: &[&str]) -> String {
        let dir = tempfile::tempdir().expect("a scratch directory for the script");
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).expect("a directory for the stand-in");
        symlink(stand_in, bin.join("pw")).expect("the stand-in links as pw");
        let work = dir.path().join("work");
        std::fs::create_dir(&work).expect("a directory to run the script in");
        let socket = dir.path().join("bench.sock");
        let listener = UnixListener::bind(&socket).expect("the bench listens on its socket");

        let (output, writer) = io::pipe().expect("a pipe for the script's output");
        let mut child = Command::new("bash")
            .arg(file)
            .args(args)
            .current_dir(&work)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", &work)
            .env("LC_ALL", "C")
            .env(SOCKET_ENV, &socket)
            .stdin(Stdio::null())
            .stdout(writer.try_clone().expect("the pipe's writer clones"))
            .stderr(writer)
            .spawn()
            .expect("bash starts");
        // the end of the script ends the loop below: a thread waits for it and then sends the empty request
        let waiter = std::thread::spawn({
            let socket = socket.clone();
            move || -> io::Result<(Vec<u8>, ExitStatus)> {
                let mut printed = Vec::new();
                // the reader drops with the statement, so a script that prints more stops on a broken pipe
                output.take(OUTPUT_BYTES_MAX).read_to_end(&mut printed)?;
                let status = child.wait()?;
                // the empty request: the bench stops listening and answers nothing
                UnixStream::connect(&socket)?.shutdown(std::net::Shutdown::Write)?;
                Ok((printed, status))
            }
        });
        for stream in listener.incoming() {
            let mut stream = stream.expect("a script's pw connects");
            let args = read_request(&mut stream).expect("a script's pw sends its arguments");
            if args.is_empty() {
                break;
            }
            let run = self.run_args(args);
            // a stand-in that went away has nobody to print for; its script sees the broken pipe itself
            _ = stream.write_all(&encode_reply(&run));
        }
        let (printed, status) = waiter
            .join()
            .expect("the waiter does not panic")
            .expect("the script runs to its end");
        let mut out = format!("$ {shown}\n");
        out.push_str(&String::from_utf8(printed).expect("the script prints UTF-8"));
        let code = status
            .code()
            .expect("the script exits by itself, not by a signal");
        if code != 0 {
            out.push_str(&format!("[exit {code}]\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use portwright_cli::exit::ExitCode;

    use super::*;

    #[test]
    fn reply_round_trips() {
        let run = Run {
            line: "pw power on".to_owned(),
            start: Duration::ZERO,
            stdout: "plug vbus: on\n".to_owned(),
            stderr: "portwright: warning: x\n".to_owned(),
            pieces: Vec::new(),
            code: ExitCode::NoDevice,
            screen: None,
        };
        let reply = parse_reply(&encode_reply(&run)).unwrap();
        assert_eq!(
            reply,
            Reply {
                code: 3,
                stdout: run.stdout.into_bytes(),
                stderr: run.stderr.into_bytes(),
            }
        );
    }

    #[test]
    fn short_reply_is_an_error() {
        assert!(parse_reply(b"0\n10\nabc").is_err());
        assert!(parse_reply(b"zero\n").is_err());
        assert!(parse_reply(b"300\n0\n").is_err());
    }
}
