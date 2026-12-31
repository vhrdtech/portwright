//! The CAN ports `can[0]` (plug SBU) and `can[1]` (header) without a HAL (FW-36): bit timing from a rate and sample
//! point, checks of a host's configuration against the controller, the line and the clock, frames to send, error state.
//!
//! The firmware (`src/can.rs`) and the mock turn the results into their own calls. Everything answers with an error
//! instead of panicking: every value comes from the host.

pub mod filter;
pub mod observed;
pub mod queue;
pub mod tolerance;
pub mod trim;

use portwright_api::Cause;
use shrink_wrap::prelude::{MaxLen, RefVec};
use ww_can_bus::{
    Activity, BitTiming, CanConfig, Capabilities, ErrorState, FdConfig, Frame, FrameKind, Mode,
    Options, Prescaler, ProtocolError, RxOverflow, Status, Tdc, TimestampInfo, TimestampPoint,
    Timing, TimingLimits, TransceiverModes, TxOrder,
};
use ww_si::ww_numeric::NumericValue;
use ww_si::{Fixed, Hertz, Overflow, Prefix, Rounding, Second};

/// Kernel clock of both FDCANs: PLLQ, 320 MHz / 8. It divides to 1, 2, 4, 5 and 8 Mbit/s.
pub const CLOCK_HZ: u32 = 40_000_000;

/// Nominal bit timing as `FDCAN_NBTP` holds it (RM0444).
pub const NOMINAL: TimingLimits = TimingLimits {
    prescaler_min: Prescaler::new(1),
    prescaler_max: Prescaler::new(512),
    seg1_min: Fixed::new(2),
    seg1_max: Fixed::new(256),
    seg2_min: Fixed::new(1),
    seg2_max: Fixed::new(128),
    sjw_max: Fixed::new(128),
};

/// Data bit timing as `FDCAN_DBTP` holds it.
pub const DATA: TimingLimits = TimingLimits {
    prescaler_min: Prescaler::new(1),
    prescaler_max: Prescaler::new(32),
    seg1_min: Fixed::new(1),
    seg1_max: Fixed::new(32),
    seg2_min: Fixed::new(1),
    seg2_max: Fixed::new(16),
    sjw_max: Fixed::new(16),
};

/// Delay compensation works with a data prescaler of 1 or 2 only (RM0444, `FDCAN_DBTP.TDC`).
const TDC_MAX_PRESCALER: u16 = 2;
/// Largest offset and filter window of the delay compensation (`FDCAN_TDCR`, 7 bits), clock periods.
const TDC_MAX: u32 = 127;

/// Sample point where the user names none, ‰: 80 % (the book's CAN page has the tolerances).
pub const DEFAULT_SAMPLE_POINT: u16 = 800;

/// A CAN port. `can[0]` is FDCAN1 on SBU1 (RX) and SBU2 (TX), through the push-pull translators; `can[1]` is FDCAN2 on
/// H3 (RX) and H0 (TX, 3.3 V only).
pub use crate::per_port::Port;

impl Port {
    /// Fastest bit rate of its lines, bit/s. The plug's translators carry 8 Mbaud, H0 is rated for 3 Mbaud.
    const fn max_rate(self) -> u32 {
        match self {
            Port::Plug => 8_000_000,
            Port::Header => 3_000_000,
        }
    }
}

/// Why a configuration, mode or filter list is refused.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ConfigError {
    /// The controller doesn't have it.
    Unsupported,
    /// It has a value no controller, line or clock of this board carries.
    Invalid(Cause),
    /// More filters of one kind than the controller's `max`.
    OutOfFilters { max: u16 },
}

/// What a port supports. `rx_queue` and `tx_queue` are the firmware's queues in frames.
pub fn capabilities(rx_queue: u16, tx_queue: u16) -> Capabilities<'static> {
    Capabilities {
        clock: Hertz::from_parts(Prefix::Unit, NumericValue::U32(CLOCK_HZ)),
        nominal: NOMINAL,
        data: Some(DATA),
        tdc: true,
        restricted: true,
        listen_only: true,
        internal_loopback: true,
        external_loopback: true,
        test_mode: false,
        sleep: false,
        one_shot: true,
        presume_ack: false,
        triple_sample: false,
        tx_pause: true,
        tx_order: false,
        rx_overflow: false,
        // ES0548 2.15.1: edge filtering can miss a frame
        edge_filtering: false,
        protocol_exception: true,
        wake_on_bus: false,
        long_dlc: false,
        auto_recovery: true,
        timestamps: Some(TimestampInfo {
            resolution: Second::from_parts(Prefix::Micro, NumericValue::U8(1)),
            point: TimestampPoint::Software,
        }),
        rx_fifos: Fixed::new(2),
        rx_fifo_depth: Fixed::new(rx_queue),
        tx_queue_depth: Fixed::new(tx_queue),
        tx_buffers: Fixed::new(0),
        rx_buffers: Fixed::new(0),
        standard_filters: Fixed::new(filter::STANDARD_FILTERS as u16),
        extended_filters: Fixed::new(filter::EXTENDED_FILTERS as u16),
        filter_mask: true,
        filter_range: true,
        memory: None,
        transceiver_modes: TransceiverModes {
            standby: false,
            silent: false,
            sleep: false,
        },
        termination: MaxLen::new_unchecked(RefVec::Slice { slice: &[] }),
        performance: None,
    }
}

/// `bt` is within `limits`, and its jump no longer than either phase segment.
fn check_segments(bt: &BitTiming, limits: &TimingLimits) -> Result<(), ConfigError> {
    let (seg1, seg2, sjw) = (bt.seg1.get(), bt.seg2.get(), bt.sjw.get());
    let ok = (limits.prescaler_min.get()..=limits.prescaler_max.get())
        .contains(&bt.prescaler.get())
        && (limits.seg1_min.get()..=limits.seg1_max.get()).contains(&seg1)
        && (limits.seg2_min.get()..=limits.seg2_max.get()).contains(&seg2)
        && (1..=limits.sjw_max.get()).contains(&sjw)
        && sjw <= seg2
        && u16::from(sjw) <= seg1;
    if ok {
        Ok(())
    } else {
        Err(ConfigError::Invalid(Cause::CanTiming))
    }
}

/// Segments for exactly `rate` bit/s: the prescaler with the sample point closest to `sample_point` ‰, the smallest one
/// (most quanta) on a tie. The jump is as long as the shorter phase segment allows. `None` when no prescaler divides
/// the clock into a bit within the limits.
pub fn rate_segments(
    clock_hz: u32,
    rate: u32,
    sample_point: u16,
    limits: &TimingLimits,
) -> Option<BitTiming> {
    if rate == 0 || sample_point == 0 || sample_point >= 1_000 {
        return None;
    }
    let (seg1_min, seg1_max) = (limits.seg1_min.get(), limits.seg1_max.get());
    let (seg2_min, seg2_max) = (limits.seg2_min.get(), limits.seg2_max.get());
    let mut best: Option<(u16, BitTiming)> = None;
    for prescaler in limits.prescaler_min.get()..=limits.prescaler_max.get() {
        let Some(per_bit) = rate.checked_mul(u32::from(prescaler)) else {
            break;
        };
        if !clock_hz.is_multiple_of(per_bit) {
            continue;
        }
        let quanta = clock_hz / per_bit;
        if quanta < 1 + u32::from(seg1_min) + u32::from(seg2_min)
            || quanta > 1 + u32::from(seg1_max) + u32::from(seg2_max)
        {
            continue;
        }
        // quanta up to the sample point, rounded, then moved into the limits
        let before = (quanta * u32::from(sample_point) + 500) / 1_000;
        let seg2 = (quanta - before).clamp(u32::from(seg2_min), u32::from(seg2_max)) as u8;
        let seg1 = quanta as u16 - 1 - u16::from(seg2);
        if !(seg1_min..=seg1_max).contains(&seg1) {
            continue;
        }
        let bt = BitTiming {
            prescaler: Prescaler::new(prescaler),
            seg1: Fixed::new(seg1),
            seg2: Fixed::new(seg2),
            sjw: Fixed::new((u16::from(seg2).min(seg1) as u8).min(limits.sjw_max.get())),
        };
        let off = permille(&bt).abs_diff(sample_point);
        if best.as_ref().is_none_or(|(least, _)| off < *least) {
            best = Some((off, bt));
        }
    }
    best.map(|(_, bt)| bt)
}

/// The sample point `bt` really has, ‰ of the bit: 5 Mbit/s is 8 quanta, so 750 or 875 and never 800.
pub fn permille(bt: &BitTiming) -> u16 {
    let before = 1 + u32::from(bt.seg1.get());
    (before * 1_000 / (before + u32::from(bt.seg2.get()))) as u16
}

/// Bit rate of `bt`, rounded down; 0 for a prescaler of 0.
pub fn bit_rate(bt: &BitTiming) -> u32 {
    let quanta = 1 + u32::from(bt.seg1.get()) + u32::from(bt.seg2.get());
    CLOCK_HZ
        .checked_div(u32::from(bt.prescaler.get()) * quanta)
        .unwrap_or(0)
}

/// The data sample point closest to `asked` ‰ that [`tolerance::carries`] at `data_rate` behind this arbitration timing,
/// for the text of a refusal with [`Cause::CanTolerance`]. `None` when none does.
pub fn fitting_data_sample_point(nominal: &BitTiming, data_rate: u32, asked: u16) -> Option<u16> {
    // the finest data phase has 40 quanta, 25 ‰ each
    (500..=900)
        .step_by(25)
        .filter_map(|sp| rate_segments(CLOCK_HZ, data_rate, sp, &DATA))
        .filter(|bt| tolerance::carries(nominal, Some(bt)))
        .map(|bt| permille(&bt))
        .min_by_key(|sp| sp.abs_diff(asked))
}

/// Segments of `timing`: checked when given as segments, computed when given as a rate.
fn segments(port: Port, timing: &Timing, limits: &TimingLimits) -> Result<BitTiming, ConfigError> {
    let bt = match timing {
        Timing::Segments(bt) => {
            check_segments(bt, limits)?;
            *bt
        }
        Timing::Rate { rate, sample_point } => rate
            .to_in::<u32>(Prefix::Unit, Rounding::Truncate, Overflow::Checked)
            .and_then(|rate| rate_segments(CLOCK_HZ, rate, sample_point.get(), limits))
            .ok_or(ConfigError::Invalid(Cause::CanBitRate))?,
        _ => return Err(ConfigError::Unsupported),
    };
    if bit_rate(&bt) > port.max_rate() {
        return Err(ConfigError::Invalid(match port {
            Port::Plug => Cause::CanTiming,
            Port::Header => Cause::CanLineRate,
        }));
    }
    Ok(bt)
}

/// What happens after bus-off.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Recovery {
    /// Stays bus-off until `recover`.
    Manual,
    /// Recovers this long after bus-off, 0 at once.
    AfterMs(u32),
}

/// The data phase as the controller is set up for it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DataPhase {
    pub timing: BitTiming,
    /// Offset and filter window of the delay compensation in clock periods, `None` when off.
    pub tdc: Option<(u8, u8)>,
    pub iso: bool,
}

/// A checked configuration, in the terms of the controller.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HwConfig {
    /// The mode asked for; [`effective`] is the one the controller runs in.
    pub mode: Mode,
    pub nominal: BitTiming,
    /// `None`: classic CAN only.
    pub data: Option<DataPhase>,
    pub one_shot: bool,
    pub tx_pause: bool,
    pub protocol_exception: bool,
    pub recovery: Recovery,
}

impl HwConfig {
    /// Before the first `configure`: off, 500 kbit/s classic at 80 %.
    pub const OFF: HwConfig = HwConfig {
        mode: Mode::Off,
        nominal: BitTiming {
            prescaler: Prescaler::new(1),
            seg1: Fixed::new(63),
            seg2: Fixed::new(16),
            sjw: Fixed::new(16),
        },
        data: None,
        one_shot: false,
        tx_pause: false,
        protocol_exception: true,
        recovery: Recovery::AfterMs(100),
    };

    /// The configuration as `configure` answers it: segments, delay compensation as set, in `mode`.
    pub fn to_config(&self, mode: Mode) -> CanConfig {
        CanConfig {
            mode,
            nominal: Timing::Segments(self.nominal),
            fd: self.data.map(|d| FdConfig {
                data: Timing::Segments(d.timing),
                tdc: match d.tdc {
                    None => Tdc::Off,
                    Some((offset, filter)) => Tdc::Manual {
                        offset: Fixed::new(offset),
                        filter: (filter != 0).then_some(Fixed::new(filter)),
                    },
                },
                iso: d.iso,
            }),
            options: Options {
                one_shot: self.one_shot,
                presume_ack: false,
                triple_sample: false,
                tx_pause: self.tx_pause,
                tx_order: TxOrder::Fifo,
                rx_overflow: RxOverflow::KeepOldest,
                edge_filtering: false,
                protocol_exception: self.protocol_exception,
                wake_on_bus: false,
            },
            bus_off_recovery: match self.recovery {
                Recovery::Manual => None,
                Recovery::AfterMs(ms) => {
                    Some(Second::from_parts(Prefix::Milli, NumericValue::U32(ms)))
                }
            },
        }
    }
}

/// `mode` is one the controller has.
pub fn check_mode(mode: Mode) -> Result<Mode, ConfigError> {
    match mode {
        Mode::Off
        | Mode::Config
        | Mode::Normal
        | Mode::Restricted
        | Mode::ListenOnly
        | Mode::InternalLoopback
        | Mode::ExternalLoopback => Ok(mode),
        _ => Err(ConfigError::Unsupported),
    }
}

/// The controller takes part in a bus or a loopback in `mode`: its error state means something.
pub fn mode_runs(mode: Mode) -> bool {
    !matches!(mode, Mode::Off | Mode::Config)
}

/// Frames queued in `mode` go out, on the bus or back in a loopback.
pub fn mode_sends(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::Normal | Mode::InternalLoopback | Mode::ExternalLoopback
    )
}

/// The pins belong to the port in `mode`. The internal loopback needs none.
pub fn mode_uses_pins(mode: Mode) -> bool {
    mode_runs(mode) && mode != Mode::InternalLoopback
}

/// The TX line is driven in `mode`: frames, or the acknowledge of frames received.
pub fn mode_drives(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::Normal | Mode::Restricted | Mode::ExternalLoopback
    )
}

/// What a port needs to drive its TX line.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Permit {
    pub clock: trim::Clock,
    /// The target has power, so a high TX doesn't feed it. Always true on the header.
    pub target_powered: bool,
}

/// Why a port that was asked to drive doesn't.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Silenced {
    Clock,
    TargetUnpowered,
}

impl Permit {
    /// What keeps the port from running in `mode`.
    pub fn check(self, mode: Mode) -> Result<(), Silenced> {
        if !mode_drives(mode) {
            Ok(())
        } else if !self.clock.is_usable() {
            Err(Silenced::Clock)
        } else if !self.target_powered {
            Err(Silenced::TargetUnpowered)
        } else {
            Ok(())
        }
    }
}

/// The mode a port runs in: the one asked for, or listen-only while it may not drive.
pub fn effective(mode: Mode, permit: Permit) -> Mode {
    match permit.check(mode) {
        Ok(()) => mode,
        Err(_) => Mode::ListenOnly,
    }
}

fn check_options(o: &Options) -> Result<(), ConfigError> {
    let missing = o.presume_ack
        || o.triple_sample
        || o.tx_order != TxOrder::Fifo
        || o.rx_overflow != RxOverflow::KeepOldest
        || o.edge_filtering
        || o.wake_on_bus;
    if missing {
        Err(ConfigError::Unsupported)
    } else {
        Ok(())
    }
}

/// Checks a host's configuration and computes the segments. The answer of `configure` is [`HwConfig::to_config`] of
/// the result.
pub fn resolve(port: Port, config: &CanConfig) -> Result<HwConfig, ConfigError> {
    let mode = check_mode(config.mode)?;
    let nominal = segments(port, &config.nominal, &NOMINAL)?;
    check_options(&config.options)?;
    let data = match &config.fd {
        None => None,
        Some(fd) => Some(resolve_fd(port, fd)?),
    };
    // a loopback inside the controller has one clock
    if mode_uses_pins(mode) && !tolerance::carries(&nominal, data.as_ref().map(|d| &d.timing)) {
        return Err(ConfigError::Invalid(Cause::CanTolerance));
    }
    let recovery = match &config.bus_off_recovery {
        None => Recovery::Manual,
        Some(t) => t
            .to_in::<u32>(Prefix::Milli, Rounding::Truncate, Overflow::Checked)
            .map(Recovery::AfterMs)
            .ok_or(ConfigError::Invalid(Cause::NotWholeDuration))?,
    };
    Ok(HwConfig {
        mode,
        nominal,
        data,
        one_shot: config.options.one_shot,
        tx_pause: config.options.tx_pause,
        protocol_exception: config.options.protocol_exception,
        recovery,
    })
}

/// Checks a mode of `set_mode` for the configuration in effect.
pub fn with_mode(hw: &HwConfig, mode: Mode) -> Result<HwConfig, ConfigError> {
    let hw = HwConfig {
        mode: check_mode(mode)?,
        ..*hw
    };
    if mode_uses_pins(mode) && !tolerance::carries(&hw.nominal, hw.data.as_ref().map(|d| &d.timing))
    {
        return Err(ConfigError::Invalid(Cause::CanTolerance));
    }
    Ok(hw)
}

fn resolve_fd(port: Port, fd: &FdConfig) -> Result<DataPhase, ConfigError> {
    let timing = segments(port, &fd.data, &DATA)?;
    let prescaler = timing.prescaler.get();
    let tdc = match fd.tdc {
        Tdc::Off => None,
        // the second sample point at the data sample point
        Tdc::Auto => {
            let offset = (1 + u32::from(timing.seg1.get())) * u32::from(prescaler);
            // a slow data phase needs no compensation, and the controller has none for it
            (prescaler <= TDC_MAX_PRESCALER && offset <= TDC_MAX).then_some((offset, 0))
        }
        Tdc::Manual { offset, filter } => Some((
            u32::from(offset.get()),
            filter.map_or(0, |f| u32::from(f.get())),
        )),
        _ => return Err(ConfigError::Unsupported),
    };
    if let Some((offset, filter)) = tdc
        && (prescaler > TDC_MAX_PRESCALER || offset > TDC_MAX || filter > TDC_MAX)
    {
        return Err(ConfigError::Invalid(Cause::CanTdc));
    }
    Ok(DataPhase {
        timing,
        tdc: tdc.map(|(offset, filter)| (offset as u8, filter as u8)),
        iso: fd.iso,
    })
}

/// The FD frame length `len` bytes are sent in (padded with zeroes), `None` above 64.
pub fn fd_len(len: usize) -> Option<u8> {
    /// Data lengths of an FD frame, by DLC 9 to 15.
    const LONG: [u8; 7] = [12, 16, 20, 24, 32, 48, 64];
    if len <= 8 {
        return Some(len as u8);
    }
    LONG.iter().copied().find(|&l| usize::from(l) >= len)
}

/// What a frame to send carries.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TxBody {
    /// The data as on the bus, padded up to an FD length.
    Data(heapless::Vec<u8, { queue::DATA_MAX }, u8>),
    /// The DLC of a remote frame, which has no data.
    Remote(u8),
}

/// A frame to hand to the controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxPlan {
    pub extended: bool,
    pub id: u32,
    pub fd: bool,
    pub brs: bool,
    body: TxBody,
}

impl TxPlan {
    /// A remote frame.
    pub fn is_remote(&self) -> bool {
        matches!(self.body, TxBody::Remote(_))
    }

    /// The data as on the bus: padded with zeroes up to an FD length, none for a remote frame.
    pub fn data(&self) -> &[u8] {
        match &self.body {
            TxBody::Data(data) => data,
            TxBody::Remote(_) => &[],
        }
    }

    /// Length on the bus: of the data, or the DLC of a remote frame.
    pub fn bus_len(&self) -> u8 {
        match &self.body {
            TxBody::Data(data) => data.len() as u8,
            TxBody::Remote(dlc) => *dlc,
        }
    }
}

/// Why a frame of `tx` is not sent.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum TxReject {
    /// The mode in effect sends nothing.
    Mode,
    /// An FD frame while FD is off.
    FdOff,
    /// More data than the frame carries, or data in a remote frame.
    BadLength,
    /// A kind of frame this controller doesn't send.
    Unsupported,
}

/// Checks a frame of `tx` against the configuration and the mode in effect.
pub fn tx_plan(frame: &Frame<'_>, hw: &HwConfig, mode: Mode) -> Result<TxPlan, TxReject> {
    if !mode_sends(mode) {
        return Err(TxReject::Mode);
    }
    let data = frame.data.as_slice();
    let (fd, brs, body) = match frame.kind {
        FrameKind::Data if data.len() <= 8 => (false, false, tx_data(data, data.len())?),
        FrameKind::Remote { len } if data.is_empty() && len.value() <= 8 => {
            (false, false, TxBody::Remote(len.value()))
        }
        FrameKind::Data | FrameKind::Remote { .. } => return Err(TxReject::BadLength),
        FrameKind::Fd { .. } if hw.data.is_none() => return Err(TxReject::FdOff),
        FrameKind::Fd { brs, .. } => {
            let len = fd_len(data.len()).ok_or(TxReject::BadLength)?;
            (true, brs, tx_data(data, usize::from(len))?)
        }
        FrameKind::DataLongDlc { .. } => return Err(TxReject::Unsupported),
    };
    Ok(TxPlan {
        extended: frame.id.is_extended(),
        id: frame.id.raw(),
        fd,
        brs,
        body,
    })
}

/// `data` with zeroes up to `len` bytes.
fn tx_data(data: &[u8], len: usize) -> Result<TxBody, TxReject> {
    let mut padded = heapless::Vec::from_slice(data).or(Err(TxReject::BadLength))?;
    padded.resize_default(len).or(Err(TxReject::BadLength))?;
    Ok(TxBody::Data(padded))
}

/// A last error code (`PSR.LEC` / `DLEC`): `None` for 0 (no error) and 7 (no change since the last read).
pub fn protocol_error(code: u8) -> Option<ProtocolError> {
    match code {
        1 => Some(ProtocolError::Stuff),
        2 => Some(ProtocolError::Form),
        3 => Some(ProtocolError::Ack),
        4 => Some(ProtocolError::Bit1),
        5 => Some(ProtocolError::Bit0),
        6 => Some(ProtocolError::Crc),
        _ => None,
    }
}

/// `PSR.ACT`.
pub fn activity(act: u8) -> Activity {
    match act & 3 {
        0 => Activity::Synchronizing,
        1 => Activity::Idle,
        2 => Activity::Receiving,
        _ => Activity::Transmitting,
    }
}

/// The controller's error state as `PSR` / `ECR` say it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct HwState {
    pub bus_off: bool,
    pub passive: bool,
    pub warning: bool,
    pub tec: u8,
    pub rec: u8,
}

impl HwState {
    /// The state from bus-off and the counters alone (ISO 11898-1, 12.1.4): `rec_passive` is `ECR.RP`, the receive
    /// counter past its 7 bits.
    pub const fn of_counters(bus_off: bool, tec: u8, rec: u8, rec_passive: bool) -> Self {
        const WARNING: u8 = 96;
        const PASSIVE: u8 = 128;
        Self {
            bus_off,
            passive: tec >= PASSIVE || rec_passive,
            warning: tec >= WARNING || rec >= WARNING || rec_passive,
            tec,
            rec,
        }
    }
}

/// [`Status`] of a port in `mode`, with the last errors collected since the last read.
pub fn status(
    mode: Mode,
    hw: HwState,
    last_error: Option<ProtocolError>,
    last_data_error: Option<ProtocolError>,
) -> Status {
    let state = if !mode_runs(mode) {
        ErrorState::Stopped
    } else if hw.bus_off {
        ErrorState::BusOff
    } else if hw.passive {
        ErrorState::Passive
    } else if hw.warning {
        ErrorState::Warning
    } else {
        ErrorState::Active
    };
    Status {
        state,
        tec: hw.tec,
        rec: hw.rec,
        last_error,
        last_data_error,
    }
}

#[cfg(test)]
mod tests;
