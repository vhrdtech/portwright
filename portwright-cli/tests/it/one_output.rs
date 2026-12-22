//! Every command writes through its host (CLI-52) and colours through the theme (CLI-51). Clippy refuses `print!` and
//! `eprintln!` in the library; this test finds the other ways past the host in the source.

use std::path::{Path, PathBuf};

/// What only the files of [EXCEPTIONS] may hold, outside their tests.
const FORBIDDEN: [&str; 4] = ["io::stdout()", "io::stderr()", "\\x1b", "\\u{1b}"];

/// Files that need the process's own streams, and why.
const EXCEPTIONS: [(&str, &str); 4] = [
    ("host.rs", "the one owner of the process's streams"),
    ("output.rs", "asks whether the spinner has a terminal"),
    (
        "commands/fw.rs",
        "asks whether the progress bar has a terminal",
    ),
    (
        "commands/power.rs",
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

/// The lines of `source` before its tests that hold a forbidden text, comments left out.
fn past_the_host(source: &str) -> Vec<&str> {
    source
        .lines()
        .take_while(|line| *line != "#[cfg(test)]")
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter(|line| FORBIDDEN.iter().any(|text| line.contains(text)))
        .collect()
}

#[test]
fn no_command_writes_past_the_host() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 30, "the sources are found: {files:?}");
    for file in files {
        let excepted = EXCEPTIONS.iter().any(|(name, _)| file == src.join(name));
        let source = std::fs::read_to_string(&file).unwrap();
        let found = past_the_host(&source);
        if excepted {
            assert!(
                !found.is_empty(),
                "{} needs no exception any more",
                file.display()
            );
        } else {
            assert!(found.is_empty(), "{}: {found:#?}", file.display());
        }
    }
}

#[test]
fn the_check_finds_a_way_past_the_host() {
    let source = "// io::stdout()\nlet a = io::stderr();\nlet b = \"\\x1b[0m\";\n#[cfg(test)]\nio::stdout();\n";
    assert_eq!(
        past_the_host(source),
        ["let a = io::stderr();", "let b = \"\\x1b[0m\";"]
    );
}
