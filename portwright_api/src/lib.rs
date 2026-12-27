//! WireWeaver API of the portwright firmware (`portwright_api/` in the repo root), served by `fw/portwright/src/ww/`.
//!
//! The crate name and version identify the API on the wire (`PORTWRIGHT_API_FULL_GID`), so bump the version with every
//! change and follow the WireWeaver evolution rules to stay compatible with deployed devices and hosts:
//! https://github.com/vhrdtech/wire_weaver/blob/master/docs/evolution/rules.md
//! Data types used in the API go here too, with `#[derive_shrink_wrap]`.
//!
//! 0.2 is the whole v1 tree (API-8, design of record in our internal design notes): one level per part
//! of the dongle, the stdlib traits for everything generic. Items a firmware doesn't have yet answer
//! `Unimplemented`. Index rule for the arrays (`uart`, `i2c`, `gpio`): 0 = plug side, 1 = header.
//!
//! 0.3 makes `meter.reading` `+batched` (API-39: every ADC sequence as a sample), which changes its observe slot,
//! and is built on `ww_si` 0.2 (same bytes, new API model): firmware and host move to 0.3 together.
//!
//! 0.5 adds `clock` (API-57, `ww_timebase::Clock`, host sync and the status LEDs on shared time, FW-44): the whole
//! `host_sync` group (`steer`, `shared_now`) is implemented, so the omit list grows with `clock.*` only if a future
//! firmware drops it.
//!
//! 0.5.1 adds `device.boot` (`ww_dfu::BootControl`) and `device.dfu.node` (API-58): firmware updates through the
//! STM32 ROM bootloader (FW-12). Wire-compatible: older hosts and devices keep connecting.
//!
//! 0.5.2 adds `plug.pd` (API-30): the PD source on the plug CC with its message log. Wire-compatible.
//!
//! 0.8.0, wire line `w2.0`: common errors leave the error enums (WireWeaver STD-16). `PowerError` and `DebugError`
//! keep their own variants, `SbuError` is gone; items that fail only with common errors have no error type. The
//! stdlib traits moved to new wire lines too, so firmware and host move to 0.8 together.
//!
//! 0.8.2 adds `plug.usb_cycle` (CLI-26): data cut for an off time, plug VBUS too on request. Wire `w2.1`: older hosts
//! and devices keep connecting; a host refuses `usb_cycle` on a `w2.0` device (`OlderProtocol`).
//!
//! 0.8.3 declares what each item does with `#[effect(..)]` (WireWeaver API-58): `read`, `edit`, `actuate`, `persist`,
//! `destructive`, `reset`. A host's policy tells `plug.vbus_mode` from `meter.reading` by them. Wire-compatible.
//!
//! 0.9.0 times plug VBUS from a hardware timer (FW-32): `plug.vbus_cycle` takes `after`, the delay of the off edge
//! from the call, and `plug.vbus_pulse` is a dropout of 10 us to 1 s. Wire `w2.2`; the new argument breaks Rust code
//! only. A `w2.1` device ignores `after`, so a host checks the device's wire revision before it sends one.
//!
//! 0.10.0, wire line `w3.0`, moves the PD log to the root (FW-58): `pd_log` carries both ports, each record names its
//! [`PdPort`], and `plug.pd.messages` is gone. [`PdSop`] adds the two debug SOPs, [`PdEvent`] a received Cable Reset.
//! Firmware and host move to 0.10 together.
//!
//! 0.10.0 also makes `adc` `#[optional]` (FW-78): a firmware without it leaves the group out (`omit = ["adc"]`), hosts
//! see it missing.
//!
//! 0.10.1 adds `header.io_function` and `header.release_io` (API-16): who has IO7 / IO8, `uart[1]` or `i2c[1]`. Wire
//! `w3.1`: older hosts and devices keep connecting; a host refuses them on a `w3.0` device.
//!
//! 0.10.2 serves the header GPIO bank `gpio[1]` on H0..H3, rev B's names (API-15): `header.io_function` says `Gpio`
//! while the bank has H1 / H2, and `header.release_io` ends that too. The plug bank has SBU1 / SBU2 only on rev B. Wire
//! `w3.2`: older hosts and devices keep connecting.
//!
//! 0.11.0, wire line `w4.0`: refusals are typed. `PowerError` gets the VBUS refusals (`PdHoldsVbus`, `OffRange`, ...), `plug.pd.source` has
//! `PdSourceError`, the meter's settings `MeterError`; the free-text `reason` of the common errors is gone from these items.
//! `Holder` names who holds MCU pins. `plug.vbus_mode`, `header.vbus_sw_mode`, `plug.pd.source`, `meter.window` and
//! `meter.deadband` now carry an error type: a wire break, so firmware and host move to 0.11 together.
//!
//! 0.11.2 makes the rows of `meter.reading` in `Samples` mode with an `every` the mean of all ADC sequences since the
//! row before (API-71), where 0.11.1 took the first sequence of each interval. Same wire shape and wire `w4.1`: older
//! hosts and devices keep connecting, and no host before it observed with an `every`.
//!
//! 0.12.0, wire `w4.2`: the root names a detail type, [`Cause`] (`#[ww_api_root(detail = Cause)]`, API-73). The
//! common errors of every item, the standard `gpio`, `uart`, `i2c` and `sbu` ones too, carry a [`Cause`] (a holder, a
//! refused pin, a limit) instead of English text; the text is [`Cause`]'s `Display` on the host. Firmware and host
//! move to 0.12 together: the common errors travel in WireWeaver 0.7's typed-detail protocol.
//!
//! 0.12.1 adds [`Cause::Vio`], the refusal of an SBU reading on rev B while VIO is off (FW-99). The default
//! firmware serves `adc` again, with the plug SBU lines and, on rev B, the plug's VBUS. Wire `w4.3`: older hosts and
//! devices keep connecting.
//!
//! 0.12.2 adds [`Cause::ExpanderBus`]: the I/O expander that switches header VBUS, the relay and the plug's data does
//! not answer (FW-96). Wire `w4.4`: older hosts and devices keep connecting.
//!
//! 0.13.0 adds the trip reason [`GuardTrip::VbusAboveRating`] and `meter.vbus_plug` (FW-98), and the hardware cut of
//! plug VBUS: [`GuardTrip::HardwareOverCurrent`] and `device.settings.plug_vbus_cut_current` (FW-76).
//! [`GuardTrip::VbusChanged`] is the header's cut on a new PD voltage (FW-77). Wire `w4.5`: older hosts and devices keep
//! connecting; an older host reads a new reason as `Unknown`. `device.boot_page` says which boot page the board has
//! (FW-104); a firmware without the item has none, and its flash layout is the old one.
//!
//! 0.13.1 is the same API in the model of WireWeaver 0.17. Its protocol is `w3.0`: a host built with WireWeaver 0.7 or
//! older does not connect to it, and a host built with this version does not connect to a firmware older than 0.40.
//! New is `device.settings.vio_at_boot`, VIO after a start (FW-110).
//! So is the plug's guard against power from the device into the computer (FW-112): [`GuardTrip::ReversePower`],
//! [`PowerError::ReversePower`], [`PdSourceError::ReversePower`] and `device.settings.plug_vbus_reverse_margin`.
//! So is the meter's calibration: `meter.store_calibration`, and in [`MeterCalibration`] the current offset at 20 V
//! and the plug's VBUS (FW-9).
//! So is the signal level of the target on the plug SBU lines: `vio.detect`, `vio.target` (API-79) and
//! [`Cause::TargetLevel`], with which `uart[0]` refuses to drive a target whose level is below VIO (FW-109).
//! So is `uart[0]` as a serial port of the computer (CDC-ACM, API-20): `sbu.function` names its owner, and the other
//! side's requests answer `InUse` with [`Cause::UartAcm`].
//! So are the button's actions (API-13): `inputs.button_action` takes every [`ButtonAction`], [`InputEvent::Acted`] says
//! what came of a press, and [`PowerError::Latched`] is the refusal only a press gets.
//! Wire `w4.6`.
//!
//! 0.13.2 is the same API with the unit names of exact_units 0.2. Wire `w4.6` as before.
//!
//! 0.13.3 adds the PD sink on the plug (API-24): `plug.pd.caps`, [`Cause::PdSink`] and [`PdSourceError::PdSink`]; and
//! the trip delay of [`VbusMode::Auto`] (FW-114). [`Swd::port`] puts SWD on the plug or on the header (API-83), with
//! [`HeaderFunction::Swd`], [`Cause::HeaderSwd`] and [`Cause::HeaderSwdReset`]. `can[]` is CAN and CAN FD on the plug
//! and the header (API-31), its causes name CAN. `device.firmware_variant` says which of the two firmwares of a release
//! runs (API-85). `plug.vbus_off_after` is the time after which the plug goes off by itself (API-89), with
//! [`VbusState::TimeUp`] and [`PowerError::OffAfterRange`]. Wire `w4.7`.
#![cfg_attr(not(feature = "std"), no_std)]

use ww_api::prelude::*;
pub use ww_gpio::Level;
pub use ww_si::{Ampere, Coulomb, Hertz, Joule, Second, Volt, Watt};
pub use ww_uart::UartConfig;

/// A temperature in steps of 0.001 K on the Celsius scale: its number is thousandths of a degree above 0 °C.
pub type DieTemperature = ww_si::Point<
    ww_si::origins::Celsius,
    ww_si::Fixed<ww_si::units::Kelvin, ww_si::prefix::Milli, i32>,
>;

/// A gain correction in steps of one part per million of the nominal gain.
pub type GainCorrection = ww_si::Fixed<ww_si::units::Ratio, ww_si::prefix::Micro, i32>;

/// Portwright: USB Type-C dongle with a hub, power switch and meter, and SWD / UART / I2C / GPIO on the plug SBU lines.
#[ww_api_root(detail = Cause, own_definitions = "left_out")]
pub trait PortwrightApi {
    /// Device contract: firmware, last reset, board, ids, label, counters, log, settings (API-9, API-10, API-19).
    ww_impl!(device: Device);
    /// Device clock: local time, host sync onto UTC, the status LEDs' shared time (API-57, FW-44). No sync line.
    ww_impl!(clock: ww_timebase::Clock);
    /// The power and status LEDs as one indication: mode, brightness, identify (API-9).
    ww_impl!(leds: ww_indication::Indication);
    /// Power meter on the receptacle VBUS, in SI units (API-12).
    ww_impl!(meter: PowerMeter);
    /// DUT side: plug VBUS switch, data switch, orientation, CC (API-11).
    ww_impl!(plug: Plug);
    /// Header J101: VBUS_SW switch and the relay (API-11).
    ww_impl!(header: Header);
    /// Plug SBU lines: who owns them, V_SBU, pull-ups, release (API-14).
    ww_impl!(sbu: Sbu);
    /// Button and slide switch (API-13).
    ww_impl!(inputs: Inputs);
    /// The USB hub (U301) (API-17).
    ww_impl!(hub: Hub);
    /// SWD-host on the plug SBU lines, used through the CMSIS-DAP v2 interface (API-17).
    ww_impl!(swd: Swd);
    /// UARTs: 0 = plug SBU (USART3 / USART1), 1 = header H1 / H2 (USART5) (API-14).
    ww_impl!(uart[]: ww_uart::Uart);
    /// I2C buses: 0 = plug SBU (I2C1 through the TXS0102), 1 = header H1 / H2 (I2C3) (API-16).
    ww_impl!(i2c[]: ww_i2c::I2c);
    /// GPIO banks: 0 = plug SBU1, SBU2 (and A2, B2 on rev A); 1 = header H0..H3 (API-15). Rev A maps H0..H3 to its
    /// header pins IO9, IO7, IO8, IO10.
    ww_impl!(gpio[]: ww_gpio::Bank);
    /// ADC1 channels by index, with names in the capabilities (API-12). Optional: a firmware built without the
    /// `adc-api` feature, on by default, leaves the group out, hosts see it missing in the introspection.
    #[optional]
    ww_impl!(adc: ww_adc::Adc);
    /// Bring-up and production test: raw pins, hub registers, UCPD, LEDs (API-18). `Unimplemented` in a firmware
    /// built without the `debug-api` feature.
    ww_impl!(debug: Bringup);
    /// Every USB PD message sent and received on both ports, raw, with the attach, VBUS and reset events between
    /// them and the device time: one log for the plug (UCPD2) and the receptacle (UCPD1), so a host lines up both
    /// sides (FW-58). Unit: one record.
    #[counted]
    #[since = "w3.0"]
    #[effect(read)]
    stream!(pd_log: PdRecord<'i>);
    /// VIO, the signal level of the plug SBU lines and the header lines H1..H3 (FW-81).
    #[since = "w4.1"]
    ww_impl!(vio: Vio);
    /// CAN and CAN FD at logic level: 0 = plug SBU (SBU1 RX, SBU2 TX, one plug orientation), 1 = header (H0 TX at
    /// 3.3 V, H3 RX) (API-31). A real bus needs a transceiver. Optional: only a firmware with the cargo feature `can`
    /// has the group, hosts see it missing in the introspection.
    #[optional]
    #[since = "w4.7"]
    ww_impl!(can[]: ww_can_bus::Can);
}

// ---------------------------------------------------------------------------------------------------------------
// device

/// The device contract: what every WireWeaver device answers, so generic host tools (`ww info`, `ww log`) work.
#[ww_trait]
pub trait Device {
    /// Firmware name, version, git, build id.
    ww_impl!(firmware: ww_firmware_info::FirmwareInfo);
    /// Why the firmware last started, boot count.
    ww_impl!(last_reset: ww_firmware_info::LastReset);
    /// Board name, revision and variant.
    ww_impl!(board: ww_board_info::BoardInfo);
    /// STM32 96-bit unique id. The USB serial number is derived from it: the form the STM32 ROM bootloader reports
    /// (FW-12), 12 hex digits.
    ww_impl!(uid: ww_uid::Uid);
    /// User label and notes, kept in the settings store (API-19).
    ww_impl!(label: ww_user_info::UserInfo);
    /// `cnt` counters: RAM and backup registers.
    ww_impl!(counters: ww_counters::Counters);
    /// defmt log (API-10).
    ww_impl!(log: ww_log::LogDefmt);
    /// Board variant from the hub PID (FW-22), typed.
    property!(ro variant: BoardVariant);
    /// Settings kept in flash (API-19).
    ww_impl!(settings: Settings);
    /// Boot state, confirm, revert, reboot: `reboot(Updater)` goes to the STM32 ROM bootloader (USB DFU), the way
    /// firmware updates come in (API-58, FW-12). The state is always `Confirmed`, there is no image to revert to.
    ww_impl!(boot: ww_dfu::BootControl);
    /// The update node: the firmware in place, written by the ROM bootloader (`Profile::InPlace`, `device.boot`
    /// only), API-58.
    ww_impl!(dfu: Dfu);
    /// The boot page in the first flash page (FW-104): it checks the firmware at every start. An update never writes
    /// it, so its version can differ from the one the firmware was built with.
    #[since = "w4.5"]
    property!(ro boot_page: BootPage);
    /// Which firmware of the release runs (API-85); an update keeps it. `Unimplemented` from a build that is neither.
    #[since = "w4.7"]
    property!(ro firmware_variant: FirmwareVariant);
}

/// The firmware variant, see [`Device::firmware_variant`]. Every board runs either; not to be confused with the
/// [`BoardVariant`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum FirmwareVariant {
    /// With the USB network interface, without `can[]`: what boards are shipped with.
    Standard,
    /// With `can[]`, without the USB network interface.
    Lab,
}

/// What the boot page says about itself, see [`Device::boot_page`].
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct BootPage {
    /// The flash layout it starts images of. An image of another layout is refused.
    pub layout: u16,
    /// Counted up with every change of the boot page program.
    pub version: u16,
}

/// Firmware update over the API (`ww_dfu`): here only who the node is. Updates go through the STM32 ROM bootloader
/// (`device.boot.reboot(Updater)`, then `ww dfu stm32 flash`).
#[ww_trait]
pub trait Dfu {
    /// Who this node is: product, profile, boot state, last result.
    ww_impl!(node: ww_dfu::UpdateNode);
}

/// Board variant, see [`Device::variant`]. New boards add variants: a host reads one it doesn't know as
/// [`Other`](BoardVariant::Other).
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum BoardVariant {
    /// 2-port USB2512B hub (U301).
    Main,
    /// 4-port USB2514B hub (U301), not decided/built yet.
    Plus,
    /// The fitted hub's power-on PID matched neither [`Main`](BoardVariant::Main) nor
    /// [`Plus`](BoardVariant::Plus).
    Unknown,
}

/// Settings kept in flash across power cycles (API-19). A write applies the value right away where it has a live
/// counterpart (`inputs.button_action`, `meter.window`, `meter.deadband`, the hardware cut, the reverse margin) and
/// persists it; writing a live property does not persist it. The label is `device.label`, persisted the same way.
#[ww_trait]
#[effect(persist)]
pub trait Settings {
    /// `plug.vbus_mode` at boot, default `ForceOff`.
    #[errors(CommonError(Fault), InvalidMode, VoltageAbove, CurrentAbove)]
    property!(rw plug_vbus_at_boot: VbusMode, PowerError);
    /// Boot value of `inputs.button_action`.
    #[errors(CommonError(InvalidArgument, Fault))]
    property!(rw button_action: ButtonAction);
    /// Boot value of `meter.window`.
    #[errors(CommonError(Fault), WindowRange)]
    property!(rw meter_window: Second, MeterError);
    /// Boot value of `meter.deadband`.
    #[errors(CommonError(Fault), DeadbandInvalid)]
    property!(rw meter_deadband: MeterDeadband, MeterError);
    /// Default config of `uart[0]`. The serial port (CDC-ACM) takes only `prevent_back_feed` from here: its terminal
    /// always sets the line.
    #[errors(CommonError(InvalidArgument, Fault))]
    property!(rw uart_plug: UartConfig);
    /// Every setting back to its default, the label too. Factory data (calibration) stays.
    #[errors(CommonError(Fault))]
    #[effect(persist, destructive)]
    fn reset();
    /// The current from the computer to the device at which the hardware cuts plug VBUS within about 16 us, in any
    /// mode, default 5 A. Applied at once. 3.6 A to 6 A: above the highest `max_current` of an `Auto` mode, below
    /// what the current sense can show.
    #[since = "w4.5"]
    #[errors(CommonError(Fault), CutCurrentRange)]
    property!(rw plug_vbus_cut_current: Ampere, PowerError);
    /// `vio.level` at boot, default 0 V: VIO stays off. Any start follows it, also one after a crash, except the reset
    /// that a lost I/O expander causes: VIO is off then and `vio.level` answers `Refused`.
    #[since = "w4.6"]
    #[errors(CommonError(Fault), Range, Fixed)]
    property!(rw vio_at_boot: Volt, VioError);
    /// How far plug VBUS may be above the computer's before plug VBUS goes off, or stays off, in any mode: default
    /// 1 V, 0.8 V to 5 V. Applied at once. The lowest value is above what the two voltage dividers may differ.
    #[since = "w4.6"]
    #[errors(CommonError(Fault), ReverseMarginRange)]
    property!(rw plug_vbus_reverse_margin: Volt, PowerError);
}

// ---------------------------------------------------------------------------------------------------------------
// meter

// --8<-- [start:power_meter]
/// Power meter on the receptacle side: VBUS_IN and the current to the DUT, from one ADC window.
#[ww_trait]
pub trait PowerMeter {
    /// The latest reading, averaged over `window`. `OnChange` means a move beyond `deadband`. Observed in
    /// `Samples` mode: every ADC sequence (714 µs, ~1.4 kHz; longer while `adc` samples more inputs: with H0
    /// 806 µs, with the SBU lines and VIO too 1082 µs), each 32x oversampled in hardware but not averaged over
    /// `window`, with its own time. With an `every`, one row per interval: the mean of every sequence since the row before, at the time of its last one.
    property!(ro+observe+batched reading: MeterReading);
    /// MCU die temperature.
    property!(ro+observe temperature: DieTemperature);
    /// Charge and energy since boot or `reset_totals`.
    property!(ro+observe totals: MeterTotals);
    /// Restarts `totals` from zero.
    #[effect(destructive)]
    fn reset_totals();
    /// Averaging window behind `reading`, default 10 ms.
    #[errors(WindowRange)]
    #[effect(edit)]
    property!(rw window: Second, MeterError);
    /// The change that counts for `OnChange` observers, default 20 mV and 10 mA.
    #[errors(DeadbandInvalid)]
    #[effect(edit)]
    property!(rw deadband: MeterDeadband, MeterError);
    /// Calibration in use: offset and gain per channel, zeros on a board without one.
    property!(ro calibration: MeterCalibration);
    /// VBUS at the plug (PA5), behind the switch, averaged over `window` as `reading` is. Above the receptacle's when
    /// the device under test feeds it.
    #[since = "w4.5"]
    property!(ro vbus_plug: Volt);
    /// Stores the board's calibration and uses it from the next reading on. `device.settings.reset` and updates keep
    /// it. The constants have limits, as the guard compares calibrated values; `calibrated` is ignored. A board that
    /// has a calibration, or a record of one that it can't use, keeps it unless `replace` is set. The constants correct nominal readings, not those a
    /// calibration already corrects.
    #[since = "w4.6"]
    #[errors(CommonError(Fault), CalibrationRange, AlreadyCalibrated)]
    #[effect(persist, destructive)]
    fn store_calibration(calibration: MeterCalibration, replace: bool) -> Result<(), MeterError>;
}
// --8<-- [end:power_meter]

/// One meter reading, all from the same ADC window (or sequence, for samples).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    series(cells),
    derive(Clone, Debug, PartialEq)
)]
pub struct MeterReading {
    /// Receptacle VBUS (PA3).
    pub vbus_in: Volt,
    /// Current from the computer to the DUT (INA181, PB0), positive towards the DUT.
    pub current: Ampere,
    // power is `vbus_in` x `current`, computed by the host (`portwright_core::reading_power_w`); the U601 drop is not
    // measured
}

/// Totals since boot or [`PowerMeter::reset_totals`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct MeterTotals {
    pub charge: Coulomb,
    pub energy: Joule,
    pub peak_current: Ampere,
    /// Time since the totals started.
    pub since: Second,
}

/// What counts as a change for `OnChange` observers of [`PowerMeter::reading`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct MeterDeadband {
    pub voltage: Volt,
    pub current: Ampere,
}

/// Calibration of the meter channels: a value is `(nominal - offset) x (1 + gain)`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct MeterCalibration {
    /// The board has a stored calibration; false: nominal values.
    pub calibrated: bool,
    /// Nominal reading of `vbus_in` at 0 V.
    pub vbus_in_offset: Volt,
    /// Gain correction, 0 = nominal.
    pub vbus_in_gain: GainCorrection,
    /// Nominal reading of the current at 0 A with VBUS at 5 V. The offset moves with VBUS: between 5 V and 20 V it is
    /// interpolated.
    pub current_offset: Ampere,
    pub current_gain: GainCorrection,
    /// Nominal reading of the current at 0 A with VBUS at 20 V.
    #[default = Ampere::milli(0u8)]
    pub current_offset_20v: Ampere,
    /// Nominal reading of `vbus_plug` at 0 V.
    #[default = Volt::milli(0u8)]
    pub vbus_plug_offset: Volt,
    #[default = GainCorrection::new(0)]
    pub vbus_plug_gain: GainCorrection,
}

// ---------------------------------------------------------------------------------------------------------------
// plug, header

/// DUT side of the dongle: plug VBUS (U601), data switch, orientation of everything on SBU, CC.
#[ww_trait]
pub trait Plug {
    /// Plug VBUS switch state, with the trip reason when the firmware cut it.
    property!(ro+observe vbus: VbusState);
    /// How the firmware drives plug VBUS (U601). The limits are kept by the firmware: a software trip takes
    /// milliseconds, it is no fuse. A mode from a newer host is refused.
    #[errors(
        OverVoltage,
        ReversePower,
        PdHoldsVbus,
        NoMeasurement,
        InvalidMode,
        VoltageAbove,
        CurrentNotMeasured,
        CurrentAbove
    )]
    #[effect(actuate)]
    property!(rw+observe vbus_mode: VbusMode, PowerError);
    /// Off for `off`, then back to `vbus_mode`; with `release_sbu` SBU goes to Hi-Z first so nothing back-powers the
    /// DUT. `after` (up to 60 s) puts the off edge that long after the call, timed by a hardware timer, so a step the
    /// host starts right after the call meets the cut at a known point; without it VBUS goes off at once. Both edges
    /// come from the timer. The guard measures VBUS after the off edge before it switches on again, so an `off` shorter
    /// than two ADC updates, about 28 ms, takes that long. Answered when VBUS is back on. `Refused` while a cycle runs,
    /// `WrongState` in `ForceOff`.
    #[errors(
        OverVoltage,
        ReversePower,
        PdHoldsVbus,
        NoMeasurement,
        InvalidMode,
        VoltageAbove,
        CurrentNotMeasured,
        CurrentAbove,
        CycleRunning,
        ForceOff,
        OffRange,
        AfterRange
    )]
    #[effect(actuate)]
    fn vbus_cycle(
        off: Second,
        release_sbu: bool,
        after: Option<Second>,
    ) -> Result<VbusState, PowerError>;
    /// USB data to the DUT (DATA_CUT). A write ends the data part of a running `usb_cycle`. A cut is `Refused` while
    /// the I/O expander does not answer, and data is connected again when it stops answering.
    #[errors(CommonError(Refused))]
    #[effect(actuate)]
    property!(rw+observe data: DataPath);
    /// Cable orientation for everything on SBU (SWD, UART, I2C, GPIO). Takes effect on the next connect or
    /// configure. `Auto` is resolved at each SWD connect from the SBU levels (`swd.session` shows the result) and
    /// acts as `Normal` everywhere else.
    #[effect(edit)]
    property!(rw+observe orientation: Orientation);
    /// The pull the DUT has on A5, the plug's one CC contact, as `Cc1`. Seen only while the board has a pull of its own
    /// there: Rp while it gives the plug VBUS, as PD source, or in an SWD session on the plug; Rd while it reads a
    /// charger or runs from the plug; or a `ucpd_role`. `Unknown` otherwise, as with plug VBUS off: nothing looks at the
    /// line then, and a read never puts a pull on it. Up to 30 ms behind the line. B5 is VCONN and not looked at, so
    /// this does not say which way round the plug sits in the DUT.
    property!(ro+observe cc: CcState);
    /// USB Power Delivery on the plug CC (UCPD2): Portwright as the source towards the DUT, with every message logged
    /// (API-30).
    ww_impl!(pd: PlugPd);
    /// An unplug without touching the cable (CLI-26): data cut for `off`, then connected. With `with_vbus` SBU goes
    /// to Hi-Z and plug VBUS goes off for the same time, at least about 28 ms as in `vbus_cycle`, then back to
    /// `vbus_mode` before data connects. Answered when
    /// data is connected again, with the plug VBUS state then. `Refused` while a cycle runs and
    /// while the I/O expander does not answer, also when it stops during the cycle; `WrongState` with `with_vbus` in
    /// `ForceOff`.
    #[errors(
        OverVoltage,
        ReversePower,
        PdHoldsVbus,
        NoMeasurement,
        InvalidMode,
        VoltageAbove,
        CurrentNotMeasured,
        CurrentAbove,
        CycleRunning,
        ForceOff,
        OffRange,
        AfterRange,
        CommonError(Refused)
    )]
    #[since = "w2.1"]
    #[effect(actuate)]
    fn usb_cycle(off: Second, with_vbus: bool) -> Result<VbusState, PowerError>;
    /// A short dropout (FW-32): plug VBUS off for `off`, 10 us to 1 s at microsecond resolution, then back to
    /// `vbus_mode`. Both edges come from a hardware timer, the off edge `after` the call (up to 60 s; at once without
    /// it). SBU stays as it is. What the DUT sees is longer than `off`: U601 turns on again with its soft start. The
    /// guard decides with its last measurement, which a short `off` does not renew.
    /// Answered when VBUS is back on, with the edges as the timer saw them. `Refused` while a cycle runs,
    /// `WrongState` in `ForceOff`.
    #[errors(
        OverVoltage,
        ReversePower,
        PdHoldsVbus,
        NoMeasurement,
        InvalidMode,
        VoltageAbove,
        CurrentNotMeasured,
        CurrentAbove,
        CycleRunning,
        ForceOff,
        OffRange,
        AfterRange
    )]
    #[since = "w2.2"]
    #[effect(actuate)]
    fn vbus_pulse(off: Second, after: Option<Second>) -> Result<VbusPulse, PowerError>;
    /// The time left until the plug goes off by itself, 1 s to 24 h; `None` is never, as after a start (API-89). A write
    /// sets or renews it, `None` ends it. The device counts: a client that disconnects changes nothing.
    ///
    /// When it runs out, `pd.source` goes `Off` if it runs, then `vbus_mode` goes `ForceOff`, and `vbus` says
    /// [`VbusState::TimeUp`]. A cycle or pulse that runs then does not bring VBUS back. A write of `ForceOff` to
    /// `vbus_mode` ends the time; `pd.source` = `Off` leaves it. Observers hear when it is set, renewed, ended and at
    /// its end, not while it counts.
    #[errors(OffAfterRange)]
    #[since = "w4.7"]
    #[effect(actuate)]
    property!(rw+observe vbus_off_after: Option<ww_si::Millis<u32>>, PowerError);
}

/// USB PD on the plug CC lines (UCPD2), Portwright as the source (API-30). The source offers one PDO, vSafe5V from the
/// receptacle VBUS, and runs the usbpd source policy engine; `messages` carries every message both ways, raw, with
/// the device time, for logs that are merged with the sink's side.
#[ww_trait]
pub trait PlugPd {
    /// `Off`, or the source with its offer. Starting it takes the plug CC (`InUse` while an SWD session or
    /// `debug.ucpd_role` holds the lines) and plug VBUS: while it runs, `plug.vbus_mode` is refused, and VBUS is on
    /// only between an attach (Rd seen) and the detach, off during a hard reset. `Off` turns VBUS off and the CC
    /// lines open. A current above what the receptacle side can give, or a sender-response time out of range, is
    /// `CurrentRange` or `SenderResponseRange`.
    #[errors(
        InUse,
        CurrentRange,
        SenderResponseRange,
        UnknownSetting,
        ReceptacleBelowOffer,
        ReceptacleAboveOffer,
        OfferAboveCurrent,
        UnsafeOffer,
        NoMeasurement,
        ReversePower,
        PdSink
    )]
    #[effect(actuate)]
    property!(rw+observe source: PdSource, PdSourceError);
    /// Where the source stands: attach, contract, a sink without PD.
    property!(ro+observe state: PdState);
    /// What a charger on the plug offers, without the computer leaving the receptacle: Portwright becomes a sink on the
    /// plug (Rd on A5), waits up to `wait` for the charger's VBUS, takes its Source_Capabilities, requests 5 V at 100 mA
    /// or less, and shows no Rd again. Answered when the charger's VBUS is gone, or a second later.
    ///
    /// From the call until that VBUS is gone the plug's switch stays open: whatever switches it on is refused with
    /// [`Cause::PdSink`], so the charger and the computer never meet. Refused while the plug has VBUS from either side,
    /// during an SWD session, and while the board runs from the plug.
    ///
    /// A charger without PD is an answer, not an error: no objects, and the current its Rp announces.
    #[errors(
        InUse,
        WaitRange,
        PlugVbusOn,
        PlugPowered,
        BoardOnPlug,
        NoMeasurement,
        NoCharger,
        Running
    )]
    #[since = "w4.7"]
    #[effect(actuate)]
    fn caps(wait: Second) -> Result<PdCaps<'i>, PdCapsError>;
}

/// The answer of [`PlugPd::caps`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct PdCaps<'i> {
    /// The current the charger's Rp announces: the highest seen before its first message, as a PD 3.x charger changes
    /// its Rp to say who may talk.
    pub rp: RpCurrent,
    /// Plug VBUS, the highest update while the charger was connected.
    pub vbus: Volt,
    /// The major revision of USB PD both sides speak: 2 or 3 (1 for a PD 1.0 charger). `None` without PD.
    pub revision: Option<u8>,
    /// The Power Data Objects of the last Source_Capabilities, as on the wire. EPR offers are not among them: the first
    /// object only says that there are some (bit 23).
    pub objects: MaxLen<RefVec<'i, u32>, 7>,
    pub end: PdCapsEnd,
}

/// The current of a Type-C source as its Rp announces it.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum RpCurrent {
    /// No Rp on the CC line: VBUS without a Type-C source.
    None,
    /// The default of USB: 0.5 A, 0.9 A on USB 3.
    DefaultUsb,
    /// 1.5 A at 5 V.
    A1_5,
    /// 3 A at 5 V.
    A3_0,
}

/// How [`PlugPd::caps`] ended. A host reads an end of a newer firmware as `Unknown`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum PdCapsEnd {
    /// The charger offered, accepted the request and gave its power.
    Contract,
    /// VBUS, but no Source_Capabilities, not even after Hard Resets: a charger without PD.
    NoPd,
    /// The charger offered, and refused 5 V at 100 mA.
    Refused,
    /// The charger offers no fixed 5 V, which every charger has to.
    NoFit,
    /// The charger offered, but did not finish the exchange.
    NoAnswer,
    /// The charger's VBUS went off, or did not come back after a Hard Reset.
    Disconnected,
    /// VBUS above the 5.5 V that a contract for 5 V allows: Rd went off at once.
    OverVoltage { vbus: Volt },
}

/// What `plug.pd.source` is set to. A setting from a newer host is refused.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum PdSource {
    /// No source: CC open, plug VBUS off.
    Off,
    /// Rp on the CC lines and PD towards the DUT. One fixed PDO: 5 V at `max_current`, which also picks the Rp
    /// (default USB up to 0.9 A, 1.5 A, 3.0 A above).
    Source {
        max_current: Ampere,
        /// SenderResponseTimer, `None` for the spec's (usbpd's 30 ms). A longer one is a test knob, out of spec: it
        /// gives a slow sink (one driven from a computer) time to answer Source_Capabilities, so its margin can be
        /// measured. It stretches usbpd's tPSHardReset too (the same 30 ms). 24 ms to 1 s.
        sender_response: Option<Second>,
    },
}

/// Where the PD source stands, see [`PlugPd::state`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum PdState {
    /// The source is off.
    Off,
    /// Rp on, waiting for a sink's Rd.
    Unattached,
    /// Rd seen on `cc`: VBUS comes on once the receptacle can carry the offer and the device does not feed the plug,
    /// then the capabilities go out.
    Attached { cc: CcPolarity },
    /// A contract: the sink's request, accepted, and PS_RDY sent.
    Contract {
        cc: CcPolarity,
        contract: PdContract,
    },
    /// The sink never answered the capabilities (nCapsCount): a Type-C sink without PD, VBUS stays at 5 V.
    NoPd { cc: CcPolarity },
    /// The policy engine stopped (no answer after hard resets, a protocol error), or the guard cut VBUS: VBUS off
    /// until the sink detaches and attaches again.
    Failed { cc: CcPolarity },
}

/// A PD contract: what the sink asked for and got.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct PdContract {
    /// The PDO the sink chose, 1-based.
    pub object_position: u8,
    pub voltage: Volt,
    pub operating_current: Ampere,
    pub max_current: Ampere,
}

/// One record of `pd_log`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct PdRecord<'i> {
    /// Device time (`clock`) in µs, 32 bits: when a message was received or its transmission ended, when an event
    /// happened. Wraps every 71.6 min: a host unwraps it against when it received the record.
    pub time: Second,
    /// The port the record belongs to.
    #[since = "w3.0"]
    pub port: PdPort,
    pub event: PdEvent<'i>,
}

/// A USB PD port of Portwright.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum PdPort {
    /// The plug J501 towards the DUT, UCPD2.
    Plug,
    /// The receptacle J401 towards the computer or charger, UCPD1.
    Host,
}

/// What a [`PdRecord`] records. A host reads an event of a newer firmware as `Unknown`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum PdEvent<'i> {
    /// The partner on `cc`, debounced: a sink's Rd when Portwright is the source.
    Attached { cc: CcPolarity },
    /// Both CC lines open again.
    Detached,
    /// Plug VBUS switched by the source.
    Vbus { on: bool },
    /// A message received with a good CRC: header and data objects as on the wire (little endian), GoodCRC included.
    Rx {
        sop: PdSop,
        bytes: MaxLen<RefVec<'i, u8>, 30>,
    },
    /// A message sent, as on the wire, and how the transmission ended.
    Tx {
        sop: PdSop,
        outcome: PdTxOutcome,
        bytes: MaxLen<RefVec<'i, u8>, 30>,
    },
    /// A received message dropped by the PHY (CRC error, overrun).
    RxDiscarded,
    /// A hard reset received from the port partner.
    HardResetRx,
    /// A hard reset sent by Portwright.
    HardResetTx,
    /// A Cable Reset received: the port partner resetting the cable plugs (SOP' and SOP'').
    #[since = "w3.0"]
    CableResetRx,
}

/// Which start of packet a message came with.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum PdSop {
    /// The port partner.
    Sop,
    /// The cable plug at the near end (or the only one).
    SopPrime,
    /// The cable plug at the far end.
    SopDoublePrime,
    /// SOP'_Debug.
    #[since = "w3.0"]
    SopPrimeDebug,
    /// SOP''_Debug.
    #[since = "w3.0"]
    SopDoublePrimeDebug,
}

/// How a transmission ended.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum PdTxOutcome {
    /// On the wire; the GoodCRC, when it comes, is an `Rx` of its own.
    Sent,
    /// Not sent: the line was busy (a message coming in).
    Discarded,
    /// Cut short by a hard reset.
    HardReset,
}

/// Header J701: the VBUS_SW output and the photo-MOS relay.
#[ww_trait]
pub trait Header {
    /// VBUS_SW switch (J701 pin 10) state, with the trip reason. `Fault`: the I/O expander that switches it stopped
    /// answering, and the firmware switched it off.
    property!(ro+observe vbus_sw: VbusState);
    /// How the firmware drives VBUS_SW, as [`Plug::vbus_mode`]. `Refused` for a mode that switches it on while the I/O
    /// expander does not answer.
    #[errors(
        OverVoltage,
        PdHoldsVbus,
        NoMeasurement,
        InvalidMode,
        VoltageAbove,
        CurrentNotMeasured,
        CurrentAbove,
        CommonError(Refused)
    )]
    #[effect(actuate)]
    property!(rw+observe vbus_sw_mode: VbusMode, PowerError);
    /// Relay closed. Closing it is `Refused` while the I/O expander does not answer, and it opens when the expander
    /// stops answering.
    #[errors(CommonError(Refused))]
    #[effect(actuate)]
    property!(rw+observe relay: bool);
    /// Who has H1 / H2 (PB3 / PB4, IO7 / IO8 on rev A) now: `uart[1]` from boot, `i2c[1]` while it is a master, the
    /// GPIO bank while H1 or H2 is out of analog mode, an SWD session on the header. `uart[1]` waits and restarts with its last line setting when
    /// the other lets go.
    #[since = "w3.1"]
    property!(ro+observe io_function: HeaderFunction);
    /// Ends `i2c[1]` or an SWD session on the header, or sets the GPIO bank's H1 / H2 to analog, and gives them back to
    /// `uart[1]`.
    #[since = "w3.1"]
    #[effect(actuate)]
    fn release_io();
}

/// Who owns the header's H1 / H2 pins.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum HeaderFunction {
    /// `uart[1]`, the default.
    Uart,
    /// `i2c[1]`: H1 is SCL, H2 is SDA.
    I2c,
    /// The GPIO bank `gpio[1]`: H1 or H2 is out of analog mode.
    #[since = "w3.2"]
    Gpio,
    /// An SWD session with [`SwdPort::Header`]: H1 is SWCLK, H2 is SWDIO.
    #[since = "w4.7"]
    Swd,
}

/// State of a VBUS switch.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum VbusState {
    Off,
    On,
    /// The switch latched off on its own (U601 FLTB), or a debugger halted the microcontroller while it was on; the
    /// next `on` re-arms it.
    Fault,
    /// The firmware cut it.
    Tripped(GuardTrip),
    /// Plug VBUS only: off because the time of `plug.vbus_off_after` ran out, until the next write of the mode. No fault.
    /// A switch that was `Fault` or `Tripped` by then keeps that state.
    #[since = "w4.7"]
    TimeUp,
}

/// Why the firmware cut a VBUS switch.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum GuardTrip {
    OverVoltage,
    OverCurrent,
    OverPower,
    /// The computer's or the plug's VBUS stayed above 22 V, more than the board is made for, whatever the mode allows.
    #[since = "w4.5"]
    VbusAboveRating,
    /// The comparator cut the switch without firmware in the path: more current to the device than
    /// `device.settings.plug_vbus_cut_current`, in any mode.
    #[since = "w4.5"]
    HardwareOverCurrent,
    /// Header VBUS only: the computer's VBUS moved more than 2 V from its level at switch-on, as a new PD contract
    /// makes it, though still under `max_voltage`.
    #[since = "w4.5"]
    VbusChanged,
    /// Plug VBUS only: the device had plug VBUS above the computer's by more than
    /// `device.settings.plug_vbus_reverse_margin`, in any mode. The switch would pass it to the computer.
    #[since = "w4.6"]
    ReversePower,
}

/// How the firmware drives a VBUS switch. The limits apply to the receptacle VBUS (`meter.reading`). More modes
/// come later (`Auto` with PD negotiation); a host reads one it doesn't know as `Unknown`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum VbusMode {
    /// Off.
    ForceOff,
    /// On while VBUS stays under `max_voltage`; above it off, reported as `Tripped(OverVoltage)`. Hosts default to
    /// 5.5 V.
    ForceOn { max_voltage: Volt },
    /// On, and off when any limit is exceeded, reported as `Tripped(..)`. The hardware cut on the computer -> DUT
    /// path is separate from these limits and higher (`device.settings.plug_vbus_cut_current`).
    Auto {
        max_voltage: Volt,
        max_current: Ampere,
        max_power: Watt,
        /// How long after each switch-on `max_current` and `max_power` are not judged, for the input capacitors of
        /// the device; 0 to 1 s, 0 without one. `max_voltage` and every cut that is not this mode's limit act at
        /// once. A write while the switch is on does not start it again.
        #[since = "w4.7"]
        #[default = ww_si::Millis::new(0u32)]
        trip_delay: ww_si::Millis<u32>,
    },
}

/// Errors of the VBUS switches. The English texts are the host's (`portwright-core`).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq),
    ww_repr = unib32,
    display
)]
pub enum PowerError {
    /// VBUS_IN is above the mode's maximum.
    OverVoltage { measured: Volt },
    /// The PD source drives plug VBUS (`plug.pd`).
    #[since = "w4.0"]
    PdHoldsVbus,
    /// VBUS_IN has not been measured yet.
    #[since = "w4.0"]
    NoMeasurement,
    /// A limit that is not positive, a `trip_delay` above 1 s, or a mode this firmware doesn't know.
    #[since = "w4.0"]
    InvalidMode,
    /// `max_voltage` is above `max`, the highest limit a USB source gives.
    #[since = "w4.0"]
    VoltageAbove { max: Volt },
    /// `Auto` on a switch whose current isn't measured.
    #[since = "w4.0"]
    CurrentNotMeasured,
    /// Another cycle is running.
    #[since = "w4.0"]
    CycleRunning,
    /// `vbus_mode` is `ForceOff`.
    #[since = "w4.0"]
    ForceOff,
    /// The off time is outside `min..=max`.
    #[since = "w4.0"]
    OffRange {
        min: ww_si::Micros<u32>,
        max: ww_si::Micros<u32>,
    },
    /// `after` is above `max`.
    #[since = "w4.0"]
    AfterRange { max: ww_si::Micros<u32> },
    /// `max_current` is above `max`, the dongle's rating with a margin.
    #[since = "w4.1"]
    CurrentAbove { max: Ampere },
    /// `device.settings.plug_vbus_cut_current` is outside `min..=max`.
    #[since = "w4.5"]
    CutCurrentRange { min: Ampere, max: Ampere },
    /// The device has plug VBUS above the computer's by more than `device.settings.plug_vbus_reverse_margin`.
    #[since = "w4.6"]
    ReversePower { plug: Volt, receptacle: Volt },
    /// `device.settings.plug_vbus_reverse_margin` is outside `min..=max`.
    #[since = "w4.6"]
    ReverseMarginRange { min: Volt, max: Volt },
    /// `plug.vbus` is `Fault` or `Tripped`. Only a press of the button gets this ([`InputEvent::Acted`]): a call from
    /// the computer switches on again.
    #[since = "w4.6"]
    Latched,
    /// `plug.vbus_off_after` is outside `min..=max`.
    #[since = "w4.7"]
    OffAfterRange {
        min: ww_si::Millis<u32>,
        max: ww_si::Millis<u32>,
    },
}

ww_api::api_error!(PowerError);

/// Errors of `plug.pd.source`. The English texts are the host's (`portwright-core`).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq),
    ww_repr = unib32,
    display
)]
pub enum PdSourceError {
    /// A function holds the plug CC pins.
    InUse { by: Holder },
    /// `max_current` is outside `min_ma..=max_ma`.
    CurrentRange { min_ma: u32, max_ma: u32 },
    /// `sender_response` is outside `min..=max`.
    SenderResponseRange {
        min: ww_si::Millis<u32>,
        max: ww_si::Millis<u32>,
    },
    /// A setting this firmware doesn't know.
    UnknownSetting,
    /// Receptacle VBUS is below the offer.
    ReceptacleBelowOffer,
    /// Receptacle VBUS is above the offer.
    ReceptacleAboveOffer,
    /// The offer is above what the receptacle gives.
    OfferAboveCurrent,
    /// The offer is unsafe for another reason.
    UnsafeOffer,
    /// VBUS_IN has not been measured yet.
    NoMeasurement,
    /// The device has plug VBUS above the computer's by more than `device.settings.plug_vbus_reverse_margin`.
    #[since = "w4.6"]
    ReversePower,
    /// [`PlugPd::caps`] has the plug until the charger's VBUS is gone.
    #[since = "w4.7"]
    PdSink,
}

ww_api::api_error!(PdSourceError);

/// Errors of `plug.pd.caps`. The English texts are the host's (`portwright-core`).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq),
    ww_repr = unib32,
    display
)]
pub enum PdCapsError {
    /// A function holds the plug CC pins, or an SWD session runs.
    InUse { by: Holder },
    /// `wait` is outside `min..=max`.
    WaitRange {
        min: ww_si::Millis<u32>,
        max: ww_si::Millis<u32>,
    },
    /// The plug's switch is on, or a cycle is about to switch it on.
    PlugVbusOn,
    /// Plug VBUS is there already, from the device.
    PlugPowered { plug: Volt },
    /// The board runs from the plug.
    BoardOnPlug,
    /// Plug VBUS has not been measured yet.
    NoMeasurement,
    /// No VBUS came within `wait`.
    NoCharger,
    /// Another call runs, or the charger's VBUS is not gone yet.
    Running,
}

ww_api::api_error!(PdCapsError);

/// Errors of the meter's settings. The English texts are the host's (`portwright-core`).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq),
    ww_repr = unib32,
    display
)]
pub enum MeterError {
    /// The window is outside `min..=max`.
    WindowRange {
        min: ww_si::Micros<u32>,
        max: ww_si::Micros<u32>,
    },
    /// A deadband that is not a non-negative integer number of mV / mA.
    DeadbandInvalid,
    /// A calibration constant outside its limit, more than a working board needs.
    #[since = "w4.6"]
    CalibrationRange,
    /// The board has a calibration or a record of one that it can't use, and `replace` is not set.
    #[since = "w4.6"]
    AlreadyCalibrated,
}

ww_api::api_error!(MeterError);

/// A function of the firmware that holds MCU pins, as the claim table names it.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq),
    ww_repr = unib32,
    no_future_version,
    display,
    cfg_attr_borrowed(feature = "defmt", derive(defmt::Format))
)]
pub enum Holder {
    /// PF0 / PF1 on TIM14 / TIM15: `debug.led_set` or `leds`.
    #[display("the LEDs (use led_set)")]
    Leds,
    /// VBUS_IN (PA3) and the current (PB0) on the ADC.
    #[display("the power meter")]
    Meter,
    /// The button and switch divider (PA7) on the ADC.
    #[display("the button")]
    Button,
    /// `uart[1]`: USART5 on H1 / H2 (PB3 / PB4); on rev A also PB1, which is tied to H1 (IO7).
    #[display("the header UART (uart[1])")]
    HeaderUart,
    /// V_SBU select (PD3), held at 3.3 V before PA0 / PA1 ever drive.
    #[display("V_SBU select")]
    VSbu,
    /// A CMSIS-DAP session: the SBU pins on both sides of the level shifter, its OE, the pull-ups.
    #[display("an SWD session")]
    Swd,
    /// A CMSIS-DAP session's stopgap drive of the plug CC lines (FW-17), taken only when UCPD2 doesn't hold them.
    #[display("an SWD session (plug CC)")]
    SwdCc,
    /// UCPD1 with a CC role: the receptacle CC pins.
    #[display("UCPD1 (ucpd_role)")]
    Ucpd1,
    /// UCPD2 with a CC role: the plug CC pins.
    #[display("UCPD2 (ucpd_role)")]
    Ucpd2,
    /// The PD source on the plug (`plug.pd`, API-30): the plug CC pins, as [`Holder::Ucpd2`].
    #[display("the PD source (plug.pd)")]
    PdSource,
    /// `gpio[0]` with SBU1 or SBU2 out of analog mode: PA1 and PA0 (API-15).
    #[display("gpio on SBU1 / SBU2")]
    PlugSbu,
    /// `gpio[0]` with A2 or B2 out of analog mode: PB13 and PB5 (API-15). Rev A only.
    #[display("gpio on A2 / B2")]
    PlugIo,
    /// `uart[0]` on SBU (API-14): the level shifter's B side (PB6..PB9, PB11), its OE, and PA0 / PA1 held as inputs.
    #[display("the plug UART (uart[0])")]
    SbuUart,
    /// `sbu.route_usb` (Plus, API-14): the plug SBU lines on hub port 4 through U901, the MCU's SBU pins Hi-Z.
    #[display("SBU routed to USB")]
    SbuUsb,
    /// `i2c[0]` on SBU (API-16): the same pins as [`Holder::SbuUart`], I2C1 on the level shifter's B side.
    #[display("the plug I2C (i2c[0])")]
    SbuI2c,
    /// `i2c[1]` (API-16): I2C3 on H1 / H2, the pins of [`Holder::HeaderUart`].
    #[display("the header I2C (i2c[1])")]
    HeaderI2c,
    /// `gpio[1]` with H0 out of analog mode (API-15): PB1 on rev B, PA2 (IO9) on rev A.
    #[display("gpio on H0")]
    HeaderGpioH0,
    /// `gpio[1]` with H1 or H2 out of analog mode: the pins of [`Holder::HeaderUart`].
    #[display("gpio on H1 / H2")]
    HeaderGpioH1H2,
    /// `gpio[1]` with H3 out of analog mode: PB5 on rev B, PB12 (IO10) on rev A.
    #[display("gpio on H3")]
    HeaderGpioH3,
}

/// Who or why in a common error of any item (`InUse { by }`, `Refused { reason }`, `InvalidArgument { reason }`,
/// `WrongState { reason }`, `NoPower { rail }`): the root's detail type (`#[ww_api_root(detail = Cause)]`, API-73).
/// The firmware sends the variant, the text of its doc line is the host's `Display`; what a script reads
/// (`refused`, `invalid_argument`, ...) is the common error's kind, as before.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq),
    ww_repr = unib32,
    display,
    cfg_attr_borrowed(feature = "defmt", derive(defmt::Format))
)]
pub enum Cause {
    /// A function of the firmware holds the pins or the port: its name.
    #[display("{0}")]
    Holder(Holder),
    /// NRST
    Nrst,
    /// tied to GND
    TiedToGnd,
    /// tied to 3.3 V
    TiedTo3v3,
    /// our own USB
    OwnUsb,
    /// our own SWD and BOOT0
    OwnSwdBoot0,
    /// hub reset: use hub.recover
    HubReset,
    /// 5V_EN: use header.vbus_sw_mode, it has the guard
    Pin5vEn,
    /// CC_DA_EN: Rp on the computer's CC on rev A
    CcDaEn,
    /// PWR_EN: use plug.vbus_mode, it has the guard
    PwrEn,
    /// hub I2C: use hub_read / hub_write
    HubI2cPins,
    /// HUB_I2C_EN: the hub's bus pull-ups, they pick its mode
    HubI2cEn,
    /// PLUG_CC2_RD_EN: the Rd on the plug's B5
    PlugCc2RdEn,
    /// the hub and expander bus
    HubExpanderBus,
    /// VIO_SP: the VIO DAC
    VioSp,
    /// CP_PWM: the VIO charge pump
    CpPwm,
    /// UCPD1 dead-battery pins on the receptacle CC
    Ucpd1DeadBattery,
    /// PLUG_RP_DA_EN: the Rp on the plug's CC
    PlugRpDaEn,
    /// PLUG_CC2: the plug's B5, up to 5.5 V
    PlugCc2,
    /// MCU_PU_EN: the SBU and header pull-ups
    McuPuEn,
    /// SBU_DIR: the SBU level shifter's direction
    SbuDir,
    /// SBU level shifters: a push-pull output on one SBU line excludes open drain and pulls on the other
    SbuShifter,
    /// PB1 and PB3 (IO7) share a net: only one may drive
    TiedIo7,
    /// PB6, PB9 and PB11 share SBU2_VT: only one may drive
    TiedSbu2Vt,
    /// PB7 and PB8 share SBU1_VT: only one may drive
    TiedSbu1Vt,
    /// SBU_OE high while PA0 / PA1 drive the SBU lines
    OeWithDirect,
    /// PA0 / PA1 push-pull need V_SBU at 3.3 V (PD3 high)
    DirectWithoutVsbu,
    /// ~PWR_FLT is U601's open-drain FLTB: input or open drain only
    PwrFltPushPull,
    /// not peripheral space
    NotPeripheralSpace,
    /// no peripheral at this address
    NoPeripheralAtAddress,
    /// UCPD1's Rd keeps the computer's VBUS on (rev B)
    Ucpd1RdOnly,
    /// Rp on UCPD1 presents a source to the computer (rev A)
    Ucpd1RpPresentsSource,
    /// CC pins in use by an SWD session
    CcHeldBySwd,
    /// CC pins in use by the PD source
    CcHeldByPdSource,
    /// CC pins in use
    CcHeld,
    /// STATUS/COMMAND drops our own USB: use hub.recover
    HubStatusCommand,
    /// unknown pin mode
    UnknownPinMode,
    /// AF 0..=7
    AfRange,
    /// pin 0..=15
    PinRange,
    /// not a pin of the LQFP48
    NotAPin,
    /// no such pin in the bank
    NoSuchPin,
    /// words 1..=32
    WordsRange,
    /// not word aligned
    NotWordAligned,
    /// unknown CC role
    UnknownCcRole,
    /// at most 32 bytes
    AtMost32Bytes,
    /// len 1..=32
    LenRange,
    /// unknown level
    UnknownLevel,
    /// unknown mode
    UnknownMode,
    /// unknown capture
    UnknownCapture,
    /// not an integer number of s, ms or us
    NotWholeDuration,
    /// outside what the bus does
    OutsideBus,
    /// i2c not configured as a master
    I2cNotMaster,
    /// no sync line, never a master
    ClockNoSync,
    /// a break of up to 5 s
    BreakUpTo5s,
    /// the pin is on an alternate function
    PinOnAlternate,
    /// the port is not open in line mode
    PortNotLineMode,
    /// no test mode on this port
    NoTestModeOnPort,
    /// TX and RX only
    TxRxOnly,
    /// test mode only
    TestModeOnly,
    /// uart[0] port
    UartPort,
    /// uart[0] monitor
    UartMonitor,
    /// plug VBUS
    PlugVbus,
    /// bus pull-ups
    BusPullups,
    /// VIO
    #[since = "w4.3"]
    Vio,
    /// the I/O expander does not answer
    #[since = "w4.4"]
    ExpanderBus,
    /// the target's level is below VIO, see `vio.target`
    #[since = "w4.6"]
    TargetLevel,
    /// uart[0] serial port (a terminal program)
    #[since = "w4.6"]
    UartAcm,
    /// the PD sink has the plug until the charger's VBUS is gone (plug.pd)
    #[since = "w4.7"]
    PdSink,
    /// the plug CAN (can[0])
    #[since = "w4.7"]
    PlugCan,
    /// the header CAN (can[1])
    #[since = "w4.7"]
    HeaderCan,
    /// the CAN clock is not locked to the computer's USB clock
    #[since = "w4.7"]
    CanClock,
    /// the CAN clock of 40 MHz does not divide to this bit rate
    #[since = "w4.7"]
    CanBitRate,
    /// this bit timing leaves too little room for the clock error of two nodes
    #[since = "w4.7"]
    CanTolerance,
    /// at most 3 Mbit/s on H0
    #[since = "w4.7"]
    CanLineRate,
    /// an SWD session on the header (H1, H2)
    #[since = "w4.7"]
    HeaderSwd,
    /// the target's reset of an SWD session on the header (H3)
    #[since = "w4.7"]
    HeaderSwdReset,
    /// the bit timing is outside the controller's limits
    #[since = "w4.7"]
    CanTiming,
    /// delay compensation needs a data prescaler of 1 or 2, and an offset and filter of up to 127 clock periods
    #[since = "w4.7"]
    CanTdc,
    /// not a CAN filter: IDs of one kind in rising order, FIFO 0 or 1
    #[since = "w4.7"]
    CanFilter,
}

/// The answer of [`Plug::vbus_pulse`]: the state after the pulse and its edges as the timer saw them.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct VbusPulse {
    /// Plug VBUS after the pulse, as `plug.vbus` reports it.
    pub state: VbusState,
    /// How long the enable pin stayed low: the timer's count between the two pin writes, in microseconds.
    pub off: Second,
    /// How much later than asked the off edge came (interrupt latency), in microseconds.
    pub late: Second,
}

/// The plug's USB data lines to the DUT.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, no_future_version)]
pub enum DataPath {
    Connected,
    Cut,
}

/// Cable orientation for everything on the plug SBU lines. Three by nature, no future variant.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, no_future_version)]
pub enum Orientation {
    /// Detected: at an SWD connect from the SBU levels the target's pulls give, `Normal` where nothing is detected.
    Auto,
    /// SBU1 = SWCLK / TX, SBU2 = SWDIO / RX.
    Normal,
    /// SBU1 = SWDIO / RX, SBU2 = SWCLK / TX.
    Swapped,
}

/// What the plug's CC lines show.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct CcState {
    pub polarity: CcPolarity,
    pub pull: CcPull,
}

/// Which CC line of the plug the DUT pulls: `Cc1`, A5, is the only one it has.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum CcPolarity {
    /// No pull seen (yet).
    Unknown,
    Cc1,
    Cc2,
}

/// The pull the DUT has on its CC line. The board sees only the opposite of its own (USB Type-C R2.0, tables 4-14 and
/// 4-15).
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum CcPull {
    /// The board has no pull on the line and does not look at it.
    Unknown,
    /// No opposite pull: nothing is there, or a DUT with the same pull as the board. With the board's Rp that is another
    /// source, with its Rd another sink.
    Open,
    /// A sink. Seen with the board's Rp.
    Rd,
    /// The chip in a cable or an accessory, or a line held low. Seen with the board's Rp.
    Ra,
    /// A source. Seen with the board's Rd.
    Rp,
}

// ---------------------------------------------------------------------------------------------------------------
// sbu

/// The plug SBU lines: one function owns them at a time. A function's `configure` takes them when they are free and
/// answers `InUse` while another one holds them.
#[ww_trait]
pub trait Sbu {
    /// Who has SBU now.
    property!(ro+observe function: SbuFunction);
    /// All SBU pins Hi-Z, level shifters and pull-ups off; ends whatever has SBU: UART, I2C, GPIO, USB, a CMSIS-DAP
    /// session.
    #[effect(actuate)]
    fn release();
    /// VIO, the signal level of the SBU lines, as `vio.level` sets it: 0 while it is off.
    property!(ro+observe level: Volt);
    /// 2.2 kOhm pull-ups to VIO on both lines, for I2C and open-drain GPIO. On needs VIO (`NoPower`) and no other
    /// function on SBU (`InUse`); they go off when a push-pull function takes the lines.
    #[errors(CommonError(InUse, NoPower, Refused))]
    #[effect(actuate)]
    property!(rw pullups: bool);
    /// Plug SBU to hub port 4 as USB. Needs no VIO.
    #[errors(CommonError(InUse, Unsupported, Refused))]
    #[effect(actuate)]
    fn route_usb(enabled: bool);
}

/// Who owns the plug SBU lines.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum SbuFunction {
    /// Hi-Z.
    Off,
    Swd,
    Uart {
        owner: UartOwner,
    },
    I2c,
    Gpio,
    /// USB on the SBU lines, hub port 4.
    Usb,
    /// `can[0]`.
    #[since = "w4.7"]
    Can,
}

/// Who holds `uart[0]`: WireWeaver or the CDC-ACM tty.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum UartOwner {
    WireWeaver,
    /// The serial port of the computer, from the open of a terminal program until its close. `uart[0].rx` gets a copy
    /// of what it receives, and `uart[0].monitor` of both directions.
    Acm,
}

// ---------------------------------------------------------------------------------------------------------------
// vio

/// VIO: the signal level of the plug SBU lines and the header lines H1..H3. Rev B makes it with the MCU's DAC and an
/// op-amp follower, 1.2 to 3.3 V; rev A has a fixed 3.3 V. H0 is a 3.3 V line on both. `sbu.level` and the IO level
/// of `uart[]`, `i2c[]` and `gpio[]` report it.
#[ww_trait]
pub trait Vio {
    /// The level VIO is set to, rounded to the DAC's step. A new level applies at once to every function on SBU and
    /// to H1..H3: set it to the target's level before a function drives the lines.
    ///
    /// VIO is off after boot, which reads as 0 V, unless `device.settings.vio_at_boot` gives a level; writing 0 V
    /// switches it off. A write starts the change, and a read answers `Busy` until VIO is there. When VIO does not get
    /// to its level or leaves it, the board switches it off, and a read answers `NoPower` or `Refused` until the next
    /// write. Observers get no update for such an error, only a `missed` count.
    #[errors(Range, Fixed)]
    #[effect(actuate)]
    property!(rw+observe level: Volt, VioError);
    /// The lowest and highest level `level` takes on this board.
    property!(ro range: VioRange);
    /// Measures the level the target holds the plug's SBU lines at and sets VIO to it. The measurement runs at VIO
    /// 3.3 V: a lower VIO hides a higher level. The lines only receive meanwhile, and the pull-ups go off and stay off.
    ///
    /// Without a [`TargetState::Found`] no level is guessed: VIO goes back to what it was, and `state` says why. The
    /// answer takes up to 1 s. `InUse` while a function has the SBU lines or the header's H1..H3, which are on VIO too.
    #[errors(CommonError(InUse, Busy, NoPower, Refused))]
    #[since = "w4.6"]
    #[effect(actuate)]
    fn detect() -> Result<TargetLevel, VioError>;
    /// The last measurement of the target's level: by `detect`, or by `uart[0]`, which measures before it drives the
    /// lines and does not drive them at [`TargetState::BelowVio`]. `uart[0]` measures at the VIO that is set, so a
    /// higher level reads as VIO there.
    #[since = "w4.6"]
    property!(ro+observe target: TargetLevel);
}

/// The target's signal level on the plug's SBU lines.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct TargetLevel {
    pub state: TargetState,
    /// The standard level the lines are at: 1.2, 1.8, 2.5 or 3.3 V. `None` when they are at none of them.
    pub level: Option<Volt>,
    /// The highest voltage measured on SBU1.
    pub sbu1: Volt,
    /// The highest voltage measured on SBU2.
    pub sbu2: Volt,
}

/// What a measurement of the target's level found.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, future_version = Other)]
pub enum TargetState {
    /// Nothing was measured since the start, or since `uart[0]` was configured.
    NotMeasured,
    /// The target holds a line at `level`.
    Found,
    /// Nothing holds a line high: the target has no power, or it is silent.
    Silent,
    /// The lines did not get steady.
    Changing,
    /// A line is held at a voltage that is no standard level.
    Unusual,
    /// The two lines are at different standard levels.
    Differ,
    /// The target's level is below VIO: `uart[0]` does not drive the lines.
    BelowVio,
}

/// The levels VIO takes on a board.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct VioRange {
    pub min: Volt,
    pub max: Volt,
}

/// Errors of `vio.level`. The English texts are the host's (`portwright-core`).
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq),
    ww_repr = unib32,
    display
)]
pub enum VioError {
    /// The level is outside `min..=max`, the range of this board.
    Range { min: Volt, max: Volt },
    /// VIO is fixed at `level` on this board: rev A, or a rev B firmware without the DAC drive.
    Fixed { level: Volt },
}

ww_api::api_error!(VioError);

// ---------------------------------------------------------------------------------------------------------------
// inputs, hub, swd

/// The button and the slide switch SW201. Both answer `Timeout` while they are unknown: before the first readings and
/// at a voltage that fits no state.
#[ww_trait]
pub trait Inputs {
    /// Button state, with a press count so no click is lost between updates.
    property!(ro+observe button: ButtonState);
    /// Slide switch position. It is read only while the button is released: held since boot, it is unknown.
    property!(ro+observe switch: SwitchPosition);
    /// Exact edges from the open on, each with the device time it settled at. Unit: one event.
    #[counted]
    stream!(events: InputEvent);
    /// What a button press does on the device itself, default `Off`. A press acts as it goes down, once settled; one
    /// held since the start does nothing. It follows the rules of the matching call, and [`InputEvent::Acted`] says what
    /// came of it. An action this firmware doesn't know is an `InvalidArgument`.
    #[errors(CommonError(InvalidArgument))]
    #[effect(edit)]
    property!(rw button_action: ButtonAction);
}

/// Button state.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq))]
pub struct ButtonState {
    pub pressed: bool,
    /// Presses since boot, counted as the button goes down.
    pub presses: u32,
    /// How long the last press was held, 0 before the first release.
    pub last_held: Second,
}

/// Slide switch SW201 position. Two by nature.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, no_future_version)]
pub enum SwitchPosition {
    /// Off: the switch leaves the input alone.
    A,
    /// On: the switch pulls the input down.
    B,
}

/// An input edge.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum InputEvent {
    Pressed,
    Released {
        held: Second,
    },
    Switched {
        to: SwitchPosition,
    },
    /// The device did what `button_action` says, or refused to: after the `Pressed` it belongs to, for `CycleVbus` at
    /// the end of the cycle. Not sent with `Off`.
    #[since = "w4.6"]
    Acted {
        action: ButtonAction,
        outcome: ActionOutcome,
    },
}

/// What came of a button action: what the matching call would have answered.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum ActionOutcome {
    /// Done; `plug.vbus` or `plug.data` has the new state.
    Done,
    /// Refused with an error of the VBUS switch.
    Power(PowerError),
    /// Refused as `CommonError::Refused` with this cause.
    Refused(Cause),
}

/// What a button press does on the device.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum ButtonAction {
    /// Nothing: only reported.
    Off,
    /// `plug.vbus_mode`: on to `ForceOff`, and the next press back to the mode that was on. A mode written in between
    /// stands: a press never switches on what something else switched off (`ForceOff`).
    ToggleVbus,
    /// `plug.vbus_cycle` with 500 ms off, SBU left as it is.
    CycleVbus,
    /// `plug.data`: connected to cut and back.
    ToggleData,
}

/// The USB hub U301; the MCU's own USB is on its port 1.
#[ww_trait]
pub trait Hub {
    /// Hub state and recoveries (FW-18).
    property!(ro+observe state: HubState);
    /// Reset, configure and attach the hub. Answered first, done 100 ms later: our own USB link drops for ~2 s.
    #[effect(actuate, reset)]
    fn recover();
}

/// Hub state.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct HubState {
    pub phase: HubPhase,
    /// Recoveries since boot.
    pub recoveries: u32,
    /// Why the hub was last lost, `None` if never.
    pub last_cause: Option<HubLoss>,
}

/// Hub phase.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum HubPhase {
    Reset,
    Configuring,
    Attached,
    Lost,
}

/// Why the hub was lost.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum HubLoss {
    /// Our own USB device was reset after it had been configured.
    DeviceDropped,
    /// The hub stopped answering on I2C.
    I2cProbe,
    /// `recover` was called.
    Requested,
}

/// SWD-host settings and session, on the plug's SBU lines or the header; the transfers go through the CMSIS-DAP v2 interface.
#[ww_trait]
pub trait Swd {
    /// How the SWD-host drives the plug SBU lines (FW-89): always `BitBang` on rev B, any other mode is refused.
    #[errors(CommonError(InvalidArgument))]
    #[effect(actuate)]
    property!(rw mode: SwdMode);
    /// CMSIS-DAP session, with the SWCLK in use: a request above the limit is lowered.
    property!(ro+observe session: SwdSession);
    /// Where the next `DAP_Connect` starts its session, kept over a restart (FW-116). `InUse` while a session runs.
    #[since = "w4.7"]
    #[errors(CommonError(InUse, InvalidArgument))]
    #[effect(actuate)]
    property!(rw port: SwdPort);
}

/// The lines of an SWD session, see [`Swd::port`]. A port from a newer host arrives as `Unknown`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum SwdPort {
    /// SBU1 / SBU2 of the plug, in the cable's orientation, with both CC lines high. The default. No reset line.
    Plug,
    /// J701: H1 is SWCLK, H2 is SWDIO, H3 the target's reset (open drain), taken only when the debugger uses it. No CC,
    /// and the plug's SBU lines stay free, e.g. for `uart[0]`.
    Header,
}

/// How the SWD-host drives the plug SBU lines, see [`Swd::mode`]. A mode from a newer host arrives as `Unknown`.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum SwdMode {
    /// GPIO bit-bang, 10 kHz to about 3 MHz.
    BitBang,
    /// SPI-driven, on rev A only (FW-21).
    Spi,
}

/// CMSIS-DAP session state.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
pub enum SwdSession {
    Idle,
    /// `orientation` is the one in use, never `Auto`. On the header it is always `Normal`.
    Connected {
        clock: Hertz,
        orientation: Orientation,
    },
}

// ---------------------------------------------------------------------------------------------------------------
// debug

/// Bring-up and production test. Refused always: NRST, supply pins, our USB and SWD, PA15, the VBUS enables (use
/// `plug` / `header`), the hub reset and I2C (use `hub_*`). `InUse` for a pin a running function owns.
#[ww_trait]
#[effect(destructive)]
pub trait Bringup {
    /// Sets a pin's mode and, for outputs, its level.
    #[errors(CommonError(Refused, InUse, InvalidArgument))]
    fn pin_set(pin: McuPin, mode: PinMode, level: Option<Level>) -> Result<PinState, DebugError>;
    /// Reads a pin's registers.
    #[errors(CommonError(InvalidArgument))]
    #[effect(read)]
    fn pin_get(pin: McuPin) -> Result<PinState, DebugError>;
    /// Puts a pin on alternate function `af`.
    #[errors(CommonError(Refused, InUse, InvalidArgument))]
    fn pin_af(pin: McuPin, af: u8) -> Result<PinState, DebugError>;
    /// GPIOA..F registers now.
    #[effect(read)]
    fn pins() -> PinDump<'i>;
    /// GPIOA..F registers as captured first thing in main, before init.
    #[effect(read)]
    fn boot_pins() -> PinDump<'i>;
    /// SMBus block read from the hub.
    #[errors(CommonError(Busy, Timeout), Nack)]
    fn hub_read(reg: u8, len: ww_si::Bytes<u8>) -> Result<MaxLen<RefVec<'i, u8>, 32>, DebugError>;
    /// SMBus block write to the hub.
    #[errors(CommonError(Busy, Timeout, Refused), Nack)]
    fn hub_write(reg: u8, data: MaxLen<RefVec<'i, u8>, 32>) -> Result<(), DebugError>;
    /// UCPD registers and CC line states.
    #[effect(read)]
    fn ucpd(port: UcpdPort) -> UcpdState;
    /// Sets a UCPD port's CC role. `Rp` refused on UCPD1 on rev A.
    #[errors(CommonError(Refused))]
    fn ucpd_role(port: UcpdPort, role: CcRole) -> Result<UcpdState, DebugError>;
    /// Drives one LED directly.
    fn led_set(led: Led, mode: LedMode);
    /// Reads 32-bit words of peripheral space (0x4000_0000..0x5000_2000) only.
    #[errors(CommonError(Refused, InvalidArgument))]
    fn reg_read(addr: u32, words: u8) -> Result<MaxLen<RefVec<'i, u32>, 32>, DebugError>;
    /// Logs `count` numbered lines at once, more than the log keeps up with: the host sees how many are lost.
    fn log_flood(count: u32);
    /// Replays a text capture kept in flash out of the header UART's TX (IO7) by DMA, in a loop at the line's rate,
    /// until `Stop`: a full-rate source for `uart[1].rx` with a jumper from IO7 to IO8. The `tx` sink's items wait
    /// meanwhile. Answers the capture's length in bytes (0 for `Stop`); `Unsupported` in a firmware built without
    /// the feature `uart-replay`, `InvalidArgument` for a capture it doesn't know.
    #[errors(CommonError(Unsupported, InvalidArgument))]
    fn uart_replay(capture: ReplayCapture) -> Result<ww_si::Bytes<u32>, DebugError>;
}

/// A text capture for [`Bringup::uart_replay`], 32 KiB each, as a serial console would send it (CR LF).
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum ReplayCapture {
    /// Stop replaying.
    Stop,
    /// A Linux kernel boot log.
    Boot,
    /// `ls -laR --color` of a system directory.
    Ls,
    /// `top` in a 160x50 terminal: a TUI redrawing.
    Top,
}

/// An MCU pin: port and number.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct McuPin {
    pub port: GpioPort,
    /// 0..=15
    pub pin: u8,
}

/// STM32G0B1 GPIO port.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, no_future_version)]
pub enum GpioPort {
    A,
    B,
    C,
    D,
    E,
    F,
}

/// Pin mode for [`Bringup::pin_set`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum PinMode {
    Analog,
    Input,
    InputPullUp,
    InputPullDown,
    PushPull,
    OpenDrain,
    OpenDrainPullUp,
}

/// A pin's register bits.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct PinState {
    /// MODER: 0 input, 1 output, 2 alternate, 3 analog.
    pub moder: u8,
    /// OTYPER: open drain.
    pub open_drain: bool,
    /// OSPEEDR.
    pub speed: u8,
    /// PUPDR: 0 none, 1 up, 2 down.
    pub pull: u8,
    /// AFR.
    pub af: u8,
    /// IDR.
    pub input: bool,
    /// ODR.
    pub output: bool,
}

/// GPIOA..F registers.
#[derive_shrink_wrap(owned(feature = "std"), derive(Clone, Debug, PartialEq, Eq))]
pub struct PinDump<'i> {
    pub ports: MaxLen<RefVec<'i, PortRegs>, 6>,
}

/// One GPIO port's registers.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct PortRegs {
    pub port: GpioPort,
    pub moder: u32,
    pub otyper: u32,
    pub ospeedr: u32,
    pub pupdr: u32,
    pub idr: u32,
    pub odr: u32,
    pub afrl: u32,
    pub afrh: u32,
}

/// UCPD1 (receptacle) or UCPD2 (plug).
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib, no_future_version)]
pub enum UcpdPort {
    Ucpd1,
    Ucpd2,
}

/// UCPD registers.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct UcpdState {
    pub cr: u32,
    pub sr: u32,
    /// TYPEC_VSTATE_CC1 (SR bits 16..17).
    pub cc1: u8,
    /// TYPEC_VSTATE_CC2 (SR bits 18..19).
    pub cc2: u8,
}

/// A CC role for [`Bringup::ucpd_role`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum CcRole {
    Off,
    Rd,
    Rp0A9,
    Rp1A5,
    Rp3A0,
}

/// One of the two LEDs.
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum Led {
    Power,
    Status,
}

/// What an LED does, for [`Bringup::led_set`].
#[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Copy, Clone, Debug, PartialEq, Eq), ww_repr = nib)]
pub enum LedMode {
    Off,
    On,
    Blink {
        on: ww_si::Millis<u16>,
        off: ww_si::Millis<u16>,
    },
    Breath {
        period: ww_si::Millis<u16>,
    },
}

/// Errors of the debug level.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Clone, Debug, PartialEq, Eq),
    ww_repr = unib32,
    display
)]
pub enum DebugError {
    /// The hub did not acknowledge.
    Nack,
}

ww_api::api_error!(DebugError);

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    /// [`InputEvent`] as hosts before [`InputEvent::Acted`] know it.
    #[derive_shrink_wrap(borrowed, owned(feature = "std"), derive(Clone, Debug, PartialEq), ww_repr = nib)]
    enum InputEventBefore {
        Pressed,
        Released { held: Second },
        Switched { to: SwitchPosition },
    }

    #[test]
    fn an_older_host_reads_what_a_press_did_as_an_unknown_event() {
        for outcome in [
            ActionOutcome::Done,
            ActionOutcome::Power(PowerError::Latched),
            ActionOutcome::Refused(Cause::ExpanderBus),
        ] {
            let sent = InputEvent::Acted {
                action: ButtonAction::CycleVbus,
                outcome,
            }
            .to_ww_bytes_owned()
            .expect("serializes");
            assert_eq!(
                InputEventBefore::from_ww_bytes_owned(&sent).expect("an older host reads it"),
                InputEventBefore::Unknown(3)
            );
        }
    }
}
