# console_target

Test firmware for a NUCLEO-G0B1RE (STM32G0B1RET6) on the bench: a serial console whose lines mark steps of the
board's supply current, so `pw trace` (CLI-38) can be checked against a real board.

## What it does

- USART1 at 115200 8N1 on PC4 (TX, Arduino D1) and PC5 (RX, Arduino D0), with a CR LF line end.
- A banner line at boot, then two phases that alternate every second, with one line at each change:
  - `phase busy n=N`: LD4 (PA5) on, the CPU spins at 64 MHz;
  - `phase idle n=N`: LD4 off, the CPU sleeps until the next phase.
- Received text is echoed back; other bytes are dropped, such as the junk a floating RX line picks up.
- defmt logs over RTT.

On B153A rev A, powered from plug VBUS into E5V, the board draws about 46 mA in a busy phase and 40 mA in an idle one.

## Wiring

| Portwright plug | NUCLEO-G0B1RE |
|---|---|
| SBU1 (TX in the normal orientation) | D0, PC5 (RX) |
| SBU2 (RX) | D1, PC4 (TX) |
| VBUS | E5V (CN7 pin 6), JP2 on [5-6] |
| GND | GND |

The RX pin has no pull-up on purpose: `pw uart` picks the orientation from the SBU line that idles high, the
target's TX.

## Build and flash

The target needs power before the ST-LINK can reach it, and the dongle drives SBU only while the target has power:

```sh
pw power on
cd fw/console_target
cargo build --release
probe-rs download --chip STM32G0B1RETx --probe 0483:374b target/thumbv6m-none-eabi/release/console_target
probe-rs reset --chip STM32G0B1RETx --probe 0483:374b
cargo run --release      # the same, with the defmt log over RTT
```

## Record a trace

```sh
pw trace record --baud 115200 --framing 8N1 --for 10s --out nucleo.jsonl
pw trace view nucleo.jsonl
```
