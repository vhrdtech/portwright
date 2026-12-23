#import "../lib.typ": *

#show: lab.with(
  title: [How short a dropout does it survive?],
  time: "30 min",
  needs: ([Portwright], [a board that prints a line at each start on a UART on its USB-C SBU pins]),
  features: ("FW-32", "CLI-35", "CLI-11", "FW-7", "FW-97", "CLI-77", "CORE-4", "CORE-9"),
)

== Goal

A loose connector cuts the power for a few milliseconds. Find out how long such a dropout can be before your board resets,
and whether it always starts again afterwards. This tells you if its input capacitors are large enough.

== Setup

#photo[A dev board on Portwright's plug, a terminal with the sweep]

== Steps

Portwright's SBU lines, which carry the console, work at the VIO level. VIO is off after a start, so set it to the I/O
voltage of the board first. The Python script waits for the text `boot`: put in a word that your board
prints exactly once at each start.

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                         # the board's I/O voltage
  pw uart open --baud 115200             # terminal 1: watch for the boot message
  pw power pulse --off 1ms               # terminal 2: one dropout, timed by the firmware
  pw power pulse --off 5ms
  pw power pulse --off 20ms
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.power.on()
  pw.vio.level = 3.3
  with pw.uart.plug.open(baud=115200) as console:
      for ms in (0.5, 1, 2, 5, 10, 20, 50, 100):
          resets = 0
          for _ in range(10):
              pw.power.pulse(off=ms / 1000)
              try:
                  console.expect("boot", timeout=2.0)
                  resets += 1
              except portwright.Timeout:
                  pass
              time.sleep(1)                # let the board finish its start
          print(f"{ms:>5} ms: {resets} of 10 dropouts caused a reset")
  ```
])

== What you should see

Short dropouts cause no reset, and long ones always do. In between lies a range where the board resets only sometimes. That
range deserves a closer look: a board that neither resets nor works after a dropout has a brown-out problem.

The device sees a longer dropout than the one you ask for, because Portwright's power switch needs about 2 ms to turn on
again. So this lab cannot show what happens below 2 ms.

#safety[A dropout can corrupt a file system or a settings store while the device writes to it. Use a device with no data
  that you need.]

#todo[The steps ran on the simulated board only. Measure the real dropout at the plug of rev B with an oscilloscope.]

== What next

- Lab "Pull the plug at the worst moment": full power cuts while the device writes its flash.
