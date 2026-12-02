//! `gpio[]`: GPIO banks, 0 = plug SBU1, SBU2, A2, B2; 1 = header IO7..IO10 (`ww_gpio::Bank`, API-15).
//!
//! The plug bank's pins are the plug's own contacts (`portwright_board::gpio`), changed through `src/pins.rs`: a pin
//! out of analog mode is held for the bank, so an SWD session and the bank refuse each other, and every change passes
//! the board's pin rules (SBU_OE low while PA0 / PA1 drive, V_SBU at 3.3 V for push-pull). The header bank and pin
//! events answer `Unimplemented` until API-15 brings them.

use super::ServerState;
use super::debug::common_error;
use crate::pins;
use cnt::cnt;
use portwright_board::gpio::{self as plug, PlugPin};
use portwright_board::pins::{Change, Port};
use wire_weaver::prelude::*;
use ww_gpio::{GpioError, Level, Mode, Pull, Speed};

const PLUG_BANK: u32 = 0;

const IO_LEVEL: ww_gpio::IoLevel = ww_gpio::IoLevel::new(plug::PLUG_IO_LEVEL_MV);

const MODES: [Mode; 5] = [
    Mode::PushPullOutput,
    Mode::OpenDrainOutput,
    Mode::Input,
    Mode::HighZ,
    Mode::Analog,
];
const PULLS: [Pull; 3] = [Pull::None, Pull::Up, Pull::Down];
const SPEEDS: [Speed; 4] = [Speed::Slow, Speed::Medium, Speed::Fast, Speed::VeryFast];

type GpioResult<'a, T> = RpcResult<Result<T, wire_weaver::Error<'a, GpioError>>>;

/// The plug bank's pin at `chain`, `None` for the header bank.
fn plug_pin(chain: [ww_client_server::ResourceIndex; 2]) -> Option<&'static PlugPin> {
    if chain[0].get().0 != PLUG_BANK {
        return None;
    }
    plug::plug(chain[1].get().0)
}

/// The pin's port registers and its number.
fn now(p: &PlugPin) -> (Port, u8) {
    (pins::rule_port(p.mcu.port), p.mcu.pin)
}

fn level(high: bool) -> Level {
    if high { Level::High } else { Level::Low }
}

/// Changes `p` to `mode` with `pull` (`None` keeps ODR), for the bank.
fn change(
    p: &PlugPin,
    mode: Mode,
    pull: Pull,
    level: Option<bool>,
) -> Result<(), CommonError<'static>> {
    let Some(mode) = plug::pin_mode(mode, pull) else {
        return Err(CommonError::Unsupported);
    };
    pins::set_held(p.mcu, Change::Mode { mode, level }, p.holder)
        .map(|_| ())
        .map_err(common_error)
}

/// Sets `p`'s output register to `high` in its current mode: on an input or analog pin it shows once the pin
/// becomes an output.
fn set_output(p: &PlugPin, high: bool) -> Result<(), CommonError<'static>> {
    let (port, pin) = now(p);
    let mode = plug::mode(&port, pin);
    if matches!(mode, Mode::Custom(_)) {
        return Err(CommonError::Refused {
            reason: MaxLen::new_unchecked("the pin is on an alternate function"),
        });
    }
    change(p, mode, plug::pull(&port, pin), Some(high))
}

impl ServerState {
    // Both banks of the plan are there, with 4 pins each; the header bank answers Unimplemented until API-15.
    pub(super) fn valid_indices_root_gpio(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    // ww_gpio::Bank at gpio[]

    pub(super) fn valid_indices_root_gpio_pin(
        &mut self,
        _index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..4)
    }

    pub(super) fn gpio_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_gpio::BankCapabilities<'_>> {
        if index_chain[0].get().0 != PLUG_BANK {
            return Unimplemented.into();
        }
        Ready(ww_gpio::BankCapabilities {
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &const { [IO_LEVEL] },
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
        if index_chain[0].get().0 != PLUG_BANK {
            return Unimplemented.into();
        }
        // V_SBU stays at 3.3 V: the bank has the one level
        Ready(match config.io_level {
            None => Ok(ww_gpio::BankConfig {
                io_level: Some(IO_LEVEL),
            }),
            Some(asked) if asked.get() == plug::PLUG_IO_LEVEL_MV => Ok(config),
            Some(_) => Err(wire_weaver::Error::Common(CommonError::Unsupported)),
        })
    }

    pub(super) fn gpio_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<&'_ str> {
        if index_chain[0].get().0 != PLUG_BANK {
            return Unimplemented.into();
        }
        Ready("plug")
    }

    // ww_gpio::Pin at gpio[].pin[]

    pub(super) fn gpio_pin_set_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        level: Level,
    ) -> RpcResult<Result<(), CommonError<'_>>> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        cnt!(gpio_writes: u32);
        Ready(set_output(p, level.is_high()))
    }

    pub(super) fn gpio_pin_toggle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<(), CommonError<'_>>> {
        let Some(p) = plug_pin(index_chain) else {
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
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        Ready(level(port.output(pin)))
    }

    pub(super) fn gpio_pin_input_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<Level, CommonError<'_>>> {
        let Some(p) = plug_pin(index_chain) else {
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

    pub(super) fn gpio_pin_set_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        mode: Mode,
        initial: Option<Level>,
    ) -> GpioResult<'_, ()> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        cnt!(gpio_mode_sets: u32);
        let (port, pin) = now(p);
        // the pull stays where the new mode can keep it
        let pull = plug::pull(&port, pin);
        let pull = if plug::pin_mode(mode, pull).is_some() {
            pull
        } else {
            Pull::None
        };
        let initial = initial.map(|l| l.is_high());
        Ready(change(p, mode, pull, initial).map_err(wire_weaver::Error::Common))
    }

    pub(super) fn gpio_pin_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Mode> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        Ready(plug::mode(&port, pin))
    }

    pub(super) fn set_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        value: Pull,
    ) -> SetResult<wire_weaver::Error<'_, GpioError>> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        match change(p, plug::mode(&port, pin), value, None) {
            Ok(()) => SetResult::Set,
            Err(e) => SetResult::SetError(wire_weaver::Error::Common(e)),
        }
    }

    pub(super) fn get_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> GetResult<Pull, wire_weaver::Error<'_, GpioError>> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        GetResult::Value(plug::pull(&port, pin))
    }

    pub(super) fn set_gpio_pin_speed(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        value: Speed,
    ) -> SetResult<wire_weaver::Error<'_, GpioError>> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let Some(bits) = plug::speed_bits(value) else {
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
    ) -> GetResult<Speed, wire_weaver::Error<'_, GpioError>> {
        let Some(p) = plug_pin(index_chain) else {
            return Unimplemented.into();
        };
        let (port, pin) = now(p);
        GetResult::Value(plug::speed(&port, pin))
    }

    pub(super) fn gpio_pin_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<ww_gpio::PinCapabilities<'_>> {
        let Some(p) = plug_pin(index_chain) else {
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
