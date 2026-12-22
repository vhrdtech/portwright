#import "../lib.typ": *

#show: lab.with(
  title: [Portwright debugs Portwright],
  time: "20 min",
  needs: ([two Portwright],),
  features: ("FW-15", "FW-89", "FW-20", "CLI-7", "CLI-11", "CLI-77"),
)

== Goal

Plug one Portwright into another and let the first flash and debug the second: Portwright's own SWD pins are on its
receptacle's SBU lines, so the plug of one fits the debug port of the other.

== Setup

Portwright A in the computer, Portwright B's receptacle on A's plug. B enumerates through A's hub, and A's SWD reaches B's
MCU.

#photo[Two Portwright plugged into each other like a short train]

== Steps

A's SBU lines work at its VIO level, which is off after a start, so set VIO to 3.3 V, the I/O voltage of B.

#steps(cli: [
  ```sh
  pw -d bench-a power on                 # B runs from A's switched VBUS
  pw -d bench-a vio set 3.3
  pw device list --tree                  # bench-b shows up below bench-a
  probe-rs info --probe c0de:cafe:<serial of A> --protocol swd    # B's STM32G0B1
  cd fw/portwright && probe-rs run --probe c0de:cafe:<serial of A> --chip STM32G0B1CETx \
      target/thumbv6m-none-eabi/release/portwright
  pw -d bench-a power cycle              # reset B the hard way, from A
  ```
])

== What you should see

probe-rs finds B's MCU through A, flashes it, and shows B's defmt log; B also stays on USB through A's hub. A's meter
shows what B draws, so you see B's firmware's power as you change it.

#tip[This is how Portwright firmware is developed without a J-Link: a board on the bench is flashed, logged and power
  cycled by another one.]

== What next

- Lab "How long can the chain be?": more than two.
