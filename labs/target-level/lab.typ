#import "../lib.typ": *

#show: lab.with(
  title: [What voltage does this board talk?],
  time: "10 min",
  needs: ([Portwright], [a board with a UART or an I2C bus on its USB-C SBU pins, or the SBU breakout and wires]),
  features: ("CLI-85", "FW-109", "FW-97", "CLI-77", "CLI-22", "CORE-13", "PKG-6"),
)

== Goal

Find the I/O voltage of a board without its schematic, and let Portwright use the same level. Boards with 1.2 V or 1.8 V
logic then get a console without an extra level shifter.

== Setup

The board's signal lines go to SBU1 and SBU2, directly or through the SBU breakout. At least one line must be high while
nothing happens. The TX line of a UART is, and so are the lines of an I2C bus with pull-ups.

#photo[A board with 1.8 V logic on Portwright's plug, the terminal showing the level found]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw vio detect                         # measures the level, and sets VIO to it
  pw vio status                         # the level that is set now
  pw uart open --baud 115200            # the console, at the board's own level
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  found = pw.vio.detect()
  print(found.state, found.text)
  if found.state == "found":
      print(f"SBU1 {found.sbu1:.2f} V, SBU2 {found.sbu2:.2f} V, VIO now {pw.vio.level} V")
  ```
])

== What you should see

`pw vio detect` finds one of four levels: 1.2 V, 1.8 V, 2.5 V, or 3.3 V. It never guesses. If both lines are low, or if
they change while it measures, it says why, leaves VIO as it was, and exits with code 1. In this case, check that the board
has power, and try again when it is quiet.

#safety[Portwright drives nothing during the measurement. If you set the level by hand with `pw vio set`, do not set more
  than the board's I/O voltage: a 1.8 V input can break at 3.3 V.]

#todo[The steps ran on the simulated board only. Try them on rev B with a 1.2 V, a 1.8 V, and a 3.3 V board.]

== What next

- Lab "Serial console over the USB-C cable": use the console at the level you found.
