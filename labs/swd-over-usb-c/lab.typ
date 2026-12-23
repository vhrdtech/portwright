#import "../lib.typ": *

#show: lab.with(
  title: [Flash and debug over the USB-C cable],
  time: "20 min",
  needs: ([Portwright], [a board with SWD on its USB-C SBU pins (our B129A), or any board with SWD pins and
    four jumper wires],
    [probe-rs]),
  features: ("FW-15", "FW-89", "FW-20", "API-4", "CLI-17", "CLI-77", "FW-116", "API-83", "CLI-89"),
)

== Goal

Flash firmware into a board and debug it through the same USB-C connector that powers it: Portwright is a CMSIS-DAP
probe on the plug's SBU lines, and the cable may go in either way round. A board without SWD on its USB-C connector takes
four jumper wires to the header J701 instead.

== Setup

The plug powers the board. With SWD on the board's SBU pins, nothing else is needed. For any other board, connect the
header J701 before you switch the power on:

- H1 (pin 2) → SWCLK.
- H2 (pin 3) → SWDIO.
- H3 (pin 4) → the reset pin of the board (NRST).
- GND (pin 6) → GND.

#photo[B129A on Portwright's plug, probe-rs running in a terminal]
#photo[A dev board on the plug, four jumper wires from its SWD pins to J701]

== Steps

Portwright's SBU and header lines work at the VIO level, which is off after a start, so set VIO to the I/O voltage of the board
before you connect.

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                         # the board's I/O voltage
  probe-rs list                          # Portwright shows up as a CMSIS-DAP v2 probe (c0de:cafe)
  probe-rs info --probe c0de:cafe --protocol swd
  probe-rs run --probe c0de:cafe --chip STM32G0B1CETx --speed 2000 target/thumbv6m-none-eabi/release/app
  pw swd orientation                     # in a second terminal: the orientation and clock of the session
  pw sbu status                          # the function that has the SBU pins
  pw swd orientation swapped             # for a board without a pull-down on SWCLK, plugged in the other way
  ```
])

With the four wires, move SWD to the header. The console on the plug stays free, and the debugger has a reset line:

#steps(cli: [
  ```sh
  pw swd port header                     # kept over a restart; `pw swd port plug` moves it back
  probe-rs run --probe c0de:cafe --chip STM32G0B1CETx --speed 2000 --connect-under-reset \
      target/thumbv6m-none-eabi/release/app
  pw swd port                            # in a second terminal: the port and the clock of the session
  ```
])

== What you should see

`probe-rs run` flashes, starts the firmware and streams its defmt log, as with any probe. While it runs,
`pw swd orientation` shows the orientation in use and the SWD clock.

#tip[The plug has no reset line, so `--connect-under-reset` works only on the header. For a board on the plug whose
  firmware disables SWD early, cycle its power with `pw power cycle` and connect right after.]

== What next

- Lab "Is the SWD link clean?": check the link is clean before you trust it.
- Lab "Logs next to current": the board's log and its power draw on one timeline.
