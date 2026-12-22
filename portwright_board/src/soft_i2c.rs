//! A bit-banged I2C master for the internal bus on PC14 (SCL) / PC15 (SDA), shared by the TCA6408A expander and the
//! USB hub's SMBus (notes_b153b.md N9). Both lines are open drain: a line is released or pulled low, never driven
//! high.
//!
//! Every wait is bounded, so a shorted or missing bus ends a transfer with a [`BusError`]. An interrupt in the middle of
//! a transfer only stretches the clock.

/// The two bus lines and the bit clock.
pub trait Lines {
    /// Releases SCL (`true`) or pulls it low.
    fn set_scl(&mut self, released: bool);
    /// Releases SDA (`true`) or pulls it low.
    fn set_sda(&mut self, released: bool);
    fn scl_is_high(&self) -> bool;
    fn sda_is_high(&self) -> bool;
    /// Waits half a clock period: 5 us or more, the standard mode's 100 kHz (the hub's limit, and every set-up and
    /// hold time of the expander's standard mode, 4.7 us at most).
    fn half_period(&mut self);
}

/// Why a transfer failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BusError {
    /// The device did not acknowledge its address or a byte.
    NoAck,
    /// SCL stays low when released.
    SclLow,
    /// SDA stays low when released.
    SdaLow,
}

/// How many half periods SCL may stay low after its release. The expander never stretches the clock and the line rises
/// within 1 us, so a longer low is a fault of the bus.
const SCL_RISE_HALF_PERIODS_MAX: u8 = 10;

/// Clocks that free SDA from a device stopped in the middle of a byte: its 8 bits and the acknowledge.
const CLEAR_CLOCKS_MAX: u8 = 9;

fn release_scl(l: &mut impl Lines) -> Result<(), BusError> {
    l.set_scl(true);
    for _ in 0..SCL_RISE_HALF_PERIODS_MAX {
        if l.scl_is_high() {
            return Ok(());
        }
        l.half_period();
    }
    Err(BusError::SclLow)
}

/// A start from an idle bus, or a repeated one with SCL low.
fn start(l: &mut impl Lines) -> Result<(), BusError> {
    l.set_sda(true);
    l.half_period();
    release_scl(l)?;
    l.half_period();
    if !l.sda_is_high() {
        return Err(BusError::SdaLow);
    }
    l.set_sda(false);
    l.half_period();
    l.set_scl(false);
    Ok(())
}

fn stop(l: &mut impl Lines) -> Result<(), BusError> {
    l.set_scl(false);
    l.set_sda(false);
    l.half_period();
    release_scl(l)?;
    l.half_period();
    l.set_sda(true);
    l.half_period();
    if l.sda_is_high() {
        Ok(())
    } else {
        Err(BusError::SdaLow)
    }
}

/// One clock with SDA released (`true`) or low; returns SDA as it was while SCL was high.
fn bit(l: &mut impl Lines, released: bool) -> Result<bool, BusError> {
    l.set_sda(released);
    l.half_period();
    release_scl(l)?;
    l.half_period();
    let high = l.sda_is_high();
    l.set_scl(false);
    Ok(high)
}

fn write_byte(l: &mut impl Lines, byte: u8) -> Result<(), BusError> {
    for i in (0..8).rev() {
        let one = byte >> i & 1 == 1;
        if one && !bit(l, true)? {
            return Err(BusError::SdaLow);
        } else if !one {
            bit(l, false)?;
        }
    }
    if bit(l, true)? {
        Err(BusError::NoAck)
    } else {
        Ok(())
    }
}

/// Reads one byte and answers it with a NACK: the last of the transfer.
fn read_last_byte(l: &mut impl Lines) -> Result<u8, BusError> {
    let mut byte = 0;
    for _ in 0..8 {
        byte = byte << 1 | u8::from(bit(l, true)?);
    }
    bit(l, true)?;
    Ok(byte)
}

/// Ends a transfer with a stop, also a failed one, and returns its first error.
fn finish<T>(l: &mut impl Lines, result: Result<T, BusError>) -> Result<T, BusError> {
    let stopped = stop(l);
    let value = result?;
    stopped?;
    Ok(value)
}

/// Writes `value` to `register` of the device at the 7-bit `address`: 29 clocks.
pub fn write_register(
    l: &mut impl Lines,
    address: u8,
    register: u8,
    value: u8,
) -> Result<(), BusError> {
    let sent = start(l).and_then(|()| {
        write_byte(l, address << 1)?;
        write_byte(l, register)?;
        write_byte(l, value)
    });
    finish(l, sent)
}

/// Reads `register` of the device at the 7-bit `address`: 39 clocks.
pub fn read_register(l: &mut impl Lines, address: u8, register: u8) -> Result<u8, BusError> {
    let read = start(l).and_then(|()| {
        write_byte(l, address << 1)?;
        write_byte(l, register)?;
        start(l)?;
        write_byte(l, address << 1 | 1)?;
        read_last_byte(l)
    });
    finish(l, read)
}

/// Clocks SDA free after a transfer that was cut short, and ends with a stop.
pub fn clear(l: &mut impl Lines) -> Result<(), BusError> {
    for _ in 0..CLEAR_CLOCKS_MAX {
        l.set_scl(false);
        if bit(l, true)? {
            break;
        }
    }
    stop(l)
}
