//! The standard and the lab firmware (API-85, CLI-93): an update keeps the variant a dongle runs, and a switch says what
//! changes and is agreed to.

use portwright_bench::{Bench, FirmwareVariant, LATEST_RELEASE, MockReleases, Run, Scene, Slot};
use portwright_cli::exit::ExitCode;
use portwright_core::mock::release::{LabAsStandard, mock_firmware_elf, mock_firmware_elf_of};

use crate::book_scripting::TWO_DONGLES;

const STANDARD: FirmwareVariant = FirmwareVariant::Standard;
const LAB: FirmwareVariant = FirmwareVariant::Lab;

fn json(run: &Run) -> serde_json::Value {
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    serde_json::from_str(&run.stdout).expect("the command prints JSON")
}

/// The variant `pw fw version` tells.
fn variant(bench: &Bench) -> String {
    let version = json(&bench.run("pw fw version --format json"));
    version["variant"].as_str().unwrap().to_owned()
}

/// The serial numbers of the dongles, as `pw` lists them.
fn serials(bench: &Bench) -> Vec<String> {
    let list = json(&bench.run("pw device list --format json"));
    let serial = |d: &serde_json::Value| d["serial"].as_str().unwrap().to_owned();
    list.as_array().unwrap().iter().map(serial).collect()
}

fn assert_not_restarted(bench: &Bench) {
    bench.with_state(|s| assert!(s.reboots.is_empty(), "{:?}", s.reboots));
}

/// A firmware ELF in a file.
fn elf_file(elf: &[u8]) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), elf).unwrap();
    file
}

#[test]
fn an_update_keeps_the_variant_without_a_question() {
    for (runs, name) in [(STANDARD, "standard"), (LAB, "lab")] {
        let bench = Bench::new(Scene::Phone).with_variant(runs);
        let updated = json(&bench.run("pw fw update --format json"));
        assert_eq!(updated["result"], "updated", "{updated}");
        assert_eq!(updated["new"]["variant"], name, "{updated}");
        assert_eq!(updated["new"]["version"], "0.25.0", "{updated}");
        // the variant it has is no switch
        let again = bench.run(&format!("pw fw update --force --variant {name}"));
        assert_eq!(again.code, ExitCode::Success, "{again:?}");
        assert!(!again.stderr.contains("gained"), "{again:?}");
        assert_eq!(variant(&bench), name);
    }
}

/// Both ways, and the settings are the same after each.
#[test]
fn a_switch_says_what_changes_and_keeps_the_settings() {
    let bench = Bench::new(Scene::Phone);
    for line in [
        "pw settings set button_action cycle-vbus",
        "pw settings set uart_plug '921600 8N1'",
    ] {
        let set = bench.run(line);
        assert_eq!(set.code, ExitCode::Success, "{set:?}");
    }
    let before = json(&bench.run("pw settings show --format json"));
    for (to, gained, lost) in [("lab", "CAN", "network"), ("standard", "network", "CAN")] {
        let switched = bench.run(&format!("pw fw update --variant {to} --yes"));
        assert_eq!(switched.code, ExitCode::Success, "{switched:?}");
        let line = |start: &str| {
            let mut lines = switched.stderr.lines();
            lines.find(|l| l.contains(start)).unwrap().to_owned()
        };
        assert!(line("gained: ").contains(gained), "{switched:?}");
        assert!(line("lost: ").contains(lost), "{switched:?}");
        assert_eq!(variant(&bench), to);
        assert_eq!(
            json(&bench.run("pw info --format json"))["firmware_variant"],
            to
        );
        assert_eq!(json(&bench.run("pw settings show --format json")), before);
    }
}

#[test]
fn a_switch_needs_a_yes() {
    let line = "pw fw update --variant lab";
    let bench = Bench::new(Scene::Phone);
    let refused = bench.run(line);
    assert_eq!(refused.code, ExitCode::BadArgs, "{refused:?}");
    assert!(refused.stderr.contains("needs --yes"), "{refused:?}");
    assert_not_restarted(&bench);

    let bench = Bench::new(Scene::Phone).with_typed("\nn\ny\n");
    for _ in 0..2 {
        let declined = bench.run(line);
        assert_eq!(declined.code, ExitCode::Failure, "{declined:?}");
        assert!(
            declined.stderr.contains("nothing was written"),
            "{declined:?}"
        );
        assert_not_restarted(&bench);
    }
    let agreed = bench.run(line);
    assert_eq!(agreed.code, ExitCode::Success, "{agreed:?}");
    bench.with_state(|s| assert_eq!(s.firmware_variant, LAB));
}

/// One question for all, which names each dongle that changes and no other.
#[test]
fn all_dongles_are_switched_with_one_question() {
    let bench = Bench::with_dongles(&TWO_DONGLES).with_typed("y\n");
    let serials = serials(&bench);
    let switched = bench.run("pw fw update --all --variant lab");
    assert_eq!(switched.code, ExitCode::Success, "{switched:?}");
    let questions = switched.stderr.matches("[y/N]").count();
    assert_eq!(questions, 1, "{switched:?}");
    let named = format!(
        "{}: from the standard to the lab firmware",
        serials.join(", ")
    );
    assert!(switched.stderr.contains(&named), "{named}: {switched:?}");
    // nothing to switch any more, so nothing to ask
    let again = bench.run("pw fw update --all --variant lab");
    assert_eq!(again.code, ExitCode::Success, "{again:?}");
    assert!(!again.stderr.contains("[y/N]"), "{again:?}");
}

/// A dongle of each variant: each gets its own image, checked on its own.
#[test]
fn all_dongles_keep_their_own_variant() {
    let slots: [Slot; 2] = TWO_DONGLES;
    let bench = Bench::with_dongles(&slots);
    let second = &serials(&bench)[1];
    let to_lab = format!("pw --device {second} fw update --variant lab --yes");
    assert_eq!(bench.run(&to_lab).code, ExitCode::Success);
    let updated = bench.run("pw fw update --all --force");
    assert_eq!(updated.code, ExitCode::Success, "{updated:?}");
    for image in ["fw-standard-0.25.0.elf", "fw-lab-0.25.0.elf"] {
        assert_eq!(updated.stdout.matches(image).count(), 1, "{updated:?}");
    }
    let kept = json(&bench.run(&format!("pw --device {second} fw version --format json")));
    assert_eq!(kept["variant"], "lab", "{kept}");
}

#[test]
fn a_file_of_the_other_variant_needs_the_option() {
    let elf = elf_file(&mock_firmware_elf_of(LAB, [0, 26, 0]));
    let path = elf.path().display();
    let bench = Bench::new(Scene::Phone);
    for (options, named) in [
        ("", "`--variant lab` switches"),
        ("--yes", "`--variant lab` switches"),
        ("--variant standard", "the ELF is the lab firmware"),
        ("--variant lab", "needs --yes"),
    ] {
        let refused = bench.run(&format!("pw fw update {path} {options}"));
        assert_ne!(refused.code, ExitCode::Success, "{options}: {refused:?}");
        assert!(refused.stderr.contains(named), "{options}: {refused:?}");
        assert_not_restarted(&bench);
    }
    let written = bench.run(&format!("pw fw update {path} --variant lab --yes"));
    assert_eq!(written.code, ExitCode::Success, "{written:?}");
    assert_eq!(variant(&bench), "lab");
}

/// A board in the bootloader cannot say what it ran: `--variant` says it, or the ELF, else `pw` says what it takes.
#[test]
fn a_first_flash_never_guesses_silently() {
    let lab_elf = elf_file(&mock_firmware_elf_of(LAB, [0, 26, 0]));
    let file = lab_elf.path().display().to_string();
    for (args, expected, is_told) in [
        (String::new(), "standard", true),
        ("--variant standard".to_owned(), "standard", false),
        ("--variant lab".to_owned(), "lab", false),
        (file.clone(), "lab", false),
    ] {
        let (bench, _boards) = Bench::blank_boards(1);
        let flashed = bench.run(&format!("pw fw first-flash {args}"));
        assert_eq!(flashed.code, ExitCode::Success, "{flashed:?}");
        let tells = flashed.stderr.contains("cannot say which firmware it had");
        assert_eq!(tells, is_told, "{args}: {flashed:?}");
        assert_eq!(variant(&bench), expected, "{args}");
    }
    let (bench, _boards) = Bench::blank_boards(1);
    let refused = bench.run(&format!("pw fw first-flash {file} --variant standard"));
    assert_eq!(refused.code, ExitCode::BadArgs, "{refused:?}");
}

/// A lab image renamed to the standard one: with its own signature, with the standard one, and signed as standard.
#[test]
fn a_lab_image_never_passes_as_standard() {
    use portwright_boot::image::{FLASH_START, IMAGE_END};
    const FLASH_BYTES: usize = (IMAGE_END - FLASH_START) as usize;
    for signature in [
        LabAsStandard::ItsOwnSignature,
        LabAsStandard::TheStandardSignature,
        LabAsStandard::SignedAsStandard,
    ] {
        let releases = MockReleases::new(LATEST_RELEASE).with_lab_as_standard(signature);
        let bench = Bench::new(Scene::Phone).with_releases(releases.clone());
        for line in ["pw fw update", "pw fw update --force", "pw fw update --all"] {
            let refused = bench.run(line);
            assert_eq!(
                refused.code,
                ExitCode::Failure,
                "{signature:?}: {refused:?}"
            );
            assert!(refused.stdout.is_empty(), "{signature:?}: {refused:?}");
        }
        assert_not_restarted(&bench);

        let (blank, boards) = Bench::blank_boards(1);
        let chip = boards.chip(0).unwrap();
        let before = chip.rom().memory(FLASH_START, FLASH_BYTES);
        let refused = blank.with_releases(releases).run("pw fw first-flash");
        assert_eq!(
            refused.code,
            ExitCode::Failure,
            "{signature:?}: {refused:?}"
        );
        let after = chip.rom().memory(FLASH_START, FLASH_BYTES);
        assert!(after == before, "{signature:?}: the flash changed");
    }
}

#[test]
fn a_command_the_variant_lacks_names_the_switch() {
    let bench = Bench::new(Scene::BootingBoard);
    let refused = bench.run("pw can status");
    assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
    assert_eq!(refused.stderr.lines().count(), 1, "{refused:?}");
    let named = "the standard firmware has no CAN; `pw fw update --variant lab` switches";
    assert!(refused.stderr.contains(named), "{refused:?}");
    // the file of a standard firmware is no way around it
    let elf = elf_file(&mock_firmware_elf([0, 26, 0]));
    let lab = bench.with_variant(LAB);
    let kept = lab.run(&format!("pw fw update {}", elf.path().display()));
    assert_ne!(kept.code, ExitCode::Success, "{kept:?}");
    assert_eq!(lab.run("pw can status").code, ExitCode::Success);
}
