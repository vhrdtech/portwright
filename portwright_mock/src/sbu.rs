//! The plug SBU lines of the mock on the firmware's own rules: [`Path`] switches them, [`PlugBank`] has the modes of
//! `gpio[0]` (FW-97). The I/O expander the path drives is a variable here, and the path's time passes at once.

use portwright_api::{Cause, Orientation, PinMode, SbuFunction};
use portwright_board::expander::SbuOutputs;
use portwright_board::gpio::{Bank, mode, pull, speed};
use portwright_board::pins::{Denied, Holder, MODE_OUTPUT, PinWrite, port_index};
use portwright_board::sbu::gpio::{PlugBank, mode_and_pull};
use portwright_board::sbu::path::{Direction, Drive, Inputs, Lines, Path, Route, Status};
use portwright_board::sbu::{SBU1_DIR, SBU1_PP, SBU2_DIR, SBU2_PP};
use wire_weaver::CommonError;

use super::server::{expander_refused, no_vio};
use super::{MockState, PlugUart, common_error, sbu_holder};

type Outcome = core::result::Result<(), CommonError<'static, Cause>>;

/// How the plug SBU lines are connected.
#[derive(Clone, Debug)]
pub struct SbuPath {
    path: Path,
    /// What [`Path`] was asked for last.
    asked: (Option<Holder>, Route),
    bank: PlugBank,
    /// What the pin registers show.
    shown: Option<(PlugBank, Lines)>,
    /// What the I/O expander holds.
    expander: SbuOutputs,
    now_ms: u32,
}

impl Default for SbuPath {
    fn default() -> Self {
        Self {
            path: Path::new(),
            asked: (None, Route::Idle),
            bank: PlugBank::new(),
            shown: None,
            expander: SbuOutputs::SAFE,
            now_ms: 0,
        }
    }
}

/// A pin of `gpio[]` as the host reads it.
pub(super) struct BankPin {
    pub mode: ww_gpio::Mode,
    pub pull: ww_gpio::Pull,
    pub speed: ww_gpio::Speed,
    /// The output register.
    pub output: bool,
}

impl MockState {
    /// VIO in mV, 0 unless it is on and settled.
    pub(super) fn line_mv(&self) -> u16 {
        if self.vio_busy_reads == 0 {
            self.vio_mv
        } else {
            0
        }
    }

    /// Who has the SBU lines and the way to them it needs now.
    fn sbu_wanted(&self) -> (Option<Holder>, Route) {
        let holder = sbu_holder(self.sbu_function);
        let route = match holder {
            Some(Holder::SbuUart) => match self.plug_uart {
                PlugUart::Closed
                | PlugUart::Port {
                    mode: ww_uart::Mode::HighZ,
                    ..
                } => Route::Idle,
                PlugUart::Port { .. } if self.plug_uart_drives() => {
                    Route::PushPull(match self.uart_orientation() {
                        Some(Orientation::Swapped) => Lines {
                            sbu2: Direction::Transmit,
                            ..Lines::RECEIVE
                        },
                        _ => Lines {
                            sbu1: Direction::Transmit,
                            ..Lines::RECEIVE
                        },
                    })
                }
                // both lines are listened to
                PlugUart::Port { .. } | PlugUart::Monitor => Route::OpenDrain,
            },
            Some(Holder::SbuI2c) => Route::OpenDrain,
            Some(Holder::PlugSbu) => self.sbu_path.bank.route(),
            Some(Holder::SbuUsb) => Route::Usb,
            // SBU1 receives, SBU2 sends; both listen while it may not drive
            Some(Holder::PlugCan) if self.plug_can_drives() => Route::PushPull(Lines {
                sbu2: Direction::Transmit,
                ..Lines::RECEIVE
            }),
            Some(Holder::PlugCan) => Route::OpenDrain,
            // between two accesses the host drives both lines
            Some(Holder::Swd) => Route::PushPull(Lines::TRANSMIT),
            _ => Route::Idle,
        };
        (holder, route)
    }

    /// Brings the path to what the state asks for now, until it only waits for another change.
    pub(super) fn follow_sbu(&mut self) -> Status {
        self.check_uart_level();
        let wanted = self.sbu_wanted();
        let vio_mv = self.line_mv();
        let expander_up = !self.expander_down;
        let s = &mut self.sbu_path;
        if s.asked != wanted {
            match wanted {
                (Some(holder), route) => s.path.set_route(holder, route),
                (None, _) => s.path.release(),
            }
            s.asked = wanted;
        }
        let drive = loop {
            let drive = s.path.step(Inputs {
                now_ms: s.now_ms,
                vio_mv,
                holder: wanted.0,
                expander: expander_up.then_some(s.expander),
            });
            s.expander = if expander_up {
                drive.expander
            } else {
                SbuOutputs::SAFE
            };
            s.now_ms = s.now_ms.wrapping_add(1);
            if drive.again_ms.is_none() {
                break drive;
            }
        };
        let status = s.path.status();
        self.show_sbu_pins(&drive);
        status
    }

    /// The registers of the pins the bank and the translators' directions use.
    fn show_sbu_pins(&mut self, drive: &Drive) {
        let bank = self.sbu_path.bank;
        let now = Some((bank, drive.lines));
        if self.sbu_path.shown == now {
            return;
        }
        self.sbu_path.shown = now;
        for (pin, write) in bank.open_drain_side() {
            self.write_pin(pin, &write);
        }
        let is_gpio = self.sbu_function == SbuFunction::Gpio;
        let lines = [
            (SBU1_DIR, drive.lines.sbu1, SBU1_PP),
            (SBU2_DIR, drive.lines.sbu2, SBU2_PP),
        ];
        for ((dir, line, pp), (_, write)) in lines.into_iter().zip(bank.push_pull_side()) {
            let transmits = line == Direction::Transmit;
            self.write_pin(
                pp,
                &PinWrite {
                    mode: if transmits && is_gpio {
                        MODE_OUTPUT
                    } else {
                        write.mode
                    },
                    ..write
                },
            );
            self.write_pin(
                dir,
                &PinWrite {
                    output: Some(!transmits),
                    open_drain: false,
                    pull: 0,
                    af: None,
                    mode: MODE_OUTPUT,
                },
            );
        }
    }

    /// Refuses while the path cannot come up: without VIO or the expander.
    pub(super) fn check_sbu_supplies(&self) -> Outcome {
        if self.line_mv() == 0 {
            Err(no_vio())
        } else {
            self.check_expander()
        }
    }

    pub(super) fn check_expander(&self) -> Outcome {
        if self.expander_down {
            Err(expander_refused())
        } else {
            Ok(())
        }
    }

    /// Why the path is not as asked.
    pub(super) fn check_sbu_path(&mut self) -> Outcome {
        match self.follow_sbu() {
            Status::Idle | Status::Ready => Ok(()),
            Status::Changing => Err(CommonError::Busy),
            Status::NoVio => Err(no_vio()),
            Status::NoExpander | Status::Failed => Err(expander_refused()),
        }
    }

    /// `uart[0]` receives, and sends when it runs in line mode and [`Self::plug_uart_drives`]: a port or the monitor on
    /// a path that is there, not parked by the back-feed guard.
    pub(super) fn plug_uart_connected(&mut self) -> bool {
        self.follow_sbu() == Status::Ready && !self.plug_uart_parked()
    }

    /// Switches the pull-ups of the SBU lines (`sbu.pullups`) as the firmware does.
    pub fn set_sbu_pull_ups(&mut self, on: bool) -> Outcome {
        if on {
            self.check_sbu_supplies()?;
        }
        let holder = sbu_holder(self.sbu_function);
        self.follow_sbu();
        self.sbu_path
            .path
            .set_pull_ups(on, holder)
            .map_err(|by| common_error(Denied::InUse(by)))?;
        self.follow_sbu();
        Ok(())
    }

    /// The pull-ups as asked for.
    pub fn sbu_pull_ups(&self) -> bool {
        self.sbu_path.path.pull_ups()
    }

    /// What `gpio[0]` drives on SBU1 and SBU2, `None` for a line it only listens on.
    pub fn sbu_driven(&self) -> [Option<bool>; 2] {
        let bank = self.sbu_path.bank;
        [0, 1].map(|line| match bank.mode(line) {
            PinMode::PushPull => Some(bank.output(line)),
            PinMode::OpenDrain | PinMode::OpenDrainPullUp if !bank.output(line) => Some(false),
            _ => None,
        })
    }

    /// The pull-ups are on the lines now.
    pub(super) fn sbu_pulled_up(&self) -> bool {
        self.sbu_path.expander.pull_ups
    }

    /// Takes the SBU lines for `function`, or names the one that has them.
    pub(super) fn take_sbu(&mut self, function: SbuFunction) -> Outcome {
        let holder = sbu_holder(function);
        if let Some(by) = sbu_holder(self.sbu_function).filter(|by| Some(*by) != holder) {
            return Err(common_error(Denied::InUse(by)));
        }
        if let Some(holder) = holder {
            self.claims_now()
                .claim(holder)
                .map_err(|by| common_error(Denied::InUse(by)))?;
        }
        self.sbu_function = function;
        Ok(())
    }

    /// Ends every function on the SBU lines, pull-ups off (`sbu.release`, a cycle that releases SBU, a reset).
    pub(super) fn release_sbu(&mut self) {
        self.plug_uart = PlugUart::Closed;
        self.terminal.tapped = false;
        self.can[0].stop();
        self.sbu_function = SbuFunction::Off;
        if self.swd_session_port != portwright_api::SwdPort::Header {
            self.swd_session = portwright_api::SwdSession::Idle;
            self.swd_silence = None;
        }
        self.sbu_path.bank = PlugBank::new();
        self.claims.release(Holder::PlugSbu);
        self.claims.release(Holder::SwdCc);
        if let Err(e) = self.set_sbu_pull_ups(false) {
            debug_assert!(false, "refused only for switching on: {e:?}");
        }
    }

    /// Line `index` of `gpio[0]` to `mode`, with `level` in its output register, as the firmware's `plug_gpio::set`.
    pub(super) fn set_plug_line(
        &mut self,
        index: usize,
        mode: PinMode,
        level: Option<bool>,
    ) -> Outcome {
        let bank = self
            .sbu_path
            .bank
            .with(index, mode, level)
            .map_err(common_error)?;
        if mode != PinMode::Analog {
            self.check_sbu_supplies()?;
            self.take_sbu(SbuFunction::Gpio)?;
            self.claims
                .claim(Holder::PlugSbu)
                .map_err(|by| common_error(Denied::InUse(by)))?;
        }
        self.sbu_path.bank = bank;
        if bank.is_idle() {
            self.claims.release(Holder::PlugSbu);
            if self.sbu_function == SbuFunction::Gpio {
                self.sbu_function = SbuFunction::Off;
            }
        }
        self.follow_sbu();
        Ok(())
    }

    /// Sets the output register of line `index` of `gpio[0]`.
    pub(super) fn set_plug_output(&mut self, index: usize, high: bool) -> Outcome {
        let mode = self.sbu_path.bank.mode(index);
        if mode != PinMode::Analog {
            self.check_sbu_path()?;
        }
        self.set_plug_line(index, mode, Some(high))
    }

    /// The level of line `index` of `gpio[0]`: what drives it, else the pull-ups or the device on the plug.
    pub(super) fn plug_line_level(
        &mut self,
        index: usize,
    ) -> core::result::Result<bool, CommonError<'static, Cause>> {
        let mode = self.sbu_path.bank.mode(index);
        if mode == PinMode::Analog {
            return Ok(false);
        }
        self.check_sbu_path()?;
        let output = self.sbu_path.bank.output(index);
        if self.faults.sbu_shorted {
            return Ok(false);
        }
        Ok(match mode {
            PinMode::PushPull => output,
            PinMode::OpenDrain | PinMode::OpenDrainPullUp if !output => false,
            PinMode::OpenDrainPullUp | PinMode::InputPullUp => true,
            _ => {
                let half_vio_v = f64::from(self.vio_mv) / 2e3;
                self.sbu_levels_v()
                    .get(index)
                    .is_some_and(|v| *v > half_vio_v)
            }
        })
    }

    /// Pin `index` of `bank`, `None` past the bank.
    pub(super) fn bank_pin(&self, bank: Bank, index: u32) -> Option<BankPin> {
        let p = bank.pin(index)?;
        let ports = self.ports();
        if p.holder == Holder::PlugSbu {
            let index = index as usize;
            let (mode, pull) = mode_and_pull(self.sbu_path.bank.mode(index));
            // the pin with the push-pull output
            let pp = if index == 0 { SBU1_PP } else { SBU2_PP };
            return Some(BankPin {
                mode,
                pull,
                speed: speed(&ports[port_index(pp.port)], pp.pin),
                output: self.sbu_path.bank.output(index),
            });
        }
        let (port, pin) = (&ports[port_index(p.mcu.port)], p.mcu.pin);
        Some(BankPin {
            mode: mode(port, pin),
            pull: pull(port, pin),
            speed: speed(port, pin),
            output: port.output(pin),
        })
    }
}
