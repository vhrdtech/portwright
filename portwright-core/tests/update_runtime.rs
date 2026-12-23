//! `AnyLine::update_firmware` on a runtime that is dropped right after, as `pw fw update` does (CLI-64): no task of
//! the update may be polled while the runtime shuts down. The mock has no USB endpoint timers, so this passes also
//! without wire_weaver_client's join of the clock steering task; the deterministic test of that is in wire_weaver
//! (`prepared_disconnect::tests`).

use std::sync::{Arc, Mutex};

use portwright_core::any_line::AnyLine;
use portwright_core::first_flash::Boards;
use portwright_core::mock::release::{MockReleases, mock_firmware_elf};
use portwright_core::mock::{MockDevice, MockDeviceExt as _};
use portwright_core::release::{ReleaseSource, download};
use portwright_core::update::FirmwareImage;
use portwright_core::variant::{FirmwareVariant, VariantChange};

#[test]
fn runtime_dropped_after_an_update_does_not_panic() {
    let panics = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = panics.clone();
    std::panic::set_hook(Box::new(move |info| {
        seen.lock().unwrap().push(info.to_string());
    }));

    let releases = MockReleases::new([0, 28, 0]);
    let latest = releases.latest().unwrap();
    let image = download(
        &releases,
        &latest,
        FirmwareVariant::Standard,
        &mut |_, _| {},
    )
    .unwrap()
    .image;
    assert_eq!(
        image.update_bytes(),
        FirmwareImage::from_elf(&mock_firmware_elf([0, 28, 0]))
            .unwrap()
            .update_bytes()
    );

    let mock = MockDevice::start("core/update-runtime");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let report = runtime.block_on(async {
        let dongle = AnyLine::open_entry(mock.entry()).await.unwrap();
        dongle
            .update_firmware(&Boards::None, &image, VariantChange::Refuse, |_, _, _| {})
            .await
    });
    report.unwrap();
    // the closed links' tasks have ended: a runtime dropped now has nothing left to wind down
    drop(runtime);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let panics = panics.lock().unwrap();
    assert!(panics.is_empty(), "{panics:?}");
}
