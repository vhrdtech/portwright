//! What every command shares, as it writes through the host: colour is only added to the plain text (CLI-51), and
//! under `--format json` every message on stderr is JSON (CLI-52).

use portwright_bench::cast::plain;
use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;

/// Runs `args` after `pw` on one bench with colour and on another without: the plain run holds no escape code,
/// the coloured one adds only colour.
fn colour_only_adds_codes(scene: Scene, setup: &[&str], lines: &[&str]) {
    let (coloured, uncoloured) = (Bench::new(scene), Bench::new(scene));
    for line in setup {
        assert_eq!(coloured.run(line).code, ExitCode::Success, "{line}");
        assert_eq!(uncoloured.run(line).code, ExitCode::Success, "{line}");
    }
    for args in lines {
        let with = coloured.run(&format!("pw --color always {args}"));
        let without = uncoloured.run(&format!("pw --color never {args}"));
        assert_eq!(with.code, without.code, "{args}: {with:?}");
        assert!(with.stdout.contains('\x1b'), "{args}: {with:?}");
        assert_eq!(plain(&with.stdout), without.stdout, "{args}");
        assert_eq!(plain(&with.stderr), without.stderr, "{args}");
        assert!(!without.stdout.contains('\x1b'), "{args}: {without:?}");
        assert!(!without.stderr.contains('\x1b'), "{args}: {without:?}");
    }
}

#[test]
fn colour_only_adds_codes_to_the_text() {
    colour_only_adds_codes(
        Scene::Phone,
        &[],
        &[
            "device list",
            "device list --tree",
            "device info",
            "device reset-cause --clear",
            "power status",
            "power meter",
            "power watch --interval 500ms --count 2",
            "power totals",
            "header vbus on",
            "header relay status",
            "hub status",
            "input status",
            "pd status",
            "adc list",
            "adc read",
            "gpio status",
            "settings show",
            // all of it names the colour setting, which differs here
            "config show output",
            "config path",
            "debug pin get PWR_EN",
            "debug pins",
            "debug pins --diff",
            "debug ucpd",
            "debug reg 0x50000000 2",
        ],
    );
}

#[test]
fn colour_only_adds_codes_to_the_text_of_a_board() {
    colour_only_adds_codes(
        Scene::BootingBoard,
        &["pw vio set 3.3", "pw power on"],
        &[
            "vio status",
            "sbu status",
            "swd memtest --chip STM32G0B1CETx --speed 4000 --size 64K --seed 7",
        ],
    );
    colour_only_adds_codes(
        Scene::SensorNode,
        &[
            "pw vio set 3.3",
            "pw power on",
            "pw trace record --power-cycle --for 1500ms --out node.jsonl",
        ],
        &["trace view node.jsonl"],
    );
}

/// A warning, a note, a refusal and an error: each is one JSON object on a line of stderr, and carries no colour.
#[test]
fn messages_under_json_are_json() {
    let bench = Bench::new(Scene::Phone);
    for (line, key, code) in [
        ("header vbus on", "warning", ExitCode::Success),
        ("device reset-cause --clear", "note", ExitCode::Success),
        ("settings reset", "note", ExitCode::Success),
        ("config show nosuch", "error", ExitCode::BadArgs),
        ("debug pin set PA5 high low", "error", ExitCode::BadArgs),
        ("no-such-plugin", "error", ExitCode::BadArgs),
        ("pd caps", "error", ExitCode::DeviceError),
    ] {
        let run = bench.run(&format!("pw --format json --color always {line}"));
        assert_eq!(run.code, code, "{line}: {run:?}");
        assert_eq!(run.stderr.lines().count(), 1, "{line}: {run:?}");
        let message: serde_json::Value = serde_json::from_str(&run.stderr)
            .unwrap_or_else(|e| panic!("{line}: `{}` is not JSON: {e}", run.stderr));
        assert!(message.get(key).is_some(), "{line}: {message}");
    }
    let quiet = bench.run("pw -q settings reset");
    assert!(quiet.stderr.is_empty(), "{quiet:?}");
}
