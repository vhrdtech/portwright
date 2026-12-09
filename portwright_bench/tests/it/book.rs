//! The book's `pw` transcripts, in `docs/generated/`: each test runs a page's command lines on a fresh bench and
//! checks the file the page includes. A stale file fails; `just book-outputs` writes them all again. Every test here
//! is named `book_output_*`, so that `just book-outputs` finds it; files go under the page's own path.

use portwright_bench::{Bench, Scene};

/// Checks `docs/generated/<name>` against the transcript of `lines` on a fresh bench with `scene`, after a second
/// bench printed the same.
fn check_transcript(name: &str, scene: Scene, lines: &[&str]) {
    let transcript = Bench::new(scene).transcript(lines);
    assert_eq!(
        transcript,
        Bench::new(scene).transcript(lines),
        "two benches with {scene} print the same"
    );
    book_outputs::check(name, &transcript);
}

#[test]
fn book_output_measuring_current() {
    check_transcript(
        "basic/measuring_current/phone.txt",
        Scene::Phone,
        &[
            "pw power meter",
            "pw power watch --interval 500ms --count 4",
            "pw power totals",
        ],
    );
}

#[test]
fn book_output_cli_reference() {
    for page in portwright_cli::reference::pages() {
        book_outputs::check(&format!("reference/cli/{}.inc", page.name), &page.markdown);
    }
}

#[test]
fn book_output_exit_codes() {
    book_outputs::check(
        "reference/exit_codes/table.inc",
        &portwright_cli::reference::exit_codes(),
    );
    check_transcript(
        "reference/exit_codes/failures.txt",
        Scene::Phone,
        &[
            "pw --device nosuch info",
            "pw --format json --device nosuch info",
            "pw power frobnicate",
        ],
    );
}
