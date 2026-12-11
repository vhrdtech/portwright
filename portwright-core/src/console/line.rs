//! The line settings of a UART as people write them: `115200 8N1`. The CLI's `--baud` / `--framing` and
//! `settings set uart_plug`, and the bindings' `open(baud, framing)` read them here.

use ww_uart::{DataBits, Parity, StopBits};

/// Data bits, parity and stop bits, written `8N1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Framing {
    pub data_bits: DataBits,
    pub parity: Parity,
    pub stop_bits: StopBits,
}

impl Framing {
    /// Sets these on `config`.
    pub fn apply(self, config: &mut ww_uart::UartConfig) {
        config.data_bits = self.data_bits;
        config.parity = self.parity;
        config.stop_bits = self.stop_bits;
    }
}

/// A line setting that does not parse; the message names the part and what it should be.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LineError(String);

/// Parses `8N1`: data bits 5-9, parity N, O or E (any case), stop bits 1 or 2.
pub fn parse_framing(framing: &str) -> Result<Framing, LineError> {
    let mut chars = framing.chars();
    let data_bits = match chars.next() {
        Some('5') => DataBits::Five,
        Some('6') => DataBits::Six,
        Some('7') => DataBits::Seven,
        Some('8') => DataBits::Eight,
        Some('9') => DataBits::Nine,
        _ => return Err(LineError(format!("{framing}: data bits must be 5-9"))),
    };
    let parity = match chars.next() {
        Some('N' | 'n') => Parity::None,
        Some('O' | 'o') => Parity::Odd,
        Some('E' | 'e') => Parity::Even,
        _ => return Err(LineError(format!("{framing}: parity must be N, O or E"))),
    };
    let stop_bits = match chars.next() {
        Some('1') => StopBits::Stop1,
        Some('2') => StopBits::Stop2,
        _ => return Err(LineError(format!("{framing}: stop bits must be 1 or 2"))),
    };
    if chars.next().is_some() {
        return Err(LineError(format!(
            "{framing}: expected BITSPARITYSTOP, e.g. 8N1"
        )));
    }
    Ok(Framing {
        data_bits,
        parity,
        stop_bits,
    })
}

/// Parses a baud rate.
pub fn parse_baud(baud: &str) -> Result<u32, LineError> {
    baud.parse()
        .map_err(|_| LineError(format!("{baud}: not a baud rate")))
}

/// Parses `115200 8N1`, the baud rate and the framing.
pub fn parse_line(value: &str) -> Result<(u32, Framing), LineError> {
    let usage = || {
        LineError(format!(
            "{value}: expected \"BAUD BITSPARITYSTOP\", e.g. \"115200 8N1\""
        ))
    };
    let mut parts = value.split_whitespace();
    let baud = parts.next().ok_or_else(usage)?;
    let framing = parts.next().ok_or_else(usage)?;
    if parts.next().is_some() {
        return Err(usage());
    }
    Ok((parse_baud(baud)?, parse_framing(framing)?))
}

/// Parses `115200` or `115200 8N1`: the baud rate, and the framing when given.
pub fn parse_baud_and_framing(value: &str) -> Result<(u32, Option<Framing>), LineError> {
    let mut parts = value.split_whitespace();
    let baud = parts.next().ok_or_else(|| {
        LineError(format!(
            "{value:?}: expected \"BAUD\" or \"BAUD BITSPARITYSTOP\""
        ))
    })?;
    if parts.clone().nth(1).is_some() {
        return Err(LineError(format!(
            "{value}: expected \"BAUD\" or \"BAUD BITSPARITYSTOP\", e.g. \"115200 8N1\""
        )));
    }
    Ok((
        parse_baud(baud)?,
        parts.next().map(parse_framing).transpose()?,
    ))
}

/// 115200 8N1 in line mode; `prevent_back_feed` holds TX until the device on the other end is powered.
pub fn default_line(prevent_back_feed: bool) -> ww_uart::UartConfig {
    ww_uart::UartConfig {
        baud_rate: ww_si::Baud::new(ww_si::Prefix::Unit, 115_200u32),
        data_bits: DataBits::Eight,
        parity: Parity::None,
        stop_bits: StopBits::Stop1,
        mode: ww_uart::Mode::Asynchronous,
        prevent_back_feed,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_framing_parse() {
        let (baud, f) = parse_line("9600 7e2").unwrap();
        assert_eq!(baud, 9600);
        assert_eq!(
            f,
            Framing {
                data_bits: DataBits::Seven,
                parity: Parity::Even,
                stop_bits: StopBits::Stop2,
            }
        );
        assert!(parse_line("115200").is_err(), "missing framing");
        assert!(parse_line("115200 8N1 extra").is_err(), "extra token");
        assert!(parse_framing("4N1").is_err(), "bad data bits");
        assert!(parse_framing("8X1").is_err(), "bad parity");
        assert!(parse_framing("8N3").is_err(), "bad stop bits");
        assert!(parse_framing("8N1x").is_err(), "trailing");
    }

    #[test]
    fn baud_with_framing_or_without() {
        assert_eq!(parse_baud_and_framing("921600").unwrap(), (921_600, None));
        let (baud, f) = parse_baud_and_framing("115200 8O1").unwrap();
        assert_eq!(baud, 115_200);
        assert_eq!(f.unwrap().parity, Parity::Odd);
        assert!(parse_baud_and_framing("").is_err());
        assert!(parse_baud_and_framing("fast").is_err());
        assert!(parse_baud_and_framing("115200 8N1 x").is_err());
    }
}
