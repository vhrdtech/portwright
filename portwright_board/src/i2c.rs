//! The I2C buses (API-16): `i2c[0]` on the plug SBU lines (I2C2, or I2C1 for a swapped cable), `i2c[1]` on the
//! header's H1 / H2 (I2C3). Pins, the checks a request passes before the controller is touched, the failures a bus
//! reports and how the HAL's errors become them.
//!
//! Everything here takes plain numbers: the firmware converts the WireWeaver types, the mock does the same.

use crate::pins::Holder;
use portwright_api::{GpioPort, McuPin, Orientation};

const fn pin(port: GpioPort, pin: u8) -> McuPin {
    McuPin { port, pin }
}

/// The plug bus's pins for an orientation in use, on the open-drain side of the SBU path (notes_b153b.md N12).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlugPins {
    /// I2C2_SCL or I2C1_SCL (AF6).
    pub scl: McuPin,
    /// I2C2_SDA or I2C1_SDA (AF6).
    pub sda: McuPin,
}

/// `i2c[0]`'s pins for `orientation` (`Auto` is taken as `Normal`: an idle I2C bus shows no cable orientation).
/// Normal: I2C2, SCL on SBU1 (PB10), SDA on SBU2 (PB11). Swapped: I2C1, SCL on SBU2 (PB6), SDA on SBU1 (PB7).
pub const fn plug_pins(orientation: Orientation) -> PlugPins {
    match orientation {
        Orientation::Swapped => PlugPins {
            scl: pin(GpioPort::B, 6),
            sda: pin(GpioPort::B, 7),
        },
        Orientation::Normal | Orientation::Auto => PlugPins {
            scl: crate::sbu::SBU1,
            sda: crate::sbu::SBU2,
        },
    }
}

/// The header bus: H1 (PB3) is SCL, H2 (PB4) is SDA (I2C3, AF6).
pub const HEADER_SCL: McuPin = crate::header::H1;
/// See [`HEADER_SCL`].
pub const HEADER_SDA: McuPin = crate::header::H2;

/// Which bus: the port it is on, its index in `i2c[]`.
pub use crate::per_port::Port as Bus;

/// The function that holds the pins of `bus` while it is a master.
pub const fn holder(bus: Bus) -> Holder {
    match bus {
        Bus::Plug => Holder::SbuI2c,
        Bus::Header => Holder::HeaderI2c,
    }
}

/// Lowest SCL frequency, in Hz.
pub const FREQ_MIN_HZ: u32 = 10_000;
/// Highest SCL frequency, in Hz: fast mode, which the LSF0102 on the plug bus passes at VIO 1.2, 1.8 and 3.3 V in the
/// io_protection simulation s28 (not measured).
pub const FREQ_MAX_HZ: u32 = 400_000;
/// The speeds `capabilities` lists: standard and fast mode.
pub const SPEEDS_HZ: [u32; 2] = [100_000, 400_000];
/// The longest a slave may hold SCL low when the host asked for no limit, in ms.
pub const STRETCH_DEFAULT_MS: u32 = 25;
/// The range of the stretch timeout, in ms.
pub const STRETCH_MS_RANGE: (u32, u32) = (1, 1_000);
/// Largest write of one call, in bytes (`ww_i2c::MAX_WRITE_LEN`).
pub const WRITE_LEN_MAX: usize = 512;
/// Largest read of one call or transaction, in bytes (`ww_i2c::MAX_READ_LEN`).
pub const READ_LEN_MAX: usize = 512;
/// Largest write part of a register read, in bytes.
pub const WRITE_READ_LEN_MAX: usize = 64;
/// Most operations of one transaction.
pub const OPS_MAX: usize = 16;
/// First and last 7-bit address `scan` tries: 0x00..=0x07 and 0x78..=0x7F are reserved.
pub const SCAN_RANGE: (u8, u8) = (0x08, 0x77);
/// Most addresses a scan finds.
pub const SCAN_MAX: usize = 128;
/// The addresses of the devices that a scan found.
pub type Found = heapless::Vec<u8, SCAN_MAX, u8>;
/// Most clock pulses of one `wiggle_clock`, whatever the host asks for.
pub const WIGGLE_MAX: u8 = 32;
/// Half a period of the recovery clock, in µs: 100 kHz at most.
pub const WIGGLE_HALF_PERIOD_US: u32 = 5;
/// Longest `delay_after` of a call, in ms.
pub const DELAY_AFTER_MS_MAX: u32 = 1_000;
/// The longest one transfer may take whatever the slave does, in ms: 512 bytes at the lowest frequency would be
/// 4.6 s, so this bounds the wait on top of the stretch timeout.
pub const TRANSFER_DEADLINE_MS: u32 = 6_000;

/// What `configure` asked for, checked.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Setup {
    /// Controller off, pins released.
    Disabled,
    /// Master at `freq_hz` with this stretch timeout.
    Master { freq_hz: u32, stretch_ms: u32 },
}

/// Why a request is refused before the controller is touched.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Reject {
    /// A value outside what the bus does (frequency, stretch timeout, zero length, no operations).
    InvalidArgument,
    /// A mode, level or address form the bus does not have.
    Unsupported,
    /// More bytes or operations than the bus takes.
    BufferTooBig,
}

/// Checks a `configure` of a master: `speed_hz` and the stretch timeout in ms (`None`: `current_stretch_ms`),
/// the IO level in mV (`None`: as it is), which must be VIO (`vio_mv`): both buses are on VIO lines, the plug's SBU1 /
/// SBU2 and the header's H1 / H2. The monitor is not there.
pub fn check_master(
    speed_hz: u32,
    monitor: bool,
    stretch_ms: Option<u32>,
    current_stretch_ms: u32,
    io_level_mv: Option<u32>,
    vio_mv: u16,
) -> Result<Setup, Reject> {
    if monitor {
        return Err(Reject::Unsupported);
    }
    if io_level_mv.is_some_and(|mv| mv != u32::from(vio_mv)) {
        return Err(Reject::Unsupported);
    }
    if !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&speed_hz) {
        return Err(Reject::InvalidArgument);
    }
    let stretch_ms = stretch_ms.unwrap_or(current_stretch_ms);
    if !(STRETCH_MS_RANGE.0..=STRETCH_MS_RANGE.1).contains(&stretch_ms) {
        return Err(Reject::InvalidArgument);
    }
    Ok(Setup::Master {
        freq_hz: speed_hz,
        stretch_ms,
    })
}

/// The shape of one operation, for [`check_ops`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OpShape {
    /// A write of this many bytes.
    Write(usize),
    /// A read of this many bytes.
    Read(usize),
}

/// Checks a transaction's operations before it runs, returns the bytes all reads give together.
///
/// The controller merges neighbouring operations of one direction into one (embedded-hal's contract), where
/// `ww_i2c` wants a repeated start and the address before each: such a transaction is `Unsupported`.
pub fn check_ops(ops: &[OpShape]) -> Result<usize, Reject> {
    if ops.is_empty() {
        return Err(Reject::InvalidArgument);
    }
    if ops.len() > OPS_MAX {
        return Err(Reject::BufferTooBig);
    }
    let mut reads = 0usize;
    let mut last = None;
    for op in ops {
        match *op {
            OpShape::Write(0) => return Err(Reject::Unsupported),
            OpShape::Write(n) if n > WRITE_LEN_MAX => return Err(Reject::BufferTooBig),
            OpShape::Write(_) => {}
            OpShape::Read(0) => return Err(Reject::InvalidArgument),
            OpShape::Read(n) => reads = reads.saturating_add(n),
        }
        if matches!(
            (last, *op),
            (Some(OpShape::Write(_)), OpShape::Write(_))
                | (Some(OpShape::Read(_)), OpShape::Read(_))
        ) {
            return Err(Reject::Unsupported);
        }
        last = Some(*op);
    }
    if reads > READ_LEN_MAX {
        return Err(Reject::BufferTooBig);
    }
    Ok(reads)
}

/// The bytes that one request writes or reads, of all its operations.
pub type Data = heapless::Vec<u8, WRITE_LEN_MAX, u16>;
const _: () = assert!(
    WRITE_LEN_MAX == READ_LEN_MAX,
    "both directions share a type"
);

/// A transfer for the task that owns the bus: the operations, and the bytes of its writes one after the other.
pub struct Xfer {
    /// 7 bits.
    pub addr: u8,
    pub delay_after_ms: u32,
    ops: heapless::Vec<OpShape, OPS_MAX, u8>,
    data: Data,
}

impl Xfer {
    /// Without an operation yet.
    pub const fn new(addr: u8, delay_after_ms: u32) -> Self {
        Xfer {
            addr,
            delay_after_ms,
            ops: heapless::Vec::new(),
            data: heapless::Vec::new(),
        }
    }

    /// Adds a write of `bytes`. [`Reject::BufferTooBig`]: too many operations or bytes, nothing was added.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Reject> {
        if self.ops.is_full() || self.data.extend_from_slice(bytes).is_err() {
            return Err(Reject::BufferTooBig);
        }
        self.op(OpShape::Write(bytes.len()))
    }

    /// Adds a read of `len` bytes. [`Reject::BufferTooBig`]: too many operations.
    pub fn read(&mut self, len: usize) -> Result<(), Reject> {
        self.op(OpShape::Read(len))
    }

    fn op(&mut self, op: OpShape) -> Result<(), Reject> {
        self.ops.push(op).or(Err(Reject::BufferTooBig))
    }

    /// The operations, for [`check_ops`].
    pub fn ops(&self) -> &[OpShape] {
        &self.ops
    }

    /// The bytes of all writes.
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// The operations of a plain write.
pub fn check_write(len: usize) -> Result<(), Reject> {
    check_ops(&[OpShape::Write(len)]).map(|_| ())
}

/// The operations of a read: plain (`write_len` `None`) or with a register write first.
pub fn check_read(write_len: Option<usize>, len: usize) -> Result<(), Reject> {
    match write_len {
        None => check_ops(&[OpShape::Read(len)]),
        Some(w) if w > WRITE_READ_LEN_MAX => return Err(Reject::BufferTooBig),
        Some(w) => check_ops(&[OpShape::Write(w), OpShape::Read(len)]),
    }
    .map(|_| ())
}

/// What the HAL reported, without its own type.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Fault {
    /// A byte or the address was not acknowledged.
    Nack,
    /// Another master won the bus.
    Arbitration,
    /// A start or stop where it does not belong, or the controller's own bus error.
    Bus,
    /// The transfer did not finish in time.
    Timeout,
    /// Data came or went too late for the controller.
    Overrun,
    /// A packet error check failed (not used by a plain master, the HAL has it).
    Crc,
}

/// The levels of SCL and SDA.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Lines {
    /// SCL reads high.
    pub scl: bool,
    /// SDA reads high.
    pub sda: bool,
}

impl Lines {
    /// Both lines high: an idle bus with pull-ups.
    pub const fn idle(self) -> bool {
        self.scl && self.sda
    }
}

/// What a failed transfer is, as `ww_i2c::I2cError` and the common errors name it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Failure {
    /// Not acknowledged in operation `op`; the byte is not known (the controller does not say).
    Nack { op: u8 },
    /// Arbitration lost.
    Arbitration,
    /// A bus error.
    Bus,
    /// A slave held SCL low longer than the stretch timeout.
    ClockStretch,
    /// A line was held low before the start.
    BusStuck { scl_low: bool, sda_low: bool },
    /// The transfer did not finish within its deadline, SCL not being held.
    Timeout,
    /// The pull-ups are missing or the bus has no supply: both lines read low at the start.
    NoPower,
}

/// A stuck bus found before a transfer starts: a line held low. `None` for an idle bus.
pub fn stuck(lines: Lines) -> Option<Failure> {
    if lines.idle() {
        return None;
    }
    Some(Failure::BusStuck {
        scl_low: !lines.scl,
        sda_low: !lines.sda,
    })
}

/// The failure of a transfer the HAL reported as `fault` in operation `op`, with the lines read afterwards.
///
/// A timeout with SCL low is a slave stretching the clock past the limit; with SCL high the transfer just did not
/// finish. A `Bus` error with a line held low is a stuck bus.
pub fn classify(fault: Fault, op: u8, after: Lines) -> Failure {
    match fault {
        Fault::Nack => Failure::Nack { op },
        Fault::Arbitration => Failure::Arbitration,
        Fault::Timeout if !after.scl => Failure::ClockStretch,
        Fault::Timeout => Failure::Timeout,
        Fault::Bus | Fault::Overrun | Fault::Crc => stuck(after).unwrap_or(Failure::Bus),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_takes_what_fits_and_nothing_of_the_rest() {
        let mut x = Xfer::new(0x50, 0);
        assert_eq!((x.ops(), x.data()), (&[][..], &[][..]));
        x.write(&[1; WRITE_LEN_MAX - 1]).unwrap();
        assert_eq!(x.write(&[2; 2]), Err(Reject::BufferTooBig));
        assert_eq!((x.ops().len(), x.data().len()), (1, WRITE_LEN_MAX - 1));
        x.read(3).unwrap();
        x.write(&[2]).unwrap();
        assert_eq!(x.data().len(), WRITE_LEN_MAX);
        assert_eq!(x.data().last(), Some(&2));
        assert_eq!(
            x.ops(),
            [
                OpShape::Write(WRITE_LEN_MAX - 1),
                OpShape::Read(3),
                OpShape::Write(1)
            ]
        );
    }

    #[test]
    fn a_transfer_takes_so_many_operations() {
        let mut x = Xfer::new(0x50, 0);
        for n in 0..OPS_MAX {
            x.write(&[n as u8]).unwrap();
        }
        assert_eq!(x.write(&[0xFF]), Err(Reject::BufferTooBig));
        assert_eq!(x.read(1), Err(Reject::BufferTooBig));
        assert_eq!((x.ops().len(), x.data().len()), (OPS_MAX, OPS_MAX));
    }

    #[test]
    fn the_plug_pins_follow_the_orientation() {
        let n = plug_pins(Orientation::Normal);
        assert_eq!((n.scl.pin, n.sda.pin), (10, 11));
        let s = plug_pins(Orientation::Swapped);
        assert_eq!((s.scl.pin, s.sda.pin), (6, 7));
        assert_eq!(plug_pins(Orientation::Auto), n);
    }

    #[test]
    fn the_plug_pins_are_held_by_the_i2c_function() {
        for o in [Orientation::Normal, Orientation::Swapped] {
            let p = plug_pins(o);
            for m in [p.scl, p.sda] {
                assert!(
                    crate::pins::holder_pins(Holder::SbuI2c).contains(&m),
                    "{m:?}"
                );
            }
        }
    }

    #[test]
    fn the_header_pins_are_held_by_the_header_i2c() {
        assert!(crate::pins::holder_pins(Holder::HeaderI2c).contains(&HEADER_SCL));
        assert!(crate::pins::holder_pins(Holder::HeaderI2c).contains(&HEADER_SDA));
    }

    #[test]
    fn buses_by_index() {
        assert_eq!(Bus::from_index(0), Some(Bus::Plug));
        assert_eq!(Bus::from_index(1), Some(Bus::Header));
        assert_eq!(Bus::from_index(2), None);
    }

    #[test]
    fn a_master_setup_is_checked() {
        assert_eq!(
            check_master(100_000, false, None, 25, None, 3300),
            Ok(Setup::Master {
                freq_hz: 100_000,
                stretch_ms: 25
            })
        );
        assert_eq!(
            check_master(400_000, false, Some(100), 25, Some(3300), 3300),
            Ok(Setup::Master {
                freq_hz: 400_000,
                stretch_ms: 100
            })
        );
        assert_eq!(
            check_master(1_000_000, false, None, 25, None, 3300),
            Err(Reject::InvalidArgument)
        );
        assert_eq!(
            check_master(9_999, false, None, 25, None, 3300),
            Err(Reject::InvalidArgument)
        );
        assert_eq!(
            check_master(100_000, false, Some(0), 25, None, 3300),
            Err(Reject::InvalidArgument)
        );
        assert_eq!(
            check_master(100_000, false, Some(1001), 25, None, 3300),
            Err(Reject::InvalidArgument)
        );
        assert_eq!(
            check_master(100_000, true, None, 25, None, 3300),
            Err(Reject::Unsupported)
        );
        assert_eq!(
            check_master(100_000, false, None, 25, Some(1800), 3300),
            Err(Reject::Unsupported)
        );
        // the level follows VIO
        assert_eq!(
            check_master(100_000, false, None, 25, Some(1800), 1800),
            Ok(Setup::Master {
                freq_hz: 100_000,
                stretch_ms: 25
            })
        );
    }

    #[test]
    fn writes_and_reads_are_bounded() {
        assert_eq!(check_write(1), Ok(()));
        assert_eq!(check_write(512), Ok(()));
        assert_eq!(check_write(513), Err(Reject::BufferTooBig));
        // an address-only write is not there: the HAL refuses zero length
        assert_eq!(check_write(0), Err(Reject::Unsupported));
        assert_eq!(check_read(None, 512), Ok(()));
        assert_eq!(check_read(None, 513), Err(Reject::BufferTooBig));
        assert_eq!(check_read(None, 0), Err(Reject::InvalidArgument));
        assert_eq!(check_read(Some(2), 4), Ok(()));
        assert_eq!(check_read(Some(64), 4), Ok(()));
        assert_eq!(check_read(Some(65), 4), Err(Reject::BufferTooBig));
        assert_eq!(check_read(Some(0), 4), Err(Reject::Unsupported));
    }

    #[test]
    fn a_transaction_is_checked() {
        use OpShape::{Read, Write};
        assert_eq!(check_ops(&[Write(1), Read(4), Write(2), Read(3)]), Ok(7));
        assert_eq!(check_ops(&[]), Err(Reject::InvalidArgument));
        assert_eq!(check_ops(&[Write(1); 17]), Err(Reject::BufferTooBig));
        assert_eq!(
            check_ops(&[Write(1), Read(0)]),
            Err(Reject::InvalidArgument)
        );
        assert_eq!(
            check_ops(&[Read(300), Write(1), Read(300)]),
            Err(Reject::BufferTooBig)
        );
        // the controller would merge these
        assert_eq!(check_ops(&[Write(1), Write(1)]), Err(Reject::Unsupported));
        assert_eq!(check_ops(&[Read(1), Read(1)]), Err(Reject::Unsupported));
    }

    #[test]
    fn faults_become_failures() {
        let idle = Lines {
            scl: true,
            sda: true,
        };
        assert_eq!(classify(Fault::Nack, 1, idle), Failure::Nack { op: 1 });
        assert_eq!(classify(Fault::Arbitration, 0, idle), Failure::Arbitration);
        assert_eq!(classify(Fault::Bus, 0, idle), Failure::Bus);
        assert_eq!(classify(Fault::Timeout, 0, idle), Failure::Timeout);
        let scl_low = Lines {
            scl: false,
            sda: true,
        };
        assert_eq!(classify(Fault::Timeout, 0, scl_low), Failure::ClockStretch);
        let sda_low = Lines {
            scl: true,
            sda: false,
        };
        assert_eq!(
            classify(Fault::Bus, 0, sda_low),
            Failure::BusStuck {
                scl_low: false,
                sda_low: true
            }
        );
        assert_eq!(classify(Fault::Overrun, 0, idle), Failure::Bus);
    }

    #[test]
    fn a_bus_with_a_line_low_is_stuck_before_the_start() {
        assert_eq!(
            stuck(Lines {
                scl: true,
                sda: true
            }),
            None
        );
        assert_eq!(
            stuck(Lines {
                scl: true,
                sda: false
            }),
            Some(Failure::BusStuck {
                scl_low: false,
                sda_low: true
            })
        );
        assert_eq!(
            stuck(Lines {
                scl: false,
                sda: false
            }),
            Some(Failure::BusStuck {
                scl_low: true,
                sda_low: true
            })
        );
    }
}
