//! `portwright udev` - manage the Linux udev rules that grant access to a dongle.
//!
//! Without a matching rule the character device is owned by `root`, so every command
//! that talks to the hardware fails with a permission error. `pw` itself never runs as root: `install` and
//! `uninstall` elevate only the write or removal of the rules file and `udevadm`, each step shown first.

use std::path::{Path, PathBuf};

use crate::{context::Context, exit::ExitCode};
use clap::{Args, Subcommand, ValueEnum, builder::ArgPredicate};
use portwright_core::udev;

/// Default location of the generated rules file.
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

/// Knobs shared by the commands that touch the filesystem.
#[derive(Debug, Clone, Args)]
pub struct FileOptions {
    /// Path of the rules file to write or remove
    #[arg(
        short,
        long,
        default_value = DEFAULT_RULES_PATH,
        value_name = "PATH",
        env = "PORTWRIGHT_UDEV_RULES"
    )]
    pub path: PathBuf,

    /// Show what would happen without touching the filesystem
    #[arg(short = 'n', long)]
    pub dry_run: bool,

    /// Do not run `udevadm control --reload-rules && udevadm trigger` afterwards
    ///
    /// Without a reload the change only takes effect after the dongle is replugged
    /// or the machine is rebooted.
    #[arg(long)]
    pub no_reload: bool,
}

#[derive(Debug, Subcommand)]
pub enum Udev {
    /// Write the rules to stdout for inspection
    ///
    /// Nothing is installed, and `pw` needs no root. Pipe the output to the rules file yourself, or save it to
    /// review and edit first:
    ///
    ///   portwright udev generate --group plugdev | sudo tee /etc/udev/rules.d/60-portwright.rules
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

    /// Install the rules and reload udev
    ///
    /// Writes the rules file and reloads udev so the change applies to an already
    /// connected dongle. Run it as your own user: only the file write and `udevadm`
    /// go through `sudo` (or `pkexec`), each shown before it runs. `pw` itself never
    /// runs as root.
    Install {
        #[command(flatten)]
        rule: RuleOptions,

        #[command(flatten)]
        file: FileOptions,

        /// Overwrite an existing rules file
        #[arg(long)]
        force: bool,
    },

    /// Remove previously installed rules and reload udev
    ///
    /// Only the file removal and `udevadm` go through `sudo` (or `pkexec`), as in `install`.
    #[command(alias = "remove")]
    Uninstall {
        #[command(flatten)]
        file: FileOptions,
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

    /// The `--access` / `--group` arguments that give `self` back, for the by-hand commands.
    fn args(&self) -> Vec<String> {
        let mut args = vec![
            "--access".to_string(),
            match self.access {
                Access::Uaccess => "uaccess",
                Access::Group => "group",
                Access::All => "all",
            }
            .to_string(),
        ];
        if matches!(self.access, Access::Group) {
            args.extend(["--group".to_string(), self.group().to_string()]);
        }
        args
    }
}

pub fn run(ctx: &Context, command: Udev) -> anyhow::Result<ExitCode> {
    match command {
        Udev::Generate { rule, output } => generate(&rule, output.as_deref()),
        Udev::Install { rule, file, force } => install(&rule, &file, force),
        Udev::Uninstall { file } => uninstall(&file),
        Udev::Status { path } => status(ctx, &path),
    }
}

fn generate(rule: &RuleOptions, output: Option<&Path>) -> anyhow::Result<ExitCode> {
    let text = udev::generate(&rule.access());
    match output {
        Some(path) => std::fs::write(path, text)?,
        None => print!("{text}"),
    }
    Ok(ExitCode::Success)
}

/// A program on `PATH`.
fn find_program(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(unix)]
fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

/// One command that needs root: the file write, the file removal and `udevadm`. `pw` itself never runs as root.
struct RootStep {
    argv: Vec<String>,
    /// Fed to the command's stdin (the rules for `tee`).
    stdin: Option<String>,
}

impl RootStep {
    fn new(argv: &[&str], stdin: Option<&str>) -> Self {
        Self {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            stdin: stdin.map(str::to_string),
        }
    }

    /// The command as the person would type it, `sudo` first.
    fn shown(&self) -> String {
        let mut line = format!("sudo {}", self.argv.join(" "));
        if self.stdin.is_some() {
            line.push_str("   (the rules go to its stdin)");
        }
        line
    }

    /// Runs the step, as is when already root, else through `sudo` (or `pkexec`). The step is shown first.
    fn run(&self) -> anyhow::Result<bool> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = if is_root() {
            let mut cmd = Command::new(&self.argv[0]);
            cmd.args(&self.argv[1..]);
            cmd
        } else if let Some(elevate) = find_program("sudo").or_else(|| find_program("pkexec")) {
            eprintln!("portwright: running as root: {}", self.shown());
            let mut cmd = Command::new(elevate);
            cmd.args(&self.argv);
            cmd
        } else {
            anyhow::bail!(
                "neither `sudo` nor `pkexec` is installed; run as root yourself: {}",
                self.shown()
            );
        };
        if self.stdin.is_some() {
            // `tee` echoes what it writes; the person has the rules already
            cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        }
        let mut child = cmd.spawn()?;
        if let (Some(text), Some(mut pipe)) = (&self.stdin, child.stdin.take()) {
            pipe.write_all(text.as_bytes())?;
        }
        Ok(child.wait()?.success())
    }
}

/// The steps that tell udev about the change, so it applies to a dongle that is already plugged in.
fn reload_steps() -> [RootStep; 2] {
    [
        RootStep::new(&["udevadm", "control", "--reload-rules"], None),
        RootStep::new(
            &[
                "udevadm",
                "trigger",
                "--subsystem-match=usb",
                "--action=add",
            ],
            None,
        ),
    ]
}

/// Runs `steps` in order; the first failure is an error naming it.
fn run_steps(steps: &[RootStep]) -> anyhow::Result<()> {
    for step in steps {
        anyhow::ensure!(step.run()?, "`{}` failed", step.argv.join(" "));
    }
    Ok(())
}

/// Tells how to do `steps` by hand where no `sudo` or `pkexec` exists.
fn print_manual(lines: &[String]) {
    eprintln!("portwright: no `sudo` or `pkexec` found; as root, run:");
    for line in lines {
        eprintln!("  {line}");
    }
}

fn install(rule: &RuleOptions, file: &FileOptions, force: bool) -> anyhow::Result<ExitCode> {
    let text = udev::generate(&rule.access());
    let path = file.path.display().to_string();
    let write = RootStep::new(&["tee", &path], Some(&text));
    let reload = reload_steps();
    if file.dry_run {
        println!("would write {path} ({}):\n{text}", rule.access().name());
        println!("through: {}", write.shown());
        if !file.no_reload {
            for step in &reload {
                println!("then: {}", step.shown());
            }
        }
        return Ok(ExitCode::Success);
    }
    let done = match udev::plan(&file.path, &text, force) {
        Ok(done) => done,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            eprintln!("portwright: {e}; `--force` overwrites it");
            return Ok(ExitCode::Failure);
        }
        Err(e) => return Err(e.into()),
    };
    if done == udev::Installed::Unchanged {
        eprintln!("portwright: {done:?}: {path}");
        return Ok(ExitCode::Success);
    }
    // Write as this user where the path allows it (a test directory), else only the write goes through root.
    match udev::install(&file.path, &text, force) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            if find_program("sudo")
                .or_else(|| find_program("pkexec"))
                .is_none()
            {
                let gen_args = rule.args().join(" ");
                let mut lines = vec![format!("pw udev generate {gen_args} | tee {path}")];
                lines.extend(reload_lines(file.no_reload));
                print_manual(&lines);
                return Ok(ExitCode::Failure);
            }
            if !write.run()? {
                eprintln!("portwright: `sudo tee {path}` failed");
                return Ok(ExitCode::Failure);
            }
        }
        Err(e) => return Err(e.into()),
    }
    eprintln!("portwright: {done:?}: {path}");
    if !file.no_reload {
        run_steps(&reload)?;
    }
    Ok(ExitCode::Success)
}

fn reload_lines(no_reload: bool) -> Vec<String> {
    if no_reload {
        return vec![];
    }
    reload_steps().iter().map(|s| s.argv.join(" ")).collect()
}

fn uninstall(file: &FileOptions) -> anyhow::Result<ExitCode> {
    let path = file.path.display().to_string();
    let remove = RootStep::new(&["rm", &path], None);
    if file.dry_run {
        println!("would remove {path}");
        println!("through: {}", remove.shown());
        return Ok(ExitCode::Success);
    }
    if !file.path.exists() {
        eprintln!("portwright: {path} is not installed");
        return Ok(ExitCode::Success);
    }
    match udev::remove(&file.path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            if find_program("sudo")
                .or_else(|| find_program("pkexec"))
                .is_none()
            {
                let mut lines = vec![format!("rm {path}")];
                lines.extend(reload_lines(file.no_reload));
                print_manual(&lines);
                return Ok(ExitCode::Failure);
            }
            if !remove.run()? {
                eprintln!("portwright: `sudo rm {path}` failed");
                return Ok(ExitCode::Failure);
            }
        }
        Err(e) => return Err(e.into()),
    }
    eprintln!("portwright: removed {path}");
    if !file.no_reload {
        run_steps(&reload_steps())?;
    }
    Ok(ExitCode::Success)
}

fn describe(status: &udev::Status) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if status.rules.is_empty() {
        let _ = writeln!(out, "rules: not installed (`portwright udev install`)");
    }
    for r in &status.rules {
        let policy = r.access.as_ref().map_or("custom", |a| a.name());
        let state = if r.current {
            ""
        } else {
            ", differs from this version's rule"
        };
        let _ = writeln!(out, "rules: {} ({policy}{state})", r.path.display());
    }
    if status.nodes.is_empty() {
        let _ = writeln!(out, "no dongle connected");
    }
    for n in &status.nodes {
        let mode = n.mode.map_or("?".to_string(), |m| format!("{m:04o}"));
        let ids = match (n.uid, n.gid) {
            (Some(u), Some(g)) => format!("uid {u} gid {g}"),
            _ => "owner unknown".to_string(),
        };
        let _ = writeln!(
            out,
            "dongle {}: {} mode {mode} {ids}, {}",
            n.usb_path,
            n.node.display(),
            if n.accessible {
                "accessible"
            } else {
                "NOT accessible to this user"
            }
        );
    }
    out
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

impl crate::output::Render for StatusView<'_> {
    fn text(&self, out: &mut dyn std::io::Write, _: &crate::theme::Theme) -> std::io::Result<()> {
        write!(out, "{}", describe(self.0))
    }

    fn json(&self) -> serde_json::Value {
        status_json(self.0)
    }
}

fn status(ctx: &Context, path: &Path) -> anyhow::Result<ExitCode> {
    let status = udev::status_here(path);
    crate::output::Output::stdout(ctx).emit(&StatusView(&status))?;
    Ok(if status.ok() {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_steps_are_only_the_file_and_udevadm() {
        let rule = RuleOptions {
            access: Access::Group,
            group: Some("dialout".into()),
        };
        assert_eq!(rule.args(), ["--access", "group", "--group", "dialout"]);
        assert_eq!(rule.access(), udev::Access::Group("dialout".into()));
        let write = RootStep::new(&["tee", "/x/60-portwright.rules"], Some("rules"));
        assert!(write.shown().starts_with("sudo tee /x/60-portwright.rules"));
        let reload = reload_lines(false);
        assert_eq!(reload[0], "udevadm control --reload-rules");
        assert!(reload[1].starts_with("udevadm trigger"));
        assert!(reload_lines(true).is_empty());
    }

    #[test]
    fn status_text_and_json_without_anything() {
        let none = udev::Status {
            rules: vec![],
            nodes: vec![],
        };
        assert!(describe(&none).contains("not installed"));
        assert_eq!(status_json(&none)["ok"], false);
    }
}
