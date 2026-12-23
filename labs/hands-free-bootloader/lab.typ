#import "../lib.typ": *

#show: lab.with(
  title: [Into the bootloader, hands-free],
  time: "20 min",
  needs: ([Portwright], [a board with a BOOT button and a USB bootloader, e.g., an STM32 or an RP2040], [two jumper wires],
    [the bootloader's own tool, e.g., `dfu-util`]),
  features: ("CLI-16", "CLI-11", "CORE-4"),
)

== Goal

Many boards start their USB bootloader only while someone holds a button during power-on. Let Portwright hold the button and
cycle the power, so a script can flash a board with no debug probe and nobody at the bench.

== Setup

Connect pins 11 and 12 of the header J701, the contact of the relay, to the two sides of the board's BOOT button. The relay
is isolated, so it does not matter which wire goes where. The board's USB-C port goes on Portwright's plug.

#photo[Two wires from Portwright's header to the BOOT button of a dev board on its plug]

#safety[Connect the relay only to a button that switches a logic signal. Its contact takes up to 60 V and 550 mA, and it is
  not made for mains voltage.]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw header relay on                     # hold the BOOT button
  pw power cycle --off 1s                # the board starts while the button is held
  sleep 1
  pw header relay off                    # let go
  dfu-util -l                            # an STM32 shows up as "STM Device in DFU Mode"
  dfu-util -a 0 -s 0x08000000:leave -D firmware.bin
  ```
], python: [
  ```python
  import portwright, subprocess, time
  pw = portwright.open()
  pw.power.on()
  pw.header.relay = True                 # hold the BOOT button
  try:
      pw.power.cycle(off=1.0)            # the board starts while the button is held
      time.sleep(1.0)
  finally:
      pw.header.relay = False            # let go, also after an error
  subprocess.run(["dfu-util", "-a", "0", "-s", "0x08000000:leave", "-D", "firmware.bin"], check=True)
  ```
])

== What you should see

After the power cycle, the computer lists the bootloader instead of the board's usual USB device. An RP2040 shows up as a USB
drive: copy the UF2 file to it in place of the `dfu-util` line. Once the flashing is done, the board starts the new firmware.

#todo[The `pw` and Python steps ran on the simulated board only, and `dfu-util` did not run. Try the whole lab on rev B with
  an STM32 board.]

== What next

- Lab "A hardware CI runner": put these steps in front of your tests.
- Lab "Flash and debug over the USB-C cable": for boards that have SWD on their USB-C port.
