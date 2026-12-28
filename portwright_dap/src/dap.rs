//! The CMSIS-DAP command processor of the SWD host (FW-89): what each request does on the wire and answers.
//!
//! It is async: [`Host::pace`] runs between two accesses, so a long block transfer or a target that keeps answering
//! WAIT leaves the CPU to the other tasks, and ends when the session does. Everything runs against the [`Host`]
//! trait, the firmware's pins or a test's target.
//!
//! The probe has SWD and nothing else. `DAP_Info` says so, and every other command (JTAG, SWO, UART, queued and
//! atomic commands, vendor commands) gets [`INVALID`], the answer of the specification to a command a probe does not
//! have.
//!
//! The commands on the wire work only in a session, from a `DAP_Connect` to its end. After `sbu.release` a debugger
//! that goes on gets protocol errors until it connects again: it must not drive a device that lost its power.

/// The answer to a command this probe does not have, one byte in the place of the command.
pub const INVALID: u8 = 0xFF;
/// A command's status byte.
const OK: u8 = 0x00;
const ERROR: u8 = 0xFF;

/// The last acknowledge in the answer to `DAP_Transfer` and `DAP_TransferBlock`.
const ACK_OK: u8 = 0x01;
const ACK_WAIT: u8 = 0x02;
const ACK_FAULT: u8 = 0x04;
/// No acknowledge, a wrong parity or no line to clock: the protocol error bit, and all ones for the acknowledge.
const ACK_PROTOCOL: u8 = 0x0F;
/// The value did not match, besides the acknowledge.
const VALUE_MISMATCH: u8 = 0x10;

/// `DAP_Connect`'s port for SWD.
const PORT_SWD: u8 = 1;
/// The CMSIS-DAP version `DAP_Info` gives.
const PROTOCOL_VERSION: &str = "2.0.0";
/// The capabilities of `DAP_Info`: SWD, bit 0.
const CAPABILITIES: u8 = 0x01;
/// The longest wait of `DAP_SWJ_Pins`, us.
const PINS_WAIT_MAX_US: u32 = 3_000_000;
/// How long `DAP_SWJ_Pins` sleeps between two looks at the pins, us.
const PINS_POLL_US: u32 = 1_000;

/// The pins of `DAP_SWJ_Pins`.
const PIN_SWCLK: u8 = 1 << 0;
const PIN_SWDIO: u8 = 1 << 1;
const PIN_NRESET: u8 = 1 << 7;
/// How long DAP_ResetTarget holds the target in reset, and how long the released line then has to rise, us: enough for
/// an RC on the reset pin.
const RESET_US: u32 = 10_000;

/// One access to a DP or AP register, the low four bits of a transfer request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access(u8);

impl Access {
    /// DP RDBUFF, read: what the last AP read brought, once the AP is done.
    pub const RDBUFF: Self = Self(0b1110);
    /// DP ABORT, write.
    pub const ABORT: Self = Self(0b0000);

    const fn of(transfer: u8) -> Self {
        Self(transfer & 0x0F)
    }

    const fn is_ap(self) -> bool {
        self.0 & 1 != 0
    }

    pub const fn is_read(self) -> bool {
        self.0 & 2 != 0
    }

    /// The eight bits of the request on the wire, LSB first: start, the access, its parity, stop, park.
    pub const fn request(self) -> u8 {
        let parity = (self.0.count_ones() & 1) as u8;
        0x81 | (self.0 << 1) | (parity << 5)
    }
}

/// Why an access brought nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Wait,
    Fault,
    /// No or a broken acknowledge, a wrong parity, or no line to clock.
    Protocol,
}

impl Fault {
    /// From the three bits of an acknowledge, LSB first.
    pub const fn from_ack(ack: u32) -> Result<(), Self> {
        match ack {
            0b001 => Ok(()),
            0b010 => Err(Self::Wait),
            0b100 => Err(Self::Fault),
            _ => Err(Self::Protocol),
        }
    }

    const fn ack(self) -> u8 {
        match self {
            Self::Wait => ACK_WAIT,
            Self::Fault => ACK_FAULT,
            Self::Protocol => ACK_PROTOCOL,
        }
    }
}

/// How a command goes on, from [`Host::pace`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Go,
    /// The command took so long that the debugger is about to give up: no more retries.
    Late,
    /// The session ends: the lines are wanted back.
    Ended,
}

/// The lines have gone: VIO or the I/O expander failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone;

/// Who drives SWDIO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swdio {
    Host,
    Target,
}

/// The levels of the pins a debugger can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    pub swclk: bool,
    pub swdio: bool,
    /// High without a reset line.
    pub nreset: bool,
}

/// The wire and the session around it. The calls that are not async clock at most one access or 32 bits.
#[expect(
    async_fn_in_trait,
    reason = "one task runs it, nothing needs the futures to be Send"
)]
pub trait Host {
    /// Starts a session, `false` when it is refused. In one already it starts again.
    async fn connect(&mut self) -> bool;
    /// Ends the session and lets go of the lines.
    fn disconnect(&mut self);
    /// Whether a session runs.
    fn connected(&self) -> bool;
    /// SWCLK, `hz` at most.
    fn set_clock(&mut self, hz: u32);
    /// One access on the wire, with `idle` more clock cycles after it: what a read brought, 0 for a write of `data`.
    fn access(&mut self, access: Access, data: u32, idle: u8) -> Result<u32, Fault>;
    /// Clocks out the low `bits` (1 to 32) of `word`, LSB first.
    fn clock_out(&mut self, word: u32, bits: u32) -> Result<(), Gone>;
    /// Clocks in `bits` (1 to 32), LSB first, while [`Swdio::Target`] drives.
    fn clock_in(&mut self, bits: u32) -> Result<u32, Gone>;
    /// Turns SWDIO for [`clock_out`](Self::clock_out) or [`clock_in`](Self::clock_in).
    fn turn(&mut self, to: Swdio);
    /// Takes the target's reset line until the session ends. `false` without a session, on a port without that line,
    /// and while another function has its pin.
    fn take_reset(&mut self) -> bool;
    /// Sets the levels given. `nreset` high lets go of the line, and does nothing before [`take_reset`](Self::take_reset).
    fn set_levels(&mut self, swclk: Option<bool>, swdio: Option<bool>, nreset: Option<bool>);
    fn levels(&self) -> Levels;
    /// Between two accesses: lets other tasks run when it is time.
    async fn pace(&mut self) -> Pace;
    /// Sleeps `us` at least.
    async fn sleep(&mut self, us: u32) -> Pace;
}

/// A request read from its start; past its end every read is `None`.
struct Request<'a>(&'a [u8]);

impl<'a> Request<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
}

/// An answer. [`shape`](crate::shape) bounds it, so what does not fit is no answer to a request that got here: `None`,
/// which the host sees as an error.
struct Response<'a>(&'a mut crate::Packet);

impl Response<'_> {
    fn put(&mut self, bytes: &[u8]) -> Option<()> {
        self.0.extend_from_slice(bytes).ok()
    }

    /// Writes over what is there already.
    fn set<const N: usize>(&mut self, at: usize, bytes: [u8; N]) -> Option<()> {
        *self.0.get_mut(at..)?.first_chunk_mut()? = bytes;
        Some(())
    }

    /// A string of `DAP_Info`: its length with the terminating zero, then both.
    fn put_str(&mut self, s: &str) -> Option<()> {
        self.put(&[s.len() as u8 + 1])?;
        self.put(s.as_bytes())?;
        self.put(&[0])
    }

    /// Only `bytes`.
    fn replace(&mut self, bytes: &[u8]) -> Option<()> {
        self.0.clear();
        self.put(bytes)
    }
}

/// The processor with what a debugger configured.
#[derive(Clone, Debug)]
pub struct Dap {
    /// For `DAP_Info`: the firmware's version.
    firmware: &'static str,
    /// Clock cycles after an access, besides the host's own.
    idle: u8,
    wait_retries: u16,
    match_retries: u16,
    match_mask: u32,
}

impl Dap {
    pub const fn new(firmware: &'static str) -> Self {
        Self {
            firmware,
            idle: 0,
            wait_retries: 100,
            match_retries: 0,
            match_mask: u32::MAX,
        }
    }

    /// Runs one complete request and writes its answer to `response`, which stays empty for a command without one.
    pub async fn process(
        &mut self,
        host: &mut impl Host,
        request: &[u8],
        response: &mut crate::Packet,
    ) {
        response.clear();
        let mut q = Request(request);
        let Some(command) = q.u8() else {
            return;
        };
        let mut job = Job {
            dap: self,
            host,
            q,
            r: Response(response),
        };
        if job.run(command).await.is_none() {
            // the request is shorter than its own layout says, or the answer longer than a packet
            let fits = job.r.replace(&[command, ERROR]).is_some();
            debug_assert!(fits, "an empty answer has room for two bytes");
        }
    }
}

/// One request on its way. What the commands share is here once: an argument of an async function is kept twice in its
/// future, which is static memory in the firmware.
struct Job<'a, H> {
    dap: &'a mut Dap,
    host: &'a mut H,
    q: Request<'a>,
    r: Response<'a>,
}

impl<H: Host> Job<'_, H> {
    /// Runs `command` with the rest of its request: `None` when the request or the answer has the wrong length.
    async fn run(&mut self, command: u8) -> Option<()> {
        if !self.host.connected()
            && let Some(answer) = refusal(command)
        {
            return self.r.put(answer);
        }
        self.r.put(&[command])?;
        match command {
            0x00 => self.info(),
            // the status LED shows the board's state, not the debugger's
            0x01 => self.r.put(&[OK]),
            0x02 => self.connect().await,
            0x03 => {
                self.host.disconnect();
                self.r.put(&[OK])
            }
            0x04 => self.configure(),
            0x05 => self.transfer().await,
            0x06 => self.transfer_block().await,
            // DAP_TransferAbort has no answer: one request runs at a time, so there is nothing to abort
            0x07 => {
                self.r.0.clear();
                Some(())
            }
            0x08 => self.write_abort().await,
            0x09 => self.delay().await,
            0x0A => self.reset_target().await,
            0x10 => self.swj_pins().await,
            0x11 => self.swj_clock(),
            0x12 => self.swj_sequence().await,
            0x13 => self.swd_configure(),
            0x1D => self.swd_sequence().await,
            _ => self.r.replace(&[INVALID]),
        }
    }

    fn info(&mut self) -> Option<()> {
        match self.q.u8()? {
            0x04 => self.r.put_str(PROTOCOL_VERSION),
            0x09 => self.r.put_str(self.dap.firmware),
            0xF0 => self.r.put(&[1, CAPABILITIES]),
            // one request at a time
            0xFE => self.r.put(&[1, 1]),
            0xFF => {
                self.r.put(&[2])?;
                self.r.put(&(crate::DAP_PACKET_SIZE as u16).to_le_bytes())
            }
            // nothing to say: vendor, product and serial number are in the USB descriptors
            _ => self.r.put(&[0]),
        }
    }

    async fn connect(&mut self) -> Option<()> {
        // 0: the probe's default
        let swd = matches!(self.q.u8()?, 0 | PORT_SWD);
        let port = if swd && self.host.connect().await {
            PORT_SWD
        } else {
            0
        };
        self.r.put(&[port])
    }

    fn configure(&mut self) -> Option<()> {
        let (idle, wait, value) = (self.q.u8()?, self.q.u16()?, self.q.u16()?);
        (self.dap.idle, self.dap.wait_retries, self.dap.match_retries) = (idle, wait, value);
        self.r.put(&[OK])
    }

    /// One access, again after a WAIT as often as configured.
    async fn access(&mut self, access: Access, data: u32) -> Result<u32, Fault> {
        let mut retries = self.dap.wait_retries;
        loop {
            let pace = self.host.pace().await;
            if pace == Pace::Ended {
                return Err(Fault::Protocol);
            }
            match self.host.access(access, data, self.dap.idle) {
                Err(Fault::Wait) if retries > 0 && pace == Pace::Go => retries -= 1,
                done => return done,
            }
        }
    }

    /// A register's value: an AP answers a read with the one before, so its own is fetched from RDBUFF.
    async fn read(&mut self, access: Access) -> Result<u32, Fault> {
        let value = self.access(access, 0).await?;
        if access.is_ap() {
            self.access(Access::RDBUFF, 0).await
        } else {
            Ok(value)
        }
    }

    /// Reads until the value is `wanted` under the match mask: whether it was.
    async fn read_match(&mut self, access: Access, wanted: u32) -> Result<bool, Fault> {
        let mut retries = self.dap.match_retries;
        loop {
            if self.read(access).await? & self.dap.match_mask == wanted {
                return Ok(true);
            }
            if retries == 0 || self.host.pace().await != Pace::Go {
                return Ok(false);
            }
            retries -= 1;
        }
    }

    async fn transfer(&mut self) -> Option<()> {
        let (_index, count) = (self.q.u8()?, self.q.u8()?);
        // the transfers that went through and the last acknowledge, written at the end
        self.r.put(&[0, 0])?;
        let (mut done, mut ack) = (0u8, 0u8);
        let mut unconfirmed = false;
        for _ in 0..count {
            let transfer = self.q.u8()?;
            let access = Access::of(transfer);
            let (value_match, match_mask) = (transfer & 0x10 != 0, transfer & 0x20 != 0);
            let result = if access.is_read() && value_match {
                let wanted = self.q.u32()?;
                match self.read_match(access, wanted).await {
                    Ok(true) => Ok(()),
                    Ok(false) => {
                        ack = ACK_OK | VALUE_MISMATCH;
                        break;
                    }
                    Err(f) => Err(f),
                }
            } else if access.is_read() {
                match self.read(access).await {
                    Ok(value) => {
                        self.r.put(&value.to_le_bytes())?;
                        Ok(())
                    }
                    Err(f) => Err(f),
                }
            } else if match_mask {
                self.dap.match_mask = self.q.u32()?;
                Ok(())
            } else {
                unconfirmed = access.is_ap();
                let word = self.q.u32()?;
                self.access(access, word).await.map(|_| ())
            };
            match result {
                Ok(()) => ack = ACK_OK,
                Err(f) => {
                    ack = f.ack();
                    break;
                }
            }
            if access.is_read() {
                unconfirmed = false;
            }
            done += 1;
        }
        if ack == ACK_OK && unconfirmed {
            ack = self.confirm().await;
        }
        self.r.set(1, [done, ack])
    }

    /// Whether the AP took the last write, which it acknowledges only with the next access.
    async fn confirm(&mut self) -> u8 {
        match self.access(Access::RDBUFF, 0).await {
            Ok(_) => ACK_OK,
            Err(f) => f.ack(),
        }
    }

    async fn transfer_block(&mut self) -> Option<()> {
        let (_index, count, transfer) = (self.q.u8()?, self.q.u16()?, self.q.u8()?);
        let access = Access::of(transfer);
        self.r.put(&[0, 0, 0])?;
        let mut done = 0u16;
        let result = if access.is_read() {
            self.read_block(access, count, &mut done).await
        } else {
            self.write_block(access, count, &mut done).await
        };
        let ack = match result {
            Ok(()) if count == 0 => 0,
            Ok(()) if access.is_ap() && !access.is_read() => self.confirm().await,
            Ok(()) => ACK_OK,
            Err(f) => f.ack(),
        };
        let [lo, hi] = done.to_le_bytes();
        self.r.set(1, [lo, hi, ack])
    }

    /// `count` reads of one register. Each read of an AP brings the value of the one before, RDBUFF the last.
    async fn read_block(
        &mut self,
        access: Access,
        count: u16,
        done: &mut u16,
    ) -> Result<(), Fault> {
        if access.is_ap() && count > 0 {
            self.access(access, 0).await?;
        }
        while *done < count {
            let next = if access.is_ap() && *done + 1 == count {
                Access::RDBUFF
            } else {
                access
            };
            let value = self.access(next, 0).await?;
            // `shape` left room for all of them
            self.r.put(&value.to_le_bytes()).ok_or(Fault::Protocol)?;
            *done += 1;
        }
        Ok(())
    }

    async fn write_block(
        &mut self,
        access: Access,
        count: u16,
        done: &mut u16,
    ) -> Result<(), Fault> {
        while *done < count {
            // all there: `shape` counted them
            let word = self.q.u32().ok_or(Fault::Protocol)?;
            self.access(access, word).await?;
            *done += 1;
        }
        Ok(())
    }

    async fn write_abort(&mut self) -> Option<()> {
        let (_index, word) = (self.q.u8()?, self.q.u32()?);
        let ok = self.access(Access::ABORT, word).await.is_ok();
        self.r.put(&[status(ok)])
    }

    async fn delay(&mut self) -> Option<()> {
        let us = self.q.u16()?;
        self.host.sleep(u32::from(us)).await;
        self.r.put(&[OK])
    }

    /// Pulses the target's reset line where there is one. The second byte says whether that was done.
    async fn reset_target(&mut self) -> Option<()> {
        if !self.host.take_reset() {
            return self.r.put(&[OK, 0]);
        }
        for high in [false, true] {
            self.host.set_levels(None, None, Some(high));
            self.host.sleep(RESET_US).await;
        }
        let high = self.host.levels().nreset;
        self.r.put(&[status(high), 1])
    }

    /// Sets the pins selected and waits until they have their levels. nRESET reads high while the session has no reset
    /// line, so a debugger that waits for it to go low sees that it did not.
    async fn swj_pins(&mut self) -> Option<()> {
        let (output, select, wait_us) = (self.q.u8()?, self.q.u8()?, self.q.u32()?);
        let level = |pin: u8| (select & pin != 0).then_some(output & pin != 0);
        let mut nreset = level(PIN_NRESET);
        if nreset == Some(false) && !self.host.take_reset() {
            nreset = None;
        }
        self.host
            .set_levels(level(PIN_SWCLK), level(PIN_SWDIO), nreset);
        let read = |host: &_| {
            let l = Host::levels(host);
            (u8::from(l.nreset) * PIN_NRESET)
                | (u8::from(l.swclk) * PIN_SWCLK)
                | (u8::from(l.swdio) * PIN_SWDIO)
        };
        let mut left_us = wait_us.min(PINS_WAIT_MAX_US);
        let mut pins = read(self.host);
        while left_us > 0 && (pins ^ output) & select != 0 {
            let us = left_us.min(PINS_POLL_US);
            if self.host.sleep(us).await == Pace::Ended {
                break;
            }
            left_us -= us;
            pins = read(self.host);
        }
        self.r.put(&[pins])
    }

    fn swj_clock(&mut self) -> Option<()> {
        let hz = self.q.u32()?;
        if hz > 0 {
            self.host.set_clock(hz);
        }
        self.r.put(&[status(hz > 0)])
    }

    async fn swj_sequence(&mut self) -> Option<()> {
        let bits = match self.q.u8()? {
            0 => 256,
            n => u32::from(n),
        };
        let ok = self.clock_out(bits).await?;
        self.r.put(&[status(ok)])
    }

    /// Only one turnaround cycle and no data phase after WAIT and FAULT, what every debugger uses.
    fn swd_configure(&mut self) -> Option<()> {
        let config = self.q.u8()?;
        self.r.put(&[status(config & 0b111 == 0)])
    }

    async fn swd_sequence(&mut self) -> Option<()> {
        self.r.put(&[OK])?;
        let mut ok = true;
        let mut complete = Some(());
        for _ in 0..self.q.u8()? {
            let Some(info) = self.q.u8() else {
                complete = None;
                break;
            };
            let bits = match info & 0x3F {
                0 => 64,
                n => u32::from(n),
            };
            let went = if info & 0x80 != 0 {
                self.host.turn(Swdio::Target);
                self.clock_in(bits).await
            } else {
                self.host.turn(Swdio::Host);
                self.clock_out(bits).await
            };
            match went {
                Some(true) => {}
                Some(false) => {
                    ok = false;
                    break;
                }
                None => {
                    complete = None;
                    break;
                }
            }
        }
        // the host drives between two commands
        self.host.turn(Swdio::Host);
        if !ok {
            self.r.set(1, [ERROR])?;
        }
        complete
    }

    /// Clocks out `bits` of the request, padded to whole bytes there: whether the lines were there, `None` when the
    /// request is short.
    async fn clock_out(&mut self, bits: u32) -> Option<bool> {
        // all of it is there before the first bit goes out
        let mut data = Request(self.q.bytes(bits.div_ceil(8) as usize)?);
        let mut left = bits;
        while left > 0 {
            let n = left.min(32);
            let bytes = data.bytes(n.div_ceil(8) as usize)?;
            let word = bytes
                .iter()
                .rfold(0, |word, &byte| (word << 8) | u32::from(byte));
            if self.host.pace().await == Pace::Ended || self.host.clock_out(word, n).is_err() {
                return Some(false);
            }
            left -= n;
        }
        Some(true)
    }

    /// Clocks `bits` into the answer, padded to whole bytes: whether the lines were there, `None` when the answer is
    /// full.
    async fn clock_in(&mut self, bits: u32) -> Option<bool> {
        let mut left = bits;
        while left > 0 {
            let n = left.min(32);
            if self.host.pace().await == Pace::Ended {
                return Some(false);
            }
            let Ok(word) = self.host.clock_in(n) else {
                return Some(false);
            };
            for byte in word.to_le_bytes().iter().take(n.div_ceil(8) as usize) {
                self.r.put(core::slice::from_ref(byte))?;
            }
            left -= n;
        }
        Some(true)
    }
}

const fn status(ok: bool) -> u8 {
    if ok { OK } else { ERROR }
}

/// The answer to a command that needs a session while none runs, and to one of these whose request or answer was too
/// long: the command's own form of a failure. `None` for a command that works without a session.
pub fn refusal(command: u8) -> Option<&'static [u8]> {
    Some(match command {
        0x05 => &[0x05, 0, ACK_PROTOCOL],
        0x06 => &[0x06, 0, 0, ACK_PROTOCOL],
        0x08 => &[0x08, ERROR],
        // the pins, no status
        0x10 => &[0x10, PIN_NRESET],
        0x12 => &[0x12, ERROR],
        0x1D => &[0x1D, ERROR],
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
