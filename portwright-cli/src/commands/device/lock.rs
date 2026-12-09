//! `portwright device lock` - hold a dongle for a job (CORE-8): a command runs while no other `pw` or script opens it.

use std::process::Command;

use anyhow::Context as _;
use clap::Args;
use portwright_core::lock::{self, DongleLock};

use crate::context::Context;
use crate::exit::ExitCode;

#[derive(Debug, Args)]
pub struct Lock {
    /// The command to run while the dongle is locked, with its arguments (after `--` when it has options)
    #[arg(
        required = true,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "COMMAND"
    )]
    command: Vec<String>,
}

pub fn run(ctx: &Context, args: Lock) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let entry = super::runtime()?.block_on(async {
        let entries = super::super::list(ctx).await?;
        portwright_core::device::select(&entries, selector.as_ref()).cloned()
    })?;
    let held = super::runtime()?.block_on(DongleLock::acquire_job(
        &entry,
        &super::super::lock_options(ctx),
    ))?;
    let (program, rest) = args
        .command
        .split_first()
        .expect("clap requires at least the command");
    let status = Command::new(program)
        .args(rest)
        .env(lock::ENV_HELD, lock::env_held_with(held.key()))
        .status()
        .with_context(|| format!("running {program}"))?;
    drop(held);
    if status.success() {
        Ok(ExitCode::Success)
    } else {
        anyhow::bail!("{program} {status}")
    }
}
