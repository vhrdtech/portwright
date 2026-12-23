#import "../lib.typ": *

#show: lab.with(
  title: [What voltage does this board talk?],
  time: "10 min",
  needs: ([Portwright], [a board with a UART or an I2C bus], [3 jumper wires; none if the lines are on its USB-C SBU pins]),
  features: ("CLI-85", "FW-109", "FW-97", "CLI-77", "CLI-22", "CORE-13"),
)

== Goal

Find the I/O voltage of a board without its schematic, and let Portwright use the same level. Boards with 1.2 V or 1.8 V
logic then get a console without an extra level shifter.

== Setup

You need a line of the board that is high while nothing happens. The TX line of a UART is, and so are the lines of an I2C bus
with pull-ups. Connect the header J701:

- GND (pin 6) → GND of the board.
- H0 (pin 1), the analog input → TX of the board.

If the board has the lines on its USB-C SBU pins, it needs no wires, and Portwright can also set the level by itself.

#photo[A board with 1.8 V logic on Portwright's plug, the terminal showing the level found]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw adc read h0                        # the voltage of the idle TX line, for example 1.8 V
  pw vio set 1.8                        # the level that you read
  # now move the wire from H0 to H2, and connect H1 to RX of the board
  pw uart open --port header --baud 115200    # the console, at the board's own level
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  level = pw.adc.read("h0").value
  print(f"the board talks at {level:.2f} V")
  ```
])

With the lines on the SBU pins, one command measures the level and sets VIO to it:

#steps(cli: [
  ```sh
  pw vio detect                         # measures the level, and sets VIO to it
  pw vio status                         # the level that is set now
  pw uart open --port plug --baud 115200      # the console, at the board's own level
  ```
], python: [
  ```python
  found = pw.vio.detect()
  print(found.state, found.text)
  if found.state == "found":
      print(f"SBU1 {found.sbu1:.2f} V, SBU2 {found.sbu2:.2f} V, VIO now {pw.vio.level} V")
  ```
])

== What you should see

The reading of `h0` is close to one of the usual levels: 1.2 V, 1.8 V, 2.5 V, or 3.3 V. If it is near 0 V, the line is
low or the board has no power.

`pw vio detect` finds one of four levels: 1.2 V, 1.8 V, 2.5 V, or 3.3 V. It never guesses. If both lines are low, or if
they change while it measures, it says why, leaves VIO as it was, and exits with code 1. In this case, check that the board
has power, and try again when it is quiet.

#safety[H0 withstands ±20 V, but the ADC reads only up to about 3.3 V: a 5 V line also reads as 3.3 V. If you suspect 5 V
  logic, check the line with a multimeter first. Portwright drives nothing during either measurement. If you set the level
  by hand with `pw vio set`, do not set more than the board's I/O voltage: a 1.8 V input can break at 3.3 V.]

#todo[The steps ran on the simulated board only. Try them on rev B with a 1.2 V, a 1.8 V, and a 3.3 V board.]

== What next

- Lab "Serial console over the USB-C cable": use the console at the level you found.
