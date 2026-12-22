//! Every command writes through its host (CLI-52) and colours through the theme (CLI-51). Clippy refuses `print!` and
//! `eprintln!` in the library; this test finds the other ways past the host in the source.

use std::path::{Path, PathBuf};

/// What only the files of [EXCEPTIONS] may hold, outside their tests.
const FORBIDDEN: [&str; 5] = [
    "io::stdout()",
    "io::stderr()",
    "stderr.writer()",
    "\\x1b",
    "\\u{1b}",
];

/// The forbidden texts a file may hold all the same, and why.
const EXCEPTIONS: [(&str, &[&str], &str); 5] = [
    (
        "host.rs",
        &["io::stdout()", "io::stderr()"],
        "the one owner of the process's streams",
    ),
    (
        "messages.rs",
        &["stderr.writer()"],
        "the one writer of messages",
    ),
    (
        "output.rs",
        &["io::stderr()"],
        "asks whether the spinner has a terminal",
    ),
    (
        "commands/fw.rs",
        &["io::stderr()"],
        "asks whether the progress bar has a terminal",
    ),
    (
        "commands/power.rs",
        &["io::stderr()"],
        "hands stderr to the command it measures",
    ),
];

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

/// The forbidden texts in `source` before its tests, each with its line; comments left out. A call chain over several
/// lines counts as one line.
fn past_the_host(source: &str) -> Vec<(&'static str, String)> {
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines().take_while(|line| *line != "#[cfg(test)]") {
        let line = line.trim();
        match lines.last_mut() {
            _ if line.starts_with("//") => {}
            Some(chain) if line.starts_with('.') => chain.push_str(line),
            _ => lines.push(line.to_owned()),
        }
    }
    let mut found = Vec::new();
    for line in lines {
        for text in FORBIDDEN {
            if line.contains(text) {
                found.push((text, line.clone()));
            }
        }
    }
    found
}

#[test]
fn no_command_writes_past_the_host() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 30, "the sources are found: {files:?}");
    for file in files {
        let allowed = EXCEPTIONS
            .iter()
            .find(|(name, ..)| file == src.join(name))
            .map_or(&[][..], |(_, texts, _)| *texts);
        let source = std::fs::read_to_string(&file).unwrap();
        let (excepted, found): (Vec<_>, Vec<_>) = past_the_host(&source)
            .into_iter()
            .partition(|(text, _)| allowed.contains(text));
        assert!(found.is_empty(), "{}: {found:#?}", file.display());
        for text in allowed {
            assert!(
                excepted.iter().any(|(held, _)| held == text),
                "{} needs no exception for `{text}` any more",
                file.display()
            );
        }
    }
}

#[test]
fn the_check_finds_a_way_past_the_host() {
    let source = "// io::stdout()\nlet a = io::stderr();\nlet b = \"\\x1b[0m\";\nhost\n    .stderr\n    .writer()\n#[cfg(test)]\nio::stdout();\n";
    assert_eq!(
        past_the_host(source),
        [
            ("io::stderr()", "let a = io::stderr();".to_owned()),
            ("\\x1b", "let b = \"\\x1b[0m\";".to_owned()),
            ("stderr.writer()", "host.stderr.writer()".to_owned()),
        ]
    );
}
