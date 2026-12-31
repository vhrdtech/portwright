//! Typed facade over the generated client, one struct per level of the API tree (`dongle.plug()`,
//! `dongle.meter()`, ...): every item as an async method with [crate::Error], so the CLI, the GUI and the Python
//! bindings handle `Unimplemented`, device errors and link failures the same way.
//!
//! Levels made of a stdlib trait (`uart[]`, `i2c[]`, `gpio[]`, `adc`, `leds`, the contract under `device`) have the
//! calls Portwright's tools use here, and the generated client of the level through `raw()` for everything else.

use std::fmt;
use std::time::{Duration, Instant};

use portwright_api::DieTemperature;
use portwright_api::{
    Ampere, BoardVariant, ButtonAction, ButtonState, CcRole, CcState, DataPath, DebugError,
    HeaderFunction, HubState, Led, LedMode, McuPin, MeterCalibration, MeterDeadband, MeterError,
    MeterReading, MeterTotals, Orientation, PdCapsError, PdSourceError, PinDumpOwned, PinMode,
    PinState, PowerError, SbuFunction, SwdMode, SwdPort, SwdSession, SwitchPosition, TargetLevel,
    TargetState, UcpdPort, UcpdState, VbusMode, VbusPulse, VbusState, VioError, VioRange,
};
use portwright_board::pd::session;
use wire_weaver::prelude::DeserializeShrinkWrapOwned;
use wire_weaver::shrink_wrap::MaxLen;
use wire_weaver_client::{CallError, PreparedCall, PreparedRead, PreparedWrite};
use ww_si::{Prefix, Second, Volt};

use crate::client::PortwrightClient;
use crate::client::generated::portwright_api_portwright_api as generated;
use crate::client::observe::*;
use crate::device_time::DeviceClock;
use crate::variant::FirmwareVariant;
use crate::{DeviceErrorKind, Error, Result};

pub(crate) async fn read<T: DeserializeShrinkWrapOwned + fmt::Debug>(
    item: &str,
    p: PreparedRead<T>,
) -> Result<T> {
    p.read().await.map_err(|e| Error::client(item, e))
}

async fn write_plain(item: &str, p: PreparedWrite) -> Result<()> {
    p.write().await.map_err(|e| Error::client(item, e))
}

async fn write<E>(item: &str, p: PreparedWrite<CallError<E>>) -> Result<()>
where
    E: DeserializeShrinkWrapOwned + fmt::Display + fmt::Debug + Send + Sync,
    E: 'static,
{
    p.write().await.map_err(|e| Error::call(item, e))
}

pub(crate) async fn call_plain<T: DeserializeShrinkWrapOwned>(
    item: &str,
    p: PreparedCall<T>,
) -> Result<T> {
    p.call().await.map_err(|e| Error::client(item, e))
}

pub(crate) async fn call<T, E>(item: &str, p: PreparedCall<T, CallError<E>>) -> Result<T>
where
    T: DeserializeShrinkWrapOwned,
    E: DeserializeShrinkWrapOwned + fmt::Display + fmt::Debug + Send + Sync,
    E: 'static,
{
    p.call().await.map_err(|e| Error::call(item, e))
}

fn asks_trip_delay(mode: &VbusMode) -> bool {
    matches!(mode, VbusMode::Auto { trip_delay, .. } if trip_delay.value > 0)
}

/// Whether the mode read back from `item` has a trip delay: an older firmware skips the field.
fn trip_delay_taken(item: &str, kept: &VbusMode) -> Result<()> {
    if asks_trip_delay(kept) {
        return Ok(());
    }
    Err(Error::Unimplemented {
        item: format!("the trip delay of {item}, set without it,"),
    })
}

/// Bytes per second asked for `meter.reading` samples: ~1.4 k samples/s of about 4 bytes each, with room for a busy
/// DUT whose current changes every sample. The firmware grants up to 20 kB/s per level.
pub const METER_SAMPLES_BUDGET: u32 = 16_000;

/// Subscribes to an observed level, see [crate::client::observe].
pub(crate) async fn subscribe<U: wire_weaver_client::observe::LevelUpdate>(
    c: &PortwrightClient,
    item: &str,
    p: PreparedObserve<U, U>,
) -> Result<Observer<U, U>>
where
    wire_weaver_client::observe::Observer<U, U>: crate::paced::Receive,
{
    let observer = p.subscribe().await.map_err(|e| Error::client(item, e))?;
    Ok(crate::paced::Paced::new(observer, c))
}

macro_rules! level {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Copy, Clone)]
        pub struct $name<'a> {
            pub(crate) c: &'a PortwrightClient,
        }

        impl<'a> $name<'a> {
            pub(crate) fn new(c: &'a PortwrightClient) -> Self {
                Self { c }
            }
        }
    };
}

// ---------------------------------------------------------------------------------------------------------------
// device

level!(
    /// `device`: the device contract (firmware, board, ids, label, counters, log) and the settings.
    Device
);

/// What `pw info` shows: the contract in one read. A part the firmware doesn't have yet is `None`.
#[derive(Clone, Debug)]
pub struct DeviceSummary {
    pub variant: BoardVariant,
    /// Which firmware of the release runs; `variant` is the board's.
    pub firmware_variant: Option<FirmwareVariant>,
    pub firmware: Option<ww_firmware_info::FirmwareSummaryOwned>,
    pub board: Option<ww_board_info::BoardSummaryOwned>,
    /// The STM32 96-bit UID, hex.
    pub uid: Option<String>,
    pub label: Option<String>,
    pub last_reset: Option<ww_firmware_info::ResetRecordOwned>,
}

/// `Ok(None)` for an item the firmware doesn't implement yet.
fn optional<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unimplemented() => Ok(None),
        Err(e) => Err(e),
    }
}

impl<'a> Device<'a> {
    /// Board variant from the hub PID (FW-22).
    pub async fn variant(&self) -> Result<BoardVariant> {
        read("Device::variant", self.c.device().read_variant()).await
    }

    /// Which firmware of the release runs (API-85), `None` from a build that is neither or older than the item.
    pub async fn firmware_variant(&self) -> Result<Option<FirmwareVariant>> {
        let variant = read(
            "Device::firmware_variant",
            self.c.device().read_firmware_variant(),
        );
        optional(variant.await)?
            .map(crate::variant::of_api)
            .transpose()
    }

    pub async fn firmware(&self) -> Result<ww_firmware_info::FirmwareSummaryOwned> {
        read(
            "FirmwareInfo::FIRMWARE",
            self.c.device().firmware().read_FIRMWARE(),
        )
        .await
    }

    pub async fn board(&self) -> Result<ww_board_info::BoardSummaryOwned> {
        read("BoardInfo::BOARD", self.c.device().board().read_BOARD()).await
    }

    /// Refuses a board whose nets [crate::nets] does not name: any revision but B, from [Self::board].
    pub async fn check_revision(&self) -> Result<()> {
        let board = self.board().await?;
        match board.revision.as_str().trim() {
            "B" => Ok(()),
            other => Err(Error::Incompatible(format!(
                "board revision {other:?} is not one this host knows (B)"
            ))),
        }
    }

    /// The device's clock now (`clock.now`), the time that stream events and observe updates are stamped with. Firmware
    /// answers its low 32 bits in µs, which start over every 71.6 min (FW-124).
    pub async fn now(&self) -> Result<Second> {
        call_plain("Clock::now", self.c.clock().now()).await
    }

    /// The device's clock for this host to follow: it gives the times of stream events in full width.
    pub async fn clock(&self) -> Result<DeviceClock> {
        let now = self.now().await?;
        DeviceClock::new(&now, Instant::now())
            .ok_or_else(|| Error::Link(format!("Clock::now: {now:?} is not a time")))
    }

    /// The chip UID as hex, also the USB serial number.
    pub async fn uid(&self) -> Result<String> {
        let ids = read("Uid::IDS", self.c.device().uid().read_IDS()).await?;
        Ok(ids.first().map(|id| hex(&id.value)).unwrap_or_default())
    }

    pub async fn label(&self) -> Result<String> {
        let name = read("UserInfo::name", self.c.device().label().read_name()).await?;
        Ok(name.into_inner())
    }

    /// Sets the user label, at most 32 bytes.
    pub async fn set_label(&self, label: &str) -> Result<()> {
        let label = MaxLen::new(label.to_string())
            .map_err(|_| Error::Link(format!("label is longer than 32 bytes: {label:?}")))?;
        write("UserInfo::name", self.c.device().label().write_name(label)).await
    }

    /// Free-form notes about the unit; `Ok(None)` when the firmware has no room for them (`UserInfo::CAPABILITIES`).
    pub async fn notes(&self) -> Result<Option<String>> {
        optional(
            read("UserInfo::notes", self.c.device().label().read_notes())
                .await
                .map(|n| n.into_inner()),
        )
    }

    /// Sets the notes, at most 256 bytes.
    pub async fn set_notes(&self, notes: &str) -> Result<()> {
        let notes = MaxLen::new(notes.to_string())
            .map_err(|_| Error::Link(format!("notes are longer than 256 bytes: {notes:?}")))?;
        write(
            "UserInfo::notes",
            self.c.device().label().write_notes(notes),
        )
        .await
    }

    pub async fn last_reset(&self) -> Result<ww_firmware_info::ResetRecordOwned> {
        call_plain(
            "LastReset::last_reset",
            self.c.device().last_reset().last_reset(),
        )
        .await
    }

    /// Boots since the boot counter was cleared.
    pub async fn boot_count(&self) -> Result<u32> {
        call_plain(
            "LastReset::boot_count",
            self.c.device().last_reset().boot_count(),
        )
        .await
        .map(|count| count.get())
    }

    /// Forgets the crash record and zeroes the boot counter, after the host saved them.
    pub async fn clear_last_reset(&self) -> Result<()> {
        call_plain("LastReset::clear", self.c.device().last_reset().clear()).await
    }

    /// `device.counters`, decoded with the firmware's ELF found by its build id (CLI-19): [crate::counters].
    #[cfg(feature = "elf")]
    pub async fn counters(
        &self,
        elf: Option<&std::path::Path>,
        force: bool,
    ) -> Result<crate::counters::CountersReport> {
        crate::counters::report(self.c.device(), elf, force).await
    }

    /// `device.log`'s stored defmt frames so far, decoded with the firmware's ELF found by its build id (CLI-19):
    /// [crate::log].
    #[cfg(feature = "elf")]
    pub async fn log_dump(
        &self,
        elf: Option<&std::path::Path>,
        force: bool,
    ) -> Result<crate::log::LogReport> {
        crate::log::dump(self.c.device(), elf, force).await
    }

    /// Like [Device::log_dump], then keeps streaming new lines to `on_line` until the link drops or the device
    /// closes the log. `on_warning` runs once first if the ELF couldn't be checked or doesn't match (`--force`).
    #[cfg(feature = "elf")]
    pub async fn log_follow(
        &self,
        elf: Option<&std::path::Path>,
        force: bool,
        on_line: impl FnMut(&str),
        on_warning: impl FnOnce(&str),
    ) -> Result<()> {
        crate::log::follow(self.c.device(), elf, force, on_line, on_warning).await
    }

    /// The boot page the board runs from (FW-104).
    pub async fn boot_page(&self) -> Result<portwright_api::BootPage> {
        read("Device::boot_page", self.c.device().read_boot_page()).await
    }

    /// Resets the dongle into `target`: `Updater` is the STM32 ROM bootloader (FW-12, API-58), `App` a plain restart.
    pub async fn reboot(&self, target: ww_dfu::BootTarget) -> Result<()> {
        match self.c.device().boot().reboot(target).call().await {
            Ok(()) => Ok(()),
            Err(CallError::Device(ww_dfu::Error::Unsupported)) => Err(Error::Unimplemented {
                item: "BootControl::reboot".into(),
            }),
            Err(CallError::Common(common)) => Err(Error::common("BootControl::reboot", common)),
            Err(CallError::Device(e)) => {
                Err(Error::Link(format!("BootControl::reboot refused: {e:?}")))
            }
            Err(CallError::Unimplemented { .. }) => Err(Error::Unimplemented {
                item: "BootControl::reboot".into(),
            }),
            Err(CallError::Client(e)) => Err(Error::client("BootControl::reboot", e)),
        }
    }

    /// Everything of the contract at once; parts the firmware doesn't implement yet are `None`.
    pub async fn summary(&self) -> Result<DeviceSummary> {
        Ok(DeviceSummary {
            variant: self.variant().await?,
            firmware_variant: self.firmware_variant().await?,
            firmware: optional(self.firmware().await)?,
            board: optional(self.board().await)?,
            uid: optional(self.uid().await)?,
            label: optional(self.label().await)?,
            last_reset: optional(self.last_reset().await)?,
        })
    }

    pub fn settings(&self) -> Settings<'a> {
        Settings::new(self.c)
    }

    /// The generated client of `device`, for the stdlib contract traits (counters, log, ...).
    pub fn raw(&self) -> generated::portwright_api_device::PortwrightApiDeviceClient<'a> {
        self.c.device()
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

level!(
    /// `device.settings`: kept in flash (API-19).
    Settings
);

impl Settings<'_> {
    pub async fn plug_vbus_at_boot(&self) -> Result<VbusMode> {
        read(
            "Settings::plug_vbus_at_boot",
            self.c.device().settings().read_plug_vbus_at_boot(),
        )
        .await
    }

    pub async fn set_plug_vbus_at_boot(&self, mode: VbusMode) -> Result<()> {
        let asks_delay = asks_trip_delay(&mode);
        let p = self.c.device().settings().write_plug_vbus_at_boot(mode);
        write::<PowerError>("Settings::plug_vbus_at_boot", p).await?;
        if asks_delay {
            trip_delay_taken("plug_vbus_at_boot", &self.plug_vbus_at_boot().await?)?;
        }
        Ok(())
    }

    pub async fn button_action(&self) -> Result<ButtonAction> {
        read(
            "Settings::button_action",
            self.c.device().settings().read_button_action(),
        )
        .await
    }

    pub async fn set_button_action(&self, action: ButtonAction) -> Result<()> {
        let p = self.c.device().settings().write_button_action(action);
        write_plain("Settings::button_action", p).await
    }

    pub async fn meter_window(&self) -> Result<Second> {
        read(
            "Settings::meter_window",
            self.c.device().settings().read_meter_window(),
        )
        .await
    }

    pub async fn set_meter_window(&self, window: Second) -> Result<()> {
        let p = self.c.device().settings().write_meter_window(window);
        write::<MeterError>("Settings::meter_window", p).await
    }

    pub async fn meter_deadband(&self) -> Result<MeterDeadband> {
        read(
            "Settings::meter_deadband",
            self.c.device().settings().read_meter_deadband(),
        )
        .await
    }

    pub async fn set_meter_deadband(&self, deadband: MeterDeadband) -> Result<()> {
        let p = self.c.device().settings().write_meter_deadband(deadband);
        write::<MeterError>("Settings::meter_deadband", p).await
    }

    pub async fn uart_plug(&self) -> Result<ww_uart::UartConfig> {
        read(
            "Settings::uart_plug",
            self.c.device().settings().read_uart_plug(),
        )
        .await
    }

    pub async fn set_uart_plug(&self, config: ww_uart::UartConfig) -> Result<()> {
        let p = self.c.device().settings().write_uart_plug(config);
        write_plain("Settings::uart_plug", p).await
    }

    /// The current to the device at which the hardware cuts plug VBUS (FW-76).
    pub async fn plug_vbus_cut_current(&self) -> Result<Ampere> {
        read(
            "Settings::plug_vbus_cut_current",
            self.c.device().settings().read_plug_vbus_cut_current(),
        )
        .await
    }

    pub async fn set_plug_vbus_cut_current(&self, current: Ampere) -> Result<()> {
        let device = self.c.device();
        let p = device.settings().write_plug_vbus_cut_current(current);
        write::<PowerError>("Settings::plug_vbus_cut_current", p).await
    }

    /// VIO after a start, 0 V: it stays off (FW-110).
    pub async fn vio_at_boot(&self) -> Result<Volt> {
        read(
            "Settings::vio_at_boot",
            self.c.device().settings().read_vio_at_boot(),
        )
        .await
    }

    /// Stores the level VIO comes to at every start, 0 V for off; VIO itself does not change now. The levels are those
    /// of [Vio::set_level].
    pub async fn set_vio_at_boot(&self, level: Volt) -> Result<()> {
        let p = self.c.device().settings().write_vio_at_boot(level);
        write::<VioError>("Settings::vio_at_boot", p).await
    }

    /// How far plug VBUS may be above the computer's before plug VBUS goes off or stays off (FW-112).
    pub async fn plug_vbus_reverse_margin(&self) -> Result<Volt> {
        read(
            "Settings::plug_vbus_reverse_margin",
            self.c.device().settings().read_plug_vbus_reverse_margin(),
        )
        .await
    }

    /// Sets [`Self::plug_vbus_reverse_margin`].
    pub async fn set_plug_vbus_reverse_margin(&self, margin: Volt) -> Result<()> {
        let device = self.c.device();
        let p = device.settings().write_plug_vbus_reverse_margin(margin);
        write::<PowerError>("Settings::plug_vbus_reverse_margin", p).await
    }

    /// Every setting and the label back to defaults; factory data stays.
    pub async fn reset(&self) -> Result<()> {
        call_plain("Settings::reset", self.c.device().settings().reset()).await
    }
}

// ---------------------------------------------------------------------------------------------------------------
// leds

level!(
    /// `leds`: the power and status LEDs as one `ww_indication::Indication`.
    Leds
);

impl<'a> Leds<'a> {
    pub async fn mode(&self) -> Result<ww_indication::Mode> {
        read("Indication::mode", self.c.leds().read_mode()).await
    }

    pub async fn set_mode(&self, mode: ww_indication::Mode) -> Result<()> {
        write_plain("Indication::mode", self.c.leds().write_mode(mode)).await
    }

    pub async fn brightness(&self) -> Result<ww_indication::Brightness> {
        read("Indication::brightness", self.c.leds().read_brightness()).await
    }

    pub async fn set_brightness(&self, brightness: ww_indication::Brightness) -> Result<()> {
        write_plain(
            "Indication::brightness",
            self.c.leds().write_brightness(brightness),
        )
        .await
    }

    /// Blinks the LEDs for `duration` so the dongle can be found on a bench.
    pub async fn identify(&self, duration: Second) -> Result<()> {
        call_plain("Indication::identify", self.c.leds().identify(duration)).await
    }

    /// [identify](Self::identify) for `secs` seconds, sent as whole milliseconds (the firmware has no float numbers).
    pub async fn identify_secs(&self, secs: f64) -> Result<()> {
        self.identify(crate::vbus::milliseconds(secs)).await
    }

    pub fn raw(&self) -> generated::ww_indication_indication::WwIndicationIndicationClient<'a> {
        self.c.leds()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// meter

level!(
    /// `meter`: the power meter on the receptacle VBUS, in SI units.
    Meter
);

impl Meter<'_> {
    /// One reading: VBUS_IN and current to the DUT, from the same ADC window; [crate::reading_power_w] for power.
    pub async fn reading(&self) -> Result<MeterReading> {
        read("PowerMeter::reading", self.c.meter().read_reading()).await
    }

    pub async fn temperature(&self) -> Result<DieTemperature> {
        read("PowerMeter::temperature", self.c.meter().read_temperature()).await
    }

    pub async fn totals(&self) -> Result<MeterTotals> {
        read("PowerMeter::totals", self.c.meter().read_totals()).await
    }

    // --8<-- [start:reset_totals]
    pub async fn reset_totals(&self) -> Result<()> {
        call_plain("PowerMeter::reset_totals", self.c.meter().reset_totals()).await
    }
    // --8<-- [end:reset_totals]

    /// Starts a measurement (CLI-34): zeroes the totals and observes the meter. A mock's clock moves only as the
    /// observer's readings are taken ([Measuring::wait_device_time]). [Measuring::finish] reads what the span cost.
    pub async fn begin_measurement(&self, tick: Duration) -> Result<Measuring> {
        self.reset_totals().await?;
        let observer = self
            .observe(
                PowerMeterObserve::default()
                    .reading(periodic(tick))
                    .totals(periodic(tick)),
            )
            .await?;
        Ok(Measuring {
            observer,
            ended: None,
        })
    }

    /// Measures `span` of device time: [begin_measurement](Self::begin_measurement), waits until the meter's clock has
    /// run `span` (checked every `tick`), then [Measuring::finish]. The measured time is a whole number of ticks long
    /// at least `span`; the result carries it.
    pub async fn measure_for(&self, span: Duration, tick: Duration) -> Result<Measurement> {
        let mut measuring = self.begin_measurement(tick).await?;
        measuring.wait_device_time(self, span).await?;
        measuring.finish(self).await
    }

    pub async fn window(&self) -> Result<Second> {
        read("PowerMeter::window", self.c.meter().read_window()).await
    }

    pub async fn set_window(&self, window: Second) -> Result<()> {
        write::<MeterError>("PowerMeter::window", self.c.meter().write_window(window)).await
    }

    pub async fn deadband(&self) -> Result<MeterDeadband> {
        read("PowerMeter::deadband", self.c.meter().read_deadband()).await
    }

    pub async fn set_deadband(&self, deadband: MeterDeadband) -> Result<()> {
        write::<MeterError>(
            "PowerMeter::deadband",
            self.c.meter().write_deadband(deadband),
        )
        .await
    }

    pub async fn calibration(&self) -> Result<MeterCalibration> {
        read("PowerMeter::calibration", self.c.meter().read_calibration()).await
    }

    /// Stores the board's calibration (FW-9). A board that has one refuses unless `replace` is set. The constants
    /// correct nominal readings: [crate::meter_calibration] computes them.
    pub async fn store_calibration(
        &self,
        calibration: MeterCalibration,
        replace: bool,
    ) -> Result<()> {
        call::<_, MeterError>(
            "PowerMeter::store_calibration",
            self.c.meter().store_calibration(calibration, replace),
        )
        .await
    }

    /// VBUS at the plug, behind the switch (firmware with wire w4.5).
    pub async fn vbus_plug(&self) -> Result<Volt> {
        read("PowerMeter::vbus_plug", self.c.meter().read_vbus_plug()).await
    }

    /// Observes `reading`, `temperature` and `totals` as `cfg` asks.
    pub async fn observe(&self, cfg: PowerMeterObserve) -> Result<Observer<PowerMeterUpdate>> {
        subscribe(self.c, "PowerMeter", self.c.meter().observe(cfg)).await
    }

    /// Observes every `reading` sample (one per ADC sequence, ~1.4 kHz, API-39) in batches at most `max_age` old,
    /// with the budget they need: the device's default level budget (2 kB/s) carries about a third of them. A firmware
    /// built without the feature `meter-samples` takes no samples and says so when connecting: [Error::Unimplemented],
    /// with nothing sent.
    pub async fn observe_samples(&self, max_age: Duration) -> Result<Observer<PowerMeterUpdate>> {
        self.observe_samples_every(Duration::ZERO, max_age).await
    }

    /// Observes one `reading` sample per `every` (API-71), each the mean of the ADC sequences since the one
    /// before, in batches at most `max_age` old: every reading arrives, however short `every` is. `every` zero is
    /// [Self::observe_samples]. A firmware before `portwright_api` 0.12 sends the first sequence of each `every`
    /// instead of the mean. Without the feature `meter-samples`: [Error::Unimplemented], as there.
    pub async fn observe_samples_every(
        &self,
        every: Duration,
        max_age: Duration,
    ) -> Result<Observer<PowerMeterUpdate>> {
        let cfg = PowerMeterObserve::default().reading(samples_every(every, max_age));
        let p = self.c.meter().observe(cfg).budget(METER_SAMPLES_BUDGET);
        let observer = subscribe(self.c, METER_SAMPLES_ITEM, p).await?;
        samples_granted(observer.granted().as_ref())?;
        Ok(observer)
    }
}

const METER_SAMPLES_ITEM: &str = "PowerMeter::reading samples (firmware feature meter-samples)";

/// Whether the device took the `Samples` mode: firmware built before it said so in its image facts refuses it entry
/// by entry, and an observer of a refused property would wait for samples that never come.
fn samples_granted(granted: Option<&Granted<PowerMeterObserve>>) -> Result<()> {
    if granted.is_some_and(|g| !g.refused.is_empty()) {
        return Err(Error::Unimplemented {
            item: METER_SAMPLES_ITEM.into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod samples_tests {
    use super::*;
    use wire_weaver::shrink_wrap::UNib32;
    use wire_weaver_client::observe::{ObserveRefusal, ObserveRefused};

    fn granted(refused: Vec<ObserveRefused>) -> Granted<PowerMeterObserve> {
        Granted {
            modes: PowerMeterObserve::default(),
            budget: 0,
            refused,
        }
    }

    /// A firmware without `meter-samples` refuses the mode: `Unimplemented`, never an observer that waits forever.
    #[test]
    fn refused_samples_are_unimplemented() {
        let refused = granted(vec![ObserveRefused {
            index: ww_si::Index::new(UNib32(0)),
            reason: ObserveRefusal::ModeNotSupported,
        }]);
        assert!(matches!(
            samples_granted(Some(&refused)),
            Err(Error::Unimplemented { .. })
        ));
        assert!(samples_granted(Some(&granted(vec![]))).is_ok());
    }
}

#[cfg(test)]
mod cycle_tests {
    use super::*;

    #[test]
    fn wire_revision_gates_an_added_argument() {
        assert!(wire_has(Some((2, 2)), TIMED_POWER_WIRE));
        assert!(wire_has(Some((2, 3)), TIMED_POWER_WIRE));
        assert!(!wire_has(Some((2, 1)), TIMED_POWER_WIRE));
        assert!(wire_has(Some((3, 0)), TIMED_POWER_WIRE));
        assert!(!wire_has(Some((1, 9)), TIMED_POWER_WIRE));
        assert!(!wire_has(None, TIMED_POWER_WIRE));
    }

    #[test]
    fn cycle_timeout_adds_after_and_off() {
        let ms = |v: i32| Second::new(ww_si::Prefix::Milli, v);
        assert_eq!(
            cycle_timeout(&ms(500), Some(&ms(250))),
            Duration::from_millis(750) + CALL_TIMEOUT
        );
        assert_eq!(cycle_timeout(&ms(-1), None), CALL_TIMEOUT);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// plug, header

/// The wire revision that times plug VBUS from the dongle's timer (`portwright_api` 0.9.0, FW-32).
const TIMED_POWER_WIRE: (u32, u32) = (2, 2);

/// The timeout of a call answered when a cycle ends: `after` plus `off` plus the usual one. A time out of the
/// device's range adds nothing: the device refuses it at once.
fn cycle_timeout(off: &Second, after: Option<&Second>) -> Duration {
    let secs = |s: &Second| Duration::try_from_secs_f64(s.to_f64()).unwrap_or_default();
    secs(off) + after.map_or(Duration::ZERO, secs) + CALL_TIMEOUT
}

/// Whether a device on wire `device` (line, revision) has what wire `wire` added: the same line, the same revision
/// or a later one, or a later line. A device that doesn't say is older than any revision.
fn wire_has(device: Option<(u32, u32)>, wire: (u32, u32)) -> bool {
    // a later line starts from everything the earlier one had
    device.is_some_and(|v| v.0 > wire.0 || (v.0 == wire.0 && v.1 >= wire.1))
}

level!(
    /// `plug`: the DUT side, VBUS switch U601, data switch U701, orientation, CC.
    Plug
);

impl Plug<'_> {
    /// VBUS switch state with the trip reason.
    pub async fn vbus(&self) -> Result<VbusState> {
        read("Plug::vbus", self.c.plug().read_vbus()).await
    }

    pub async fn vbus_mode(&self) -> Result<VbusMode> {
        read("Plug::vbus_mode", self.c.plug().read_vbus_mode()).await
    }

    /// How the firmware drives VBUS; the firmware keeps the limits. A firmware before the trip delay (FW-114) takes
    /// a mode that has one without it: [Error::Unimplemented], with the mode set and its limit judged at once.
    pub async fn set_vbus_mode(&self, mode: VbusMode) -> Result<()> {
        let asks_delay = asks_trip_delay(&mode);
        write::<PowerError>("Plug::vbus_mode", self.c.plug().write_vbus_mode(mode)).await?;
        if asks_delay {
            trip_delay_taken("plug.vbus_mode", &self.vbus_mode().await?)?;
        }
        Ok(())
    }

    /// The time left until the plug goes off by itself, `None` for never (`plug.vbus_off_after`, API-89).
    pub async fn vbus_off_after(&self) -> Result<Option<Duration>> {
        let left = read("Plug::vbus_off_after", self.c.plug().read_vbus_off_after()).await?;
        Ok(left.map(|left| Duration::from_millis(left.value.into())))
    }

    /// Sets or renews the time after which the dongle ends the PD source and turns plug VBUS off by itself, 1 s to
    /// 24 h; `None` ends it. The dongle counts, so this also works when the program is gone by then. A write of
    /// `ForceOff` and a restart end it. The state after it ran out is [VbusState::TimeUp].
    pub async fn set_vbus_off_after(&self, after: Option<Duration>) -> Result<()> {
        // a time over 32 bits is over the range too: the dongle refuses it with the range
        let after = after
            .map(|after| ww_si::Millis::new(u32::try_from(after.as_millis()).unwrap_or(u32::MAX)));
        write::<PowerError>(
            "Plug::vbus_off_after",
            self.c.plug().write_vbus_off_after(after),
        )
        .await
    }

    /// VBUS off for `off`, then back to the mode; with `release_sbu` SBU goes Hi-Z first. With `after` the off
    /// edge comes that long after the call, both edges from the dongle's timer (FW-32); a firmware before wire
    /// `w2.2` would ignore `after`, so it is refused here. Answered when VBUS is back, so the timeout is `after`
    /// plus `off` plus the usual one.
    pub async fn vbus_cycle(
        &self,
        off: Second,
        release_sbu: bool,
        after: Option<Second>,
    ) -> Result<VbusState> {
        if after.is_some() {
            self.require_wire(TIMED_POWER_WIRE, "Plug::vbus_cycle with after")?;
        }
        let timeout = cycle_timeout(&off, after.as_ref());
        let p = self
            .c
            .plug()
            .vbus_cycle(off, release_sbu, after)
            .with_timeout(timeout);
        call::<_, PowerError>("Plug::vbus_cycle", p).await
    }

    /// A VBUS dropout of `off`, 10 us to 1 s, `after` from the call, both edges from the dongle's timer (FW-32).
    /// Answered when VBUS is back, with how long the enable pin was low and how late the off edge came, as the
    /// timer counted them. The DUT sees a longer dropout: the switch's turn-on delay comes on top.
    pub async fn vbus_pulse(&self, off: Second, after: Option<Second>) -> Result<VbusPulse> {
        let timeout = cycle_timeout(&off, after.as_ref());
        let p = self.c.plug().vbus_pulse(off, after).with_timeout(timeout);
        call::<_, PowerError>("Plug::vbus_pulse", p).await
    }

    /// Refuses `what` on a firmware whose wire revision is before `wire`: an argument added there would be
    /// skipped by it, not refused.
    fn require_wire(&self, wire: (u32, u32), what: &str) -> Result<()> {
        let device = self
            .c
            .cmd
            .device_api_info()
            .user_api_wire
            .map(|w| (w.line.0, w.revision.0));
        if wire_has(device, wire) {
            return Ok(());
        }
        Err(Error::Unimplemented {
            item: format!("{what} (needs firmware with wire w{}.{})", wire.0, wire.1),
        })
    }

    pub async fn data(&self) -> Result<DataPath> {
        read("Plug::data", self.c.plug().read_data()).await
    }

    /// Data cut for `off`, then connected; with `with_vbus` plug VBUS off for the same time too (CLI-26). Answered
    /// when data is back, with the VBUS state then, so the timeout is `off` plus the usual one. [`crate::Dongle::usb_cycle`]
    /// also waits until the host lists the device again.
    pub async fn usb_cycle(&self, off: Second, with_vbus: bool) -> Result<VbusState> {
        let timeout = cycle_timeout(&off, None);
        let p = self
            .c
            .plug()
            .usb_cycle(off, with_vbus)
            .with_timeout(timeout);
        call::<_, PowerError>("Plug::usb_cycle", p).await
    }

    pub async fn set_data(&self, data: DataPath) -> Result<()> {
        write_plain("Plug::data", self.c.plug().write_data(data)).await
    }

    pub async fn orientation(&self) -> Result<Orientation> {
        read("Plug::orientation", self.c.plug().read_orientation()).await
    }

    pub async fn set_orientation(&self, orientation: Orientation) -> Result<()> {
        write_plain(
            "Plug::orientation",
            self.c.plug().write_orientation(orientation),
        )
        .await
    }

    pub async fn cc(&self) -> Result<CcState> {
        read("Plug::cc", self.c.plug().read_cc()).await
    }

    pub async fn observe(&self, cfg: PlugObserve) -> Result<Observer<PlugUpdate>> {
        subscribe(self.c, "Plug", self.c.plug().observe(cfg)).await
    }

    /// The PD source's setting (`plug.pd.source`, API-30).
    pub async fn pd_source(&self) -> Result<portwright_api::PdSource> {
        read("PlugPd::source", self.c.plug().pd().read_source()).await
    }

    /// Starts, changes or stops the PD source; build one with [`crate::pd::source`]. While it runs the firmware
    /// refuses `vbus_mode` and `vbus_cycle`.
    pub async fn set_pd_source(&self, source: portwright_api::PdSource) -> Result<()> {
        write::<PdSourceError>("PlugPd::source", self.c.plug().pd().write_source(source)).await
    }

    /// Where the PD source stands: attach, contract, a sink without PD.
    pub async fn pd_state(&self) -> Result<portwright_api::PdState> {
        read("PlugPd::state", self.c.plug().pd().read_state()).await
    }

    /// What the charger on the plug offers (`plug.pd.caps`, API-24). The dongle shows a sink there, waits up to `wait` (1
    /// to 60 s) for the charger's VBUS, asks for 5 V at 100 mA, and lets go again. Refused while plug VBUS is on or
    /// something else has the plug. Until the charger's VBUS is gone, the dongle refuses to switch plug VBUS on.
    pub async fn pd_caps(&self, wait: Duration) -> Result<crate::pd::Charger> {
        // 32 bits: the firmware reads no 64-bit number
        let wait_ms = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
        let timeout = wait
            + Duration::from_micros(session::RUN_US)
            + Duration::from_micros(session::LEAVE_US)
            + CALL_TIMEOUT;
        let p = self.c.plug().pd().caps(Second::new(Prefix::Milli, wait_ms));
        let caps = call::<_, PdCapsError>("PlugPd::caps", p.with_timeout(timeout)).await?;
        Ok(caps.into())
    }
}

/// Timeout of a call on top of the time it takes on purpose (`vbus_cycle`).
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

level!(
    /// `header`: J701's VBUS_SW switch and the relay.
    Header
);

impl Header<'_> {
    pub async fn vbus_sw(&self) -> Result<VbusState> {
        read("Header::vbus_sw", self.c.header().read_vbus_sw()).await
    }

    pub async fn vbus_sw_mode(&self) -> Result<VbusMode> {
        read("Header::vbus_sw_mode", self.c.header().read_vbus_sw_mode()).await
    }

    pub async fn set_vbus_sw_mode(&self, mode: VbusMode) -> Result<()> {
        write::<PowerError>(
            "Header::vbus_sw_mode",
            self.c.header().write_vbus_sw_mode(mode),
        )
        .await
    }

    /// What has H1 / H2: `uart[1]` (the default), `i2c[1]`, the GPIO bank `gpio[1]` or an SWD session.
    pub async fn io_function(&self) -> Result<HeaderFunction> {
        read("Header::io_function", self.c.header().read_io_function()).await
    }

    /// Ends `i2c[1]`, an SWD session on the header or the GPIO bank's hold and gives H1 / H2 back to `uart[1]`.
    pub async fn release_io(&self) -> Result<()> {
        call_plain("Header::release_io", self.c.header().release_io()).await
    }

    /// Relay U101 closed.
    pub async fn relay(&self) -> Result<bool> {
        read("Header::relay", self.c.header().read_relay()).await
    }

    pub async fn set_relay(&self, closed: bool) -> Result<()> {
        write_plain("Header::relay", self.c.header().write_relay(closed)).await
    }

    pub async fn observe(&self, cfg: HeaderObserve) -> Result<Observer<HeaderUpdate>> {
        subscribe(self.c, "Header", self.c.header().observe(cfg)).await
    }
}

// ---------------------------------------------------------------------------------------------------------------
// sbu

level!(
    /// `sbu`: who owns the plug SBU lines, V_SBU, pull-ups, release.
    Sbu
);

/// What `pw sbu status` shows: who owns the plug SBU lines, V_SBU, the pull-ups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SbuStatus {
    pub function: SbuFunction,
    pub level: Volt,
    pub pullups: bool,
}

impl Sbu<'_> {
    pub async fn status(&self) -> Result<SbuStatus> {
        Ok(SbuStatus {
            function: self.function().await?,
            level: self.level().await?,
            pullups: self.pullups().await?,
        })
    }

    pub async fn function(&self) -> Result<SbuFunction> {
        read("Sbu::function", self.c.sbu().read_function()).await
    }

    /// Everything on SBU to Hi-Z; ends a CMSIS-DAP session and either UART owner.
    pub async fn release(&self) -> Result<()> {
        call_plain("Sbu::release", self.c.sbu().release()).await
    }

    pub async fn level(&self) -> Result<Volt> {
        read("Sbu::level", self.c.sbu().read_level()).await
    }

    pub async fn pullups(&self) -> Result<bool> {
        read("Sbu::pullups", self.c.sbu().read_pullups()).await
    }

    pub async fn set_pullups(&self, enabled: bool) -> Result<()> {
        write_plain("Sbu::pullups", self.c.sbu().write_pullups(enabled)).await
    }

    /// Plus only: plug SBU to hub port 4.
    pub async fn route_usb(&self, enabled: bool) -> Result<()> {
        call_plain("Sbu::route_usb", self.c.sbu().route_usb(enabled)).await
    }

    pub async fn observe(&self, cfg: SbuObserve) -> Result<Observer<SbuUpdate>> {
        subscribe(self.c, "Sbu", self.c.sbu().observe(cfg)).await
    }
}

// ---------------------------------------------------------------------------------------------------------------
// vio

level!(
    /// `vio`: the signal level of the plug SBU lines and the header lines H1..H3 (FW-81).
    Vio
);

/// How long [Vio::settled] waits for VIO. The firmware is done or gives up in about 0.25 s
/// (`portwright_board::vio::sequence`).
const VIO_SETTLE: Duration = Duration::from_millis(500);
const VIO_POLL: Duration = Duration::from_millis(10);
/// How long [Vio::detect] waits: VIO changes twice at most, 0.25 s each, and both lines are read in between.
const VIO_DETECT: Duration = Duration::from_secs(3);
/// How often [Vio::below_vio] looks: the dongle measures as often while the target is below VIO.
const TARGET_POLL: Duration = Duration::from_millis(500);

/// What `pw vio status` shows: the level VIO is at, the range this board takes, and the last measurement of the target.
#[derive(Clone, Debug, PartialEq)]
pub struct VioStatus {
    pub level: Volt,
    pub range: VioRange,
    /// `None` when nothing was measured, or the firmware does not measure it.
    pub target: Option<TargetLevel>,
}

impl Vio<'_> {
    pub async fn status(&self) -> Result<VioStatus> {
        Ok(VioStatus {
            level: self.level().await?,
            range: self.range().await?,
            target: self
                .target()
                .await?
                .filter(|t| t.state != TargetState::NotMeasured),
        })
    }

    /// The level VIO is at, 0 V while it is off. `Busy` while it changes; after a fault, `NoPower` or, for the I/O
    /// expander, `Refused` until the next [Vio::set_level].
    pub async fn level(&self) -> Result<Volt> {
        read("Vio::level", self.c.vio().read_level()).await
    }

    /// Sets VIO and waits until it is there; 0 V switches it off. It applies to every function on SBU and to H1..H3.
    /// `VioError::Range` outside [Vio::range], `VioError::Fixed` from a firmware that does not set VIO, and the errors of
    /// [Vio::level] when VIO does not get to the level: it is off then.
    pub async fn set_level(&self, level: Volt) -> Result<()> {
        write::<VioError>("Vio::level", self.c.vio().write_level(level)).await?;
        self.settled().await.map(|_| ())
    }

    /// [Vio::level] once VIO is on or off, also right after a start with the setting `vio_at_boot`.
    pub async fn settled(&self) -> Result<Volt> {
        let deadline = tokio::time::Instant::now() + VIO_SETTLE;
        loop {
            match self.level().await {
                Err(e)
                    if e.device_kind() == Some(DeviceErrorKind::Busy)
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(VIO_POLL).await;
                }
                read => return read,
            }
        }
    }

    /// [Vio::set_level] in volts, rounded to mV.
    pub async fn set_volts(&self, volts: f64) -> Result<()> {
        self.set_level(crate::vbus::millivolts(volts)).await
    }

    /// The lowest and highest level this board takes.
    pub async fn range(&self) -> Result<VioRange> {
        read("Vio::range", self.c.vio().read_range()).await
    }

    /// Measures the level the target holds the plug's SBU lines at, and sets VIO to it when it is
    /// [`portwright_api::TargetState::Found`]; else VIO stays where it was (FW-109). `InUse` while a function has the
    /// lines. The measurement itself runs at VIO 3.3 V.
    pub async fn detect(&self) -> Result<TargetLevel> {
        let p = self.c.vio().detect().with_timeout(VIO_DETECT);
        call::<_, VioError>("Vio::detect", p).await
    }

    /// The last measurement of the target's level, by [Vio::detect] or by the plug UART before it drives. `None` from
    /// a firmware that does not measure it.
    pub async fn target(&self) -> Result<Option<TargetLevel>> {
        optional(read("Vio::target", self.c.vio().read_target()).await)
    }

    /// Waits until the target is found below VIO, which keeps the plug UART from driving. It does not end with a
    /// firmware that does not measure the level.
    pub async fn below_vio(&self) -> Result<TargetLevel> {
        loop {
            match self.target().await? {
                Some(target) if target.state == TargetState::BelowVio => return Ok(target),
                Some(_) => tokio::time::sleep(TARGET_POLL).await,
                None => std::future::pending().await,
            }
        }
    }

    pub async fn observe(&self, cfg: VioObserve) -> Result<Observer<VioUpdate>> {
        subscribe(self.c, "Vio", self.c.vio().observe(cfg)).await
    }
}

// ---------------------------------------------------------------------------------------------------------------
// inputs, hub, swd

level!(
    /// `inputs`: the button and the slide switch.
    Inputs
);

impl<'a> Inputs<'a> {
    pub async fn button(&self) -> Result<ButtonState> {
        read("Inputs::button", self.c.inputs().read_button()).await
    }

    pub async fn switch(&self) -> Result<SwitchPosition> {
        read("Inputs::switch", self.c.inputs().read_switch()).await
    }

    pub async fn button_action(&self) -> Result<ButtonAction> {
        read(
            "Inputs::button_action",
            self.c.inputs().read_button_action(),
        )
        .await
    }

    pub async fn set_button_action(&self, action: ButtonAction) -> Result<()> {
        write_plain(
            "Inputs::button_action",
            self.c.inputs().write_button_action(action),
        )
        .await
    }

    pub async fn observe(&self, cfg: InputsObserve) -> Result<Observer<InputsUpdate>> {
        subscribe(self.c, "Inputs", self.c.inputs().observe(cfg)).await
    }

    /// The exact edges of the button and the slide switch, from now on.
    pub async fn events(&self) -> Result<Stream<portwright_api::InputEvent>> {
        let stream = self
            .c
            .inputs()
            .events()
            .call()
            .await
            .map_err(|e| Error::client("Inputs::events", e))?;
        Ok(crate::paced::Paced::new(stream, self.c))
    }

    /// The generated client of the level.
    pub fn raw(&self) -> generated::portwright_api_inputs::PortwrightApiInputsClient<'a> {
        self.c.inputs()
    }
}

level!(
    /// `hub`: the USB hub U301.
    Hub
);

impl Hub<'_> {
    pub async fn state(&self) -> Result<HubState> {
        read("Hub::state", self.c.hub().read_state()).await
    }

    /// Reset, configure and attach the hub; our own USB link drops for ~2 s after the answer.
    pub async fn recover(&self) -> Result<()> {
        call_plain("Hub::recover", self.c.hub().recover()).await
    }

    pub async fn observe(&self, cfg: HubObserve) -> Result<Observer<HubUpdate>> {
        subscribe(self.c, "Hub", self.c.hub().observe(cfg)).await
    }
}

level!(
    /// `swd`: SWD-host settings and the CMSIS-DAP session.
    Swd
);

impl Swd<'_> {
    pub async fn mode(&self) -> Result<SwdMode> {
        read("Swd::mode", self.c.swd().read_mode()).await
    }

    pub async fn set_mode(&self, mode: SwdMode) -> Result<()> {
        write_plain("Swd::mode", self.c.swd().write_mode(mode)).await
    }

    /// Whether the lines have their supply: `NoPower` with `Cause::Vio` while VIO is off. A debugger only sees that
    /// its connect failed.
    pub async fn check_supply(&self) -> Result<()> {
        let vio = Vio { c: self.c };
        if vio.level().await?.to_f64() == 0.0 {
            return Err(crate::Error::vio_off("Swd::session"));
        }
        Ok(())
    }

    /// Where the next session starts: the plug's SBU lines or the header (FW-116). Kept over a restart.
    pub async fn port(&self) -> Result<SwdPort> {
        read("Swd::port", self.c.swd().read_port()).await
    }

    /// Sets [`Self::port`]. `InUse` while a session runs on the other port.
    pub async fn set_port(&self, port: SwdPort) -> Result<()> {
        write_plain("Swd::port", self.c.swd().write_port(port)).await
    }

    /// Ends a session on [`Self::port`] and lets go of its lines. On the plug every function on the SBU lines ends
    /// (`sbu.release`); on the header `uart[1]` gets H1 / H2 back, and another function there goes on.
    pub async fn release(&self) -> Result<()> {
        if self.port().await? != SwdPort::Header {
            return Sbu { c: self.c }.release().await;
        }
        let header = Header { c: self.c };
        if header.io_function().await? == HeaderFunction::Swd {
            header.release_io().await?;
        }
        Ok(())
    }

    pub async fn session(&self) -> Result<SwdSession> {
        read("Swd::session", self.c.swd().read_session()).await
    }

    pub async fn observe(&self, cfg: SwdObserve) -> Result<Observer<SwdUpdate>> {
        subscribe(self.c, "Swd", self.c.swd().observe(cfg)).await
    }
}

// ---------------------------------------------------------------------------------------------------------------
// uart[], i2c[], gpio[], adc

/// Which side of the dongle an IO level is on: the index of `uart[]`, `i2c[]` and `gpio[]`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Side {
    /// The plug SBU lines (index 0).
    Plug,
    /// The header's H0..H3 (index 1).
    Header,
}

impl Side {
    pub fn index(self) -> u32 {
        match self {
            Side::Plug => 0,
            Side::Header => 1,
        }
    }
}

/// `uart[side]`: `ww_uart::Uart`.
#[derive(Copy, Clone)]
pub struct Uart<'a> {
    c: &'a PortwrightClient,
    side: Side,
}

impl<'a> Uart<'a> {
    pub async fn capabilities(&self) -> Result<ww_uart::CapabilitiesOwned> {
        call_plain("Uart::capabilities", self.raw().capabilities()).await
    }

    /// Sets the line up, answers what was set: the baud rate the divider settled on, the idle time, the IO level.
    pub async fn configure(&self, config: ww_uart::UartConfig) -> Result<ww_uart::UartConfig> {
        call_plain("Uart::configure", self.raw().configure(config)).await
    }

    /// The line a console asks for: `settings.uart_plug` for the plug (115200 8N1 with the back-feed guard on a
    /// firmware without settings), 115200 8N1 for the header; in line mode, with `baud` and `framing` over it.
    pub async fn line(
        &self,
        baud: Option<u32>,
        framing: Option<crate::console::line::Framing>,
    ) -> Result<ww_uart::UartConfig> {
        let plug = self.side == Side::Plug;
        let mut config = crate::console::line::default_line(plug);
        if plug && let Some(saved) = optional(Settings::new(self.c).uart_plug().await)? {
            config = saved;
        }
        config.mode = ww_uart::Mode::Asynchronous;
        if let Some(baud) = baud {
            config.baud_rate = ww_si::Baud::new(ww_si::Prefix::Unit, baud);
        }
        if let Some(framing) = framing {
            framing.apply(&mut config);
        }
        if !plug {
            config.prevent_back_feed = false;
        }
        Ok(config)
    }

    /// Sets the line up as [Uart::configure] does and opens its streams: what arrives on RX, what to send on TX.
    /// The plug UART answers `InUse` while another function has SBU or its monitor runs.
    pub async fn open(
        &self,
        config: ww_uart::UartConfig,
    ) -> Result<(ww_uart::UartConfig, UartPort)> {
        let set = self.configure(config).await?;
        let rx = self
            .raw()
            .rx()
            .call()
            .await
            .map_err(|e| Error::client("Uart::rx", e))?;
        let tx = self
            .raw()
            .tx()
            .await
            .map_err(|e| Error::client("Uart::tx", e))?;
        let rx = crate::paced::Paced::new(rx, self.c);
        Ok((set, UartPort { rx, tx }))
    }

    /// Holds TX low for `duration` (rounded up to ms, at most 5 s), after what was sent before it.
    pub async fn send_break(&self, duration: Second) -> Result<()> {
        call_plain("Uart::send_break", self.raw().send_break(duration)).await
    }

    /// Bytes accepted on TX and not on the line yet.
    pub async fn tx_pending(&self) -> Result<u32> {
        let pending = call_plain("Uart::tx_pending", self.raw().tx_pending()).await?;
        Ok(pending.value)
    }

    /// Drives `pin` in `Test` mode.
    pub async fn set_pin_level(&self, pin: ww_uart::Pin, high: bool) -> Result<()> {
        call_plain("Uart::set_pin_level", self.raw().set_pin_level(pin, high)).await
    }

    /// Listens on both lines without driving either (the plug UART: SBU1 and SBU2), answers what was set and the
    /// stream of chunks tagged by line. `InUse` while a port runs.
    pub async fn monitor(
        &self,
        config: ww_uart::MonitorConfig,
    ) -> Result<(ww_uart::MonitorConfig, MonitorStream)> {
        let (set, stream) = self
            .raw()
            .monitor(config)
            .call()
            .await
            .map_err(|e| Error::client("Uart::monitor", e))?;
        Ok((set, crate::paced::Paced::new(stream, self.c)))
    }

    /// The generated client of this UART: configure, tx sink, rx and monitor streams, break.
    pub fn raw(&self) -> generated::ww_uart_uart::WwUartUartClient<'a> {
        self.c.uart(self.side.index())
    }
}

/// An open UART: its receive stream and its send sink.
pub struct UartPort {
    pub rx: Stream<ww_uart::RxChunkOwned>,
    pub tx: wire_weaver_client::Sink<wire_weaver::shrink_wrap::tail_bytes::TailBytesOwned>,
}

/// The monitor's stream: chunks tagged by the line they came on.
pub type MonitorStream = Stream<ww_uart::MonitorChunkOwned>;

/// `i2c[side]`: `ww_i2c::I2c`.
#[derive(Copy, Clone)]
pub struct I2c<'a> {
    c: &'a PortwrightClient,
    side: Side,
}

impl<'a> I2c<'a> {
    pub async fn capabilities(&self) -> Result<ww_i2c::I2cCapabilitiesOwned> {
        call_plain("I2c::i2c_capabilities", self.raw().i2c_capabilities()).await
    }

    pub async fn configure(&self, config: ww_i2c::I2cConfig) -> Result<ww_i2c::I2cConfig> {
        call::<_, ww_i2c::I2cError>("I2c::i2c_configure", self.raw().i2c_configure(config)).await
    }

    /// Master at `hz` with the firmware's default clock stretching: takes the bus's pins (the SBU for the plug, H1 /
    /// H2 for the header). Answers the speed set.
    pub async fn master(&self, hz: u32) -> Result<ww_si::Hertz> {
        let cfg = self
            .configure(ww_i2c::I2cConfig {
                mode: ww_i2c::I2cMode::Master {
                    speed: ww_si::Hertz::base(hz),
                    monitor: false,
                    stretch_timeout: None,
                },
                io_level: None,
            })
            .await?;
        Ok(match cfg.mode {
            ww_i2c::I2cMode::Master { speed, .. } => speed,
            _ => ww_si::Hertz::base(hz),
        })
    }

    /// Ends the master and gives the pins back.
    pub async fn disable(&self) -> Result<()> {
        self.configure(ww_i2c::I2cConfig {
            mode: ww_i2c::I2cMode::Disabled,
            io_level: None,
        })
        .await
        .map(|_| ())
    }

    /// Runs `transfer` (a call of this bus, made but not awaited yet) with the bus a master at `hz`, and gives the
    /// pins back whatever it answers.
    pub async fn as_master<T>(
        &self,
        hz: u32,
        transfer: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.master(hz).await?;
        let result = transfer.await;
        let freed = self.disable().await;
        let value = result?;
        freed?;
        Ok(value)
    }

    /// Writes `data` to `addr` (at least one byte: the firmware has no zero-length write).
    pub async fn write(&self, addr: ww_i2c::I2cAddress, data: &[u8]) -> Result<()> {
        let data = MaxLen::new(data.to_vec())
            .map_err(|_| Error::Link(format!("i2c write of {} bytes is too long", data.len())))?;
        call::<_, ww_i2c::I2cError>("I2c::i2c_write", self.raw().i2c_write(addr, data, None))
            .await
            .map(|_| ())
    }

    /// Addresses that acknowledged.
    pub async fn scan(&self) -> Result<Vec<ww_i2c::I2cAddress>> {
        let found = call::<_, ww_i2c::I2cError>("I2c::i2c_scan", self.raw().i2c_scan()).await?;
        Ok(found.into_inner())
    }

    /// `len` bytes from `addr`; with `write` not empty, written first and followed by a repeated start (a register
    /// read).
    pub async fn read(&self, addr: ww_i2c::I2cAddress, write: &[u8], len: u16) -> Result<Vec<u8>> {
        if write.len() > usize::from(ww_i2c::MAX_WRITE_READ_LEN.get()) {
            return Err(Error::Link(format!(
                "i2c write of {} bytes before a read, at most {}",
                write.len(),
                ww_i2c::MAX_WRITE_READ_LEN.get()
            )));
        }
        let kind = if write.is_empty() {
            ww_i2c::I2cReadKindOwned::Plain
        } else {
            ww_i2c::I2cReadKindOwned::RepeatedStart {
                write: MaxLen::new(write.to_vec())
                    .expect("at most MAX_WRITE_READ_LEN bytes, checked above"),
            }
        };
        let read = call::<_, ww_i2c::I2cError>(
            "I2c::i2c_read",
            self.raw()
                .i2c_read(addr, kind, ww_si::Bytes::new(len), None),
        )
        .await?;
        Ok(read.data.into_inner())
    }

    /// The generated client of this bus: transactions, line state, pull-ups.
    pub fn raw(&self) -> generated::ww_i2c_i_2_c::WwI2CI2CClient<'a> {
        self.c.i2c(self.side.index())
    }
}

/// A pin in `mode` drives its line.
fn is_output(mode: ww_gpio::Mode) -> bool {
    matches!(
        mode,
        ww_gpio::Mode::PushPullOutput | ww_gpio::Mode::OpenDrainOutput
    )
}

/// `gpio[side]`: `ww_gpio::Bank`.
#[derive(Copy, Clone)]
pub struct Gpio<'a> {
    c: &'a PortwrightClient,
    side: Side,
}

impl<'a> Gpio<'a> {
    pub async fn capabilities(&self) -> Result<ww_gpio::BankCapabilitiesOwned> {
        call_plain("Bank::capabilities", self.raw().capabilities()).await
    }

    pub async fn name(&self) -> Result<String> {
        call_plain("Bank::name", self.raw().name()).await
    }

    pub async fn input_level(&self, pin: u32) -> Result<ww_gpio::Level> {
        call_plain("Pin::input_level", self.raw().pin(pin).input_level()).await
    }

    pub async fn set_output_level(&self, pin: u32, level: ww_gpio::Level) -> Result<()> {
        call_plain(
            "Pin::set_output_level",
            self.raw().pin(pin).set_output_level(level),
        )
        .await
    }

    pub async fn set_mode(
        &self,
        pin: u32,
        mode: ww_gpio::Mode,
        initial: Option<ww_gpio::Level>,
    ) -> Result<()> {
        let p = self.raw().pin(pin).set_mode(mode, initial);
        call::<_, ww_gpio::GpioError>("Pin::set_mode", p).await
    }

    /// The output register's level (what the pin drives when it is an output).
    pub async fn output_level(&self, pin: u32) -> Result<ww_gpio::Level> {
        call_plain("Pin::output_level", self.raw().pin(pin).output_level()).await
    }

    pub async fn mode(&self, pin: u32) -> Result<ww_gpio::Mode> {
        call_plain("Pin::mode", self.raw().pin(pin).mode()).await
    }

    pub async fn pull(&self, pin: u32) -> Result<ww_gpio::Pull> {
        read("Pin::pull", self.raw().pin(pin).read_pull()).await
    }

    pub async fn set_pull(&self, pin: u32, pull: ww_gpio::Pull) -> Result<()> {
        write::<ww_gpio::GpioError>("Pin::pull", self.raw().pin(pin).write_pull(pull)).await
    }

    pub async fn toggle(&self, pin: u32) -> Result<()> {
        call_plain("Pin::toggle", self.raw().pin(pin).toggle()).await
    }

    /// Drives `pin` to `level`: an output keeps its kind, any other pin becomes a push-pull output that starts at
    /// `level`.
    pub async fn drive(&self, pin: u32, level: ww_gpio::Level) -> Result<()> {
        if is_output(self.mode(pin).await?) {
            self.set_output_level(pin, level).await
        } else {
            self.set_mode(pin, ww_gpio::Mode::PushPullOutput, Some(level))
                .await
        }
    }

    /// Flips an output. `Err(mode)` leaves a pin in another mode alone, its output register included.
    pub async fn flip(&self, pin: u32) -> Result<std::result::Result<(), ww_gpio::Mode>> {
        let mode = self.mode(pin).await?;
        if !is_output(mode) {
            return Ok(Err(mode));
        }
        self.toggle(pin).await.map(Ok)
    }

    /// What one pin can do, with its name.
    pub async fn pin_capabilities(&self, pin: u32) -> Result<ww_gpio::PinCapabilitiesOwned> {
        call_plain("Pin::capabilities", self.raw().pin(pin).capabilities()).await
    }

    /// The generated client of this bank: pins, events, port reads and writes.
    pub fn raw(&self) -> generated::ww_gpio_bank::WwGpioBankClient<'a> {
        self.c.gpio(self.side.index())
    }
}

level!(
    /// `adc`: ADC1 channels by index, with names in the capabilities.
    Adc
);

impl<'a> Adc<'a> {
    pub async fn capabilities(&self) -> Result<ww_adc::AdcCapabilitiesOwned> {
        call_plain("Adc::capabilities", self.c.adc().capabilities()).await
    }

    pub async fn read(&self, channel: u8) -> Result<ww_adc::Reading> {
        let channel = ww_si::Index::new(channel);
        call::<_, ww_adc::AdcError>("Adc::read", self.c.adc().read(channel)).await
    }

    pub fn raw(&self) -> generated::ww_adc_adc::WwAdcAdcClient<'a> {
        self.c.adc()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// debug

level!(
    /// `debug`: bring-up and production test. Pins by net name: [crate::nets].
    Debug
);

impl Debug<'_> {
    pub async fn pin_set(
        &self,
        pin: McuPin,
        mode: PinMode,
        level: Option<ww_gpio::Level>,
    ) -> Result<PinState> {
        call::<_, DebugError>("Bringup::pin_set", self.c.debug().pin_set(pin, mode, level)).await
    }

    pub async fn pin_get(&self, pin: McuPin) -> Result<PinState> {
        call::<_, DebugError>("Bringup::pin_get", self.c.debug().pin_get(pin)).await
    }

    pub async fn pin_af(&self, pin: McuPin, af: u8) -> Result<PinState> {
        call::<_, DebugError>("Bringup::pin_af", self.c.debug().pin_af(pin, af)).await
    }

    pub async fn pins(&self) -> Result<PinDumpOwned> {
        call_plain("Bringup::pins", self.c.debug().pins()).await
    }

    pub async fn boot_pins(&self) -> Result<PinDumpOwned> {
        call_plain("Bringup::boot_pins", self.c.debug().boot_pins()).await
    }

    pub async fn hub_read(&self, reg: u8, len: u8) -> Result<Vec<u8>> {
        let data = call::<_, DebugError>(
            "Bringup::hub_read",
            self.c.debug().hub_read(reg, ww_si::Bytes::new(len)),
        )
        .await?;
        Ok(data.into_inner())
    }

    pub async fn hub_write(&self, reg: u8, data: &[u8]) -> Result<()> {
        let data = MaxLen::new(data.to_vec())
            .map_err(|_| Error::Link(format!("hub write of {} bytes, at most 32", data.len())))?;
        call::<_, DebugError>("Bringup::hub_write", self.c.debug().hub_write(reg, data)).await
    }

    pub async fn ucpd(&self, port: UcpdPort) -> Result<UcpdState> {
        call_plain("Bringup::ucpd", self.c.debug().ucpd(port)).await
    }

    pub async fn ucpd_role(&self, port: UcpdPort, role: CcRole) -> Result<UcpdState> {
        call::<_, DebugError>("Bringup::ucpd_role", self.c.debug().ucpd_role(port, role)).await
    }

    pub async fn led_set(&self, led: Led, mode: LedMode) -> Result<()> {
        call_plain("Bringup::led_set", self.c.debug().led_set(led, mode)).await
    }

    /// 32-bit words of peripheral space: word aligned, 1..=32, inside a block that holds a peripheral
    /// ([crate::debug::check_reg_read] decides it, as the firmware does).
    pub async fn reg_read(&self, addr: u32, words: u8) -> Result<Vec<u32>> {
        let data = call::<_, DebugError>("Bringup::reg_read", self.c.debug().reg_read(addr, words))
            .await?;
        Ok(data.into_inner())
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// Level accessors of a connected dongle, see [crate::Dongle].
impl crate::Dongle {
    pub fn device(&self) -> Device<'_> {
        Device::new(&self.client)
    }

    pub fn leds(&self) -> Leds<'_> {
        Leds::new(&self.client)
    }

    pub fn meter(&self) -> Meter<'_> {
        Meter::new(&self.client)
    }

    pub fn plug(&self) -> Plug<'_> {
        Plug::new(&self.client)
    }

    pub fn header(&self) -> Header<'_> {
        Header::new(&self.client)
    }

    pub fn sbu(&self) -> Sbu<'_> {
        Sbu::new(&self.client)
    }

    pub fn vio(&self) -> Vio<'_> {
        Vio::new(&self.client)
    }

    pub fn inputs(&self) -> Inputs<'_> {
        Inputs::new(&self.client)
    }

    pub fn hub(&self) -> Hub<'_> {
        Hub::new(&self.client)
    }

    pub fn swd(&self) -> Swd<'_> {
        Swd::new(&self.client)
    }

    pub fn uart(&self, side: Side) -> Uart<'_> {
        Uart {
            c: &self.client,
            side,
        }
    }

    pub fn can(&self, side: Side) -> crate::can::Can<'_> {
        crate::can::Can {
            c: &self.client,
            side,
        }
    }

    pub fn i2c(&self, side: Side) -> I2c<'_> {
        I2c {
            c: &self.client,
            side,
        }
    }

    pub fn gpio(&self, side: Side) -> Gpio<'_> {
        Gpio {
            c: &self.client,
            side,
        }
    }

    pub fn adc(&self) -> Adc<'_> {
        Adc::new(&self.client)
    }

    pub fn debug(&self) -> Debug<'_> {
        Debug::new(&self.client)
    }

    /// The PD log of both ports (`pd_log`, FW-58): records from now on, [`crate::pd::LogReader`] reads
    /// and decodes them.
    pub async fn pd_log(&self) -> Result<Stream<portwright_api::PdRecordOwned>> {
        let stream = self
            .client
            .pd_log()
            .call()
            .await
            .map_err(|e| Error::client("pd_log", e))?;
        Ok(crate::paced::Paced::new(stream, &self.client))
    }
}

/// An open measurement: the totals were zeroed at its start, and an observer keeps the meter's readings coming.
pub struct Measuring {
    observer: Observer<PowerMeterUpdate>,
    /// The totals read when the span ended.
    ended: Option<MeterTotals>,
}

impl Measuring {
    /// Waits until the meter's totals have run `span`, looking at them with every reading of the observer; a
    /// firmware's own clock decides, the host's does not. [finish](Self::finish) then answers with those totals.
    pub async fn wait_device_time(&mut self, meter: &Meter<'_>, span: Duration) -> Result<()> {
        loop {
            match self.observer.recv_event().await {
                Ok(ObserveEvent::Update(u)) => {
                    // totals sent with the update are the exact ones of its moment; else ask for them
                    let totals = match u.value.totals {
                        Some(totals) => totals,
                        None => meter.totals().await?,
                    };
                    if totals.since.to_f64() >= span.as_secs_f64() {
                        self.ended = Some(totals);
                        return Ok(());
                    }
                }
                Ok(ObserveEvent::Ended) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(Error::Link(format!("PowerMeter::observe: {e}"))),
            }
        }
    }

    /// Ends the measurement: the totals of [wait_device_time](Self::wait_device_time), else read now.
    pub async fn finish(self, meter: &Meter<'_>) -> Result<Measurement> {
        let totals = match self.ended {
            Some(totals) => totals,
            None => meter.totals().await?,
        };
        Ok(Measurement::from(&totals))
    }
}

/// What a measured span cost: the totals the meter kept since the measurement began.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    /// Length of the span, s.
    pub time_s: f64,
    /// Charge, C.
    pub charge_c: f64,
    /// Energy, J.
    pub energy_j: f64,
    /// Highest current, A.
    pub peak_a: f64,
}

impl From<&MeterTotals> for Measurement {
    fn from(t: &MeterTotals) -> Self {
        Measurement {
            time_s: t.since.to_f64().max(0.0),
            charge_c: t.charge.to_f64(),
            energy_j: t.energy.to_f64(),
            peak_a: t.peak_current.to_f64(),
        }
    }
}

impl Measurement {
    /// Mean current, A; 0 for an empty span.
    pub fn mean_current_a(&self) -> f64 {
        if self.time_s > 0.0 {
            self.charge_c / self.time_s
        } else {
            0.0
        }
    }

    /// Mean power, W; 0 for an empty span.
    pub fn mean_power_w(&self) -> f64 {
        if self.time_s > 0.0 {
            self.energy_j / self.time_s
        } else {
            0.0
        }
    }
}
