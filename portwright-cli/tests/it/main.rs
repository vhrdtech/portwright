//! The `portwright` binary as a person runs it, for what needs no dongle.

mod mock_scene;
mod one_output;
mod power_plot;

use std::process::{Command, Output};

/// Run the binary with `args`, with no `CARGO_*` variables, config home or colour from the test's environment.
fn portwright(args: &[&str]) -> Output {
    portwright_with(args, &[])
}

/// [portwright] with the variables `env` set.
fn portwright_with(args: &[&str], env: &[(&str, &str)]) -> Output {
    let dir = tempfile::tempdir().expect("a scratch dir");
    Command::new(env!("CARGO_BIN_EXE_portwright"))
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .env("HOME", dir.path())
        // API snapshots from what the binary embeds, never fetched: a fresh home would wait seconds on the network
        .env("WW_OFFLINE", "1")
        .env("NO_COLOR", "1")
        .current_dir(dir.path())
        .output()
        .expect("the binary runs")
}
