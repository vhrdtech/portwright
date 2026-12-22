//! `gpio[]`: GPIO banks, 0 = the plug's SBU1, SBU2, 1 = the header's H0..H3 (`ww_gpio::Bank`,
//! API-15).
//!
//! The banks' pins (`portwright_board::gpio`) change through `src/pins.rs`: a pin out of analog mode is held for its
//! bank, so an SWD session, `i2c[]` and the bank refuse each other, and every change passes the board's pin rules
//! (`portwright_board::pins::check`), the plug's those of the SBU path (`src/plug_gpio.rs`). H1 / H2 are `uart[1]`'s
//! until a mode change out of analog takes them ([Pin::set_mode]); once both are analog again `uart[1]` has them back.
//! Pin events answer `Unimplemented`.

use super::debug::common_error;
use super::{Context, ServerState};
use crate::{pins, plug_gpio, vio};
use cnt::cnt;
use portwright_api::{Cause, McuPin, PinMode};
use portwright_board::gpio::{self as bank, Bank, BankPin};
use portwright_board::pins::{Change, Denied, Holder, Port};
use portwright_board::sbu;
use wire_weaver::prelude::*;
use ww_gpio::{GpioError, Level, Mode, Pull, Speed};

const MODES: [Mode; 5] = [
    Mode::PushPullOutput,
    Mode::OpenDrainOutput,
    Mode::Input,
    Mode::HighZ,
    Mode::Analog,
];
const PULLS: [Pull; 3] = [Pull::None, Pull::Up, Pull::Down];
const SPEEDS: [Speed; 4] = [Speed::Slow, Speed::Medium, Speed::Fast, Speed::VeryFast];

type GpioResult<'a, T> = RpcResult<Result<T, wire_weaver::Error<'a, GpioError, Cause>>>;

/// The bank at `chain`, `None` past the two.
fn bank_at(chain: [ww_client_server::ResourceIndex; 1]) -> Option<Bank> {
    Bank::at(chain[0].get().0)
}

/// A pin at `gpio[].pin[]`.
#[derive(Clone, Copy)]
struct Pin {
    /// Its index in the plug's bank, which has two MCU pins per line (`src/plug_gpio.rs`).
    plug: Option<usize>,
    of_bank: &'static BankPin,
}

/// The pin at `chain`, `None` past its bank.
fn bank_pin(chain: [ww_client_server::ResourceIndex; 2]) -> Option<Pin> {
    let bank = Bank::at(chain[0].get().0)?;
    let index = usize::try_from(chain[1].get().0).ok()?;
    Some(Pin {
        plug: (bank == Bank::Plug).then_some(index),
        of_bank: bank.pins().get(index)?,
    })
}

/// The bank's one IO level: VIO, 0 V while it is off (FW-81).
fn io_level(b: Bank) -> ww_gpio::IoLevel {
    ww_gpio::IoLevel::new(b.io_level_mv(vio::line_mv()))
}

fn level(high: bool) -> Level {
    if high { Level::High } else { Level::Low }
}

impl Pin {
    /// The port registers and the number of the pin that shows this one's output.
    fn now(&self) -> (Port, u8) {
        let p = self.output_pin();
        (pins::rule_port(p.port), p.pin)
    }

    /// The pin with this one's push-pull output.
    fn output_pin(&self) -> McuPin {
        match self.plug {
            Some(0) => sbu::SBU1_PP,
            Some(_) => sbu::SBU2_PP,
            None => self.of_bank.mcu,
        }
    }

    fn mode_and_pull(&self) -> (Mode, Pull) {
        if let Some(index) = self.plug {
            return sbu::gpio::mode_and_pull(plug_gpio::bank().mode(index));
        }
        let (port, pin) = self.now();
        (bank::mode(&port, pin), bank::pull(&port, pin))
    }

    fn output(&self) -> bool {
        if let Some(index) = self.plug {
            return plug_gpio::bank().output(index);
        }
        let (port, pin) = self.now();
        port.output(pin)
    }

    fn input(&self) -> Result<bool, CommonError<'static, Cause>> {
        match self.plug {
            Some(index) => plug_gpio::level(index),
            None => pins::get(self.of_bank.mcu)
                .map(|state| state.input)
                .map_err(common_error),
        }
    }

    /// Changes the pin to `mode` for its bank; `level` as for [`Change::Mode`].
    fn change(
        &self,
        mode: PinMode,
        level: Option<bool>,
    ) -> Result<(), CommonError<'static, Cause>> {
        if let Some(index) = self.plug {
            return plug_gpio::set(index, mode, level);
        }
        pins::set_held(
            self.of_bank.mcu,
            Change::Mode { mode, level },
            self.of_bank.holder,
        )
        .map(|_| ())
        .map_err(common_error)
    }

    /// Sets the output register to `high` in the current mode: on an input or analog pin it shows once the pin
    /// becomes an output.
    fn set_output(&self, high: bool) -> Result<(), CommonError<'static, Cause>> {
        if let Some(index) = self.plug {
            return plug_gpio::set_output(index, high);
        }
        let (mode, pull) = self.mode_and_pull();
        if matches!(mode, Mode::Custom(_)) {
            return Err(CommonError::Refused {
                reason: Detail::Typed(Cause::PinOnAlternate),
            });
        }
        let Some(mode) = bank::pin_mode(mode, pull) else {
            return Err(CommonError::Unsupported);
        };
        self.change(mode, Some(high))
    }

    /// Changes the pin to `mode` and waits until it is there: `uart[1]` stops for H1 / H2, the SBU path switches for
    /// the plug's lines.
    async fn set_mode(
        &self,
        mode: PinMode,
        level: Option<bool>,
    ) -> Result<(), CommonError<'static, Cause>> {
        let holder = self.of_bank.holder;
        if holder == Holder::HeaderGpioH1H2 && mode != PinMode::Analog {
            pins::header_take(holder)
                .await
                .map_err(|by| common_error(Denied::InUse(by)))?;
        }
        self.change(mode, level)?;
        match self.plug {
            Some(index) => plug_gpio::settled(index).await,
            None => Ok(()),
        }
    }
}

impl ServerState {
    pub(super) fn valid_indices_root_gpio(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    // ww_gpio::Bank at gpio[]

    pub(super) fn valid_indices_root_gpio_pin(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> ValidIndices<'_> {
        let pins = bank_at(index_chain).map_or(0, |b| b.pins().len());
        ValidIndices::range_u32(0..pins as u32)
    }

    pub(super) fn gpio_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_gpio::BankCapabilities<'_>> {
        let Some(b) = bank_at(index_chain) else {
            return Unimplemented.into();
        };
        self.gpio_levels = [io_level(b)];
        Ready(ww_gpio::BankCapabilities {
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.gpio_levels,
            }),
            io_level_min: None,
            io_level_max: None,
            push_pull: true,
            open_drain: true,
            input: true,
            individually_configurable_pins: true,
            custom_mode: RefVec::Slice { slice: &[] },
            custom_pull: RefVec::Slice { slice: &[] },
            custom_speed: RefVec::Slice { slice: &[] },
        })
    }

    pub(super) fn gpio_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_gpio::BankConfig,
    ) -> GpioResult<'_, ww_gpio::BankConfig> {
        let Some(b) = bank_at(index_chain) else {
            return Unimplemented.into();
        };
        // each bank has the one level, VIO: set through `vio.level`, not here
        Ready(match config.io_level {
            None => Ok(ww_gpio::BankConfig {
                io_level: Some(io_level(b)),
            }),
            Some(asked) if asked.get() == io_level(b).get() => Ok(config),
            Some(_) => Err(wire_weaver::Error::Common(CommonError::Unsupported)),
        })
    }

    pub(super) fn gpio_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<&'_ str> {
        let Some(b) = bank_at(index_chain) else {
            return Unimplemented.into();
        };
        Ready(b.name())
    }

    // ww_gpio::Pin at gpio[].pin[]

    pub(super) fn gpio_pin_set_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        level: Level,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        cnt!(gpio_writes: u32);
        Ready(p.set_output(level.is_high()))
    }

    pub(super) fn gpio_pin_toggle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        cnt!(gpio_writes: u32);
        Ready(p.set_output(!p.output()))
    }

    pub(super) fn gpio_pin_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Level> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        Ready(level(p.output()))
    }

    pub(super) fn gpio_pin_input_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<Level, CommonError<'_, Cause>>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        Ready(p.input().map(level))
    }

    pub(super) fn gpio_pin_event(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 2],
        _enabled: ww_gpio::IoPinEnabledEvents<'_>,
    ) -> GpioResult<'_, ()> {
        Unimplemented.into()
    }

    pub(super) fn close_gpio_pin_event(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 2],
    ) {
    }

    pub(super) fn stream_gpio_pin_event(
        &mut self,
        _index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> &mut ww_stream::tx::Counted {
        &mut self.unopened
    }

    // async: H1 / H2 first stop `uart[1]`, the plug's lines wait for the SBU path
    pub(super) async fn gpio_pin_set_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        mode: Mode,
        initial: Option<Level>,
    ) -> GpioResult<'_, ()> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        cnt!(gpio_mode_sets: u32);
        // the pull stays where the new mode can keep it
        let Some(mode) =
            bank::pin_mode(mode, p.mode_and_pull().1).or_else(|| bank::pin_mode(mode, Pull::None))
        else {
            return Ready(Err(wire_weaver::Error::Common(CommonError::Unsupported)));
        };
        let initial = initial.map(|l| l.is_high());
        Ready(
            p.set_mode(mode, initial)
                .await
                .map_err(wire_weaver::Error::Common),
        )
    }

    pub(super) fn gpio_pin_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Mode> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        Ready(p.mode_and_pull().0)
    }

    pub(super) fn set_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        value: Pull,
    ) -> SetResult<wire_weaver::Error<'_, GpioError, Cause>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let Some(mode) = bank::pin_mode(p.mode_and_pull().0, value) else {
            return SetResult::SetError(wire_weaver::Error::Common(CommonError::Unsupported));
        };
        match p.change(mode, None) {
            Ok(()) => SetResult::Set,
            Err(e) => SetResult::SetError(wire_weaver::Error::Common(e)),
        }
    }

    pub(super) fn get_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> GetResult<Pull, wire_weaver::Error<'_, GpioError, Cause>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        GetResult::Value(p.mode_and_pull().1)
    }

    pub(super) fn set_gpio_pin_speed(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        value: Speed,
    ) -> SetResult<wire_weaver::Error<'_, GpioError, Cause>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let Some(bits) = bank::speed_bits(value) else {
            return SetResult::SetError(wire_weaver::Error::Common(CommonError::Unsupported));
        };
        match pins::set_speed(p.output_pin(), bits, p.of_bank.holder) {
            Ok(_) => SetResult::Set,
            Err(d) => SetResult::SetError(wire_weaver::Error::Common(common_error(d))),
        }
    }

    pub(super) fn get_gpio_pin_speed(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> GetResult<Speed, wire_weaver::Error<'_, GpioError, Cause>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = p.now();
        GetResult::Value(bank::speed(&port, pin))
    }

    pub(super) fn gpio_pin_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<ww_gpio::PinCapabilities<'_>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        Ready(ww_gpio::PinCapabilities {
            modes: MaxLen::new_unchecked(RefVec::Slice { slice: &MODES }),
            pulls: MaxLen::new_unchecked(RefVec::Slice { slice: &PULLS }),
            speeds: MaxLen::new_unchecked(RefVec::Slice { slice: &SPEEDS }),
            events: false,
            name: MaxLen::new_unchecked(p.of_bank.name),
        })
    }
}
