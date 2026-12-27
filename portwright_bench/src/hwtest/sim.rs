//! A simulated jig with simulated boards: what `pw-hwtest run --simulated` and the tests run on. The board is a chip in
//! its ROM bootloader that becomes a mock dongle ([SimBoards]); [Model] is the electricity between it and the jig,
//! only as far as the steps look.
//!
//! Time passes only in [Site::wait]. The lever moves by itself: on every second look at it with nothing else asked in
//! between, as when the runner waits for it.

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use portwright_board::gpio::Bank;
use portwright_board::pins::{MODE_INPUT, MODE_OUTPUT, port_index};
use portwright_core::api::{
    CcPull, CcRole, DataPath, GpioPort, LedMode, McuPin, PdSource, SbuFunction, VbusState,
};
use portwright_core::first_flash::Boards;
use portwright_core::mock::blank::SimBoards;
use portwright_core::mock::{MockDevice, MockState, Outside, OutsideTarget, ResetCause};
use portwright_core::{DeviceEntry, Error, Result};
use ww_si::{Ampere, Prefix, Volt};

use super::Rig;
use super::jig::{
    CcEnd, CcPin, Colour, Connector, Contact, Drive, I2cTarget, Jig, JigError, JigInfo, JigResult,
    Line, Load, Node, PlugPin, Rail, RelayTest, RpLevel, Supply, SupplyReading, Trace, UsbPlace,
};
use crate::bringup::site::{HttpAnswer, HttpAsk, Later, Mbps, Site, UsbSeen};

/// USB path of the board's own hub, as [SimBoards] has it.
const HUB: &str = "3-2";

/// A pin of the extension connector: PA1 is J702.1.
const PD_IO: McuPin = McuPin {
    port: GpioPort::A,
    pin: 1,
};

/// One thing wrong with a simulated board or with the jig while it has that board.
#[derive(Clone, Copy, Debug)]
pub enum Fault {
    /// A node stays at this voltage whatever happens.
    Node(Node, f64),
    /// A line has this resistance to ground, `None` for open.
    Ohms(Line, Option<f64>),
    OpenContact(Contact),
    /// The board draws more than the supply gives.
    OverLimit,
    NotOnUsb,
    NoButton,
    HubSpeed(Mbps),
    /// The jig's USB device gets back this many bytes less than it sent.
    EchoLoses(usize),
    /// The receptacle's CC contacts do not reach the microcontroller.
    ReceptacleCcOpen,
    ProbeSilent,
    NoContract,
    /// Nothing of the jig reaches the plug's SBU lines.
    SbuOpen,
    /// Nothing of the jig reaches the header and extension lines.
    HeaderOpen,
    /// Current of every fault pulse, in mA.
    PulseMa(f64),
    /// A header line feeds the 3.3 V rail of a board that is off.
    FeedsBack,
    /// The plug does not power the board.
    PlugDiodeOpen,
    InhibitOpen,
    /// The board's meter never reads a negative current.
    MeterOneWay,
    /// The board's meter reads this many times the current.
    MeterGain(f64),
    RestartsWhenFed,
    RestartsOnOvervoltage,
    RedLedOff,
    /// The mock dongle itself is different from the start.
    Board(fn(&mut MockState)),
    /// The jig refuses this operation, by its name in [super::jig::OPERATIONS].
    Refuses(&'static str),
}

/// Everything the jig has on the board.
#[derive(Clone)]
struct Wires {
    /// By [Connector].
    supplies: [Option<Supply>; 2],
    /// By [Rail].
    loads: [Load; 4],
    drives: Vec<(Line, Drive)>,
    /// By [Connector].
    cc: [(CcPin, CcEnd); 2],
    usb: UsbPlace,
    target: Option<I2cTarget>,
    is_button_held: bool,
    is_switch_on: bool,
    is_reset_held: bool,
}

impl Wires {
    const fn off() -> Self {
        Wires {
            supplies: [None; 2],
            loads: [Load::Off; 4],
            drives: Vec::new(),
            cc: [(CcPin::Cc1, CcEnd::Open); 2],
            usb: UsbPlace::Nowhere,
            target: None,
            is_button_held: false,
            is_switch_on: false,
            is_reset_held: false,
        }
    }

    fn drive(&self, line: Line) -> Drive {
        let found = self.drives.iter().find(|(l, _)| *l == line);
        found.map_or(Drive::Open, |(_, drive)| *drive)
    }

    /// Voltage of a source on `line`.
    fn source_v(&self, line: Line) -> Option<f64> {
        match self.drive(line) {
            Drive::Source { volts, .. } => Some(volts),
            Drive::Open | Drive::DrawMa(_) => None,
        }
    }

    fn amps(&self, rail: Rail) -> f64 {
        match self.loads[rail as usize] {
            Load::Amps(a) => a,
            Load::Off | Load::Ohms10k => 0.0,
        }
    }
}

/// The electricity of one board in the jig, as it is now.
struct Model<'a> {
    wires: &'a Wires,
    s: &'a MockState,
    fault: Option<Fault>,
}

/// Lowest voltage behind the input diodes the board runs from.
const RUNS_FROM_V: f64 = 3.9;

impl Model<'_> {
    fn supply_v(&self, at: Connector) -> Option<f64> {
        self.wires.supplies[at as usize].map(|s| s.volts)
    }

    /// The switch between both VBUS conducts.
    fn is_plug_on(&self) -> bool {
        let is_inhibited = !matches!(self.fault, Some(Fault::InhibitOpen))
            && self.wires.source_v(Line::Inhibit).is_some_and(|v| v > 2.0);
        let is_on = self.s.plug_vbus == VbusState::On || self.contract_v().is_some();
        is_on && !is_inhibited && !self.wires.is_reset_held
    }

    /// Voltage of the connector `at`: its own supply, else what comes through the switch from the other one.
    fn vbus(&self, at: Connector) -> f64 {
        const SWITCH_OHM: f64 = 0.01;
        let (other, rail) = match at {
            Connector::Receptacle => (Connector::Plug, Rail::ReceptacleVbus),
            Connector::Plug => (Connector::Receptacle, Rail::PlugVbus),
        };
        self.supply_v(at).unwrap_or_else(|| {
            let from = self.supply_v(other).filter(|_| self.is_plug_on());
            from.map_or(0.0, |v| v - SWITCH_OHM * self.wires.amps(rail))
        })
    }

    /// Behind the input diodes.
    fn power_or_v(&self) -> f64 {
        const DIODE_V: f64 = 0.3;
        let plug = match self.fault {
            Some(Fault::PlugDiodeOpen) => 0.0,
            _ => self.vbus(Connector::Plug),
        };
        (self.vbus(Connector::Receptacle).max(plug) - DIODE_V).max(0.0)
    }

    fn is_powered(&self) -> bool {
        self.power_or_v() > RUNS_FROM_V
    }

    /// The microcontroller runs.
    fn runs(&self) -> bool {
        self.is_powered() && !self.wires.is_reset_held
    }

    /// The hub is on the computer's USB.
    fn has_usb(&self) -> bool {
        let is_dead = matches!(self.fault, Some(Fault::NotOnUsb));
        !is_dead && self.is_powered() && self.vbus(Connector::Receptacle) > RUNS_FROM_V
    }

    /// The hub's port the jig's USB device is on.
    fn device_port(&self) -> Option<u8> {
        let is_cut = self.runs() && self.s.plug_data != DataPath::Connected;
        let port = match self.wires.usb {
            UsbPlace::Plug if !is_cut => 2,
            UsbPlace::CutPads if is_cut => 2,
            UsbPlace::Header => 3,
            UsbPlace::Sbu if self.runs() && matches!(self.s.sbu_function, SbuFunction::Usb) => 4,
            _ => return None,
        };
        self.has_usb().then_some(port)
    }

    fn vio_v(&self) -> f64 {
        const OUTPUT_OHM: f64 = 0.5;
        if self.runs() && self.s.vio_mv != 0 {
            f64::from(self.s.vio_mv) / 1e3 - OUTPUT_OHM * self.wires.amps(Rail::Vio)
        } else {
            0.0
        }
    }

    /// What the board has on `line`: a voltage behind a resistance, `None` when it lets go.
    fn board_side(&self, line: Line) -> Option<(f64, f64)> {
        const DRIVER_OHM: f64 = 30.0;
        const PULL_UP_OHM: f64 = 2_200.0;
        if !self.runs() {
            return None;
        }
        let of_pin = |pin: McuPin, volts: f64| {
            let state = &self.s.pins[port_index(pin.port)][usize::from(pin.pin)];
            let level = if state.output { volts } else { 0.0 };
            (state.moder == MODE_OUTPUT).then_some((level, DRIVER_OHM))
        };
        match line {
            Line::Plug(pin @ (PlugPin::A8 | PlugPin::B8)) => {
                let vio = self.vio_v();
                match self.s.sbu_driven()[usize::from(pin == PlugPin::B8)] {
                    Some(is_high) => Some((if is_high { vio } else { 0.0 }, DRIVER_OHM)),
                    None if self.s.sbu_pull_ups() && vio > 0.0 => Some((vio, PULL_UP_OHM)),
                    None => None,
                }
            }
            Line::Header(h) => {
                let pin = Bank::Header.pin(u32::from(h))?;
                of_pin(pin.mcu, if pin.on_vio { self.vio_v() } else { 3.3 })
            }
            Line::PdIo => of_pin(PD_IO, 3.3),
            _ => None,
        }
    }

    fn line_v(&self, line: Line) -> f64 {
        match (self.wires.drive(line), self.board_side(line)) {
            (Drive::Source { volts, ohms }, Some((own, own_ohms))) => {
                (own * ohms + volts * own_ohms) / (ohms + own_ohms)
            }
            (Drive::Source { volts, .. }, None) => volts,
            (Drive::DrawMa(ma), Some((own, own_ohms))) => own - ma / 1e3 * own_ohms,
            (Drive::Open, Some((own, _))) => own,
            (Drive::Open | Drive::DrawMa(_), None) => 0.0,
        }
    }

    fn volts(&self, node: Node) -> f64 {
        /// Gate to source of a VBUS transistor that is on.
        const GATE_V: f64 = 4.7;
        if let Some(Fault::Node(at, volts)) = self.fault
            && at == node
        {
            return volts;
        }
        let input = self.vbus(Connector::Receptacle);
        let is_header_on = self.runs() && self.s.header_vbus == VbusState::On;
        let rail = |volts: f64| if self.is_powered() { volts } else { 0.0 };
        match node {
            Node::ReceptacleVbus => input,
            Node::PlugVbus | Node::PlugVbusSense => self.vbus(Connector::Plug),
            Node::HeaderVbus if is_header_on => input - 0.5 * self.wires.amps(Rail::HeaderVbus),
            Node::HeaderVbus => 0.0,
            Node::HeaderGate if is_header_on => input - GATE_V,
            Node::HeaderGate => input,
            Node::PowerOr => self.power_or_v(),
            Node::Rail3v8 => rail(3.8),
            Node::Rail3v3 => {
                let is_fed = matches!(self.fault, Some(Fault::FeedsBack))
                    && (0..=3).any(|h| self.wires.source_v(Line::Header(h)).is_some());
                if is_fed { 1.5 } else { rail(3.3) }
            }
            // half of the receptacle's, up to a clamp
            Node::HubVbusSense => (input / 2.0).min(3.6),
            Node::HubReset => rail(3.3),
            Node::Vio => self.vio_v(),
            Node::ChargePump if self.vio_v() > 0.0 => 5.7,
            Node::ChargePump => rail(3.5),
            Node::Line(line) => self.line_v(line),
        }
    }

    fn ohms(&self, line: Line) -> Option<f64> {
        const RD_OHM: f64 = 5_100.0;
        const RA_OHM: f64 = 1_100.0;
        if let Some(Fault::Ohms(at, ohms)) = self.fault
            && at == line
        {
            return ohms;
        }
        let plug_role = self.s.plug_cc_role();
        // without power the protection holds the Rd of a dead battery
        let has_rd = !self.is_powered() || (self.runs() && plug_role == CcRole::Rd);
        let has_ra = self.wires.source_v(Line::RaEnable).is_some_and(|v| v > 2.0);
        match line {
            Line::Plug(PlugPin::A5) => has_rd.then_some(RD_OHM),
            Line::Plug(PlugPin::B5) => has_ra.then_some(RA_OHM),
            _ => None,
        }
    }

    fn short_ua(&self, line: Line) -> f64 {
        let plug_role = self.s.plug_cc_role();
        match (line, plug_role) {
            (Line::Plug(PlugPin::A5), CcRole::Rp0A9) if self.runs() => 80.0,
            (Line::Plug(PlugPin::A5), CcRole::Rp1A5) if self.runs() => 180.0,
            (Line::Plug(PlugPin::A5), CcRole::Rp3A0) if self.runs() => 330.0,
            _ => 0.0,
        }
    }

    fn contract_v(&self) -> Option<f64> {
        let (_, end) = self.wires.cc[Connector::Plug as usize];
        let has_contract = end == CcEnd::PdSink
            && matches!(self.s.pd_source, PdSource::Source { .. })
            && !matches!(self.fault, Some(Fault::NoContract));
        has_contract.then_some(5.0)
    }

    /// Current through the switch, out of the plug.
    fn plug_amps(&self) -> f64 {
        if !self.is_plug_on() {
            return 0.0;
        }
        if self.supply_v(Connector::Receptacle).is_some() {
            return self.wires.amps(Rail::PlugVbus);
        }
        -self.wires.amps(Rail::ReceptacleVbus)
    }

    /// What the board's meter makes of the current.
    fn metered_amps(&self) -> f64 {
        let amps = self.plug_amps();
        match self.fault {
            Some(Fault::MeterOneWay) => amps.abs(),
            Some(Fault::MeterGain(gain)) => amps * gain,
            _ => amps,
        }
    }

    fn supply_reading(&self, at: Connector) -> SupplyReading {
        let Some(supply) = self.wires.supplies[at as usize] else {
            return SupplyReading {
                volts: self.vbus(at),
                amps: 0.0,
                is_limiting: false,
            };
        };
        if matches!(self.fault, Some(Fault::OverLimit)) {
            return SupplyReading {
                volts: supply.volts / 4.0,
                amps: supply.limit_a,
                is_limiting: true,
            };
        }
        // a watt or less for the board, and what the plug takes
        let amps = 0.3 / supply.volts + self.plug_amps().max(0.0);
        SupplyReading {
            volts: supply.volts,
            amps,
            is_limiting: amps > supply.limit_a,
        }
    }

    fn colour(&self) -> Colour {
        let light = |led: LedMode| {
            if self.runs() && led == LedMode::On {
                1.0
            } else {
                0.02
            }
        };
        let [power, status] = self.s.leds;
        let red = if matches!(self.fault, Some(Fault::RedLedOff)) {
            0.0
        } else {
            light(power)
        };
        Colour {
            red,
            green: light(status),
        }
    }

    /// The samples of `trace`, which its trigger has started.
    fn samples(&self, trace: &Trace) -> Vec<f64> {
        const RISE_S: f64 = 1e-3;
        const HUB_RESET_S: f64 = 20e-3;
        let end = self.volts(trace.node);
        let is_stuck = matches!(self.fault, Some(Fault::Node(at, _)) if at == trace.node);
        let start = match trace.node {
            _ if is_stuck => end,
            Node::HeaderGate => self.vbus(Connector::Receptacle),
            _ => 0.0,
        };
        let sample = |n: u32| {
            let t = trace.every.as_secs_f64() * f64::from(n);
            if trace.node == Node::HubReset {
                return if t < HUB_RESET_S { start } else { end };
            }
            start + (end - start) * (t / RISE_S).min(1.0)
        };
        (0u32..).take(trace.samples).map(sample).collect()
    }

    /// What the board's own inputs get.
    fn felt(&self) -> Felt {
        let mv = |line| {
            let volts = self.wires.source_v(line).unwrap_or(0.0);
            (volts * 1e3).round() as i32
        };
        let mut outside = Outside::default();
        let mut sbu_mv = None;
        if !matches!(self.fault, Some(Fault::SbuOpen)) {
            // a source below 0 V reads 0 V
            let lines = [PlugPin::A8, PlugPin::B8].map(|pin| mv(Line::Plug(pin)));
            sbu_mv = Some(lines.map(|mv| u16::try_from(mv).unwrap_or(0)));
            outside.i2c = self.wires.target.map(|t| OutsideTarget {
                address: t.address,
                byte: t.byte,
                is_swapped: t.is_swapped,
            });
        }
        let mut inputs = vec![];
        if !matches!(self.fault, Some(Fault::HeaderOpen)) {
            outside.h0_mv = mv(Line::Header(0));
            let header = (0u8..).zip(Bank::Header.pins());
            let header = header.map(|(h, pin)| (Line::Header(h), pin.mcu, pin.on_vio));
            for (line, pin, on_vio) in header.chain([(Line::PdIo, PD_IO, false)]) {
                let rail = if on_vio { self.vio_v() } else { 3.3 };
                if let Some(v) = self.wires.source_v(line) {
                    inputs.push((pin, v > rail / 2.0));
                }
            }
        }
        if let (pin, CcEnd::Rp(level)) = self.wires.cc[Connector::Receptacle as usize]
            && !matches!(self.fault, Some(Fault::ReceptacleCcOpen))
        {
            // TYPEC_VSTATE of a sink
            outside.ucpd1[pin as usize] = match level {
                RpLevel::Default => 1,
                RpLevel::A1_5 => 2,
                RpLevel::A3_0 => 3,
            };
        }
        let plug_pull = match self.wires.cc[Connector::Plug as usize] {
            (CcPin::Cc1, CcEnd::PdSink) => CcPull::Rd,
            (CcPin::Cc1, CcEnd::Rp(_)) => CcPull::Rp,
            _ => CcPull::Open,
        };
        let is_pressed = self.wires.is_button_held && !matches!(self.fault, Some(Fault::NoButton));
        Felt {
            outside,
            plug_pull,
            sbu_mv,
            inputs,
            vbus_in_mv: (self.vbus(Connector::Receptacle) * 1e3).round() as i32,
            current_ma: (self.metered_amps() * 1e3).round() as i32,
            button_mv: match (is_pressed, self.wires.is_switch_on) {
                (true, _) => 0,
                (false, false) => 3_300,
                (false, true) => 3_000,
            },
        }
    }
}

/// What the jig puts on the inputs of the mock dongle.
struct Felt {
    outside: Outside,
    /// On the plug's A5.
    plug_pull: CcPull,
    /// SBU1 and SBU2.
    sbu_mv: Option<[u16; 2]>,
    /// Pins with a source on them, high or low.
    inputs: Vec<(McuPin, bool)>,
    vbus_in_mv: i32,
    current_ma: i32,
    button_mv: i32,
}

impl Felt {
    fn put_into(self, s: &mut MockState) {
        s.outside = self.outside;
        s.plug_pull = self.plug_pull;
        s.target.lines_mv = self.sbu_mv;
        for (pin, is_high) in self.inputs {
            let state = &mut s.pins[port_index(pin.port)][usize::from(pin.pin)];
            if state.moder == MODE_INPUT {
                state.input = is_high;
            }
        }
        s.reading.vbus_in = Volt::new(Prefix::Milli, self.vbus_in_mv);
        s.reading.current = Ampere::new(Prefix::Milli, self.current_ma);
        s.faults.button_mv = Some(self.button_mv);
    }
}

/// The board in the jig.
#[derive(Clone)]
struct Board {
    chip: SimBoards,
    mock: Arc<MockDevice>,
    fault: Option<Fault>,
}

impl Board {
    /// The `nth` board, blank as from assembly.
    fn new(nth: u8, fault: Option<Fault>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let mut state = MockState::default();
        // every board has an id of its own
        state.uid[1] = nth;
        if let Some(Fault::Board(change)) = fault {
            change(&mut state);
        }
        let path = format!("hwtest/{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let chip = SimBoards::blank([(path, state)]);
        let mock = chip.mocks().remove(0);
        Board { chip, mock, fault }
    }

    /// What the board looks like with `wires` on it.
    async fn look<T>(&self, wires: &Wires, f: impl FnOnce(&Model<'_>) -> T) -> T {
        let s = self.mock.state().await;
        f(&Model {
            wires,
            s: &s,
            fault: self.fault,
        })
    }

    /// The board's inputs follow `wires`.
    async fn feel(&self, wires: Wires) {
        let fault = self.fault;
        let follow = move |s: &mut MockState| {
            let model = Model {
                wires: &wires,
                s: &*s,
                fault,
            };
            let felt = model.felt();
            felt.put_into(s);
        };
        self.mock.with(follow).await;
    }

    async fn reset(&self, cause: ResetCause) {
        self.mock.with(move |s| s.reset(cause)).await;
    }
}

struct State {
    board: Board,
    wires: Wires,
    trace: Option<Trace>,
    /// Faults of the boards to come; boards after them are good.
    next: VecDeque<Option<Fault>>,
    boards: u8,
    is_lever_closed: bool,
    /// Looks at the lever since anything else was asked.
    looks: u8,
    used: BTreeSet<&'static str>,
}

/// The simulated jig, the computer it hangs on, and one board after another.
pub struct SimRig {
    state: Mutex<State>,
    waited_ms: AtomicU64,
}

impl SimRig {
    /// A jig with its lever open. `faults` has the fault of each board in the order they come, `None` for a good one;
    /// every board after them is good.
    pub fn new(faults: impl IntoIterator<Item = Option<Fault>>) -> Self {
        let mut next: VecDeque<_> = faults.into_iter().collect();
        let first = next.pop_front().flatten();
        SimRig {
            state: Mutex::new(State {
                board: Board::new(0, first),
                wires: Wires::off(),
                trace: None,
                next,
                boards: 0,
                is_lever_closed: false,
                looks: 0,
                used: BTreeSet::new(),
            }),
            waited_ms: AtomicU64::new(0),
        }
    }

    /// Every operation of the jig that was asked for, by its name in [super::jig::OPERATIONS].
    pub fn used(&self) -> BTreeSet<&'static str> {
        self.state().used.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Poison is ignored: a test that panicked with the lock held has failed already
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now_there(&self) -> (Board, Wires) {
        let st = self.state();
        (st.board.clone(), st.wires.clone())
    }

    /// Takes note of the operation `name`, which a faulty jig may refuse.
    fn ask(&self, name: &'static str) -> JigResult<()> {
        let mut st = self.state();
        st.used.insert(name);
        st.looks = 0;
        match st.board.fault {
            Some(Fault::Refuses(refused)) if refused == name => {
                Err(JigError::Refused(format!("simulated fault of {name}")))
            }
            _ => Ok(()),
        }
    }

    /// Changes what is on the board; it loses its power, resets or starts as that makes it.
    async fn change(&self, name: &'static str, f: impl FnOnce(&mut Wires)) -> JigResult<()> {
        self.ask(name)?;
        let (board, before) = self.now_there();
        let after = {
            let mut st = self.state();
            f(&mut st.wires);
            st.wires.clone()
        };
        let ran = board.look(&before, |m| m.runs()).await;
        let runs = board.look(&after, |m| m.runs()).await;
        if ran && !runs {
            let cause = if after.is_reset_held {
                ResetCause::Pin
            } else {
                ResetCause::PowerOn
            };
            board.reset(cause).await;
        }
        if let Some(chip) = board.chip.chip(0) {
            let has_button = !matches!(board.fault, Some(Fault::NoButton));
            chip.press_boot0(after.is_button_held && has_button);
            if !ran && runs {
                chip.power_cycle();
            }
        }
        board.feel(after).await;
        Ok(())
    }

    async fn measure<T>(
        &self,
        name: &'static str,
        f: impl FnOnce(&Model<'_>) -> T,
    ) -> JigResult<T> {
        self.ask(name)?;
        let (board, wires) = self.now_there();
        Ok(board.look(&wires, f).await)
    }

    async fn restart_board(&self) {
        let (board, wires) = self.now_there();
        board.reset(ResetCause::Brownout).await;
        board.feel(wires).await;
    }

    fn fault(&self) -> Option<Fault> {
        self.state().board.fault
    }
}

impl State {
    /// Another look at the lever; every second one finds it moved. Open, the board is changed.
    fn look_at_lever(&mut self) -> bool {
        self.looks += 1;
        if self.looks == 2 {
            self.looks = 0;
            self.is_lever_closed = !self.is_lever_closed;
            if !self.is_lever_closed {
                self.boards = self.boards.wrapping_add(1);
                let fault = self.next.pop_front().flatten();
                self.board = Board::new(self.boards, fault);
                self.wires = Wires::off();
            }
        }
        self.is_lever_closed
    }
}

impl Rig for SimRig {
    fn jig(&self) -> &dyn Jig {
        self
    }

    fn site(&self) -> &dyn Site {
        self
    }

    fn boards(&self) -> Boards {
        let st = self.state();
        let is_off = st.wires.supplies[Connector::Receptacle as usize].is_none();
        if is_off || st.wires.is_reset_held || matches!(st.board.fault, Some(Fault::NotOnUsb)) {
            Boards::None
        } else {
            Boards::Sim(st.board.chip.clone())
        }
    }
}

impl Site for SimRig {
    fn dongles(&self) -> Later<'_, Result<Vec<DeviceEntry>>> {
        Box::pin(async {
            let (board, wires) = self.now_there();
            let is_there = board.look(&wires, |m| m.has_usb() && m.runs()).await;
            Ok(if is_there {
                board.chip.dongles().await
            } else {
                vec![]
            })
        })
    }

    fn usb(&self) -> Later<'_, Result<Vec<UsbSeen>>> {
        Box::pin(async {
            const HIGH_SPEED: Mbps = Mbps(480);
            const FULL_SPEED: Mbps = Mbps(12);
            let (board, wires) = self.now_there();
            let seen = |path: String, speed| UsbSeen {
                path,
                vid: portwright_core::device::USB_VID,
                pid: portwright_core::device::USB_PID,
                speed: Some(speed),
            };
            let (has_hub, runs, port) = board
                .look(&wires, |m| (m.has_usb(), m.runs(), m.device_port()))
                .await;
            let mut all = vec![];
            if has_hub {
                let speed = match board.fault {
                    Some(Fault::HubSpeed(speed)) => speed,
                    _ => HIGH_SPEED,
                };
                all.push(seen(HUB.to_owned(), speed));
            }
            if has_hub && runs {
                all.push(seen(format!("{HUB}.1"), FULL_SPEED));
            }
            all.extend(port.map(|port| seen(format!("{HUB}.{port}"), HIGH_SPEED)));
            Ok(all)
        })
    }

    fn wait(&self, time: Duration) -> Later<'_, ()> {
        Box::pin(async move {
            let ms = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
            self.waited_ms.fetch_add(ms, Ordering::Relaxed);
            let (board, wires) = self.now_there();
            board.mock.advance(time).await;
            board.feel(wires).await;
        })
    }

    fn serial_text<'a>(&'a self, _path: &'a str, _time: Duration) -> Later<'a, Result<String>> {
        Box::pin(async {
            let what = "the simulated board has no serial port".to_owned();
            Err(Error::Link(what))
        })
    }

    fn http(&self, _device: [u8; 4], _ask: HttpAsk) -> Later<'_, Result<HttpAnswer>> {
        Box::pin(async {
            let what = "the simulated board has no network".to_owned();
            Err(Error::Link(what))
        })
    }

    fn default_route_through(&self, _device: [u8; 4]) -> Later<'_, Option<bool>> {
        Box::pin(async { None })
    }

    fn now(&self) -> SystemTime {
        // 2026-12-22 12:00:00 UTC
        const START_S: u64 = 1_797_940_800;
        let waited = Duration::from_millis(self.waited_ms.load(Ordering::Relaxed));
        SystemTime::UNIX_EPOCH + Duration::from_secs(START_S) + waited
    }
}

impl Jig for SimRig {
    fn info(&self) -> Later<'_, JigResult<JigInfo>> {
        Box::pin(async {
            self.ask("info")?;
            Ok(JigInfo {
                name: "simulated jig".to_owned(),
                serial: "SIM".to_owned(),
                firmware: "none".to_owned(),
                is_simulated: true,
            })
        })
    }

    fn is_lever_closed(&self) -> Later<'_, JigResult<bool>> {
        Box::pin(async {
            let mut st = self.state();
            st.used.insert("is_lever_closed");
            Ok(st.look_at_lever())
        })
    }

    fn all_off(&self) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("all_off", |w| *w = Wires::off()))
    }

    fn release(&self) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("release", |w| {
            let off = Wires::off();
            let [receptacle_cc, _] = w.cc;
            let [_, plug_cc] = off.cc;
            *w = Wires {
                supplies: w.supplies,
                cc: [receptacle_cc, plug_cc],
                ..off
            };
        }))
    }

    fn supply(&self, at: Connector, supply: Option<Supply>) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("supply", move |w| w.supplies[at as usize] = supply))
    }

    fn supply_reading(&self, at: Connector) -> Later<'_, JigResult<SupplyReading>> {
        Box::pin(self.measure("supply_reading", move |m| m.supply_reading(at)))
    }

    fn load(&self, rail: Rail, load: Load) -> Later<'_, JigResult<()>> {
        Box::pin(async move {
            self.change("load", |w| w.loads[rail as usize] = load)
                .await?;
            let is_fed = rail == Rail::ReceptacleVbus && load != Load::Off;
            if is_fed && matches!(self.fault(), Some(Fault::RestartsWhenFed)) {
                self.restart_board().await;
            }
            Ok(())
        })
    }

    fn plug_amps(&self) -> Later<'_, JigResult<f64>> {
        Box::pin(self.measure("plug_amps", |m| m.plug_amps()))
    }

    fn volts(&self, node: Node) -> Later<'_, JigResult<f64>> {
        Box::pin(self.measure("volts", move |m| m.volts(node)))
    }

    fn drive(&self, line: Line, drive: Drive) -> Later<'_, JigResult<()>> {
        Box::pin(async move {
            self.change("drive", |w| {
                w.drives.retain(|(l, _)| *l != line);
                w.drives.push((line, drive));
            })
            .await?;
            let is_over = matches!(drive, Drive::Source { volts, .. } if volts > 5.5);
            if is_over && matches!(self.fault(), Some(Fault::RestartsOnOvervoltage)) {
                self.restart_board().await;
            }
            Ok(())
        })
    }

    fn ohms(&self, line: Line) -> Later<'_, JigResult<Option<f64>>> {
        Box::pin(self.measure("ohms", move |m| m.ohms(line)))
    }

    fn short_ua(&self, line: Line) -> Later<'_, JigResult<f64>> {
        Box::pin(self.measure("short_ua", move |m| m.short_ua(line)))
    }

    fn fault_pulse(&self, h: u8, volts: f64, _time: Duration) -> Later<'_, JigResult<f64>> {
        Box::pin(self.measure("fault_pulse", move |m| {
            let ma = match m.fault {
                Some(Fault::PulseMa(ma)) => ma,
                _ if h == 0 => 17.0,
                _ => 10.2,
            };
            ma.copysign(volts)
        }))
    }

    fn contact_ohms(&self, contact: Contact) -> Later<'_, JigResult<Option<f64>>> {
        Box::pin(self.measure("contact_ohms", move |m| {
            let is_open = matches!(m.fault, Some(Fault::OpenContact(open)) if open == contact);
            (!is_open).then_some(0.2)
        }))
    }

    fn contact_volts(&self, _contact: Contact) -> Later<'_, JigResult<f64>> {
        Box::pin(self.measure("contact_volts", |_| 0.198))
    }

    fn cc(&self, at: Connector, pin: CcPin, end: CcEnd) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("cc", move |w| w.cc[at as usize] = (pin, end)))
    }

    fn pd_contract_volts(&self) -> Later<'_, JigResult<Option<f64>>> {
        Box::pin(self.measure("pd_contract_volts", |m| m.contract_v().filter(|_| m.runs())))
    }

    fn trace_start(&self, trace: Trace) -> Later<'_, JigResult<()>> {
        Box::pin(async move {
            self.ask("trace_start")?;
            self.state().trace = Some(trace);
            Ok(())
        })
    }

    /// The trigger has come when its node is above the voltage now: no step switches it off again before it reads.
    fn trace_read(&self) -> Later<'_, JigResult<Vec<f64>>> {
        Box::pin(async {
            let trace = self.state().trace.take();
            let read = self.measure("trace_read", |m| {
                let trace = trace.filter(|t| m.volts(t.trigger) > t.trigger_volts)?;
                Some(m.samples(&trace))
            });
            let no_trigger = || JigError::Refused("the trace was not triggered".to_owned());
            read.await?.ok_or_else(no_trigger)
        })
    }

    fn usb_device(&self, place: UsbPlace) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("usb_device", move |w| w.usb = place))
    }

    fn usb_echo(&self, bytes: usize) -> Later<'_, JigResult<usize>> {
        Box::pin(self.measure("usb_echo", move |m| match m.fault {
            _ if m.device_port().is_none() => 0,
            Some(Fault::EchoLoses(lost)) => bytes.saturating_sub(lost),
            _ => bytes,
        }))
    }

    fn swd_idcode(&self) -> Later<'_, JigResult<Option<u32>>> {
        // no chip has this one
        const IDCODE: u32 = 0x5130_0001;
        Box::pin(self.measure("swd_idcode", |m| {
            let answers = m.runs() && !matches!(m.fault, Some(Fault::ProbeSilent));
            answers.then_some(IDCODE)
        }))
    }

    fn i2c_target(&self, target: Option<I2cTarget>) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("i2c_target", move |w| w.target = target))
    }

    fn hold_button(&self, is_held: bool) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("hold_button", move |w| w.is_button_held = is_held))
    }

    fn slide_switch(&self, is_on: bool) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("slide_switch", move |w| w.is_switch_on = is_on))
    }

    fn hold_reset(&self, is_held: bool) -> Later<'_, JigResult<()>> {
        Box::pin(self.change("hold_reset", move |w| w.is_reset_held = is_held))
    }

    fn colour(&self) -> Later<'_, JigResult<Colour>> {
        Box::pin(self.measure("colour", |m| m.colour()))
    }

    fn relay_ohms(&self, _test: RelayTest) -> Later<'_, JigResult<Option<f64>>> {
        Box::pin(self.measure("relay_ohms", |m| (m.runs() && m.s.relay).then_some(0.05)))
    }
}
