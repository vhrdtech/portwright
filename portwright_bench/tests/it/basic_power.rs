//! The Basic part's power and USB data pages (`docs/basic/`): their `pw` transcripts in `docs/generated/basic/`,
//! and the behaviour those pages promise.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;

/// VBUS_SW has no current measurement, so `header vbus on` takes no `--trip`; its warning reaches `pw`'s stderr.
#[test]
fn header_vbus_on_warns_and_has_no_trip() {
    let bench = Bench::new(Scene::Phone);
    let trip = bench.run("pw header vbus on --trip 1A");
    assert_eq!(trip.code, ExitCode::BadArgs, "{trip:?}");
    let on = bench.run("pw header vbus on");
    assert_eq!(on.code, ExitCode::Success, "{on:?}");
    assert_eq!(on.stdout, "header vbus: on\n");
    assert!(
        on.stderr
            .contains("not a regulated 5 V supply (measured 4.96 V)"),
        "{on:?}"
    );
    let quiet = bench.run("pw -q header vbus on");
    assert!(quiet.stderr.is_empty(), "{quiet:?}");
}
