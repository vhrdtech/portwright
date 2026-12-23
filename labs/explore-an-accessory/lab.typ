#import "../lib.typ": *

#show: lab.with(
  title: [What does this accessory do?],
  time: "30 min",
  needs: ([Portwright], [a USB-C accessory or board of your own with an unknown port: an old prototype, a dock]),
  features: ("FW-97", "API-15", "API-18", "API-30", "CLI-11", "CLI-20", "CLI-22", "CLI-77", "CLI-40"),
)

== Goal

Find out what an undocumented USB-C device of your own uses its extra pins for: whether it asks for power over CC, what
levels it puts on SBU, and whether a serial console hides there, and at what speed.

== Steps

Portwright reads the SBU lines through a level shifter at the VIO level, which is off after a start, so set VIO first. If
you do not know the device's I/O voltage, start at 1.8 V.

#steps(cli: [
  ```sh
  pw pd source on --current 0.5     # offer 5 V at 0.5 A over CC
  pw pd status                      # a sink attaches and shows its CC line, or the state stays `unattached`
  pw pd source off
  pw power on --trip 0.5            # cut above 0.5 A
  sleep 1
  pw power status                   # go on only if the plug is still on
  pw vio set 1.8
  pw adc read sbu1 sbu2             # an idle UART holds its TX line high
  pw uart monitor --baud 115200     # listen to both lines; Ctrl+C, then try 9600, 57600, 921600
  ```
])

#todo[`pw` cannot name the function of each pin by itself (`pw probe pins`) or find the baud rate (`pw uart detect`) yet:
  both are `CLI-40`.]

== What you should see

A device that wants power attaches as a sink, and with a USB-PD controller it also makes a contract. A line that reads
high while the device is on may be the TX of a UART. At the right baud rate, `pw uart monitor` shows readable text; at a
wrong one, it shows random characters.

#safety[The steps above only read the SBU lines and never drive them. A pin you don't know could be anything, so keep the
  low `--trip` until you know what the device draws. If it trips at once, read the peak with `pw power totals`: input
  capacitors that charge can cause it. Raise the limit in small steps, and stop at 1 A.]

== What next

- Lab "Serial console over the USB-C cable" once you know the pins.
