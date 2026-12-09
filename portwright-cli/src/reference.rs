//! The command reference of the book: every command of the clap tree with its help text, as Markdown.
//!
//! Help is rendered without colour at a fixed width, so the page is the same on every PC. The page includes the
//! file a golden test writes (`portwright_bench/tests/it/book.rs`).

use clap::{Command, CommandFactory};

use crate::cli::Cli;

/// Width the help text is wrapped at.
const WIDTH: usize = 80;

/// One section per command, the program first and its subcommands depth first: a heading with the command line, then
/// its help in a `text` block. Hidden commands and the generated `help` command are left out.
pub fn markdown() -> String {
    let mut root = Cli::command();
    root.build();
    let mut out = String::new();
    section(&mut root, &mut vec![], &mut out);
    out
}

fn section(command: &mut Command, path: &mut Vec<String>, out: &mut String) {
    path.push(command.get_name().to_owned());
    let depth = path.len().min(5) + 1;
    let help = command
        .clone()
        .color(clap::ColorChoice::Never)
        .term_width(WIDTH)
        .max_term_width(WIDTH)
        .render_long_help()
        .to_string();
    // clap pads blank lines inside option blocks; editors and the pre-commit hooks strip that
    let help = help
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    out.push_str(&format!(
        "{} `{}`\n\n```text\n{}\n```\n\n",
        "#".repeat(depth),
        path.join(" "),
        help.trim_end()
    ));
    for sub in command.get_subcommands_mut() {
        if sub.is_hide_set() || sub.get_name() == "help" {
            continue;
        }
        section(sub, path, out);
    }
    path.pop();
}
