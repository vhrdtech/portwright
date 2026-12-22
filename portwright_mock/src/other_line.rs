//! A mock dongle whose firmware is on another wire line of `portwright_api` (CLI-66): only what a firmware update calls
//! ([portwright_api_update]), served from the same [MockState](super::MockState) until an update boots an image of
//! this host's line.

use portwright_board::boot::image::PageInfo;
use wire_weaver::WireWeaverAsyncApiBackend;
use wire_weaver::prelude::*;
use wire_weaver::ww_version::{FullVersion, Version, WireVersion};
use ww_board_info::BoardSummary;
use ww_firmware_info::FirmwareSummary;

use super::server::MockServer;
use super::server::api_impl::PortwrightApiConsts as ThisLineConsts;
use portwright_api_host::line::HOST_LINE_SINCE;

/// The wire line of a mock's firmware next to this host's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherLine {
    /// The line before: a firmware from before this host's line.
    Previous,
    /// The line after: a firmware newer than this host.
    Next,
}

impl OtherLine {
    /// The `portwright_api` a firmware on this line says it is: the last minor version before this host's line, or
    /// the next major one.
    pub(super) fn api(self) -> FullVersion<'static> {
        let since = HOST_LINE_SINCE;
        let version = match self {
            OtherLine::Previous if since.minor.0 > 0 => {
                Version::new(since.major.0, since.minor.0 - 1, 0)
            }
            OtherLine::Previous => Version::new(since.major.0.saturating_sub(1), 0, 0),
            OtherLine::Next => Version::new(since.major.0 + 1, 0, 0),
        };
        FullVersion::new("portwright_api", version)
    }

    /// Its wire version, the one of the API it serves.
    pub(super) fn wire(self) -> WireVersion {
        match self {
            OtherLine::Previous => portwright_api_update::LINE_BEFORE_WIRE_VERSION,
            OtherLine::Next => portwright_api_update::LINE_AFTER_WIRE_VERSION,
        }
    }
}

/// The module that serves one of the roots: `ww_codegen!` implements a server's requests once per type.
macro_rules! line_server {
    ($module:ident, $root:ident, $consts:ident) => {
        pub(super) mod $module {
            use super::*;

            /// The other line's server: the update calls, answered from the current mock's state.
            pub struct UpdateServer {
                pub inner: MockServer,
            }

            impl UpdateServer {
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

                async fn get_device_boot_page(
                    &mut self,
                    _cx: &mut Context<'_, impl EventOut>,
                ) -> GetResult<portwright_api_update::BootPage, CommonError<'_>> {
                    match self.inner.state.boot_page {
                        Some(PageInfo { layout, version }) => {
                            Value(portwright_api_update::BootPage { layout, version })
                        }
                        None => GetResult::Unimplemented,
                    }
                }
            }

            /// The same values as this line's mock.
            impl api_impl::$consts for UpdateServer {
                fn device_firmware_firmware(&self) -> FirmwareSummary<'_> {
                    self.inner.device_firmware_firmware()
                }

                const DEVICE_FIRMWARE_BUILD_ID: MaxLen<RefVec<'static, u8>, 32> =
                    <MockServer as ThisLineConsts>::DEVICE_FIRMWARE_BUILD_ID;

                const DEVICE_FIRMWARE_BUILD_RECORD: MaxLen<RefVec<'static, u8>, 512> =
                    <MockServer as ThisLineConsts>::DEVICE_FIRMWARE_BUILD_RECORD;

                fn device_board_board(&self) -> BoardSummary<'_> {
                    self.inner.device_board_board()
                }

                fn device_uid_ids(&self) -> MaxLen<RefVec<'_, ww_uid::UniqueId<'_>>, 4> {
                    self.inner.device_uid_ids()
                }
            }

            pub mod api_impl {
                wire_weaver::ww_codegen!(
                    portwright_api_update :: $root for super::UpdateServer,
                    server = true, no_alloc = true, use_async = true,
                    method_model = "_=immediate",
                    property_model = "_=get_set",
                    const_model = "BOARD|IDS|FIRMWARE=fn",
                    omit = ["device.board.REWORKS", "device.board.set_reworks"],
                    introspect = "with_docs",
                );
            }

            /// The other line's backend of the device's link.
            pub struct OtherBackend {
                pub api: FullVersion<'static>,
                pub server: UpdateServer,
            }

            impl WireWeaverAsyncApiBackend for OtherBackend {
                type Medium = ();
                type Lock = wire_weaver::CriticalSectionRawMutex;

                async fn process_bytes<'a>(
                    &mut self,
                    origin: &wire_weaver::CallContext,
                    out: &mut wire_weaver::EventQueue<'_, Self::Lock>,
                    medium: (),
                    data: &[u8],
                    scratch: &'a mut [u8],
                ) -> core::result::Result<&'a [u8], ShrinkWrapError> {
                    self.server
                        .process_request_from(origin, data, scratch, out, medium)
                        .await
                }

                fn version(&self) -> FullVersion<'_> {
                    self.api
                }
            }

            impl LineBackend for OtherBackend {
                fn mock(&mut self) -> &mut MockServer {
                    &mut self.server.inner
                }

                fn into_mock(self) -> MockServer {
                    self.server.inner
                }
            }
        }
    };
}

line_server!(before, LineBefore, LineBeforeConsts);
line_server!(after, LineAfter, LineAfterConsts);

/// The backend of either line.
pub(super) trait LineBackend: WireWeaverAsyncApiBackend<Medium = ()> {
    fn mock(&mut self) -> &mut MockServer;
    fn into_mock(self) -> MockServer;
}
