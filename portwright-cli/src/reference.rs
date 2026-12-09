//! The command reference of the book: every command of the clap tree with its help text, as Markdown.
//!
//! Help is rendered without colour at a fixed width, so the pages are the same on every PC. The book has one page per
//! top-level command and an index; each includes a file a golden test writes
//! (`portwright_bench/tests/it/book.rs`).

use clap::{Command, CommandFactory};

use crate::cli::Cli;

/// Width the help text is wrapped at.
const WIDTH: usize = 80;

/// One generated file of the reference.
pub struct Page {
    /// File stem: `index`, or the top-level command's name.
    pub name: String,
    /// The Markdown the page includes.
    pub markdown: String,
}

/// The index (the program's own help with global options, and a link to every command's page) and one page per
/// top-level command, the command first and its subcommands after it, depth first. Hidden commands and the
/// generated `help` command are left out.
pub fn pages() -> Vec<Page> {
    let mut root = Cli::command();
    root.build();
    let mut index = String::new();
    section(&mut root.clone(), &mut vec![], 2, false, &mut index);
    index.push_str("## Commands\n\n");
    let program = root.get_name().to_owned();
    let mut pages = vec![];
    for sub in root.get_subcommands_mut().filter(|s| listed(s)) {
        let about = sub.get_about().map(ToString::to_string).unwrap_or_default();
        let name = sub.get_name().to_owned();
        index.push_str(&format!("- [`{name}`](cli/{name}.md): {about}\n"));
        let mut markdown = String::new();
        section(sub, &mut vec![program.clone()], 2, true, &mut markdown);
        // sections are separated by a blank line; the page ends with a single newline
        markdown.truncate(markdown.trim_end().len());
        markdown.push('\n');
        pages.push(Page { name, markdown });
    }
    pages.insert(
        0,
        Page {
            name: "index".into(),
            markdown: index,
        },
    );
    pages
}

/// The table of exit codes of the book's exit code page: number, name and meaning, from [crate::exit::ExitCode::ALL].
pub fn exit_codes() -> String {
    let mut out = String::from("| Code | Name | Meaning |\n|---|---|---|\n");
    for code in crate::exit::ExitCode::ALL {
        out.push_str(&format!(
            "| {} | `{}` | {} |\n",
            code.code(),
            code.name(),
            code.meaning()
        ));
    }
    out
}

fn listed(command: &Command) -> bool {
    !command.is_hide_set() && command.get_name() != "help"
}

/// Appends the section of `command` and, when `recurse`, of its subcommands.
fn section(
    command: &mut Command,
    path: &mut Vec<String>,
    level: usize,
    recurse: bool,
    out: &mut String,
) {
    path.push(command.get_name().to_owned());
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
        "{} `{}`\n\n```help\n{}\n```\n\n",
        "#".repeat(level.min(6)),
        path.join(" "),
        help.trim_end()
    ));
    if recurse {
        for sub in command.get_subcommands_mut().filter(|s| listed(s)) {
            section(sub, path, level + 1, true, out);
        }
    }
    path.pop();
}
