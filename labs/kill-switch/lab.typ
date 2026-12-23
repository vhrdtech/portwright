#import "../lib.typ": *

#show: lab.with(
  title: [Kill switch],
  time: "10 min",
  needs: ([Portwright], [a USB-powered gadget: lamp, fan or a dev board]),
  features: ("CLI-11", "CLI-87", "API-11", "CORE-4"),
)

== Goal

Switch a USB device off and on from the computer, and power-cycle it with an exact off time, without touching the
cable.

== Setup

#photo[A USB lamp on Portwright's plug, lit]

== Steps

#steps(cli: [
  ```sh
  pw power off                  # lamp off
  pw power on                   # lamp on
  pw power cycle --off 2s       # off for exactly 2 s, then back on (timed by the firmware)
  pw power status               # mode, state and the meter in one table
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  for _ in range(5):                  # blink the lamp
      pw.power.off(); time.sleep(0.5)
      pw.power.on();  time.sleep(0.5)
  ```
])

== What you should see

The lamp follows each command within a few milliseconds. `pw power cycle` returns when power is back, so a script
can go on right away. `pw power status` shows the mode `on, max 5.50 V` and the lamp's current.

#tip[`pw power on` and `pw power cycle` wait about 0.1 s after the switch closes. If a limit cuts the power in this time,
  they print the reason and exit with code 1, so a script can stop there. A limit can also cut the power later, and
  `pw power status` shows that.]

== What next

- Lab "Safe first power-on": the same switch with a current limit for a board you've never powered.
- Lab "Reviving a hung board": power-cycle a device automatically when it stops answering.
