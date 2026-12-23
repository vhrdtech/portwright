#import "../lib.typ": *

#show: lab.with(
  title: [Serial console over the USB-C cable],
  time: "20 min",
  needs: ([Portwright], [a board with UART on its USB-C SBU pins, or the SBU breakout and two wires]),
  features: ("FW-7", "FW-97", "API-14", "API-20", "CLI-20", "CLI-63", "CLI-77", "CLI-85", "CORE-9", "PKG-6"),
)

== Goal

Get a board's serial console through the same USB-C connector that powers it: no extra USB-serial adapter, and the
cable can go in either way round.

== Setup

Boards that follow Portwright's SBU convention have their TX on SBU1 and their RX on SBU2. Any other board needs the SBU
breakout (a USB-C receptacle with SBU1, SBU2, and GND on pins) and two wires to its UART pins.

#photo[A dev board with the SBU breakout, two wires to its UART header]

== Steps

Portwright's SBU lines work at the VIO level, which is off after a start, so set VIO to the I/O voltage of the board
before you use them.

#steps(cli: [
  ```sh
  pw power on                           # power first: a driven pin must not feed an unpowered board
  pw vio set 3.3                        # the board's I/O voltage, 1.2 to 3.3 V
  pw uart open --baud 115200            # a terminal: type, see the console; Ctrl+C to leave
  pw uart monitor --baud 115200         # listen to both SBU lines at once, tagged A / B
  pw uart pty --link /tmp/dut --baud 115200    # a pseudo-terminal, until Ctrl+C
  picocom /tmp/dut                      # in a second terminal, while `pw uart pty` runs
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  pw.vio.level = 3.3
  with pw.uart.plug.open(baud=115200) as console:      # flip handled by Portwright
      console.sendline("help")
      console.expect("> ", timeout=2.0)
      print(console.log)
  ```
])

== What you should see

The console appears whichever way the cable is in: Portwright finds the board's TX by its idle-high level and swaps the
lines itself. If the board's TX does not idle high, set the orientation with `pw sbu orientation normal` or
`pw sbu orientation swapped`.

#tip[The console, I2C, SWD, and `pw gpio` share the two SBU pins, one at a time. `pw sbu status` shows which function
  has them, and `pw sbu release` frees them.]

#tip[If you do not know the board's I/O voltage, run `pw vio detect` in place of `pw vio set`. The lab "What voltage does
  this board talk?" explains it.]

#todo[Portwright also offers the console as a serial port of the computer, such as `/dev/ttyACM0`, so a terminal program
  needs no `pw`. This was not run on a board yet (`API-20`).]

== What next

- Lab "I2C on the plug": the same two SBU wires, another bus.
