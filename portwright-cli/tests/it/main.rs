//! The `portwright` binary as a person runs it, for what needs no dongle.

mod power_plot;

use std::process::{Command, Output};

/// Run the binary with `args`, with no `CARGO_*` variables, config home or colour from the test's environment.
fn portwright(args: &[&str]) -> Output {
    let dir = tempfile::tempdir().expect("a scratch dir");
    Command::new(env!("CARGO_BIN_EXE_portwright"))
        .args(args)
        .env_clear()
        .env("HOME", dir.path())
        .env("NO_COLOR", "1")
        .current_dir(dir.path())
        .output()
        .expect("the binary runs")
}
