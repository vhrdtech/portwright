#import "../lib.typ": *

#show: lab.with(
  title: [Two USB links in one cable],
  time: "30 min",
  needs: ([Portwright rev B], [a board with a second USB interface on its SBU pins (a debug or bootloader USB)]),
  features: ("API-14", "FW-6", "CORE-13", "CLI-45"),
)

== Goal

Some boards have two USB devices: the product's own USB on D+/D- and a debug USB (a bridge chip, a second MCU) on
SBU. Portwright can route the SBU pair to its hub's fourth port, so both show up on the computer through one cable.

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw sbu usb on                  # SBU1/2 -> hub port 4
  lsusb                          # the board's own device and its debug device, both behind Portwright
  pw sbu status                  # function: usb
  pw sbu usb off                 # SBU back to Hi-Z
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  pw.sbu.route_usb(True)
  print(pw.sbu.state.function)     # usb
  input("Look at the list of USB devices, then press Enter")
  pw.sbu.route_usb(False)
  ```
])

#todo[The steps ran on the simulated board only. Try them on rev B with a board that has a USB device on its SBU pins.]

#tip[`pw sbu status` shows the function `usb` while the SBU pins carry USB.]

== What you should see

Both USB devices enumerate. While the SBU pair carries USB, UART, SWD and I2C on SBU answer "in use": one owner at a
time. If only the first device shows up, turn the plug over, and start again.

== What next

- Lab "A rack console from dongles": boards with a debug USB make good rack citizens.
