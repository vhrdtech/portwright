#import "../lib.typ": *

#show: lab.with(
  title: [Is the SWD link clean?],
  time: "10 min",
  needs: ([Portwright], [a board with SWD on its USB-C SBU pins, or four jumper wires to its SWD pins]),
  features: ("CLI-18", "CORE-5", "FW-15", "FW-89", "CLI-77", "FW-116", "CLI-89"),
)

== Goal

Before blaming the firmware for a weird crash, check the debug link: write and read back the target's RAM with
test patterns at several SWD speeds and find the fastest clean one.

== Setup

A board with SWD on its SBU pins needs only the plug. For any other board, connect the header J701: H1 (pin 2) → SWCLK,
H2 (pin 3) → SWDIO, H3 (pin 4) → reset, GND (pin 6) → GND. Then run `pw swd port header` once.

== Steps

Portwright's SBU and header lines work at the VIO level, which is off after a start, so set VIO to the I/O voltage of the board
before you connect.

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                         # the board's I/O voltage
  pw swd memtest --chip STM32G0B1CETx --speed 400,1000,2000,3000 --passes 3
  pw swd memtest --chip STM32G0B1CETx --speed 2000 -f json | jq '.runs[] | {pattern, mismatches}'
  ```
])

== What you should see

The command prints one line per pattern and speed. For a mismatch, it adds the address, the value written, the value
read, and the bits that differ. It exits with code 1 when any pattern fails, so a script can stop there. Errors that
appear only at high speed point at the cable, the level shifter, or long jumper wires: use the highest clean speed with some
margin.

== What next

- Lab "Flash and debug over the USB-C cable" with the speed you found.
