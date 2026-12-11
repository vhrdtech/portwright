//! The `pw` transcripts of the book's Nomicon part: the meter's samples and readings, the firmware's versions, and
//! the totals that `reset_totals` restarts, on the mock phone. Named `book_output_*` like those in `book.rs`, so
//! `just book-outputs` writes them.

use portwright_bench::Scene;

use super::book::{check_session, check_transcript};

#[test]
fn book_output_power_path() {
    check_session(
        Scene::Phone,
        &[],
        &[
            (
                "nomicon/power_path/samples.txt",
                &["pw power watch --samples --count 5"],
            ),
            (
                "nomicon/power_path/readings.txt",
                &["pw power watch --interval 10ms --count 5"],
            ),
        ],
    );
}

#[test]
fn book_output_firmware() {
    check_transcript(
        "nomicon/firmware/info.txt",
        Scene::Phone,
        &["pw device info"],
    );
}

#[test]
fn book_output_own_api_method() {
    check_session(
        Scene::Phone,
        &["pw power watch --interval 1s --count 3"],
        &[(
            "nomicon/own_api_method/totals.txt",
            &["pw power totals", "pw power totals --reset"],
        )],
    );
}
