#import "../lib.typ": *

#show: lab.with(
  title: [Serial console over the USB-C cable],
  time: "20 min",
  needs: ([Portwright], [a board with a UART, and three jumper wires; none if the UART is on its USB-C SBU pins]),
  features: ("FW-7", "FW-97", "API-14", "API-20", "CLI-20", "CLI-63", "CLI-77", "CLI-85", "CORE-9"),
)

== Goal

Get a board's serial console through Portwright, without an extra USB-serial adapter. Three wires to the header J701 work
with any board. A board with its UART on the SBU pins needs no wires: the console comes through the same USB-C cable that
powers it, and the cable can go in either way round.

== Setup

The plug powers the board over its USB-C cable. The UART comes over the header J701:

- H1 (pin 2, Portwright's TX) → RX of the board.
- H2 (pin 3, Portwright's RX) → TX of the board.
- GND (pin 6) → GND of the board.

Leave out the wires if your board has its TX on SBU1 and its RX on SBU2, as boards that follow Portwright's SBU convention
do.

#photo[A dev board on the plug, three jumper wires from its UART header to J701]

== Steps

The header lines H1 to H3 and the SBU lines work at the VIO level, which is off after a start, so set VIO to the I/O
voltage of the board before you use them.

#steps(cli: [
  ```sh
  pw power on                           # power first: a driven pin must not feed an unpowered board
  pw vio set 3.3                        # the board's I/O voltage, 1.2 to 3.3 V
  pw uart open --port header --baud 115200    # a terminal: type, see the console; Ctrl+C to leave
  pw uart pty --port header --link /tmp/dut --baud 115200    # a pseudo-terminal, until Ctrl+C
  picocom /tmp/dut                      # in a second terminal, while `pw uart pty` runs
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  pw.vio.level = 3.3
  with pw.uart.header.open(baud=115200) as console:
      console.sendline("help")
      console.expect("> ", timeout=2.0)
      print(console.log)
  ```
])

With the UART on the SBU pins, use the plug in place of the header:

#steps(cli: [
  ```sh
  pw uart open --port plug --baud 115200    # the same console over the USB-C cable
  pw uart monitor --baud 115200             # listen to both SBU lines at once, tagged A / B
  ```
], python: [
  ```python
  with pw.uart.plug.open(baud=115200) as console:      # flip handled by Portwright
      console.sendline("help")
  ```
])

== What you should see

The board's console appears, and it answers what you type. If nothing appears on the header, swap the wires on H1 and H2.

On the SBU pins, the console appears whichever way the cable is in: Portwright finds the board's TX by its
idle-high level and swaps the lines itself. If the board's TX does not idle high, set the orientation with `pw sbu orientation normal` or
`pw sbu orientation swapped`.

#tip[On the plug, the console, I2C, SWD, and `pw gpio` share the two SBU pins, one at a time. `pw sbu status`
  shows which function has them, and `pw sbu release` frees them.]

#tip[If you do not know the board's I/O voltage, measure it first. The lab "What voltage does this board
  talk?" shows how.]

#todo[Portwright also offers the console as a serial port of the computer, such as `/dev/ttyACM0`, so a terminal program
  needs no `pw`. This was not run on a board yet (`API-20`).]

== What next

- Lab "I2C on the header and the plug": the same two header pins, another bus.
