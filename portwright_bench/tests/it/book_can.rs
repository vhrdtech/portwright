//! The Advanced part's page on CAN (`docs/advanced/can.md`): its transcripts, with the mock's second node on the bus.

use portwright_bench::{Bench, FirmwareVariant, Scene};

use crate::book::{check_bench, check_session_on};

#[test]
fn book_output_can() {
    check_session_on(
        || Bench::new(Scene::BootingBoard).with_variant(FirmwareVariant::Lab),
        &["pw power on"],
        &[
            (
                "advanced/can/open.txt",
                &["pw vio set 3.3", "pw can open --bitrate 500k --fd 2M"],
            ),
            (
                "advanced/can/send.txt",
                &["pw can send 321#0102030405060708 322##1DEADBEEF"],
            ),
        ],
    );
}

/// The other node is unplugged: nobody acknowledges.
#[test]
fn book_output_can_alone() {
    check_bench(
        "advanced/can/alone.txt",
        || {
            let bench = Bench::new(Scene::BootingBoard).with_variant(FirmwareVariant::Lab);
            for line in ["pw power on", "pw vio set 3.3", "pw can open"] {
                bench.run(line);
            }
            bench.with_state(|s| s.can[0].node.connected = false);
            bench
        },
        &[
            "pw can send 321#01 --timeout 100ms",
            "pw can status --port plug",
        ],
    );
}

/// The page on the two firmwares (API-85): what a command says that the firmware lacks, then the switch.
#[test]
fn book_output_variants() {
    check_session_on(
        || Bench::new(Scene::BootingBoard),
        &[],
        &[
            ("advanced/variants/refused.txt", &["pw can status"]),
            (
                "advanced/variants/switch.txt",
                &["pw fw update --variant lab --yes", "pw can status"],
            ),
            (
                "advanced/variants/back.txt",
                &["pw fw update --variant standard --yes"],
            ),
        ],
    );
}
