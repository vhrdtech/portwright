//! `i2c[]`: 0 = plug SBU (I2C1), 1 = header IO7/IO8 (I2C3) (`ww_i2c::I2c`, API-16). The bus task (`src/i2c.rs`)
//! does the transfers; the handlers check the request (`portwright_board::i2c`), take the pins and wait for it.

use super::ServerState;
use crate::i2c::{self, Op, Reply, Req, Xfer};
use cnt::cnt;
use portwright_api::Orientation;
use portwright_board::i2c::{self as rules, Bus, Failure, Lines, OpShape, Reject, Setup};
use portwright_board::pins::Denied;
use portwright_board::vio;
use wire_weaver::prelude::*;
use ww_i2c::I2cError;

/// A capability limit as the bounded type the API wants: every one is a constant within its bounds.
macro_rules! limit {
    ($q:expr) => {
        match $q.to_fixed() {
            Some(v) => v,
            None => defmt::unreachable!(),
        }
    };
}

type Err<'a> = wire_weaver::Error<'a, I2cError>;

const DRIVER: &str = "STM32G0 I2C";

fn bus(index_chain: [ww_client_server::ResourceIndex; 1]) -> Option<Bus> {
    Bus::from_index(index_chain[0].get().0)
}

fn reject(r: Reject) -> Err<'static> {
    cnt!(i2c_rejected: u32);
    match r {
        Reject::InvalidArgument => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: MaxLen::new_unchecked("outside what the bus does"),
        },
        Reject::Unsupported => CommonError::Unsupported,
        Reject::BufferTooBig => return wire_weaver::Error::Api(I2cError::BufferTooBig),
    }
    .into()
}

fn in_use(by: portwright_board::pins::Holder) -> Err<'static> {
    CommonError::InUse {
        by: MaxLen::new_unchecked(portwright_board::pins::holder_name(by)),
    }
    .into()
}

fn failure(f: Failure) -> Err<'static> {
    match f {
        Failure::Nack { op } => wire_weaver::Error::Api(I2cError::Nack {
            op: ww_si::Index::new(op),
            at: None,
        }),
        Failure::Arbitration => wire_weaver::Error::Api(I2cError::Arbitration),
        Failure::Bus => wire_weaver::Error::Api(I2cError::Bus),
        Failure::ClockStretch => wire_weaver::Error::Api(I2cError::ClockStretch),
        Failure::BusStuck { scl_low, sda_low } => {
            wire_weaver::Error::Api(I2cError::BusStuck { scl_low, sda_low })
        }
        Failure::Timeout => CommonError::Timeout.into(),
        Failure::NoPower => CommonError::NoPower {
            rail: MaxLen::new_unchecked("bus pull-ups"),
        }
        .into(),
    }
}

fn wrong_state() -> Err<'static> {
    CommonError::WrongState {
        reason: MaxLen::new_unchecked("i2c not configured as a master"),
    }
    .into()
}

fn address(a: ww_i2c::I2cAddress) -> Result<u8, Err<'static>> {
    match a {
        ww_i2c::I2cAddress::Seven(a) => Ok(a.value()),
        ww_i2c::I2cAddress::Ten(_) => Err(CommonError::Unsupported.into()),
    }
}

fn time(start_us: u32, end_us: u32) -> ww_i2c::I2cTransactionTimeRange {
    ww_i2c::I2cTransactionTimeRange {
        start: ww_si::Second::micro(start_us),
        end: ww_si::Second::micro(end_us),
    }
}

fn delay_ms(d: Option<ww_si::Second>) -> Result<u32, Err<'static>> {
    let Some(d) = d else { return Ok(0) };
    d.to_in::<u32>(
        ww_si::Prefix::Milli,
        ww_si::Rounding::Ceil,
        ww_si::Overflow::Checked,
    )
    .filter(|ms| *ms <= rules::DELAY_AFTER_MS_MAX)
    .ok_or_else(|| reject(Reject::InvalidArgument))
}

fn lines_state(l: Lines) -> ww_i2c::I2cLinesState {
    ww_i2c::I2cLinesState {
        is_scl_high: l.scl,
        is_sda_high: l.sda,
        scl: None,
        sda: None,
    }
}

fn empty_xfer(addr: u8, delay_after_ms: u32) -> Xfer {
    Xfer {
        addr,
        ops: [OpShape::Write(0); rules::OPS_MAX],
        n_ops: 0,
        data: [0; i2c::WRITE_BUF],
        delay_after_ms,
    }
}

/// The bus must be on: `configure` as a master came first.
fn on(bus: Bus) -> Result<(), Err<'static>> {
    if i2c::running(bus).is_some() {
        Ok(())
    } else {
        Err(wrong_state())
    }
}

/// Answer buffers (the reply borrows them).
pub(super) struct I2cState {
    read: [u8; i2c::READ_BUF],
    found: [ww_i2c::I2cAddress; rules::SCAN_MAX],
    levels: [ww_si::Volt; 1],
    speeds: [ww_si::Hertz; 2],
}

impl I2cState {
    pub(super) fn new() -> Self {
        // 8 is a valid 7-bit address, whatever the host does
        let Some(first) = ww_i2c::I2cAddress::seven(rules::SCAN_RANGE.0) else {
            defmt::unreachable!()
        };
        Self {
            read: [0; i2c::READ_BUF],
            found: [first; rules::SCAN_MAX],
            levels: [ww_si::Volt::milli(vio::FIXED_MV)],
            speeds: rules::SPEEDS_HZ.map(ww_si::Hertz::base),
        }
    }
}

impl ServerState {
    // Both buses of the plan are there.
    pub(super) fn valid_indices_root_i_2_c(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    // ww_i2c::I2c at i2c[]

    pub(super) fn i2c_i2c_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_i2c::I2cCapabilities<'_>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        Ready(ww_i2c::I2cCapabilities {
            driver_name: MaxLen::new_unchecked(DRIVER),
            master_supported: true,
            monitor_supported: false,
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.i2c.levels,
            }),
            io_level_min: None,
            io_level_max: None,
            pullups: bus == Bus::Plug,
            min_freq: ww_si::Hertz::kilo(10),
            max_freq: ww_si::Hertz::kilo(400),
            speeds: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.i2c.speeds,
            }),
            stretch_timeout: Some(ww_i2c::I2cTimeRange {
                min: ww_si::Second::milli(1),
                max: ww_si::Second::milli(1000),
            }),
            max_write_len: limit!(ww_si::Quantity::<ww_i2c::Byte>::new(
                ww_si::Prefix::Unit,
                rules::WRITE_LEN_MAX as u16
            )),
            max_read_len: limit!(ww_si::Quantity::<ww_i2c::Byte>::new(
                ww_si::Prefix::Unit,
                rules::READ_LEN_MAX as u16
            )),
            max_write_read_len: limit!(ww_si::Quantity::<ww_i2c::Byte>::new(
                ww_si::Prefix::Unit,
                rules::WRITE_READ_LEN_MAX as u8
            )),
            max_ops: limit!(ww_si::Quantity::<ww_i2c::Op>::new(
                ww_si::Prefix::Unit,
                rules::OPS_MAX as u8
            )),
            ten_bit_addresses: false,
            zero_length_write: false,
            bus_recovery: true,
        })
    }

    pub(super) async fn i2c_i2c_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_i2c::I2cConfig,
    ) -> RpcResult<Result<ww_i2c::I2cConfig, Err<'_>>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        let (speed, monitor, stretch) = match config.mode {
            ww_i2c::I2cMode::Disabled => {
                i2c::release(bus).await;
                return Ready(Ok(config));
            }
            ww_i2c::I2cMode::MonitorOnly | ww_i2c::I2cMode::Unknown(_) => {
                return Ready(Err(reject(Reject::Unsupported)));
            }
            ww_i2c::I2cMode::Master {
                speed,
                monitor,
                stretch_timeout,
            } => (speed, monitor, stretch_timeout),
        };
        let hz = speed.to_in::<u32>(
            ww_si::Prefix::Unit,
            ww_si::Rounding::Truncate,
            ww_si::Overflow::Checked,
        );
        let stretch_ms = stretch.map(|s| {
            s.to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Ceil,
                ww_si::Overflow::Checked,
            )
            .unwrap_or(u32::MAX)
        });
        let level_mv = config.io_level.map(|v| {
            v.to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Truncate,
                ww_si::Overflow::Checked,
            )
            .unwrap_or(u32::MAX)
        });
        let current_stretch = i2c::running(bus).map_or(rules::STRETCH_DEFAULT_MS, |r| r.1);
        let setup = match hz {
            None => Err(Reject::InvalidArgument),
            Some(hz) => rules::check_master(
                hz,
                monitor,
                stretch_ms,
                current_stretch,
                level_mv,
                vio::FIXED_MV,
            ),
        };
        let Setup::Master {
            freq_hz,
            stretch_ms,
        } = (match setup {
            Ok(s) => s,
            Err(r) => return Ready(Err(reject(r))),
        })
        else {
            return Ready(Err(reject(Reject::Unsupported)));
        };
        match i2c::take(bus).await {
            Ok(()) => {}
            Err(Denied::InUse(by)) => return Ready(Err(in_use(by))),
            Err(_) => return Ready(Err(reject(Reject::Unsupported))),
        }
        let o = match crate::swd::orientation() {
            Orientation::Swapped => Orientation::Swapped,
            _ => Orientation::Normal,
        };
        let _ = i2c::call(
            bus,
            Req::On {
                freq_hz,
                stretch_ms,
                o,
            },
        )
        .await;
        Ready(Ok(ww_i2c::I2cConfig {
            mode: ww_i2c::I2cMode::Master {
                speed: ww_si::Hertz::base(freq_hz),
                monitor: false,
                stretch_timeout: Some(ww_si::Second::milli(stretch_ms)),
            },
            io_level: Some(ww_si::Volt::milli(vio::FIXED_MV)),
        }))
    }

    pub(super) async fn i2c_i2c_write(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        data: wire_weaver::shrink_wrap::MaxLen<wire_weaver::shrink_wrap::RefVec<'_, u8>, 512>,
        delay_after: Option<ww_si::Second>,
    ) -> RpcResult<Result<ww_i2c::I2cTransactionTimeRange, Err<'_>>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        let r = async {
            on(bus)?;
            let addr = address(addr)?;
            let bytes = data.as_slice();
            rules::check_write(bytes.len()).map_err(reject)?;
            let mut x = empty_xfer(addr, delay_ms(delay_after)?);
            x.data[..bytes.len()].copy_from_slice(bytes);
            x.ops[0] = Op::Write(bytes.len());
            x.n_ops = 1;
            match i2c::call(bus, Req::Transfer(x)).await {
                Reply::Time { start_us, end_us } => Ok(time(start_us, end_us)),
                Reply::Failed(f) => Err(failure(f)),
                _ => Err(wrong_state()),
            }
        }
        .await;
        Ready(r)
    }

    pub(super) async fn i2c_i2c_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        kind: ww_i2c::I2cReadKind<'_>,
        len: ww_si::Bytes<u16>,
        delay_after: Option<ww_si::Second>,
    ) -> RpcResult<Result<ww_i2c::I2cReadEnvelope<'_>, Err<'_>>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        let r = async {
            on(bus)?;
            let addr = address(addr)?;
            let len = len.get() as usize;
            let mut x = empty_xfer(addr, delay_ms(delay_after)?);
            let w = match kind {
                ww_i2c::I2cReadKind::Unknown(_) => return Err(reject(Reject::Unsupported)),
                ww_i2c::I2cReadKind::Plain => None,
                ww_i2c::I2cReadKind::RepeatedStart { write } => {
                    let b = write.as_slice();
                    if b.len() > rules::WRITE_READ_LEN_MAX {
                        return Err(reject(Reject::BufferTooBig));
                    }
                    x.data[..b.len()].copy_from_slice(b);
                    Some(b.len())
                }
            };
            rules::check_read(w, len).map_err(reject)?;
            let mut n = 0;
            if let Some(w) = w {
                x.ops[0] = Op::Write(w);
                n = 1;
            }
            x.ops[n] = Op::Read(len);
            x.n_ops = n as u8 + 1;
            match i2c::call(bus, Req::Transfer(x)).await {
                Reply::Failed(f) => Err(failure(f)),
                other => Ok(other),
            }
        }
        .await;
        match r {
            Ok(Reply::Read {
                start_us,
                end_us,
                len,
                data,
            }) => {
                self.i2c.read = data;
                Ready(Ok(ww_i2c::I2cReadEnvelope {
                    duration: time(start_us, end_us),
                    data: MaxLen::new_unchecked(RefVec::new_bytes(&self.i2c.read[..len as usize])),
                }))
            }
            Ok(_) => Ready(Err(wrong_state())),
            Err(e) => Ready(Err(e)),
        }
    }

    pub(super) async fn i2c_i2c_scan(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, ww_i2c::I2cAddress>,
                128,
            >,
            Err<'_>,
        >,
    > {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        if let Err(e) = on(bus) {
            return Ready(Err(e));
        }
        match i2c::call(bus, Req::Scan).await {
            Reply::Scan { found } => {
                let mut n = 0;
                for addr in rules::SCAN_RANGE.0..=rules::SCAN_RANGE.1 {
                    if found[addr as usize / 8] & (1 << (addr % 8)) != 0
                        && let Some(a) = ww_i2c::I2cAddress::seven(addr)
                    {
                        self.i2c.found[n] = a;
                        n += 1;
                    }
                }
                Ready(Ok(MaxLen::new_unchecked(RefVec::Slice {
                    slice: &self.i2c.found[..n],
                })))
            }
            Reply::Failed(f) => Ready(Err(failure(f))),
            _ => Ready(Err(wrong_state())),
        }
    }

    pub(super) async fn i2c_i2c_transaction(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        ops: wire_weaver::shrink_wrap::MaxLen<
            wire_weaver::shrink_wrap::RefVec<'_, ww_i2c::I2cOp<'_>>,
            16,
        >,
    ) -> RpcResult<Result<ww_i2c::I2cTransactionResult<'_>, Err<'_>>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        let r = async {
            on(bus)?;
            let addr = address(addr)?;
            let mut x = empty_xfer(addr, 0);
            let (mut n, mut off) = (0usize, 0usize);
            for op in ops.iter() {
                let Ok(op) = op else {
                    return Err(reject(Reject::InvalidArgument));
                };
                if n >= rules::OPS_MAX {
                    return Err(reject(Reject::BufferTooBig));
                }
                x.ops[n] = match op {
                    ww_i2c::I2cOp::Write(w) => {
                        let b = w.as_slice();
                        if off + b.len() > i2c::WRITE_BUF {
                            return Err(reject(Reject::BufferTooBig));
                        }
                        x.data[off..off + b.len()].copy_from_slice(b);
                        off += b.len();
                        Op::Write(b.len())
                    }
                    ww_i2c::I2cOp::Read(l) => Op::Read(l.get() as usize),
                    ww_i2c::I2cOp::Unknown(_) => return Err(reject(Reject::Unsupported)),
                };
                n += 1;
            }
            x.n_ops = n as u8;
            rules::check_ops(&x.ops[..n]).map_err(reject)?;
            match i2c::call(bus, Req::Transfer(x)).await {
                Reply::Failed(f) => Err(failure(f)),
                other => Ok(other),
            }
        }
        .await;
        let (duration, len) = match r {
            Ok(Reply::Read {
                start_us,
                end_us,
                len,
                data,
            }) => {
                self.i2c.read = data;
                (time(start_us, end_us), len as usize)
            }
            Ok(Reply::Time { start_us, end_us }) => (time(start_us, end_us), 0),
            Ok(_) => return Ready(Err(wrong_state())),
            Err(e) => return Ready(Err(e)),
        };
        Ready(Ok(ww_i2c::I2cTransactionResult {
            duration,
            read: MaxLen::new_unchecked(RefVec::new_bytes(&self.i2c.read[..len])),
        }))
    }

    pub(super) async fn i2c_i2c_lines_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_i2c::I2cLinesState> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        if i2c::running(bus).is_none() {
            // the pins are not the bus's: lines unknown, both reported low
            return Ready(lines_state(Lines {
                scl: false,
                sda: false,
            }));
        }
        match i2c::call(bus, Req::Lines).await {
            Reply::Lines(l) => Ready(lines_state(l)),
            _ => Ready(lines_state(Lines {
                scl: false,
                sda: false,
            })),
        }
    }

    pub(super) async fn i2c_i2c_wiggle_clock(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        count: ww_si::Count<ww_si::units::Cycle, u8>,
    ) -> RpcResult<Result<ww_i2c::I2cLinesState, Err<'_>>> {
        let Some(bus) = bus(index_chain) else {
            return Unimplemented.into();
        };
        if let Err(e) = on(bus) {
            return Ready(Err(e));
        }
        let n = count.get().min(rules::WIGGLE_MAX);
        match i2c::call(bus, Req::Wiggle(n)).await {
            Reply::Lines(l) => Ready(Ok(lines_state(l))),
            Reply::Failed(f) => Ready(Err(failure(f))),
            _ => Ready(Err(wrong_state())),
        }
    }

    pub(super) fn i2c_i2c_set_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        enabled: bool,
    ) -> RpcResult<Result<(), Err<'_>>> {
        match bus(index_chain) {
            None => Unimplemented.into(),
            // no switched pull-ups on the header: the bus has its own
            Some(Bus::Header) => Ready(Err(CommonError::Unsupported.into())),
            Some(Bus::Plug) => Ready(crate::pins::set_sbu_pullups(enabled).map_err(|d| {
                cnt!(i2c_pullups_refused: u32);
                match d {
                    Denied::InUse(by) => CommonError::Refused {
                        reason: MaxLen::new_unchecked(portwright_board::pins::holder_name(by)),
                    },
                    _ => CommonError::Unsupported,
                }
                .into()
            })),
        }
    }

    pub(super) fn i2c_i2c_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<bool> {
        match bus(index_chain) {
            None => Unimplemented.into(),
            Some(Bus::Header) => Ready(false),
            Some(Bus::Plug) => Ready(crate::pins::sbu_pullups()),
        }
    }
}
