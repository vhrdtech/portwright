//! `gpio[]`: GPIO banks, 0 = the plug's SBU1, SBU2 (A2, B2 on rev A), 1 = the header's H0..H3 (`ww_gpio::Bank`,
//! API-15).
//!
//! The banks' pins (`portwright_board::gpio`) change through `src/pins.rs`: a pin out of analog mode is held for its
//! bank, so an SWD session, `i2c[]` and the bank refuse each other, and every change passes the board's pin rules
//! (SBU_OE low while PA0 / PA1 drive, V_SBU at 3.3 V for push-pull). H1 / H2 are `uart[1]`'s until a mode change out
//! of analog takes them ([pins::header_take]); once both are analog again `uart[1]` has them back. Pin events
//! answer `Unimplemented`.

use super::ServerState;
use super::debug::common_error;
use crate::pins;
use cnt::cnt;
use portwright_api::Cause;
use portwright_api::PinMode;
use portwright_board::gpio::{self as bank, Bank, BankPin};
use portwright_board::pins::{Change, Denied, Holder, Port, supported};
use portwright_board::vio;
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

/// The bank's pins this firmware drives: none where a pin's function is not built for this board (rev B's plug
/// SBU lines, `portwright_board::pins::supported`), whose table entries are rev A's pins (FW-97).
fn bank_pins(b: Bank) -> &'static [BankPin] {
    let all = b.pins(pins::REV);
    if all.iter().all(|p| supported(p.holder, pins::REV)) {
        all
    } else {
        &[]
    }
}

/// The pin at `chain`, `None` past its bank.
fn bank_pin(chain: [ww_client_server::ResourceIndex; 2]) -> Option<&'static BankPin> {
    let index = usize::try_from(chain[1].get().0).ok()?;
    bank_pins(Bank::at(chain[0].get().0)?).get(index)
}

/// The bank's one IO level: VIO, fixed at 3.3 V until the firmware drives rev B's DAC (FW-81).
fn io_level(b: Bank) -> ww_gpio::IoLevel {
    ww_gpio::IoLevel::new(b.io_level_mv(vio::FIXED_MV))
}

/// The pin's port registers and its number.
fn now(p: &BankPin) -> (Port, u8) {
    (pins::rule_port(p.mcu.port), p.mcu.pin)
}

fn level(high: bool) -> Level {
    if high { Level::High } else { Level::Low }
}

/// Changes `p` to `mode` with `pull` (`None` keeps ODR), for its bank.
fn change(
    p: &BankPin,
    mode: PinMode,
    level: Option<bool>,
) -> Result<(), CommonError<'static, Cause>> {
    pins::set_held(p.mcu, Change::Mode { mode, level }, p.holder)
        .map(|_| ())
        .map_err(common_error)
}

/// Sets `p`'s output register to `high` in its current mode: on an input or analog pin it shows once the pin
/// becomes an output.
fn set_output(p: &BankPin, high: bool) -> Result<(), CommonError<'static, Cause>> {
    let (port, pin) = now(p);
    let mode = bank::mode(&port, pin);
    if matches!(mode, Mode::Custom(_)) {
        return Err(CommonError::Refused {
            reason: Detail::Typed(Cause::PinOnAlternate),
        });
    }
    let Some(mode) = bank::pin_mode(mode, bank::pull(&port, pin)) else {
        return Err(CommonError::Unsupported);
    };
    change(p, mode, Some(high))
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
        let pins = bank_at(index_chain).map_or(0, |b| bank_pins(b).len());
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
        Ready(ww_gpio::BankCapabilities {
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: match b {
                    Bank::Plug => {
                        &const { [ww_gpio::IoLevel::new(Bank::Plug.io_level_mv(vio::FIXED_MV))] }
                    }
                    Bank::Header => {
                        &const {
                            [ww_gpio::IoLevel::new(
                                Bank::Header.io_level_mv(vio::FIXED_MV),
                            )]
                        }
                    }
                },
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
        Ready(set_output(p, level.is_high()))
    }

    pub(super) fn gpio_pin_toggle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        cnt!(gpio_writes: u32);
        Ready(set_output(p, !port.output(pin)))
    }

    pub(super) fn gpio_pin_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Level> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        Ready(level(port.output(pin)))
    }

    pub(super) fn gpio_pin_input_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<Level, CommonError<'_, Cause>>> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        Ready(
            pins::get(p.mcu)
                .map(|state| level(state.input))
                .map_err(common_error),
        )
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

    // async: a change of H1 / H2 out of analog first stops `uart[1]`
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
        let (port, pin) = now(p);
        // the pull stays where the new mode can keep it
        let Some(mode) = bank::pin_mode(mode, bank::pull(&port, pin))
            .or_else(|| bank::pin_mode(mode, Pull::None))
        else {
            return Ready(Err(wire_weaver::Error::Common(CommonError::Unsupported)));
        };
        if p.holder == Holder::HeaderGpioH1H2
            && mode != PinMode::Analog
            && let Err(by) = pins::header_take(p.holder).await
        {
            return Ready(Err(wire_weaver::Error::Common(common_error(
                Denied::InUse(by),
            ))));
        }
        let initial = initial.map(|l| l.is_high());
        Ready(change(p, mode, initial).map_err(wire_weaver::Error::Common))
    }

    pub(super) fn gpio_pin_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Mode> {
        let Some(p) = bank_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        Ready(bank::mode(&port, pin))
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
        let (port, pin) = now(p);
        let Some(mode) = bank::pin_mode(bank::mode(&port, pin), value) else {
            return SetResult::SetError(wire_weaver::Error::Common(CommonError::Unsupported));
        };
        match change(p, mode, None) {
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
        let (port, pin) = now(p);
        GetResult::Value(bank::pull(&port, pin))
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
        match pins::set_speed(p.mcu, bits, p.holder) {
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
        let (port, pin) = now(p);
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
            name: MaxLen::new_unchecked(p.name),
        })
    }
}
