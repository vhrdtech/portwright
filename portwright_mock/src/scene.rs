//! Bench scenes of the mock (CORE-17): a device under test on the receptacle that behaves like a real one, so `pw`
//! transcripts, Python output and Rust examples read like a bench session.
//!
//! - [Scene::Phone]: a phone charging from the host port, about 1.4 A after its charger negotiation. It is also a PD
//!   sink: with the PD source on, it negotiates a contract and draws no more than it allows (`pd_sink`).
//! - [Scene::BootingBoard]: a microcontroller board, not powered yet. After VBUS goes on it boots (inrush, boot
//!   loader, app start with flash and radio bursts, then idle with a blinking LED) and prints its boot log on the
//!   plug UART (`uart[0]`, SBU); its shell echoes what it receives there and answers `help` and `version`. Its app
//!   starts a USB device, [BOARD_USB], which the host lists a few hundred ms later while the plug's data is
//!   connected (CLI-26).
//! - [Scene::I2cSensor]: a small sensor board with a temperature sensor at `0x48` on the plug I2C bus (`i2c[0]`).
//! - [Scene::SensorNode]: a battery radio node that wakes once a second to measure and send, and logs each phase of
//!   a wake on the plug UART as it starts it, so its current follows its log (`sensor_node`, CLI-38).
//! - [Scene::Charger]: the dongle's plug in a 65 W USB PD charger, for `plug.pd.caps` (API-24). It has VBUS on only
//!   while the dongle shows Rd ([super::Charger]).
//!
//! A wire from the booting board's 1.2 V core supply goes to the header's H0, for `pw adc read h0`.
//!
//! In a scene the plug's guard runs as the firmware's does: an `Auto` mode whose limit the device under test goes
//! over trips plug VBUS (`Tripped`) within one ADC update, and the device loses power until the next mode write.
//! The comparator on the current sense cuts within the scene step in which the current to the device goes over
//! `device.settings.plug_vbus_cut_current` (`Tripped(HardwareOverCurrent)`, FW-76), in any mode. U601 itself limits
//! only current from the device under test toward the computer: above about 6.2 A it latches off (`Fault`).
//!
//! A scene presents the mock as a board with a release firmware. Everything is deterministic: the scene clock
//! is virtual and the noise comes from a fixed seed. The clock moves only when a host waits for a reading, a log line
//! or a PD record and none is on its way (CORE-20), and when a test calls [super::MockDevice::advance].

use std::fmt;
use std::str::FromStr;

use portwright_api::{GuardTrip, MeterReading, MeterTotals, VbusMode, VbusState};
use portwright_board::power::{Limits, Sample};
use portwright_board::trip_delay::SwitchOn;
use wire_weaver_client::UsbId;
use ww_si::{Ampere, Coulomb, Joule, Prefix, Second, Volt};

use super::{Charger, MockState};
use portwright_api_host::vbus;

mod sensor_node;

/// Firmware version a scene reports: fixed, so the book's transcripts stay the same from release to release, and
/// one minor behind the latest release the bench offers (`portwright_bench`), so `pw fw update` has work to do.
pub const FIRMWARE_VERSION: [u32; 3] = [0, 24, 0];

/// Integration step of the scene clock.
pub(crate) const STEP_US: u64 = 1_000;

/// U601's current limit, device under test -> computer only (R605, R608, B153B): above it the switch latches off. It
/// is the switch's hardware limit, not the dongle's rating (3 A, [super::MAX_CURRENT_MA] with a margin); current
/// toward the device under test has no hardware limit.
pub(crate) const U601_LIMIT_TO_COMPUTER_A: f64 = 6.2;

/// One ADC update of the firmware (`fw/portwright/src/adc.rs`, about 15 ms): the guard of a scene checks the plug's
/// limits once per update, against the worst voltage and current of the update, as the firmware's does.
pub(crate) const GUARD_UPDATE_US: u64 = 15_000;
/// What an update's worst values start from. No scene has a source above the board's rating, so its rule never acts.
pub(super) const NO_SAMPLE: Sample = Sample {
    vbus_mv: 0,
    current_ma: 0,
    plug_mv: 0,
    above_rating: false,
    plug_above: None,
};

/// Seed of the scene noise.
const NOISE_SEED: u64 = 0x5EED_B153_0000_0001;

/// Host port voltage at no load and the drop per ampere (source and cable resistance).
const SOURCE_V: f64 = 5.08;
const SOURCE_OHM: f64 = 0.085;
/// Resistance between a device's own supply ([super::MockState::set_plug_supply]) and the plug, cable included.
const DEVICE_SUPPLY_OHM: f64 = 0.2;

/// The I/O supply of the boards and the booting board's core supply, V.
const DUT_IO_V: f64 = 3.291;
const DUT_CORE_V: f64 = 1.203;

/// I2C address of the sensor of [Scene::I2cSensor].
pub const SENSOR_ADDRESS: u8 = 0x48;

/// The USB device the board of [Scene::BootingBoard] enumerates as: a pid.codes test VID:PID.
pub const BOARD_USB: UsbId = UsbId::new(0x1209, 0x0001);

/// When the board's app starts its USB device after power-on (the `app:` line of its boot log).
const BOARD_USB_START_US: u64 = 124_000;

/// The host's part of an enumeration: attach debounce (100 ms), port reset, descriptors, driver bind.
const ENUMERATION_US: u64 = 310_000;

/// Spread of an enumeration's time on top of [ENUMERATION_US].
const ENUMERATION_SPREAD_US: f64 = 90_000.0;

/// A bench scene: what is plugged into the receptacle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Phone,
    BootingBoard,
    I2cSensor,
    SensorNode,
    Charger,
}

impl Scene {
    /// Every scene, in the order of [Scene::name]'s list.
    pub const ALL: [Scene; 5] = [
        Scene::Phone,
        Scene::BootingBoard,
        Scene::I2cSensor,
        Scene::SensorNode,
        Scene::Charger,
    ];

    /// The USB device the device under test enumerates as on the host, `None` for one without USB data.
    pub fn usb_device(self) -> Option<UsbId> {
        match self {
            Scene::BootingBoard => Some(BOARD_USB),
            Scene::Phone | Scene::I2cSensor | Scene::SensorNode | Scene::Charger => None,
        }
    }

    /// The scene's name, as `PORTWRIGHT_MOCK` and Python take it.
    pub fn name(self) -> &'static str {
        match self {
            Scene::Phone => "phone",
            Scene::BootingBoard => "booting-board",
            Scene::I2cSensor => "i2c-sensor",
            Scene::SensorNode => "sensor-node",
            Scene::Charger => "charger",
        }
    }

    /// The dongle with this scene on its receptacle, as a bench has it when the session starts: the phone charging
    /// for 30 s, the board not powered, the sensor board powered for 5 s, the sensor node not powered,
    /// the charger with its VBUS off.
    pub fn state(self) -> MockState {
        let uid = [
            0x00, 0x35, 0x00, 0x2B, 0x31, 0x33, 0x51, 0x0A, 0x37, 0x36, 0x34, 0x36,
        ];
        let mut state = MockState {
            uid,
            serial: uid.iter().map(|b| format!("{b:02X}")).collect(),
            firmware_name: "portwright".to_owned(),
            firmware_version: FIRMWARE_VERSION,
            firmware_release: true,
            ..MockState::default()
        };
        let (powered, start_s) = match self {
            Scene::Phone => (true, 30),
            Scene::BootingBoard => (false, 0),
            Scene::I2cSensor => (true, 5),
            Scene::SensorNode | Scene::Charger => (false, 0),
        };
        if self == Scene::Charger {
            state.charger = Some(Charger::wall_65w());
        } else {
            // every other device takes its power from the plug
            state.plug_pull = portwright_api::CcPull::Rd;
        }
        if powered {
            state.plug_vbus_mode = vbus::force_on(vbus::DEFAULT_MAX_VOLTAGE_V);
            state.plug_vbus = VbusState::On;
        }
        state.scene = Some(SceneState::new(self));
        state.scene_advance(start_s * 1_000_000);
        state
    }
}

impl fmt::Display for Scene {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A name that is not a [Scene].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownScene(pub String);

impl fmt::Display for UnknownScene {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = Scene::ALL.iter().map(|s| s.name()).collect();
        write!(f, "no mock scene `{}`: {}", self.0, names.join(", "))
    }
}

impl std::error::Error for UnknownScene {}

impl FromStr for Scene {
    type Err = UnknownScene;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Scene::ALL
            .into_iter()
            .find(|scene| scene.name() == s)
            .ok_or_else(|| UnknownScene(s.to_owned()))
    }
}

/// Where a scene is: its clock, since when the device under test is powered, the meter's totals and what the device
/// has sent.
#[derive(Clone, Debug)]
pub struct SceneState {
    pub scene: Scene,
    /// The scene clock, from the start of the session.
    pub now_us: u64,
    /// When plug VBUS last went on, `None` while it is off.
    powered_since_us: Option<u64>,
    /// The same moment for the guard's trip delay (FW-114).
    switch_on: SwitchOn,
    /// When the board last reset itself after a fault, `None` when it has run since power-on without one.
    fault_reset_us: Option<u64>,
    /// When plug data last connected, `None` while it is cut.
    data_since_us: Option<u64>,
    /// Data connects so far: picks each enumeration's spread.
    attaches: u64,
    /// Totals since `totals_from_us`, kept in floats and handed out in the API's units.
    charge_c: f64,
    energy_j: f64,
    peak_a: f64,
    totals_from_us: u64,
    /// Boot log lines sent on `uart[0]` since the last power-on.
    pub(crate) log_sent: usize,
    /// What the board's shell received since the last line end.
    console_line: Vec<u8>,
    /// The sensor's register pointer, set by a write.
    pub(crate) sensor_pointer: u8,
    /// The computer's VBUS at no load, V: [SOURCE_V] unless a test sets another ([super::MockDevice::set_host_vbus]).
    pub(crate) source_v: f64,
    /// The PD source on the plug and what it logged.
    pub(crate) pd: super::pd_sink::PdPlug,
    /// Current the device under test pushes toward the computer while powered, A (a power bank on the plug): 0
    /// unless a test sets it. The meter reads it as a negative current.
    pub(crate) back_feed_a: f64,
}

impl SceneState {
    fn new(scene: Scene) -> Self {
        SceneState {
            scene,
            now_us: 0,
            powered_since_us: None,
            switch_on: SwitchOn::at(0),
            fault_reset_us: None,
            data_since_us: None,
            attaches: 0,
            charge_c: 0.0,
            energy_j: 0.0,
            peak_a: 0.0,
            totals_from_us: 0,
            log_sent: 0,
            console_line: Vec::new(),
            sensor_pointer: 0,
            source_v: SOURCE_V,
            pd: super::pd_sink::PdPlug::default(),
            back_feed_a: 0.0,
        }
    }

    /// Seconds the device under test has been powered, `None` while it is off.
    fn powered_s(&self) -> Option<f64> {
        self.powered_since_us
            .map(|since| (self.now_us - since) as f64 / 1e6)
    }

    /// Current into the device under test now, noise included: no more than a PD contract lets it draw, less what
    /// its own supply of `supply_mv` feeds back while it is above the computer's.
    fn current_a(&self, supply_mv: i32) -> f64 {
        match self.powered_s() {
            Some(t) => {
                let noise = noise(self.now_us / STEP_US, 0) * noise_amplitude_a(self.scene);
                let drawn = (dut_current_a(self.scene, t) + noise).max(0.0);
                let above_v = (f64::from(supply_mv) / 1e3 - self.source_v).max(0.0);
                MockState::pd_current_max_a(self).map_or(drawn, |max| drawn.min(max))
                    - self.back_feed_a
                    - above_v / (SOURCE_OHM + DEVICE_SUPPLY_OHM)
            }
            None => 0.0,
        }
    }

    /// VBUS_IN now with `current_a` drawn.
    fn vbus_in_v(&self, current_a: f64) -> f64 {
        self.source_v - SOURCE_OHM * current_a + noise(self.now_us / STEP_US, 1) * 0.002
    }

    /// When the host lists the device under test's USB device, on the scene clock: once it is powered with its USB
    /// started and data is connected, after the host's enumeration. `None` while it can't be listed.
    fn usb_listed_at_us(&self) -> Option<u64> {
        self.scene.usb_device()?;
        let attach = self
            .data_since_us?
            .max(self.powered_since_us? + BOARD_USB_START_US);
        let spread = (noise(self.attaches, 3) * 0.5 + 0.5) * ENUMERATION_SPREAD_US;
        Some(attach + ENUMERATION_US + spread as u64)
    }

    /// Seconds since the board last started its boot: power-on, or its reset after a fault. `None` while it is off.
    fn booted_s(&self) -> Option<f64> {
        let powered = self.powered_since_us?;
        let since = self.fault_reset_us.map_or(powered, |at| at.max(powered));
        Some((self.now_us - since) as f64 / 1e6)
    }

    /// The boot log of the board's current boot: its first line says why it started.
    fn boot_log(&self) -> &'static [(u32, &'static str); BOOT_LOG_LINES] {
        if self.fault_reset_us.is_some() {
            &FAULT_BOOT_LOG
        } else {
            &BOOT_LOG
        }
    }

    /// The boot log lines due by now, from line `log_sent` on.
    pub(crate) fn log_due(&self) -> &'static [(u32, &'static str)] {
        if self.scene != Scene::BootingBoard {
            return &[];
        }
        self.boot_log()
            .get(self.log_sent..self.log_due_count())
            .unwrap_or(&[])
    }

    /// Boot log lines are still to come: the board is powered and has not printed its whole log yet.
    pub(crate) fn log_pending(&self) -> bool {
        self.scene == Scene::BootingBoard
            && self.powered_since_us.is_some()
            && self.log_sent < BOOT_LOG_LINES
    }

    /// What the board sends back for `bytes` it received on its console: the echo, and at each line end the
    /// shell's answer and a new prompt. Nothing while it is off or has not finished booting.
    pub(crate) fn console_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        let booted = self.log_due_count() == BOOT_LOG_LINES;
        if self.scene != Scene::BootingBoard || !booted {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &b in bytes {
            if b == b'\r' || b == b'\n' {
                if b == b'\n' && self.console_line.is_empty() {
                    continue;
                }
                let line = String::from_utf8_lossy(&self.console_line)
                    .trim()
                    .to_owned();
                self.console_line.clear();
                out.extend_from_slice(b"\r\n");
                if line == "selftest" {
                    // the self-test faults: the board prints its report and resets, dropping the rest of the input
                    out.extend_from_slice(SELFTEST_FAULT.as_bytes());
                    self.fault_reset_us = Some(self.now_us);
                    self.log_sent = 0;
                    break;
                }
                out.extend_from_slice(shell_answer(&line).as_bytes());
                out.extend_from_slice(b"> ");
            } else if self.console_line.len() < CONSOLE_LINE_MAX {
                self.console_line.push(b);
                out.push(b);
            }
        }
        out
    }

    /// Boot log lines due by now.
    fn log_due_count(&self) -> usize {
        let Some(t) = self.booted_s() else {
            return 0;
        };
        self.boot_log()
            .iter()
            .take_while(|(at_ms, _)| f64::from(*at_ms) / 1e3 <= t)
            .count()
    }

    /// The sensor's temperature in °C: room temperature, warming slowly from the board's own heat.
    fn temperature_c(&self) -> f64 {
        let warm = self.powered_s().map_or(0.0, |t| 0.6 * (t / 120.0).min(1.0));
        23.4 + warm + noise(self.now_us / 250_000, 2) * 0.03
    }

    /// Levels of the plug's SBU1 and SBU2 lines that the device under test sets, V: the console boards idle their
    /// UART's TX high on SBU2, the sensor board pulls both bus lines up.
    fn sbu_driven_v(&self) -> [f64; 2] {
        if self.powered_since_us.is_none() {
            return [0.0; 2];
        }
        let high = |channel| DUT_IO_V + noise(self.now_us / STEP_US, channel) * 0.002;
        match self.scene {
            Scene::BootingBoard | Scene::SensorNode => [0.0, high(4)],
            Scene::I2cSensor => [high(4), high(5)],
            Scene::Phone | Scene::Charger => [0.0; 2],
        }
    }

    /// Voltage on the header's H0, V: the booting board's core supply is wired to it, the other scenes leave it open.
    pub(crate) fn h0_v(&self) -> f64 {
        match (self.scene, self.powered_since_us) {
            (Scene::BootingBoard, Some(_)) => DUT_CORE_V + noise(self.now_us / STEP_US, 6) * 0.001,
            _ => 0.0,
        }
    }

    /// The sensor answers on the bus: [Scene::I2cSensor] with VBUS on.
    pub(crate) fn sensor_present(&self) -> bool {
        self.scene == Scene::I2cSensor && self.powered_since_us.is_some()
    }

    /// A write to the sensor: its first byte sets the register pointer, the rest goes to registers it ignores.
    pub(crate) fn sensor_write(&mut self, data: &[u8]) {
        if let Some(&reg) = data.first() {
            self.sensor_pointer = reg;
        }
    }

    /// `len` bytes read from the sensor at its register pointer: the 2-byte register, repeated.
    pub(crate) fn sensor_read(&self, len: usize) -> Vec<u8> {
        let reg = self
            .sensor_register(self.sensor_pointer)
            .unwrap_or([0xFF; 2]);
        reg.iter().copied().cycle().take(len).collect()
    }

    /// The sensor's register `reg` as it reads, big-endian; `None` while the board is not powered.
    pub(crate) fn sensor_register(&self, reg: u8) -> Option<[u8; 2]> {
        self.powered_since_us?;
        let value: u16 = match reg {
            // 12-bit temperature, left-justified, 0.0625 °C per bit
            0x00 => ((self.temperature_c() / 0.0625).round() as i16 as u16) << 4,
            // configuration: continuous conversion, 4 Hz
            0x01 => 0x60A0,
            // low and high alert limits: 75 °C and 80 °C
            0x02 => 0x4B00,
            0x03 => 0x5000,
            _ => 0xFFFF,
        };
        Some(value.to_be_bytes())
    }
}

/// Lines of one boot log.
const BOOT_LOG_LINES: usize = 9;

/// Lines a booting board prints on its UART, each with its time after the boot started in ms; `cause` is the line
/// that says why it started.
const fn boot_log(cause: &'static str) -> [(u32, &'static str); BOOT_LOG_LINES] {
    [
        (3, "\r\n"),
        (4, "bootrom v1.2 (c) demo-board\r\n"),
        (31, cause),
        (118, "boot: image ok, jumping to app\r\n"),
        (124, "app: demo-board firmware 2.4.1\r\n"),
        (180, "app: clocks 64 MHz, flash 512 KiB, ram 144 KiB\r\n"),
        (352, "radio: calibrating...\r\n"),
        (1_096, "radio: ready, channel 11\r\n"),
        (1_104, "app: idle, LED heartbeat 1 Hz\r\n"),
    ]
}

/// The board's boot log after power-on.
const BOOT_LOG: [(u32, &str); BOOT_LOG_LINES] = boot_log("boot: reset cause: power-on\r\n");

/// The board's boot log after it reset itself on a fault.
const FAULT_BOOT_LOG: [(u32, &str); BOOT_LOG_LINES] =
    boot_log("boot: reset cause: software reset after a fault\r\n");

/// What the board's `selftest` prints before it resets: a HardFault in its radio test, with the registers its fault
/// handler saved. A Cortex-M0+ has no fault status registers, so the report holds no fault reason.
const SELFTEST_FAULT: &str = "selftest: ram ok\r\n\
selftest: flash ok\r\n\
selftest: radio loopback\r\n\
*** HardFault ***\r\n\
pc   0x08004a1c\r\n\
lr   0x08003f07\r\n\
xpsr 0x21000000\r\n\
sp   0x20023f48\r\n\
resetting\r\n";

/// Longest line the board's shell keeps; it drops the rest of a longer one.
const CONSOLE_LINE_MAX: usize = 80;

/// The board shell's answer to `line`, ending in a line end.
fn shell_answer(line: &str) -> &'static str {
    match line {
        "" => "",
        "help" => "commands: help, version, led, selftest\r\n",
        "version" => "demo-board firmware 2.4.1\r\n",
        "led" => "LED heartbeat 1 Hz\r\n",
        _ => "unknown command, try help\r\n",
    }
}

/// Current of the device under test `t` seconds after VBUS went on, without noise.
fn dut_current_a(scene: Scene, t: f64) -> f64 {
    match scene {
        Scene::Phone => {
            if t < 0.004 {
                // input capacitors charging
                0.95 - 160.0 * t
            } else if t < 0.8 {
                // detecting the port, no charging yet
                0.09
            } else if t < 2.5 {
                // ramping the charger up
                0.09 + (t - 0.8) / 1.7 * 1.33
            } else {
                // constant-current charging, tapering slowly, with the charger's ripple
                (1.42 - 0.000_4 * (t - 2.5)).max(0.9) + 0.025 * triangle(t / 1.3)
            }
        }
        Scene::BootingBoard => {
            if t < 0.002 {
                0.62
            } else if t < 0.12 {
                // boot loader
                0.031
            } else if t < 0.35 {
                // app start
                0.088
            } else if t < 1.1 {
                // radio calibration: 20 ms bursts every 100 ms
                if (t * 1e3) as u64 % 100 < 20 {
                    0.150
                } else {
                    0.088
                }
            } else if (t * 1e3) as u64 % 1_000 < 100 {
                // idle, LED on
                0.051
            } else {
                0.042
            }
        }
        Scene::I2cSensor => {
            if t < 0.005 {
                0.08
            } else {
                0.0019
            }
        }
        Scene::SensorNode => sensor_node::current_a((t * 1e6).round() as u64),
        // no sink
        Scene::Charger => 0.0,
    }
}

fn noise_amplitude_a(scene: Scene) -> f64 {
    match scene {
        Scene::Phone => 0.006,
        Scene::BootingBoard => 0.0015,
        Scene::I2cSensor => 0.000_05,
        Scene::SensorNode => 0.000_04,
        Scene::Charger => 0.0,
    }
}

/// A triangle wave of period 1 between -1 and 1.
fn triangle(x: f64) -> f64 {
    let phase = x - x.floor();
    if phase < 0.5 {
        4.0 * phase - 1.0
    } else {
        3.0 - 4.0 * phase
    }
}

/// Noise between -1 and 1 for sample `n` of channel `channel`: splitmix64 of the seed, the channel and `n`.
fn noise(n: u64, channel: u64) -> f64 {
    let mut z = NOISE_SEED
        .wrapping_add(channel.wrapping_mul(0xA24B_AED4_963E_E407))
        .wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

impl MockState {
    /// Moves the scene clock on by `dt_us`, integrating the totals in steps of 1 ms, and refreshes the reading.
    /// Without a scene only the plug's own time passes (`plug.vbus_off_after`).
    pub(crate) fn scene_advance(&mut self, dt_us: u64) {
        let Some(mut scene) = self.scene.take() else {
            self.off_after_passes(dt_us);
            return;
        };
        let end = scene.now_us + dt_us;
        while scene.now_us < end {
            self.pd_switch_vbus(&mut scene);
            self.sync_power(&mut scene);
            self.sync_data(&mut scene);
            let step = STEP_US.min(end - scene.now_us);
            let current = scene.current_a(self.plug_supply_mv);
            let dt = step as f64 / 1e6;
            scene.charge_c += current * dt;
            scene.energy_j += scene.vbus_in_v(current) * current * dt;
            scene.peak_a = scene.peak_a.max(current);
            scene.now_us += step;
            self.guard(&mut scene, current);
            self.swd_silent_for(step);
            self.scene = Some(scene);
            self.off_after_passes(step);
            scene = self.scene.take().expect("put back just now");
        }
        // a record due now goes out after this: the source has switched VBUS by then, or not
        self.pd_switch_vbus(&mut scene);
        self.scene = Some(scene);
        self.scene_refresh();
    }

    /// The reading and totals at the scene clock, after what the host switched since the last call.
    pub(crate) fn scene_refresh(&mut self) {
        let Some(mut scene) = self.scene.take() else {
            return;
        };
        self.sync_power(&mut scene);
        self.sync_data(&mut scene);
        let current = scene.current_a(self.plug_supply_mv);
        self.reading = MeterReading {
            vbus_in: Volt::micro(micro(scene.vbus_in_v(current))),
            current: Ampere::micro(micro(current)),
        };
        self.totals = MeterTotals {
            charge: Coulomb::new(Prefix::Micro, micro(scene.charge_c)),
            energy: Joule::new(Prefix::Micro, micro(scene.energy_j)),
            peak_current: Ampere::micro(micro(scene.peak_a)),
            since: Second::milli(((scene.now_us - scene.totals_from_us) / 1_000) as i64),
        };
        self.scene = Some(scene);
    }

    /// `meter.reset_totals` in a scene: the totals count from now.
    pub(crate) fn scene_reset_totals(&mut self) {
        if let Some(scene) = &mut self.scene {
            scene.charge_c = 0.0;
            scene.energy_j = 0.0;
            scene.peak_a = 0.0;
            scene.totals_from_us = scene.now_us;
        }
        self.scene_refresh();
    }

    /// `plug.vbus_cycle` in a scene: the device under test starts again from power-on.
    pub(crate) fn scene_power_cycled(&mut self) {
        if let Some(scene) = &mut self.scene {
            scene.powered_since_us = None;
        }
        self.scene_refresh();
    }

    /// `plug.usb_cycle` in a scene: data was cut and connects again now, so the device under test attaches anew.
    pub(crate) fn scene_data_cycled(&mut self) {
        if let Some(scene) = &mut self.scene {
            scene.data_since_us = None;
        }
        self.scene_refresh();
    }

    /// Waits on the scene clock until the host lists `device`, at most `timeout_us`: the µs it took,
    /// `None` when it isn't listed by then. The clock moves on by what was waited.
    pub(crate) fn scene_wait_listed(&mut self, device: UsbId, timeout_us: u64) -> Option<u64> {
        let scene = self.scene.as_ref()?;
        let listed_in = scene
            .usb_listed_at_us()
            .filter(|_| scene.scene.usb_device() == Some(device))
            .map(|at| at.saturating_sub(scene.now_us))
            .filter(|us| *us <= timeout_us);
        self.scene_advance(listed_in.unwrap_or(timeout_us));
        listed_in
    }

    /// The plug's guard, as `portwright_board::power::Switch::on_sample` runs it: the worst values of each update
    /// against the mode's limits, a trip latched in the state until the next mode write. Before it, U601's own limit
    /// toward the computer and the comparator's toward the device (FW-76), both on the value of this step. A device
    /// that supplies VBUS shows only in the current: closed, the switch ties both sides together (FW-112).
    fn guard(&mut self, scene: &mut SceneState, current_a: f64) {
        let now = Sample {
            vbus_mv: milli(scene.vbus_in_v(current_a)),
            current_ma: milli(current_a),
            ..NO_SAMPLE
        };
        let worst = &mut self.update_worst;
        worst.vbus_mv = worst.vbus_mv.max(now.vbus_mv);
        if now.current_ma.saturating_abs() > worst.current_ma.saturating_abs() {
            worst.current_ma = now.current_ma;
        }
        if self.plug_vbus == VbusState::On && -current_a > U601_LIMIT_TO_COMPUTER_A {
            self.plug_vbus = VbusState::Fault;
        }
        if self.plug_vbus == VbusState::On
            && current_a > self.settings.plug_vbus_cut_current.to_f64()
        {
            self.plug_vbus = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
        }
        if !scene.now_us.is_multiple_of(GUARD_UPDATE_US) {
            return;
        }
        let sample = std::mem::replace(&mut self.update_worst, NO_SAMPLE);
        if self.plug_vbus != VbusState::On {
            return;
        }
        let on_us = scene.switch_on.update(counter_us(scene.now_us));
        if let Ok(Some(limits)) = Limits::from_mode(&self.plug_vbus_mode)
            && let Some(trip) = limits.after_on(on_us).check(sample)
        {
            self.plug_vbus = VbusState::Tripped(trip);
        }
    }

    /// Follows plug VBUS: the device under test starts at the moment VBUS goes on.
    fn sync_power(&self, scene: &mut SceneState) {
        let on =
            self.plug_vbus == VbusState::On && !matches!(self.plug_vbus_mode, VbusMode::ForceOff);
        match (on, scene.powered_since_us) {
            (true, None) => {
                scene.powered_since_us = Some(scene.now_us);
                scene.switch_on = SwitchOn::at(counter_us(scene.now_us));
                scene.fault_reset_us = None;
                scene.log_sent = 0;
                scene.console_line.clear();
            }
            (false, Some(_)) => scene.powered_since_us = None,
            _ => {}
        }
    }
}

impl MockState {
    /// VBUS behind the plug switch in mV: the receptacle's while the switch is on, else what the device supplies.
    pub(crate) fn vbus_plug_mv(&self) -> i32 {
        if self.plug_vbus == VbusState::On {
            milli(self.reading.vbus_in.to_f64())
        } else {
            self.plug_supply_mv
        }
    }

    /// Voltages of the plug's SBU1 and SBU2 lines as the dongle senses them: the target's levels or the dongle's
    /// pull-ups, whichever is higher, up to VIO (the level shifter passes no more).
    pub(crate) fn sbu_levels_v(&self) -> [f64; 2] {
        let vio = f64::from(self.vio_mv) / 1e3;
        let pulled = if self.sbu_pulled_up() { vio } else { 0.0 };
        self.sbu_target_v().map(|v| v.max(pulled))
    }

    /// What the target alone holds SBU1 and SBU2 at, V, up to VIO: the levels a test set
    /// ([`super::PlugTarget::lines_mv`]) or the scene's.
    pub(super) fn sbu_target_v(&self) -> [f64; 2] {
        let vio = f64::from(self.vio_mv) / 1e3;
        let driven = match (self.target.lines_mv, &self.scene) {
            (Some(lines), _) => lines.map(|mv| f64::from(mv) / 1e3),
            (None, Some(scene)) => scene.sbu_driven_v(),
            (None, None) => [0.0; 2],
        };
        driven.map(|v| v.min(vio))
    }

    /// Follows plug data: the device under test attaches at the moment data connects.
    fn sync_data(&self, scene: &mut SceneState) {
        match (self.plug_data, scene.data_since_us) {
            (portwright_api::DataPath::Connected, None) => {
                scene.data_since_us = Some(scene.now_us);
                scene.attaches += 1;
            }
            (portwright_api::DataPath::Cut, Some(_)) => scene.data_since_us = None,
            _ => {}
        }
    }
}

/// The scene clock as the firmware's free-running 32-bit microsecond counter has it.
fn counter_us(now_us: u64) -> u32 {
    (now_us & u64::from(u32::MAX)) as u32
}

/// `value` in milli-units, rounded.
fn milli(value: f64) -> i32 {
    (value * 1e3).round() as i32
}

/// `value` in micro-units, rounded.
pub(crate) fn micro(value: f64) -> i64 {
    (value * 1e6).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for scene in Scene::ALL {
            assert_eq!(scene.name().parse::<Scene>(), Ok(scene));
        }
        let err = "toaster".parse::<Scene>().unwrap_err();
        assert_eq!(
            err.to_string(),
            "no mock scene `toaster`: phone, booting-board, i2c-sensor, sensor-node, charger"
        );
    }

    #[test]
    fn firmware_version_is_not_newer_than_the_repository() {
        let [major, minor, patch] = FIRMWARE_VERSION;
        let scene = semver::Version::new(major.into(), minor.into(), patch.into());
        let repo =
            semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("cargo's version is semver");
        assert!(
            scene <= repo,
            "mock firmware {scene} is newer than the repository's {repo}"
        );
    }

    #[test]
    fn phone_charges_at_about_1_4_a() {
        let state = Scene::Phone.state();
        let current = state.reading.current.to_f64();
        assert!((1.35..1.47).contains(&current), "{current}");
        let vbus = state.reading.vbus_in.to_f64();
        assert!((4.9..5.0).contains(&vbus), "{vbus}");
        // 30 s at about 1.4 A after the ramp
        let charge = state.totals.charge.to_f64();
        assert!((38.0..42.0).contains(&charge), "{charge}");
        assert_eq!(state.totals.since.to_f64(), 30.0);
    }

    #[test]
    fn the_same_scene_twice_is_the_same() {
        let a = Scene::Phone.state();
        let b = Scene::Phone.state();
        assert_eq!(a.reading, b.reading);
        assert_eq!(a.totals, b.totals);
    }

    #[test]
    fn board_boots_when_vbus_goes_on() {
        let mut state = Scene::BootingBoard.state();
        assert_eq!(state.reading.current.to_f64(), 0.0);
        state.plug_vbus = VbusState::On;
        state.plug_vbus_mode = vbus::force_on(5.5);
        state.scene_advance(50_000);
        let boot_loader = state.reading.current.to_f64();
        assert!((0.028..0.034).contains(&boot_loader), "{boot_loader}");
        let scene = state.scene.clone().unwrap();
        assert_eq!(scene.log_due().len(), 3);
        state.scene_advance(2_000_000);
        let idle = state.reading.current.to_f64();
        assert!((0.038..0.056).contains(&idle), "{idle}");
        assert!(state.totals.peak_current.to_f64() > 0.6);
    }

    #[test]
    fn selftest_faults_and_the_board_boots_again() {
        let mut state = Scene::BootingBoard.state();
        state.plug_vbus = VbusState::On;
        state.plug_vbus_mode = vbus::force_on(5.5);
        state.scene_advance(2_000_000);
        let scene = state.scene.as_mut().unwrap();
        scene.log_sent = scene.log_due().len();
        let out = String::from_utf8(scene.console_input(b"selftest\r")).unwrap();
        assert!(out.contains("*** HardFault ***"), "{out}");
        assert!(!out.ends_with("> "), "{out}");
        state.scene_advance(2_000_000);
        let log = state.scene.unwrap().log_due();
        assert_eq!(log.len(), BOOT_LOG_LINES);
        assert_eq!(
            log[2].1,
            "boot: reset cause: software reset after a fault\r\n"
        );
    }

    #[test]
    fn phone_over_the_trip_current_trips_the_plug() {
        let mut state = Scene::Phone.state();
        state.plug_vbus_mode = vbus::auto(5.5, 1.0);
        state.scene_advance(GUARD_UPDATE_US);
        assert_eq!(state.plug_vbus, VbusState::Tripped(GuardTrip::OverCurrent));
        assert_eq!(
            state.reading.current.to_f64(),
            0.0,
            "the phone has no power"
        );
        state.scene_advance(1_000_000);
        assert_eq!(
            state.plug_vbus,
            VbusState::Tripped(GuardTrip::OverCurrent),
            "a trip latches"
        );
    }

    #[test]
    fn host_vbus_over_the_limit_trips_and_refuses() {
        let mut state = Scene::BootingBoard.state();
        state.plug_vbus = VbusState::On;
        state.plug_vbus_mode = vbus::force_on(5.5);
        state.scene_advance(1_000_000);
        state.scene.as_mut().unwrap().source_v = 9.0;
        state.scene_advance(GUARD_UPDATE_US);
        assert_eq!(state.plug_vbus, VbusState::Tripped(GuardTrip::OverVoltage));
        assert!(state.apply(&vbus::force_on(5.5)).is_err());
        assert_eq!(state.apply(&vbus::force_on(12.0)), Ok(VbusState::On));
    }

    /// An update that still holds the old VBUS refuses the switch, which would trip at the end of that update.
    #[test]
    fn a_falling_host_vbus_refuses_until_the_update_is_over() {
        let mut state = Scene::BootingBoard.state();
        let mode = vbus::force_on(5.5);
        state.scene.as_mut().unwrap().source_v = 9.0;
        state.scene_advance(GUARD_UPDATE_US + STEP_US);
        state.scene.as_mut().unwrap().source_v = 5.0;
        state.scene_refresh();
        assert!(state.apply(&mode).is_err(), "9 V in this update");
        state.scene_advance(GUARD_UPDATE_US - STEP_US);
        assert_eq!(state.apply(&mode), Ok(VbusState::On), "a new update");
        state.plug_vbus_mode = mode;
        state.plug_vbus = VbusState::On;
        state.scene_advance(2 * GUARD_UPDATE_US);
        assert_eq!(state.plug_vbus, VbusState::On, "no trip on the old VBUS");
    }

    /// The computer's VBUS sinks under a device that supplies its own 5 V: the closed switch ties both sides, so
    /// current flows back until U601's own limit.
    #[test]
    fn a_receptacle_below_the_device_feeds_back() {
        let mut state = Scene::Phone.state();
        state.plug_vbus_mode = vbus::force_on(5.5);
        state.set_plug_supply(5_000);
        state.scene_advance(2 * GUARD_UPDATE_US);
        assert_eq!(state.plug_vbus, VbusState::On, "both have 5 V");
        assert!(
            state.reading.current.to_f64() > 0.0,
            "the computer supplies"
        );
        // 0.8 V over 0.285 ohm
        state.scene.as_mut().unwrap().source_v = 4.2;
        state.scene_advance(2 * GUARD_UPDATE_US);
        assert_eq!(state.plug_vbus, VbusState::On, "not seen by the guard");
        assert!(state.reading.current.to_f64() < 0.0, "current flows back");
        // 4 V over it is far above 6.2 A
        state.scene.as_mut().unwrap().source_v = 1.0;
        state.scene_advance(STEP_US);
        assert_eq!(state.plug_vbus, VbusState::Fault, "U601's limit");
        state.scene_advance(2 * GUARD_UPDATE_US);
        let mode = state.plug_vbus_mode.clone();
        assert!(state.apply_plug(&mode).is_err(), "seen with the switch off");
    }

    /// The comparator cuts in the step the current goes over its threshold, in a mode without a current limit; the
    /// guard's own limit waits for the ADC update.
    #[test]
    fn comparator_cuts_within_a_step() {
        let mut state = Scene::Phone.state();
        state.plug_vbus_mode = vbus::force_on(5.5);
        state.scene_advance(STEP_US);
        assert_eq!(state.plug_vbus, VbusState::On, "1.4 A is under it");
        // more current out of the plug than the phone takes: a negative back-feed
        state.scene.as_mut().unwrap().back_feed_a = -4.0;
        state.scene_advance(STEP_US);
        let cut = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
        assert_eq!(state.plug_vbus, cut);
        state.scene_advance(1_000_000);
        assert_eq!(state.plug_vbus, cut, "stays off by itself");
    }

    /// U601 limits only the current toward the computer: 6.2 A latches it off whatever the mode, 6 A does not.
    #[test]
    fn u601_latches_above_6_2_a_toward_the_computer() {
        let mut state = Scene::Phone.state();
        // 6 A back through the computer's port resistance lifts VBUS above 5.5 V
        state.plug_vbus_mode = vbus::force_on(12.0);
        let scene = state.scene.as_mut().unwrap();
        scene.back_feed_a = 6.0 + dut_current_a(Scene::Phone, 30.0);
        state.scene_advance(10 * STEP_US);
        assert_eq!(state.plug_vbus, VbusState::On, "under the limit");
        assert!(state.reading.current.to_f64() < -5.5);
        state.scene.as_mut().unwrap().back_feed_a += 0.5;
        state.scene_advance(STEP_US);
        assert_eq!(state.plug_vbus, VbusState::Fault);
    }

    #[test]
    fn phone_under_the_trip_current_charges() {
        let mut state = Scene::Phone.state();
        state.plug_vbus_mode = vbus::auto(5.5, 2.0);
        state.scene_advance(10_000_000);
        assert_eq!(state.plug_vbus, VbusState::On);
    }

    #[test]
    fn sensor_reads_room_temperature_while_powered() {
        let mut state = Scene::I2cSensor.state();
        let scene = state.scene.clone().unwrap();
        let raw = i16::from_be_bytes(scene.sensor_register(0).unwrap()) >> 4;
        let celsius = f64::from(raw) * 0.0625;
        assert!((23.0..24.5).contains(&celsius), "{celsius}");
        state.plug_vbus = VbusState::Off;
        state.plug_vbus_mode = VbusMode::ForceOff;
        state.scene_refresh();
        assert_eq!(state.scene.unwrap().sensor_register(0), None);
    }

    #[test]
    fn board_is_listed_after_it_boots_and_enumerates() {
        let mut state = Scene::BootingBoard.state();
        // not powered: never listed
        assert_eq!(state.scene_wait_listed(BOARD_USB, 5_000_000), None);
        state.plug_vbus_mode = VbusMode::ForceOn {
            max_voltage: Volt::new(Prefix::Milli, 5_500i32),
        };
        state.plug_vbus = VbusState::On;
        state.scene_refresh();
        let boot = state
            .scene_wait_listed(BOARD_USB, 5_000_000)
            .expect("listed");
        assert!((434_000..=524_000).contains(&boot), "{boot} µs");
        // only its own VID:PID
        state.scene_data_cycled();
        let other = UsbId::new(0x1209, 0x0002);
        assert_eq!(state.scene_wait_listed(other, 1_000_000), None);
        // powered and running: only the host's enumeration
        state.scene_data_cycled();
        let again = state
            .scene_wait_listed(BOARD_USB, 5_000_000)
            .expect("listed");
        assert!((310_000..=400_000).contains(&again), "{again} µs");
        // data cut: not listed, and the clock moved on by the timeout
        state.plug_data = portwright_api::DataPath::Cut;
        state.scene_refresh();
        let before = state.scene.as_ref().map(|s| s.now_us);
        assert_eq!(state.scene_wait_listed(BOARD_USB, 2_000_000), None);
        assert_eq!(
            state.scene.as_ref().map(|s| s.now_us),
            before.map(|t| t + 2_000_000)
        );
    }

    #[test]
    fn short_timeout_is_not_listed() {
        let mut state = Scene::BootingBoard.state();
        state.plug_vbus_mode = VbusMode::ForceOn {
            max_voltage: Volt::new(Prefix::Milli, 5_500i32),
        };
        state.plug_vbus = VbusState::On;
        state.scene_refresh();
        assert_eq!(state.scene_wait_listed(BOARD_USB, 100_000), None);
    }

    #[test]
    fn phone_has_no_usb_device() {
        assert_eq!(Scene::Phone.usb_device(), None);
        assert_eq!(Scene::I2cSensor.usb_device(), None);
    }

    #[test]
    fn noise_stays_in_range() {
        for n in 0..10_000 {
            let x = noise(n, 0);
            assert!((-1.0..1.0).contains(&x), "{x}");
        }
    }
}
