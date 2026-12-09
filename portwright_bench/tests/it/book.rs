//! The book's `pw` transcripts, in `docs/generated/`: each test runs a page's command lines on a fresh bench and
//! checks the file the page includes. A stale file fails; `just book-outputs` writes them all again. Every test here
//! is named `book_output_*`, so that `just book-outputs` finds it; files go under the page's own path.

use portwright_bench::{Bench, LATEST_RELEASE, MockReleases, Scene};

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

/// Runs `setup` unrecorded on a fresh bench with `scene`, then each part's lines in turn on the same bench, and
/// checks each part's transcript against `docs/generated/<name>`, after a second bench printed the same. A page that
/// shows one session in several blocks takes one part per block.
fn check_session(scene: Scene, setup: &[&str], parts: &[(&str, &[&str])]) {
    let session = || {
        let bench = Bench::new(scene);
        for line in setup {
            bench.run(line);
        }
        parts
            .iter()
            .map(|(_, lines)| bench.transcript(lines))
            .collect::<Vec<_>>()
    };
    let transcripts = session();
    assert_eq!(
        transcripts,
        session(),
        "two benches with {scene} print the same"
    );
    for ((name, _), transcript) in parts.iter().zip(&transcripts) {
        book_outputs::check(name, transcript);
    }
}

#[test]
fn book_output_index() {
    check_transcript("index/status.txt", Scene::Phone, &["pw power status"]);
}

/// The first hour: a phone on the plug with its power off, as after plugging both in.
#[test]
fn book_output_first_hour() {
    check_session(
        Scene::Phone,
        &["pw power off", "pw power totals --reset"],
        &[
            ("intro/first_hour/find.txt", &["pw device list", "pw info"]),
            (
                "intro/first_hour/power_on.txt",
                &["pw power status", "pw power on", "pw power meter"],
            ),
            (
                "intro/first_hour/watch.txt",
                &[
                    "pw power watch --interval 500ms --count 6",
                    "pw power totals",
                ],
            ),
            ("intro/first_hour/off.txt", &["pw power off"]),
        ],
    );
}

/// The limits page: the phone charging at about 1.4 A, a trip current under it, then one over it.
#[test]
fn book_output_limits() {
    check_session(
        Scene::Phone,
        &[],
        &[
            (
                "intro/limits/trip.txt",
                &["pw power on --trip 1A", "pw power status"],
            ),
            (
                "intro/limits/rearm.txt",
                &["pw power on --trip 2A", "pw power status"],
            ),
        ],
    );
}

/// Checks `docs/generated/<name>` against the transcript of `lines` on a fresh bench from `bench`, after a second
/// one printed the same.
fn check_bench(name: &str, bench: impl Fn() -> Bench, lines: &[&str]) {
    let transcript = bench().transcript(lines);
    assert_eq!(
        transcript,
        bench().transcript(lines),
        "two benches print the same"
    );
    book_outputs::check(name, &transcript);
}

#[test]
fn book_output_firmware_update() {
    check_transcript(
        "basic/firmware_update/update.txt",
        Scene::Phone,
        &["pw fw version", "pw fw update", "pw fw version"],
    );
    check_bench(
        "basic/firmware_update/all.txt",
        || Bench::new(Scene::Phone).with_dongle(Scene::I2cSensor, "0047003A3133510B37363436"),
        &["pw device list", "pw fw update --all"],
    );
    check_bench(
        "basic/firmware_update/offline.txt",
        || Bench::new(Scene::Phone).with_releases(MockReleases::new(LATEST_RELEASE).offline()),
        &["pw fw version", "pw fw update"],
    );
    check_bench(
        "basic/firmware_update/mismatch.txt",
        || {
            Bench::new(Scene::Phone)
                .with_releases(MockReleases::new(LATEST_RELEASE).with_corrupt_image())
        },
        &["pw fw update"],
    );
}
