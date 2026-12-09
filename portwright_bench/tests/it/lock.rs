//! The host lock of a dongle (CORE-8) as `pw` shows it: a held dongle refuses, waits, and runs a job.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;

#[test]
fn a_held_dongle_refuses_with_the_holder_and_exit_code_6() {
    let bench = Bench::new(Scene::Phone);
    let job = bench.hold("ci job 42");
    let run = bench.run("pw power status");
    assert_eq!(run.code, ExitCode::Locked, "{run:?}");
    assert_eq!(run.code.code(), 6);
    assert!(run.stdout.is_empty(), "{run:?}");
    assert!(run.stderr.contains("is locked by `ci job 42`"), "{run:?}");
    assert!(run.stderr.contains("--lock-wait"), "{run:?}");

    let json = bench.run("pw --format json power status");
    let err: serde_json::Value = serde_json::from_str(&json.stderr).expect("a JSON error");
    assert_eq!(err["error"]["exit"], "locked", "{err}");

    drop(job);
    assert_eq!(bench.run("pw power status").code, ExitCode::Success);
}

#[test]
fn lock_wait_waits_for_the_holder() {
    let bench = Bench::new(Scene::Phone);
    let job = bench.hold("ci job 43");
    std::thread::scope(|s| {
        // the wait is a bound: the run ends as soon as the job lets go
        let run = s.spawn(|| bench.run("pw --lock-wait 5m power status"));
        // the line may start before or after the lock is dropped: either way it succeeds
        drop(job);
        let run = run.join().expect("the run does not panic");
        assert_eq!(run.code, ExitCode::Success, "{run:?}");
    });
}

#[test]
fn a_wait_that_runs_out_says_how_long_it_waited() {
    let bench = Bench::new(Scene::Phone);
    let _job = bench.hold("ci job 44");
    let run = bench.run("pw --lock-wait 100ms power status");
    assert_eq!(run.code, ExitCode::Locked, "{run:?}");
    assert!(run.stderr.contains("(waited 100ms)"), "{run:?}");
}

#[test]
fn device_lock_runs_the_command_and_hands_the_lock_down() {
    let bench = Bench::new(Scene::Phone);
    let ok = bench.run("pw device lock -- sh -c 'test -n \"$PORTWRIGHT_LOCKED\"'");
    assert_eq!(ok.code, ExitCode::Success, "{ok:?}");
    let failed = bench.run("pw device lock -- sh -c 'exit 3'");
    assert_eq!(failed.code, ExitCode::Failure, "{failed:?}");
    assert!(failed.stderr.contains("exit status: 3"), "{failed:?}");
}

#[test]
fn device_lock_is_refused_while_another_job_holds_the_dongle() {
    let bench = Bench::new(Scene::Phone);
    let _job = bench.hold("first job");
    let run = bench.run("pw device lock -- true");
    assert_eq!(run.code, ExitCode::Locked, "{run:?}");
    assert!(run.stderr.contains("`first job`"), "{run:?}");
}
