//! A mock dongle whose firmware is on an older wire line of `portwright_api` (CLI-66): the device contract of
//! `portwright_api` 0.9.0 ([portwright_api_w2]), served from the same [MockState](super::MockState) until a firmware
//! update boots an image of this host's line.

use wire_weaver::WireWeaverAsyncApiBackend;
use wire_weaver::prelude::*;
use wire_weaver::ww_version::{FullVersion, Version};
use ww_firmware_info::FirmwareSummary;

use super::server::MockServer;
use super::server::api_impl::PortwrightApiConsts as ThisLineConsts;

/// The `portwright_api` an old-line mock says it is: the firmware of portwright 0.29.0.
pub(super) const OLD_API: FullVersion<'static> =
    FullVersion::new("portwright_api", Version::new(0, 9, 0));

/// The old line's server: the device contract, answered from the current mock's state.
pub(super) struct OldLine {
    pub(super) inner: MockServer,
}

impl OldLine {
    async fn device_boot_boot_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_dfu::BootState> {
        Ready(ww_dfu::BootState::Confirmed)
    }

    async fn device_boot_confirm(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error>>> {
        Ready(Ok(()))
    }

    async fn device_boot_revert(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error>>> {
        Ready(Err(ww_dfu::Error::Unsupported.into()))
    }

    async fn device_boot_reboot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        into: ww_dfu::BootTarget,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error>>> {
        self.inner.state.reboots.push(into);
        Ready(Ok(()))
    }
}

/// The same values as this line's mock.
impl api_impl::PortwrightApiConsts for OldLine {
    fn device_firmware_firmware(&self) -> FirmwareSummary<'_> {
        self.inner.device_firmware_firmware()
    }

    const DEVICE_FIRMWARE_BUILD_ID: MaxLen<RefVec<'static, u8>, 32> =
        <MockServer as ThisLineConsts>::DEVICE_FIRMWARE_BUILD_ID;

    const DEVICE_FIRMWARE_BUILD_RECORD: MaxLen<RefVec<'static, u8>, 512> =
        <MockServer as ThisLineConsts>::DEVICE_FIRMWARE_BUILD_RECORD;

    fn device_uid_ids(&self) -> MaxLen<RefVec<'_, ww_uid::UniqueId<'_>>, 4> {
        self.inner.device_uid_ids()
    }
}

pub(super) mod api_impl {
    wire_weaver::ww_codegen!(
        portwright_api_w2 :: PortwrightApi for super::OldLine,
        server = true, no_alloc = true, use_async = true,
        method_model = "_=immediate",
        property_model = "_=get_set",
        const_model = "IDS|FIRMWARE=fn",
        introspect = "with_docs",
    );
}

/// The old line's backend of the device's link.
pub(super) struct OldBackend {
    pub(super) line: OldLine,
}

impl WireWeaverAsyncApiBackend for OldBackend {
    type Medium = ();
    type Lock = wire_weaver::CriticalSectionRawMutex;

    async fn process_bytes<'a>(
        &mut self,
        out: &mut wire_weaver::EventQueue<'_, Self::Lock>,
        medium: (),
        data: &[u8],
        scratch: &'a mut [u8],
    ) -> core::result::Result<&'a [u8], ShrinkWrapError> {
        self.line
            .process_request_bytes(data, scratch, out, medium)
            .await
    }

    fn version(&self) -> FullVersion<'_> {
        OLD_API
    }
}
