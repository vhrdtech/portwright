//! `gpio[]`: GPIO banks, 0 = the plug's SBU1, SBU2, 1 = the header's H0..H3 (`ww_gpio::Bank`,
//! API-15).
//!
//! The banks' pins (`portwright_board::gpio`) change through `src/pins.rs`: a pin out of analog mode is held for its
//! bank, so an SWD session, `i2c[]` and the bank refuse each other, and every change passes the board's pin rules
//! (`portwright_board::pins::check`), the plug's those of the SBU path (`src/plug_gpio.rs`). H1 / H2 are `uart[1]`'s
//! until a mode change out of analog takes them ([Pin::set_mode]); once both are analog again `uart[1]` has them back.
//!
//! `event` works in every input mode and for an output's own edges, while the bank holds the pin. It ends when the pin
//! goes to analog mode, by `header.release_io` too, and on the plug when the SBU path goes down, within one turn of
//! the server task then: the host gets the edges from before and the end of the stream.

use super::clients::{Servers, in_use_by_other, owner_or_usb};
use super::debug::common_error;
use super::{Client, Context, ServerState};
use crate::pin_events::{self, LineTaken, Next};
use crate::{pins, plug_gpio, vio};
use cnt::cnt;
use portwright_api::{Cause, McuPin, PinMode};
use portwright_board::clients::Owner;
use portwright_board::gpio::{self as bank, Bank, BankPin};
use portwright_board::pin_events::{self as rules, Edge, LINES, Sources, Taken};
use portwright_board::pins::{Change, Denied, Holder, Port};
use portwright_board::sbu;
use wire_weaver::prelude::*;
use ww_client_server::StreamSideband;
use ww_client_server::stream::StreamHead;
use ww_gpio::{GpioError, Level, Mode, Pull, Speed};
use ww_stream::tx::Counted;

const MODES: [Mode; 5] = [
    Mode::PushPullOutput,
    Mode::OpenDrainOutput,
    Mode::Input,
    Mode::HighZ,
    Mode::Analog,
];
const PULLS: [Pull; 3] = [Pull::None, Pull::Up, Pull::Down];
const SPEEDS: [Speed; 4] = [Speed::Slow, Speed::Medium, Speed::Fast, Speed::VeryFast];

/// Events of all pins sent per turn of the server task, so requests keep being served.
const EVENTS_PER_TURN: usize = 16;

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

/// The index of the pin at `chain` among those with events.
fn event_index(chain: [ww_client_server::ResourceIndex; 2]) -> Option<usize> {
    let bank = Bank::at(chain[0].get().0)?;
    rules::index(bank, usize::try_from(chain[1].get().0).ok()?)
}

/// `gpio[].pin[].event` of every bank pin.
pub(super) struct PinStreams {
    streams: [Counted; LINES],
    owners: [Owner<Client>; LINES],
    /// The pin looked at first in the next step: each gets its turn.
    first: usize,
}

/// What the server sends next for the pin at `index`.
struct ToSend {
    index: usize,
    client: Client,
    /// `None`: the stream ends.
    edge: Option<Edge>,
}

/// Serializes `edge` of the pin at `index`, or the end of its stream, into `buf`.
#[inline(never)]
fn write_event(
    index: usize,
    edge: Option<(&StreamHead, Edge)>,
    buf: &mut [u8],
) -> Result<usize, ShrinkWrapError> {
    let (bank, pin) = rules::at(index);
    let stream = super::server_impl::stream_data_ser().gpio(bank).pin(pin);
    let bytes = match edge {
        Some((head, edge)) => stream.event(head, &edge.to_api(), buf),
        None => stream.event_sideband(StreamSideband::Close, buf),
    };
    bytes.map(|b| b.len())
}

impl PinStreams {
    pub(super) const fn new() -> Self {
        Self {
            streams: [const { Counted::new() }; LINES],
            owners: [const { Owner::new() }; LINES],
            first: 0,
        }
    }

    /// The next edge or end of a stream, the pins in turn. `None`: nothing waits.
    // not in the server task's future, where it costs more flash
    #[inline(never)]
    fn next_to_send(&mut self) -> Option<ToSend> {
        for _ in 0..LINES {
            let index = self.first;
            self.first = if index + 1 < LINES { index + 1 } else { 0 };
            let (stream, owner) = (self.streams.get_mut(index)?, self.owners.get_mut(index)?);
            if !stream.is_attached() {
                continue;
            }
            if rules::at(index).0 == 0 && plug_gpio::path_lost() {
                pin_events::close(index);
            }
            let client = owner_or_usb(owner);
            let edge = match pin_events::take(index) {
                Next::Idle => continue,
                // goes out with the next edge
                Next::Send(Taken::Lost(count)) => {
                    stream.lost(u64::from(count));
                    continue;
                }
                Next::Send(Taken::Edge(edge)) => Some(edge),
                Next::Ended => {
                    stream.detach();
                    *owner = Owner::new();
                    None
                }
            };
            return Some(ToSend {
                index,
                client,
                edge,
            });
        }
        None
    }

    /// After a request of `client`: who has which stream now. A closed one frees its line.
    #[inline(never)]
    pub(super) fn settle(&mut self, client: Client) {
        for (index, (owner, stream)) in self.owners.iter_mut().zip(&self.streams).enumerate() {
            let is_open = stream.is_attached();
            if !is_open && owner.get().is_some() {
                pin_events::close(index);
            }
            owner.settle(client, is_open);
        }
    }

    /// The link of `client` is down.
    #[inline(never)]
    pub(super) fn client_down(&mut self, client: Client) {
        for (owner, stream) in self.owners.iter().zip(&mut self.streams) {
            if owner.get() == Some(client) {
                stream.detach();
            }
        }
        self.settle(client);
    }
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

    /// Whether the pin shows its levels to its bank now, for events.
    #[inline(never)]
    fn check_watchable(&self) -> Result<(), CommonError<'static, Cause>> {
        let holder = self.of_bank.holder;
        match pins::holder_of(self.of_bank.mcu) {
            Some(by) if by != holder => return Err(common_error(Denied::InUse(by))),
            Some(_) if self.mode_and_pull().0 != Mode::Analog => {}
            _ => {
                return Err(CommonError::WrongState {
                    reason: Detail::text("the pin is in analog mode"),
                });
            }
        }
        match self.plug {
            Some(_) => plug_gpio::path_ready(),
            None => Ok(()),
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
        index_chain: [ww_client_server::ResourceIndex; 2],
        enabled: ww_gpio::IoPinEnabledEvents<'_>,
    ) -> GpioResult<'_, ()> {
        let Some(index) = event_index(index_chain) else {
            return Unimplemented.into();
        };
        Ready(
            Sources::from_api(&enabled)
                .map_err(|_| CommonError::Unsupported)
                .and_then(|sources| self.open_pin_events(index_chain, index, sources))
                .map_err(|e| {
                    cnt!(gpio_events_refused: u32);
                    wire_weaver::Error::Common(e)
                }),
        )
    }

    #[inline(never)]
    fn open_pin_events(
        &self,
        chain: [ww_client_server::ResourceIndex; 2],
        index: usize,
        sources: Sources,
    ) -> Result<(), CommonError<'static, Cause>> {
        let owner = self.pin_events.owners.get(index);
        if !owner.is_some_and(|owner| owner.allows(self.active)) {
            return Err(in_use_by_other());
        }
        if let Some(p) = bank_pin(chain) {
            p.check_watchable()?;
        }
        pin_events::open(index, sources).map_err(|LineTaken| CommonError::InUse {
            by: Detail::text("another function on this EXTI line"),
        })
    }

    // the line is freed in `PinStreams::settle`
    pub(super) fn close_gpio_pin_event(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 2],
    ) {
    }

    pub(super) fn stream_gpio_pin_event(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> &mut Counted {
        match event_index(index_chain) {
            Some(index) if self.pin_events.owners[index].allows(self.active) => {
                &mut self.pin_events.streams[index]
            }
            _ => &mut self.unopened,
        }
    }

    /// Sends the edges waiting to the clients that have the streams open, and the end of a stream whose pin left.
    pub(super) async fn pin_events_pump(&mut self, servers: &mut Servers) {
        for _ in 0..EVENTS_PER_TURN {
            let Some(next) = self.pin_events.next_to_send() else {
                return;
            };
            let Some(stream) = self.pin_events.streams.get_mut(next.index) else {
                return;
            };
            // the stream is attached here, so an edge always gets its head
            let head = next
                .edge
                .and_then(|edge| Some((stream.head(1, Some(edge.time()))?, edge)));
            let item = head.as_ref().map(|(head, _)| (stream, head));
            let mut ser = |buf: &mut [u8]| {
                write_event(next.index, head.as_ref().map(|(h, edge)| (h, *edge)), buf)
            };
            if servers
                .send_event(next.client, item, &mut ser)
                .await
                .is_err()
            {
                cnt!(gpio_event_send_errors: u32);
            }
        }
        // more may wait: go on in the next turn
        crate::ww::OBSERVE.wake();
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
            events: true,
            name: MaxLen::new_unchecked(p.of_bank.name),
        })
    }
}
