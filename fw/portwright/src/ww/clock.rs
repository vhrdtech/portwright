//! `clock`: `ww_timebase::Clock` (API-57), served through embedded_bedrock's `bedrock_sync` (DEV-13): the host's
//! `steer` points discipline Portwright's local clock onto UTC, which `src/led.rs` then aligns the status LEDs to
//! (FW-44, `crate::sync::SYNC`). No sync line on this board (`ClockServer::NO_LINE`, so `configure_sync` always
//! answers `Unsupported` and `set_time_of_day` always `WrongState`) and no oscillator backend (HSI16 trim is too
//! coarse, decided 21 Oct 2026).

use super::{Context, ServerState};
use crate::sync::SYNC;
use bedrock_sync::clock::ClockServer;
use portwright_api::Cause;
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, Second};
use ww_timebase::{ClockInfo, DateTime, SteerPoint, SyncConfig, SyncSource, SyncStatus};

/// Local or shared time as the API's `Clock` writes it: `U32` microseconds, which start over every 71.6 minutes, while
/// `ww_timebase` promises the full width (FW-124: `ww_numeric`'s `u64` does not fit in the flash).
/// `now()`, `info()`, `time_map` and `sync_status` share this function on purpose: a host writes its `steer` points in
/// the prefix and storage that `now()` answered with, and refuses a clock that changes them.
fn to_second(us: u64) -> Second {
    Second::from_parts(Prefix::Micro, NumericValue::U32(us as u32))
}

/// `clock`'s state besides `crate::sync::SYNC`: the sync line's configuration (always `Off` here) and whether a
/// host is subscribed to `time_map`.
pub(super) struct ClockState {
    server: ClockServer,
    /// Per client.
    time_map_open: [bool; super::CLIENTS],
}

impl ClockState {
    pub(super) const fn new() -> Self {
        ClockState {
            server: ClockServer::new(to_second),
            time_map_open: [false; super::CLIENTS],
        }
    }
}

impl ServerState {
    // ww_timebase::Clock at clock

    pub(super) fn clock_now(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<Second> {
        Ready(to_second(bedrock_sync::Sync::local_us()))
    }

    pub(super) fn clock_info(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ClockInfo<'_>> {
        Ready(ClockInfo {
            resolution: to_second(1),
            source: MaxLen::new_unchecked("TIM4"),
            sync_formats: MaxLen::new_unchecked(RefVec::Slice {
                slice: ClockServer::NO_LINE,
            }),
        })
    }

    pub(super) fn clock_time_map(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.clock.time_map_open[self.active as usize] = true;
        Ready(())
    }

    pub(super) fn close_clock_time_map(&mut self, _cx: &mut Context<'_, impl EventOut>) {
        self.clock.time_map_open[self.active as usize] = false;
    }

    pub(super) fn sideband_clock_time_map(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _sideband: ww_client_server::StreamSideband,
    ) -> Option<ww_client_server::StreamSideband> {
        None
    }

    pub(super) fn clock_configure_sync(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        config: SyncConfig,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Ready(
            self.clock
                .server
                .configure_sync(config, ClockServer::NO_LINE)
                .map_err(CommonError::with_detail_type),
        )
    }

    pub(super) fn clock_sync_config(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<SyncConfig> {
        Ready(self.clock.server.sync_config())
    }

    pub(super) fn clock_sync_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<SyncStatus<'_>> {
        Ready(SYNC.with(|clock, now_us| self.clock.server.sync_status(clock, now_us)))
    }

    /// Portwright is never a sync master (no line): always `WrongState`.
    pub(super) fn clock_set_time_of_day(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _t: DateTime,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Ready(Err(CommonError::WrongState {
            reason: Detail::Typed(Cause::ClockNoSync),
        }))
    }

    /// A `time_map` point is pushed right after, if a host is subscribed: the host polls `steer` about once a
    /// second while synced, which satisfies `time_map`'s "about once a second while synced" on its own.
    pub(super) async fn clock_steer(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        point: SteerPoint<'_>,
    ) -> RpcResult<Result<Option<SyncSource>, CommonError<'_, Cause>>> {
        let result = SYNC.with(|clock, now_us| self.clock.server.steer(clock, now_us, &point));
        if result.is_ok()
            && self.clock.time_map_open[self.active as usize]
            && let Some(tp) =
                SYNC.with(|clock, now_us| self.clock.server.time_map_point(clock, now_us))
        {
            let _ = super::server_impl::stream_data_ser()
                .clock()
                .time_map_send(&tp, cx)
                .await;
        }
        Ready(result.map_err(CommonError::with_detail_type))
    }

    pub(super) fn clock_shared_now(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Option<ww_timebase::UnixMicros<u64>>> {
        Ready(SYNC.with(|clock, now_us| self.clock.server.shared_now(clock, now_us)))
    }

    /// No sync line to list: `set_sources` only ever orders `Host` against nothing, so the only sensible lists are
    /// the default (`None`) and `[Host]`; both just round-trip through `ClockServer`.
    pub(super) fn clock_set_sources(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        sources: Option<MaxLen<RefVec<'_, SyncSource>, 8>>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Ready(SYNC.with(|clock, _now_us| {
            self.clock
                .server
                .set_sources(clock, sources, ClockServer::NO_LINE)
                .map_err(CommonError::with_detail_type)
        }))
    }

    pub(super) fn clock_sources(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Option<MaxLen<RefVec<'_, SyncSource>, 8>>> {
        Ready(self.clock.server.sources())
    }
}
