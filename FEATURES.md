# Portwright features and roadmap

This file is the single source of truth for what Portwright's firmware, host library and CLI do, what is broken and
what is planned, for humans and AI agents alike. [CHANGELOG.md](CHANGELOG.md) records what changed and when; the
[design docs](design/index.md) say how things should work; this file records the current state.

Last full review: 3 Oct 2026 (commit `c702f0d`, 0.1.0). Built from the code, the design docs, `developer-notes.md`,
`bedrock_fw.json` and the B153A bring-up notes in our internal tracker.

## How to use this file

- **Status** of each item:
  - ✅ done (for hardware: tested on a board, the note says which revision)
  - 🚧 in progress or partially done (the note says what is missing)
  - 🧪 implemented, builds, not tested on hardware yet
  - 🐛 implemented, but with known bugs
  - ⬜ stub: command, types or API exist but do nothing yet
  - 📋 planned
  - 💡 idea, not committed to
  - ⛔ blocked (the note says on what)
  - 🔍 probably done or obsolete, needs a check before closing
- **IDs** (`CLI-3`, `FW-5`) are stable: never renumber or reuse one. New items take the next free number of their
  area. Use the ID in commit messages, CHANGELOG entries and code `TODO`s (`// TODO(FW-8): ...`).
- **Target**: `revB` marks what testers need on the rev B dongles (end of 2026), `v1.0` what the CrowdSupply
  launch needs. No tag means not scheduled.
- Items are grouped by area. Each area lists what works first, then open items by priority.
- When finishing work, update the item in the same commit: mark it ✅ (or 🧪), add a pointer (module, command, API
  method) and move it up to the done items of its area. Don't delete done items. Items that turn out obsolete go to
  [Dropped and superseded](#dropped-and-superseded) with a one-line reason.
- A bug you find but don't fix gets an entry (🐛 on the feature, or a new item) with what triggers it.
- Small code-level gaps stay as `TODO` comments; only those that limit users or block a feature get an item.

## Firmware (`FW`)

- 🧪 **FW-1 Firmware base**: embassy on STM32G0B1CE, 64 MHz from HSI16 + PLL, USB clock from HSI48 trimmed by CRS,
  embedded_bedrock template 0.5.0 (`bedrock_fw.json`), defmt over RTT, `cnt` RAM and backup-register counters,
  fault handlers. 2K config page reserved at the end of flash (`memory.x`), not used yet. Stack overflow protection
  by flip-link (`linker` in `fw/portwright/.cargo/config.toml`; until 15 Oct 2026 the template's `build.rs` line had no
  effect): the stack sits below `.data` / `.bss` and an overflow faults. Not yet checked on a board.
- ✅ **FW-2 LEDs**: power and status LEDs on PF0 / PF1 with on / off / blink / breath animations and perceptual
  brightness (`src/led.rs`). B153A. Animation, math and driver loop from embedded_bedrock's `bedrock_led` (DEV-12,
  shared with rePort); `src/led.rs` sets up TIM14 / TIM15, `ww/leds.rs` takes the identify bookkeeping and the
  brightness peaks from `bedrock_led::indication`. What they show: the red power LED (PF0) plug VBUS (FW-72), the
  green status LED (PF1) the common bedrock `OK` breath (`bedrock_led::look`, DEV-15).
- ✅ **FW-72 Red LED shows plug VBUS**: on while plug VBUS is on, off while it is off, a 250 ms blink after a fault
  or a guard trip, set where the enable pin is driven (`Power::apply`, `src/power.rs`). A host's `debug.led_set` or
  `leds.identify` shows until the next VBUS change. The green LED breathes (`OK`) instead of the heartbeat. Tested on B153A.
- ✅ **FW-3 ADC sampling**: continuous ADC1 into a DMA ring buffer with hardware oversampling and calibration;
  VDDA, die temperature, input voltage, input current, button / switch input, optionally P0 / P2 / P3
  (`src/adc.rs`, `adc::latest()`). B153A. Current sign: positive = charging the DUT (computer to DUT), negative =
  the DUT feeds the computer (0.1.1, from the schematic; check on the bench).
- 🧪 **FW-4 Button and slide switch**: decoded from one ADC input (PA7) with debounce, edges and press duration
  (`portwright_board::button`, fed by `src/button.rs`), with rev B's levels (notes_b153b.md N18). The switch is read
  only while the button is released (70 mV between on and off, 17 mV while pressed), from the mean of 4 readings; held
  since boot it is unknown until the release. Unit tests: 2 % resistors, 5 mV offset, VDDA 3.0 to 3.6 V, sweeps and
  bounce. Rev A's levels ran on B153A. Not run on a rev B board; to check: `pw adc read button` in all four states
  against 3.30 / 3.23 / 1.65 / 1.63 V at VDDA 3.3 V, then 20 presses with the switch on and 20 with it off log no
  switch edge.
- ✅ **FW-5 USB hub bring-up**: hub works after I2C init (B153A, 29 Sep 2026; `examples/usb_serial.rs`). PF2 is
  NRST on this MCU, hub reset moved to PC13 for rev B.
- 🧪 **FW-6 Hub configuration**: bring-up moved from raw SMBus bytes to the `usb251xb` crate (`src/hub.rs`,
  `hub_config()`): same VID 0x0424 / PID 0x2512 (Main, USB2512B) / DID 0x0BB3 / config bytes as the FW-5
  bring-up, plus the port 2 and port 4 D+/D- polarity swap (`PortSwap`, `hw_b153a.md` §6) that the FW-5 bring-up
  never wrote, and a VID/PID readback logged right after configuring, using the crate's SMBus block-read framing
  (register address, then count + data) instead of the plain register read that used to come back as 0.
  Tested 14 Oct 2026 on B153A (J-Link via a dev PC): HUB-1 (config/attach) and HUB-5
  (VID/PID readback, now `0424/2512` instead of 0) confirmed, `hw/b153_portwright/test/verify_b153a.md`.
  HUB-7 (the port swap itself, needs a device on the plug) not yet done — landing as is, HUB-7 later.
  21 Oct 2026 (FW-46): B129A on the plug enumerated at full speed behind the port 2 swap, so the swap is right on
  B153A (unswapped it comes up low-speed).
- 🧪 **FW-7 USART on SBU with automatic TX/RX flip**: bridge to the host (CDC-ACM or over WireWeaver), flip by
  cable orientation. ^revB
  Built, not tested on a board (`fw/portwright/src/sbu_uart.rs`, served as `uart[0]` by API-14; CDC-ACM is API-20).
  USART3 through the TXS0102: TX PB8 / RX PB9; swapped, TX PB9 (CR2.SWAP) and RX USART1 on PB7; `Auto` reads the
  idle levels of PA1 / PA0 with pull-downs and the shifter off, and listens on both receivers (FW-87). Back-feed guard (`portwright_board::sbu::may_drive`): with
  `prevent_back_feed` SBU_OE stays low until plug VBUS is on or a line idles high, polled every 5 ms. RX is a DMA
  ring read in chunks that end on an idle line; TX a 2 KiB credit pipe, buffers as the header UART has them (FW-42);
  break holds TX low by GPIO, up to 5 s.
  Monitor: USART1_RX on PB7 (line A) and USART3_RX on PB9 (line B), each with its own ring. Limit: a DUT on its own
  supply that loses it while the shifter is on is not seen until the next `configure`.
  Check on B153A:
  - loopback (SBU1 to SBU2 on a breakout) at 115 200 Bd and 1 Mbaud, `Normal` and `Swapped`;
  - `Auto` against a DUT whose TX idles high, both cable orientations;
  - `monitor` tags line A and line B with two DUT TX lines;
  - `configure` answers `InUse` while a probe-rs session holds SBU, and SWD answers `InUse` while `uart[0]` is open;
  - with `prevent_back_feed` and the DUT unpowered: SBU_OE low, no level on SBU1 / SBU2 (scope);
  - after `sbu.release`: PA0, PA1, PB7, PB8, PB9 analog, PB2 and PC15 low (registers via J-Link).
- ✅ **FW-84 Plug UART `Auto` waits for a line to idle high** (`portwright_board::sbu::{resolve, UartGuard}`,
  `fw/portwright/src/sbu_uart.rs`): with `plug.orientation` `Auto`, a port opened before the DUT has power stays
  parked (SBU_OE low, PA0 / PA1 pulled down) while neither SBU line reads high, looks every 1 ms, and runs in the
  orientation of the line that goes high. It took `Normal` before and never looked again, so a console opened before
  `pw power on` received nothing on a swapped cable. Once resolved, a look with both lines low keeps the orientation
  while plug VBUS is on (a start bit) and forgets it while VBUS is off. The back-feed guard no longer takes a line
  read high while plug VBUS was on as the DUT's own supply: VBUS going off parks the port, and a line still high
  after 200 ms (`SUPPLY_DECAY_MS`) counts as own supply. Before, a DUT powered by plug VBUS kept being driven after
  `pw power off` once its TX had been seen high. Release FLASH +296 B (text 337,940 to 338,236 B), RAM +8 B.
  Tested 11 Dec 2026 on B153A rev A (204B319B5431, release build) with a NUCLEO-G0B1RE running
  `fw/console_target` on a swapped bench: before the fix `pw uart expect phase --timeout 8s` opened before
  `pw power on` timed out (exit 5); after it, 3 of 3 runs matched, and `pw uart open` received every line from the
  banner's tail on, the first 15 to 20 banner bytes lost with 1 or 2 framing errors (the DUT talks 6 ms after
  power-on, the shifter is on 0.4 ms after its TX goes high). Power-first and orientation `swapped` set by hand
  receive as before. `pw uart monitor` (guard always on) parks within 1 ms of `pw power off` and stays parked.
  Not tested: the other cable orientation (the bench is wired swapped), and a port with `prevent_back_feed` on,
  which `pw uart open` could not ask for (FW-85). Since FW-87 a line port listens rather than waits once the guard
  allows driving. The `Orientation::Auto` doc comment in `portwright_api` still says
  `Auto` acts as `Normal` outside SWD; fixing it needs an API version bump.
- ✅ **FW-85 Plug UART back-feed guard on by default** (`fw/portwright/src/settings.rs`,
  `pw settings set uart_plug --back-feed-guard on|off`, Python `UartConfig.replace`): `device.settings.uart_plug`
  defaulted to `prevent_back_feed: false`, so `pw uart open`, `expect`, `pty` and `trace` drove SBU toward an
  unpowered DUT, though the book says the guard is on. `uart_plug` moved to settings slot 7 with the guard on, slot 6
  retired: ww_settings stores only what differs from the default, and a stored slot 6 could only hold the old default
  (nothing could set the flag), so a new default would have left it off on every board that had saved a baud rate.
  Such a board's plug UART line goes back to 115200 8N1 once. Tested 11 Dec 2026 on B153A rev A (204B319B5431,
  release build): stored `back-feed guard off` read `on` after the update, the other settings kept; with VBUS off
  `pw uart break` answers no power (exit 4).
- ✅ **FW-87 Plug UART `Auto` keeps the first line after the DUT boots** (`portwright_board::sbu::{Drive,
  UartGuard}`, `fw/portwright/src/sbu_uart.rs`): with FW-84 a console opened before power-on resolved the
  orientation only once a line idled high, and lost the DUT's boot banner. Now a line port listens as soon as the
  back-feed guard allows driving: shifter on, TX pin an input, USART3 on SBU2 and USART1 on SBU1 forwarding; the
  first chunk without a line error sets the orientation and that receiver goes on, TX moved to PB9 by CR2.SWAP for
  `Swapped` (a new `Uart` would put PB8 on USART3_TX for a moment and drive the DUT's TX net). A running session
  that sees VBUS cycle with the DUT off listens again; a silent DUT is resolved by a 100 µs look at the idle levels
  every 250 ms, skipped while bytes arrive; bytes sent before the orientation is known are lost, as while parked.
  Release FLASH +3,148 B (339,172 to 342,320 B, text+rodata+data, against main), RAM +424 B. Tested 11 Dec 2026 on
  B153A rev A (204B319B5431, release, guard on) with the NUCLEO-G0B1RE `fw/console_target`, swapped bench, `auto`:
  `pw uart expect console_target --power-cycle` 10 of 10 with the banner from its first byte, console opened before
  `pw power on` 10 of 10, no byte above 0x7F in the logs; echo works; `swapped` set by hand 3 of 3; pytest-portwright
  with `auto` (banner first, phases, echo, peak < 1 A, clean log) 5 of 5, twice. Not tested: the other cable
  orientation (bench wired swapped).
- 🧪 **FW-94 First request after a flash can time out**: a fault of the host, not of the firmware. The `ww` hub took a
  device's API apart on its only thread. New firmware has an API the hub does not know yet, so the first request waited
  longer than its limit and answered `Timeout` (exit 5). Fixed in wire_weaver 0.15.0 (SRV-106, CLT-104), `ww` 0.8.0.
  - **Shown on B153A rev A (23 Dec 2026)** with `pw` and firmware 0.34.0 and the `ww` of 11 Dec: the first request
    after 3 of 3 updates timed out through the hub, and 0 of 12 requests did without it (`WW_HUB=off`). In one round
    the timeouts lasted 25 s.
  - **With `pw` 0.40.0 of `next` and `ww` 0.12.0** on the same board, empty definition cache, new hub: the first request
    answered after 3.1 s, the next in 40 ms, 2 of 2 rounds. Without an update before it.
  - **To check on rev B**: `pw device info` right after `pw fw update`, three times.
- 🧪 **FW-88 LEDs on rev B pins**: the pins of the board's own circuits are named in one place,
  `fw/portwright/src/board.rs`. Rev B drives `LED_RED` on PD0 (TIM16_CH1) and `LED_GREEN`
  on PD1 (TIM17_CH1), active high; it holds PF0 `HUB_I2C_EN` low (hub bus pull-ups off, the hub in its default mode,
  FW-52) and PF1 `PLUG_CC2_RD_EN` released, open drain (B5 open, `hw/b153_portwright/doc/notes_b153b.md` N4, N9,
  N12). PD0 is `LED_RED`, not a plug CC pin.
  UCPD2 on rev B enables CC2 only, the plug's A5 (PD2 / PD3); `debug` refuses PF0 / PF1 there. Built,
  not tested on a rev B board; the rest of rev B's pin map is FW-92. The book says so
  (`docs/reference/led_and_button.md`).
- 🧪 **FW-89 SWD host on rev B**: bit-banged SWD on the plug's SBU lines in both orientations, as CMSIS-DAP v2
  (`src/cmsis_dap.rs`, `src/swd.rs`), on the push-pull way of the SBU path (FW-97) under `Holder::Swd`. The commands run
  in `portwright_dap::dap`, host-tested against a simulated target; `dap-rs` and the SPI mode are gone.
  - **Turn-round**: `sbu_path::swdio()` turns SWDIO inside each access while the path is ready. To the target: the MCU
    pin becomes an input, then the translator turns. Back: the translator turns, 125 ns pass (33 ns worst disable time),
    then the MCU drives. `portwright_board::sbu::turn`, tested on a simulated net for contention.
  - **SWCLK**: 10 kHz to 3 MHz. The bit loop is the limit (about 21 cycles a bit, measured on rev A). The translators
    would allow 4.1 MHz at VIO 1.2 V, 5.1 at 1.5 V and 5.3 or more from 1.8 V up. `swd.session` reports the rate in use.
  - **Plug CC**: a session makes the plug the source of a debug accessory: Rp 3 A on A5 (UCPD2), 12K to 3.3 V on B5
    (Q202, PA15). It ends with the session, a panic, a HardFault and any reset. No VCONN, no VBUS of its own.
  - **Who has the CC lines**: in a session plug VBUS on or off changes nothing; the plug's own Rp (FW-74) gives way.
    While the PD source, a `debug.ucpd_role` or the plug sink's Rd (FW-102) has them, the session runs without the drive
    (`swd_cc_held`). While a session has them, the PD source and `debug.ucpd_role` on UCPD2, `off` too, are refused with
    `CcHeldBySwd`; the plug sink asks again.
  - **Orientation**: `Auto` reads the levels at each connect while both lines receive: the target pulls SWCLK low and
    SWDIO high. Levels that tell nothing leave `Normal` (`swd_orientation_unknown`).
  - **Power**: without VIO or the I/O expander the connect fails (`swd_no_supply`); the path lets go when VIO goes.
    CMSIS-DAP cannot say why, so `Swd::check_supply` in core does: `NoPower` with `Cause::Vio`, as `pw swd memtest` prints.
  - **Not there**: SWO, JTAG and, on the plug, the target's reset have no pins (the header has a reset, FW-116).
    Their commands get the CMSIS-DAP answer for unsupported,
    `swd.mode` = `Spi` is refused. After `sbu.release` the debugger must connect again.
  - **A second Portwright through its receptacle**: SBU1 is SWCLK, SBU2 is SWDIO there, by fixed 100R. It needs only its
    own 3.3 V: the port protection (U401) then passes the lines without its firmware or CC. A firmware that hangs,
    panics or resets in a loop can be halted and flashed. NRST does not reach the receptacle, so there is no connect
    under reset. A firmware that takes PA13 or PA14, or stops the debug clock, is out of reach once it runs; U401
    connects up to 9.5 ms after power-up, so a power cycle does not surely catch it. SWCLK is also BOOT0 (10K down):
    it is low between accesses, so a power cycle starts the second board from its flash.
  - Built dev and release; not run on a rev B board. To check there (`hw/b153_portwright/test/verify_b153b.md` step in
    brackets):
    - IDCODE and a memtest of B129A at 100 kHz, 1 MHz and 3 MHz, VIO 1.8 and 3.3 V, both orientations by hand and
      `Auto`; at 1.2 V the IDCODE of a 1.2 V target (SBU-7).
    - SWDIO, the MCU pin PB9 and `SBU2_DIR` on a scope at the turn-round: no step from two drivers, MCU drive starts
      over 33 ns after DIR falls (SBU-7).
    - SWCLK on a scope against `pw swd` at 10 kHz, 400 kHz and 3 MHz; within 10 % (SBU-7).
    - Plug A5 and B5 against a B129A (5K1): over 0.7 V in a session, A5 the higher; 0 V after disconnect, an unplugged
      USB cable, a panic and a reset (PLUG-2).
    - VIO off in a session: both lines Hi-Z, probe-rs reports an error, a new connect works after VIO is on again.
    - A second B153B on the plug, blank and with a firmware in an endless loop: IDCODE, halt and flash (RCPT-3).
    - 24 h of connect, memtest, disconnect; no missed watchdog feed, API answers during a memtest (SYS-2).
- 🧪 **FW-116 SWD host on the header J701** (`src/swd_header.rs`, `src/swd.rs`): H1 = SWCLK, H2 = SWDIO, H3 = the target's
  reset. `swd.port` (API-83) selects plug or header, one session at a time; a change during a session is refused.
  - **Bit loop**: that of FW-89, instruction for instruction. The lines have pass FETs without a direction pin, so SWDIO
    turns with the MCU's pin alone (`sbu_path::Swdio` without `dir`).
  - **Pins**: H1 / H2 come from `uart[1]` as `i2c[1]` takes them, H3 at the first reset command. The losers answer `InUse`
    with `Cause::HeaderSwd` or `HeaderSwdReset`. SBU and the plug CC stay free, so `uart[0]` runs beside a session.
  - **Reset**: open drain. `DAP_SWJ_Pins` and `DAP_ResetTarget` work it (10 ms low, 10 ms to rise); on the plug they answer
    as before.
  - **SWCLK** (`turn::header_swclk_limit_hz`): 3 MHz at VIO 3.0 V and up and from 1.57 to 2.0 V, else 2.49 MHz. Calculated
    from the simulated rates of notes_b153b.md N14, not measured; no rate is given there below 1.65 V.
  - **Pull-ups**: `MCU_PU_EN` is on in a session below VIO 3.0 V. It also pulls PB6 / PB7 of the SBU path.
  - **An unpowered target**: H1 / H2 are low between accesses; in an access, or with the pull-ups on, about 0.9 mA can flow.
    A silent debugger loses the session after 30 min (FW-71). A panic or HardFault makes PB3 to PB5 analog.
  - **SPI1 would gain little as wired** (calculated): in master mode it drives data only on MOSI, which is H3, so with
    SWDIO on H2 it could only read. 4 MHz is its next step (64 MHz / 16) and the lines allow 5.6 MHz at 3.3 V. With
    SWDIO on H3 and the reset on H2 it could do both ways, and free the CPU during a transfer.
  - Own share of flash 2.95 KiB. Built dev and release; host tests on the simulated target. Not run on a rev B board. To check there:
    - IDCODE and memtest of an STM32 on four jumper wires at 100 kHz, 1 MHz and 3 MHz, VIO 1.8 and 3.3 V; a 1.2 V
      and a 2.5 V target at the capped clock.
    - `probe-rs --connect-under-reset` on a firmware that turns SWD off at start; the board's reset button in a session.
    - A console on `uart[0]` at 921 600 Bd during a memtest: no byte lost. `uart[1]` is back after the session.
    - H1 to H3 high-Z after disconnect, `swd release`, VIO off, a panic and a HardFault; the current into an unpowered board.
- 🧪 **FW-92 Rev B pin map beyond the LEDs**: every pin of the board's own circuits is in
  `fw/portwright/src/board.rs` (LEDs, hub, VBUS switch, ADC inputs, held pins), from the B153B netlist and
  notes_b153b.md N4, N7, N8, N9, N12, N15. A rev B build drives PB13 `PWR_EN` (R601 down), PC13 `~HUB_RESET` open
  drain (R303 up, R310), PF0 `HUB_I2C_EN` low, PF1 `PLUG_CC2_RD_EN` released; PB2 `PLUG_CC2` is a digital input
  (5.5 V with VCONN), PA1 `PD_EXT_IO` an input with its pull-down. UCPD1 keeps its dead-battery Rd through the HAL
  init and becomes a sink before the strobe (N7, RM0444 7.3.16), and its role stays Rd (`ucpd_role` refuses others).
  UCPD2 is strobed at init: no Rd on the plug, unless the board runs from it (FW-102). The hub runs in its strap mode
  as a USB2514B (Plus), without I2C (`debug.hub_read` answers Unsupported, FW-52). VIO runs from PA4 `VIO_SP` and PA6
  `CP_PWM` (FW-81). PA2 / PB14 `SBU_DIR` are high (the shifters
  read the SBU side) and PB12 is off until the SBU path needs them (FW-97). Every other rev B pin stays analog, held
  off by its pull: PA15's gate down. `debug` refuses them (`portwright_board::pins::refused`), and PC6 and PC7 too: on the B153B's _N variant pad 30
  is `PC6/VSS(N)`, tied to GND, and pad 31 `PC7/VDDIO2(N)`, tied to `+3V3_LDO`. Both stay analog, never driven, so
  N17's "PC6 low, PC7 high" does not apply. Functions without rev B pins answer Unsupported
  (`portwright_board::pins::supported`): the SWD host (its CMSIS-DAP interface is not on USB). The plug's SBU
  functions run on the SBU path (FW-97). The relay, header
  VBUS, plug data cut, `usb_cycle` and U601's fault output run through the expander (FW-96); PWR_EN is a timer output
  that the comparator cut opens (FW-76). The host's net table is `portwright-core/src/nets.rs`. Not run on a rev B
  board.
- 🧪 **FW-96 TCA6408 expander on rev B**: U202 at 0x20 on the internal bus PC14 / PC15 (bit-banged, shared with the
  hub, pull-ups from PF0 `HUB_I2C_EN`, reset by NRST) has P0 `RELAY_EN`, P1 `VBUS_HDR_EN`, P2 `SBU_TO_USB`, P3
  `DATA_CUT`, P4 `~FLT` (U601 and the TPD6S300As), P5 `SBU_OD_EN`, P6 `VIO_DISCH`, P7 `SBU_PU_EN`. The logic is
  `portwright_board::expander` and `soft_i2c`, unit-tested on a simulated TCA6408A, RESET_N and clock: outputs from a
  shadow register, output register before direction register, every write read back, `HUB_I2C_EN` low while the hub's
  RESET_N rises. `fw/portwright/src/expander.rs` is the one task that owns the bus and PC13; requests only change what
  it shall write. It polls `~FLT` every 10 ms (`FAULT_POLL_US`), a fault of the plug's VBUS. A bus error is tried 3
  times, counted (`expander_bus_errors`), then every output goes off; a bus that fails with a switch on resets the MCU,
  whose NRST resets the expander. Meanwhile the relay, header VBUS, plug data cut and `usb_cycle` answer `Refused` with
  `Cause::ExpanderBus`. Header over-voltage to `VBUS_HDR_EN` low: up to one ADC update (~15 ms) to detect, then
  0.7 ms of bus time, 1.4 ms during a hub reset, 14 ms when the bus fails. The SBU outputs have typed access
  (`expander::set_sbu`), which the SBU path writes (FW-97); `VIO_DISCH` is VIO's (FW-81).
  Not run on a rev B board. To check there (`hw/b153_portwright/test/verify_b153b.md` step in brackets):
  - Scope PF0 and RESET_N (TP302) at power-on and at `pw` `hub.recover`: PF0 low from before the rise until RESET_N is
    above 2.0 V; the hub and the dongle enumerate both times (HUB-5).
  - SCL / SDA: 100 kHz at most, low level below 0.4 V, no transfer while RESET_N is low.
  - Relay on: RL1 to RL2 below the on-resistance limit at 100 mA; off: above 1 MOhm at 20 V (HDR-4).
  - Header VBUS on at 5 V: J701.10 within 0.2 V of VBUS at 100 mA; off: below 0.5 V into 10K; again at 20 V with
    `--allow-voltage` (HDR-5). `+3V3` and the hub stay up when it switches on into a load.
  - Header VBUS with its limit below a PD voltage step: scope from VBUS crossing the limit to `VBUS_HDR_EN` low, 16 ms
    at most.
  - Data cut and `pw usb cycle`: the plug's device leaves the host and comes back (HUB-3).
  - `~PWR_FLT` pulled low with plug VBUS on: `plug.vbus` reads `Fault` within 60 ms (VB-7).
  - SDA shorted to GND: with everything off, the four functions are refused and work again after the short; with the
    relay on, the MCU resets and the relay opens. Counters `expander_lost`, `expander_forced_resets`.
  - NRST pulse with the relay and header VBUS on: both go off, no glitch on any output at boot (MCU-3).
- 🧪 **FW-97 Rev B SBU path**: SBU1 / SBU2 reach the MCU through the LSF0102 (open drain, PB10 / PB11, `SBU_OD_EN`)
  and two SN74LXC1T45 (push-pull, PB8 / PB9, direction PB14 / PA2), or hub port 4 (`SBU_TO_USB`).
  `portwright_board::sbu::path::Path` decides the order, unit-tested over every transition; `src/sbu_path.rs` drives
  the pins and the expander outputs. A line transmits only while the expander confirms the pull-ups off and the
  LSF0102 isolated; the LSF0102 is used 20 ms after its release; every change of function or orientation, VIO off or
  changing, a lost expander, a panic, a HardFault and any reset (a watchdog reset pulls NRST) lead through the state
  where nothing drives. Served on it: `uart[0]` with auto orientation, `i2c[0]` (I2C2, or I2C1 flipped), `gpio[0]`,
  `sbu.level`, `sbu.pullups`, `sbu.route_usb`. The UART listens on the open-drain side until it knows the
  orientation. In `gpio[0]` a push-pull output on one line excludes open drain and pulls on the other
  (`Cause::SbuShifter`, `sbu::gpio::PlugBank`). Without VIO they answer `NoPower` with `Cause::Vio`, except USB, which
  needs none; `pw` then says to run `pw vio set 3.3`. The mock runs the same `Path` and `PlugBank`
  (`portwright_mock/src/sbu.rs`). The SWD host (FW-89) uses `Route::PushPull` with a direction per line.
  Speed limits, not measured: UART 8 MBd both ways, I2C 400 kHz. The io_protection simulation s28 runs both at VIO 1.2,
  1.8 and 3.3 V. The SN74LXC1T45, which the UART receives through, passes 10 Mbps or more between 3.3 V and 1.2 or
  1.8 V (SCES934A p. 15, 6.12); 2.5 V is in neither. The limits of notes_b153b.md N14 are the header's full lines.
  Built dev and release; not run on a rev B board. To check there (`hw/b153_portwright/test/verify_b153b.md` step in
  brackets):
  - Push-pull at VIO 1.2, 1.8 and 3.3 V on both lines: high within 0.1 V of VIO, low below 0.2 V at 1 mA; received
    levels read back on PB8 / PB9 (SBU-3).
  - I2C read at 400 kHz, native and flipped, at 1.8 and 3.3 V (SBU-4). `sbu.pullups` on: 2.2K +-10 % to VIO (SBU-5).
  - `adc.read` of 0.5 V and 1.5 V on each line within +-20 mV (SBU-6).
  - `uart[0]` both ways round at 115200 Bd and at the limits above. USART6 with SWAP receives on PB8 (AF8), USART3
    (AF4) on PB8 / PB9.
  - Scope both lines, the direction pins and `SBU_OD_EN` while the function, the orientation and VIO change: no drive
    before `SBU_OD_EN` and `SBU_PU_EN` are low. A receive line that nothing drives: no counter runs away.
  - VIO off, SDA of the expander shorted, a panic and a halted core (watchdog) while SBU1 transmits: the line goes Hi-Z.
  - `sbu.route_usb` on: a USB device on the plug's SBU lines enumerates on hub port 4.
- 🧪 **FW-98 Rev B sense inputs**: PA5 `VBUS_PLUG_S` (plug VBUS, 10K / 1K62 as PA3) and PA0 `VIO_S` (VIO through
  1K). PA5 is in the ADC's base sequence (`src/adc.rs`): `meter.vbus_plug` serves it averaged (API 0.13.0), `pw power
  status` shows it. Above 22 V for 3 ms on PA3 or PA5 both VBUS switches go off, whatever the mode, latched as
  `Tripped(VbusAboveRating)` (`portwright_board::power::HoldWatch`, N19). Cost of the 6th conversion: a base sequence
  takes 714 instead of 622 µs, 20 instead of 24 of them fill one ADC update, and the update the guard runs on comes
  every 14.3 instead of 14.9 ms, so the guard is not slower; the largest `meter.window` is 14.3 ms and samples come at
  1.4 kHz. The 22 V cut comes 3 to 18 ms after the rise. VIO gates the SBU reads and is not an `adc` channel. Not run
  on a rev B board. Check: `pw power on --allow-voltage 21V`, a current-limited bench supply on the receptacle's VBUS:
  20.5 V stays on, a step to 22.5 V turns PB13 and plug VBUS off in under 20 ms (scope), reported as `over-voltage`
  (the mode's 21 V limit) or `above_rating`, and a mode write is refused until it is lower; `pw power status` against a DMM at 5, 9 and 20 V; a 20 V hot plug does not trip it.
- ✅ **FW-99 ADC on the pins in the default build**: `adc-api` is a default feature again, and `adc` reads the plug's
  SBU lines (`sbu1` / `sbu2`: PB10 / PB11 behind the LSF0102) and the
  plug's VBUS (`vbus_plug`, PA5). A read switches the ADC task to a larger set: H0, then SBU1,
  SBU2 and VIO; a sequence takes 714, 806 and 1082 µs on rev B (plug VBUS is in the base set since FW-98; `src/adc.rs`,
  `ww/adc.rs`). A pin is read only while no function holds it (`InUse` with the holder); the SBU lines need
  VIO on (FW-81), else `NoPower` with `Cause::Vio` (API 0.12.1, wire w4.3), and a read opens the LSF0102 while the
  SBU path does not use it. Counter RAM buffer 96
  to 112 words. The mock serves the same channels with scene levels (the booting board idles SBU2 at 3.29 V and wires
  its 1.2 V core supply to H0); a bare `pw adc read` shows the
  SBU lines. The channels name their unit by identity (`SIExpr::Ref`): the capabilities reply shrinks from 741 to
  351 B. Flash, release, measured 14 Dec 2026 against next a70fd0a: rev A default 325.12 to 344.75 KiB (68.40 %), rev
  B 301.61 to 321.22 KiB (63.73 %); RAM 113.21 KiB (78.62 %). `adc-api` costs 19.0 KiB, 13 KiB of it the SIExpr
  codec and the 412 B `ChannelInfo` (wire_weaver P2401#14dec-0901). The dev image keeps its checks in the firmware's
  own crates only: rev A 439.12 to 400.96 KiB (79.56 %), rev B 372.72 KiB (73.95 %); with checks everywhere it
  was 461.36 KiB (91.54 %). Built for rev A and rev B, dev and release. On B153A, 14 Dec 2026, 0.38.0 rev A release
  flashed with `pw fw update`: `vbus_in` 5.027 V, `current` 6 mA, `vdda` 3.359 V, `temperature` 32 C, `button` 2.935 V,
  `h0` 0.007 V, `sbu1` 0.064 V, `sbu2` 0.043 V (H0 and SBU undriven); `vbus_plug` refused plainly. Rev B not run.
  On B153A check: `pw adc read` lists every channel; `sbu1` / `sbu2` follow a wire and answer `InUse` while
  `pw gpio` has SBU; `vbus_plug` is refused and names `vbus_in`.
- 🧪 **FW-109 The target's signal level on the plug's SBU lines**: `vio.detect` (API-79) finds an unknown level and sets
  VIO to it, and `uart[0]` measures the lines before it drives them. The decisions are `portwright_board::vio::target`,
  unit-tested; the mock runs the same (`portwright_mock/src/target.rs`), the firmware part is
  `fw/portwright/src/target.rs`.
  - **How a level is found.** The ADC sees the lines only through the LSF0102, which passes up to about VIO, so a low
    VIO hides a higher level. VIO goes to 3.3 V, the SBU path to the quiet route the UART starts on (open-drain side,
    both translators receive), the pull-ups off. Each reading is the highest voltage of its 14 ms, so a talking line
    reads its idle level. The first one is against the MCU's 40 kΩ pull-downs: a line at 0.3 V or more is held by the
    target. Only held lines go analog then, where the MCU's pulls are off (RM0444 Rev 6 p. 236, 7.3.13), and two
    readings in a row have to agree within 50 mV. The other line keeps its pull-down, so it cannot float.
  - **Is 3.3 V on the shifter safe for a 1.2 V target?** LSF0102, SDLS972B: 3.3 V on VREF_A is inside the ratings
    (p. 5, 5.1 and 5.3: up to 5.5 V on every pin). The switch has no driver of its own (p. 11), so with nothing pulled
    on the MCU's side it is a closed switch into an analog pin. It is outside the translation guideline, which wants
    VREF_A to be the lowest level (p. 13, Table 8-2, note 1): a 1.2 V line is measured then, not translated. Into the
    target flows leakage only: LSF0102 up to 5 µA (p. 6, 5.5), SN74LXC1T45 up to 2 µA (SCES934A p. 7). A 3.3 V target
    feeds up to 69 µA into the board and reads 2.7 to 5.6 % low (io_protection s28).
  - **Levels.** 1.2 V for 1.1 to 1.3 V, 1.8 V for 1.65 to 1.95 V, 2.5 V for 2.3 to 2.7 V (the ranges of SCES934A p. 9,
    6.6), 3.3 V from 3.0 V up. Below 0.9 V a line has no level.
  - **No level is said, never guessed.** No power and a silent target give `Silent`; no steady reading in 8 `Changing`; a voltage between the windows `Unusual`; two different levels `Differ`.
    VIO then goes back to what it was. A pull-up counts as a level. No reading of the ADC is `NotMeasured`.
  - **`uart[0]`.** Before it drives, and again when VIO changed, it measures at the VIO that is set, about 70 ms; it
    receives meanwhile, and bytes to send wait. A line below 5/6 of VIO parks the port, whatever the other line does and
    also when it is not steady: nothing is driven, a break or a pin level answers `WrongState` (`Cause::TargetLevel`),
    `pw uart` warns (CLI-85), and it measures again every 500 ms or when VIO changes. It measures too while orientation
    `Auto` listens: a 1.2 V line never reads high at VIO 3.3 V, so `Auto` alone would listen for ever. Without a reading
    of the ADC the port stays parked and tries again.
  - **A silent target.** For 2 s after plug VBUS came on, or after the port opened with VBUS on, a target that holds no
    line may still start: the port does not drive, measures every 100 ms, and bytes to send wait. After that, or
    without plug VBUS, the level is unknown: the port drives, and `vio.target` says why. It cannot see a level above
    VIO, or one that appears later while it drives. `LevelCheck` in `portwright_board::vio::target` decides this.
  - H1..H3 are on VIO too: `detect` is refused while `gpio[1]` or `i2c[1]` has them, and `uart[1]` stops meanwhile.
  Host tests and the mock only; not run on a board yet. To check there, with a bench supply through 1 kΩ on SBU2:
  - `pw vio detect` at 1.2, 1.8, 2.5 and 3.3 V: the level is found; `sbu2_v` within 20 mV of a DMM, at 3.3 V up to 5.6 %
    low.
  - 1.2 V, with an ammeter in series, during `pw vio detect`: under 10 µA either way, and the line stays below 1.3 V
    (scope).
  - A 1.8 V board that logs at 115200 Bd: found. The same without power, and nothing plugged in: `silent`, VIO as before.
  - The supply at 1.8 V, `pw vio set 3.3`, `pw uart open`: refused with a warning, SBU1 stays Hi-Z (scope). `pw vio set
    1.8` from a second terminal: it drives within 200 ms.
  - First: the ADC converts right with PB10 / PB11 as inputs with the pull-down on, not analog; no document confirms it.
    The supply at 1.8 V through 1 kΩ, `pw vio detect`: `found`. Nothing plugged in: `silent`, both lines below 0.1 V.
  - The supply at 1.8 V on SBU2, SBU1 open with a hand on the wire, VIO 3.3 V, `pw uart open`: refused with a warning.
    The same at 1.2 V with orientation `Auto`.
  - `pw uart open --power-cycle` on a 1.8 V board at VIO 3.3 V with a fixed orientation: a warning, SBU1 stays Hi-Z from
    VBUS on (scope).
  - `pw power on` ten times while a port is parked by the level: no `NoMeasurement`.
  - A send right after opening arrives whole, also with plug VBUS on and nothing that holds a line: after 2 s.
- 🚧 **FW-8 Power switch and USB data switches** per downstream port, with safe defaults at boot: plug VBUS (U601),
  plug data (U701) and the relay through API-11 (`fw/portwright/src/power.rs`), all off / connected / open at boot.
  Tested 15 Oct 2026 on B153A (API-11). Open: the Plus variant's hub port 3 / 4 (no per-port hub control in v1). ^revB
- 🧪 **FW-9 Power meter calibration**: offset and gain of VBUS_IN, plug VBUS and current per board, with the current
  offset at 5 V and 20 V (`portwright_board/src/calibration.rs`). A record under the settings store's factory key, so
  an update and `device.settings.reset` keep it; damaged or outside the limits it is no calibration
  (`meter_calibration_bad`). `meter.store_calibration` writes it, over any record only with `replace`; the guard uses calibrated
  values, the 22 V rating cut and the hardware cut do not. Not run on a rev B board. To check there:
  1. `pw power calibrate point` without a load and at 2 A to 3 A, at 5 V and at 20 V, then `show` and `write`; compare
     `pw power meter` with the reference meter at 1 A: within 20 mA.
  2. `pw settings reset`, `pw fw update --force`, a power cycle: `pw adc list` still says `calibrated`.
  3. `write` again: refused, exit 4; with `--replace`: stored.
  4. `pw power on --trip 1A` with a rising load: VBUS goes off at 1 A by the reference meter. ^v1.0
- 🧪 **FW-10 GPIO and I2C** on the external pins. ^v1.0 GPIO on the plug's SBU1, SBU2 (FW-97) and on
  the header's H0..H3 is served (API-15); I2C on the plug and the header is built (API-16, 🧪). The pin map is
  `portwright_board::gpio::Bank::pins`.
- ✅ **FW-11 `fw_info` / `hw_info`** (embedded_bedrock device contract): served as `device.firmware`
  (`ww_firmware_info::FirmwareInfo`: name, version, git SHA, build time, profile, GNU build id kept in flash by
  `memory.x`) and `device.board` (`ww_board_info`: "Portwright B153" rev B, variant Plus, UID as
  serial), `fw/portwright/src/ww/device.rs` (API-9). Template upgrade to embedded_bedrock `ec04ab4`. Tested 15 Oct 2026 on B153A
  (`ww info`). ^revB
- ✅ **FW-12 Firmware update without a probe**: through the STM32 ROM bootloader (USB DFU), decided by Roman 21 Oct
  2026 as B135 did (BOOT-9, BOOT-10). `device.boot.reboot(Updater)` (API-58) writes a request into the boot word
  (TAMP_BKP4R, the fifth backup register; `bkp_cnt!` keeps the four below) and resets; the boot
  page (FW-104) clears it and jumps to the ROM at 0x1FFF0000 from the reset state. The
  ROM's leave jumps back with its VTOR and an interrupt enabled: the boot sees it (`Entered::from_reset`: SWS, USB
  clock, NVIC, VTOR; on B153A the ROM left SWS on HSISYS, VTOR 0x1FFF0000 and one IRQ gave it away) and resets
  once. The hub stays up through all of it because a pull-up holds its RESET_N on PC13 (`src/hub.rs` `ResetPin`;
  B153A used RTC_OUT1). Since FW-46 the bring-up keeps a hub that held through the reset instead of pulsing it. The USB
  serial is the ROM's form for this chip (`portwright_board::boot::rom_serial`), so `ww` follows the board into the
  ROM and back. Pure logic in `portwright_board::boot` (host tests). `just update SERIAL`, user page
  `docs/basic/firmware_update.md`. Tested on B153A (a dev PC, 21 Oct 2026): reboot -> 0483:df11 behind the hub in
  under 0.5 s -> `ww dfu stm32 flash --wait 10 --follow` 415 KB written and verified in 42.5-42.9 s -> firmware back,
  5 times in a row, no power cycle; `reboot --into app` too. Not covered: a firmware that does not start (FW-45),
  BOOT0 (nBOOT_SEL = 1 from the factory; `pw fw first-flash` sets it to 0, CLI-82). ^v1.0
- 🧪 **FW-100 An interrupted `pw fw update` is repeated from the PC**: the update erases the image header first and
  writes it last (FW-104, `portwright_core::image`). Power cut before the erase: the old firmware starts. During the
  write: the boot page finds no right header and the ROM starts. After the header: the new firmware starts. Link lost
  with the power kept: the chip waits in the ROM, no power cycle needed.
  `pw fw update` then finds no dongle, exits 3, lists the boards in the ROM and names `pw fw first-flash`.
  What is left, in a first flash that writes page 0 only: a cut inside the erase of page 0 (at most 40 ms) or the write
  of the first doubleword (85 us typical) can leave it neither blank nor whole, then the boot button is the way out. A
  reset without power loss on an empty flash crashes until a power cycle, the ROM V9.2 clears the EMPTY flag (AN2606
  table 113).
  Host tests cut power and link at every request of the simulated ROM (`an_update_cut_at_any_request_*`). **Not run on
  a board**, to do on a rev B with `nBOOT_SEL` = 0: (1) cut the power while `pw fw update` writes; `0483:df11` shows up
  by itself when it returns, `pw fw update` exits 3 and names first-flash, `pw fw first-flash` ends in the firmware.
  (2) The same with `pw` killed while it writes and the power kept. (3) After both, `pw fw version` answers without
  another power cycle.
- 🐛 **FW-55 Firmware built before 27 Oct 2026 can't be updated with today's `ww` or `pw`**: wire_weaver 129c277e put
  a priority nibble into `Request` without a link version bump. An older firmware fails to parse every request and
  answers the generic `ResponseSerFailed`, also `ww dfu reboot`, `ww info` and `portwright fw update`; introspection and
  `ww list` still work. Way out: a `ww` built from wire_weaver f87dc39a (the commit before) does the reboot, then any
  `ww dfu stm32 flash`. That old `ww` starts a hub of its version: stop it with the same binary, or the current `ww`
  gets the same error from the hub. Done this way on B153A, 2 Nov 2026. Belongs fixed in wire_weaver: the promise of
  `ww dfu` is any device whatever its API version. Same again at API model generation 2 (wire_weaver 86fdb5f5):
  today's `ww` refuses a generation 1 firmware ("The device speaks API model generation 1, this host only API model
  generation 2"). The `ww` of the commit before (2d50b95e) gets no LinkSetup from `donguru_api` 0.7.0; a `ww` built
  from 99e9d06a, the revision that firmware was built with, does the reboot. Done this way on B153A, 1 Dec 2026.
- ✅ **FW-69 `ww dfu stm32 flash --follow` reports a refused boot that didn't happen**: after writing 9cd5f1d on
  B153A (1 Dec 2026) it printed "it refused to boot (blink code 1: an applied rework this image doesn't know) and is
  back in the bootloader", though the board has no board record. `ww info` a few seconds later showed the new
  firmware running. Likely cause: `follow.back` in ww_stdlib `ww_std_cli/src/stm32dfu.rs` matches the ROM's DFU
  device still enumerated right after the jump. Belongs fixed in ww_stdlib.
  Fixed in ww_stdlib 8e5052f (TOOL-29: wait for the ROM to leave first), in `ww` from ww_tools 9dc1aab. Checked on
  B153A (1 Dec 2026): `--follow` reports the firmware back.
- ✅ **FW-70 SBU orientation detected at SWD connect**: with `plug.orientation` = `Auto`, each `DAP_Connect` drives the
  plug CC (FW-17), gives PA1/PA0 their pull-ups for 1 ms and reads them: the net the target pulls low carries its
  SWCLK (`portwright_board::sbu`, host-tested; `SwdHost::detect_orientation` in `fw/portwright/src/swd.rs`). B129A's
  SWCLK has a 10 kΩ pull-down (R28) and its SWDIO the MCU's pull-up, so no hardware change is needed there. Levels
  that tell nothing count `swd_orientation_unknown` and leave `Normal`. `swd.session` (API-17) now reports
  `Connected { clock, orientation }` with the orientation in use, and `pw swd orientation` prints it as `in use`.
  On rev B the MCU has no pull-ups there: both lines receive and the target's own pulls tell (FW-89).
  Needs a powered target: its mux and pull-up run from its 3.3 V. Tested on B153A + B129A (1 Dec 2026, m1-omarchy):
  `Normal` detected and SWD works in it; plug turned over, `Swapped` detected and `cnt run` flashed 135 KB (erase
  2.5 s, program 5.7 s at SWCLK 970 kHz) and showed the defmt log and counters.
- 🧪 **FW-71 A killed CMSIS-DAP host leaves the session and the plug CC drive on**: `probe-rs gdb` ended by SIGTERM
  sends no `DAP_Disconnect`, so `swd.session` stayed `Connected` and the plug CC driven until the next connect or
  `sbu.release` (B153A, 1 Dec 2026). A driven CC can back-feed an unpowered DUT (FW-17). Now a session ends when the
  debugger is silent while plug VBUS is off. Not run on a rev B board.
  - **No USB event says it**: the interface has one alternate setting, so a host that closes it sends nothing. Silence is
    weak: the gdb servers of probe-rs 0.32 and pyOCD send nothing while the target is halted. OpenOCD polls every 100 ms.
  - **Rules** (`portwright_dap::silence`): no limit while the board gives plug VBUS, as the target has power. 5 s of
    silence with plug VBUS off, counted from the later of the two, so `power cycle` below 5 s never ends a session. 30
    min when plug VBUS was never on in the session.
  - **What a debugger that was only silent sees**: a protocol error for its next command, until it connects again.
    Counter `dap_silent_sessions`, and a log line. The mock follows the same rules on its scene clock.
  - **Still there**: with plug VBUS on, a killed debugger's session on the plug stays until the next connect or
    `sbu.release`.
  - **On the header** (FW-116) plug VBUS does not count: 30 min of silence end the session, with VBUS on too.
  - **To check on rev B**: `kill -9` of `probe-rs gdb`, then `pw power off`: `swd.session` is `Idle` and A5 at 0 V after
    about 5 s, `dap_silent_sessions` = 1. A gdb halted for 10 minutes with plug VBUS on goes on. `probe-rs run` with RTT
    keeps its session through `pw power cycle --off 10s`.
- 📋 **FW-73 SWD connect sets up the plug CC the target needs**: today a `DAP_Connect` only drives the CC as a
  debug accessory's source (FW-17, FW-89 on rev B) when nothing else holds the plug CC. While a UCPD2 role (`debug.ucpd_role`) or the PD source (API-30)
  holds them, it counts `swd_cc_held` and goes on: the target never routes SWD to SBU and every DPIDR read fails
  with a protocol error, no hint why (B153A + B129A, 2 Dec 2026, UCPD2 left at `rp0a9`). Instead the session puts
  the CC into the state the target's debug mode asks for: debug accessory Rp or Rd, CC driven hard high or low, or
  a VDM over PD. It takes the CC from the role or PD source for the session and restores them after. Per target
  type, chosen by a setting or a target profile; ties in with API-24 and API-60.
- 🧪 **FW-74 The plug presents Rp while it gives VBUS**: with plug VBUS on and no UCPD2 role, a USB-C device on the
  plug did not work: nothing on its CC showed a source (B153A, 2 Dec 2026). Now UCPD2 shows an Rp on A5 while the
  board gives the plug VBUS, and nothing otherwise. Not run on a rev B board.
  - **Which line**: A5 alone, as the plug of a USB-A to USB-C cable has it (Type-C R2.0, table 3-13). A plug has one CC
    contact; B5 is VCONN. An Rp on B5 too (Q202) makes the plug a debug accessory, which is the SWD session's (FW-89).
  - **Which Rp**: default USB current, always. Nothing reads how much the receptacle carries, and the board and its hub
    share it.
  - **Who goes first**: the PD source, an SWD session and a role of `debug.ucpd_role` keep the CC. The Rp claims no pins,
    so none of them is refused, and it is back within 15 ms after they end. `portwright_board::ucpd::plug_cr`.
  - **Never as a sink**: no Rp while the plug supplies the board (FW-102), or with the switch on and no receptacle VBUS.
    `PlugSink::gives_vbus`, tested over every event order.
  - **Time**: the Rp follows VBUS with the ADC update, up to 15 ms later, and goes in every cycle. A sink attaches once
    it has seen Rp and VBUS for 100 ms, in either order, so `power on`, `cycle` and `pulse` keep their times. A panic
    or HardFault takes the Rp off with VBUS.
  - **Not told apart**: a device that feeds VBUS back while the switch is on, below the margin of the reverse-power trip.
  - **To check on rev B**: A5 reads about 0.4 V against a 5.1K Rd with plug VBUS on, 0 V with it off, and B5 stays at
    0 V. A USB-C SSD enumerates after `pw power on` and after `pw power cycle`. On the plug alone A5 never rises. A
    target that attached to the Rp as a sink may not open its debug port at an SWD connect before VBUS cycles: a Type-C
    controller enters its debug state only from unattached. B129A has comparators and is not affected (FW-73).
    `pw-bringup` compares the role with plug VBUS (`plug-vbus`).
- 🧪 **FW-102 Run from the plug alone, as a 5 V sink**: without receptacle VBUS the board shows Rd on the plug, so a
  USB-C source there keeps VBUS on; with it, nothing changes: no Rd, a DUT is never asked for VBUS. Decided at every
  reset in `__pre_init` (`fw/portwright/src/plug_sink.rs`), before the RAM setup and the UCPD2 strobe, from one ADC
  conversion of PA3: from 3.0 V up at VDDA 3.3 V the receptacle has VBUS. The code is a ratio to VDDA, and VDDA comes
  from VBUS, so it holds on a slowly rising supply. An ADC that does not answer counts as receptacle VBUS. After that
  `portwright_board::plug_sink::PlugSink` follows both supplies from the ADC updates (on from 3.6 V, off below 3.0 V, 3
  updates, about 45 ms): only one side on takes that side's role, both on or both off keep it. As a sink, plug VBUS modes
  and cycles answer `Refused` (`Cause::PlugVbus`), the PD source `InUse` (`Holder::Ucpd2`), `debug.ucpd_role` on UCPD2
  `Refused` (`CcHeld`), and `plug_vbus_at_boot` is skipped; `vio_at_boot` applies (FW-110).
  No API change. Mock: `MockState::boot_from_plug` and `set_plug_supply`. Tested on the host: every order of the four events from every start; `__pre_init` of the release
  image on an emulated Cortex-M0+ with a register model of the ADC.
  Depends on the boot page (page 0, if there is one): after any reset but power-on no dead-battery Rd covers the time
  before `__pre_init`. At a warm reset of a healthy firmware the page may only check the image header and jump within
  microseconds, also after a crash past the healthy mark. It never touches UCPD or the SYSCFG strobes.
  Known limit: after a failed start or a ROM visit the page runs its full CRC, about 30 ms. A source on the plug may cut
  VBUS then and the board powers on clean, so in plug-only mode the crash record of a failed start is lost.
  Connected cases:
  - One board at a computer: as before.
  - Two boards in a chain: the second has its receptacle on the first's plug and so shows no Rd on its own plug; the
    first runs from the computer and shows none either. A receptacle never sources, so VBUS has one supplier. The second
    starts when the first's plug VBUS goes on.
  - Phone or tablet as source: the board runs from it at 5 V, without a PD answer. Sink only: it cannot start the
    board. A role swap to sink by the device ends its supply: the board turns off, or goes on from the computer.
  Not run on a rev B board. Checks:
  - Plug-only start from a phone, a power bank and a charger: one start (`boot_count` up by one), plug VBUS steady.
  - Scope on plug CC and VBUS: Rd missing under 1 ms (0.25 ms estimated) over a software reset, a panic and the
    expander's forced reset; VBUS stays on. The same into the ROM bootloader and back. An NRST pulse: how long it may be.
  - A supply on the plug rising over 1 s, and one on the receptacle: the right role each time.
  - Both sides powered, then each removed and connected again in every order; `pw power on` refused and accepted as above.
  - Two boards in a chain, with the first's plug VBUS off and on.
- 🧪 **FW-103 Receptacle Rd at the start of a warm reset**: a strobed dead-battery Rd stays off through NRST and
  system resets (T3 in the board's dead-battery test), and a USB-C source may turn VBUS off 0 to 20 ms after Rd goes.
  The boot page (FW-104) makes UCPD1 a sink and strobes it before it checks the image: Rd within 50 us of the reset
  vector, on an emulated core at 16 MHz. The firmware takes it over running. **Not run on a board**: scope on
  receptacle CC and VBUS over a reset from the debug probe.
- 🧪 **FW-104 Boot page**: page 0 of the flash (`fw/boot_page`, 2 KiB) checks the image, counts failed starts (FW-45)
  and goes to the firmware or the ROM bootloader; every fault in it ends in the ROM. The image header at `0x08000800`
  has length, CRC-32, layout and start address (`portwright_boot::image`), stamped at link time
  (`fw/portwright/scripts/flip-link-stamp.sh`, `portwright_stamp`). An update erases the header first and writes it
  last, and never writes page 0; `pw fw first-flash` does. The decision is `portwright_boot::decide`, a pure function.
  The full CRC runs after a power-on, a failed start or a visit to the ROM: 38 ms for the longest image. Any other
  start takes 58 us (emulated core, 16 MHz). PWR_EN and both VBUS switches stay in their reset state.
  Watchdog: the page starts the IWDG before the firmware, 8.2 s; `boot::feed_task` feeds it on the main executor. It
  stands still in a debugger halt and never runs in a planned visit to the ROM. `pw` refuses an image without a valid
  header or of another layout before the reboot, and `pw fw version` shows the page (`device.boot_page`).
  Host tests: every state and a fault at every instruction on an emulated core (`portwright_boot/tests/it`), power and
  link cut at every request of an update and a first flash (`portwright-core`). `just boot-page --check` compares the
  committed binary with the source. Ran on B153A in bench image 2 on 24 Dec 2026 (FW-120): six power-ups and 25
  software resets start the firmware, a crash loop and a cut update end in the ROM, a second write repairs the update.
  **Not run on a rev B board**, to do there: (1) `cargo run --release` starts and
  logs. (2) `pw fw update` of a second image, then `pw fw version`. (3) Cut the power while it writes: `0483:df11`
  shows up at power-on, `pw fw first-flash` ends in the firmware. (4) The `crash-loop-test` image reaches the ROM after
  three starts, `device.dfu.node` then says `Recovery`. (5) `loop {}` in a task resets after about 8 s, cause
  `Watchdog`. (6) A halt of a minute in the debugger does not reset. (7) A `pw settings` write under USB load does not
  reset. (8) Scope from NRST to the first pin edge of the firmware, power-on and warm.
- 🧪 **FW-105 On WireWeaver 0.17** (`fw/portwright/src/ww/`, `src/net/transport.rs`): the locks move from 0.7. Protocol
  `w3`, link `w1`: clients of WireWeaver 0.8 and later connect (`ww` 0.8, Scopewright's client at 0.13), older ones do
  not. A 0.39.0 firmware needs the boot button and `pw fw first-flash`. The network link names its peer (`NetPeer`),
  so an answer goes to the client that asked; it went with the API over UDP (API-21). The saved
  settings and the crash record keep their format. The dev image
  has no panic locations either; `pw device reset-cause` and the debug probe's backtrace name the site (FW-63).

  | Image | FLASH of 501.75 KiB | RAM of 144 KiB |
  |---|---|---|
  | release | 481.2 KiB (95.9 %), 479.7 before the shared UART buffers (FW-42) | 114.7 KiB, was 129.6 |
  | dev | 457.4 KiB (91.2 %); 478.6 with only the lines of panics, about 500 with full locations | 128.1 KiB, was 127.8 |

  Largest frames in release: boot task 4384 B (before 5112), `net::Interface::start` 3160 (2600), I2C task 2848,
  `process_root` 2152 (2128). The deepest direct call path of a request is 8.3 KiB (7.9), of the boot task 8.6 (8.8).

  Stack of the release image since the shared UART buffers (FW-42): need 13.3 KiB, room 29.3 KiB (14.4 before). Keep the
  room at least 1 KiB above the need. The need, in bytes:

  | Level | Bytes |
  |---|---|
  | `main` and the executor | 56 |
  | Deepest task while serving: `server_task`, a settings write (`persist_settings`) | 8032 |
  | Exception frame, then the PD executor's interrupt (TIM7, P1) with `pd_task` | 36 + 4048 |
  | Exception frame, then the deepest P0 interrupt, panicking: TIM2 (360 without the panic) | 36 + 1400 |
  | Sum | 13608 of 30032 |

  Method: a release build with `-Zemit-stack-sizes`, the call graph from the disassembly, calls through constants
  resolved, calls through pointers taken as the deepest function whose address fits the call. The P0 interrupts (USB
  and UCPD, DMA, the timers, ADC, USART, I2C) do not nest in each other. A panic masks interrupts; a HardFault at the
  same spot needs less. Other tasks need less: I2C 3440, the plug UART 1248, the header UART 712, the serial port under
  700. The boot task takes 9216, with
  the PD task still idle. Left out: the decoder of `SIExpr` (2.8 KiB frame), which only runs on units read from the
  wire, and the firmware's are constants. The UART buffers gave 9.6 KiB and the log 6 KiB (API-10). Calculated, not
  measured.

  Not run on a board. Check on rev B:
  - `pw info`, `pw power watch` (meter samples), a compressed UART stream and `ww list` over USB; then
    `ww --websocket ws://10.x.y.1/ww info` beside `pw`.
  - A WebSocket client disconnects, then another one connects within a second.
  - Pull the cable of a client in the middle of a stream: the other client goes on, the lost one is dropped.
  - `pw fw update` from this firmware to itself, and settings kept over it.
  - A panic in the dev image under the debug probe: the backtrace names the file; `pw device reset-cause` too.
  - Stack high-water mark with a USB and a network client and a PD contract. ^revB
- 🧪 **FW-75 Device time in every observed update** (`fw/portwright/src/ww/mod.rs`, `OBSERVE_LIMITS`):
  `ObserveLimits::timestamps` on, so each `PropertyUpdate` carries the µs it was taken at and `pw power watch` stamps
  readings with it (CLI-58). The mock does the same. One varint more per update, +30 B flash; cycles not measured.
  Wire-compatible: `t` was already optional. Builds dev and release; not yet run on a board.
- 🧪 **FW-76 Comparator cut of plug VBUS** (rev B): COMP3 compares the current-sense output (PB0) with DAC channel 2
  and drives TIM1's break input; PWR_EN (PB13) is TIM1_CH1N, so too much current to the device opens the load switch
  without software (`fw/portwright/src/pwr_cut.rs`). In any mode. Latched as `Tripped(HardwareOverCurrent)`; only a
  mode write switches on again, a waiting cycle ends. Threshold: `device.settings.plug_vbus_cut_current`, default 5 A,
  3.6 to 6 A (above the guard's 3.3 A, below the sense output's 6.6 A full scale), applied at once and at boot. The
  break filter passes only what lasts 14 to 16 µs, so the cut takes about 16 µs, not the "few µs" of the datasheet
  (`hw/b153_portwright/spec/datasheet`): in simulation a 10 µF device plugged into live VBUS stays above 5 A for 4 µs at
  5 V and 13 µs at 20 V. PWR_EN stays low in reset and in the ROM (pin analog or pulled down, R601), from boot to the
  first mode write (MOE clear), and a panic or a HardFault clears MOE first. Not built: over-voltage through COMP2 on
  PA3. Its threshold needs DAC channel 1, which makes VIO (FW-81); a VREFINT step reaches 8.7 V at the receptacle at
  most. U601's own limit (24 V) and the 22 V guard (FW-98) cover it. The mock cuts within the 1 ms scene step (CORE-19).
  Not run on a rev B board. Check: scope on PB13, PB0 and plug VBUS; `pw power on --allow-voltage 21V`; an electronic
  load stepped from 1 A to 6 A turns PB13 low in under 20 µs, `pw power status` shows `over-current, cut in hardware`
  and VBUS stays off until `pw power on`; a load ramp trips at 5 A ±5 %; plugging in 10 µF at 5, 9 and 20 V does
  not trip; PB13 stays low through reset, `pw fw update` (ROM) and `pw debug` panic.
- 🧪 **FW-112 No power from the plug to the computer** (N19): U601 blocks plug to receptacle only while it is off
  (AOZ1375DI rev 2.1 p. 12). While plug VBUS (PA5) is above receptacle VBUS (PA3) by more than
  `device.settings.plug_vbus_reverse_margin`, PWR_EN stays low (`portwright_board::power::Switch::block_reverse`,
  `src/adc.rs`, `src/power.rs`). A mode write answers `ReversePower` with both voltages; a cut, and a cycle or pulse that
  ends so, latch `Tripped(ReversePower)` until the next mode write.
  Margin: default 1 V, 0.8 to 5 V. One ADC measures both sides, so the two dividers' mismatch remains: 3.5 % with 1 %
  resistors (tolerance assumed), 0.18 V at 5 V and 0.77 V at 22 V; U601 adds under 0.12 V at 6.2 A.
  Filter: 3 ms, five base sequences of 714 µs in a row. U601 starts to conduct 1.6 ms after EN and rises in up to 0.6 ms
  (datasheet p. 4), its current limit opens after 1 ms (p. 13); an inrush dip of 0.6 V (simulated) is below the margin.
  Combinations, each with a host test: the device supplies the board (FW-102) and no measurement answer first, then
  above 22 V (FW-98), this rule, the mode's voltage limit; the comparator's cut keeps its reason (FW-76); header VBUS
  ignores the rule and keeps `vbus_changed` (FW-77); a cycle or pulse checks before it switches on (API-11), a cycle
  on an ADC update measured wholly after its off edge (`Switch::cycle_ready`), so an off time under about 28 ms is
  stretched; `plug.pd.source` is refused, an attach is held in `attached` with VBUS off until the check passes, and a cut
  ends the contract as `failed` (API-30).
  Known limits: closed, U601 ties both sides with about 18 mΩ, so back-feed through it is not seen here; an `Auto`
  mode limits it by current, U601 at about 6.2 A. A pulse keeps its exact time and uses the last update, so a short one
  does not see a new supply. A plug still charged to 20 V after the computer went to 5 V is refused until it has discharged. A
  difference below the margin is allowed. The mock follows the same rule; its closed switch feeds back (CORE-19).
  Not run on a rev B board. Check, with a current-limited bench supply on the plug's VBUS and a 5 V receptacle:
  - 9 V on the plug, `pw power on`: refused with both voltages, PB13 stays low (scope), no current out of the receptacle.
  - 5.4 V on the plug: `pw power on` works. 5.9 V after `pw settings set plug_vbus_reverse_margin 0.8V`: refused. Never
    raise the margin to switch on against a higher supply: the computer's port gets that voltage.
  - VBUS on, `pw power cycle --off 1s`, 9 V on the plug while it is off: VBUS stays off, `pw power status --format json`
    has `reverse_power`. The same with `--off 0s` and the 9 V triggered by PB13's falling edge, never while the switch is closed:
    off, and PB13 low for 28 ms or more.
  - `pw pd source on` with 9 V on the plug from after the command to the attach: `attached`, VBUS off, no capabilities;
    remove the 9 V: VBUS and a contract follow. Draw 1 A more than the offer with an electronic load during a contract: `failed` until the unplug.
  - `pw power on` 100 times into 10 µF and into a phone, at 5, 9 and 20 V: no `reverse_power`. The same while the
    computer's VBUS sags from 5 V to 4.5 V under a 3 A load.
  - `pw power status` with VBUS on and no load: the two VBUS readings differ by less than 3.5 %.
- 🧪 **FW-120 Bench image for a rev A board** (`fw/bench_b153a`, its README has the pin states, the ways back and the
  run list): the release's own USB, network, boot, settings and ADC modules by path on B153A, every power switch held
  off and every request for a pin refused. Two images: without the boot page, then with it. Product
  `Portwright bench B153A`, revision A, version `-bench.b153a`: `pw fw update` refuses the board, core refuses the image
  for a Portwright (`portwright-core/src/image.rs`). `just fw-bench-b153a` builds both and runs `just boot-check`
  (`portwright_boot`'s `file` test on the emulated core) on the second; CI does the same. `check.py` has the automatic
  checks. It also logs HSI16 against SOF, untouched and with the trim of FW-36 running. Image 1 ran on B153A on 23 Dec
  2026: flashing, crash loop into the ROM and back, label kept, USB, serial port, network and start page work, clock at
  rest measured (FW-36), then back to 0.38.0. Image 2 (boot page) ran on 24 Dec 2026: `check.py run`
  passes, also USB beside WebSocket with WireWeaver's fix SRV-111 (API-21), call times not measured; 25 software resets back in 0.45 s each, six
  power-ups, crash loop into the ROM after 0.6 s, a killed update refused by the page and repaired by a second write,
  then back to 0.38.1. Remove it when rev B boards have run the same checks.
- 🧪 **FW-114 Trip delay** (`portwright_board::trip_delay`, `Limits::after_on`; API `VbusMode::Auto.trip_delay`): for 0 to
  1 s after a switch-on the guard does not judge the current and the power of an `Auto` mode, so input capacitors do not
  trip a low limit. 0, as before, is the default. Over-voltage, reverse power, U601's fault and the 5 A cut (FW-76) act
  at once, and the totals keep the peak. An ADC update is judged when it began after the delay, so a trip comes one to
  two updates (about 15 ms each) after it. Mode writes from off, cycles, pulses and the boot setting start it; a write
  while on does not. A firmware without it takes the mode without the delay: core reads it back and reports that.
  `pw power on`, `pw settings set plug_vbus_at_boot auto` and Python take it. Not run on a rev B board: (1) `pw power on --trip 0.3
  --trip-delay 50ms` into a board with 100 µF stays on, without the delay it trips; (2) with a 0.5 A load it trips
  65 to 80 ms after the switch-on; (3) the same after `pw power cycle` and `pw power pulse`.
- 🧪 **FW-113 Plug VBUS off while a debugger halts the core**: a halt stops the guard and leaves every pin as it is, so
  plug VBUS stayed on, and the book said the opposite. `PwrEn::new` (`fw/portwright/src/pwr_cut.rs`) sets DBG_TIM1_STOP:
  TIM1 disables its outputs at a halt as if MOE were clear, and with OSSI = 1 and OIS1N = 0 PB13 goes low (RM0444 rev 6
  p. 575, 596, 1366). Header VBUS, the relay and the data cut are on the I/O expander and keep their state until the core
  runs again or resets; the boot page stops the watchdog in a halt (FW-104), so it does not reset the board either.
  After the halt: TIM1 counts microseconds and stops in a halt, TIM2 runs on; `HaltWatch` (`portwright_board::power`)
  compares them at every ADC update and overrun, and a difference over 20 us latches plug VBUS off as `Fault` (counter
  `plug_vbus_halts`). Missed: a halt within 20 us of a multiple of 65.536 ms, and any while the debugger sets
  DBG_TIM2_STOP.
  Open until measured: the manual does not say that MOE is cleared, so VBUS may return for up to about 14 ms when the
  core runs again. The book says that the halt is not verified and advises plug VBUS off before one.
  Not run on a rev B board. Check, with a scope on PB13 and plug VBUS and a load on the plug:
  - `pw power on`, then halt with the probe: PB13 low and plug VBUS off.
  - Continue: note whether PB13 returns and for how long; then it is low, and `pw power status` shows `fault`.
  - `pw power on` for 10 minutes without a debugger: no `fault`, and `plug_vbus_halts` stays 0.
  - `pw header vbus on` and `pw header relay on`, then halt: both stay on, as the book says.
  - `probe-rs attach` while VBUS is on: note how long a brief halt interrupts VBUS.
- 🧪 **FW-81 Header IO level on rev B**: rev B's SBU lines and H1..H3 run at VIO, 1.2 to 3.3 V from the MCU's DAC
  (PA4, channel 1) through a TLV9061 and BC847 follower, whose supply is a charge pump (PA6, 500 kHz, always on, N15);
  H0 stays 3.3 V. API-74 `vio.level` / `vio.range` set and read it; the header bank `gpio[1]`, the UARTs and I2C report
  and accept the current VIO, 0 V while it is off (`gpio::BankPin::on_vio`). The order and the supervision are
  `portwright_board::vio::sequence`, the conversion and the 3.4 V clamp `vio::dac`, unit-tested at the range ends over
  VDDA and resistor tolerance; `fw/portwright/src/vio.rs` drives the pins. VIO is off after a start unless
  `vio_at_boot` gives a level (FW-110). On: `VIO_DISCH` released and confirmed by the expander, then the DAC. Off: the
  DAC, then the discharge. A write
  returns at once, a read is `Busy` until VIO is there (portwright-core waits), 0 V switches it off. Every ADC update
  checks it to 3 % and 20 mV (PA0): out of tolerance, not settled after 26 ms, no reading or a silent expander switch it
  off with `NoPower` (`Cause::Vio`) or `Refused` (`Cause::ExpanderBus`) until the next write. A fault marks
  `vio.level` changed, but observe cannot carry an error: observers see only a higher `missed` with the next update, and
  keep the old level until they read it. A panic and a HardFault switch it off first; in reset and in the ROM pull-downs do.
  A target that feeds VIO: up to 20 mA the follower sinks and VIO keeps its level; more raises it and it goes off.
  While it is off Q902..Q904 block.
  Off relies on `VIO_DISCH`: the pump keeps running, and only the discharge holds VIO at 40 to 85 mV (N13, N15). The mock (CORE-3) has the same states (`vio_fault`, `vio_settle_reads`).
  The readings of VIO share the ADC: the meter samples at 1.24 instead of 1.4 kHz while VIO is on, and the guard's
  update stays below its 14.3 ms (13.7 ms, a `const` check in `src/adc.rs`).
  Not run on a rev B board. To check there (`hw/b153_portwright/test/verify_b153b.md` step in brackets):
  - TP904: 5.4 to 6.0 V once the firmware runs (SBU-1).
  - `pw vio set 1.2`, `1.8`, `3.3`: TP903 within 2 %, and `VIO_S` within 20 mV of it; scope on TP903: there in 26 ms, no
    overshoot above 3.5 V (SBU-2).
  - `pw vio set 0`, and before the first `set`, with the pump running: VIO below 0.1 V (SBU-2, SYS-1).
  - 20 mA into and out of VIO at 1.8 V: it moves by less than 50 mV. 1 kOhm from 3.3 V to VIO at 1.8 V: it stays.
  - TP903 shorted to GND at 3.3 V: off in under 30 ms, `pw vio status` fails, `pw vio set 3.3` works after the short.
  - `VIO_SP` and TP903 low through NRST, `pw fw update` (ROM) and a panic; SDA to GND with VIO on: VIO goes off.
  - VIO on and off with plug VBUS on: the over-current cut (FW-76) still trips at 5 A, DAC channel 2 is untouched.
  - `pw adc read sbu1 sbu2` with 0.5 and 1.5 V on the lines: within 20 mV (SBU-6).
- 🧪 **FW-90 Guard limit of 3.3 A in the firmware**: Portwright is a 3 A device. `portwright_board::power::Limits::from_mode`
  refuses an `Auto` mode whose `max_current` is above `MAX_CURRENT_MA` (3.3 A, 3 A with a margin) with
  `ModeError::CurrentAbove`, answered as `PowerError::CurrentAbove` (API-74), for `plug.vbus_mode`, `header.vbus_mode`
  and `settings.plug_vbus_at_boot`; the mock uses the same constant. A stored boot mode above the limit (set by an older
  firmware) is refused at boot like any refused mode: VBUS stays off, `plug_vbus_at_boot_refused` counts it
  (`fw/portwright/src/ww/device.rs`, `apply_boot_settings`); it is not rewritten, so the setting can be read and
  replaced. Unit tests in `portwright_board` (`current_above_the_rating`); firmware builds, not run on a board.
  U601's ~6.2 A (R605, R608) limits only device-to-computer current, in hardware, and is not the device's rating.
- ✅ **FW-78 lean-default**: `api-docs`, `debug-api` and the generic ADC API (new feature `adc-api`, `adc` is
  `#[optional]` and left out with `omit = ["adc"]` in `fw/portwright/src/ww/mod.rs`) are off in the default build. The
  meter's sampling and its fixed units are untouched. Measured 9 Dec 2026, release (`just fw-size`): FLASH 379.6 to
  294.8 KiB (298.7 KiB with FW-58's PD runtime, 0.30.0 tip); dev build (`llvm-size` text) 493,180 to 404,024 bytes; `adc-api` costs 18.9 KiB. Host: `Unimplemented`
  for `Adc::` and `Bringup::` items names the feature (`portwright_core::error::build_hint`, `exit::message`), book
  notes on `docs/basic/gpio_adc.md` and the `pw adc` / `pw debug` reference. API 0.10.0. The server also keeps its introspection bundle
  LZ4-compressed (`introspect_compression = "lz4"`, INT-16): release text 308,296 to 301,864 bytes on its own; the
  mock does the same and `portwright-core/tests/mock.rs` reads the tree through it. Tested on B153A, 9 Dec 2026, the
  default release image (FLASH 298.7 KiB): boot, plug VBUS on/off/cycle/pulse, meter, `ww introspect`; `pw adc list`
  and `pw debug pins` name the feature they need. A build with `--features adc-api` was not tried on the board.
  `adc-api` is on by default again since FW-99.
- 🧪 **FW-60 VBUS settle after a hard reset**: the PD source (API-30) waited its 50 ms VBUS settle only once per attach. After a hard reset VBUS came on again and Source_Capabilities went out 3 ms later, before U601's soft start was through, though PE_SRC_Transition_to_default goes on to PE_SRC_Startup only at vSafe5V (USB PD 3.2 §8.3.3.2.9) and rev A cannot read plug VBUS (FW-35). Now every switch-on in `wait_for_vbus` gets the settle. Seen and checked with rePort 027's `pd_probe --case hard-reset` (3 Nov 2026, a dev PC): Source_Capabilities 51 ms after VBUS on, was 3 ms. Built at opt-level z for the test: this branch at opt-level 3 overflows FLASH by 384 bytes (FW-53).
- 🧪 **FW-66 USB on bedrock_usb**: the composite USB device (WireWeaver on EP1 OUT / EP2 IN double-buffered, CMSIS-DAP v2 on EP3, API-8) runs on embedded_bedrock's `bedrock_usb` (USBD-1..5) instead of embassy-usb, embassy-stm32's USB driver and `wire_weaver_usb_embassy`; none of the three is in `fw/portwright` any more, no feature switch, no second path (Roman, 8 Nov 2026). The device is a `const` in `fw/portwright/src/ww/mod.rs` (`DEVICE`, `bedrock_usb::descriptors!`): descriptors, endpoint registers and USB SRAM are fixed at build time, the same bytes as before (bedrock_usb's golden test `tests/portwright.rs`) except descriptor 0x40, which names the stack `bdus` instead of `wwue` (hosts don't read it). `UsbControl` serves the serial number and the WireWeaver interface string (API id with the label, API-19), and keeps HubWatch (a bus reset or lost configuration after the first configuration asks the hub for recovery, FW-18) and `boot::usb_configured` (FW-45). The WireWeaver server is `ww_device::Server` on `bedrock_usb::ww::Sender` / `Receiver`, same 1 ms accumulation window and 250 ms write timeout as before. `src/cmsis_dap.rs` is `cmsis_dap::FUNCTION` and `CmsisDap` on the typed bulk endpoints, `portwright_dap` unchanged; new: the CMSIS-DAP function has its own MS OS 2.0 function subset (WinUSB and the CMSIS-DAP v2 interface GUID `{CDB3B5AD-293B-4663-AA36-1AAE46463776}`), so Windows binds WinUSB to it without a driver. `examples/usb_serial.rs` (embassy-usb CDC ACM) is removed: bedrock_usb had no CDC class then (now `acm`, API-20). Measured on release builds (9 Nov 2026, against main 5979815, full numbers in the CHANGELOG): text −9,920 B at opt-level z, RAM −952 B, USB code from DWARF 11,156 → 8,488 B at z; part of the text comes from the newer WireWeaver taken with it (API-64). Brings the ES0548 2.16.1 wait (CTR before the USB SRAM write is done) that embassy-stm32 skips on the G0 (embedded_bedrock check USB-5). Dev and release build, `just verify` passes, on embedded_bedrock 9f1a2c6 and wire_weaver e86f257. On B153A, Linux (v0.20.47, 9 Nov 2026): enumerates, `ww list` with the label, `pw` works; `ww usb-loopback` as fast as embassy-usb (1 KB 238 round trips/s, 64 B 595/s, 0 lost); `bedrock-usb-ch9` 19 of 20 pass, embassy-usb 17 (it also fails `wLength=0`), both fail bus-reset (FW-68). swd-host build with B129A on the plug: probe-rs reads it, `pw swd memtest` 144 KiB at 1 MHz passes. Still to check: Windows (WinUSB on both interfaces), the hub recovery after a brown-out and the healthy-boot mark.
- ✅ **FW-68 Host bus reset no longer resets the hub**: a bus reset after the first configuration (`bedrock-usb-ch9` bus-reset, `usbreset`, a driver's error recovery) used to make `UsbControl::reset` ask for a hub recovery (FW-18), which reset U301 and dropped the dongle and the DUT. Now `watchdog_task` (`fw/portwright/src/hub.rs`) reads the hub back first (`Hub::check`, decision in `portwright_board::hub::recovery_step`, unit-tested): config kept → nothing, `cnt!(usb_reset_hub_kept)`; no answer → 3×20 ms retries; else recover as before. +154 B flash. Tested 10 Nov 2026 on B153A, Linux: `bedrock-usb-ch9` 20/20 with the bus-reset loop ×20 (was failing at loop 0, also on embassy-usb); 3 hub resets over SWD (PC13 through RTC_CR, as FW-18) each recovered within 1 s. A real brown-out (VBUS_SW inrush) not done.
- ✅ **FW-65 No observe encoder without `meter-samples`**: an image without the feature calls no sampler, yet linked the batcher, outbox and `Series` encoder of `meter.reading`. It now builds with WireWeaver's `observe_samples = false` (SRV-56). Measured with `llvm-size`, release at opt-level z, default features, the same checkout path: 289,580 B → 266,404 B text+data (−23,176 B), data+bss 65,388 B → 61,996 B (−3,392 B). No `series::` or `ww_stream::batch::` symbol is left. With `meter-samples` the image keeps its sizes, 293,780 B text+data and 66,076 B data+bss, and doesn't use the switch. `portwright_api` doesn't change. `Samples` on such an image is refused with `ModeNotSupported`, and `PowerMeter::observe_samples` turns that into `Error::Unimplemented`. Not run on a board. The firmware also says so when a host connects (WireWeaver `ImageFacts`), so a new host fails without asking (mock test `meter_samples_on_an_image_without_them`). With that, on typec_dongle 7c97d27 and wire_weaver 0543991, same checkout path: off 287,316 B → 264,404 B text+data (−22,912 B), data+bss 65,396 B → 62,004 B (−3,392 B); on 291,508 B → 291,764 B text+data (+256 B), data+bss 66,084 B, unchanged.
- ✅ **FW-62 PD task on its own interrupt executor**: the PD source (API-30) ran on the thread-mode executor with the USB server, and embassy's UCPD driver arms the RX DMA only inside `receive`. A server turn across the end of a TX delayed that, so the first GoodCRC bytes overran RXDR: `rx discarded` (RXOVR, `pd_rx_overrun`), or no record at all, and usbpd sent the message again. M1 counted this as a missing or garbled GoodCRC from the sink's FUSB302B, 5 of 155. Cause, measured on B153A with rePort 027 and the ZY12PDN's FUSB302B (3 Nov 2026, a dev PC, opt z): the sink received every attempt with a good CRC (each retry shows the same MessageID twice), 400 Get_Sink_Cap per run gave 3.5% retries with `pd log` streaming (44/1244) and 0.5% without (6/1206), and the counters read 25 overruns and 0 CRC errors. A retried message's TX record is about 575 us late (1200 us after the previous record, 625 us when normal), and its discard comes 63 us later. I2C load on the sink changed nothing: reading its FIFO or plain registers without pause during the replies left 3.7-4.6% against 3.5% (pd_probe's `hammer` case, usb_io_fw HOST-7). Now `pd_task` runs on an interrupt executor at P1 on TIM7's unused vector, above thread mode and below the interrupts at P0. With it: 0 retries in 2000 Not_Supported with and without the log, 0 of 600 in 200 negotiations (7 of 307 per 100 before), 0 of 150 in the M1 rerun, 0 overruns. Hard Reset, Soft_Reset and a late Request behave as before. +144 bytes of flash. PD's poll now comes on top of the deepest thread-mode stack: not measured; the stack has about 79 KB and flip-link makes an overflow fault. Counters `pd_rx_overrun` and `pd_rx_crc` tell the two discards apart.
- ✅ **FW-63 Flash diet of 3 Nov 2026**: the recipe of portwright_template FW-12 and embedded_bedrock TPL-81, one step at a time, release text+data measured with `llvm-size` after each at opt-level z (`fw/portwright/Cargo.toml` release profile), default features. Baseline 314,356 B (wire_weaver 04979e1). (1) wire_weaver 61c095a with SRV-53: 311,940 B. (2) pinned `nightly-2026-11-02` (`fw/portwright/rust-toolchain.toml`): 317,824 B; the dev build no longer fits (FLASH overflowed by 408 B, it had 2,216 B left on stable). (3) `trim-paths = "all"` in the dev and release profiles: 314,904 B; no `/home/`, `.cargo/registry` or `.cargo/git` in the flash sections (`.vector_table`, `.text`, `.rodata`, `.data`), only `.debug_str` still names the embedded_bedrock checkout; the dev build fits again (514,748 B of 516,096 B). (4) `-Zlocation-detail=none` for release only (`fw/portwright/.cargo/config.toml`, `[profile.release] rustflags`): 293,912 B; panic messages say `<redacted>:0:0`, and `portwright device reset-cause [--elf F] [--force]` decodes the record's return addresses (embedded_bedrock ROB-13) as `file:line` frames through `ww_report::crash` (wire_weaver CLT-59), `portwright_core::crash`. Checked on B153A (3 Nov 2026, a dev PC) with a one-shot test image panicking on an out-of-bounds index 15 s after boot: the chain names `portwright::crash_test_index at src/main.rs:306:5` and its callers down to `Reset`. ww_report's `<- panic site` marker picked a stale word above `panic_fmt` (`button.rs:163`) in that run, the chain itself was right. Without `--elf` the ELF is found by build id from `fw/portwright` (its `target/`), not from the repo root. (5) `build-std = ["core"]` with `optimize_for_size` (`fw/portwright/.cargo/config.toml`): 289,780 B; core 11.2 KiB and compiler_builtins 6.3 KiB in cargo bloat (std was 18.7 KiB). The dev build overflows FLASH by 17.6 KB with core at the dev profile (opt-level 3, debug assertions); only the release has to fit (the person, 3 Nov 2026), and no feature set closes it (all off: 17.3 KB over), so `fw/portwright/README.md` says how to build a dev image that fits: `CARGO_PROFILE_DEV_OPT_LEVEL=s`, 444,864 B with assertions kept. (6) No `defmt::Debug2Format` or other core::fmt formatting in the firmware's own code (`{:?}` in its defmt macros is defmt's Debug hint, `defmt::Format`; settings errors already use it), so nothing to replace: 289,780 B. The core::fmt `Debug` code still linked, about 2.2 KB, comes from dependencies' `unwrap`/`expect`/`assert_eq!`: usbpd (`assert_eq!` on `MessageType`, its derived enum `Debug` pulling `char` Debug 628 B; `request::Error` unwrap), embassy-usb (`ReadError`, `EndpointAllocError` unwraps), wire_weaver `ww_defmt_logger` (`expect` on a `shrink_wrap::Error`, lib.rs:552) and `ww_stream::store::persistent_ram::Slot::decode` (`try_into().unwrap()`). In all 314,356 B → 289,780 B (−24,576 B), 226,316 B (221 KiB) free of 504 KiB. Defmt level kept at `debug` (`fw/portwright/.cargo/config.toml`): `info` would be 289,344 B (−436 B), `warn` 286,948 B (−2,832 B). Not taken, as in portwright_template FW-12: panic_immediate_abort, lld `--icf=all`. The final image (698ea7e) tested on B153A (3 Nov 2026, a dev PC): written with `portwright fw update` (34.2 s), `fw version`, `power status`, `pd status`, `settings show` and `device log` (defmt decoded with the ELF) work. 🧪 23 Dec 2026: `send_erased` (`fw/portwright/src/ww/clients.rs`) sends every answer and event through one copy of the code instead of one per type, 5,188 B less flash in the release image; not run on a board.
- ✅ **FW-64 `plug.pd` log ring out of `.data`**: `portwright::pd::LOG` (`fw/portwright/src/pd.rs`, a `portwright_board::pd::Ring<48>`) sat in `.data` at 2,328 B flash: `Record::EMPTY` (`portwright_board/src/pd.rs`) used `Kind::Detached` for the unused slots, whose tag is 1, so the ring's static initializer wasn't all-zero and rustc couldn't place it in `.bss`. `Kind` is firmware-internal (`Record::to_api` turns it into the wire's `PdEvent`, API-30), so adding a variant is no wire change. Added `Kind::Empty` as the first (tag 0) variant, used only by `Record::EMPTY`; `Ring::pop` only ever returns a slot a `Ring::push` wrote, so `Record::to_api`'s `Kind::Empty` arm is unreachable by construction. `llvm-size` before/after (`fw/portwright`, release, same FW-63 build): `LOG` moved from `.data` (`d`, 0x918 B) to `.bss` (`b`, same size); text+data 289,780 B → 287,508 B (−2,272 B), `.data` 3,052 B → 724 B. Checked on B153A (3 Nov 2026, a dev PC): `portwright_board` unit tests pass (65), `pw fw update` to the new image, then `pw pd source on` with a sink attached and `pw pd log --format jsonl` decoded Attached and the Tx `SourceCapabilities` retries the same as before the fix.
- 🐛 **FW-61 No GoodCRC for a reserved message type (usbpd 3.0.0)**: a control message of a reserved type (0x1F) from the sink gets Not_Supported but no GoodCRC first, so the sink retries and reports a failed transmit. usbpd's protocol layer returns `UnsupportedMessage` before `handle_rx_ack` in `receive_message_inner` (`protocol_layer/mod.rs`); with UCPD2 the GoodCRC is sent in software, so it never goes out. USB PD 3.2 §6.12.2.3 acknowledges every message with a good CRC, then the policy engine answers Not_Supported (§6.3.15). Upstream's to fix; seen with `pd_probe --case reserved` (3 Nov 2026).
- ✅ **FW-56 `pd log` keeps capturing when its screen goes away**: in M1 (2 Nov 2026) `pw pd log --restart --for 2.2 -o X 2>&1 | head -1` with a `sender_response` override wrote empty logs, and the sink's Request after a restart got no GoodCRC. Cause, reproduced on B153A (3 Nov 2026, a dev PC, firmware 0.1.1 at a388fa4, rePort 027 with the ZY12PDN): the override note on stderr was the first line, so `head` took it and closed the pipe. The next screen line hit a broken pipe, and the CLI ended there as for any `pw ... | head`, 40-190 ms after its restart, before any record reached the file. Without the override the first line was a record, and the run that showed the bug was the only one piped into `head`. So the loop's three `--restart`s came back to back. Each one's `Off` drops UCPD2 at once, and one of them landed while the sink's 25 ms late Request was on the wire: no GoodCRC. The firmware does what it should: a restart while the last one is still in tSrcRecover or the Rd debounce restarts that wait, so three quick restarts can make one negotiation. Fix in the CLI: with `-o`, a broken pipe on the screen stops the screen output and the capture runs its `--for`; stderr notes are written with `writeln!` (no `eprintln!` panic on a closed stderr). After the fix the same line gives three logs of 8 records each, and the sink four contracts at a 25 ms late Request with SenderResponseTimer 60 ms. The sink's no-attach after its hard reset in that run is pd_bench SINK-3.
- ✅ **FW-13 HardFault handling for production**: `HardFault` and the panic handler save a `bedrock_crash` record
  (cause, registers, 32 stack words, message, uptime, build id) in `.uninit` RAM and reset instead of looping
  (`fw/portwright/src/fault.rs`, `src/last_reset.rs`); the next boot logs it and serves it as `device.last_reset`
  (API-9). The `hard_faults` backup-register counter still counts. Tested 15 Oct 2026 on B153A with a forced fault
  (PC set to 0xFFFFFFF0 through gdb): reset, `Fault` with pc and a symbolized stack in `ww report`. A panic is not
  tested on hardware; `exc_return` reads 0 on the M0+ (bedrock_crash's best effort, the frame is still right).
- ✅ **FW-15 SWD-host over the plug SBU lines**: on rev B it is FW-89, with its own state. As built and tested on B153A (tag `rev-a-final`):
  CMSIS-DAP v2 (bulk, `src/cmsis_dap.rs`) on a composite USB device alongside WireWeaver (`src/ww/`), carrying `dap_rs`'s command processor over a GPIO bit-bang SWD driver
  (`src/swd.rs`: SWCLK/SWDIO on PA1/PA0, the SBU side of the TXS0102 level shifter, orientation-swappable, SWCLK
  clamped 10 kHz..4 MHz since FW-20, default 400 kHz). R211/R212 (the shifter bypass to PB8/PB6) are not fitted on B153A, so
  the driver goes around the shifter: `SBU_OE` (PB2) and `SBU_PU_EN` (PC15) always low, V_SBU at 3.3 V (PD3 high),
  so 3.3 V targets only. No hardware reset line (NRESET/NTRST): `SWJ_Pins` reports it as never asserted. JTAG and
  SWO not wired (SWD only). Orientation is a runtime setting (`plug.orientation`, API-4), not
  auto-detected from CC polarity. The SWD-host pins go Hi-Z on a clean `DAP_Disconnect` and also when the CMSIS-DAP
  v2 endpoints get disabled (USB reset/suspend, probe-rs or its process going away without disconnecting
  cleanly), not just on an explicit `sbu.release` (`src/cmsis_dap.rs::dap_task`): a bench harness only
  has to end the probe-rs session, one way or another, before cutting the DUT's power.
  Tested 12 Oct 2026 on B153A + B129A (CANnify Micro, STM32G0B1) with probe-rs: reads at 100 kHz, 400 kHz and
  1 MHz (16 KB in about 2 s), both cable orientations (flipped = `Swapped`), pins Hi-Z after disconnect.
  Next: a level-shifter mode for 1.8 V targets; SPI-driven SWD is FW-21.
- ✅ **FW-18 Hub brown-out recovery**: the hub (U301) shares `+3V3_DCDC` with the MCU (hw_b153a.md §3); a hard
  turn-on load on the header's switched VBUS (Q102, inrush into a large downstream cap) can sag that rail enough
  to reset the hub without resetting the MCU, which loses the hub's SMBus config and attach state for good
  (seen on the power-cut bench). `src/hub.rs`'s `watchdog_task` notices the loss — the
  composite USB device (carried on hub port 1) dropping out of the configured state it had reached, or a periodic
  I2C probe that reads the hub's VID/PID back all-zero twice (a reset hub waits for its config again; a NAK only
  means busy, FW-41) — and redoes the reset + config + attach bring-up. No probing for 1 s after an attach, and a
  USB-side request within 2 s of one is the echo of our own hub reset, not a new loss.
  Tested 12 Oct 2026 on B153A (power-cut bench, a dev PC): the bench's VBUS_SW line now has a 10R series resistor
  (power-cut-bench session) that stops the original inrush from browning out the hub, so this was verified by a
  debugger-forced hub reset instead (same electrical event as the brown-out, from the hub's point of view): a
  J-Link (`--probe 1366:0105`) wrote PC13 (GPIOC BSRR, `0x5000_0818`) low then high while the firmware kept
  running, 10 times. Portwright's composite device (VID:PID `c0de:cafe`) re-enumerated on the host every time, about
  2.0-2.3 s after each pulse (`journalctl -k`: the hub itself, VID:PID `0424:2512`, re-attaches first). The ~1 s
  target was a rough estimate; ~2 s here is mostly host-side USB re-enumeration overhead, not the
  firmware's own recovery time. Not yet exercised against a real brown-out (needs the 10R resistor bypassed, which
  the user declined for now since the bench is in use for cut measurements).
  Fixed 20 Oct 2026 (FW-41): the I2C probe was a zero-length write that took a NAK for a loss, so it reset the
  hub one or two times 200-600 ms after every boot (the hub NAKs while it attaches and while the host enumerates
  it), and for good while the MCU's own device stayed off the bus. Rechecked on B153A: no recovery at boot
  (`cnt run`, 3 resets), one per PC13 pulse, USB back each time.
  Rechecked 21 Oct 2026 with the FW-46 build: since FW-12 RTC_OUT1 drives PC13 on rev A, so the pulse now goes
  through RTC_CR (J-Link: RTC_WPR 0xCA, 0x53, RTC_CR 0x0020_0000 then 0x0030_0000, RTC_WPR 0xFF; GPIOC BSRR no
  longer reaches the pin). 3 pulses, each found by the I2C probe (all-zero) and recovered about 0.2 s later, hub and
  Portwright back on the host within 1 s.
- ✅ **FW-19 512-byte CMSIS-DAP packets**: `DAP_Info` reports `MaxPacketSize` 512 (`dap_rs` feature `usb-hs`, which
  changes nothing else) instead of 64, so `DAP_TransferBlock` carries 126 words per USB round trip instead of 15.
  The endpoints stay Full-Speed 64-byte bulk: `src/cmsis_dap.rs` puts a request together from several OUT packets
  and splits a response over several IN packets. The rules are in the `portwright_dap` crate (repo root, unit-tested
  on the host):
  - A request ends where its own bytes say (command lengths parsed per the CMSIS-DAP layouts), not at a short
    packet or after a pause: probe-rs 0.32 sends no zero-length packet after a request that is an exact multiple
    of 64 bytes (25 batched register writes are 128), and a pause cannot tell a slow host from a finished request.
  - A request whose rest does not arrive within 100 ms is dropped and the next one starts clean; one cut short
    by a short packet, one longer than 512 bytes or one asking for a response over 512 bytes is dropped too (no
    response, counters `dap_requests_truncated`, `dap_requests_too_long`, `dap_responses_too_long`). This also
    closes a panic on host input: `dap_rs` indexes past the end of a truncated request.
  - Commands with a layout the firmware does not know (vendor, UART, `DAP_ExecuteCommands`) end at a short packet
    or after 10 ms of silence.
  - A response that is an exact multiple of 64 bytes and shorter than 512 gets a zero-length packet (probe-rs
    reads more than the response holds); the host gets 1 s to read a response (`dap_response_timeouts`), then the
    task goes back to listening, so `sbu.release` is never stuck behind a host that stopped reading.

  Hi-Z on `DAP_Disconnect`, on endpoint disable and on `sbu.release` is unchanged.
  Tested 13 Oct 2026 on B153A + B129A (a dev PC, probe-rs 0.32, release build with `plug-vbus-on`, before =
  0.4.1): the link works and is clean, but the gain is about 9 %, not the 4-5x expected. 64 KB of B129 flash at
  1000 kHz: 7.7 s -> 7.05 s with 32-bit accesses (`probe-rs read b32`), 30.3 s -> 27.3 s with 8-bit, bytes
  identical to the read before. `portwright swd memtest --size 16K` at 100, 400 and 1000 kHz and the full 144 KiB RAM
  at 1000 kHz: all patterns pass (2.1 / 6.0 / 9.6 KiB/s; 9.0 KiB/s at 1000 kHz before). PA0/PA1 and PD0/PD2 are
  inputs without pull after the session (GPIOA/GPIOD MODER and PUPDR read through the J-Link). The `dap_*`
  counters were not read.
  Why so little: the USB round trips were not the bottleneck, the bit-bang is. 16384 words in 7.05 s is about
  430 us per word where a real 1 MHz SWCLK needs about 50 us, and the rate still follows the requested clock
  (2.1 KiB/s at 100 kHz): `src/swd.rs` spends several microseconds per bit on top of the half-period delay. The
  next step for speed is there (a tighter bit loop, or SPI-driven SWD as planned under FW-15), and one request
  now holds the executor for about 55 ms at 1000 kHz (126 words) and about 0.25 s at 100 kHz.
- ✅ **FW-20 Faster bit-bang SWD**: the SWD clock is what was asked for, up to about 3 MHz.
  FW-19 showed the bit loop was the limit: about 50 CPU cycles of overhead per clock edge (embassy `Flex` calls,
  the orientation re-read per edge), so "1 MHz" ran at about 400 kHz. `src/swd.rs` now clocks through two
  inline-assembly kernels on GPIOA's BSRR / BRR / IDR (one store per edge, SWCLK falling and the next SWDIO bit in
  the same write), with the orientation resolved once per transfer and the SWDIO direction switched through MODER
  (pull-up kept). Each clock half is a countdown loop; how many iterations give the requested clock comes from a
  calibration at boot that times the same kernels with SysTick while the pins are still inputs (the plug sees
  nothing), arithmetic in `portwright_dap::swclk` (unit-tested). The clock never runs faster than asked
  (`DAP_SWJ_Clock` is a maximum); anything from 3 MHz up gives the kernels' fastest, about 3 MHz real. The boot
  log prints the measured costs and the top SWCLK. Both clock halves are the same length at every speed: each
  kernel does the next bit's work in the low half and its loop counter in the high one, and an odd spin goes to
  the low half. Cap 3 MHz (`MAX_FREQUENCY_HZ`), default still 400 kHz; sampling before the rising edge, SWCLK
  driven on every path and the Hi-Z release unchanged.
  The usable clock also depends on the DUT: series resistors and clamp diodes on its SWD lines slow the edges
  (B129A: 200R + 5V6 zener, tau about 70 ns), so a short clock half no longer reaches a clean low. On B129A use
  2 MHz or less.
  Tested 13 Oct 2026 on B153A + B129A (a dev PC, probe-rs 0.32, release build with `plug-vbus-on`, flashed and run
  by the parent session): 64 KB of B129 flash with `probe-rs read b32`, bytes identical to the 0.5.0 read, in
  9.96 / 3.13 / 1.77 / 1.27 / 1.07 s at 100 / 400 / 1000 / 2000 / 4000 kHz (0.5.0 at 1000 kHz: 7.03 s; 4000 kHz is
  about 60 KB/s). `portwright swd memtest --size 16K` at 400, 1000, 2000 and 4000 kHz and the full 144 KiB RAM at
  4000 kHz pass (72 s, 493 s at 1000 kHz on 0.5.0); 100 kHz memtest not run. PA0/PA1 and PD0/PD2 inputs without
  pull after the session. The real SWCLK was not measured (no logic analyzer channel on SWCLK); derived from the
  read times (time per word = fixed overhead + 54 clocks / f, about 50 us of overhead), it is within a few percent
  under the requested 100, 400 and 1000 kHz. Scope (M2K at 100 MS/s on B129 J2-9 SWCLK / J2-10 SWDIO, flying
  leads, by the parent session): 1000 kHz asked -> 0.97 MHz, 53 % duty, clean 0..3.18 V; 4000 kHz asked -> median
  period 330 ns (3.03 MHz, fastest 240 ns) at 70 % duty (high about 230 ns, low only about 100 ns), the clock at
  B129 swinging only about 0.7..3.1 V (the DUT's RC above; G0 VIL is 1.0 V), memtest still passing. The equal
  halves above are the fix for that. Re-measured with the fix (babf602, same setup): 1000 kHz -> 0.98 MHz at 49 %
  duty, -0.07..3.18 V; 2000 kHz -> 2.00 MHz at 52 %, 0.06..3.09 V; 3000 kHz -> 2.78 MHz (360 ns) at 47 %, low
  0.16 V (worst 0.28), high 2.89 V (worst 2.82). 64 KB reads identical in 1.77 / 1.29 / 1.19 s at 1000 / 2000 /
  3000 kHz, memtest 16K at 400 / 1000 / 2000 / 3000 kHz pass, Hi-Z after disconnect holds.
- 🧪 **FW-21 SPI-driven SWD** (experimental): a second SWD-host mode, `SwdMode::Spi` (API-5), next to the default bit-bang
  mode. On B153A the SPI pins reach the plug only through the TXS0102 level shifter (R211/R212 not
  fitted, hw_b153a.md §8), so the mode engages that side: PA0/PA1 Hi-Z, SPI2 on with SWCLK = SPI2_SCK on PB8 and
  SWDIO = SPI2_MOSI on PB11 + SPI2_MISO on PB6 (same net, full duplex, MOSI switched to input while the target
  drives), then `SBU_OE` high; V_SBU stays 3.3 V. Every frame CPOL 0 / CPHA 0, LSB first, 4..16 bits: request 8 |
  turnaround + ack 4 | read: data 16 + 14 + (2 data + parity + turnaround) 4, idle 8 | write: (turnaround + 15
  data) 16 + 16 + (1 data + parity + idle 8) 10. MOSI only drives where the target is done or drives the same level
  (the OK ack's last bit is 0); WAIT / FAULT get a bit-banged turnaround and idle on the same pins, and so do SWJ
  sequences (any bit count) and clocks under 250 kHz (`src/swd.rs`, "SPI-driven SWD"). SPI clock = 64 MHz / 2^n,
  never above the request, cap 4 MHz (`SPI_MAX_HZ`). Normal orientation only: SBU1_VT has no MISO
  pin, a swapped cable falls back to the direct bit-bang. Every release (`DAP_Disconnect`, endpoint disable,
  `sbu.release`) takes `SBU_OE` low first (its 10K pull-ups on both sides go with it), then PB6/PB8/PB11 Hi-Z and
  SPI2 off; switching back to bit-bang does the same. Selected at run time with `swd.mode`, or at boot with the
  firmware feature `swd-spi` (the CLI has no command for it yet, CLI-17). ⚠️ Not for a board with R211/R212 fitted.
  Tested 13 Oct 2026 on B153A + B129A (release build with `plug-vbus-on,swd-spi`, by the parent session): 64 KB
  reads identical at 100 / 1000 / 2000 / 4000 kHz in 10.02 / 1.86 / 1.40 / 1.24 s, 8000 kHz fails (protocol
  error); memtest 16K at 100 / 1000 / 2000 / 4000 kHz pass; after disconnect PB2 is low and PB6/PB8/PB11, PA0/PA1,
  PD0/PD2 are inputs. But the signal through the TXS0102 is poor at B129A: SWCLK highs peak at only about 2.3-2.5 V
  at 1 MHz and about 2.0 V at 4 MHz (lows reach 0 V), host-driven SWDIO highs ramp toward 3 V over microseconds.
  After its one-shot the TXS0102 holds a high only through its 10K pull-up, against B129A's 10K pull-down (R28) on
  SWCLK (a divider at about 1.6 V) and the 200R + zener capacitance: the G0's Schmitt inputs cope, but it is below
  VIH (0.7 VDD) on paper. Not for targets with pull-downs below about 50K on SWD. And it is not faster than the
  bit-bang here (1.24 s at 4 MHz vs 1.19 s for FW-20 at 3 MHz), so bit-bang stays the default and SPI stays
  experimental: 🧪 on purpose, no more bench time planned.
- 🧪 **FW-22 Board variant detection**: Main (2-port USB2512B) vs. Plus (4-port USB2514B, not decided/built yet)
  identified at boot from a GPIO strap, not the hub's PID (`src/hub.rs::read_board_variant_strap`,
  `portwright_board::hub`). Reading the hub's own power-on-default VID/PID/DID (HUB-5) before
  configuring it does not work on this hub's SMBus-slave strap — it reads all-zero regardless of delay (tried
  0/5/100/1000 ms), confirming hw_b153a.md §9's existing caution that these registers hold whatever was last
  written there, not a factory default. The signal used instead: PA10 (`SBU_TO_USB`, U901 S) carries R902, a
  10K pull-down fitted only on Plus (hw_b153a.md §9/§11); read against the MCU's own ~40k pull-up after
  releasing PA10's UCPD1 dead-battery pull-down (`SYSCFG.cfgr1().ucpd1_strobe`, resolves the 🔍 open in
  hw_b153a.md §11), high = Main, low = Plus. `portwright_board::hub::hub_config` then builds the hub's config
  (`usb251xb::Variant`, port count, D+/D- swap mask for FW-6) from the detected variant instead of a hardcoded
  Main constant; the pure mapping and config builder are host-unit-tested for both variants (`portwright_board::hub`,
  `just test`), including the not-yet-built Plus. Variant exposed read-only over WireWeaver
  (`device.variant`, API-7, FW-11 hw_info). Tested 14 Oct 2026 on B153A (J-Link via a dev PC):
  reads PA10 high → `BoardVariant::Main` on 2 cold power-cycles (true replug, J-Link VTref
  0.00 V between them) and 2 debugger-forced resets, hub attaching correctly every time. 🧪 because Plus is
  untested hardware.
- ✅ **FW-23 Firmware clippy clean**: `just lint` runs `just fw-lint` (`cargo fmt --check` and
  `cargo clippy --bins --examples -D warnings` in `fw/portwright`, for the default features, `--all-features` and
  `--no-default-features`), so a lint or a feature-gated path that stops building fails the lint. The 13 lints of
  15 Oct 2026 were gone by 24 Oct but for the doc list indentation in `hub.rs` / `swd.rs` and `uart::replay` dead
  without `uart-replay`; the `usb_serial` example follows embassy main's API (`Usbsel::Hsi48`, `Driver::new`
  interrupt last). Fixed 24 Oct 2026.
- 🚧 **FW-24 WireWeaver USB throughput**: was ~30% of USB FS bulk (`ww usb-loopback`, 1 KB
  messages: 152 round trips/s, 373 kB/s host -> device, 316 kB/s device -> host). Done: flash prefetch on
  (`main.rs`, embassy-stm32 0.6 leaves it off on the G0), off again since FW-38 (ES0548); release `opt-level = 3` instead of "z" (~40% faster
  here; back to "z" in FW-57); WireWeaver TR-12 (U2Head byte fast path, replies flushed when no request waits); double-buffered bulk
  endpoints (`src/ww/mod.rs`, `WireWeaverClass::with_endpoints`) from embassy-rs/embassy#7275, merged; embassy from
  upstream main at a pinned rev (`fw/portwright/Cargo.toml` `[patch.crates-io]`, 19 Oct 2026; before: the romixlab/embassy
  `donguru-0.6-double-buffer` fork). Release
  build now: 1 KB 335 round trips/s, 664-676 kB/s host -> device, 520 kB/s device -> host; 64 B 2400-2500 round
  trips/s, 540 kB/s each way. Tested 15 Oct 2026 on B153A. Open: back to
  crates.io embassy once the next embassy-stm32 release ships;
  device -> host stays ~520 kB/s with the device ~30% idle (CRC burst per message, copies: WireWeaver TR-12).

- ✅ **FW-25 B129A answers no SWD through the CMSIS-DAP** (not a Portwright bug): from 15 Oct 2026 `probe-rs read
  --probe c0de:cafe` got a timeout / a protocol error from B129A, also with v0.6.0, the firmware that read it on
  13 Oct. Cause, as far as seen from here: B129A's core was held in reset by the unpowered M2K (ADALM2000) whose scope leads were still on its
  J2 from the 13 Oct measurements (16 Oct 2026, fw25). The SWD link itself worked all along (DPIDR 0x0BC11477,
  debug power-up acknowledged), but DHCSR read 0x02000001 with S_RESET_ST set again on every read, no halt even with
  VC_CORERESET + C_HALT (pyOCD attach), RAM / RCC / DBGMCU read 0, and a plug VBUS power cycle didn't change it.
  With the M2K powered again (USB, 16 Oct 11:54) the core runs (DHCSR 0x01000001, DBGMCU IDCODE 0x10016467) and
  B129A draws 18 mA at 5.23 V instead of about 10 mA. Checked on the way: the SWD wire path in `swd.rs` /
  `cmsis_dap.rs` is unchanged since v0.6.0 apart from formatting; during `DAP_Connect` the B153A drives PA0/PA1,
  PD0/PD2 high, PD3 high, PA6 on, PC14 no fault (J-Link reads); with CC high SBU2 (PA0) is pulled up (target
  SWDIO) and SBU1 (PA1) held low by R28 (SWCLK), so B129A's SWD mux switches. Lesson for a bench DUT: an unpowered
  instrument left on its pins can hold it in reset; an attach that reads DPIDR but never halts points there.
- 🐛 **FW-26 ADC DMA overrun while writing to a host that died**: a host process killed without disconnecting leaves
  the server task writing (log stream events since API-10, observed properties before) until the 250 ms packet
  timeouts end in "USB write timed out"; one or two `ADC: DMA ring buffer overrun` (`adc_overruns`) show up in that
  window, seconds after the kill, so the meter loses a window. Seen 16 Oct 2026 on B153A with the API-10 firmware;
  no overrun idle for 2 min nor with a host reading the log for 60 s. Not checked on main's firmware with an observer
  killed the same way. Suspect: USB interrupts while the IN endpoint NAKs (double-buffered endpoints, FW-24). Seen
  again with the non-blocking RTT tee (FW-27) and no probe attached, ~2 s after the timeout: not the RTT.
- ✅ **FW-38 HardFault from flash prefetch across the banks** (ES0548 2.2.10): with prefetch on (FW-24) the CPU
  ran wrong instructions after a call from bank 2 into bank 1 (0x0804005c -> `BufReader::read_le32` at 0x08039d18)
  and HardFaulted with garbage in r0-r3, within seconds under `ww usb-loopback` (19 Oct 2026, B153A, the embassy
  main build of FW-24; the 0.6 fork build has the same bug, its layout just didn't hit a failing branch). ES0548
  Rev 4: "In rare cases, the code prefetch may fail upon branching and function calls across flash memory banks,
  when the device operates in dual-bank mode", 512-Kbyte devices always dual-bank, not fixed in revisions A, Z/3,
  Y/4, workaround "None". Proof with one binary: prefetch cleared at run time through the probe ran 8 loopbacks
  clean, set at run time on a build without it faulted in 8 s at the same instruction. Fix: prefetch stays off
  (`main.rs`). Cost (release opt-level 3): 1 KB 311-313 round trips/s, 631 / 491 kB/s (prefetch on: 332, 655 /
  512); 64 B 2.1-2.2k/s, 362-367 / 518 kB/s (2.3-2.4k, 441 / 536). Prefetch could come back with all code in bank 1:
  `.text` is 358 KiB at opt-level 3, 254 KiB at "s" (ends 0x0803f7e4, 2 KiB below bank 2), 240 KiB at "z".
: the firmware runs the same with or without a probe: `ww_defmt_logger`'s RTT tee
  writes each frame whole or skips it, with the channel forced to NoBlockSkip before every write, as probe-rs
  switches it to blocking on attach. Code: WireWeaver `ww_defmt_logger` (`tee_frame`, `rtt_skipped()`, host test
  `rtt_tee_never_blocks`), `fw/portwright/src/log.rs`; `debug.log_flood` yields between lines. Tested 16 Oct 2026 on
  B153A: three floods of 1000 with probe-rs attached and three without, each 227 lines + "773 lost" over USB, no ADC
  overrun from any of them (probe-rs showed what fit, 753 of 3000 lines); a line costs ~62 us instead of ~620 us
  with the blocking channel. Before, the flood overran the ADC twice over: the blocking RTT channel and a flood
  handler that never yielded (~62 ms in one go, still an overrun with the tee fixed).
- 💡 **FW-28 Standalone mode**: what Portwright does when it powers up with no computer on the receptacle (a charger, a
  power bank): `device.settings.standalone` = `Off` (default) / `PdInspect` (ask the source for its capabilities,
  blink the result, keep it for `pw pd last`) / `PdBridge { max_voltage }` (sink to the charger, source to the DUT,
  both conversations kept, API-30) / `RunSeq` (FW-33) / `PowerLog` (record the meter into flash until a computer
  reads it).
  The plug stays off unless the mode itself switches it, within its limits. Labs `charger-inspector`,
  `pd-both-sides`, `voltage-sweep`. Needs API-23, API-19.
- 💡 **FW-29 Meter history on the device**: one averaged point a second (V, I, P, energy) for the last 24 h in a RAM
  ring (~17 KiB), so a host that sleeps or reconnects backfills its log without holes; `meter.history(since)` as a
  stream. Lost on a power cut of the dongle itself. Lab `overnight-log`.
- 💡 **FW-30 Fast current trip from the ADC analog watchdog**: the G0's ADC AWD on the current channel opens the plug
  switch from its interrupt within microseconds of a sample beyond the trip, instead of the guard's ~15 ms update;
  the guard keeps the slower voltage and power checks. Needs the trip current in ADC counts after FW-9 calibration.
  Lab `safe-first-power-on`.
- 💡 **FW-31 Watchdog on the dongle**: the DUT shows it is alive by toggling a pin (header IO or plug SBU) or printing
  a line on the SBU UART; when it stays silent for `timeout` (after a `grace` for booting) Portwright cycles the plug
  VBUS by itself, counts the cycles (persistently) and keeps going with no computer. Lab `hung-board`.
- 🧪 **FW-32 Precisely timed power events**: `plug.vbus_cycle` takes `after` (0 to 60 s from the call) and
  `plug.vbus_pulse` cuts plug VBUS for 10 µs to 1 s; both edges come from TIM2 (1 µs, 32-bit) and its P0 interrupt,
  not the executor, and the pulse answers with the enable-low time and the off edge's lateness as TIM2 counted them
  (`fw/portwright/src/power.rs`, `portwright_board::power::Timed`, API 0.9.0, wire w2.2 or a later line). CLI
  `pw power cycle --after`, `pw power pulse`; Python `power.cycle(after=)`, `power.pulse()`; mock; book page
  `docs/advanced/power_cut_tests.md`. Tested 9 Dec 2026 on B153A (nothing on the plug, VBUS from the host), the
  timer side only: pulses of 10 µs to 1 s keep PWR_EN low 12 to 14 µs longer than asked (10 µs gives 27 µs), the off
  edge 8 to 9 µs late, the on edge about 22 µs (the guard's check comes first); `cycle --off 200ms --after 2s` took
  2282 ms end to end; `vbus_timer_spurious` and `vbus_cycle_answers_dropped` stayed 0. A defmt line holds a critical
  section for about 250 µs and stretched 20 to 250 µs pulses to 262 µs until the start log went; edges later than 50 µs
  are counted (`vbus_timer_late_edges`). Still to check on B153A: the shortest dropout plug VBUS shows (AOZ1375
  turn-on, 1.6 ms typical delay plus 0.4 ms rise by its datasheet), not measured: it needs a scope on plug VBUS or a
  device on the plug. Lab `power-cut-test`.
- 💡 **FW-33 Sequences on the dongle**: a short list of steps stored in flash (PD request / PPS level, power on/off
  with limits, sweep, wait, mark) run by the firmware without a computer (FW-28 `run-seq`), with the meter logged
  per step for reading back. Small interpreter, no scripting language. Lab `voltage-sweep`.
- 💡 **FW-34 RTT reader on the dongle**: Portwright finds the DUT's RTT control block over its own SWD link and streams the
  up-channels to the host, stamped with the meter's clock, so log and current share one time axis without
  probe-rs. defmt decoding stays on the host (ELF). Excludes a probe-rs session at the same time. Lab
  `logs-and-current`.
- 💡 **FW-35 Plug-side VBUS sense**: the voltage after the switch and shunt (`+V2`) on an ADC channel, as
  `meter.reading.vbus_out`: the DUT's real voltage, the switch drop, back-feed seen with the plug off. The divider is
  on the board, and `adc` reads it as `vbus_plug` (FW-99). Labs
  `plug-voltage-mod`, `daisy-chain`.
- 🧪 **FW-36 FDCAN on the plug and the header** (`fw/portwright/src/can.rs`, `can/driver.rs`, `src/ww/can.rs`, rules in
  `portwright_board::can`): FDCAN1 on SBU (SBU1 RX, SBU2 TX, one plug orientation only) and FDCAN2 on the header (H0 TX
  at 3.3 V, H3 RX, VIO of at least 3.0 V), classic CAN and CAN FD, logic level (a transceiver for a real bus). Cargo feature
  `can`, part of the lab firmware (FW-123); it does not fit beside `net`.
  - Clock: 40 MHz from HSI16, trimmed against the USB start-of-frame one step at a time. Without it the port only
    listens after 10 s or 2 K. Rates that leave less than 0.75 % for the clocks of two nodes are refused (ISO 11898-1).
  - Delay compensation (TDC) from 1 Mbit/s of data on, bus-off recovery, filters in hardware, every lost frame counted.
  - A decision is the average of 16 readings, one a second when locked. A single reading has a standard deviation of
    207 to 222 ppm, 428 at most (B153A, bench image, 23 Dec 2026).
  - HSI16 against the start-of-frame, averages of 1 s at rest on B153A: mean 2203 ppm untrimmed (1650 to 2711), -749 ppm
    at HSITRIM 63 (-1372 to -112). It wanders: standard deviation 280 ppm, 200 ppm from one second to the next, 657 at
    most, gone after about 10 s.
  - Budget 4500 ppm for the board's clock (`can/tolerance.rs` has the parts): 3350 with a host, 4400 after 10 s without
    one. It rests on one chip at 31 °C.
  - To measure on a rev B board, first: HSI16 against the start-of-frame over temperature, how far one trim step moves
    it, the wander at rest and during the warm-up from a cold start, and the drift without a host. Until
    then no bus should rely on it.
  - Then: the loop delay with a transceiver on the header at 2 Mbit/s of data (TDC value in `FDCAN_PSR`); B129A on the
    plug at 500 kbit/s and 500 kbit/s / 2 Mbit/s; B135 with a transceiver on the header, 1 Mbit/s classic and 1 / 2 Mbit/s
    FD at full load (counters of lost frames); bus-off by a short of the two lines and the recovery, both seen by an
    observer of `can[].status`; no more than ten updates a second on a bus with errors, and no lost frames from it; a
    device without power on the plug (nothing driven). Lab `can-on-the-plug`.
- ✅ **FW-133 A list of the places that can panic** (`fw/portwright/panics.toml`, `portwright_panics`): `just fw-panics`
  fails when a release image of `standard` or `lab` can panic in a place that the list lacks, and prints its line and
  inline chain; the job `firmware` of the CI runs it. A call that several checks share is followed back to them. 1471
  places; groups cover the libraries of others, borrows of a `RefCell` and `async` states. Entries are a function, a kind
  and a number, so code can move. A group holds its number too: a library's fails when it grows, those of `RefCell` and
  `async` only print it (`may_grow`). In 25 commits of 24 to 28 Dec 2026, one would have failed by a library's number;
  the `RefCell` group grew in eight of them. An entry may lapse, on a day (`expires`) or with another version of its library
  (`version`): the recipe then fails and prints its reason first. Of the last six firmware commits it would have reported one: the new usbpd of
  API-30, with one check more in `receive_message_inner`. The book names the limits (building from source).
- 🧪 **FW-136 Answers that never change as ready bytes** (`portwright_answers`, WireWeaver SRV-121): its `build.rs`
  encodes the answers of `adc.capabilities` (with and without a calibration), `can[].capabilities`, `clock.info` and
  `gpio[].pin[].capabilities` from the values in `portwright_board`, and the firmware holds only the bytes. Release
  images: `standard` 450.54 KiB of flash (462.45 before), `lab` 431.52 KiB (444.66 before), the same RAM. The two
  tables of ADC channels took 7.3 KiB of it, the encoder of units 1.3 KiB; `adc-api` now costs 1.7 KiB. The bytes are
  those of the ordinary encoder (`portwright_answers/tests/it/main.rs`). Needs ww_base from 78e6c9c on, where `NumericValue` has one wire hash in
  every build (STD-150). Not here, as they depend on the I/O level: the capabilities of `i2c[]`, `uart[]` and a GPIO
  bank. Not run on a board; to check: `pw adc read`, `pw info` and `ww` on `can[0].capabilities` as before.
- 🧪 **FW-134 Fewer checks that can't fail**: the compiler gets the fact in a type. The ADC's sequences carry the place of
  each input (`adc.rs` `Sequence`), divisors are `NonZero` (`die_temperature.rs`, `sbu/turn.rs`), requests of CMSIS-DAP
  are read with `split_first_chunk`, the header UART divides a table of clocks. 1534 places before, 1475 after:

  | Image | Flash in `release`, before and after | Traps in `release-abort`, before and after |
  |---|---|---|
  | `standard` | 477,864 and 477,140 bytes | 406 and 399 |
  | `lab` | 457,560 and 456,988 bytes | 378 and 371 |

  In `release-abort` the images are 52 and 112 bytes larger. Two divisors lie in other repositories:
  `ww_stream` `observe.rs` and `exact_units` `ratio.rs`. Not run on a board.
  To check on rev B: `pw adc` and `pw power status` read as before, the guard trips, an SWD target answers at 10 kHz and
  at the highest clock, the header UART runs at 300 baud and 1 Mbaud, and CAN passes frames in both directions.
- 🧪 **FW-137 VBUS guard at the supply of each reading**: switching on a device of about 110 µF made the dongle's own
  3.3 V dip, and a constant 4.75 V read as over 5.5 V or 7 V (B153A, 0.38.1, 1 Jan 2027: 5 of 6 and 3 of 7 switch-ons
  tripped, none of 9 with 20 V). The highest single code of an update was converted with VREFINT averaged over the meter
  window. Now every sequence is judged with the VREFINT before and after it, and the lower supply of the two counts
  (`portwright_board::vbus_guard`, which has the reasons; fed by `src/adc.rs`). This holds for the voltage limit, the 22 V
  cut (FW-98) and the reverse-power guard (FW-112). With a steady supply a rise trips in the same sequence as before; while the
  supply moves, a VBUS just above the limit waits for the first steady sequence, and 9 V trips a 5.5 V limit at once. A VBUS
  code at full scale counts as above 22 V. An implausible VREFINT is left out, and with none left the supply is taken as
  3.6 V (counter `adc_vrefint_implausible`). A dip under 0.7 ms between two VREFINT readings still trips.
  Unchanged, with the same fault: the current and power limits' current (reads up to 1.5 times too high at 2.2 V, and the
  amplifier's reference lags a dip) and the samples of `meter.reading`. Cost: 676 B of flash in standard and 692 B in lab,
  16 B of RAM, no new place that can panic; about 8,500 instructions per update as before, 10,700 instead of 9,700 at worst
  (QEMU, opt-level z). Tested on B153A on 1 Jan 2027 with a port of it (92809510): B129A at 4.77 V, no trip in 20 switch-ons at
  5.5 V and 7 V, where 0.38.1 tripped in 6 of 10 and 3 of 10. Its log shows the supply at 1.98 to 2.26 V, and the USB hub
  drops out each time. Check on rev B: a B129A on the plug at 4.75 V, 10 switch-ons each with
  `--allow-voltage` 5.5 V and 7 V and no over-voltage trip, with +3V3 and VBUS on a scope; a supply stepped from 5 V to 6 V
  trips a 5.5 V limit within 20 ms, also during such a switch-on; the checks of FW-98 and FW-112.
- 🧪 **FW-135 Types that make a wrong index or length impossible**: what the plug and the header each have one of is a
  `PerPort<T>` (`portwright_board/src/per_port.rs`), taken by the `Port` and never by a number; a handler makes the
  `Port` once from the index of the request, and answers an error for another index. Used by CAN, the UARTs and I2C.
  Bytes with a length are one `heapless::Vec`, whose length can't pass its room: CMSIS-DAP requests and answers, PD
  records, I2C transfers (`portwright_board::i2c::Xfer`) and answers, SMBus blocks. What does not fit is an error or a
  counter (`dap_no_room`, `i2c_xfer_broken`, `i2c_scan_overflows`, `hub_smbus_too_long`, `hub_smbus_too_short`,
  `uart_rx_slot_full`: all stay 0). `RxSlot` keeps its own array, as the UARTs read from the DMA ring right into it, and
  `can::queue` is a ring of bytes, not a buffer with a length. A read of a UART, a pipe or USB gives its bytes and not a
  number (`fw/portwright/src/taken.rs`); a number above the buffer counts as `io_len_bad` and stands for no bytes.

  | Step | Places | Entries | Flash of `standard` | Flash of `lab` |
  |---|---|---|---|---|
  | before | 1475 | 349 | 474,808 bytes | 454,656 bytes |
  | `PerPort` | 1459 | 345 | +192 bytes | +1,136 bytes |
  | bytes with their length | 1417 | 323 | +40 bytes | +248 bytes |
  | reads that give the bytes | 1405 | 318 | +128 bytes | +136 bytes |

  On WireWeaver 0.27.0 and FW-136: 1471 places in 348 entries before, 1400 in 315 after.
  A CAN frame to send brings its padded data with it (`can::TxPlan`), so no other length can go with it; a frame whose
  length does not fit at the controller is rejected with its credit back and counted, `can_tx_bad_length`.
  RAM of the statics: 72 bytes more in `standard`, 48 in `lab`, for the rings and alignment. Not run on a board.
  To check on rev B: both UARTs at once, each with its own bytes; both CAN ports, with frames in both directions; an SWD
  session with a flash and a memory dump; `pw i2c` scan, write, read and a transaction of several operations;
  `debug.hub_read` (firmware with `debug-api`); `pw pd log` with a charger; a serial terminal on the
  plug, with a break; the counters above stay 0.
- 🧪 **FW-128 Panics without text, as a build choice**: the cargo profile `release-abort` (`fw/portwright/Cargo.toml`,
  `panic = "immediate-abort"`) turns each panic into an undefined instruction. Off by default; the `release` images are the
  same with and without it. Measured on 27 Dec 2026 on WireWeaver 0.26.0, flash and RAM:

  | Image | `release` | `release-abort` | Flash saved |
  |---|---|---|---|
  | `standard` | 463.61 KiB, 111.05 KiB | 442.48 KiB, 110.80 KiB | 21.1 KiB |
  | `lab` | 443.75 KiB, 121.82 KiB | 432.80 KiB, 121.57 KiB | 11.0 KiB |

  The record says `Fault` without a message. Of the 406 trap instructions of `standard`, 135 have no source line in the ELF, as
  the compiler merges them; the function is known. `device.firmware` reports the profile `release-abort`. Not run on a board.
  To check on rev B: with an output on, a panic switches it off, and `pw device reset-cause` names the place.
- 🧪 **FW-131 End of a network connection without a flood of ACKs** (`fw/portwright/src/net/http.rs` `close`): what was
  written is acknowledged first (1 s at most), then the end (FIN) goes out; not acknowledged in time, the connection is
  reset. Before, smoltcp 0.13.1 could send the end as a window probe, and then one empty ACK after the other
  (smoltcp issue 1266). Shown on the host through embassy-net 0.9.1 with random peers: the old order floods with a limit
  of 3 s, and not with the firmware's 1 s, as each probe moves its timer on by 2 s or more; the new order never floods.
  The page has a `Content-Length`, so a browser does not wait for the end. Against Linux's TCP over a TAP the last byte
  comes as early as before, in answers of 128 bytes to 20 KiB.
  To check on rev B: `curl -w '%{time_total}' http://10.x.y.1` before and after, the page whole; a WebSocket closed by the browser, and
  the page loaded again at once; `http_flush_timeouts` stays 0.
- 🧪 **FW-129 Outputs off after a stack overflow** (`fw/portwright/src/fault.rs`, `portwright_board/src/crash.rs`): the
  HardFault handler pushed onto the full stack before it switched anything off, so the core locked up with the outputs on
  until the watchdog, 8.2 s at most. The entry now uses no stack until the stack pointer is at the top when less than
  2 KiB are left; then outputs off, record, reset. By the manuals the core does enter the handler when the exception frame
  does not fit: a derived exception that ends as the HardFault (DDI0419E B1.5.6, B1.5.11). PM0223 does not say it; the
  STM32G0B1 of a rev A board does it (below). pc and lr of that frame are lost: both are 0 in the record, whose message is `HardFault: stack
  overflow` and whose stack words are the return addresses at the bottom of the stack. A guard zone would not save the
  frame, as the core stacks through the same pointer. Behind it, a lockup of the core opens U601 without software
  (`LOCKUP_LOCK` to TIM1's break, RM0444 rev 6 8.1.2), also for a fault in the NMI; VIO and SBU stay as they are then.
  Checked in the disassembly of both release images: no push before the stack pointer is set.
  Shown on a rev A board (27 Dec 2026, bench image of FW-120), from the call to the USB disconnect, 50 ms of it the delay
  of the test: 0.27 s with a record `HardFault: stack overflow`, pc and lr 0; with the old handlers 7.87 s and only
  `Watchdog`. The bench image keeps every switch off, so the outputs and the lockup cut are open until rev B.
  To check on rev B, with an image of the feature `crash-test` (CORE-41): `pw-bringup --hands-on` in a chain, check
  `crash-power-off`; plug VBUS and the enable of U601 on a scope from the crash on; `pw device reset-cause --elf` names the
  function that filled the stack; with a register read, `SYSCFG_CFGR2` has bit 0 set.
- 🧪 **FW-130 A crash inside a log line**: both crash handlers logged, and the logger panics when it is taken twice, so the
  board waited for the watchdog, 8.2 s at most, with the outputs off. The HardFault handler logs nothing now; the panic
  handler logs only when no line is being written (`log.rs` `is_free`, `portwright_board::crash::OpenLines`), for a
  debugger, which stops the core there. The next boot logs `last reset`, the message and the registers from the record, over
  USB too; a line of the handlers never reached the USB log. r0 to r3 and r12 were only in the HardFault line on RTT.
  Shown on a rev A board (27 Dec 2026, bench image, measured as in FW-129): a panic inside a log line 0.19 s, a HardFault
  inside one 0.34 s, each with its record; with the old handlers 8.23 s and 8.16 s.
  To check on rev B: `crash-power-off` (CORE-41); after it `pw device log` has `before it:` with the message of the crash.
- 🧪 **FW-132 The call chain of a panic was the one of the crash before**: `bedrock_crash::capture_panic` copies the old
  record to the stack and searched for return addresses from below that copy, so it took the old record's first. Every
  panic was affected while a crash from before was in the RAM, which is until a power-off or `pw device reset-cause
  --clear`. Cause, message, place and uptime were right, and so was the record of a HardFault. Seen on a rev A board on
  27 Dec 2026. Fixed in `bedrock_crash` (embedded_bedrock ROB-21, 87b2a50), which both firmware locks pin now: tested on
  the host and on an emulated Cortex-M0. To check on a board: a stack overflow, then a panic, whose call chain is its own.
- 🧪 **FW-125 On link `w2.0`** (WireWeaver 0.20.1, ww_stdlib 0.22.0; every `Cargo.lock`): a link message says which side
  sent it. Firmware, `pw`, Python, `ww` and the browser app connect only to the same link generation, so all move
  together. `ww` 0.13.0 or later has it. A firmware up to 0.40.0 needs the boot button and `pw fw first-flash` (CLI-66).
  The firmware's own code stays as it is, the CAN bridge, the hub and the network link (`src/net/transport.rs`)
  included. Release images of 501.75 KiB flash and 144 KiB RAM; not run on a board:

  | Image | FLASH, before | RAM, before |
  |---|---|---|
  | `standard` | 491.05 KiB (97.9 %), 491.76 | 118.24 KiB, 118.24 |
  | `lab` | 459.42 KiB (91.6 %), 460.20 | 121.67 KiB, 121.65 |
  | bench B153A with the boot page (FW-120) | 384.64 KiB (76.7 %), 385.27 | 96.20 KiB, 96.18 |

  On WireWeaver 0.21.0 and ww_stdlib 0.23.0, with the board in the USB text (API-19): `standard` 492.28 KiB flash and
  118.27 KiB RAM, `lab` 458.36 and 121.67 KiB. `portwright_api` leaves its own definitions out of the API bundle.
  On WireWeaver 0.24.0 and ww_stdlib 0.26.0: `standard` 492.62 and 118.28 KiB, `lab` 458.95 and 121.68 KiB. An observed
  value that a busy link refuses goes with the next update; `ClientOut` and `NetRx` pass on the longest message of the
  link and the bytes received so far.
  On WireWeaver 0.25.0 and ww_stdlib 0.27.0: `standard` 493.83 and 118.28 KiB (493.72 and 118.28 before, both with the
  holds of API-88), `lab` 486.78 and 123.59 KiB (493.70 and 123.59 before): the table of holds takes less flash.
  Without the API over UDP and the holds, both dropped on 27 Dec 2026: `standard` 479.56 and 110.85 KiB, `lab` 459.22 and
  121.68 KiB.
  On WireWeaver 0.26.0 and ww_stdlib 0.28.0: `standard` 463.79 and 111.05 KiB (481.13 and 111.02 before), `lab` 443.91 and
  121.82 KiB (460.97 and 121.80 before). A served list links no decoder of its elements, a batch is not counted before it
  is written, and the meter's sample cells take no flash. `holds = false` saved nothing any more, as no level has a hold.
  On WireWeaver 0.27.0, ww_stdlib 0.29.0, exact_units 0.3.1 and canzone 0.6.0: `standard` 462.97 and 111.05 KiB (463.71 and
  111.05 before), `lab` 445.65 and 121.86 KiB (444.04 and 121.85 before). In `lab` the compiler inlines the CAN dispatcher
  into `process_root`, 1.5 KiB. The snapshot of API 0.13.3 is saved again, as exact_units names its units by path now.
  With the old one the images carried all definitions of the API, 5.2 KiB.
  With cnt 0.5.6: `standard` 462.45 KiB, `lab` 444.66 KiB, the same RAM. A counter out of bounds is ignored in place of a
  panic, and a missing `cnt.x` is a link error.
  On WireWeaver 0.30.0 and ww_stdlib 0.32.0, API snapshot 0.13.3 saved again. With the observed CAN state (API-31):
  `standard` 450.66 and 110.94 KiB (450.54 and 110.94 before), `lab` 434.07 and 122.12 KiB (430.71 and 121.71 before).
- 🧪 **FW-124 `clock.now` has 32 bits, and the host counts its turns**: decided on 24 Dec 2026, 32-bit times are enough.
  `to_second` (`fw/portwright/src/ww/clock.rs`) and every event time are `U32` us, which start over every 71.6 min. The
  host follows them during a connection (`portwright-core/src/device_time.rs`), so its times never jump back in `pw gpio
  watch`, `pw input watch`, `pw pd log` and `pw trace`. Only the turns before a connection stay unknown: on a board that
  ran longer, all times are too low by the same whole number of turns, and their differences are right. Tested on the
  mock with a clock that wrapped three times before the watch, and during it; not run on a rev B board.
- 🧪 **FW-123 Two firmwares, `standard` and `lab`** (cargo features of the same names, `fw/portwright/Cargo.toml`): standard
  has the USB network (API-21) and is on every shipped board, lab has CAN (FW-36) in its room, later the logic analyzer
  (FW-37). `build.rs` writes a variant record behind the version record (`portwright_boot::image::variant_record`,
  `0x08000860`), in the ELF only; the boot page and the image header are as before. A build with neither feature has no
  record. `net` and `can` together compile, for clippy, and the linker script refuses them. Both have the same settings;
  a slot that one firmware does not know outlives its writes (`portwright_board/tests/it/variant_settings.rs`). Release
  images: standard 491.8 of 501.75 KiB of flash and 118.2 KiB of RAM, lab 460.2 and 121.7. Not run on
  a rev B board, to check: `pw fw update --variant lab` and back, `pw info` after each, the settings and the label
  unchanged, `pw can status` on lab, the start page on standard.
- 💡 **FW-37 Logic analyzer on the header**: timer-paced DMA sampling of H0..H3 into a RAM buffer with a trigger and
  pre-trigger, streamed to the host; a few MS/s buffered, less continuous (USB FS). Lab `logic-analyzer`.
- 🐛 **FW-40 Small-message throughput down with event-driven observe** (WireWeaver SRV-25, branch server-size):
  `ww usb-loopback` 64 B host -> device 361-366 kB/s before SRV-25 and on 0.20.6, 301-303 kB/s with it (-17%); 1 KB
  host -> device 628-642 -> 618 kB/s; round trips and device -> host unchanged (B153A, 19 Oct 2026, same host and
  `ww`). Mostly fixed in WireWeaver: the generated `ObserveState::next_wake` returns at once while nothing is
  observed (336-339 kB/s), and `ObserveTable::is_active` is a flag instead of a walk over the slots: 343 kB/s at
  64 B, 621-628 kB/s at 1 KB (in the 0.20.6 range). Still ~5% short at 64 B: what is left is the event-driven loop
  itself (`select4` with `wait_until` and `OBSERVE.wait()`, a timer and two waker registrations per wake, critical
  sections on the M0); not looked into further.
- ✅ **FW-41 Hub bring-up loop after a probe-rs download and reset**: after `probe-rs download` + `probe-rs reset`
  (J-Link, B153A, 19-20 Oct 2026) the hub was reset every 0.6 s and Portwright never enumerated; `cnt run` came up
  at once. Two causes. (1) Not the firmware: probe-rs 0.32's STM32 ARMv6 `debug_device_unlock` sets DBGEN with a
  read-modify-write of RCC_APBENR1 over SWD while the core already runs, and puts back the value it read: when the
  firmware enables USB and SPI2 in between, both clocks go off again (APBENR1 `0x18410504` instead of
  `0x18416504`, USB registers all zero, no D+ pull-up). Hit about one boot in three after a probe-rs reset;
  `cnt run` halts the core first, a power-up without a debugger never runs it. Upstream notes in our internal
  design notes. (2) Ours: FW-18's I2C probe counted the hub's NAK
  as a loss, and a hub with nothing on port 1 NAKs once the host talks to it, so it reset the hub forever. Now the
  probe reads VID/PID and only all-zero counts (FW-18); a boot hit by (1) stays off USB until the next reset
  instead of looping.
- 🚧 **FW-42 UART receive path and compression**: `uart[0]` and `uart[1]` have equal buffers and share the receive slots
  and one LZ4 encoder, so no port is better than the other. Built and tested on the host, not run on a board.

  | Part | Size | For |
  |---|---|---|
  | Receive slots, 512 B each with a head | 16, 8320 B | both ports, `portwright_board::rx_pool`, `src/rx_pool.rs` |
  | DMA ring | 3 of 3072 B | each receiver: the header's, the plug's two (`RX_RING`, `src/uart.rs`) |
  | Transmit pipe, the credit of `tx` | 2 of 2048 B | each port (`TX_BUF`) |
  | LZ4 encoder with its stream | 6296 B | the stream that has it (`src/ww/uart.rs`, `RxState`) |
  | Sum | 27928 B, before 37832 | without the heads of the pipes and the pool's own state |

  - Slots: a port whose `rx` or `monitor` a host has open alone may fill all 16. While both ports are open each may hold
    8. A port that opens while the other holds more gets its half as the other's slots drain. Nothing received is thrown
    away for it. A closed port takes none: the header receives from boot on, its bytes are only counted. The server
    sends the ports in turn, at most 2 chunks a pass. `capabilities.rx_buffer` answers 8192, and 4096 while the other
    port is open. The mock uses the same rule (`portwright_mock/src/uart_rx.rs`).
  - Each slot carries the bytes lost before it, so losses reach the host at the right position. More bytes of the same
    kind go into the newest waiting slot, so a slow host finds full slots.
  - Encoder (WireWeaver API-55, `ww_stream::codec::Compressed` around `ww_lz4::Encoder<1024, 4096>`): `uart[0].rx`,
    `uart[0].monitor` or `uart[1].rx`, whichever a host that offers LZ4 opens or resumes first, until it closes. The
    others send plain chunks and stay plain until their next open. No API change: each open and resume names its codec.
  - A receiver reads 64 B, then the rest of the ring into the slot, and waits 1 ms (`RX_GATHER`) once the ring is empty,
    else a busy line gave 1-byte events. The monitor does not wait, to keep the order of its two lines.

  Ring, calculated: how long the executor may keep a receiver waiting before the ring overflows.

  | Line | 2048 B, full / busy line / burst start | 3072 B, full / busy line / burst start |
  |---|---|---|
  | 921 600 Bd | 22.2 / 21.2 / 11.1 ms | 33.3 / 32.3 / 16.7 ms |
  | 3 MBd | 6.7 / 5.7 / 3.4 ms | 10.1 / 9.1 / 5.0 ms |
  | 5.8 MBd | 3.5 / 2.5 / 1.8 ms | 5.3 / 4.3 / 2.6 ms |

  The stalls it must cover: an LZ4 block 1.4 ms, a settings write 3.5 ms, the longest server turn at most 4 ms (from the
  FW-57 loopback). A page erase takes 25 ms, 40 ms at most. So, the same on both ports:
  - Up to 3 MBd nothing is lost in ordinary work and settings writes.
  - At 5.8 MBd the start of a burst during a stall over 2.6 ms can lose bytes.
  - A page erase loses bytes from 3 MBd on, at 921 600 Bd only at a burst start or when it takes over 32 ms. No ring
    within the 28 KiB for all UART buffers covers an erase at 3 MBd.
  - Bytes lost in the ring are not counted into the stream, only in `uart_rx_errors` and `sbu_uart_rx_errors`.

  Host pause covered by the slots, calculated: 83 ms at 921 600 Bd, 25 ms at 3 MBd and 13 ms at 5.8 MBd for a port alone,
  39, 11.8 and 6.2 ms with both open. A port without the encoder needs USB as fast as the line: at 5.8 MBd it lost
  bytes all the time (505 of 581.8 kB/s got through, below).

  Check on rev B:
  - `uart_rx_bench` at 921 600, 3 M and 5.8 MBd on both ports, alone and at once: losses in the stream, `uart_rx_errors`.
  - The same during `pw settings` writes, one with a page erase.
  - A host that pauses: losses begin after the times above, for one port and for both.
  - The second port opens while the first is full: both go on, the first one's losses are counted.
  - The first port with LZ4, the second plain; close the first, open the second again: it gets LZ4.

  The encoder's size: h10 with a 4 KiB buffer and 2 KiB kept (h12, 12 KiB and 4 KiB until API-21 needed 14 KiB of RAM:
  the `replay/` captures shrink 2.77 / 4.00 / 3.93 times instead of 2.89 / 4.14 / 4.76, a 5.8 Mbaud line needs 1.2). It
  is set up in place and runs from RAM through ww_lz4's `ram`.
  The runs below are of the header UART from before both changes, with an 8 KiB ring and 32 slots.
  Bench source: `debug.uart_replay` (feature `uart-replay`, 96 KiB of captures in
  `replay/`) loops a boot log, `ls --color` or `top` out of IO7 by DMA; `portwright-core` example `uart_rx_bench`
  checks every byte against the capture and reports kB/s, USB kB/s, ratio, CPU (FW-43) and losses. Tested 21 Oct
  2026 on B153A (jumper IO7-IO8), 5 s per run, every byte delivered correct: at 5.818 Mbaud (581.8 kB/s) raw
  505 kB/s (the rest lost, counted), LZ4 boot 482 kB/s at 2.8x, ls 551 kB/s at 3.9x, top 568 kB/s at 4.3x with
  none lost; 2 Mbaud all delivered, CPU 69 % raw / 68-74 % LZ4 (receive path alone 23 %). Needs two fixes not in
  this repo yet: WireWeaver's `RefVec<u8>` slice write (wire_weaver branch s/20oct2026-uart-rx-lz4, `perf(shrink_wrap)`)
  and embassy's DMA ring copy without a division per byte (our design notes on the upstream embassy DMA
  ringbuffer copy, not merged upstream): with upstream embassy the receive path alone takes the whole CPU at
  5.8 Mbaud and 16 kB/s get through. Open: point `[patch.crates-io]` embassy-stm32 at a fork with the fix until
  upstream has it (the person's call); bytes lost in the DMA ring itself (`uart_rx_errors`, a ring overrun) are
  not counted into the stream (none seen with that ring). Design notes: our internal UART compression
  notes.
- ✅ **FW-43 CPU idle counter**: the thread-mode executor runs by hand (`src/cpu.rs`, `main` is a `cortex_m_rt::entry`
  spawning the `boot` task) and counts the time in WFE with interrupts masked (SEVONPEND wakes it) in the counter
  `idle_us`; `executor_polls` counts the wake-ups. CPU load over a span = 1 - Δ`idle_us` / span, from
  `device.counters` read twice (`uart_rx_bench` does it). Interrupt handlers count as busy. Tested 20-21 Oct 2026
  on B153A: ~95 % idle at rest, ~2 500 polls/s under UART load.
- 🧪 **FW-44 Status LEDs on shared time**: the LED task (`src/led.rs`) aligns breath / blink to
  `crate::sync::SYNC`'s shared time (`bedrock_led::Indication::run_with`, DEV-14) while a host has steered it
  through `clock` (API-57); free-running otherwise, as before. `crate::sync::SYNC` is a `bedrock_sync::Sync`
  (DEV-13), the shared clock itself, disciplined by `clock.steer` (`src/ww/clock.rs`, `ClockState`). Part of
  the LED-clock-sync design: Portwright, rePort and B135 breathing in phase on one host.
  No sync line and no oscillator backend here (HSI16 trim too coarse, decided 21 Oct 2026). Flashed and run on
  B153A (a dev PC, J-Link, 21 Oct 2026): boots clean, 227 s with no panic once another session's concurrent
  probe-rs/gdb use of the same board (PC13/RTC_CR pokes, a bootloader test) stopped. `ww sync` end to end
  (host-synced `Locked`, the residual, LEDs in phase with rePort) not yet exercised: that same interference left
  the hub's USB enumeration wedged on the host side (`dmesg`: "unable to enumerate" on hub port 1 since 17:51),
  so `portwright_api` never answered over USB during this session; needs a replug or a host-side USB port reset on
  that PC to retest, nothing pointing at this firmware's own code (no panic in 227 s of clean running, and the
  same reset/enumeration failures the board showed before the two LED/clock pieces landed on it today).
- ✅ **FW-45 Boot loop into the ROM bootloader**: after 3 boots in a row without a healthy mark the fourth goes to
  the ROM DFU on its own (as B135 BOOT-5), so a firmware that crashes early can still be updated over USB. Every
  boot counts in the FW-12 boot word (`portwright_board::boot::BootWord`, its doc has the bit layout; host tests);
  healthy is USB configured or 10 s up (`HEALTHY_AFTER_S`), so a dongle that only charges never trips it
  (`boot::healthy_task`). Since FW-104 the boot page counts and goes to the ROM, without the hub: on rev B it starts
  in its strap mode by itself (notes_b153b.md N8). The next firmware
  logs it and reports `device.dfu.node` `last_result` `Recovery` until a requested update or a power cycle. Not
  caught: a crash after USB is configured or after 10 s. Test image: feature
  `crash-loop-test`. Tested on B153A (a dev PC, 21 Oct 2026), all over USB, no probe: the test image written
  with `ww dfu stm32 flash` -> 0483:df11 behind the hub (same serial) about 1 s after the ROM's jump, stays there ->
  the good image back with `ww dfu stm32 flash --follow`, `ww dfu status` last update `Recovery` -> `just update`
  clears it to `Nothing`; 5 `reboot --into app` in a row stay in the firmware. Not tested: the rescue after a power
  cycle (hub not yet held, the rescue's own bring-up), the 10 s mark without a USB host. ^v1.0
- ✅ **FW-46 Hub kept across MCU resets**: the hub stays attached and configured through a firmware update, crash or
  reset (the RESET_N pull-up), so a DUT's USB link on a downstream port
  survives them; only the MCU's own device on port 1 re-enumerates. At boot, after anything but a power-on or
  brown-out reset and with the reset line still high, the
  firmware reads back every register block it writes plus the attach bit (`portwright_board::hub::check`, host tests)
  and keeps the hub when all match; another firmware's config or a lost one gets the reset pulse and the config as
  after a power cycle. All-zero IDs are asked again for 1 s (HUB-5). A hub that does not answer at all is one the
  host suspended (Linux suspends a hub at once when no device below it is active, the MCU's own one gone with the
  reset; seen after a probe flash): kept, and `watchdog_task` reads it back once the MCU's USB has woken it, resets
  it if it is not this config or still silent after 5 s. Counters `hub_kept`, `hub_kept_reconfigured`. Code:
  `fw/portwright/src/hub.rs` (`Hub::keep`, `bring_up`), the rescue boot (FW-45) goes through the same `bring_up`.
  Tested on B153A (a dev PC, 21 Oct 2026): the hub stayed the same host device (no disconnect in `journalctl -k`)
  through a probe flash (hub suspended, verified 1 s after boot), 3 `ww dfu reboot --into app` and a ROM update
  (`just update`, kept in 7 ms); a firmware with another hub config (power-on time 100 -> 50 ms) written by ROM update
  found `Differs { register: 0x10 }` and reconfigured, so did the way back. FW-18 still recovers (RTC_CR POL pulsed
  through the J-Link, 3 times). With a DUT on the plug (B129A, self-powered, embassy `usb_serial` echo flashed
  over Portwright's own SWD-host): 5 `ww dfu reboot --into app` in a row, its tty open and echoing every 100 ms the
  whole time, 446 of 446 echoes back, the DUT the same host device throughout. Seen once: in the first run, right
  after B129A had been flashed and enumerated, it dropped and re-enumerated 1 s after the first reboot; not again.
  A ROM update keeps the hub but not the DUT's link: on rev A the ROM drives the plug data switch off (FW-50). A bus-powered
  DUT loses power at every MCU reset (FW-49).
- 🐛 **FW-48 Panic in `DefaultHandler` during probe-rs attaches**: once in 5 RTC_CR pokes over the J-Link (each a
  separate `probe-rs write`, the core stalled long enough for ADC DMA overruns), 130 ms after a FW-18 recovery an
  unhandled interrupt ran `DefaultHandler`, whose `cnt!` / `error!` panicked in defmt (`default_panic`, nested
  logging), and the firmware reset (B153A, 21 Oct 2026, FW-46 build). Which IRQ is unknown: the backup counter
  `unhandled_exceptions_total` never got written. Not seen without a debugger. To do: log the IRQ number without
  defmt in the handler (a backup register), find the unbound interrupt.
- 📋 **FW-49 Plug VBUS kept across MCU resets**: PWR_EN (PA6, U601) has the R601 pull-down, so plug VBUS goes off at
  every MCU reset and stays off through the ~43 s ROM update; `plug_vbus_at_boot` only turns it on again once the
  ADC reads. A bus-powered DUT on the plug therefore loses its link even though the hub keeps it (FW-46). Needs a
  hold that survives the reset (no backup-domain output on PA6; rev B schematic) and a decision on safety: VBUS left
  on into a ROM session nobody supervises (no guard running).
- 🚧 **FW-52 Hub in its default mode (rev B)**: rev B lets the hub boot by itself (`hw/b153_portwright/change/
  change_b153b.md`, "Hub boots by itself"): straight D+/D- lanes, SCL pull-up switched by PA4 with a pull-down, so the
  hub latches CFG_SEL = 00 (default configuration, same as our SMBus config but the port swap) whenever the MCU does
  not drive PA4, and the ROM DFU reaches the host with the firmware dead. Firmware: early in boot (pre-init) hold
  PC13 low, decide default mode or SMBus (PA4 high, then release RESET_N and configure as now); FW-6's port swap off
  on rev B; FW-46 keeps a hub in default mode that answers nothing on I2C instead of resetting it after 5 s (the
  firmware's own USB reaching the configured state is the proof it works); FW-18's I2C probe only in SMBus mode, a
  default-mode hub recovers from a brown-out by itself. The mock models rev B's hub in default mode: attached, `debug.hub_read`
  / `hub_write` answer `Nack` (`hub_in_default_mode_on_rev_b`). The firmware keeps PF0 low while RESET_N
  rises (FW-96) and does not talk to the hub: the hub runs in its strap mode, the watchdog never resets it by itself, `hub_read` / `hub_write` answer
  Unsupported. Open: the hub's SMBus transfers on PC14 / PC15, whose owner is `fw/portwright/src/expander.rs`, and the
  early PC13 hold.

- 🧪 **FW-53 Flash budget: features off by default**: (9 Dec 2026: all five are on by default again at opt-level z, FW-57; FW-78 turns `debug-api` and `api-docs` off again; with 0.28.0 the release is FLASH 375 KiB of 504, RAM 106.5 KiB; the dev build overflows FLASH by ~43 KB, release only has to fit.) built against today's WireWeaver the release image was 500.2 KiB
  of 504 KiB before the PD source (API-30, +68.9 KiB), so five features are cargo features off in the default build,
  chosen as what the PD bench doesn't use (2 Nov 2026, the user's call). Each is a build choice: the code stays, `just
  fw-lint` builds with all features and without the default ones, and an image can still take any of them that fits.
  Savings, measured one after the other on the release build: `debug-api` (API-18) 12.4 KiB, `swd-host` (SWD-host and
  the CMSIS-DAP interface, FW-15/FW-17/FW-21) 14.2 KiB, `header-uart` (`uart[1]` with LZ4, API-14/FW-42) 10.8 KiB and
  31 KiB of RAM (17 KiB since API-21), `api-docs` (doc comments in `ww introspect`) 13.4 KiB, `meter-samples` (`meter.reading` in `Samples`
  mode, API-39) 13.0 KiB. Default release with the PD source: FLASH 501.8 KiB of 504 KiB (99.6 %), RAM 63.7 KiB of 144
  KiB. Measured, not tried: usbpd's `epr` gate (on its main, not released) would save 9.1 KiB more. Open: 2.4 KiB of
  room is too little to work in; the next candidate is the settings store (API-19, about 15-20 KiB by the symbols);
  the dev build overflows by 18 KiB (overflow checks and debug assertions; the baseline release was already near full,
  so dev likely overflowed before the PD source too, not checked).
- 📋 **FW-54 PD 3.0 collision avoidance on the plug**: the PD source keeps one Rp; PD 3.0 wants SinkTxNG (1.5 A Rp)
  while the source starts an AMS and SinkTxOk (3 A Rp) otherwise, so a sink that starts an AMS of its own may collide
  with one of ours. usbpd starts none after the contract, so M1 doesn't need it; renegotiation from the source side
  (API-30) does.
- 🧪 **FW-57 Release build at opt-level z**: the release profile is `opt-level = "z"` (`fw/portwright/Cargo.toml`): FLASH
  322.0 KiB (322.4 KiB against wire_weaver 084f9e9, where opt 3 no longer fits: 64 B over, +2.2 KiB from exact_units'
  `sqrt_f64` now on core's u128 `isqrt`, reached only through `ww_si::ops::compare_slow`'s f64 fallback) against 501.7 KiB at opt 3 (s: 351.2; z with all five FW-53 features on: 368.4, measured 2 Nov 2026 on
  0.20.34). Opt 3 on the USB and LZ4 crates inside a z build changed nothing (fat LTO). USB throughput measured on
  B153A on 3 Nov 2026 with `ww usb-loopback --duration-sec 6`, same code, only the profile changed:
  - 1 KB messages, opt 3 / s / z: round trips 296 / 295 / 253 per s, host -> device 830 / 822 / 662 kB/s, device ->
    host 555 / 555 / 550 kB/s.
  - 64 B messages, opt 3 / s / z: round trips 727 / 723 / 664 per s, host -> device 406 / 409 / 300 kB/s, device ->
    host 541 / 541 / 458 kB/s.
  - So z costs 10-25 % on the loopback (one run each, noisy); s equals opt 3 at +29 KiB over z. Roman chose z (3 Nov
    2026): the full PD stack (FW-58) needs the room, s would leave none. The loopback is the only check done; the header
    UART LZ4 and the meter samples were not measured at either level (no device on the header UART, no meter
    stream command yet). Meter samples measured 9 Dec 2026 on B153A: 1575/s at z, 1587/s at opt 3, same. Loopback 9 Dec 2026 on B153A, default z image: 1 KB 258 round trips/s, 652 / 539 kB/s; 64 B 664/s, 299 / 499 kB/s. At opt 3 (`rev_a`, `header-uart`, `meter-samples`): 289/s, 817 / 559 kB/s and 699/s, 414 / 547 kB/s. z costs 20-28 % host to device, 0-9 % device to host. Open: header UART LZ4 at both levels (needs the IO7/IO8 jumper; opt 3 with `debug-api`, `header-uart`, `uart-replay` is 493,844 B text and fits). FW-53 features are back on.
  Against WireWeaver 512f59e (3 Nov 2026): text+data 314,088 B, −2,796 B against c440491 after SRV-55; see CHANGELOG [Unreleased].
- 🚧 **FW-58 One PD runtime for both UCPDs**: a port-erased PHY so usbpd's engines and the DPMs are compiled once for UCPD1 and UCPD2; the driver splits SOP (to the engine) from SOP' / SOP'' (cable role) and taps every message and event into one two-port log of raw records (decoded on the host, CORE-14); the PD safety rules in `portwright_board` (never request above 20 V, U601 open while both sides may source, offers never above the receptacle's). The API-30 source moves onto it. Done: `portwright_api` 0.10.0 (wire line `w3.0`) has the root `pd_log` stream, each `PdRecord` naming its `PdPort`, the debug SOPs and a received Cable Reset; `plug.pd.messages` is gone. `portwright_board::pd` has the two-port record, the SOP route (`route`) and the rules in `pd::safety` (`check_request`, `u601_may_close`, `check_offer`), host-tested. `pw pd log` labels records `portwright.plug` / `portwright.host`, since `pd_log` has no port field. Firmware: `src/pd/phy.rs` is the UCPD driver of both ports (`PdPort`, the port a value), with its own handler on the shared `USB_UCPD1_2` vector, which it never disables; it receives every SOP* and tells a Cable Reset from a Hard Reset. The API-30 source runs on it: SOP to usbpd, SOP' / SOP'' logged only (no GoodCRC, counter `pd_rx_cable`). `plug.pd.source` is refused while the receptacle cannot carry the offer, and VBUS stays off when it sags (`pd_vbus_refused`). Release FLASH 379.57 to 383.42 KiB, dev 481.59 to 485.25 KiB of 504. Tested 9 Dec 2026 on B153A (m1-omarchy, release build of c8b6e82 flashed by `pw fw update`, nothing on the plug, then back to 0.29.0): boots with API 0.10.0, `power on` / `off` / `cycle` / `cycle --after` / `pulse` and the meter as before, both UCPDs off at rest; `pd source on --current 0.5` stays `unattached` with plug VBUS off, UCPD2 CR 0x480 (default-USB Rp on CC1, CC2 PHY off), `pd log` streams with no records, `pd source off` turns UCPD2 off again. The PD partner part is 🧪: no sink was attached. Open: the ZY12PDN re-test (owner, later); `u601_may_close` wired once a port can be a sink (API-23).
- 🧪 **FW-106 Die temperature from two factory points** (`portwright_board/src/die_temperature.rs`): DS13560 rev 6
  table 5 has TS_CAL2 at 130 °C (`0x1FFF75CA`) beside TS_CAL1 at 30 °C, each ±5 °C. The line between them replaces the
  typical slope and takes the worst case at 70 °C from about ±10 °C to about ±7 °C; a blank TS_CAL2, or one with a slope
  the sensor can't have, keeps the typical slope. Not run on a chip. To check: the boot log line `ADC: ... TS_CAL2 N
  (used: true)`, and `pw adc read temperature` near room temperature after a minute unpowered.
- 🧪 **FW-110 VIO at start**: the setting `vio_at_boot` (API-19, 0 V = off by default, else 1.2 to 3.3 V) brings VIO to
  a level at every start, also after a crash or a watchdog reset. `ServerState::apply_boot_settings` calls `vio::start`
  (`fw/portwright/src/vio.rs`), which waits up to 200 ms for the I/O expander and then runs the sequence of FW-81: a
  fault leaves VIO off with its usual error until the next write. After the reset that a lost expander forces (FW-96)
  VIO stays off with `Refused` (`Cause::ExpanderBus`), so a bus that fails under load cannot reset the board again and
  again. A stored level that the firmware refuses leaves VIO off, `vio_at_boot_refused` counts it.
  On the plug alone (FW-102) the setting applies: VIO adds about 30 mA to about 200 mA of the board. This is an
  estimate, nothing is measured, and a source may offer less. Possible loop, reasoned and not seen: a weak source drops
  under the extra load, the board powers on again and VIO comes up again. The count of failed starts (FW-45) does not
  stop it, since a power cycle clears it, and the expander's forced reset is not involved. The way out: start the board
  from the computer and run `pw settings set vio_at_boot off`.
  `pw settings` (CLI-47), Python `pw.settings.vio_at_boot`, the mock and `pw-bringup` (CORE-28) follow it.
  Not run on a rev B board. Checks:
  - `pw settings set vio_at_boot 1.8V`, then a power cycle: `pw vio status` shows 1.8 V, TP903 within 2 %. The same
    after `pw fw update`, a panic and a watchdog reset. With `off`, TP903 stays below 0.1 V.
  - Scope on TP903 over a start at 1.2 V and at 3.3 V: no overshoot above 3.5 V, VIO low until the expander answered.
  - TP903 shorted to GND at a start: `pw vio status` fails, the board runs on, `pw vio set 1.8` works after the short.
  - SDA to GND while the board runs with VIO on, until the expander's forced reset: VIO is off after it, one reset only.
  - Plug-only start from a phone with 3.3 V saved: `boot_count` up by one, plug VBUS steady, and its current.
  - The same from a supply on the plug whose current limit goes down in steps: at which limit the start loops, and the
    way out above.
- ✅ **FW-59 usbpd fork of our own**: private romixlab/usbpd through `[patch.crates-io]` like embassy, pinned by
  git rev (`fw/portwright/Cargo.toml`), with no regard for upstream (Roman, 3 Nov 2026): its API changes freely, and if
  it drifts too far it becomes our own crate. The fork has the SOP type in the driver trait and a MessageID per SOP,
  VDMs to the DPM in both engines, VDM decoding without `panic!`, a detach error, chunked transmit, an observer of
  every frame and reset, and per-timer overrides. `src/pd/mod.rs` logs through the observer (`LogTap`) and sets the
  Sender Response knob with `Timer::timeout_ms`.

## API (`API`)

- 🧪 **FW-51 Firmware builds against the sibling checkouts, WireWeaver TR-15**: main stopped building (24 Oct 2026):
  `bedrock_crash` came from embedded_bedrock's git (cargo read a templated `bedrock_template/Cargo.toml` there), and
  `bedrock_led` / `bedrock_sync` brought WireWeaver a second time from its git, two `ww_indication` /
  `shrink_wrap` (13 E0308 in `ww/leds.rs`, `ww/clock.rs`). Now `bedrock_crash` is a path dependency on
  `../embedded_bedrock` like the other bedrock crates, and `fw/portwright/Cargo.toml` patches WireWeaver's git source
  to the sibling checkout, as `bedrock_led`'s Cargo.toml asks. Built against wire_weaver 689b697a: TR-15 (random
  setup token echoed in link setup, framer session reset; USB without prefix or checksum) comes in through
  `ww_device` / `wire_weaver_usb_embassy` with no firmware code change, a wire break: this firmware needs a host
  (CLI, `ww`) with TR-15 and the other way round. Dev and release build, not run on a board yet. To check on
  B153A: `ww list` / `portwright info` connect with today's `ww` and CLI, a reconnect (CLI run twice, replug) gets no
  stale reply, `uart[1].rx` and `device.log` stream as before.
- 🧪 **FW-14 Switched VBUS on the header** (J101 pin 10, PD1 `5V_EN`, net to be renamed VBUS_SW): it is the computer's
  VBUS as it is, 5 V or up to 20 V after PD. Off at boot; `header.vbus_sw_mode` `ForceOn { max_voltage }` cuts it
  when the receptacle VBUS goes above the limit (API-11); `Auto` is refused, its current isn't measured (the shunt is
  on the plug path only). Tested 15 Oct 2026 on B153A at 5.2 V (cut on a later rise above a lowered limit, PD1 seen
  high); not with a PD charger above 5.5 V, so 🧪. The receptacle voltage with the state is the meter's (API-12).
  Rev B: VBUS_SW (soft-start switch) and the relay (photo-MOS, 60 V, 550 mA) are on the I/O expander, which resets
  with the MCU; the mock opens the relay and switches VBUS_SW off on a reboot (`reboot_opens_the_relay_and_header_vbus`).
  The firmware switches both through FW-96, which has the board checks. ^revB
- 🧪 **FW-77 Header VBUS_SW off on a PD contract change**: the datasheet promises that the firmware turns VBUS_SW off
  when the receptacle's PD contract changes, so a renegotiation within an `--allow-voltage` limit still cuts it. The
  header's guard trips `VbusChanged` when the receptacle VBUS moves more than 2 V from its level at switch-on, up or
  down (`portwright_board::power::Switch::cut_on_new_level`; fixed PDOs are at least 3 V apart). `VBUS_HDR_EN` follows
  through the expander (FW-96): up to one ADC update (~15 ms) and 0.7 ms of bus time. Not detected: a new contract at
  about the same voltage and a PPS step under 2 V; they need the PD sink on UCPD1 to report the contract. The mock does
  not model it. Not run on a rev B board. Check: `pw header vbus on --allow-voltage 21V` at 9 V, renegotiate to 12 V
  and to 5 V: VBUS_SW is off within 20 ms, `pw power status` shows the reason, and it stays off until the next `on`.
- ✅ **API-1 WireWeaver over USB**: `PortwrightApi` served by `fw/portwright/src/ww/` (USB FS, VID:PID `c0de:cafe`, API
  id in a string descriptor for `ww list`). Fixed endpoint registers: EP1 OUT / EP2 IN WireWeaver (double-buffered),
  EP3 CMSIS-DAP (API-8). Tested 15 Oct 2026 on B153A with `ww list` / `ww introspect`.
- 📋 **API-3 Full API**: ports (power, data), power meter readings and streams, button / switch events, USART bridge,
  GPIO, I2C, device info; designed together with the CLI command tree. ^revB
  Planned 15 Oct 2026: `portwright_api` 0.2.0 with the whole tree declared, then one item per level
  below (API-8..API-21); the design is kept in our internal notes.
- 🧪 **API-4 `plug.orientation` / `sbu.release`** (were `swd_orientation` / `swd_release`, moved in 0.2.0, API-8):
  cable orientation of everything on SBU (rw + observe, `Auto` / `Normal` / `Swapped`; `Auto` acts as `Normal` until
  CC detection) and the Hi-Z disconnect for the bench power-cut test (FW-15). Only the SWD-host uses them so far.
- 🧪 **API-5 `swd.mode`** (was `swd_mode`, moved in 0.2.0): `SwdMode::BitBang` (default) or `SwdMode::Spi` (FW-21);
  takes effect on the next SWD transfer. A mode from a newer host (read as `SwdMode::Unknown`, WireWeaver SW-47) is
  refused with `InvalidArgument`, the current one stays.
- 🧪 **API-7 `device.variant`** (was `board_variant`, moved in 0.2.0): ro property, `BoardVariant::Main` / `Plus` /
  `Unknown` (FW-22); also the variant of `device.board.BOARD`. A variant from a newer firmware reads as
  `BoardVariant::Other(n)` on the host (`future_version = Other`, SW-47).
- ✅ **API-8 API tree 0.2.0**: `portwright_api` 0.2.0 declares the whole v1 tree (design in our internal
  design notes): `device` (contract traits, `variant`, `settings`), `leds`, `meter`, `plug`,
  `header`, `sbu`, `inputs`, `hub`, `swd`, `uart[]`, `i2c[]`, `gpio[]`, `adc`, `debug`. Handlers in one module per
  level (`fw/portwright/src/ww/`); observed properties served by `poll_properties` in the server task; `debug` behind
  the `debug-api` cargo feature (on by default). Implemented: the moved items (API-4, API-5, API-7), `debug.led_set`
  and the `const` items (minimal: no build id, git or build time yet, API-9); every other item answers
  `Unimplemented`; `uart[0..2]`, `i2c[0..2]`, `gpio[0..2].pin[0..4]` are valid indices. Tested 15 Oct 2026 on B153A:
  `ww introspect` shows the tree, the moved items read and write, `plug.orientation` observed end to end with a
  generated client. Plug and header VBUS are modes (`plug.vbus_mode`, `header.vbus_sw_mode`: `ForceOff` /
  `ForceOn` / `Auto` with limits; `device.settings.plug_vbus_at_boot` replaces the `plug-vbus-on` feature once
  implemented, API-11). CMSIS-DAP `probe-rs` read of B129A, powered through `plug.vbus_mode` (`portwright power on`,
  API-11), tested 16 Oct 2026 on B153A + B129A in both cable orientations, 64 KB of flash at 1000 kHz, three reads each,
  all identical: `Normal` on v0.19.0 firmware in 1.59 s, `Swapped` with the cable flipped on v0.20.1 in 1.52-1.56 s;
  the other orientation gives an SWD protocol error each time, as it should. `plug.orientation` was set in RAM
  through the J-Link (the CLI's `swd orientation` is not implemented yet). `ww info` ends with an error from `ww` itself (double disconnect, WireWeaver).

- ✅ **API-9 Device contract**: `device.firmware` (`FirmwareInfo`, build id), `device.last_reset` (`LastReset`:
  cause, crash record, boot count, clear), `device.board`, `device.uid`, `device.label` (`UserInfo`: name 32 B and
  notes 256 B, in flash since API-19), `device.counters` (`ww_counters`: RAM and BKP buffers,
  used words, build id; `watch` is in `omit`, polling `read` covers USB), `leds` as `ww_indication` (mode:
  `OnlyEssential` keeps the power LED; brightness in five steps; `identify` blinks both LEDs, `Busy` while running;
  RAM only). Code: `fw/portwright/src/ww/device.rs`, `ww/leds.rs`, `src/led.rs`, `src/last_reset.rs`. With FW-11,
  FW-13. Tested 15 Oct 2026 on B153A: `ww info`, `ww report` and `ww counters` (WireWeaver `987f09a9`) read
  everything, the ELF found by build id (the log part waits for API-10); label, LED mode, brightness and identify
  from Python, identify seen as a full-brightness blink in the TIM14 / TIM15 compare registers, `Busy` while it
  runs. ^revB
- ✅ **API-10 defmt log over WireWeaver**: `ww_log::LogDefmt` at `device.log` through `ww_defmt_logger` (WireWeaver
  STD-26), RTT kept as a tee (channel `defmt`, probe-rs / `cnt run` unchanged); the log store a `PersistentRamRing`
  of 4 KiB in `.uninit` (DropOldest; the stack has the rest, FW-105), its session started at boot or continued after
  a soft reset, so the log from
  before a host connects and from before a crash arrives when a host resumes it; `device.log.DEFMT` with encoding
  and build id; `debug.log_flood` for the lost-count test (`portwright_api` 0.2.1). Code: `fw/portwright/src/log.rs`,
  server task in `ww/mod.rs`; host test tool `portwright-core/examples/device_log.rs` until CLI-19. Tested 16 Oct 2026
  on B153A: the boot log over USB and RTT at once; `--flood 1000` gives 227 lines and "773 lost", RTT (probe-rs,
  blocking) all 1000; lines logged before a HardFault forced through the J-Link arrive after the reset, with the
  session continued and `last reset: Fault`. A live run arrives before the backfill, the tool prints in arrival
  order. See FW-26. ^revB
  The ring before the store is 2 KiB. A normal boot logs 20 to 25 frames before the server task empties it, about 1 KiB,
  1.2 KiB after a crash (estimated from the source). Check on rev B: `pw` reports no dropped log frame
  over a boot and a crash.
- 🧪 **API-11 Plug and header power**: `plug.vbus_mode` / `header.vbus_sw_mode` (`ForceOff`, `ForceOn { max_voltage }`,
  `Auto` with voltage, current and power limits, plug only) with the state in `plug.vbus` / `header.vbus_sw` (`Off`,
  `On`, `Fault`, `Tripped(..)`), `plug.vbus_cycle(off, release_sbu)` answered when VBUS is back on (deferred),
  `plug.data` (U701), `header.relay`; all observable. The guard runs on every ADC update (~15 ms) against the worst
  voltage and |current| of the update; a guarded mode is refused above `max_voltage`; trips and the AOZ1375 fault
  (FLTB PC14, two updates low) latch until the next mode write, which re-arms. Logic in `portwright_board::power` (host tests),
  pins and tasks in `fw/portwright/src/power.rs`, handlers in `src/ww/plug.rs` / `header.rs`; docs
  `docs/basic/switching_power.md`; the supply each reading is judged with is FW-137. Needs WireWeaver SRV-20 (deferred answers on nested levels). Tested 15 Oct 2026 on B153A +
  B129A (~10 mA load) at 5.2 V: on / off, refused at a lower `max_voltage`, OverCurrent and OverPower trips 8 ms
  after switching on (B129A's inrush peak 42-55 mA), header cut on a later rise above a lowered `max_voltage`,
  cycles of 100 / 250 / 300 / 500 / 2000 ms answered after the off time (host 103..2000 ms, firmware timer to the
  ms), `WrongState` in `ForceOff`, `InvalidArgument` above 60 s, PA5 / PA6 / PA9 / PD1 read high through the
  J-Link. Not tested: data cut seen in `lsusb` (B129A has no USB; needs a USB DUT on the plug), a U601 fault, above
  5.5 V with a PD charger, observe pushes (read back instead: the Python bindings don't observe yet). With FW-8,
  FW-14. ^revB
- 🧪 **API-12 power-meter**: `meter.reading` (V / I / P from one ADC window), `temperature`, `totals` +
  `reset_totals`, `window`, `deadband` (observers marked changed only beyond it), `calibration` (FW-9);
  `adc` as `ww_adc::Adc` with the named channels, raw code and value (`fw/portwright/src/ww/meter.rs`, `ww/adc.rs`,
  integration in `src/adc.rs`). Tested 15 Oct 2026 on B153A (no DUT power: plug VBUS needs API-11): reading 5.217 V / 6 mA
  idle, temperature 33.6 °C, totals grow (1.2 C and 6.2 J in 217 s, matches 5.5 mA at 5.2 V), observe `OnChange`
  quiet on an idle DUT (reading once, totals 1/s), `adc.read` of every channel but `sbu1` / `sbu2`. Under load, 16 Oct 2026 on B153A + B129A
  (`plug.vbus_mode` ForceOn 5.5 V): 5.217 V, 16 mA (idle offset 6 mA, so ~10 mA as B129A is known), 83 mW, `totals`
  grow 16.4 mC/s and 85 mJ per 1 s step, peak 39 mA at switch-on (window-averaged inrush, plug-power saw 42-55 mA),
  observe quiet under the steady load. Not compared with a DMM: the ~6 mA idle offset is what FW-9 calibration
  removes. FLASH 259.5 KiB. `adc.sbu1` / `sbu2` and, on rev B, `vbus_plug` are read since FW-99 (0.12.1). Open: `window` is 0.8 .. 14.3 ms (one sequence up to one half DMA buffer of
  sequences), longer needs averaging across updates. A read of `h0` (PA2 on rev
  A, PB1 on rev B) switches the ADC to the extended set and stays there (meter keeps working, sequence 0.71 -> 0.81
  ms); `h0` answers `InUse` while the GPIO bank holds H0, and the base set leaves the pin alone (rev B's PA2 is
  SBU2_DIR). With FW-3. ^revB
  Samples: feature `meter-samples`, off in the default build since FW-53.
  🧪 Samples (19 Oct 2026, `portwright_api` 0.3.0): `meter.reading` is `ro+observe+batched` (WireWeaver API-39);
  observed in `Samples` mode it sends every ADC sequence (622 µs then, 714 µs since FW-98, 32x oversampled, not averaged over `window`) with
  its own device time, as compressed `Series` batches of 32 rows. The ADC task writes the rows into observe cells
  (a ring of 64 in a static, `MeterSamples` in `ww/meter.rs`), only while a host samples; times are back-dated from
  the DMA half transfer by one sequence each. +3.8 KiB RAM, +44 KiB flash (the `Series` codecs of three quantities
  of any number type; FLASH 397 of 504 KiB). `pw power watch --samples` asks a 16 kB/s budget (the device's
  default 2 kB/s carries about a third). Tested 19 Oct 2026 on B153A + B129A at 5.2 V: 8014 samples in 4.98 s
  (1608/s), none missed, times increasing, the largest step 0.79 ms (back-dating jitter), current 6..26 mA. The
  first run after another one left 18 rows from 88 s before: WireWeaver's `ObserveState::reset` kept the cells'
  rows, fixed upstream (wire_weaver s/19oct2026-uart-config-eq, test `reset_drops_waiting_rows`), not yet rechecked
  on the board. CPU load of the encoding not measured (no cycle counter on the M0+).
- 🧪 **API-13 Button and switch**: observable button (with a press counter) and slide switch, counted event stream.
  With FW-4. ^revB
  `inputs.button`, `inputs.switch` and `inputs.events` from `portwright_board::button::Inputs`, which the mock runs too;
  firmware `src/button.rs`, `ww/inputs.rs`. A press counts as the button goes down; `last_held` is set at the
  release. Unknown inputs answer `Timeout`. Up to 8 edges wait for the link, older ones become the stream's `lost`.
  One client has `events` open at a time.
  `button_action` (`portwright_board::shortcut`, firmware `power::press`, mock `mock/plug_switch.rs`), set live, in
  `device.settings` and at boot, default `Off`. A press acts at the debounced `Pressed` edge, through the code of the
  matching call. `ToggleVbus` brings back only the mode that a press put away; any other write of `plug.vbus_mode` voids
  it, so a computer's `ForceOff` stands. `CycleVbus` is 500 ms off, SBU kept. `Fault` and `Tripped` refuse a press
  (`PowerError::Latched`), a call re-arms them. A press during a cycle is refused. `InputEvent::Acted` says what came of
  it (a cycle: at its end), the counter `button_action_refused` counts refusals. `pw-bringup`: `button-action`.
  Not run on a rev B board. To check there: (1) `pw input status` with the switch in both positions names `A` (off) and
  `B` (on); (2) `pw input watch` prints 20 clicks as 20 `pressed` / `released` pairs and no `switched`, with the switch
  on and off; (3) a press of about 2 s by a stopwatch reads 2.0 s within 0.2 s; (4) the switch moved while the button is
  held prints `switched` after `released`; (5) `pw input status` counts those clicks, and shows 0 after a power cycle.
  The actions, not run on a board either, with a DMM and a load on the plug and `pw input watch` open: (6) `pw power on`,
  `button_action toggle-vbus`: a press takes plug VBUS to 0 V, the next one back to 5 V, both `done`; (7) `pw power off`,
  then a press: VBUS stays 0 V, `not done`; (8) `cycle-vbus`: a scope on VBUS shows one gap of 500 ms from about 40 ms
  after the press, `done` at its end, and a second press inside the gap is refused; (9) `pw power on --trip 100mA` with a
  0.5 A load trips, then a press with either VBUS action leaves VBUS at 0 V; (10) 9 V fed to the plug while it is off:
  `toggle-vbus` does not switch on; (11) `toggle-data` with a USB stick: it leaves and comes back in `lsusb`;
  (12) `plug_vbus_at_boot` on and an action set: the button held through a power-up does nothing in the firmware, and
  held with the boot option set starts the ROM bootloader with VBUS off; (13) `pw-bringup run` passes `button-action`.
- 🧪 **API-14 SBU owner and UART on SBU**: one function at a time on the plug SBU lines, `sbu.release`; `uart[0]` as
  `ww_uart::Uart` with the TX/RX flip from `plug.orientation` and a two-line monitor. With FW-7. ^revB
  Built, not tested on a board. `sbu` (`fw/portwright/src/ww/sbu.rs`): `function` from the pin claim table
  (`portwright_board::sbu::function`, observed on every change), `release` stops `uart[0]` and the SWD host, then
  SBU_OE, PA0 / PA1, the pull-ups and `route_usb` off; `level` reads VSBU_SEL; `pullups` answers `InUse` during an
  SWD session; `route_usb` is Plus only and needs SBU free. `uart[0]` (`ww/uart.rs`): `configure` with
  `Asynchronous`, `HighZ` or `Test`, `prevent_back_feed`, 3.3 V only; `InUse` while another function holds SBU;
  `send_break`, `set_pin_level` (test mode), `tx_pending`, `monitor` on index 0 (`Unsupported` on the header).
  Parked by the guard: `send_break` and `set_pin_level` answer `NoPower`, sent bytes are dropped.
  ✅ Header UART `uart[1]` (0.20.10, USART5 on IO7 TX / IO8 RX, `fw/portwright/src/uart.rs`, `ww/uart.rs`): `tx` credit
  sink, counted `rx`, `capabilities`, and `configure` (8N1 at 921 600 Bd from boot): 4 Bd ..= 8 Mbaud, 7 or 8 data bits,
  none / even / odd parity, 1 or 2 stop bits, `Asynchronous` only, 3.3 V; anything else `Unsupported`. Answers the rate
  the divider gives (embassy-stm32's choice, read back from BRR / PRESC / OVER8 after setting, `uart_rate_mismatches`
  counts a difference): PCLK 64 MHz / k, so above 4 Mbaud only 8, 7.11, 6.4, 5.82, 5.33 Mbaud (OVER8 drops USARTDIV's
  lowest bit, RM0444); 6 Mbaud gives 5.818 Mbaud (-3.0 %, at the edge of what a crystal-clocked DUT tolerates; exact
  6 Mbaud needs a 60 or 48 MHz PCLK). `idle_chars` answers 1 (the IDLE flag), chunks to the host are not cut on idle.
  A new line waits for the TX DMA write in flight; bytes in the RX ring are dropped. Buffers
  and compression: FW-42, the same for both ports.
  Plug side `uart[0]` and `sbu`, 9 Dec 2026 on B153A (fw 0.28.0), no DUT or jumper: `pw sbu status / orientation /
  release` read `off`, 3.3 V, pull-ups off, orientation `auto`; `pw uart configure --port plug` answers 115108 8N1,
  9 8N1 and 115108 7E2, and `sbu status` then reads `uart (wireweaver)` until `sbu release` brings it back to `off`;
  `uart monitor` answers `In use by uart[0]` while configured and listens cleanly (exit 0, no lines) after the release;
  `uart open` with nothing attached exits 0 without output; `uart break` answers `not open in line mode` when no
  port is open. Still to do, needs a DUT, jumper or scope: the TX/RX flip from `plug.orientation` on real lines, RX
  from a device, `send_break` and `set_pin_level` on SBU (parked by the guard without VBUS), `route_usb` (Plus only),
  `pullups`, the back-feed guard with VBUS on, the monitor with traffic.
  `uart[1].set_pin_level`, `send_break`, `tx_pending` still `Unimplemented`. Tested 20 Oct 2026 on B153A (jumper IO7-IO8):
  `pw uart configure` answers 927 536 / 3 047 619 / 5 818 182 / 8 000 000 Bd for 921 600 / 3M / 6M / 8M, 115 108 7E2,
  `Unsupported` (exit 4) for 9M and 9N1; `uart_resume --mode plain --baud` loops 2 MB back exactly, in order, none
  lost, at all three rates: 70 kB/s at 921 600, 111 kB/s at 3M, 114 kB/s at 6M (host -> device limit, API-56); counters
  `uart_rx_errors`, `uart_rate_mismatches`, `uart_config_errors`, `uart_tx_overruns` 0. RX saw back-to-back bursts of up
  to 2 KiB at 5.8 Mbaud. Sustained 580 kB/s on RX: FW-42.
- 📋 **API-56 UART host -> device rate**: the header UART's `tx` carries ~120 kB/s at any baud rate (B153A, 20 Oct 2026,
  2 or 8 KiB credit alike): one `tx` item of at most 256 B (`ww_uart::UART_TX_MAX`) per message, ~470 messages/s over
  USB. Several items per USB transfer (WireWeaver) or bigger items would lift it towards the ~620 kB/s USB carries.
  Enough for typed commands; a fast DUT input path needs it.
- 🚧 **API-15 GPIO banks**: plug (SBU1, SBU2) and header (H0..H3) as `ww_gpio::Bank` with pin
  events.
  With FW-10. ^v1.0 ✅ `gpio[0]`, the plug, is served and tested on B153A (`fw/portwright/src/ww/gpio.rs`, `portwright_board::gpio`, also
  in the mock): modes push-pull, open drain, input, analog; pulls none / up / down; output and input levels, toggle,
  speed; one IO level, 3.3 V. The pins are the plug's own contacts, `plug.orientation` doesn't move them. A pin out
  of analog mode is held (`Holder::PlugSbu`, PB10 / PB11), so an SWD session and the
  bank refuse each other: the bank answers `InUse`, and while it holds SBU every CMSIS-DAP command that moves the
  pins gets its failure answer (`portwright_dap::refusal`). Every change passes the board's pin rules. ✅ `gpio[1]`,
  the header (0.10.2, wire w3.2): H0..H3 are PB1, PB3, PB4, PB5, one IO level
  3.3 V (H1..H3 follow VIO: FW-81). H1 / H2 out of analog mode take both pins
  from `uart[1]` (`Holder::HeaderGpioH1H2`, `HeaderFunction::Gpio`; the firmware stops USART5 first) and give them
  back once both are analog or on `header.release_io`; H0 and H3 are held alone (`HeaderGpioH0`, `HeaderGpioH3`).
  Header bank tested 12 Dec 2026 on B153A (firmware 0.36.1, nothing on J101): H0..H3 drive high and low and read
  it back, pull up and pull down read high and low; `gpio write h1` takes H1 and H2 from the header UART (H2 shows
  `off`), and once both are `off` the UART has them again (`uart configure --port header` answers before and after).
  Not run: a jumper loopback between header pins, `adc read h0` (in the default build since FW-99),
  `header.release_io`. `adc` reads `sbu1` / `sbu2` only while neither bank pin is held (FW-99).
  IO7 and PB1 never drive together (NT201).
  🧪 Pin events (`gpio[].pin[].event`; `portwright_board::pin_events` has the rules, `fw/portwright/src/pin_events.rs`
  the registers):
  - EXTI lines on port B: SBU1 8, SBU2 9, H0 1, H1 3, H2 4, H3 5. No other function of rev B uses a GPIO line: the
    button (PA7) is read by the ADC, UART, I2C and USB wake-ups have direct lines from 19 up. A line that is open
    already, or on another port, answers `InUse`.
  - Every mode but analog gives events, so an output reports its own edges. Analog mode, `header.release_io`, another
    function on the pin, a lost SBU path, or the client's link going down ends the stream and closes the line.
  - The time is read in the interrupt after its pending bit: never before the edge, late by higher priorities and
    critical sections (not measured). EXTI keeps one bit per direction, so a pulse pair during the handler looks like
    one edge. The dropped count is therefore a lower bound, "at least".
  - Limit per pin: 32 edges wait, 64 interrupts per 10 ms at priority P3. Past either the line closes until the queue
    is empty and the 10 ms are over. The over-current cut is hardware, and its interrupt preempts these.
  - Host: `Dongle::watch_pins` (`portwright-core/src/pin_watch.rs`), `pw gpio watch` (CLI-5), Python `pin.events()`, sync and
    asyncio. The mock keeps the same limits (`portwright_mock/src/pin_events.rs`).
  - Device time on the host: edges carry 32-bit us, which start over every 71.6 min. `DeviceClock`
    (`portwright-core/src/device_time.rs`) reads `clock.now` once at the start of a watch, follows it with the host's
    clock and gives each edge the nearest full time. A pin may be quiet for any time; an edge must be taken within
    35 min. All pins of a watch share it, so their order holds across a wrap. `inputs.events` uses it too. The
    wraps before the watch are not known (FW-124): on a board that ran longer, all times are too low by the same amount.
  - Losses right before the end of a stream are not reported: no later event carries them.
  - Not run on a rev B board. To check there: (1) jumper H0 to H3, `pw gpio watch h3` and toggle H0: one edge per
    toggle; (2) a 1 kHz square wave on H1 for 10 s: 20,000 edges plus losses, times 500 us apart; (3) 1 MHz on all six
    pins: USB answers, `pw power on --limit` still cuts a short, no watchdog reset, `cnt read` shows `pin_event_limited`;
    (4) `pw gpio mode h3 off` and `header.release_io` during a watch end it; (5) `sbu1` and `sbu2` on a B129A.
  Plug bank tested on B153A with a B129A on the plug: SBU1
  and SBU2 drive and read back, `cnt read` and `probe-rs info` refused while the bank holds SBU2, SWD works again
  after `gpio mode sbu2 off`. Again 12 Dec 2026 with a NUCLEO-G0B1RE on the plug (its USART1 TX on SBU1): SBU1 as
  an input with pull-down reads the NUCLEO's idle TX high, and low with plug VBUS off; SBU2 drives and pulls;
  `i2c scan` answers `In use by gpio on SBU1 / SBU2` while the bank holds SBU.
- 🧪 **API-16 I2C buses**: plug SBU (I2C1) and header (I2C3) as `ww_i2c::I2c`. With FW-10. ^v1.0
  B153A rev A, 9 Dec 2026, nothing on either bus: plug scan empty, plug read not acknowledged (exit 4), header scan
  `bus stuck: SDA low` without pull-ups (exit 4), no panic. Once, the first plug read after a flash and a header scan
  timed out in `I2c::i2c_configure` (exit 5); not seen again in 6 tries. Not tested with a target. `fw/portwright/src/i2c.rs` (a bus task per bus) and `ww/i2c.rs`; the rules and the
  error mapping are `portwright_board::i2c` (unit-tested), the mock behaves the same. `i2c[0]`: I2C1 on PB8 / PB9
  (PB6 / PB7 swapped), through the SBU owner (`Holder::SbuI2c`, `sbu.function` = I2c), shifter on, pull-ups are
  `sbu.pullups`. `i2c[1]`: I2C3 on PB3 SCL / PB4 SDA, taken from `uart[1]` on configure and given back on `Disabled` /
  `header.release_io` (API-70 header-pin-owner). API 0.10.1 (wire w3.1). Embassy limits: a NACK does not say the
  byte (`Nack{op, at: None}`), neighbouring writes or reads are refused (`Unsupported`), no zero-length write (scan
  reads one byte). Check on B153A: scan and a register read on the header and the SBU (a sensor on each), NACK on a
  wrong address, a timeout with SCL held low, `uart[1]` works again after `i2c[1]` is disabled, `sbu release` ends `i2c[0]`.
- 🧪 **API-70 header-pin-owner**: `header.io_function` (`Uart` or `I2c`, observable) and `header.release_io`
  (`#[effect(actuate)]`): who has H1 / H2. `uart[1]` has them at boot; `i2c[1]` or the GPIO
  bank (`Gpio`, 0.10.2) takes them and gives them back
  (`portwright_board::header`, unit-tested; `uart.rs` supervisor stops and restarts USART5, `cnt!` on a refused or odd
  handover). Built, not tested on a board. ^v1.0
- 🧪 **API-17 Hub and SWD state**: observable hub state and recoveries, `hub.recover`, observable SWD session
  (`swd.session` with the clock and the orientation in use since FW-70); FW-18's spurious recoveries after a cold boot
  fixed. ^revB Done: `hub.state` (phase Reset / Configuring / Attached / Lost, recoveries since boot, last cause) is
  stepped by `fw/portwright/src/hub.rs` through `portwright_board::hub::HubLife` (unit-tested) and observable;
  `hub.recover` answers first, the watchdog resets the hub 100 ms later without a read-back; a 3 s grace after boot
  before the first I2C probe (`BOOT_GRACE`); `Hub` in core and the mock (CORE-17). No API change, `portwright_api`
  stays 0.8.1. Check on B153A: `pw hub status` reads `attached`, 0 recoveries; `cnt read` `hub_*` stays 0 over 5 cold
  boots; a J-Link forced hub reset (RTC_CR, as FW-18) shows `lost`, then `attached` with recoveries +1 and cause
  `i2c-probe` or `device-dropped`; `pw hub recover` answers, the dongle is back on USB within ~3 s, recoveries +1,
  cause `requested`; `pw swd` session: `ww` reads `swd.session` `Connected` with the clock and orientation while a
  probe-rs session runs, `Idle` after.
  Tested 9 Dec 2026 on B153A (fw 0.28.0): `pw hub status` reads `attached`, 0 recoveries, cause none; `pw hub recover`
  answers, the dongle is back within a few seconds with recoveries 1, cause `requested`. Not run (needs the J-Link
  RTC_CR write, a DUT for `swd.session`, or a power cycle of the dongle): the 5 cold boots with `hub_*` counters at 0,
  the forced reset showing `lost`, the `swd.session` check.
- 🧪 **API-18 Bring-up API**: MCU pins by port and number (refused list, no memory write), boot-time pin snapshot,
  Feature `debug-api`, off in the default build since FW-78 (on from 9 Dec 2026 until then).
  hub SMBus registers, UCPD1/2 state and role, raw LEDs, peripheral register reads. ^revB
  Done: rules in `portwright_board::pins` (refused list, the pin claim table `Claims` with its holders: LEDs, meter,
  button, header UART from boot, an SWD session, a UCPD role; the electrical rule: tied SBU pins never both drive;
  reg_read's peripheral blocks) and `portwright_board::ucpd` (roles, UCPD1 stays Rd), unit-tested; firmware
  `fw/portwright/src/pins.rs` (boot capture first thing in `main`), `ucpd.rs`, `hub.rs` (SMBus block read / write
  through the watchdog task, STATUS/COMMAND refused), `ww/debug.rs`, behind `debug-api` (D2); the mock in
  `portwright-core` runs the same rules. Check on a rev B board: every allowed pin set and read back,
  `pw debug pins --boot --diff` clean, `pw debug ucpd` reads both ports and `pw debug ucpd 2 --role rd` / `off`, an SWD
  session takes its pins back (`InUse` while connected), `pw debug reg 0x50000000 10` matches `pw debug pins`.

- 🧪 **API-19 Persistent settings**: `device.settings` and `device.label` kept in flash by WireWeaver's `ww_settings`
  store (STD-32: a sparse record of the fields not at their default, power-cut safe, readable by older and newer
  firmware) in the last 4 pages of bank 2 (`SETTINGS` in `memory.x`, 8 KiB, was the template's 2 KiB CONFIG page),
  read through `ww_ecc_flash` (SRV-19: a word cut by a power loss reads as zeros, not an NMI on every boot). Fields:
  label name and notes, `plug_vbus_at_boot` (applied through the guard once the ADC has a reading, refused above its
  `max_voltage`: VBUS stays off, `plug_vbus_at_boot_refused` counted), `meter_window` / `meter_deadband` (applied
  live and at boot), `vio_at_boot` (FW-110), `button_action` (live and at boot, API-13) and `uart_plug` (stored
  only: `uart[0]` waits for API-14); `reset` puts every
  field and the label back to the default. Every write answers once the record is in flash (`Fault` code 1 flash,
  2 a newer firmware's record kept until `reset`, 3 record too big); the page erase ahead runs in the server task
  after the answer (~25 ms). Code: `fw/portwright/src/settings.rs`, handlers in `ww/device.rs`. +2.3 KiB RAM, +38 KiB
  flash (half of it the served properties' serdes, linked now that they answer; FLASH 351 of 504 KiB). The label
  at boot also goes into the WireWeaver interface's USB string descriptor (`ww list` LABEL column, a new label
  shows after the next boot). The board goes there too, `b=b153b` (WireWeaver SRV-112; `board::NUMBER` and
  `REVISION`, `start` in `ww/mod.rs`), and `pw device list` shows it; the longest label still fits, tested on the
  host and the mock, not run on a rev B board. The factory key has the meter's calibration (FW-9). CLI: `pw settings` (CLI-47).
  Tested 19 Oct 2026 on B153A + B129A (Python bindings, J-Link on a dev PC): a store left by an earlier bench test
  (label "bench-1") loaded as is; every setting and the label written (3-6 ms per write, the record programmed
  before the answer), out-of-range `meter_window` and a 0 V `plug_vbus_at_boot` refused with `InvalidArgument` and
  their reason; after a reset everything read back, the live deadband came from the setting, and
  `plug_vbus_at_boot` = ForceOn 6 V switched plug VBUS on at boot through the guard (5.225 V, 16 mA). Not tested:
  `reset`, a power cut during a write, the `ww list` label (built after the board test). ^revB

- 🧪 **API-57 `clock`, `ww_timebase::Clock`** (`portwright_api` 0.5.0): `now()` / `info()` from the embassy-time driver
  (TIM4, 1 µs resolution); the whole `host_sync` group served (`steer`, `shared_now`, `set_sources`, `sources`)
  through embedded_bedrock's `bedrock_sync` (DEV-13, FW-44), so a host (`ww sync`) steers Portwright's shared clock
  onto UTC and the status LEDs align to it. No sync line on this board: `configure_sync` always `Unsupported`,
  `set_time_of_day` always `WrongState`, `info().sync_formats` empty. Code: `fw/portwright/src/ww/clock.rs`
  (`ClockState`), `fw/portwright/src/sync.rs` (the static `SYNC`). Tested against the mock and `just test`/`just
  lint`; flashed and run on B153A 21 Oct 2026 (FW-44 has the board test and what blocked `ww sync` there).
- ✅ **API-58 `device.boot` and `device.dfu.node`** (`portwright_api` 0.5.1, `ww_dfu`): `BootControl` with
  `reboot(App / Updater)` (the reply goes out, the reset 50 ms later), `boot_state` always `Confirmed`, `confirm`
  `Ok`, `revert` `Unsupported`; `node` says `Profile::InPlace`, unsealed, `boot_control` only. `Updater` is the
  STM32 ROM bootloader (FW-12). Code: `fw/portwright/src/ww/boot.rs`. `ww dfu reboot` tested on B153A 21 Oct 2026.
- 🧪 **API-64 Wire versions**: `portwright_api` 0.7.0 declares wire version `w1.0` (`[package.metadata.wire_weaver]` in its `Cargo.toml`, WireWeaver EVO-31), passed to the link as `PORTWRIGHT_API_WIRE_VERSION`; every item is in `w1.0`, so the old crate-version `#[since]` markers went. `meter.temperature` is `DieTemperature`, a `Point` at `origins::Celsius` in steps of 0.001 K, because WireWeaver dropped `DegreeCelsius` (STD-106); its number is still thousandths of a degree above 0 °C. The `adc` temperature channel reads kelvins until `AnyQuantity` carries points (WireWeaver STD-74). Link setup is WireWeaver's `Hello` (EVO-23), a wire break: firmware and CLI update together. The snapshots of 0.5.2 and 0.6.0 predate the checker's format and are gone from `portwright_api/api_snapshots/`, `portwright_api_0_7_0.ron` starts the line. Mock, CLI, Python and `just api-check` pass; not run on a board (task P2534#8nov-1102).
- 🧪 **API-65 Unit types in the API**: the fields the evolution checker named and the other raw-unit integers in `portwright_api` take `exact_units` types inside the unreleased 0.7.0 (same wire break as API-64): `MeterCalibration.vbus_in_gain` and `current_gain` (`GainCorrection`, `Fixed<Ratio, Micro, i32>`, were `*_gain_ppm`), `LedMode::Blink { on, off }` and `Breath { period }` (`Millis<u16>`, were `*_ms`). Found by reading the API, not named by the checker: `debug.hub_read`'s `len` and `debug.uart_replay`'s answer are `Bytes<u8>` and `Bytes<u32>`. Numbers are unchanged, firmware, core (`Bringup::hub_read` still takes a `u8`), Python, mock and CLI follow. Left as plain integers: counts without a unit (`ButtonState.presses`, `HubState.recoveries`, `log_flood.count`, `reg_read.words`), indices and register values. The checker's other five hints are WireWeaver's own types and can't change here: `ww_timebase::SteerPoint` `shared_us`, `rate_ppb`, `error_us` and `ww_i2c` `I2cSlaveCapabilities::max_pointer_bytes`, `I2cSlaveAnswers::Registers::pointer_bytes`. Mock tests and `just api-check` pass; not run on a board (task P2534#8nov-1102).
- 🧪 **API-66 WireWeaver layers**: the repo takes WireWeaver's layering (release `layers`, 17 Nov 2026): `portwright_api` depends on `ww_api`, base types come from ww_base, standard APIs from ww_stdlib, shrink_wrap from its own repository. Common errors leave the error enums (WireWeaver STD-16): `PowerError` and `DebugError` keep their own variants, `SbuError` is gone, items failing only with common errors have no error type, handlers return `wire_weaver::Error<'_, E>`. The stdlib traits moved to new wire lines, so `portwright_api` is 0.8.0 on wire `w2.0` with a new snapshot; old CLIs don't connect to the new firmware. `portwright-core` maps `CallError::Common` and a common `wire_weaver_client::Error` to `Error::Device`. Code: `portwright_api/src/lib.rs`, `portwright-core/src/error.rs`, `fw/portwright/src/ww/`. Mock, CLI and Python tests and `just api-check` pass. On B153A (1 Dec 2026, firmware 9cd5f1d): `pw fw version`, `power status`, `pd status`, `pd source on` and `pd log` work, the USB strings read `vhrd.tech` / `Portwright`; the rest of the API not run on a board.
- 🧪 **API-67 USB cycle**: `plug.usb_cycle(off, with_vbus)` cuts plug data (U701) for `off` (0 to 60 s) and connects it again; with `with_vbus` SBU goes Hi-Z and plug VBUS goes off for the same time and comes back to `vbus_mode` before data connects. Deferred: answered when data is back, with the plug VBUS state then (CLI-26). One cycle at a time: `Refused` while it or a `vbus_cycle` runs, `WrongState` with `with_vbus` in `ForceOff`, `OverVoltage` above the limit. A data write during a cycle ends it and stands. `portwright_api` 0.8.2 on wire `w2.1`: older hosts and devices keep connecting, a host refuses `usb_cycle` on a `w2.0` device. Code: `portwright_board::power::usb_cycle_start` (unit tests), `fw/portwright/src/power.rs`, `fw/portwright/src/ww/plug.rs`, the mock in `portwright-core/src/mock/server.rs`. Dev and release build; not run on a board. Check on B153A: data off and on with a USB stick on the plug, VBUS off for `off` with `with_vbus` (scope), the answer after data is back, `Refused` during a `pw power cycle`.
- ✅ **API-68 Effects on every item**: `portwright_api` 0.8.3 declares what each method, writable property and sink does with `#[effect(..)]` (WireWeaver API-58), so a host's policy tells `plug.vbus_mode` from `meter.reading`. Reads by kind (`ro` properties, `meter.reading`, `plug.pd.messages`, `inputs.events`, `hub.state`, `swd.session`) need none. `actuate`: `plug.vbus_mode`, `vbus_cycle`, `usb_cycle`, `data`, `plug.pd.source`, `header.vbus_sw_mode`, `relay`, `sbu.release`, `pullups`, `route_usb`, `swd.mode`; `hub.recover` is `actuate, reset` (the dongle's own USB link drops). `edit`: `plug.orientation`, `meter.window`, `deadband`, `inputs.button_action`. `destructive`: `meter.reset_totals`. `device.settings` is `persist`, its `reset` `persist, destructive`. `debug` is `destructive`, except the register snapshots `pin_get`, `pins`, `boot_pins` and `ucpd` (`read`). The stdlib traits bring their own effects with the ww_stdlib update. Wire-compatible. Code: `portwright_api/src/lib.rs`; `ww api tree portwright_api` shows them. Checked 9 Dec 2026 on B153A (fw 0.28.0, API 0.8.3): `ww info --effects` matches Scopewright's `command-api.md` section 3 item by item (reads omitted by kind: `plug.vbus`, `header.vbus_sw` are `ro`); extra actuates `plug.data`, `plug.pd.source`, `usb_cycle` are in the table's spirit. No mismatch.
- ✅ **API-63 Evolution snapshot test**: `portwright_api` gets WireWeaver's evolution check: a
  dev-dependency on `wire_weaver_evolution` and `portwright_api/tests/evolution.rs` compare the crate with its
  snapshot in `portwright_api/api_snapshots/`, run by `just test` / `just api-check`; `just api-save` saves the
  current version's snapshot. Caught by hand before (STD-98's wire break), now part of `cargo test --workspace`.
  Snapshot of 0.5.2 saved.

- 🧪 **API-20 SBU UART as CDC-ACM**: `uart[0]` also as a serial port of the computer, so a terminal program needs no
  `pw` (cargo feature `acm`, on by default, the first to drop when flash gets tight). Built, never run on a board.
  The USB class is `bedrock_usb`'s `acm`, the owner rule and the texts `portwright_board::acm` (`Door`), the firmware
  part `fw/portwright/src/acm.rs` and `src/ww/acm.rs`, the mock `portwright_mock/src/serial.rs`.
  - One owner at a time: an open port (DTR on) takes the UART while the SBU lines are free, and `sbu.function` says
    `Acm`. `configure`, `set_pin_level` and `send_break` then answer `InUse` with `Cause::UartAcm` (wire w4.6).
    `sbu.release` ends either owner; the port takes the UART again at its next open.
  - Baud rate, framing and break come from the terminal. The back-feed guard is that of the setting `uart_plug`.
  - VIO off, a parked UART, or lines in use: the port stays open and says so in one line; nothing is driven.
  - `uart[0].rx` and `uart[0].monitor` stay readable as copies, with drops counted.
  - Limits: no carrier and no line errors reach the terminal's driver; without DTR the port stays silent; the texts
    are part of the received data. A `pw` older than w4.6 shows the new cause as a generic text.
  - Size against the same code before it: release FLASH 471.5 to 479.4 KiB, RAM 129.5 to 129.6 KiB with 1 KiB less of
    stored log. Stack need and room now: FW-105.

  Not run, check on rev B:
  - Linux: `lsusb -v` shows the function, `/dev/ttyACM*` appears, `pw-bringup` check `serial-port` passes.
  - With the rule of `pw udev generate` installed, `picocom` opens the port without `dialout` or `uucp`, and `udevadm info`
    on the dongle shows `ID_MM_DEVICE_IGNORE=1`. ModemManager running: SBU stays free after plugging in.
  - Windows 11 and macOS list the port without a driver, beside WireWeaver, CMSIS-DAP and the network interface.
  - SBU1 to SBU2 on a breakout, `pw vio set 3.3`, `pw power on`, `picocom -b 115200 /dev/ttyACM0`: typed text comes
    back. Again at 1 MBd, 7E1 and 8N2, and with `pw sbu orientation swapped`.
  - Beside picocom: `pw sbu status` says `uart (acm)`, `pw uart open` fails and names the serial port, `pw uart
    monitor` shows both directions.
  - picocom sends a break (Ctrl+A Ctrl+\): TX low for its length on a scope.
  - VIO off, then on, with the port open: one text, then it works. No level on SBU1 / SBU2 before (scope).
  - `pw sbu release` with the port open: the text, both lines Hi-Z, and closing and opening takes the UART again.
  - 8 MBd into a reader that stops: `pw`, SWD and the network go on. Pull the cable with the port open.
  - Stack high-water mark with the port, a USB and a network client and a PD contract. ^revB
- 🧪 **API-21 USB NCM and embassy-net**: CDC-NCM network interface with a DHCP server, the same API over WebSocket,
  and a http start page that loads the browser UI from our web server (cargo feature `net`, on by default).
  Not run on a rev B board; the same modules ran on B153A in the bench image (FW-120, 23 Dec 2026): interface, address,
  start page and refusals of wrong requests on Linux. API calls over WebSocket beside `ww usb-loopback` took up to
  1.8 s. The fix is in the pinned WireWeaver (SRV-110, SRV-111, FW-125). A test image with the fix on 0.19.1: 154 of
  154 answered, 66 to 114 ms while the device sends, 348 ms at most, and USB alone 1.5 % slower from the device. The device is 10.x.y.1 of a /30 made from
  the UID; DHCP hands out one address, no router and no DNS server. Port 80: the page and `ws://10.x.y.1/ww`. The
  API over UDP port 9000 is dropped (27 Dec 2026), as nothing needs it: standard has 479.82 KiB of flash and 110.85 KiB
  of RAM, 492.82 and 118.28 before; UDP carries only DHCP. Who gets in (Host and Origin) is in
  `portwright_board/src/net/http.rs`, unit-tested; the interface in `fw/portwright/src/net/`; NCM on EP5 and EP7, EP1 and
  EP2 as before. USB and one network client side by side (`src/ww/clients.rs`): the last write wins, every change goes
  to both, a stream belongs to the client that opened it. Sizes and stack: FW-105. Counter RAM buffer 156 words. Book: `docs/advanced/network.md`.
  Known limit, accepted on 27 Dec 2026: a program on the computer that may send raw frames can restart the board, by two
  panics in the TCP of smoltcp 0.13.1 (smoltcp issue 1266, open, also in 0.14.0). There is no patched copy. `just fw-panics`
  fails from 31 Mar 2027 on, or with another smoltcp, so that this is looked at again (FW-133).
  To try an app that is not published, build dev firmware with `PORTWRIGHT_DEV_APP_SITE=http://10.x.y.2:PORT`, the
  computer's own address on this link; that site must allow the page's origin (CORS). A release build refuses it.
  Not run, on a rev B board:
  - Linux: NetworkManager gets 10.x.y.2 without configuration; `ip route` and `resolvectl` are the same before and after.
  - `ww --websocket ws://10.x.y.1/ww info` while `pw info` runs on USB.
  - `http://10.x.y.1` in Chromium and Firefox, also through `ssh -L 8080:10.x.y.1:80`: the page says that the dongle
    answers and that the app could not be loaded. A page of another origin gets 403 for `/ww`.
  - An https page in Chromium opens `ws://10.x.y.1/ww` (local network permission): the redirect to the app rests on it.
  - Windows 10 and 11, macOS: the interface comes up, also with a host that leaves out the zero-length packet.
  - `ww usb-loopback` against the FW-24 numbers, with the network idle and in use; throughput over WebSocket.
  - Stack high-water mark after boot, with both clients and a PD contract.
  - `uart_rx_bench` at 5.818 Mbaud with the smaller LZ4 buffers (FW-42). ^revB

- 📋 **API-22 WebUSB landing page**: WebUSB capability and landing-page URL on the WireWeaver interface (no new
  endpoints), so the https web UI (with WebGPU) reaches the dongle from Chromium. ^revB
- 💡 **API-23 Receptacle side as its own level (`host`)**: the computer / charger side has no level today (only
  `meter.vbus_in`). `host.cc` (who sources, Type-C current from Rp), `host.pd`: PD sink on UCPD1 with
  `source_caps` (PDOs incl. PPS), `request(pdo, voltage, current)`, the current contract, `last_source` (kept for
  FW-28) and a `messages` stream of decoded PD messages. Lab `charger-inspector`, `pd-sniffing`. 📋 planned (2 Nov
  2026): on the FW-58 runtime, caps incl. PPS / AVS / EPR (EPR entered only to read caps, never a
  request above 20 V: the VBUS path is 20 V), PPS keep-alive, extended and status messages; rev A only out of spec
  (the fixed 5K1, hw_b153a.md §0). The exchange of API-24 (`portwright_board::pd::sink`) is the one to use.
- 🚧 **API-24 Plug CC role**: `plug.cc_role` = `Off` / `Sink` (Rd) / `Source { current }` (Rp 0.9 / 1.5 / 3 A) /
  `Auto` (follow the computer side, the default), replacing FW-17's hardcoded drive. Lets a DUT be a source (power
  bank, phone with reverse charging) and is what back-feeding needs: the guard opens the switch while both sides
  source. Lab `who-feeds-whom`. 📋 planned: with `Drp` (toggling in firmware). Rev B hardware for the
  debug-accessory modes (datasheet "Debug accessory"): UCPD2 on A5, a switched 12 kΩ Rp and a switched 4.7 kΩ + 100 Ω
  Rd on B5, B5 on an ADC input, Ra on B5 with JP201 closed. No API item for the role yet.
  - 🧪 **PD sink on the plug** (`portwright_api` 0.13.3, wire w4.7): `plug.pd.caps(wait)` reads a charger's offers while the
    computer stays on the receptacle. Rd on A5, wait 1 to 60 s for VBUS, Source_Capabilities, a request of 5 V at 100 mA,
    Rd off. Answers the Rp current, the highest VBUS, the PD revision, up to 7 raw PDOs and how it ended. `pw pd caps`,
    Python `pw.pd.caps()`, mock scene `charger`, book `docs/advanced/pd_charger.md`, lab `charger-inspector`.
  - **Code**: the exchange `portwright_board/src/pd/sink.rs` and the hold of the plug `pd/session.rs` have no register or
    port in them, so API-23 uses the same ones. `fw/portwright/src/pd/caps.rs` drives UCPD2.
  - **Two PD implementations**: the source runs on usbpd (API-30), the sink on its own exchange. usbpd's sink engine beside the
    source cost 9,652 B of flash, the own exchange 2,648 B, measured on prototypes. The flash is kept for CAN and
    the receptacle side. A host test runs the sink against usbpd's source engine, so two independent codes agree.
  - **Cost**, release image with the trip delay (FW-114): 498,024 B of flash (486.4 of 501.75 KiB), 3,820 B more than before both.
    Without the saving of FW-63 (5,188 B, the answers sent through one copy) it would be 9,008 B more, of which FW-114 has
    about 200 B. RAM 117,612 B, 148 B more. The stack frame of `pd_task`'s poll is 1,012 B, before 860 B.
  - **The switch U601 stays open** from before Rd until the charger's VBUS is gone, also over a reset. Until then plug VBUS
    modes, cycles, pulses, the button, the boot setting and the PD source are refused (`Cause::PdSink`).
  - **The reading is refused** while the plug gives VBUS, while the device already supplies VBUS, in an SWD session, while the PD
    source or `debug.ucpd_role` has UCPD2, and while the board runs from the plug (FW-102).
  - **Above 5.5 V**: Rd off, reported as `OverVoltage`. A panic, a HardFault and a reset take Rd off, unless the board runs
    from the plug.
  - **Missing**: requests above 5 V and PPS with keep-alive (the request is already a value of the exchange). EPR offers need
    the EPR mode entry with its keep-alive and chunked messages; only the charger's EPR flag is reported.
  - **Known limit**: the board draws about 200 mA from the higher of its two VBUS. A charger with a higher VBUS than the
    computer may supply that, against a contract of 100 mA.
  - **Not run on a rev B board.** To check, with a 65 W PD 3 charger with PPS, an AVS charger (PD 3.2), an EPR charger, a PD 2
    charger, a USB-C charger without PD and a USB-A one with an A-to-C adapter:
    - `pw pd caps` shows each charger's label, ten times in a row, and `pw pd log` no Hard Reset.
    - Scope on A5 and plug VBUS: Rd before VBUS, VBUS below 0.8 V within 1 s after Rd is off, U601 open throughout.
    - `TYPEC_VSTATE_CC` as a sink reads 1, 2, 3 for Rp default, 1.5 A, 3 A. This was not checked against RM0444.
    - The current from the charger during a reading, and whether a charger minds about 200 mA.
    - `pw power on` while the charger's VBUS falls is refused, and works afterwards. The plug's Rp is back then (FW-74).
    - A reset during a reading: Rd off, the switch stays open until VBUS is gone.
    - The computer unplugged during a reading: the board goes on from the charger with its Rd, or restarts clean.
- 💡 **API-25 Meter zero and averages with uncertainty**: `meter.zero()` learns the current offset while the plug is
  off (the INA181's offset is worth tens of mA on a 5 mΩ shunt), `meter.average(window)` returns mean / min / max and
  a one-sigma error. One ADC step is ~3 mA: the docs say what the meter can and can't resolve. Lab `standby-current`.
- 💡 **API-26 High-rate meter capture**: current and voltage at up to ~50 kSa/s into a RAM buffer, started by a
  trigger (power on, a current level, now) and read out as a stream (`ww_adc::AdcStream` or own); the regular
  sequence pauses while it runs. Lab `inrush`.
- 💡 **API-27 Cable e-marker**: read the e-marker of the cable on the receptacle with SOP' (needs VCONN from
  Portwright's side or a source that supplies it): current, voltage, speed, length, vendor. Lab `cable-check`. 📋
  planned: first passive, SOP' / SOP'' received on UCPD1 without our GoodCRC while the computer
  discovers the cable (embassy reports a Cable Reset as a Hard Reset: fix in our fork); e-marker emulation on the
  plug once rev B has a switched Ra on B5.
- 💡 **API-28 UART over TCP on NCM**: with API-21, the SBU UART as a raw TCP port (2323, like ser2net), one more
  owner next to WireWeaver and ACM under the same one-owner rule. Lab `network-over-usb`.
- 💡 **API-29 `ext` level for user code**: a level in `PortwrightApi` reserved for firmware forks (`ww_impl!(ext: Ext)`,
  empty in the official firmware), versioned apart from the rest, so a fork adds methods without changing
  `portwright_api`'s version and the official `pw` keeps working. `pw info` shows a firmware with an `ext` as custom.
  Lab `own-api-method`.
- 🚧 **API-30 PD source on the plug**: UCPD2 as a PD source towards the DUT. First subset (`portwright_api` 0.5.2):
  `plug.pd.source` = `Off` / `Source { max_current, sender_response }` offers one fixed PDO, 5 V at
  `max_current` (100 mA to 3 A, rounded down to 10 mA), with the Rp that never offers more (default USB below 1.5 A,
  1.5 A, 3 A); `plug.pd.state` (`Off`, `Unattached`, `Attached`, `Contract` with the request, `NoPd`, `Failed`);
  `plug.pd.messages` (the root `pd_log` since 0.10.0, FW-58), a counted stream of raw records (every message both ways with GoodCRC, the transmit outcome,
  attach, detach, VBUS, hard resets, device time in µs), from a 48-record ring that counts what it drops. usbpd
  3.0.0's source policy engine, on embassy's UCPD driver until FW-58 and on `fw/portwright/src/pd/phy.rs` since (`fw/portwright/src/pd/mod.rs`), the decisions host-tested in
  `portwright_board::pd` (offer checks, Rp, guard limits, Request answer, ring). Rp and PD on CC1 only: the plug's one CC
  contact is A5 (PD0), PD2 is its VCONN contact B5 (hw_b153a.md §5), so CC2's PHY stays off and `cc` reads `Cc1`.
  While it runs it holds the plug CC (`InUse` for an SWD session's CC drive and `debug.ucpd_role`) and plug VBUS
  (`plug.vbus_mode` and `vbus_cycle` refused): VBUS on only after a debounced Rd, in `Auto` mode at vSafe5V's 5.5 V
  and the offer plus 25 %, off at the detach, during a hard reset and for tSrcRecover before the next attach (rev A
  cannot read plug VBUS, so vSafe0V is waited for, FW-35). `sender_response` stretches usbpd's 30 ms timers
  (SenderResponseTimer and tPSHardReset) as a logged, out-of-spec test knob for a slow sink. Host: `portwright pd source
  on|off`, `pd status` and `pd log --follow|--for S [-o FILE] [--restart]`, decoded (CORE-14), the
  sender-response override noted on start (CLI-55); in the mock the phone scene is a PD sink with the Pixel's timings
  below, other scenes have none (CORE-17).
  Tested on B153A (2 Nov 2026, a dev PC, firmware a388fa4) with the ZY12PDN's FUSB302B as the sink, no load on its
  output: Rd reads as `Low` on CC1; a hand-driven sink over rePort 027's I2C (F030 in reset) got a contract at the
  spec's timers, Request 7-9 ms after the GoodCRC of Source_Capabilities, Accept 1.3 ms and PS_RDY 2.5 ms after the
  Request, `pd status` shows it; an invalid object position gets Reject (`pd_requests_rejected`); Rd removed: `Detached`
  and VBUS off, Rd back after 1.5 s: attached and a new contract, USB up throughout, so the `USB_UCPD1_2` re-enable holds; Rd
  without PD: `NoPd` after 51 rounds of Source_Capabilities (153 sends with the retries), VBUS stays on; a hard reset
  from the sink: VBUS off, on again after tSrcRecover. First real DUT, a Google Pixel phone (B153A, 1 Dec 2026,
  m1-omarchy, firmware 9cd5f1d, 5 V at 0.5 A): Source_Capabilities 51 ms after attach, Request 1.9 ms after its
  GoodCRC, PS_RDY 4.6 ms after the Request. The Request is PD 3.0, object 1, 0.5 A operating, 3 A max, Capability
  Mismatch, USB Communications Capable, No USB Suspend. In 15 s the phone sent no VDM, swap or extended message. It
  drew 200 mA and enumerated through the hub (18d1:4ee1). Not tested: current near the limit, the guard's trip under
  PD. The stock ZY12PDN firmware answers GoodCRC but never sends a Request and hard-resets after 800 ms,
  at 0.5 A and at 3 A, so the plan's stock-sink check did not pass; likely its stored voltage is not 5 V (it is set
  by the ZY's button): to check by hand, then ✅. Not yet: more PDOs, renegotiation, scripted scenarios, PD 3.0
  collision avoidance (FW-54), CLI-44, the ZY12PDN re-test on the FW-58 driver (owner, later). Labs `pd-both-sides`, `pd-edge-cases`.
  Damaged frames from the device (usbpd 101.0.0, 9e2d030): `57 86` and an Extended_Control with 0 data bytes made 100.0.0
  panic, so the dongle restarted. They are dropped without a GoodCRC now, and the contract holds: host test
  `a_damaged_frame_leaves_the_source_running` (`portwright_board/tests/it/pd_sink.rs`), which fails with 100.0.0. Not run on
  a board. To check on rev B: a contract with a phone as before; then `pd_probe` sends both frames after
  Source_Capabilities and in the contract: no GoodCRC, VBUS stays on, `pw device reset-cause` has no new crash.
- 🧪 **API-31 CAN levels**: `can[]` as `ww_can_bus::Can` (0 = SBU / FDCAN1, 1 = header / FDCAN2): bit timing, CAN FD,
  modes, filters, frames as a counted stream with timestamps, sends with the outcome of each (`tx_events`), error state
  and counters, recovery. Causes name CAN as the holder of its pins. API 0.13.3, wire w4.7. Host side in
  `portwright-core/src/can.rs`; the mock has a second node (`portwright_mock/src/can.rs`). Checks on a board: FW-36.
  `status` is observed (`Can::observe`): an update comes when the error state, the configuration, the mode in effect or
  the reason of a silenced port changes, at once and then at most every 100 ms with the newest state
  (`portwright_board::can::observed`). Counters alone are no change. An update of a silenced port has the state it
  listens in, and a read says why. The controller's interrupts for warning, passive and bus-off only set a flag. Tested
  on the host and the mock.
- 💡 **API-32 Receptacle as a source**: Rp and a PD source on UCPD1 towards the computer, so a power bank on the plug
  can charge the computer, with a PD data-role swap so the computer stays the USB host (else it loses `pw`). Rev A
  refuses Rp on UCPD1 (hw_b153a.md §14): rev B question. Lab `laptop-from-power-bank`.
- 💡 **API-33 Many clients without fights**: USB (through the local server, CORE-12) and NCM (API-21) clients at the
  same time, by design: every state change is pushed to all observers; a request carries its client's identity, so
  logs and events say who switched what; functions one client must drive alone (UART TX, an SWD session, a capture)
  are leased to one client and others get "held by X" instead of interfering; a lease ends with its client. Lab
  `many-clients`.
- 📋 **API-60 Structured VDMs and alt-mode awareness**: on the FW-59 DPM hook, as initiator (Discover Identity /
  SVIDs / Modes, Enter / Exit Mode, Attention logged) and responder (Portwright's identity, configurable; modes NAKed or
  emulated) on both ports; unstructured VDMs raw. A mode that puts signals on SBU (DisplayPort AUX) needs
  `sbu.release` first or is refused while SBU is in use. `pw pd identity | svids | modes | enter | exit`, decoded on
  the host (CORE-14).
- 📋 **API-61 PD role swaps**: PR_Swap on the plug with U601 opened before the DUT sources (never both sides
  sourcing), DR_Swap accepted as a test knob (the hub stays the host, the data path doesn't change), VCONN_Swap
  rejected (no VCONN source). Receptacle swaps wait for rev B (API-32).
- 📋 **API-62 PD proxy**: Portwright in line between a charger (receptacle, API-23) and a DUT (plug, API-24): offers
  the charger's PDOs downstream, requests upstream what the DUT asks, VBUS through U601 without glitches; both sides
  in one log on one clock; fault injection (drop GoodCRC, delay, mutate, refuse). CC is not passed through, so a
  passive sniffer is impossible; this is the next best.
- 🧪 **API-71 Meter updates faster than about 85 per second are dropped**: `pw trace record --every 10ms` on B153A
  rev A (11 Dec 2026, 0.32.0) gets 255 of 300 readings in 3 s, every run, and warns that the link was full. The
  readings come about 12 ms apart. `--every 20ms`, `50ms` and every sample (1.6 kHz, batched) lose none. A
  `meter.reading` update carries one decimated reading, so a short interval sends one update per reading.
  Fix (`portwright_api` 0.11.2): `--every` observes `meter.reading` in `Samples` mode with that `every`
  (`Meter::observe_samples_every` in `portwright-core/src/levels.rs`), so the readings come in batches like every
  sample does. Each row is the mean of every ADC sequence since the row before (`portwright_board/src/meter.rs`,
  written by `MeterSamples` in `fw/portwright/src/ww/meter.rs`; the mock in `portwright_mock/src/server.rs` `sample_meter`), so a
  burst shorter than the interval keeps its charge. A firmware without the feature `meter-samples` gets the
  periodic reading, with a warning. Tests: `trace_record_every_10ms_keeps_every_reading` (bench, 300 of 300),
  `decimated_meter_samples_are_the_mean_of_their_interval` (mock). Built, not tested on a board.
- 🧪 **API-81 On exact_units 0.2** (`portwright_api` 0.13.2, wire w4.6): the same API with the unit names of exact_units
  0.2, on the libraries that take it. `api_0_13_1_and_0_13_2_are_the_same_on_the_wire`
  (`portwright_api/tests/evolution.rs`) compares the two snapshots both ways. `pw` 0.40.0 connects to this firmware but
  refuses most items as `Unimplemented`: the firmware leaves out definitions that `pw` 0.40.0 has no snapshot of, and its
  client takes their items for missing. From wire_weaver 0.19.1 (CLT-116) on, `pw` sends such calls and names the
  definitions in one warning. A `pw` with this version works with firmware 0.40.0, until link `w2.0` (FW-125). Release
  image: 482.3 KiB flash (96.1 %, 480.9 before), 114.7 KiB RAM, 29.3 KiB room for the stack, the largest frames as
  before. Tested on the mock; not run on a board.
- 🧪 **API-79 the target's level** (`portwright_api` 0.13.1, wire w4.6): `vio.detect` measures the target on the plug SBU
  lines and sets VIO to its level, `vio.target` (observable) is the last measurement, `Cause::TargetLevel` the reason
  why `uart[0]` does not drive (FW-109). `TargetState` says why there is no level. `Vio::detect`, `target` and
  `below_vio` in `portwright-core/src/levels.rs`, the texts in `portwright-core/src/target.rs`; Python
  `pw.vio.detect()` and `pw.vio.target`. A firmware without the items answers `Unimplemented`, `target` is `None` then.
  Tested on the mock; not run against a board.
- ✅ **API-76 error lists of ww_stdlib**: `ww_i2c` `i2c_configure` and `i2c_set_pullups`, `ww_gpio` `Pin::pull` and
  `ww_uart` `monitor` and `set_pin_level` answer `NoPower`, `InUse` or `Refused` of the SBU path (FW-97) which
  their `#[errors(..)]` lists did not name, so the host logged a warning; so did I2C transfers and `i2c_wiggle_clock` with
  `Refused`. ww_stdlib 0.18.1 has the longer lists. `portwright-core/tests/error_lists.rs` reaches every error they
  add on the mock, with strict lists on.
- 🧪 **API-73 typed-refusals**: refusals of the power, PD source and meter items are typed variants (`PowerError`,
  `PdSourceError`, `MeterError`, limits as numbers), the English text is `portwright-core`'s `texts`, so scripts keep
  their `kind`. API 0.11.0, wire w4.0 (error types added to existing items). Firmware refuses `max_voltage` above 21 V (`VoltageAbove`), not yet tested on a board. Done: `plug.vbus_mode`,
  `header.vbus_sw_mode`, the cycles, `plug.pd.source`, `meter.window`, `meter.deadband` and their boot settings.
  The usbpd message-name tables and the power log names are out of the image (usbpd's `defmt` feature, interned
  log names; flash 331.36 to 329.46 KiB, 11 Dec 2026). Not tested on a board.
  Pin claims (`Denied`, `refused`, `Violations`) and `Holder` names are typed too: `portwright_api::Cause` is the
  `#[ww_api_root(detail = Cause)]` detail of every `CommonError`, API 0.12.0 (wire w4.2), the English text is its
  `display` doc lines, shown by the same CLI and Python texts as before. Release flash 329.46 to 324.92 KiB (12 Dec 2026,
  includes the wire_weaver 0.7 / SRV-66 port). Tested on B153A rev A (12 Dec 2026): an `InUse` holder refusal reads as before; the `debug-api` pin refusals are mock-tested only.

- 🧪 **API-85 `device.firmware_variant`**: `Standard` or `Lab`, constant for a build (FW-123); joined 0.13.3, wire w4.7. A
  build that is neither answers `Unimplemented`. `device.variant` is something else, the board's variant (API-7). Built
  and tested on the mock; not run on a board.
- 🧪 **API-83 `swd.port`**: `SwdPort::Plug` (default) or `Header`, kept in the settings (slot 13); a change while a session
  runs or starts is `InUse`. `HeaderFunction::Swd` in `header.io_function`, `Cause::HeaderSwd` and `HeaderSwdReset`. Joined
  0.13.3, wire w4.7. In core, the mock (CORE-22 answers on both ports) and Python `pw.swd.port`. Not run on a board; to
  check: the setting outlives a power cycle, and `pw swd port plug` during a session on the header is refused.

- 🧪 **API-89 Plug off after a time** (`plug.vbus_off_after`): the time left until the plug goes off by itself, 1 s to
  24 h, `None` for never; joined 0.13.3, wire w4.7. The device counts, so a script that died leaves nothing on. At the end
  the PD source stops, the mode goes to `ForceOff`, and `plug.vbus` is `TimeUp`: the LED is off, and a cycle or pulse that
  runs then does not switch on again. A trip or fault keeps its own state. `ForceOff`, a press that puts the plug away
  and a restart end the time; `plug.pd.source` = `Off` and a client that disconnects do not. Rules and unit tests in
  `portwright_board/src/off_after.rs` and `power.rs` (`Switch::time_up`), the wait in the firmware's `power_task`. In core
  (`Plug::with_off_after` sets the time before the switch-on and puts the old one back when that is refused), the mock,
  `pw power on --for`, `pw pd source on --for`, `pw power off-in`, and Python `power.off_after`. A bare `pw power on` ends
  an earlier time, Python's `power.on()` keeps it. Flash: `standard`
  481.13 KiB (+1.57), `lab` 460.97 KiB (+1.75); RAM 111.02 and 121.80 KiB. Not run on a board. To check on rev B:
  `pw-bringup` check `plug-off-after`; the red LED goes off without a blink; the time runs out with `pw` closed, with the
  PD source in a contract (VBUS off, CC open), and in the off time of `pw power cycle --off 5s`; a renewal in time keeps
  the plug on; a restart clears it.

- 🧪 **API-90 The pull on the plug's CC** (`plug.cc`, observed): what the DUT has on A5, the plug's one CC contact, from
  the level UCPD2 reads there with every ADC update (15 ms), once two in a row agree. It is seen only while the board has
  a pull of its own: Rp while it gives VBUS (FW-74), as PD source (API-30) or in an SWD session on the plug (FW-89); Rd while
  it reads a charger (API-24) or runs from the plug (FW-102); or a `debug.ucpd_role`. Otherwise `Unknown`, as with plug VBUS
  off. `Open` is the state of USB-C with that name, no opposite pull: with the board's Rp, another source reads `Open` too.
  The polarity is `Cc1` with a pull; B5 is VCONN and not looked at, so it does not say which way round the plug sits in the
  DUT. The decision is in `portwright_board/src/plug_cc.rs`, the reading in `watch_plug_cc` (`fw/portwright/src/ucpd.rs`);
  the mock decides with the same code. Python: `pd.cc`; `pw` shows the levels in `pw debug ucpd` only. Flash:
  `standard` 464.11 KiB (+0.50), `lab` 444.49 KiB (+0.74); RAM 111.08 and 121.84 KiB (+0.03, +0.02).
  Not run on a board. To check on rev B: `pw-bringup` checks `plug-cc` and `plug-vbus` in all three setups; with
  `ww observe plug`, nothing on the plug and VBUS on gives `Open`, a USB-C sink `Rd` and `Cc1`, VBUS off `Unknown`, one
  update for each change; a PD contract holds while `plug.cc` is read in a loop; `Rp` during `pw pd caps` on a charger and
  while the board runs from its plug.

- 📋 **API-86 error list of pin events**: `ww_gpio` `Pin::event` lists only `Unsupported`, but the firmware also answers
  `WrongState` (analog mode), `InUse`, `Busy` and `NoPower`, so the host logs a warning at each refusal, as in API-76.
  The longer list belongs in ww_stdlib and comes with the next move of its pin.

## Host library (`CORE`)

- 🧪 **CORE-15 Programs share the dongle through the ww hub**: `wire_weaver_client`'s `hub` feature is on, so a `pw`
  run in a loop (`watch pw swd orientation`) goes through the ww hub from its third open within a minute, and other
  `pw` calls share the dongle instead of failing as busy ("already open by another WireWeaver program"). `pw` declares
  itself `ClientKind::Cli` (`set_client_kind`): under `watch` the shell execs it, and the guessed kind `Unknown`
  refused the hub's handover. Tested on gpd beside two `watch pw swd orientation` loops: 0 errors in 60 runs.
- 🐛 **CORE-16 First call after a reflash can fail through the hub**: `pw fw update` once failed with "link to the
  device failed: FirmwareInfo::FIRMWARE: Submitted a command requiring active connection, when there was none",
  right after the previous update rebooted the dongle while a `watch` loop had it through the ww hub. Not
  reproduced in 40 later runs; mechanism unknown, suspected in the hub's reconnect after re-enumeration.

- ✅ **CORE-1 Device enumeration and selection** (`portwright-core/src/device.rs`): `list()` from the USB descriptors
  without opening (VID:PID `c0de:cafe` and API id `portwright_api`, sorted by path), `Selector` by index, serial (any
  case, unique prefix), USB path (`5-1.2`) or user label (`label:L`, or plain text no serial matches; any case),
  auto-select when exactly one; `Dongle::open` with the version check.
  The generated `portwright_api` client (`client.rs`) and a typed facade per level (`levels.rs`: device, settings, leds,
  meter, plug, header, sbu, inputs, hub, swd, uart / i2c / gpio by `Side`, adc, debug) with `Error::{Device (kind +
  typed error), Unimplemented, Timeout, Incompatible, Link}`; the B153B net names (`nets.rs`);
  `vbus.rs` builds a `VbusMode` from plain volts/amps (`force_on`, `auto`), used by `pw power on` / `pw header
  vbus on` (CLI-11, CLI-16) so the CLI doesn't need `ww_si`'s constructors itself.
  Tested 15 Oct 2026 on B153A (a dev PC): `pw device list` finds it, `pw device info` reads `device.variant`
  (Main), board, firmware, UID.
- ✅ **CORE-2 Error type**: `thiserror` errors mapped to exit codes by the CLI (`portwright-core/src/error.rs`).
- ✅ **CORE-3 In-process mock instead of a transport trait** (`portwright_mock/`, core's feature `mock`): the generated
  `PortwrightApi` server on `ww_device::Server` over wire_weaver_client's `in_process` transport, so tests run the real
  host stack (link setup, version check, timeouts, observe). Models the Portwright levels with the firmware's rules
  (VBUS guard, SBU ownership, refused debug pins); IO arrays and streams answer `Unimplemented`.
  `portwright-core/tests/mock.rs` covers every level, device errors, `Unimplemented`, observe and a stuck device.
  A plain `MockDevice::start` is a B153B Main (`MockState::default`, VIO off at boot).
- 🧪 **CORE-4 Python bindings** (`portwright-py/`, PyO3 + maturin, package `portwright`, abi3 wheel for CPython ≥ 3.10):
  blocking API with SI floats, enums as strings, one exception class per error category (`portwright.Error`,
  `NoDevice`, `DeviceError` with `.kind`/`.item`, `Unimplemented`, `Timeout`, `Incompatible`, `LinkError`).
  `portwright.list()`, `portwright.open(selector)` (index, serial, path, label), `Dongle` with `info()`,
  `firmware_version`, `label`, and the levels `power` (on/off/cycle, trip), `meter` (read, `watch()` iterator:
  periodic, on change, samples; totals, temperature, window, deadband), `usb`, `header` (relay, VBUS_SW), `vio`
  (`level`, `range`, FW-81), `uart.plug`/`uart.header` (`configure`), `settings`, `leds.identify`. `portwright.mock.MockDevice` (CORE-3's mock)
  ships in the wheel for script tests; type stub `_portwright.pyi`. `just py-test` (pytest against the mock, also in
  `just test-all`), `just py-build`; docs `docs/basic/python.md`. Not run against a dongle yet; on B153A check:
  `portwright.list()` and `open("label")`, `power.on(trip=...)`/`off`/`cycle` with a DUT, `meter.watch()` at 0.5 s,
  `on_change` and `samples` (rate, `t`, Ctrl-C), `uart.plug.configure(baud=...)` answer, `settings` round-trip over
  a reset. The rest of the labs' shape is CORE-13. ^v1.0
- ✅ **CORE-5 SWD link memtest** (`portwright-core/src/swd_memtest.rs`): memtest-style patterns over any
  `WordMemory` (data bus walking 1/0, Barr address bus, solid, checkerboard, address-in-address, moving inversions
  per chunk, byte lanes, seeded xorshift64* random), mismatches counted and located (address, expected, read,
  flipped bits). Unit-tested against fake RAM with a stuck bit, an aliased address bit, swapped byte lanes and rare
  read flips. Feature `probe-rs` (`swd_memtest/probe.rs`): attach through any CMSIS-DAP v2 probe at a given speed,
  halt, save the region, run, restore, resume; probe-rs without its C HID backend.
- ✅ **CORE-6 Mock's VBUS guard refuses like `portwright_board::power`**: writing a guarded mode while VBUS is over
  `max_voltage` answers `Refused` and changes nothing, on `plug.vbus_mode` and `header.vbus_sw_mode`
  (`portwright_mock/src/lib.rs` `MockState::apply`), as `Switch::set_mode` does and `docs/basic/switching_power.md` says.
  `Auto` on `header.vbus_sw_mode` is `InvalidArgument`, as the firmware's `CurrentNotMeasured`.
  Tested in `portwright-core/tests/mock.rs` (`plug_vbus_guard_and_cycle`); a `Tripped` state for CLI tests is put into the
  mock state directly.
- ✅ **CORE-7 ELF keeper: `pw` always finds the firmware ELF** (CLI-19's `device counters` / `device log` decode):
  `cnt_core::elf::resolve` already did the lookup (`WW_ELF_PATH`, then `~/.cache/ww/elf`, then `target/`) that
  `portwright-core/src/counters.rs` / `src/log.rs` call; `just fw-size`'s release build calls `cnt elf add "$elf"`
  after building. Upstream in `cnt` (0.5.0, proposed and built per our internal design notes, lands
  as 0.5.1): `cnt run` (the actual day-to-day flash path, `cargo run` in `fw/portwright`) now caches the ELF it just
  flashed the same way; `cnt_core::elf` gained a config file (`~/.config/ww/config.toml`'s `[elf] dirs`, `~`
  expanded) for a directory synced between machines, read before the local ELF directory and `add`'s default
  target when one's set, so a flash on either dev PC publishes straight into it — declared as the mesh's `ww-elf`
  Syncthing share (`tpm` `area/ops/provision.toml`) between two of our PCs, approved and syncing on
  both (round-tripped a test ELF each way, ~10-15 s). Tested 16 Oct 2026 on B153A rev A: flashed `fw/portwright` via
  `cargo run` (the `cnt run` runner); the ELF landed in the shared directory and synced to the other PC within
  seconds; `pw device counters` and `pw device log`, **no `--elf`**, found it by build id and decoded real
  counter names and defmt log lines (`device log`'s own "malformed frame (wrong ELF?)" noise is a pre-existing
  API-10/FW-27 framing issue, not an ELF-finding one). The hardware check needed `portwright-core`'s crates.io
  `cnt_core = "0.5"` temporarily `[patch.crates-io]`d to the branch's local path, since `cnt` 0.5.1 isn't
  published yet; reverted after, nothing committed with it — once `cnt` lands this works with a plain
  `cargo update -p cnt_core`.
- ✅ **CORE-17 Mock bench scenes** (`portwright_mock/src/scene.rs`): `MockDevice::start_scene` puts a device
  under test on the mock's receptacle: `phone` (charging at about 1.4 A), `booting-board` (boots when VBUS goes on,
  prints its boot log on the plug UART `uart[0]`, its shell answers there), `i2c-sensor` (a temperature sensor at 0x48 on `i2c[0]`, served only in scenes),
  `sensor-node` (wakes once a second and logs each phase of a wake on `uart[0]` as its current changes, every third
  wake sends again; `portwright_mock/src/scene/sensor_node.rs`, for CLI-38).
  A scene presents a rev B board with a release `portwright` firmware. Readings and totals follow a virtual clock
  (1 ms per mock tick while a host observes, `MockDevice::advance`) and a fixed noise seed, so outputs are the same
  on every run. `portwright-core/tests/mock.rs` drives each scene over the wire. `pw` reaches a scene through
  `PORTWRIGHT_MOCK` and `portwright_bench` (CLI-57); Python through `MockDevice(scene=...)`, `MockDevice.scenes()` and
  `advance(seconds)` (`portwright-py/tests/test_mock.py`). The sensor has no `pw` command yet (CLI-12); the UART log
  and shell have no Python level yet (`portwright_core::console` reads them). The phone is a PD sink
  (`portwright_mock/src/pd_sink.rs`): with the PD source on (API-30) it attaches, requests the offer up to 3 A
  with the timings measured on a Pixel, and draws no more than its contract; `pw pd status` and `pw pd log` show it.
  `MockDevice::set_host_vbus` (and `Bench::set_host_vbus`) puts the computer's VBUS at another voltage, so the guard's
  over-voltage trip and `--allow-voltage` can be shown. Mock only, no board needed.
- 🐛 **CORE-18 First connect fetches API snapshots**: `Dongle::open` on USB uses WireWeaver's global resolver, which
  fetches snapshots missing from `~/.wire_weaver` over the network. In a fresh home the first `pw` command took 11 s
  on the mock before in-process connections moved to the embedded sets; a USB dongle still goes through the fetch.
  `WW_OFFLINE=1` skips it. Fix: resolve the API from the embedded sets first and fetch only what they lack.
- ✅ **CORE-19 Mock scenes keep the plug's limits** (`portwright_mock/src/scene.rs`, `MockState::guard`): in a
  scene the plug's guard runs as the firmware's does, once per ~15 ms ADC update against the worst voltage and
  current of the update, with `portwright_board::power::Limits`. A device over an `Auto` limit trips plug VBUS
  (`Tripped(OverCurrent)` and the others), loses power and stays off until the next mode write; observers of
  `plug.vbus` get the change. `pw power on --trip 1A` on the phone scene shows a real trip for the book. Unit tests
  in `scene.rs`; mock only, no board needed. Rev B: the comparator cuts within a scene step above its own
  threshold (FW-76), and U601 latches off (`Fault`) above about 6.2 A from the device under test toward the computer
  (`u601_latches_above_6_2_a_toward_the_computer`); the dongle's rating stays 3 A (FW-90).
- 🐛 **CORE-21 Calls to the in-process mock time out under load**: a call on a `MockDevice` dongle has the client's
  real-time request timeout, though the mock runs in the same process. When the test machine is starved (two full
  test suites at once), `book_output_rust_trip_finder` failed with `find_trip: timed out: PowerMeter::reset_totals:
  Timeout` after 36 s; alone it passes. Fix: give in-process connections a timeout that real time cannot reach, so
  only the scene clock decides an outcome.
- ✅ **CORE-20 Mock scene clock runs on after a watch**: the scene clock moves only as the host takes events. A
  receiver of the host library (`portwright-core/src/paced.rs`: observers, UART and PD streams) with nothing queued
  asks the mock, after a round trip that flushes events already sent, to move the clock to the next event
  (`portwright_mock/src/pace.rs`). The mock has no wall-clock tick; PD records still jump to the next one. The
  same command lines give the same transcript on any load: `scene_clock_ignores_the_hosts_pauses` in
  `portwright-core/tests/mock.rs` pauses the host between calls. A host that waits without receiving (`pw power
  measure -- CMD`) sees no scene time pass.
- ✅ **CORE-39 Core without decoders** (`portwright-core/Cargo.toml`): the default feature `elf` holds `counters`, `crash`
  and `log`, which decode with the firmware's ELF. An app that finds and updates dongles takes the crate without it and
  builds no `cnt_core`, `defmt-decoder` or `ww_report`. HTTPS uses ring, so no build needs cmake. Tested:
  `portwright-core/tests/mock/dependencies.rs`.
- 🐛 **CORE-38 Meter sample times start over**: `Meter` samples (`portwright-core/src/meter_readings.rs`), `pw power watch`
  samples and `pw power plot` take the 32-bit us of the dongle as they come. Use `DeviceClock`
  (`portwright-core/src/device_time.rs`), as API-15 does.
- 🧪 **CORE-37 Updates know the firmware variant** (`portwright-core/src/variant.rs`): an update refuses an image of the other
  variant before the reboot, unless the caller passes `VariantChange::Allow`. A release image must carry the variant of its
  file name and of its signed statement (`image.rs`, `signature.rs`). An item the variant lacks is an error that names the
  variant and the switch (`error.rs` `build_hint`). The mock is either (`MockState.firmware_variant`) and starts as the
  image written to it. Not run against a board.
- ✅ **CORE-36 Mock refuses numbers the firmware cannot read** (`portwright_mock/src/numbers.rs`): a float, `i16`, `u64`
  or any other type outside `FIRMWARE_NUMBERS` (`u8`, `u16`, `u32`, `i32`) answers `PropertyDesFailed` or
  `ArgsDesFailed` and changes nothing, also inside a struct, an enum or an `Option`. Always on. The mock makes the
  number unreadable in a copy of the request, by the API's own type description, and the generated server writes the
  error. A test compares the set with the manifests of the firmware and `portwright_board`. Hosts build values with
  `portwright_api_host::vbus` (`millivolts`, `milliamps`, `milliwatts`, `milliseconds`, `microseconds`).
- ✅ **CORE-35 Mock in a crate of its own** (`portwright_mock/`): `MockDevice`, `MockState` and the scenes without
  `portwright-core`, for a client that uses only `portwright_api` and WireWeaver. The feature `mock` of `portwright-core`
  re-exports it and adds the trait `MockDeviceExt` (`open`, `entry`, `bench_entry`, `probes`), the simulated ROM
  bootloader, firmware releases and the debug probe. The error texts, `action_refusal` and the VBUS mode helpers are in
  `portwright_api_host/`. `portwright_mock/tests/it/main.rs` fails when a dependency of the host library comes back;
  `rustix` may come from `wire_weaver_client` only.
- ✅ **CORE-34 Mock paced from outside** (`MockDevice::play`, `portwright_mock/src/pace.rs`): a client that is not
  this library, such as a generic one that asks by path, observes the mock too. `play` moves the scene clock on by a
  given time and sends what comes due on the way.
- ✅ **CORE-22 Mock SWD target and a board that faults** (`portwright-core/src/mock/swd_target.rs`,
  `portwright_mock/src/scene.rs`):
  the booting-board scene has an STM32G0B1 with 144 KiB of RAM behind the mock's probe, so `pw swd memtest` runs on
  a bench. The CLI takes probes from `Host::probes` (`ProbeSource`): probe-rs for the process, the mock's on a
  bench. The probe connects under the firmware's rules (`MockState::swd_connect`, FW-89): VIO on, SBU free, the clock capped,
  the plug CC driven unless a UCPD2 role or the PD source has it. The target answers only with plug VBUS on; it holds an
  SWD session (`pw swd orientation` shows it) while attached. Reads flip one bit in about 20000 words above 2000 kHz; link time is counted per word, 54 kB/s
  at 3 MHz as the datasheet states. It answers on the plug's SBU lines and on H1 / H2 of the header, where `swd.port` says
  (API-83). The board's shell has `selftest`: it prints a HardFault report and boots again
  with the reset cause in its log. Unit tests in `swd_target.rs` and `scene.rs`; mock only, no board needed.
- ✅ **CORE-24 Mock GPIO on SBU takes SBU**: GPIO on `sbu1` / `sbu2` holds the SBU lines in the mock as the firmware's
  claim table does (`Holder::PlugSbu` on PA1 / PA0): `sbu.function` says `Gpio`, the plug UART and `i2c[0]` answer
  `InUse` until both pins are off or `sbu.release` ends the hold (pins analog), and the bank answers `InUse` while
  another SBU function runs (`MockState::bank_gpio_change`, `plug_gpio_takes_sbu` in `portwright-core/tests/mock.rs`).
  Before, `sbu status` read off while GPIO held SBU1 and `uart open` / `i2c scan` ran alongside. Found by the book's
  SBU page.
- 🧪 **CORE-28 Bring-up runner `pw-bringup`** (`portwright_bench/src/bringup/`): one command over SSH runs every check of
  a rev B board that needs no jig and no hands, in three setups: `alone`, `chain` (a second board on the plug) and
  `device` (a phone on the plug). `list` prints the checks and what is not possible, with the reason. `run` writes a
  JSON file and a text summary after each check and goes on from an unfinished file. Order: read-only, MCU, power,
  then resets. VDDA, a VBUS switch that does not follow, or the die temperature (70 °C, or 25 °C over the start)
  stops the power steps. After each check, on Ctrl-C and on errors the board is put back as found. `--hands-on` adds
  the checks whose failure needs someone at the board. A limit names its source; without one the verdict is
  `measured`. A board's own reading has an id of its own and does not count as the test of `verify_b153b.md`.
  Mock: `BoardFaults` for boards that fail a check. Tests run every check: pass, out of limit, cut in the middle.
  `just bringup-build` builds the static x86_64 Linux binary. Book: `docs/advanced/bring_up.md`. Not run on a board.
  `restart` expects VIO at the setting `vio_at_boot` (FW-110) and off without it.
  In setup `device`, `restart` and `firmware-update` are not run while that setting is not off: VIO stays off there.
  Open: the SWD check of the second board waits for FW-89.
- 🧪 **CORE-41 Crashes on demand, and the time to power off**: the firmware feature `crash-test`
  (`fw/portwright/src/crash_test.rs`, with `debug-api`, never in a release) crashes 50 ms after `debug.hub_write(0xE0, [N])`:
  4 a stack overflow, 5 a panic inside a log line, 6 a HardFault inside one. The bench image for rev A has them too. No
  change of the API. `pw-bringup` check `crash-power-off` (setup `chain`, `--hands-on`): the first board crashes with plug
  VBUS on, and the second board must leave the USB listing within 1 s; then boot count, cause and message of the record.
  The computer's delay is in that time, so it is an upper limit; a scope on plug VBUS shows the real one. Any other firmware:
  not run, with the reason.
  The three crashes have run on a rev A board with the bench image (FW-129, FW-130), the check itself on no board.
  To check on rev B: `cargo run --release --features crash-test` on the first board, then the check; the three
  times are far below 1 s, and with firmware before FW-129 the overflow takes seconds.
- 🧪 **CORE-30 Production test runner `pw-hwtest`** (`portwright_bench/src/hwtest/`): tests rev B boards one after another
  on the test jig, with the values, limits and files of CORE-28. The steps are the production tests of
  `verify_b153b.md`: PLUG-7, PWR-1 and PWR-2 first, where a failure ends the test with everything off. A limit names
  its source; one nobody has decided is listed as open and measured. What waits for the firmware or the jig is listed
  with its reason (`pw-hwtest list`). The last step calibrates the power meter against the jig's (FW-9) and checks the
  readings after it. A fault of the jig never fails a board. The person at the jig sees a big PASS or
  FAIL, the step and what to do with the board, and hears one beep or three. Files: one per test of a board, and
  `batch.json` with its summary. The jig is a trait (`jig.rs`) with a simulated one (`sim.rs`).
  Tests (`tests/it/hwtest.rs`): a good board, a fault for every step with a limit, stop, jig faults, a batch gone on with.
  SBU-3 and HDR-1 also expect one rising and one falling pin event (API-15) while the jig drives a line; the jig has no
  jumper between header pins, so the loopback stays with API-15.
  Not run on a jig or a board. To check once CORE-31 is there:
  1. `pw-hwtest run --batch check --firmware portwright.elf --boards 1` with no board in the jig: PLUG-7 fails and no
     supply comes on (meter on both VBUS).
  2. The same with a board known to be good: PASS, and both VBUS below 0.5 V before the lever opens.
  3. The same board ten times: each value's spread against its limit, and the time per board, which no document limits.
  4. A board with 3V3 shorted to ground through 10 ohm: PWR-1 or PWR-2 fails, and everything is off after it.
  5. Ctrl-C in VB-3, and the jig's USB cable pulled in VB-3: everything is off both times.
  6. MCU-4 of a good board, then a DMM on both VBUS at 5 and 20 V and in series at 1 A: the board's readings are within
     1 % and 20 mA of it. The same board tested again: the constants differ by less than the limits of MCU-4.
- 📋 **CORE-31 Driver of the test jig**: implements `Jig` and `Rig` of CORE-30 over the API of the jig's firmware, which
  does not exist yet. `OPERATIONS` in `portwright_bench/src/hwtest/jig.rs` is the request to it. The driver also keeps a
  second `pw-hwtest` off the same jig. Until then `pw-hwtest run` answers that there is no driver.
- 🧪 **CORE-8 Dongle lock** (`portwright-core/src/lock.rs`): an advisory file lock per dongle serial in the system's
  temporary folder (`PORTWRIGHT_LOCK_DIR`), shared by all users of the PC, so two CI jobs don't drive the same dongle.
  A job takes it exclusively: `pw device lock -- CMD` (`portwright-cli/src/commands/device/lock.rs`) or Python
  `portwright.lock()`; the processes it starts see `PORTWRIGHT_LOCKED` and skip the lock. Every other open
  (`Dongle::open_with`, `pw`, `portwright.open`) holds it shared while open and waits `--lock-wait` / `lock_wait` for a
  job. Refusal: exit code 6 `locked`, `portwright.Locked`, naming the holder's command, pid, user and time. Tests: core
  unit tests, `portwright_bench/tests/it/lock.rs`, `portwright-py/tests/test_lock.py`, all on the mock; not run with
  a USB dongle (serial from a real listing). Exclusive functions are API-33's leases once CORE-12 lets several
  processes share a dongle. Labs `ci-runner`, `test-farm`.
- ✅ **CORE-9 pytest plugin** (`pytest-portwright`, `portwright-py/pytest-portwright/`): a `dut` fixture (power off
  and wait, meter totals reset, plug console opened, power on with the guard), the dongle locked for the session,
  per-test energy and peak current as JUnit properties and on `-v` lines, a guard trip fails the test, console output
  kept on failure; `--portwright`, `--portwright-uart`, `--portwright-orientation` (Python `Dongle.orientation`; set
  for the session; firmware before FW-84 needs it for a swapped cable), `--portwright-mock SCENE`, ini options and a
  `portwright` marker. Built on core `console::Console` (`portwright-core/src/console/session.rs`) and Python `uart.plug.open()`
  (`portwright-py/src/console.rs`, `ExpectFailed`). Tests on the mock: `portwright-py/tests/test_console.py`,
  `portwright-py/pytest-portwright/tests/`, the book's `examples/hil` run. Page `docs/advanced/pytest_fixture.md`.
  Tested 11 Dec 2026 on B153A rev A with a NUCLEO-G0B1RE console target, `--portwright-orientation swapped`: 5 of
  5 tests pass (boot line, phases, busy 44.6 mA vs idle 40.0 mA, peak below the trip, `fail_on`). With `auto`, firmware
  before FW-84 receives nothing.
  Lab `pytest-fixture`.
- 💡 **CORE-10 Remote dongles**: `pw serve` shares a PC's dongles over the network (WireWeaver over UDP / WebSocket
  through the host), `pw --remote HOST` and `portwright.connect(HOST)` use them like local ones. Needs authentication and
  an allow-list before it listens beyond localhost: security-sensitive, plan on `top`. Lab `test-farm`.
- 💡 **CORE-11 Dynamic calls**: call any method or property by its path through the firmware's introspection,
  without the generated client knowing it (`pw.call("ext.morse", text=...)`), for forks and newer firmware. Lab
  `own-api-method`.
- 💡 **CORE-12 Through the local WireWeaver server**: portwright-core (CLI, Python, GUI) connects to a running `ww serve`
  over IPC when there is one, and opens the USB interface itself only when there isn't, so any number of local
  programs use one dongle at once. The server itself is wire_weaver's (not built yet). Lab `many-clients`.
- 🚧 **CORE-13 Python, the rest of the labs' shape** (after CORE-4): `pw.meter.record(seconds)` → pandas DataFrame
  (extra `portwright[pandas]`), `measure()` / `measuring()`, `pw.usb.cycle(wait_for=...)`, `pw.sbu`, `pw.gpio`, `pw.i2c`,
  `pw.adc`, `pw.pd`, the `pw.inputs.events()` iterator, and `portwright.aio`, the same calls for asyncio. Each call is
  written once as a future (`portwright-py/src/calls.rs`); `aio.pyi` is made from the blocking stub
  (`tests/aio_stub.py`). Left: SWD, the PD log, `gpio` events (no firmware has them yet), wheels per platform on PyPI
  (`uv add portwright`). Not run on a rev B board. To check there: with a sensor on the plug, `vio.level = 3.3`,
  `i2c.plug(pullups=True).scan()`; H3 wired to H0, drive `gpio.header.h3.value` and read `adc.read("h0")` at both
  levels; press the button inside `inputs.events()`; `meter.record(10)` against a lab meter; `pd.source_on(0.5)` with
  a PD phone reaches `pd.state.state == "contract"`; the same reads with `portwright.aio`. ^v1.0
- 🧪 **CORE-14 PD decoder** (`portwright-core/src/pd/`): the firmware's raw PD records (FW-58) decoded after the USB PD
  specification R3.2 V1.1: every control, data and extended message, chunks put together, VDM headers and VDOs (ID
  header, cert stat, product, cable, AMA / VPD, DisplayPort, TBT3, USB4), PDOs and RDOs with PPS, AVS and EPR, SOP, SOP'
  and SOP'', resets. `LogReader` reads the records of both ports with the device's and the computer's time; `pw pd log`
  shows them (CLI-55). A message that cannot be decoded keeps its bytes and gets a reason (`Undecoded`); reserved bits
  that are set give a note. An active cable's VDO1 is also read with version codes 2 and 3, with a note: Table 6.42
  allows only code 0, but Table C.2 and the Linux kernel's header use the others. Tests: byte-exact messages with
  their table, all header codes, every length, the mock's negotiation. Raw on purpose: the debug SOPs, vendor VDMs, and the extended capability blocks of older revisions that
  are shorter than R3.2's. Not run on a board. To check on rev B: `pw pd source on`, `pw pd log --restart --for 5 -o
  pd.jsonl` with a phone or a PD trigger board on the plug; the negotiation shows no `not decoded` line and
  `host_time_us - device_time_us` stays within 2 ms. Then the same with an e-marked cable: its SOP' answers show the
  cable VDO.

## CLI (`CLI`)

- ✅ **CLI-1 Command tree and global flags**: `info`, `device`, `usb`, `gpio`, `udev`, `config`, `completions`;
  `--device`, `--format text|json|jsonl`, `--color`, `-v` / `-q` (`portwright-cli/src/cli.rs`).
- ✅ **CLI-2 Colour theme** adapted to terminal capabilities (`src/theme.rs`, `examples/theme_preview.rs`).
- ✅ **CLI-3 Shell completions** (`portwright completions <shell>`): since CLI-49 the scripts are dynamic.
- ✅ **CLI-4 External subcommands** (`portwright-cli/src/commands/external.rs`): `portwright NAME ARGS` runs `portwright-NAME` from
  `PATH` (exec on Unix, exit status passes through), with `PORTWRIGHT_DEVICE` and `PORTWRIGHT_OUTPUT` set from the resolved
  context (the design doc's names); an unknown name exits 2 with a "did you mean" hint over built-ins and plugins;
  `portwright help` lists the plugins found. Host-only, tested with fake plugins.
- 🧪 **CLI-5 `gpio status / read / write / toggle / mode / watch`** (`portwright-cli/src/commands/gpio.rs`): pins
  `sbu1 sbu2` (plug, API-15) and `h0..h3` (header, CLI-70). `write` makes a pin a push-pull output at that level unless it is an output already; `toggle` refuses a pin
  that is not an output; `mode PIN input|output|open-drain|off [--pull up|down|none]`; `watch`
  prints every edge with the device time (API-15), with `--edge`, `--count` and `--duration`; `watch --interval` samples the levels
  instead. Tested against the mock and on B153A (status, read, write, toggle, mode, json); edges not run on a board.
- ✅ **CLI-70 Header pins by their rev B names**: `pw gpio` takes `h0..h3` (the header bank `gpio[1]`, API-15) and
  drops rev A's `a2` / `b2` and `io7..io10`; `gpio status` lists both banks and says `used by uart` / `used by i2c`
  for H1 / H2 while a bus has them (json `used_by`). `pw adc` names the header channel `h0` (was `io7`, `io9`,
  `io10`); a bare `adc read` leaves `h0` out while the GPIO bank has it. The mock (rev B in scenes) serves the bank
  and moves H1 / H2 between USART5, I2C3 and GPIO as the firmware does; book section "The header pins" in
  `docs/basic/gpio_adc.md` with `docs/generated/basic/gpio_adc/header.txt`. Tested 11 Dec 2026 on B153A rev A with 0.32.0, nothing on the header: H3
  drives high and reads high, H0 reads high with its pull-up, H1 written low leaves the UART and `gpio mode h1 off`
  gives H1 / H2 back to it. `pw adc read h0` needs a firmware built with `adc-api` (FW-78).
- 🧪 **CLI-6 `usb status / connect / disconnect`**: the plug's USB data switch (U701) over `plug.data`
  (`portwright-cli/src/commands/usb.rs`); exit code reflects the data path actually ending up where asked, not just
  that the call succeeded. Replaces the earlier `usb list / attach / detach / power / data` sketch (no per-port hub
  control in v1, see API-11's note). Snapshot-tested against the mock (CORE-3) and 16 Oct 2026 on B153A rev A
  (`status`, `connect`, `disconnect`). ^revB
- ✅ **CLI-7 `device list / info / select`, `info`**: `device list` / `device info` (text / json / jsonl,
  `portwright-cli/src/commands/device.rs`), tested 15 Oct 2026 on B153A. `device select` resolves the selector against
  the connected dongles and pins the serial in `./portwright.toml` (`portwright-cli/src/project_config.rs`), read back as
  the lowest-priority layer in `Context::from_cli` (before CLI-9's full layering). Top-level `info` is `device
  info`'s summary (now with `last_reset`) under the short, no-noun spelling. Tested against the mock
  (`info_from_the_mock`, `project_config::tests`) and 16 Oct 2026 on B153A rev A: `info` and `device info` (text and
  json) agree, `device select 0` pins the serial in `portwright.toml` and is picked up as the device default on the
  next invocation, `device info --device serial:<bogus>` exits `NoDevice` (3), an unknown subcommand exits
  `BadArgs` (2). The BOARD column (`board` in JSON) is the board of the USB text (API-19), tested on the mock only.
- ✅ **CLI-8 `udev`** (`portwright-cli/src/commands/udev.rs`, logic in `portwright-core/src/udev.rs`): `generate` prints
  the rule (uaccess / group / all; the dongle `c0de:cafe` and the STM32 ROM bootloader `0483:df11` for `fw update`).
  Since API-20 it also covers the dongle's serial port (tty) and sets `ID_MM_DEVICE_IGNORE`: ModemManager's default
  filter skips the port's interface (protocol 0), but older or changed policies probe it. `status` calls an older rule
  out of date. The new lines pass `udevadm verify`; not run with a board.
  `pw` never calls `sudo` or `pkexec` and has no install or uninstall command: the person pipes the rule into
  `sudo tee` and runs `udevadm`. `status` reports the installed rules (also in the vendor dirs) and each connected
  dongle's node, mode, owner and whether this user can open it (exit 1 if not; text / json). Tested: core against
  tempdirs and a fake sysfs, `generate` and `status` run for real. Tested 11 Dec 2026 on Arch Linux with B153A rev
  A: the generated uaccess rule installed to /etc/udev/rules.d and reloaded, `pw udev status` names it, and the
  dongle's node gets an ACL for the seat's user. ^revB
- 🧪 **CLI-9 `config generate / show / path / validate`** (`portwright-core/src/config.rs`, `portwright-cli/src/commands/config.rs`,
  `context.rs`): layering defaults < `/etc/portwright/portwright.toml` < `$XDG_CONFIG_HOME/portwright/portwright.toml` < `./portwright.toml`
  (walking up) < `PORTWRIGHT_*` < flags, per key, for the keys `device`, `output`, `color`. `show [KEY] [--origin]` (json
  too), `path [SCOPE]`, `validate [PATH]` (unknown key or bad value: exit 1), `generate [-o FILE] [--force]` (all keys
  commented out). A broken file is skipped with a warning by the other commands. Open: more keys (timeouts, verbosity)
  once something reads them; the three-state merge of the design doc is not done (a layer cannot set a key back to None).
- ✅ **CLI-10 `fw version` / `fw update`** (`portwright-cli/src/commands/fw.rs`, `portwright-core/src/update.rs`): `fw version`
  prints name, version, git commit (`-dirty`), profile and the API version (`--format json` too). `fw update [ELF|-]`
  (no ELF: the latest release, CLI-60) reads the old version, `device.boot.reboot(Updater)`
  (API-58), follows the dongle by its USB serial into the ROM bootloader, writes with ww_stdlib's
  `ww_boot_rom::stm32g0::write_image` (FW-100), erases, writes and verifies, waits for the firmware, reconnects by serial and prints
  old -> new; progress bar on stderr, json report. Logic in `portwright_core::update` (typed `FirmwareImage`,
  `AnyLine::update_firmware` on any wire line (CLI-66), `update_with` runs on a `Site`, USB or simulated boards).
  A board whose `device.board` reports revision A is refused before it reboots, also with `--force` or a file, and the
  message names the tag `rev-a-final` and release v0.38.0 (`check_revision`, on the mock only; bench test
  `fw_update_refuses_a_rev_a_board`). A release also needs the revision it is signed for (CLI-61).
  A firmware with the 24-hex serial gets the ROM serial from its UID. Tested on B153A (a dev PC, 21 Oct 2026):
  three updates in a row, 44.1-44.7 s each, version read back. Docs: `docs/basic/firmware_update.md`. Not done: a
  firmware that does not start (FW-45), `--wait`/timeouts flags. ^v1.0
- ✅ **CLI-11 `power status / on / off / cycle / meter / watch / totals`** (`portwright-cli/src/commands/power.rs`):
  `status` tables plug + header + meter in one read; `on` (`--allow-voltage`, `--trip`) and `off` read back `vbus`
  after the write and fail the exit code unless it ended up where asked (`On` / `Off`), covering a trip or a latched
  fault without the host needing its own copy of the guard; `cycle --off --release-sbu` (with VBUS off it says to run `pw power on` first, exit 4); `meter` one reading;
  `totals [--reset]` in mAh / mWh; `watch [--interval | --on-change | --samples]` streams `meter.reading` through
  CLT-28 observe until Ctrl-C (`--format json` is refused: use text or jsonl); `--samples` (API-39, 19 Oct 2026) prints
  every ADC sequence with its device time, `--interval` then the batch age, missed samples on stderr (mock-tested
  in `portwright-core/tests/mock.rs` `meter_reading_samples`, not yet on a board). `portwright_core::vbus` builds the mode, and `cycle`'s
  `off` time, as integer millivolts/milliamps/milliseconds (the firmware's `ww_si` has no `f32`: a float-encoded
  value sent to it doesn't decode at all, `PropertyDesFailed` / `ArgsDesFailed` — found testing on B153A, fixed
  before anything shipped with the bug). Snapshot-tested against the mock (CORE-3) and 16 Oct 2026 on B153A rev A
  without a DUT: `status`, `on`/`off` (plug VBUS actually switches, meter confirms ~16 mA draw), `cycle --off 300ms`,
  `meter`, `totals` and `totals --reset`, `watch --interval` streaming real readings, text/json/jsonl. Not tested: a
  trip or `Auto`'s current/power limits under real load (needs a DUT). ^revB
- ✅ **CLI-16 Header VBUS output with a clear warning** (`portwright-cli/src/commands/header.rs`): `header vbus on`
  always prints the present receptacle voltage (from `meter.reading`, or just the warning if the meter isn't
  implemented yet) and a warning that VBUS_SW is the computer's own VBUS, not a regulated 5 V supply; going above
  the 5.5 V default needs `--allow-voltage`, which is the explicit confirmation (as CLI-11's `power on`; no `--trip`,
  VBUS_SW's current is not measured). The warning goes to `pw`'s own stderr, so bench transcripts show it.
  `header relay on / off / status` (U101). Same warning text still needed in the GUI, Python and docs (only
  `docs/basic/switching_power.md` has it so far). Snapshot-tested against the mock and 16 Oct 2026 on B153A rev A: `vbus
  status/on/off` (the warning shows the real measured voltage), `relay status/on/off`. ^revB
- 🧪 **CLI-12 `i2c scan / read / write` and `uart`**: `pw i2c scan / read ADDR LEN [--reg BYTE] / write ADDR BYTES`
  with `--bus plug|header` and `--speed` (`portwright-cli/src/commands/i2c.rs`, snapshot-tested on the mock, book page
  `docs/basic/i2c.md`); each command takes the pins for its duration. `uart` is CLI-20. Not tested on a board.
- ✅ **CLI-13 Exit codes settled** (`portwright-cli/src/exit.rs`, `ExitCode::code` / `name`, a test pins them): 0
  success, 1 failure, 2 bad args, 3 no device, 4 device error, 5 timeout, as `docs/basic/output_and_exit_codes.md` already promised;
  `developer-notes.md` and `design/cli/index.md` ("Exit codes") follow it. A broken link is 1; a transport code
  would be 6 if scripts need it.
- ✅ **CLI-14 `--version` with git SHA and build time** (`portwright-cli/build.rs`, no extra crates): `portwright 0.20.20
  (554cf91-dirty, built 21 Oct 2026 18:53 UTC)`; `SOURCE_DATE_EPOCH` honoured, `unknown` without git. Shows `portwright`
  also when run as `pw`.
- ✅ **CLI-15 Output renderer** (`portwright-cli/src/output.rs`): commands build a typed value that implements
  `Render` (text with the theme, json, jsonl records) and hand it to `Output`, which writes the selected format;
  streams use `Output::record`. Every command that prints a result goes through it: `power`, `header`, `usb`, `uart`,
  `info`, `device`, `settings`, `fw`, `swd memtest`. json shapes and plain text are unchanged (the insta snapshots
  from before pass as they were; new ones for `settings`, `fw`, `swd memtest`, `device`).
- 🧪 **CLI-17 `swd orientation / release`** (`portwright-cli/src/commands/swd.rs`): `swd orientation [auto|normal|swapped]`
  shows or sets `plug.orientation` and reads it back (exit 1 if it didn't stick); `swd release` calls `sbu.release`
  and reads `sbu.function` back (exit 1 unless `off`); text / json. An item the firmware lacks exits 4 with "the
  device's firmware does not support this yet". Tested against the mock only (`swd::tests`, `exit::tests`). On B153A
  check: `pw swd orientation` prints `auto`; `swapped` then `normal` read back; with a probe-rs session running
  `pw swd release` ends it and prints `sbu: off`; same on a firmware whose `sbu.release` is `Unimplemented` (exit 4,
  plain message). CMSIS-DAP itself (FW-15) is not a `portwright` subcommand, probe-rs talks to it directly over USB. ^revB
- 🧪 **CLI-89 `swd port [plug|header]`** (`portwright-cli/src/commands/swd.rs`): shows or sets `swd.port` (API-83) with the
  session that runs there; text and json (`port`, `connected`, `swclk_hz`). `swd release` ends the session on the port in
  use and prints `header: uart` or `sbu: off`; `swd orientation` speaks of the plug only. Tested on the mock. To check on
  rev B: the lab `swd-over-usb-c` with four jumper wires.
- ✅ **CLI-18 `swd memtest`**: CORE-5 from the command line, `--chip` (probe-rs name), `--probe` (Portwright by
  default), `--speed` list in kHz, `--base`/`--size` (default the chip's largest RAM), `--pattern`, `--seed`,
  `--passes`, `--no-restore`; text with colour and a spinner, `json`/`jsonl`; exit 1 on any mismatch. Tested
  12 Oct 2026 on B153A + B129A (STM32G0B1), again 11 Dec 2026 with 0.32.0: 4 KiB at 1000 kHz, all patterns.

- ✅ **CLI-19 `device label / log / counters / reset-cause`**: the device contract from `pw` (API-9, API-10).
  `device label [NAME] [--notes]` gets/sets `UserInfo` name and notes. `device reset-cause [--clear]` shows
  `LastReset`'s cause, message, boot count and crash record, `--clear` forgets it. `device counters [--watch]` and
  `device log [--follow]` decode `ww_counters` / `ww_log` with the firmware's ELF found by its build id
  (`cnt_core`, `defmt-decoder`; `portwright-core/src/counters.rs`, `src/log.rs`), the same mechanism `ww counters` /
  `ww report` use; a device with nothing to decode (used words 0, no log session) needs no ELF at all. Mock: models
  `last_reset` / `boot_count` / `clear` and label notes; `counters`/`log`'s own RPCs (`read`, `frames`) still answer
  `Unimplemented` (as the real firmware does until API-10 and more counters land), so only the "nothing yet" path
  is mock-tested for those two; real decoding needs hardware and firmware that has `cnt`/defmt counters to show.
  Tested against the mock (`portwright-core/tests/mock.rs`: `reset_cause_and_clear`,
  `counters_report_with_nothing_to_decode`, `log_dump_before_the_device_ever_logged`; CLI renderers via insta
  snapshots), and 16 Oct 2026 on B153A rev A: `device label` gets and sets name/notes (text and json);
  `device reset-cause` decoded a real stored crash record (`HardFault`, boot count, crash uptime, stack dump) left
  by an earlier session's board use, and `--clear` forgot it (boot count and crash fields back to zero on the next
  read); `device log` took the "nothing yet" path (API-10 not built) with an empty log, exit 0; `device counters`
  found a non-zero build id and reached the ELF-by-build-id lookup for real, failing with the documented "no ELF
  with that build id in the cache or target/" message since no firmware ELF was cached — the happy decode path
  (ELF present) is still untested, needs a firmware build whose ELF is kept around (`cnt elf add` or `target/`) at
  test time. ^revB
- 🧪 **CLI-20 `sbu` and `uart`** (`portwright-cli/src/commands/sbu.rs`, `uart.rs`, `portwright-core/src/console.rs`,
  API-14): `sbu status / release / orientation`; `uart open [--port plug|header] [--baud] [--framing] [--until]
  [--linger] [--eol] [--allow-back-feed]` is a terminal that also works in pipes (`echo help | pw uart open`), the plug
  line from `settings.uart_plug` with the back-feed guard; `uart monitor` prints both SBU lines tagged A / B (jsonl
  with the dongle's time); `uart break [--for 250ms]`; `uart configure BAUD [8N1]`. `uart pty` is CLI-63. `uart open --format jsonl` prints one record per received line, `--format json` is refused (bench `io_streams_print_jsonl`); the book page is `docs/basic/serial_console.md`. Mock-tested
  (`portwright_bench` `booting_board_console`, `sbu::tests`, `uart::tests`). ^revB On B153A check with a board on
  the plug: `echo version | pw uart open --until '> '` in both cable orientations; Ctrl-C ends an interactive
  session and the terminal stays usable; a 1 MB pipe at 1 Mbaud through a SBU1-SBU2 jumper comes back whole;
  `uart monitor` tags each side of a link; `uart break` is seen by the target; `sbu release` ends `uart open` in
  another terminal with an error, exit 1.
- 🧪 **CLI-21 `led mode / brightness / identify`** (`portwright-cli/src/commands/led.rs`, API-9): `led mode
  [all-off|essential|normal]`, `led brightness [lowest..highest]` show or set and read back (exit 1 if it didn't
  stick), `led identify [SECONDS]` (default 5, at most 600; sent as whole ms, `Leds::identify_secs` in core). Mock-tested
  (`led::tests`). On B153A check: the three modes visibly change the LEDs and read back; brightness steps are visible
  and `lowest` is dim; `identify 3` blinks both LEDs for 3 s and returns to the mode; a second `identify` during one
  exits 4 (`Busy`); on a firmware without `leds.brightness` / `leds.identify` exit 4 with the plain message. ^revB
- 🧪 **CLI-22 `adc`, `input`, `hub`**: `adc read`, `input status / watch`, `hub status / recover` (API-12, API-13,
  API-17). `adc` needs a firmware with the feature `adc-api`, a default one since FW-99; without it the error names the feature. Done: `pw adc read [CHANNEL...]` (name or index; bare = every channel but a pin another function has) and `pw adc list`
  (`portwright-cli/src/commands/adc.rs`, `portwright_core::adc`), the mock serves every channel in every scene
  (`portwright_mock/src/server.rs`), book transcripts `docs/generated/basic/gpio_adc/adc.txt`, `all.txt`, `pins.txt`. `vbus_plug`
  is FW-99. On B153A check: `vbus_in` and
  `current` match a bench meter, `vdda` is about 3.3 V, `temperature` is near room temperature, `h0`
  follows a wire to 3.3 V (the first read takes a few ms longer), `sbu1` follows a wire and exits 4 in use while
  `pw gpio` has SBU1. Rev B parts not tested on hardware. `pw hub status` / `recover` (`portwright-cli/src/commands/hub.rs`, insta snapshots against the mock, book transcript `docs/generated/basic/hub/status.txt`, check list under API-17). `pw input status` / `watch` (`portwright-cli/src/commands/input.rs`, tests on the mock): check list under API-13.
- 🧪 **CLI-23 `debug`**: pins by net name or port pin, boot-state diff, hub registers, UCPD, register reads (API-18).
  ^revB Done: `pw debug pin get|set|af PIN`, `pins [--boot] [--diff]`, `hub read|write`, `ucpd [1|2] [--role]`,
  `reg ADDR [N]` (`portwright-cli/src/commands/debug.rs`, net-name completion), decode and reset diff in
  `portwright_core::debug`, insta snapshots against the mock; refusals exit 4 with the firmware's reason. Net names
  are the B153B's (`portwright_core::nets`); a name not on it exits 2, a board of another revision is refused. Docs `docs/advanced/swd.md`. Not run against a board yet (API-18's check list).
- 💡 **CLI-24 `pw top`**: one live screen of every observed level.
- 🚧 **CLI-25 `pw cc` and `pw pd`**: `cc status` (role and Type-C current on both sides), `cc plug --role
  source|sink|off|auto` (API-24); `pd request V | watch | last` and `pd caps --port receptacle` on the receptacle side
  (API-23). Labs `who-feeds-whom`, `charger-inspector`.
  - 🧪 `pw pd caps [--wait 10s]`: the offers of a charger on the plug as a table or JSON (`portwright-cli/src/commands/pd.rs`,
    `portwright_core::pd::Charger`). Tested on the mock; the checks for a board are under API-24.
- 🧪 **CLI-26 `pw usb cycle`**: `--off DURATION` (500 ms, at most 60 s), `--with-power` (data and VBUS together, a
  real unplug), `--wait VID:PID` with `--timeout` (5 s): waits until the OS lists the device again, prints the time
  it took, exit code 5 when it doesn't; exit 1 when `--with-power` leaves VBUS other than on. The dongle times the
  off period (API-67); the wait is `Dongle::usb_cycle` in `portwright-core/src/usb.rs` (nusb hotplug watch from
  before the cycle, only a new device id counts). Command in `portwright-cli/src/commands/usb.rs`, Python
  `pw.usb.cycle(off, with_power, wait_for, timeout)` (raises `Timeout`). Mock scenes list the booting board's USB
  device (`1209:0001`) after its boot and enumeration; book page `docs/basic/usb_data.md` with generated
  transcripts. Not run on a board. Check on B153A with a USB device on the plug (Linux): `--wait` reports a
  plausible time, `--with-power` restarts the device, a wrong VID:PID exits 5, Windows and macOS hotplug events.
  Lab `usb-unplug`.
- 💡 **CLI-27 `pw input on press|release|long-press|switch -- CMD`**: runs a host command on a button or switch
  event while it runs, prints each event and the command's exit code (API-13). Lab `button-shortcut`.
- 💡 **CLI-28 Power direction**: `pw power meter` / `watch` show `→ DUT` / `← DUT` next to the signed current, json
  gets `"direction"`. Lab `who-feeds-whom`.
- 💡 **CLI-29 `pw power log | plot | record`**: `log FILE --interval --for` (append, backfill from FW-29 after a
  sleep, `--summary`), `plot FILE -o PNG` (a log file drawn to an image; the live view is CLI-56), `record --rate --for --trigger`
  (API-26). Labs `overnight-log`, `inrush`.
- 💡 **CLI-30 `pw power zero` and `meter --average DURATION`** with min / max and the error (API-25). Labs
  `standby-current`, `cable-check`.
- 💡 **CLI-31 `pw cable info`**: the receptacle cable's e-marker (API-27). Lab `cable-check`.
- 💡 **CLI-32 `pw power on --report`**: peak current, time to settle and the settled current after switching on,
  from the meter's readings around the switch (API-12; finer with API-26). Lab `safe-first-power-on`.
- 💡 **CLI-33 `pw watchdog`**: host side `--check CMD --every --misses --off` (cycle the DUT when a check keeps
  failing, jsonl log of checks and cycles), and `watchdog device --pin | --uart --timeout --grace` to arm FW-31.
  Lab `hung-board`.
- 🧪 **CLI-34 `pw power measure -- CMD`** (`portwright-cli/src/commands/power.rs`, `Meter::begin_measurement` /
  `measure_for` in `portwright-core/src/levels.rs`): meters the span of a command, or `--for DURATION` of the meter's
  clock: time, energy, charge, peak, mean current and power from the totals, which it zeroes first. `--repeat N`
  prints each run and their mean; the command's exit code is `pw`'s (`ExitCode::Command`), its stdout goes to stderr;
  text and json (`runs` and `mean`, SI units). Python: `meter.measure(duration)` and `with meter.measuring() as m`,
  `Totals.mean_current` / `mean_power`. Mock-tested (`portwright_bench/tests/it/main.rs`, `portwright-py/tests/test_mock.py`);
  the book page `docs/advanced/energy_per_operation.md` has the transcripts. Not run on a board. Labs
  `energy-per-operation`, `ci-runner`.
- 🧪 **CLI-35 `pw uart expect PATTERN`** (`portwright-cli/src/commands/uart.rs`, `portwright-core/src/console/expect.rs`):
  waits for a received line that contains PATTERN (`--regex`: a regular expression), with `--timeout` (30 s),
  `--fail-on PATTERN` (repeatable), `--log FILE` and `--power-cycle [OFF]` (cuts VBUS once the UART listens, so the boot
  log is not missed); exit 0 / 1 (`--fail-on`) / 5 (timeout). Core `console::Console` (CORE-9) shares its matching.
  Mock-tested (`expect::tests`, core `expect_waits_for_boot_log_lines`, bench `booting_board_expect`); transcripts on
  `docs/basic/serial_console.md`, a section each on `power_cut_tests.md` and `ci_runner.md`. Not run on a board. Python
  `console.expect()` of `uart.plug.open()` shares the matching (CORE-9). Labs `power-cut-test`, `ci-runner`.
- 🧪 **CLI-36 `pw each PATTERN -- COMMAND`** and `device list --tree`: `each` runs one command on every dongle whose
  label matches a glob (`*`, `?`, any case), in parallel, a result line each (`--full` for the whole output, json /
  jsonl a record each), exit 1 if any run failed, 3 when no label matches (`portwright-cli/src/commands/each.rs`,
  `portwright-core/src/device.rs` `match_labels`, `tree`). `--tree` shows dongles by bus, hub and port. Tested on
  the mock with three dongles (`portwright_bench/tests/it/main.rs` `each_*`); book page `docs/basic/several_dongles.md`
  (transcripts from `book_output_several_dongles`). Check on hardware: two dongles behind one hub, `pw each '*' --
  led blink` blinks both, and `device list --tree` shows the hub and ports as `lsusb -t` does. Lab `test-farm`.
- 💡 **CLI-37 `pw seq load | run | result`**: sequences (FW-33) from a TOML file, run now or standalone, results as
  csv / json. Lab `voltage-sweep`.
- 🐛 **CLI-38 `pw trace record | view`** (`portwright-cli/src/commands/trace.rs`, `portwright-core/src/trace/`): the
  console on the plug or header UART and the meter on the dongle's clock (rx chunks and FW-75 observe times), one jsonl
  file. `record --for` (device time) or until Ctrl-C, `--power-cycle`, every meter sample by default (20 ms readings
  with a warning on a firmware without samples), `--every` for long runs. `view` prints the current of each line's
  span (mean, peak, charge, a span before the first line), as json / jsonl, or `--html` as one self-contained page.
  Tested on the mock scene `sensor-node` (`trace_record_and_view`, `trace_puts_console_and_meter_on_one_clock`);
  book page `docs/advanced/logs_and_current.md`. Still to do: the RTT / defmt source with `--elf` (FW-34). Lab `logs-and-current`.
  Tested on B153A rev A with the NUCLEO-G0B1RE target `fw/console_target` on the plug UART at 115200 Bd, powered from
  plug VBUS (11 Dec 2026): 10 s, 10 lines, 15981 readings. Each line's span is 996.7 to 1000 ms. Busy spans have
  means of 45.7 to 46.8 mA and idle spans 39.7 to 40.6 mA, a step of about 6 mA. A recording could end early or
  without lines (CLI-74, fixed).
- 🧪 **CLI-74 `pw trace record` can start at a stale meter sample**: the first meter batch after `record` subscribes can
  carry samples taken long before, left from an earlier observation of `meter.reading`. The trace starts there, so
  the first live console line is already past `--for`. Seen on B153A rev A: a 5 s recording ended after 9.3 ms of
  device time with no lines, and a 10 s one recorded 0 lines and 11878 readings. A recording that follows another
  one within seconds starts right.
  Fix: `record` reads the dongle's clock (`clock.now`, `Device::now` in `portwright-core/src/levels.rs`) after the
  console opens and before the meter subscribes. The trace starts there: `RecordOptions::start` and `Clock` in
  `portwright-core/src/trace/record.rs` leave out older events, and `--for` counts from it. The header keeps it as
  `start_s`, so `trace view` counts from the same zero (`Trace::start_s`). Chosen over a firmware that drops old
  rows: it covers every way a row can go stale, works with firmware already on boards (`clock.now` since API-57),
  and needs no change in WireWeaver's generated observe code, where the stale rows come from: a `Samples` level
  keeps its half-filled batch after its observer goes, until a poll runs again. Replaces the lines held for the
  meter's first reading. Mock test `trace_after_an_earlier_observation_starts_at_its_own_start`
  (`portwright-core/tests/mock.rs`) fails without the fix. Not yet on a board.
- ✅ **CLI-76 `pw trace record --for` ends on both streams**: the recording ended at the first event past the span
  on either stream. A line past the end cut the readings still in a later meter batch; a reading past the end cut a
  line taken first. Which stream the host took first depended on scheduling, so on a loaded machine the book's
  sensor-node trace had 15 readings or the last line fewer. Now a line past the end closes the console and the meter
  is read on until it passes the end too; a reading past the end takes the lines already queued, then ends
  (`portwright-core/src/trace/record.rs`). Unit test `either_stream_first_gives_the_same_trace`; 60 of 60 book
  runs pass under load, where 10 of 48 failed before. Mock only, not tested on a board.
- 🧪 **CLI-77 `pw vio status | set`**: VIO, the level of the plug SBU lines and H1..H3 (FW-81, API-74): `status`
  prints the level and the range the board takes, `set 1.8` / `1800mV` sets it and waits for it, `set 0` switches it
  off (`portwright-cli/src/commands/vio.rs`,
  `--format json` with `level_v`, `min_v`, `max_v`). Outside the range, or any level but 3.3 V while the firmware does not
  set VIO, exits 4. A command on the SBU lines that meets VIO off
  names `pw vio set 3.3` (`exit.rs`). Snapshot tests on the mock; not run against a board.
- 🧪 **CLI-85 `pw vio detect`**: measures the target's level and sets VIO to it (FW-109, API-79); prints the level or why
  there is none, and VIO after it; exit 1 without a level (`portwright-cli/src/commands/vio.rs`). `--format json` has
  `target.state`, `level_v`, `sbu1_v`, `sbu2_v`. `pw vio status` shows the last measurement. `pw uart open`, `expect`
  and `pty` warn on stderr while the target is below VIO and nothing is sent. Not run against a board: the steps are
  at FW-109.
- 💡 **CLI-39 `pw call PATH ARGS`**: dynamic call of any firmware item (CORE-11), json in and out. Lab
  `own-api-method`.
- 💡 **CLI-40 `pw probe pins` and `pw uart detect`**: measure each plug pin floating / with a weak pull-up / with a
  weak pull-down and name what it sees (CC role, idle UART, pull-ups); try common baud rates on a toggling line
  until text is readable. Lab `explore-an-accessory`.
- 🧪 **CLI-41 `pw can open | dump | send | status | recover | close`** (`portwright-cli/src/commands/can.rs`, API-31): frames
  as `cansend` and `candump -L` write them. Python `pw.can` and the python-can interface `portwright`
  (`portwright-py/src/can.rs`, `python/portwright/python_can.py`). On the standard firmware both name the
  switch to lab (CORE-37). Book page `docs/advanced/can.md`. Not run on a board, the
  checks are FW-36's. Lab `can-on-the-plug`.
- 🧪 **CLI-93 `pw fw update --variant standard|lab`** (`portwright-cli/src/commands/fw.rs`, FW-123): an update keeps the variant
  the dongle runs; `--variant` switches it, says what is gained and lost, and asks once, also for `--all`. `--yes` answers;
  without a terminal and without it the command exits 2. A file of the other variant is refused without `--variant`.
  `pw fw first-flash` takes `--variant`, else it says that it writes standard. `pw info` and `pw fw version` show the
  variant. Tests `portwright_bench/tests/it/variants.rs`; book page `docs/advanced/variants.md`. Not run on a board.
- 💡 **CLI-91 `pw can open --socketcan`**: the port as a network interface `can0` on Linux, for the usual tools
  (CLI-41).
- 💡 **CLI-42 `pw la capture`** (FW-37): channels, rate, trigger, pre-trigger, sigrok `.sr` output for PulseView.
  Lab `logic-analyzer`.
- 💡 **CLI-43 `pw soak`**: a weighted random sequence of events (power cycle, USB cycle, pulse, idle) from a TOML
  file with a check after each, `--seed`, `--for`; `soak report`, `soak replay --from N`. Lab `soak-test`.
- 💡 **CLI-44 `pw pd scenarios list | run`** (API-30): spec-conformant source scenarios against a DUT's PD sink, an
  HTML report. Lab `pd-edge-cases`.
- 🧪 **CLI-45 `pw sbu usb status / on / off`** (`portwright-cli/src/commands/sbu.rs`): the SBU pair to hub port 4
  (`sbu.route_usb`, API-14); `sbu status` names it `usb`. `off` leaves another function's lines alone. Not run on a
  board: a USB device on the plug's SBU lines enumerates after `on` and is gone after `off`. Lab `usb-over-sbu`.
- 💡 **CLI-46 `pw clients`**: who is connected (USB through the server, NCM), what they observe and which leases they
  hold (API-33). Lab `many-clients`.
- ✅ **CLI-47 `pw settings show / set KEY VALUE / reset`** (`portwright-cli/src/commands/settings.rs`, API-19):
  `show` prints every setting (text/json/jsonl); `set` changes one: `plug_vbus_at_boot off|on [--max-voltage
  V]|auto --trip A [--max-voltage V]` (reuses `portwright_core::vbus`, as `pw power on`), `button_action
  off|toggle-vbus|cycle-vbus|toggle-data`, `meter_window DURATION` (0.8 ms..=14.3 ms, one ADC DMA half buffer, FW-3; e.g. `10ms`), `meter_deadband
  VOLT,AMPERE` (e.g. `20mV,10mA`) or `--voltage`/`--current`, `uart_plug "BAUD BITSPARITYSTOP"` (e.g. `"115200
  8N1"`, read-modify-write: only baud/bits/parity/stop change, the rest of `UartConfig` stays),
  `vio_at_boot off|LEVEL` (e.g. `1.8V`, FW-110; mock only); `reset` calls
  `settings.reset` with no confirmation, printing what it resets first (every setting and the label; factory data
  stays). `KEY` is a `ValueEnum` (snake_case, one line of help each) for live shell completion (CLI quality rule).
  A write's `CommonError::Fault` (the flash write failed / a newer firmware's record / a record too big) reads as
  a sentence (`portwright_core::Error::fault_note`, CORE-1), not just "Hardware fault 0x1"; the mock's
  `settings_fault` simulates all three for tests. The design doc's `reset --factory` isn't in the `Settings` API
  (API-19) and so isn't a flag here. Tested against the mock (`portwright-core/tests/mock.rs`'s `settings` test,
  `portwright-cli/src/commands/settings.rs`'s unit/insta tests); not yet on hardware (API-19's flash store is
  built in session `ww-latest`).
 Tested 19 Oct 2026 on B153A: show, set of every key (a too-long `meter_window` refused with the device's message), reset (label and settings to defaults).
- ✅ **CLI-48 `Broken pipe` when stdout closes early** (fixed 21 Oct 2026, `exit::is_broken_pipe`: ends quietly with exit 0; checked on B153A with `pw power status | head -1`). Was: `pw power status | head -2` prints `portwright: error: Broken pipe (os error 32)` on stderr; a closed stdout should end the command quietly (exit 0 or the usual SIGPIPE status), as other CLIs do.
- ✅ **CLI-49 Live shell completion** (`portwright-cli/src/completion.rs`, clap_complete `unstable-dynamic`): bash, zsh
  and fish (and elvish, powershell) call back into the binary. `--device` and `device select` offer the connected
  dongles (serial and USB path, label as help, 2 s limit), `fw update` / `--elf` ELF files, `uart configure` baud rates
  and framings, the rest comes from clap with the doc comments as help (commands, flags, setting names, enum values).
  `pw completions --install [SHELL]` writes `portwright` and `pw` into the per-user directories, `just install` calls it.
  Not done: `settings set KEY VALUE` values by key, `swd memtest --chip` (probe-rs chip names) and `--probe`, gpio pin
  names once CLI-5 is real. Checked in fish and by hand on a dev PC; bash and zsh scripts generated, not run.
- ✅ **CLI-50 `just install` / `just deploy`** (`justfile`): `cargo install --path portwright-cli --locked`, `pw` as a link
  to the same executable in the cargo bin directory (not a second `[[bin]]`), completions; `deploy` refuses on local
  changes, pulls `--ff-only`, `deps-pull`, installs and checks `--version` against HEAD.
- ✅ **CLI-51 Colour in text output** (`portwright-cli/src/theme.rs`, `Theme`: key, heading, ok, warn, bad, value,
  dim; `Painted` pads the visible text): every text renderer takes the theme, coloured per `--color`, `NO_COLOR`,
  `TERM=dumb` and whether stdout is a terminal, 24-bit or 16 colours per the terminal; json / jsonl stay plain.
  `swd memtest`'s private `Paint` is gone. Checked in the snapshot tests (plain) and by the unit test of `Painted`;
  the colours themselves on a terminal not looked at yet. Every command's text and stderr messages have roles, and no
  command writes escape codes of its own: `portwright_bench/tests/it/one_output.rs` checks that colour only adds codes
  to the plain text, `portwright-cli/tests/it/one_output.rs` that nothing writes past the host.
- ✅ **CLI-52 Errors under `--format json`** (`portwright-cli/src/output.rs`, `report_error` / `error_json`): text keeps
  `portwright: error: ...`; json and jsonl write `{"error":{"exit","code","message","kind?"}}` as one line on stderr
  (stdout stays data), `exit` the exit code's name (CLI-13), `kind` the dongle's error kind. Documented in
  `docs/basic/output_and_exit_codes.md` and `design/cli/index.md` ("Errors under json"). Unit-tested; no hardware involved.
  Notes and warnings go the same way (`portwright-cli/src/messages.rs`): `portwright: ...` in text,
  `{"note"|"next"|"warning": ...}` in json, silenced by `-q` except for lost data (`warn_loss`). `print!` and
  `eprintln!` in the library are lint errors.
- 🧪 **CLI-53 Progress for the other slow commands** (`output::Spinner`, on stderr, hidden with `-q` or when stderr
  is not a terminal; `Output::with_spinner` clears it around each record and counts them): `power cycle --off` of
  1 s or more counts down ("plug VBUS off, back on in 3.2 s"), `device log --follow` ("following the device log, 12
  lines"), `device counters --watch` ("reading the counters every 1000 ms, 3 snapshots"); `swd memtest` uses the same
  spinner. Built and unit-tested, not run against a board: on B153A check `pw power cycle --off 5s` (countdown, then
  the usual `plug vbus: on` line, nothing left on the terminal), `pw device log --follow` while pressing the button
  (lines print above the spinner, the count goes up), `pw device counters --watch -f jsonl` (spinner on stderr, clean
  jsonl when piped: `| cat` shows no spinner), `pw swd memtest` (spinner per pattern as before).
- 🐛 **CLI-54 Argument checks inside commands exit 1, not 2**: clap's usage errors exit 2 (`bad_args`), but a
  value a command checks itself (`settings set ... auto` without `--trip`, `power watch -f json`, a bad `uart_plug`
  value, `power plot` outside a terminal) bails with a plain anyhow error and exits 1 (`failure`). A typed usage error mapped to `ExitCode::BadArgs`
  would fix it; it changes those exit codes, so it needs a CHANGELOG entry. `docs/basic/output_and_exit_codes.md` says so for now.
- 🧪 **CLI-55 `pw pd log`, both ports decoded (API-30, CORE-14)**: `pd log --follow|--for S [-o FILE]
  [--restart]` prints the root `pd_log` stream (FW-58) as text or JSON lines: device time, computer time (UTC, from the
  clock sync), `portwright.plug` or `portwright.host`, direction, SOP, outcome, name, raw bytes, then the content. `-o
  FILE` gets the messages as JSON lines; attach, detach, VBUS and Cable Reset only go to the screen. Either `--follow` or
  `--for` is required, never both, so the command always says when it stops. Ctrl-C during `--restart` still starts
  the source again, and a restart that fails half way says that the source is off. An active `sender_response`
  override is noted on stderr once at the start. The clocks are compared at the start and every 30 s. Tested on the mock
  (`portwright-cli/src/commands/pd.rs`, `portwright_bench/tests/it/pd_log.rs`). The version before the decoder ran on
  B153A (2 Nov 2026, firmware a388fa4) with the ZY12PDN; this one has not run on a board, the steps are in CORE-14.
- ✅ **CLI-56 `pw power plot`, live charts in the terminal** (`portwright-cli/src/commands/power_plot.rs`,
  `portwright-core/src/meter_trace.rs`): current and power stacked as braille line charts (ratatui), each
  titled with the last value and the window's min / max / mean; VBUS is a number on the top line until `v` adds its
  chart. The time axis follows the host clock in whole braille dots, and readings sit at the device's timestamps
  put on the host clock (`ClockMap`: the least-delayed of the last 64 updates), so the trace scrolls evenly
  instead of each dot jittering with USB delivery. All charts pad their y labels to one width, so they share one dot
  grid and step together. Every y axis fits the window's data with 1-2-5
  ticks and picks its prefix from the range, so a 15 mA standby reads in mA and a 2 A load in A; a minimum span
  per quantity (50 mV, 2 mA, 10 mW) keeps the last digit's noise from filling the chart. `--window` (100 ms to 1 h,
  default 30 s), `--interval` (default 100 ms), `--on-change` and `--samples` as `power watch`; keys: `s` / `S`
  step the rate faster / slower through 1 s, 500, 200, 100, 50, 20, 10 ms (no shorter than the device's
  `meter_window`, read at start), then every sample, wrapping round (a firmware without `meter-samples` says so on
  the top line and the step is skipped from then on); each step scales the window by the same factor, so the
  screen keeps about as many readings (30 s at 100 ms becomes 3 s at 10 ms), `v` VBUS chart, space pauses, `+` / `-` halve or double the window, `q` / Esc / Ctrl-C quit. The header line counts missed, dropped and
  malformed updates and shows a link drop. Long windows of samples are drawn as a min / max envelope per column,
  so spikes stay visible. Refuses a stdout that is not a terminal and `--format json|jsonl` (pointing to `power
  watch --format jsonl`). Recorded for the book (a bench `Tap` that is a terminal), it draws an 80x24 screen
  on mock time for `TapTerminal::view_for`, without keys. The model (`MeterTrace`, `Axis`, `format_value`) is in
  core for the GUI's meter tab.
  Unit tests, screen snapshots on ratatui's test backend, mock tests (readings and samples) and binary tests.
  Tested on B153A (2 Dec 2026, firmware 486aacb, an rM2 as DUT): 10 s window at 100 ms showing 106-108 mA steps
  and a 269 mA spike, `q` exits and restores the terminal; `s` stepped 100 → 50 → 20 → 10 ms with nothing missed,
  then noted the missing samples and wrapped to 1 s. `--samples` not on a board: the default firmware lacks
  `meter-samples` (FW-65) and the command says so before drawing, exit 4. ^v1.0
- ✅ **CLI-81 `pw power plot` chart titles bold, not bold and dim** (`portwright-cli/src/commands/power_plot.rs`):
  the title sits on the chart's dim border and took its DIM, so a terminal with one intensity showed the live value
  half bold, half faint (seen in the first_hour recording). The title's area now drops DIM; only the statistics are
  dim. Unit test on ratatui's test backend.
- 🧪 **CLI-57 `pw` in-process and on a mock scene** (`portwright-cli/src/host.rs`, `portwright_cli::run`): the
  binary runs `run(args, &Host::process())`; a test runs several command lines on `Host::isolated(devices)`, with
  stdout and stderr in buffers, no config files or environment, against one mock, so state carries from line to
  line. A build with `--features mock` lists a scene mock for `PORTWRIGHT_MOCK=phone|booting-board|i2c-sensor`
  (CORE-17); an unknown name exits 3 with the list. `portwright_bench` (test-only crate) builds on it:
  `Bench::new(scene).transcript(lines)` starts each line at a fixed scene time, 2 s after the host's last output,
  so a transcript is the same on every run; its tests drive each scene through `pw` (insta snapshots, two benches
  compared), binary tests cover `PORTWRIGHT_MOCK`. Mock only, no board needed.
- 🧪 **CLI-58 `pw power watch --count N`**: stops after N readings (or samples with `--samples`). Each line is
  stamped with the device's time since the first reading (FW-75), the host clock only for a firmware that sends
  none. Bench tests on the mock; not yet run on a board.
- 🧪 **CLI-64 `fw update` panic at exit**: after `pw fw update` from the latest release (B153A, 9 Dec 2026, dev build to
  0.28.0) stderr got `thread 'tokio-rt-worker' panicked at tokio-1.54.1/src/runtime/time/entry.rs:534:9: A Tokio 1.x
  context was found, but it is being shutdown.`, exit 0. Cause: `disconnect().asynch()` of wire_weaver_client returned when the device was released but only aborted the connection's clock steering task, which then ended on the runtime's own schedule, possibly during its shutdown, where
  a timer poll panics. Fixed in wire_weaver (branch `s/09dec2026-fix-fw-update-panic`, test
  `prepared_disconnect::tests`); portwright has it since the lock bump to wire_weaver 651a99bb. Mock test `portwright-core/tests/update_runtime.rs` (cannot fail without the fix: the mock has no USB timers).
  Not yet
  re-run on a board. Open: `pw fw version` right after an update in a network-less namespace once exited 5
  `timed out: FirmwareInfo::FIRMWARE`, 3 repeats were fine; a separate process after the update finished, so not this
  cause; not reproduced, probably the new firmware still booting. Watch for it.
- ✅ **CLI-66 Firmware update on any wire line** (`portwright-core/src/any_line.rs`, `update.rs`): `fw update`,
  `fw version` and `fw write` connect through WireWeaver's dynamic client (`AnyLine`), which takes a firmware on any
  `portwright_api` wire line, and call the device contract by path. These items never change shape, or a `pw` on
  another line can no longer update the firmware:
  - `device.firmware.FIRMWARE`, `device.uid.IDS` and `device.boot.reboot(Updater)`;
  - `device.boot_page` (FW-104): without it an update is refused;
  - `device.board.BOARD` where the firmware has it;
  - the introspection data, which the dynamic client reads first (`introspect` in `fw/portwright/src/ww/mod.rs`).

  After the write the dongle is reopened with this host's client on this host's line and with the dynamic one on any
  other, whose version is the update's result, not an error. The read is tried again for as long as the ROM's wait
  for the firmware (`Timeouts::to_app`). Every other command gives `Error::Mismatch` (exit 4) for an older and for a
  newer line and says which side to update, from the client's typed refusal (`portwright-core/src/mismatch.rs`). `fw
  version` and `device list` name an older line and `pw fw update`. Mock tests: `portwright_api_update` (test-only)
  has an API root on the line before and one on the line after this host's, with the items above only;
  `MockDevice::start_other_line` serves either until an update brings the mock to this line
  (`mock_on_the_line_before_is_updated_to_this_line`, `mock_on_the_line_after_is_updated_to_this_line`, bench
  `fw_update_brings_another_line_to_this_line`). Tested on B153A rev A (9 Dec 2026, 6bf9f25): this line to 0.29.0
  (wire w2.2) and back, both exit 0 with the old and the new version. Not for a firmware up to 0.40.0: WireWeaver's
  own protocol changed (FW-105, FW-125). No client reaches such a firmware, so `pw` and Python name the boot button and
  `pw fw first-flash`; a firmware with a newer protocol asks for a newer `pw` or package. Tests per case:
  `portwright-core/tests/mock/mismatch.rs`, bench `another_protocol_says_what_to_update`.
- 🧪 **CLI-72 `pw sbu pullups status / on / off`** (`portwright-cli/src/commands/sbu.rs`): the switched pull-ups to the
  SBU level over `sbu.pullups` (API-14), for an I2C target without its own; reads them back after a switch (exit 1 when
  they did not change); an SWD session refuses them (exit 4); `sbu release` switches them off. Mock-tested
  (`pullups_refused_during_swd`, bench `sbu_pullups_switch_and_release`), shown on the I2C page. ^revB On B153A
  check: `pw sbu pullups on` with nothing on the plug, both SBU lines at V_SBU on a meter; off, both float. Rev B:
  2.2 kΩ to VIO, switched by the I/O expander; the mock's plug I2C lines idle high only with them or the target's own
  (`plug_i2c_lines_need_pull_ups`).
- ✅ **CLI-67 Hint for an item a lean build leaves out**: an `adc` or `debug` item answering `Unimplemented`
  (FW-78) names the cargo feature to build with and no longer ends with "update the firmware once a release has it",
  which no release would change (`portwright-cli/src/exit.rs`, test `lean_build_items_name_their_feature`).
- 🧪 **CLI-63 `pw uart pty`** (`portwright-cli/src/commands/uart.rs`, `portwright-core/src/console/pty.rs`): the plug
  or header UART as a raw pseudo-terminal for tools that want a tty (picocom, pyserial); prints the path (or the
  `--link` symlink), runs until Ctrl-C or `--for`, counts bytes dropped while nothing reads the pty. Unix only.
  Mock-tested (`pty_round_trip_through_the_header_loopback`, bench `uart_pty_names_its_path`). ^revB On B153A check:
  `pw uart pty --link /tmp/dut` and `picocom /tmp/dut` against a board's shell on the plug, both orientations; a
  1 MB file written to the pty through a SBU1-SBU2 jumper comes back whole; closing and reopening picocom keeps
  the pty.
- 🧪 **CLI-60 `fw update` from the latest release** (`portwright-core/src/release.rs`,
  `portwright-cli/src/commands/fw.rs`): `fw update` without ELF asks GitHub for the latest release of
  `vhrdtech/portwright`, downloads `portwright-fw-VARIANT-X.Y.Z.elf` of the variant that runs (PKG-22) and its `.sha256` (PKG-14), and writes nothing unless
  the SHA-256 matches. A dongle already on that release is skipped (`--force` writes it anyway). `--all` updates
  every listed dongle in turn, one line each (json: an array), keeps going after a failure and exits with the first
  failure's code. `fw version` adds a `latest` line (json `latest`, or `null` and `latest_error`); offline it says
  it could not check and exits 0. Every ELF, also a local one, must lie inside the 512 KiB flash. Trust: TLS to
  GitHub (rustls with ring, webpki roots, HTTPS only, redirects included) and a repository pinned in the code, plus the
  checksum, which catches a corrupt or truncated download but not a forged release; the signature does (CLI-61). The
  firmware reports the repository's version (`fw/portwright/build.rs`), so it compares with the release tag. Mock:
  the in-process dongle updates through a simulated ROM (`portwright_core::mock::rom`), `MockReleases` serves
  releases, offline and a corrupt image; bench tests and book transcripts (`docs/basic/firmware_update.md`, trust in
  `design/packaging/index.md`). Hardware check list, not done yet:
  `pw fw update` on B153A from a published release; `pw fw update --all` with two dongles; `pw fw version` with
  the network off; a release whose `.sha256` was edited is refused with nothing written.
  Tested 9 Dec 2026 on B153A (CLI built from main 0.28.0): `fw update` from a dev build (API 0.9.0, fw 0.1.1) to the
  published v0.28.0 (281316 bytes, 30.1 s, SHA-256 matched); `fw version` online says `up to date`, with the network off
  (`unshare -rn`) says `could not check`, exit 0, json `latest: null` with `latest_error`; a second `fw update`
  says `up to date`, `--force` rewrites it. Still to do: `--all` with two dongles, an edited `.sha256`. Bugs: CLI-64.
- 🧪 **CLI-82 `fw first-flash` and `fw boot-button`: a blank board over USB, no probe** (`portwright-cli/src/commands/fw.rs`,
  `portwright-core/src/first_flash.rs`, chip rules in ww_stdlib's `ww_boot_rom::stm32g0`, STD-147): finds the one board
  in the ROM bootloader (`0483:df11`; several: `--device` serial or path, never guessed), checks chip and RDP level 0,
  writes the latest release (as CLI-60) or an ELF with its first doubleword last, verifies, sets `nBOOT_SEL` = 0
  (`--no-boot-button` skips it), starts the firmware and connects. `fw boot-button` does the option later, on a
  running dongle, with the same code. The option bytes are written at most once per run, after the verify, only when
  the bit is wrong, as read but for that bit; then read back through the ROM. No answer after the write: exit 5,
  nothing repeated.
  Risk that stays: any option change erases and reprograms all options, and a power loss in those milliseconds "might
  permanently lock the device" (RM0444 3.4.2, ES0548 2.2.9). A line on stderr says to keep the board plugged in. A cut
  within the ~0.1 ms of the first doubleword's own programming can leave it torn: the boot button is not set then.
  Tested on the simulated ROM (`ww_boot_rom::sim`): a power cut and a lost link at every request of the image and the
  option write, then a second run; protected and foreign chips refused untouched; bench transcripts in the book.
  Not run on any chip or board. At rev B bring-up (MCU-1, MCU-2 of `verify_b153b.md`): (1) `pw fw first-flash` on a
  blank board; (2) the 128-byte option write at 0x1FFF7800 on a real G0B1 ROM, which does not list the option bytes
  among its DFU settings; (3) whether the ROM resets by itself after it; (4) the button held at power-on gives
  `0483:df11`, the slide switch alone does not. `fw boot-button` refuses a rev A board: its
  slide switch puts Q204 near its threshold (`hw_b153a.md`), so the option could start the ROM. `fw first-flash`
  cannot: the ROM does not know the revision.
- 🧪 **CLI-86 `pw power calibrate point | show | write`** (`portwright-cli/src/commands/power_calibrate.rs`, the fit in
  `portwright-core/src/meter_calibration.rs`): points of a board against a reference meter in a JSON lines file, the
  constants that fit them with the error left per point, stored in the board they are from (FW-9). A calibrated board
  can be measured again: the constants in use are taken out of its readings. A file is refused when a point is left
  more than 20 mV or 20 mA off; points at 5 V alone, and values from a single point, give warnings. Not run on a
  board: steps at FW-9.
- 🧪 **CLI-87 `power on` and `cycle` report a trip** (`portwright-core/src/power_on.rs`, `Plug::switch_on` and
  `cycle_judged`; also Python's `power.on()` and `cycle()`): they answered with the state right after the edge, so a trip
  milliseconds later was missed. They follow the meter samples for the trip delay (FW-114) and 75 ms more, then read
  the state; a trip prints its reason and the peak, exit 1. `pulse` answers at once, as before. The samples of a cycle start after
  its on edge, so a peak they missed is left out. Not run on a board: `pw power on --trip 0.3` into a board that peaks
  above it prints the trip, 20 times out of 20.
- 🧪 **CLI-61 Signed firmware releases** (`portwright-core/src/signature.rs`, `release.rs`, `just release-sign
  VERSION`: `xtask/src/release_flow.rs`, `deploy/release-keys/`; threats, reasons and the maintainer's steps in
  `design/packaging/index.md`): `fw update` and `fw first-flash` write a downloaded image only with a minisign
  signature of a key in `RELEASE_KEYS`, whose signed comment names file, version, board and revision. Several keys are
  accepted, so a key can be changed. The secret key is never on GitHub: the maintainer builds and signs, CI does not.
  A local ELF is written unsigned, stderr says so. A dongle newer than the latest release is left alone without
  `--force`. Only Ed25519 keys are accepted. The ELF holds its own version (`portwright_boot::image::version_record`),
  compared with the release when it is signed and when it is downloaded. A release is refused on a board that reports
  another revision than the signed one, or none, also with `--force`; today's firmware reports a constant. `pw` warns
  when the latest release is older than itself. `just fw-check TAG` checks the uploaded files before the release is
  published. `release-sign` runs the whole way at the terminal: frames where a person must act, a `*` per typed
  character, three tries, steps with their duration. `RELEASE_KEYS` holds the key `2027` and the next one, `spare`
  (made 23 Dec 2026). Tests make a key for each run. v0.40.0 is
  the first signed release, published 23 Dec 2026 with the earlier recipes; its files pass `fw-check` and stock
  `minisign -V -H`. `release-sign` ran whole with a throw-away key and a stand-in for `gh`. To do: a release with it; on
  a rev B board: `pw fw update` takes a release, and refuses it with nothing written after its `.minisig` was replaced
  by an older release's.
- 💡 **CLI-71 Commands register themselves**: each command group registers its clap subcommand and its dispatch in its
  own module (inventory, clap's builder API) instead of the central `Command` enum in `cli.rs` and the match in
  `commands/mod.rs`; help, completion, and the reference pages read the same registry, and a test checks the
  registered commands against the expected list.
- 💡 **CLI-78 `pw` talks to every wire line**: once a new `portwright_api` wire line ships, `pw` and core keep a
  client for each older line beside their own (WireWeaver has an example of serving several wire versions), so an
  older firmware keeps working after a `pw` upgrade. `basic/firmware_update.md` already says so. Until then, CLI-66.

## GUI (`GUI`)

- 💡 **GUI-1 `pw ui`**: native egui app over USB (the same portwright-core): a dongle list with labels and identify, a
  Power tab (a switch per output, cycle with off time, guard limits), a Meter tab (live V / I / P plot, totals with
  reset), a PD tab (offers as cards, message timeline). Labs `hello`, `phone-charging`, `kill-switch`,
  `charger-inspector`. The browser UI over NCM / WebUSB (API-21, API-22) is the same app built for wasm.
- 💡 **GUI-2 Trace timeline**: current plot over log lines on one time axis (CLI-38's data), hover a spike to see
  the line before it. Lab `logs-and-current`.
- 💡 **GUI-3 Farm view**: dongles (local or through `pw serve`) as a grid of tiles: label, power, last console line,
  console and power-cycle buttons. Labs `rack-console`, `test-farm`.

## Packaging and docs (`PKG`)

- 🚧 **PKG-1 Documentation site**: a book on the `vhrd-zensical` kit (`zensical.toml`, `book_checks.toml`), parts
  Introduction (readers comment on a selection or suggest an edit: `vz_comments` in `zensical.toml`, issues get the `docs` label), Basic, Advanced, Nomicon, then Reference and Labs shelves; `just build-docs` is strict, `vz check` is
  part of `just test`, published by `.github/workflows/docs.yml`. Written: the Introduction (`docs/index.md`,
  `docs/intro/`: board tour, first hour with a phone, limits and safety, how to read the book), with figures in
  `docs/figures/` and transcripts from `book_output_index`, `book_output_first_hour` and `book_output_limits`. Basic,
  power and USB data: switching power, measuring current, header power and the relay, disconnecting USB data, the hub
  (`docs/basic/`, transcripts from `portwright_bench/tests/it/basic_power.rs`). Basic, scripting and upkeep:
  `docs/basic/output_and_exit_codes.md`, `shell_script.md`, `python.md`, `firmware_update.md` and
  `several_dongles.md`, with transcripts from `portwright_bench/tests/it/book_scripting.rs` (the smoke script in
  `portwright_bench/scripts/`, run through `Bench::script`) and `portwright-py/tests/test_book_basic_scripting.py`
  (`portwright-py/examples/first_steps.py`). Advanced, automation: `docs/advanced/ci_runner.md`, `pytest_fixture.md`,
  `power_cut_tests.md` and `energy_per_operation.md`, with transcripts from `portwright_bench/tests/it/book_automation.rs`
  (`portwright_bench/scripts/hil.sh`, `hil.yml` and `hotplug.sh`) and `portwright-py/tests/test_book_adv_automation.py`
  (`portwright-py/examples/hil/`, `power_cuts.py`, `energy_per_boot.py`). Advanced, USB PD: `docs/advanced/pd_source.md`
  and `pd_limits.md`, with transcripts from `portwright_bench/tests/it/book_advanced.rs` on the mock phone's PD sink
  and the booting board. Advanced, libraries: `docs/advanced/python_in_full.md` (examples
  `portwright-py/examples/trip_finder.py` and `errors.py`, outputs from `portwright-py/tests/test_book_advanced_python.py`)
  and `rust_library.md` (example `portwright-core/examples/trip_finder.rs`, run on the mock by
  `book_output_rust_trip_finder`). Advanced, debugging a target: `docs/advanced/swd.md`, `swd_memtest.md` and
  `crash_reports.md`, with transcripts from `portwright_bench/tests/it/book_debugging.rs` on the mock SWD target and
  the board's faulting `selftest` (CORE-22). Nomicon: `docs/nomicon/power_path.md`, `firmware.md`,
  `own_api_method.md` (follows `reset_totals` through every layer by snippet sections), `sbu_convention.md` and
  `building.md`, with transcripts from `portwright_bench/tests/it/book_nomicon.rs`. The other chapters are one-line
  stubs. Kit v0.12.1 (`justfile` `kit`): each command of a transcript has a copy button (`vz-copy`), a figure that
  a page's text refers to carries a label, so its caption and the reference show its number (`vhrd_zensical.numbers`,
  `[[fig:NAME]]`), and `vz check` holds every figure to the kit's layout rules (FRAME-7 to FRAME-15) with no
  `[figure_layout_waivers]`. The tour, the power path and the header power pages draw B153 rev B with `/// board`
  blocks (`vhrd_zensical.boards`): `docs/figures/b153.diagram.toml` holds the book's labels and the views `tour`,
  `vbus` and `header`, over the snapshot `b153.board.toml` that `just board-pull` writes from the hw repo. Design notes
  are in `design/`.
- ✅ **PKG-2 CI and hooks**: `just verify` in GitHub Actions, prek pre-commit / pre-push hooks.
- 🧪 **PKG-3 Packages**: `.deb` / `.rpm` first, then Homebrew and Chocolatey; man pages, completions and the udev rule
  installed by the package (`design/packaging/`, `docs/reference/installation.md`). `just package` builds both:
  `xtask` (man pages via `clap_mangen`, completions via `portwright_cli::completion` directly, no shelling out to the
  built binary) feeds `cargo-deb` / `cargo-generate-rpm`, driven by `[package.metadata.deb]` /
  `[package.metadata.generate-rpm]` in `portwright-cli/Cargo.toml`; the udev rule is what `pw udev generate`
  prints, written by `xtask udev-rule`; `packaging/` holds the deb maintainer scripts (rpm scriptlets are inline in
  Cargo.toml). CI builds both as `upload-artifact`s
  (`.github/workflows/ci.yml` `package` job), no publish step. Verified by content, with the earlier hand-kept
  udev rule file: `dpkg-deb -c`/`-I` and `rpm -qlpv`/`--scripts` (via rootless `podman` containers, no
  `dpkg-deb`/`rpm` on this box) confirm both packages carry the binary at 755, every other asset at 644, the `pw` symlink and udev reload in postinst/postrm (rpm:
  inline scriptlets), and `License: TBD` from the workspace. Not yet done: an actual `apt`/`dnf` install on a real
  machine (needs root, done deliberately only as a content check tonight), `dpkg-shlibdeps`'s `Depends: $auto`
  (neither this box nor the minimal `debian:stable` container used to check it had `dpkg-dev` installed; CI's
  `package` job installs `dpkg-dev` so it should resolve there — check the next CI run). Packages with the generated
  rule (`target/dist/udev/60-portwright.rules`) build in CI and are not installed yet. To check: `just package`, then
  `dpkg-deb -c` and `rpm -qlp` list `/usr/lib/udev/rules.d/60-portwright.rules`, then `pw fw update` on a board as a
  user who has only the package's rule. ^v1.0
- 🚧 **PKG-5 Lab book**: 53 labs in six levels (first hour, bench, automation, developer, hacker, insane), one Typst
  file each in `labs/` (goal, setup, steps in CLI / Python / GUI, what you should see, what next), built into one
  PDF (`just labs-book`) and HTML pages with per-lab PDFs (`just build-labs`, Typst 0.15 bundle export,
  experimental). Labs describe Portwright as it should be: each lists the feature IDs it relies on, the header shows
  their status read from FEATURES.md, and the book ends with a feature map, missing first. Most features they use
  are 💡 items added for them. Missing: photos, real output from a rev B board, publishing (docs CI needs Typst and
  the vhrd package). Catalog and findings in our internal design notes. Each lab was checked against the rev B
  schematic, and the `pw` and Python lines that exist ran on the mock; none was run on a rev B board. To check there:
  - `serial-console`, `power-cut-test`: with a 3.3 V UART on SBU, the console shows text in both plug orientations, and
    a cut 0 to 200 ms after "writing" is followed by "boot ok".
  - `i2c-on-the-plug`: with a BME280 (SBU1 = SCL, SBU2 = SDA), `pw i2c scan` lists it, and after turning the plug, again
    after `pw sbu orientation swapped`.
  - `header-gpio-adc`: the LED on H3 follows `pw gpio write`, `pw gpio watch h2` prints each press, and `pw adc read h0`
    is half of the cell's voltage.
  - `inrush`: two `pw` processes share the dongle, and `inrush.jsonl` has the samples from before and after switch-on.
  - `swd-over-usb-c`, `swd-memtest`, `portwright-debugs-portwright`: the `probe-rs` and `pw swd` lines as written, the
    first two also over four jumper wires from the header.
  - `target-level`: `pw vio detect` on a 1.2 V, a 1.8 V and a 3.3 V board. `power-back-feed`: a device that feeds back.
  - `safe-first-power-on`: a healthy board trips at 0.3 A at most once, and stays on at 1 A.
  - `shortest-dropout`: the dropout at the plug with an oscilloscope. `boot-time`: a real timeline.
  - `hands-free-bootloader`: the relay on an STM32 board's BOOT button, then `dfu-util`.
  - `usb-over-sbu`: a second USB device on the SBU lines enumerates after `pw.sbu.route_usb()`.
- ✅ **PKG-4 License**: `MIT OR Apache-2.0` for the firmware, the libraries, the Python module and the CLI: the
  workspace's `license`, `fw/portwright/Cargo.toml`, `LICENSE-MIT` and `LICENSE-APACHE` at the root. The packages of
  PKG-3 read it from the workspace. The hardware is licensed separately (CERN-OHL-S-2.0).
- 🧪 **PKG-7 GitHub Action** (`action/action.yml`, used as `vhrdtech/portwright/action@REF`, in this repository): a
  composite action that installs `pw` from its own version when the runner has none, runs `run` under
  `pw device lock` (CORE-8; `device`, `lock-wait`) and uploads `artifacts` (current and totals files). Used by
  `portwright_bench/scripts/hil.yml` and the book's ci_runner page. Tests: `.github/workflows/action.yml` runs it with
  the mock on a hosted runner; bench tests check the inputs. Not run on a self-hosted runner with a dongle. Lab
  `ci-runner`.
- 💡 **PKG-8 SBU convention for DUT boards**: a docs page and a reference design (mux, CC debug-accessory detection,
  ESD, KiCad snippet) for products that want SWD and a UART on their USB-C port with Portwright as the other end;
  generalizes B129A's SWD_SEL circuit. Lab `sbu-convention`.
- 💡 **PKG-9 Pigtails**: a short cable for rev B's plug pads with both CC lines (a cut regular cable carries only one,
  so no debug accessory mode), as an accessory and possibly a Portwright with one soldered on from the start. Lab
  `broken-plug-bypass`.
- 🧪 **PKG-10 Product name Portwright**: the product was Donguru until 20 Nov 2026. Crates `portwright-cli`, `portwright-core`, `portwright-py`, `portwright_api`, `portwright_board`, `portwright_dap`, firmware in `fw/portwright`, binary `portwright` with the short link `pw`, Python module `portwright`, config `portwright.toml`, `PORTWRIGHT_*` variables, `portwright-` plugins, udev rule `60-portwright.rules`, USB strings `vhrd.tech` / `Portwright`. VID:PID stays c0de:cafe. Repository `vhrdtech/portwright` (was `typec_dongle`), docs at vhrdtech.github.io/portwright. No compatibility with the old names. Built and tested on mock; boards not reflashed yet.
- ✅ **PKG-11 Book outputs**: every `pw` transcript and Python output in the book is written by a test against a
  mock scene into `docs/generated/`, and a page includes it (`--8<--`, `console` blocks with the kit's lexer). `pw`:
  `book_output_*` tests in `portwright_bench/tests/it/book.rs`, checked with wire_weaver's `book_outputs` crate;
  Python: `test_book_output_*` with `portwright-py/tests/book_outputs.py`. A stale file fails `just test`, a file no
  page includes fails `vz check`; `just book-outputs` writes them all again. Code on pages is a marked section of a
  tested source (`--8<-- "path:section"`). The book build never needs a board.
- ✅ **PKG-12 CLI reference pages**: `docs/reference/cli.md` is an index (global options, the command list) and one
  page per top-level command, each including its file in `docs/generated/reference/cli/` (`.inc`, not pages), the help text written from
  the clap tree by `portwright_cli::reference::pages` (`book_output_cli_reference`). A stale file fails `just test`;
  the output is the same on every PC unless a `PORTWRIGHT_*` variable is set.

- ✅ **PKG-13 Reference pages**: `docs/reference/` holds `python_api.md` (generated by `portwright-py/tests/api_reference.py` from the type stub and the runtime docstrings, `test_book_output_python_api`), `exit_codes.md` (table from `ExitCode::ALL` in `portwright-cli/src/exit.rs`, transcript of three failures, `book_output_exit_codes`), `led_and_button.md`, `pinout.md` (from datasheet preview 0.4, nothing measured on rev B) and `installation.md`. The button page says `button_action` is stored but not acted on (API-13). Glossary terms added at the end of `docs/glossary.toml`.
- 🧪 **PKG-14 Firmware in every GitHub release** (`.github/workflows/release.yml`, `just fw-release TAG`, `xtask
  fw-release`): a pushed tag `vX.Y.Z` builds the firmware in release as a check and creates a draft release. The
  maintainer attaches the signed `portwright-fw-VARIANT-X.Y.Z.elf` of both variants (PKG-22), its `.sha256` (`sha256sum` format) and its `.minisig`, and
  publishes the draft after `just fw-check TAG` (CLI-61). The tag must equal the workspace
  version, and the ELF must pass the checks `pw fw update` makes. The firmware reports the workspace version
  (`fw/portwright/build.rs`), so firmware and CLI share one version. Run locally for v0.24.0 (`sha256sum -c` OK);
  the workflow has not run on GitHub yet.
- 🧪 **PKG-22 Both firmwares in every release** (`xtask/src/firmware.rs`, `release_flow.rs`): `just fw-release`, `fw-sign`,
  `fw-publish` and `release-sign` handle `standard` and `lab` together, six files of one version, and the key is opened
  once. The signed statement and the image both name the variant. `just fw-check` fails when any of the six is
  missing. Each image must fit the flash and leave 14.3 KiB for the stack (FW-105). Tested with a throwaway key; no release made yet.
- 🚧 **PKG-16 Book recordings**: a page plays a running command as a terminal recording, its transcript shown where
  the player cannot run (the kit's `/// cast` block, `vhrd_zensical.casts`). `Bench::record` in `portwright_bench`
  writes the session as asciicast v2 (`portwright_bench/src/cast.rs`): each piece of output at the scene time of the
  last reading the mock sent (`MockDevice::scene_sent_us`). It reads as a real recording: `pw` runs on an 80-column
  terminal in 16 colours (`TapTerminal`, `portwright_bench::TERMINAL`), lines are typed at an uneven, seeded pace, `pw` takes a
  moment to start, and times have µs. The file is the same on every run. `book_output_*` tests write `docs/generated/**/X.cast` beside `X.txt`; a stale one fails
  `just test`. On a page: `pw power watch` on `basic/measuring_current.md`, the full-screen `pw power plot` on
  `intro/first_hour.md` (its transcript is the last screen). Next: `usb cycle --wait`, `uart monitor` once they exist. The kit is pinned to a git commit until it releases the
  recordings (b796039: the player measures in the page's code font, its cursor is light in dark mode).

## Dropped and superseded

- **API-88 Holds on `plug`, `vio` and `header`**: dropped, never in a release. The board has no moving parts, asks for no
  more than 5 V itself, and its guard cuts power, so a hold protects nothing that matters here.
- **FW-127 Stored choices for a hold**, **CORE-40 Holds from Python**: dropped with API-88.
- **PKG-6 SBU breakout**: dropped, USB-C breakout boards are on the market (Roman, 23 Dec 2026). The labs use the header
  J701 for boards without signals on SBU.
- **FW-47 Rev A workarounds behind the feature `rev_a`**: dropped, the code is for rev B only. The last firmware and
  tools for B153A are at the tag `rev-a-final` (release 0.38.0).
- **FW-17 Plug CC drive for SWD-host**: rev A's stopgap (PD0 / PD2 push-pull high during a session, tested on B153A +
  B129A, 12 Oct 2026), superseded by FW-89 on rev B. Code at the tag `rev-a-final`.
- **FW-50 The ROM bootloader cuts the DUT's USB data**: rev A only, DATA_CUT was on PA9 (USART1_TX of the ROM). On rev B
  it is on the expander (FW-96).
- **FW-67 bedrock_usb by default after a soak**: superseded by FW-66, which switches Portwright to bedrock_usb
  directly with no feature and no soak (Roman, 8 Nov 2026).
- **API-2 `led_on` / `led_off`** (status LED, the template's example methods): replaced in 0.2.0 by `debug.led_set`
  (raw LEDs, API-8) and `leds` (`ww_indication`, API-9).
