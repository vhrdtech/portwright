#import "../lib.typ": *

#show: lab.with(
  title: [Flash and debug over the USB-C cable],
  time: "20 min",
  needs: ([Portwright], [a board with SWD on its USB-C SBU pins (our B129A, or the SBU breakout and 3 wires)],
    [probe-rs]),
  features: ("FW-15", "FW-89", "FW-20", "API-4", "CLI-17", "CLI-77"),
)

== Goal

Flash firmware into a board and debug it through the same USB-C connector that powers it: Portwright is a CMSIS-DAP
probe on the plug's SBU lines, and the cable may go in either way round.

== Setup

#photo[B129A on Portwright's plug, probe-rs running in a terminal]

== Steps

Portwright's SBU lines work at the VIO level, which is off after a start, so set VIO to the I/O voltage of the board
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

== What you should see

`probe-rs run` flashes, starts the firmware and streams its defmt log, as with any probe. While it runs,
`pw swd orientation` shows the orientation in use and the SWD clock.

#tip[Portwright has no reset line to the target: "connect under reset" isn't possible. For a board whose firmware
  disables SWD early, cycle its power with `pw power cycle` and connect right after.]

== What next

- Lab "Is the SWD link clean?": check the link is clean before you trust it.
- Lab "Logs next to current": the board's log and its power draw on one timeline.
