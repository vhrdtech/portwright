#import "../lib.typ": *

#show: lab.with(
  title: [Make your board Portwright-ready],
  time: "1 h of reading and schematic",
  needs: ([your board's schematic], [KiCad or similar]),
  features: ("PKG-8", "FW-89", "FW-15", "FW-7", "FW-97", "CLI-77"),
)

== Goal

Design a product's USB-C port so that one cable gives power, USB, a serial console and SWD, with Portwright as the
other end: no debug header on the product, and the debug functions stay off for normal users.

== The convention

- SBU1 / SBU2 carry SWD (SWCLK / SWDIO) or a UART (the board's TX / RX), never both at once; a small analog mux on the
  board picks one, and is off (Hi-Z) by default.
- The mux enables only when Portwright asks: during an SWD session, Portwright pulls both CC lines high. A normal charger
  or computer pulls up only one, so the pins stay quiet in normal use.
- Signal levels from 1.2 V to 3.3 V: `pw vio set` sets Portwright's side to the board's I/O voltage.
- Orientation doesn't matter: Portwright finds it from the SBU lines and swaps them. For SWD, the board needs a 10 kΩ
  pull-down on SWCLK; for a UART, a TX that idles high.

== Steps

1. Copy the reference schematic (mux, CC detection, ESD) from the docs page.
2. Route SBU1/SBU2 with the D+/D- pair's care: short, away from VBUS.
3. Turn the first prototype on with `pw power on`. Set VIO to its I/O voltage, for example with `pw vio set 3.3`,
   because Portwright's SBU lines work at that level and it is off after a start.
4. Open the console with `pw uart open`, or connect a debugger, in both plug orientations. During an SWD session,
   `pw swd orientation` names the orientation Portwright found, and `pw sbu status` shows the function that has the pins.

#tip[Only an SWD session pulls both CC lines up. A board that opens its UART over CC gets no console yet.]

#todo[Reference schematic and KiCad snippet, from B129A's SWD_SEL circuit made general.]

== What next

- Lab "Flash and debug over the USB-C cable" on your new board.
