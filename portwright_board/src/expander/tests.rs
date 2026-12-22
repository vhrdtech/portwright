use super::*;
use core::cell::RefCell;

/// How long RESET_N of the simulated board takes to a high level, us (100K and 200 nF).
const SIM_RISE_US: u32 = 20_000;

/// What the simulated expander does with a byte's clocks.
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    /// Receives byte `index` of a transfer.
    Receive {
        index: u8,
        bits: u8,
        byte: u8,
    },
    Ack {
        index: u8,
        read: bool,
    },
    Send {
        bits: u8,
        byte: u8,
    },
    Ignore,
}

/// A TCA6408A on simulated lines, the hub's reset line and a clock that the half periods move.
struct Sim {
    now_us: u32,
    supply: bool,
    scl_released: bool,
    sda_released: bool,
    /// Something else holds the line low.
    scl_short: bool,
    sda_short: bool,
    /// SDA pulled low by the expander.
    chip_low: bool,
    phase: Phase,
    register: u8,
    regs: [u8; 4],
    /// The pins as something outside drives them, where the expander does not.
    pins: u8,
    /// Driven pins that something holds at the other level.
    forced: u8,
    /// Transfers the expander still answers, then it does not.
    answers: u32,
    /// Register writes in order.
    writes: log::Log,
    reset_held: bool,
    released_us: Option<u32>,
    /// `now_us` of the last change of `VBUS_HDR_EN` to low.
    header_off_us: Option<u32>,
}

/// A short list of register writes without an allocator.
mod log {
    #[derive(Default)]
    pub struct Log {
        items: [(u8, u8); 32],
        len: usize,
    }

    impl Log {
        pub fn push(&mut self, reg: u8, value: u8) {
            self.items[self.len % 32] = (reg, value);
            self.len += 1;
        }
        pub fn take(&mut self) -> ([(u8, u8); 32], usize) {
            let out = (self.items, self.len);
            *self = Self::default();
            out
        }
    }
}

impl Sim {
    fn new() -> Self {
        Self {
            now_us: u32::MAX - 40_000, // wraps early in every test
            supply: false,
            scl_released: false,
            sda_released: false,
            scl_short: false,
            sda_short: false,
            chip_low: false,
            phase: Phase::Idle,
            register: 0,
            regs: [0, 0xFF, 0, 0xFF],
            pins: P4_FLT_N | P5_SBU_OD_EN | P6_VIO_DISCH,
            forced: 0,
            answers: u32::MAX,
            writes: log::Log::default(),
            reset_held: false,
            released_us: None,
            header_off_us: None,
        }
    }

    /// What a reset by NRST does to the expander.
    fn reset_chip(&mut self) {
        self.regs = [0, 0xFF, 0, 0xFF];
        self.phase = Phase::Idle;
        self.chip_low = false;
    }

    fn scl(&self) -> bool {
        self.supply && self.scl_released && !self.scl_short
    }

    fn sda(&self) -> bool {
        self.supply && self.sda_released && !self.sda_short && !self.chip_low
    }

    fn levels(&self) -> u8 {
        let driven = !self.regs[3];
        (self.regs[1] ^ self.forced) & driven | self.pins & !driven
    }

    fn reset_is_high(&self) -> bool {
        !self.reset_held
            && self
                .released_us
                .is_none_or(|t| self.now_us.wrapping_sub(t) >= SIM_RISE_US)
    }

    fn check_strap(&self) {
        assert!(
            !self.supply || self.reset_held || self.reset_is_high(),
            "HUB_I2C_EN high while RESET_N rises"
        );
    }

    fn write(&mut self, value: u8) {
        let before = self.levels();
        self.regs[usize::from(self.register & 3)] = value;
        self.writes.push(self.register, value);
        let driven = !self.regs[3];
        assert_eq!(driven & P4_FLT_N, 0, "~FLT driven");
        assert_eq!(
            driven & self.regs[1] & P5_SBU_OD_EN,
            0,
            "SBU_OD_EN driven high"
        );
        if before & P1_VBUS_HDR_EN != 0 && self.levels() & P1_VBUS_HDR_EN == 0 {
            self.header_off_us = Some(self.now_us);
        }
    }

    fn lines_changed(&mut self, scl_was: bool, sda_was: bool) {
        let (scl, sda) = (self.scl(), self.sda());
        if scl && scl_was && sda != sda_was {
            if sda {
                self.phase = Phase::Idle;
            } else {
                self.phase = Phase::Receive {
                    index: 0,
                    bits: 0,
                    byte: 0,
                };
            }
        } else if scl && !scl_was {
            self.phase = match self.phase {
                Phase::Receive { index, bits, byte } if bits < 8 => Phase::Receive {
                    index,
                    bits: bits + 1,
                    byte: byte << 1 | u8::from(sda),
                },
                other => other,
            };
        } else if !scl && scl_was {
            self.clock_fell();
        }
    }

    fn clock_fell(&mut self) {
        match self.phase {
            Phase::Receive {
                index,
                bits: 8,
                byte,
            } => {
                let known = match index {
                    0 => {
                        let mine = byte >> 1 == ADDRESS && self.answers > 0;
                        if mine {
                            self.answers -= 1;
                        }
                        mine
                    }
                    1 => {
                        self.register = byte;
                        true
                    }
                    _ => {
                        self.write(byte);
                        true
                    }
                };
                self.chip_low = known;
                self.phase = if known {
                    Phase::Ack {
                        index,
                        read: index == 0 && byte & 1 == 1,
                    }
                } else {
                    Phase::Ignore
                };
            }
            Phase::Ack { read: true, .. } => {
                let byte = match self.register {
                    0 => self.levels(),
                    r => self.regs[usize::from(r & 3)],
                };
                self.phase = Phase::Send { bits: 1, byte };
                self.chip_low = byte & 0x80 == 0;
            }
            Phase::Ack { index, .. } => {
                self.chip_low = false;
                self.phase = Phase::Receive {
                    index: index + 1,
                    bits: 0,
                    byte: 0,
                };
            }
            Phase::Send { bits, byte } if bits < 8 => {
                self.chip_low = byte << bits & 0x80 == 0;
                self.phase = Phase::Send {
                    bits: bits + 1,
                    byte,
                };
            }
            Phase::Send { .. } => {
                self.chip_low = false;
                self.phase = Phase::Ignore;
            }
            _ => {}
        }
    }

    fn change(&mut self, f: impl FnOnce(&mut Self)) {
        let was = (self.scl(), self.sda());
        f(self);
        self.lines_changed(was.0, was.1);
        self.check_strap();
    }
}

impl Lines for &RefCell<Sim> {
    fn set_scl(&mut self, released: bool) {
        self.borrow_mut().change(|s| s.scl_released = released);
    }
    fn set_sda(&mut self, released: bool) {
        self.borrow_mut().change(|s| s.sda_released = released);
    }
    fn scl_is_high(&self) -> bool {
        self.borrow().scl()
    }
    fn sda_is_high(&self) -> bool {
        self.borrow().sda()
    }
    fn half_period(&mut self) {
        let mut s = self.borrow_mut();
        s.now_us = s.now_us.wrapping_add(5);
        s.check_strap();
    }
}

impl Board for &RefCell<Sim> {
    fn set_bus_supply(&mut self, on: bool) {
        self.borrow_mut().change(|s| s.supply = on);
    }
    fn hold_hub_reset(&mut self, held: bool) {
        self.borrow_mut().change(|s| {
            if s.reset_held && !held {
                s.released_us = Some(s.now_us);
            }
            s.reset_held = held;
        });
    }
    fn hub_reset_is_high(&self) -> bool {
        self.borrow().reset_is_high()
    }
    fn now_us(&self) -> u32 {
        self.borrow().now_us
    }
}

type Dut<'a> = Expander<&'a RefCell<Sim>>;

fn pass(sim: &RefCell<Sim>, us: u32) {
    let mut s = sim.borrow_mut();
    s.now_us = s.now_us.wrapping_add(us);
}

/// Steps until something other than [`Outcome::Waiting`] happens.
fn run(sim: &RefCell<Sim>, e: &mut Dut<'_>, want: Outputs) -> Step {
    for _ in 0..100 {
        let step = e.step(want);
        assert!(!sim.borrow().supply, "HUB_I2C_EN left high after a step");
        if step.outcome != Outcome::Waiting {
            return step;
        }
        pass(sim, step.again_us);
    }
    panic!("no transfer in 100 steps");
}

fn up(sim: &RefCell<Sim>) -> Dut<'_> {
    let mut e = Expander::new(sim, true);
    let step = run(sim, &mut e, Outputs::SAFE);
    assert_eq!(step.outcome, Outcome::Found);
    e
}

const HEADER_ON: Outputs = Outputs {
    header_vbus: true,
    ..Outputs::SAFE
};
const RELAY_ON: Outputs = Outputs {
    relay: true,
    ..Outputs::SAFE
};

#[test]
fn safe_outputs_match_the_pulls_of_the_board() {
    let r = Outputs::SAFE.registers();
    assert_eq!((r.output, r.config), (0b0100_0000, 0b0001_0000));
}

#[test]
fn each_function_has_its_pin() {
    let sbu = |f: fn(&mut SbuOutputs)| {
        let mut out = Outputs::SAFE;
        f(&mut out.sbu);
        out.registers()
    };
    let safe = Outputs::SAFE.registers();
    assert_eq!(RELAY_ON.registers().output ^ safe.output, 1 << 0);
    assert_eq!(HEADER_ON.registers().output ^ safe.output, 1 << 1);
    let cut = Outputs {
        data_cut: true,
        ..Outputs::SAFE
    };
    assert_eq!(cut.registers().output ^ safe.output, 1 << 3);
    assert_eq!(sbu(|s| s.to_usb = true).output ^ safe.output, 1 << 2);
    let charged = Outputs {
        vio_discharge: false,
        ..Outputs::SAFE
    };
    assert_eq!(charged.registers().output ^ safe.output, 1 << 6);
    assert_eq!(sbu(|s| s.pull_ups = true).output ^ safe.output, 1 << 7);
}

#[test]
fn open_drain_enable_is_an_input_never_a_high_output() {
    let mut out = Outputs::SAFE;
    out.sbu.open_drain = SbuOpenDrain::Enabled;
    let r = out.registers();
    assert_eq!(r.config & P5_SBU_OD_EN, P5_SBU_OD_EN);
    assert_eq!(r.output & P5_SBU_OD_EN, 0);
}

#[test]
fn output_register_goes_out_before_the_direction() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    let (writes, _) = sim.borrow_mut().writes.take();
    assert_eq!(writes[..3], [(1, 0x40), (3, 0x10), (2, 0)]);
    assert_eq!(run(&sim, &mut e, RELAY_ON).outcome, Outcome::Settled);
    let (writes, len) = sim.borrow_mut().writes.take();
    assert_eq!((&writes[..2], len), (&[(1, 0x41), (3, 0x10)][..], 2));
}

#[test]
fn cold_start_holds_the_hub_then_waits_for_its_reset_to_rise() {
    let sim = RefCell::new(Sim::new());
    let t0 = sim.borrow().now_us;
    let mut e = Expander::new(&sim, true);
    assert!(e.holds_hub());
    pass(&sim, e.step(Outputs::SAFE).again_us);
    assert_eq!(e.step(Outputs::SAFE).outcome, Outcome::Waiting);
    assert!(!e.holds_hub());
    run(&sim, &mut e, Outputs::SAFE);
    let took_us = sim.borrow().now_us.wrapping_sub(t0);
    assert!(
        took_us >= RESET_LOW_US + SIM_RISE_US + RESET_RISE_US - RESET_SAMPLE_US,
        "{took_us}"
    );
}

#[test]
fn warm_start_leaves_the_hub_running() {
    let sim = RefCell::new(Sim::new());
    let mut e = Expander::new(&sim, false);
    assert!(!e.holds_hub());
    assert_eq!(run(&sim, &mut e, Outputs::SAFE).outcome, Outcome::Found);
    assert_eq!(sim.borrow().released_us, None);
}

#[test]
fn hub_reset_from_outside_stops_the_transfers() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    // the supervisor of the hub's rail pulls RESET_N low and lets go
    let now_us = sim.borrow().now_us;
    sim.borrow_mut().released_us = Some(now_us);
    let step = e.step(RELAY_ON);
    assert_eq!(step.outcome, Outcome::Waiting);
    assert_eq!(run(&sim, &mut e, RELAY_ON).outcome, Outcome::Settled);
}

#[test]
fn fault_input_is_polled() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    assert!(!e.fault());
    sim.borrow_mut().pins &= !P4_FLT_N;
    let step = e.step(Outputs::SAFE);
    assert_eq!(
        (step.outcome, step.again_us),
        (Outcome::Settled, FAULT_POLL_US)
    );
    assert!(e.fault());
    sim.borrow_mut().pins |= P4_FLT_N;
    e.step(Outputs::SAFE);
    assert!(!e.fault());
}

#[test]
fn every_failed_try_is_counted() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    sim.borrow_mut().sda_short = true;
    let step = e.step(Outputs::SAFE);
    assert_eq!(step.outcome, Outcome::Lost(BusError::SdaLow.into()));
    assert_eq!(step.errors, 2 * TRIES_MAX);
    sim.borrow_mut().sda_short = false;
    assert_eq!(run(&sim, &mut e, Outputs::SAFE).outcome, Outcome::Found);
}

#[test]
fn a_device_stuck_in_a_byte_is_clocked_free() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    {
        let mut s = sim.borrow_mut();
        s.phase = Phase::Send { bits: 3, byte: 0 };
        s.chip_low = true;
    }
    let step = e.step(RELAY_ON);
    assert_eq!((step.outcome, step.errors), (Outcome::Settled, 1));
    assert_eq!(sim.borrow().levels() & P0_RELAY_EN, P0_RELAY_EN);
}

#[test]
fn a_dead_bus_with_a_switch_on_asks_for_a_reset() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    run(&sim, &mut e, HEADER_ON);
    sim.borrow_mut().scl_short = true;
    let step = e.step(HEADER_ON);
    assert_eq!(step.outcome, Outcome::Stuck(BusError::SclLow.into()));
    assert!(!e.is_up());
}

#[test]
fn a_dead_bus_with_everything_off_is_only_down() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    sim.borrow_mut().answers = 0;
    let step = e.step(Outputs::SAFE);
    assert_eq!(step.outcome, Outcome::Lost(BusError::NoAck.into()));
    assert_eq!(step.again_us, RETRY_US);
    assert!(!e.is_up() && !e.fault());
    // left alone until the retry is due, whatever is wanted
    let step = e.step(RELAY_ON);
    assert_eq!(step.outcome, Outcome::Waiting);
    pass(&sim, step.again_us);
    assert_eq!(
        e.step(RELAY_ON).outcome,
        Outcome::Down(BusError::NoAck.into())
    );
    sim.borrow_mut().answers = u32::MAX;
    pass(&sim, RETRY_US);
    assert_eq!(e.step(RELAY_ON).outcome, Outcome::Found);
    assert_eq!(sim.borrow().levels() & P0_RELAY_EN, 0);
}

#[test]
fn a_write_cut_short_may_have_switched_on() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    // the output register gets through, nothing after it
    sim.borrow_mut().answers = 1;
    assert_eq!(
        e.step(RELAY_ON).outcome,
        Outcome::Stuck(BusError::NoAck.into())
    );
}

#[test]
fn an_expander_that_reset_itself_is_noticed_and_stays_off() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    run(&sim, &mut e, HEADER_ON);
    sim.borrow_mut().reset_chip();
    let step = e.step(HEADER_ON);
    assert_eq!(step.outcome, Outcome::Lost(ExpanderError::Readback));
    assert!(e.is_up());
    assert_eq!(sim.borrow().levels() & P1_VBUS_HDR_EN, 0);
}

#[test]
fn a_line_held_at_the_other_level_switches_everything_off() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    sim.borrow_mut().forced = P0_RELAY_EN;
    assert_eq!(
        e.step(HEADER_ON).outcome,
        Outcome::Stuck(ExpanderError::Readback)
    );
    assert_eq!(sim.borrow().regs[1], Outputs::SAFE.registers().output);
}

#[test]
fn header_vbus_goes_off_during_a_hub_reset() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    run(&sim, &mut e, HEADER_ON);
    e.reset_hub();
    pass(&sim, e.step(HEADER_ON).again_us);
    pass(&sim, e.step(HEADER_ON).again_us);
    assert!(!e.holds_hub() && !sim.borrow().reset_is_high());
    let t0 = sim.borrow().now_us;
    let step = run(&sim, &mut e, Outputs::SAFE);
    assert_eq!(step.outcome, Outcome::Settled);
    let off_us = sim.borrow().header_off_us.unwrap().wrapping_sub(t0);
    assert!(off_us <= RESET_LOW_US + 400, "{off_us}");
    // and the hub comes up afterwards
    assert!(!e.holds_hub());
    pass(&sim, 2 * RESET_RISE_US);
    assert!(sim.borrow().reset_is_high());
}

#[test]
fn switching_on_waits_for_the_hub() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    e.reset_hub();
    let t0 = sim.borrow().now_us;
    assert_eq!(run(&sim, &mut e, HEADER_ON).outcome, Outcome::Settled);
    assert!(sim.borrow().now_us.wrapping_sub(t0) > SIM_RISE_US);
}

/// The figures the firmware's documentation gives for the header guard.
#[test]
fn header_vbus_off_takes_a_bounded_time() {
    let sim = RefCell::new(Sim::new());
    let mut e = up(&sim);
    run(&sim, &mut e, HEADER_ON);
    let t0 = sim.borrow().now_us;
    e.step(Outputs::SAFE);
    let first_us = sim.borrow().header_off_us.unwrap().wrapping_sub(t0);
    let whole_us = sim.borrow().now_us.wrapping_sub(t0);
    assert!(first_us <= 320, "{first_us}");
    assert!(whole_us <= 1_050, "{whole_us}");

    // every try fails at its last transfer: the longest way to a reset
    run(&sim, &mut e, HEADER_ON);
    sim.borrow_mut().forced = P0_RELAY_EN;
    let t0 = sim.borrow().now_us;
    let step = e.step(HEADER_ON);
    assert!(matches!(step.outcome, Outcome::Stuck(_)));
    let stuck_us = sim.borrow().now_us.wrapping_sub(t0);
    assert!(stuck_us <= 7_000, "{stuck_us}");
}
