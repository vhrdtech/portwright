//! `portwright udev` - the Linux udev rules that grant access to a dongle.
//!
//! Without a matching rule the character device is owned by `root`, so every command
//! that talks to the hardware fails with a permission error. `pw` never runs anything as root: it prints the rules,
//! and the person writes the file.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::{Args, Subcommand, ValueEnum, builder::ArgPredicate};
use portwright_core::udev;

/// Default location of the rules file.
///
/// The `60-` prefix keeps the rule ahead of the systemd defaults that would otherwise
/// claim the device first.
const DEFAULT_RULES_PATH: &str = udev::DEFAULT_RULES_PATH;

/// Default group for [`Access::Group`].
const DEFAULT_GROUP: &str = udev::DEFAULT_GROUP;

/// How the generated rule hands out access to the device node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Access {
    /// `TAG+="uaccess"` - access for the user logged in at the seat
    #[value(
        aliases = ["logind", "seat"],
        help = "Grant access to the locally logged-in user, TAG+=\"uaccess\" [aliases: logind, seat]"
    )]
    Uaccess,

    /// `GROUP="<group>", MODE="0660"` - access for members of a group
    #[value(
        aliases = ["plugdev"],
        help = "Grant access to members of --group, MODE=\"0660\" [aliases: plugdev]"
    )]
    Group,

    /// `MODE="0666"` - access for every local user
    #[value(help = "Grant access to every local user, MODE=\"0666\"")]
    All,
}

/// Knobs that shape the content of the generated rule.
#[derive(Debug, Clone, Args)]
pub struct RuleOptions {
    /// Access policy encoded in the rule
    ///
    /// `uaccess` is the modern systemd-logind mechanism and the safest default, but it
    /// only grants access to a user logged in at a local seat, so it does nothing on a
    /// headless or SSH-only machine. `group` works everywhere but requires the group to
    /// exist and the user to be a member (`plugdev` is absent on some distributions).
    /// `all` is maximally compatible and least restrictive - it exposes the dongle to
    /// every local user, so prefer it only on single-user or lab machines.
    #[arg(
        short,
        long,
        value_enum,
        default_value_t = Access::Uaccess,
        default_value_if("group", ArgPredicate::IsPresent, "group"),
        value_name = "POLICY",
        env = "PORTWRIGHT_UDEV_ACCESS",
        help = "Access policy encoded in the rule [aliases: logind|seat, group|plugdev, all]"
    )]
    pub access: Access,

    /// Group granted access to the device node
    ///
    /// Implies `--access group`, so `--group dialout` is enough; the group must exist
    /// and the user must be a member of it. Ignored by the other access policies.
    #[arg(
        short,
        long,
        value_name = "GROUP",
        env = "PORTWRIGHT_UDEV_GROUP",
        help = "Group granted access, implies --access group [default: plugdev]"
    )]
    pub group: Option<String>,
}

impl RuleOptions {
    /// Group used by the `group` access policy, falling back to [`DEFAULT_GROUP`].
    pub fn group(&self) -> &str {
        self.group.as_deref().unwrap_or(DEFAULT_GROUP)
    }
}

#[derive(Debug, Subcommand)]
pub enum Udev {
    /// Print the rules to stdout
    ///
    /// Nothing is installed. To install the rules, pipe them to the rules file and reload udev:
    ///
    ///   portwright udev generate | sudo tee /etc/udev/rules.d/60-portwright.rules
    ///   sudo udevadm control --reload-rules
    ///   sudo udevadm trigger
    ///
    /// The default rules grant access to the user logged in at the computer. Without such a login,
    /// as on a CI runner, add `--group plugdev` and make the user a member of that group.
    ///
    /// To remove them:
    ///
    ///   sudo rm /etc/udev/rules.d/60-portwright.rules
    ///   sudo udevadm control --reload-rules
    ///   sudo udevadm trigger
    #[command(alias = "show", verbatim_doc_comment)]
    Generate {
        #[command(flatten)]
        rule: RuleOptions,

        /// Write to a file instead of stdout
        #[arg(short, long, value_name = "PATH")]
        output: Option<PathBuf>,
    },

    /// Report whether the rules are installed and the device is accessible
    ///
    /// Useful when a command fails with a permission error: it reports the installed
    /// rule, the owner/mode of the device node and whether the current user matches.
    Status {
        /// Path of the rules file to look for
        #[arg(
            short,
            long,
            default_value = DEFAULT_RULES_PATH,
            value_name = "PATH",
            env = "PORTWRIGHT_UDEV_RULES"
        )]
        path: PathBuf,
    },
}

impl RuleOptions {
    fn access(&self) -> udev::Access {
        match self.access {
            Access::Uaccess => udev::Access::Uaccess,
            Access::Group => udev::Access::Group(self.group().to_string()),
            Access::All => udev::Access::All,
        }
    }
}

pub fn run(ctx: &Context, command: Udev) -> anyhow::Result<ExitCode> {
    match command {
        Udev::Generate { rule, output } => generate(ctx, &rule, output.as_deref()),
        Udev::Status { path } => status(ctx, &path),
    }
}

fn generate(ctx: &Context, rule: &RuleOptions, output: Option<&Path>) -> anyhow::Result<ExitCode> {
    let text = udev::generate(&rule.access());
    match output {
        Some(path) => std::fs::write(path, text)?,
        None => ctx.host.stdout.writer().write_all(text.as_bytes())?,
    }
    Ok(ExitCode::Success)
}

fn status_json(status: &udev::Status) -> serde_json::Value {
    serde_json::json!({
        "ok": status.ok(),
        "rules": status.rules.iter().map(|r| serde_json::json!({
            "path": r.path,
            "access": r.access.as_ref().map(|a| a.name()),
            "current": r.current,
        })).collect::<Vec<_>>(),
        "devices": status.nodes.iter().map(|n| serde_json::json!({
            "usb_path": n.usb_path,
            "node": n.node,
            "mode": n.mode,
            "uid": n.uid,
            "gid": n.gid,
            "accessible": n.accessible,
        })).collect::<Vec<_>>(),
    })
}

struct StatusView<'a>(&'a udev::Status);

impl Render for StatusView<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let rules = th.key("rules");
        if self.0.rules.is_empty() {
            writeln!(
                out,
                "{rules}: {} (see `portwright udev generate --help`)",
                th.warn("not installed")
            )?;
        }
        for r in &self.0.rules {
            let policy = r.access.as_ref().map_or("custom", |a| a.name());
            let path = th.value(r.path.display());
            if r.current {
                writeln!(out, "{rules}: {path} ({policy})")?;
            } else {
                let differs = th.warn("differs from this version's rule");
                writeln!(out, "{rules}: {path} ({policy}, {differs})")?;
            }
        }
        if self.0.nodes.is_empty() {
            writeln!(out, "{}", th.dim("no dongle connected"))?;
        }
        for n in &self.0.nodes {
            let mode = n.mode.map_or("?".to_owned(), |m| format!("{m:04o}"));
            let ids = match (n.uid, n.gid) {
                (Some(u), Some(g)) => format!("uid {u} gid {g}"),
                _ => "owner unknown".to_owned(),
            };
            let access = if n.accessible {
                th.ok("accessible")
            } else {
                th.bad("NOT accessible to this user")
            };
            writeln!(
                out,
                "{} {}: {} mode {} {ids}, {access}",
                th.key("dongle"),
                th.value(&n.usb_path),
                th.value(n.node.display()),
                th.value(mode)
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        status_json(self.0)
    }
}

fn status(ctx: &Context, path: &Path) -> anyhow::Result<ExitCode> {
    let status = udev::status_here(path);
    Output::stdout(ctx).emit(&StatusView(&status))?;
    Ok(if status.ok() {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Format;
    use crate::output::render;

    #[test]
    fn status_text_and_json_without_anything() {
        let none = udev::Status {
            rules: vec![],
            nodes: vec![],
        };
        assert_eq!(
            render(Format::Text, &StatusView(&none)),
            "rules: not installed (see `portwright udev generate --help`)\nno dongle connected\n"
        );
        assert_eq!(status_json(&none)["ok"], false);
    }
}
