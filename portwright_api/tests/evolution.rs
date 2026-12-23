//! The API compared with its snapshots in `api_snapshots/` (`just api-check`): fails when the snapshot of the
//! current version is missing or differs from the source, and when it changed without the version bump the change
//! needs. `just api-save` (`WW_API_SAVE=1 cargo test -p portwright_api --test evolution`) saves the current version's
//! snapshot. WireWeaver's docs/evolution/checker_tool.md explains the check, docs/evolution/rules.md the rules.

#[test]
fn api_evolution() {
    wire_weaver_evolution::Check::new(env!("CARGO_MANIFEST_DIR"))
        .require_current(true)
        .assert();
}

/// 0.13.2 only takes the unit names of exact_units 0.2: neither version reads the other's bytes differently.
#[test]
fn api_0_13_1_and_0_13_2_are_the_same_on_the_wire() {
    let snapshot = |version: &str| {
        let file = format!(
            "{}/api_snapshots/portwright_api_{version}.ron",
            env!("CARGO_MANIFEST_DIR")
        );
        wire_weaver_evolution::snapshot_files::parse(file.as_ref()).expect("a saved snapshot")
    };
    let (before, after) = (snapshot("0_13_1"), snapshot("0_13_2"));
    for (host, device) in [(&before, &after), (&after, &before)] {
        let report = wire_weaver_evolution::compare(host, device).expect("snapshots compare");
        assert!(report.breaking.is_empty(), "{:?}", report.breaking);
        assert_eq!(report.wire_bump, wire_weaver_evolution::WireBump::None);
        assert_eq!(report.old_wire, report.new_wire);
    }
}
