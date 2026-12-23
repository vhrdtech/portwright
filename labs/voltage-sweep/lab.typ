#import "../lib.typ": *

#show: lab.with(
  title: [Down to the last volt],
  time: "30 min",
  needs: ([Portwright], [a USB-C charger with PPS (programmable supply)], [a device that runs from VBUS]),
  features: ("API-23", "API-24", "FW-28", "FW-33", "FW-29", "CLI-37", "CLI-29"),
)

== Goal

Find out whether a device keeps working when its 5 V supply sags, at what voltage it stops, and whether it comes back cleanly when the voltage returns:
the brown-out behaviour you'd otherwise need a lab power supply and a script for.

#todo[None of this lab's software is built. Rev B can sweep down to about 4.5 V only, because Portwright runs from the
  same voltage as the device: its first regulator needs 4.5 V, and below that the 3.3 V of its microcontroller is not
  assured. The power switch itself stops working below 3.4 V. A sweep down to 3.3 V needs a board revision or an add-on
  that powers Portwright separately from the voltage it switches.]

== Setup

A PPS charger can be asked for any voltage from 3.3 V to 5.9 V (and higher) in 20 mV steps. This lab stays above 4.5 V. Portwright asks for a sweep
while the device runs, logs the meter and the device's current, and you read the result afterwards. Because the
charger takes the receptacle, Portwright runs the sweep on its own.

#photo[A PPS charger, Portwright and a dev board on the desk; no computer]

== Steps

#steps(cli: [
  ```sh
  # write the sweep into the dongle while it is on the computer
  pw seq load sweep.toml          # steps: PPS 5.0 V, then -50 mV every 2 s down to 4.5 V, then back up
  pw settings set standalone run-seq
  # move Portwright to the PPS charger with the device on its plug, wait for the green LED, then back:
  pw seq result -f csv > sweep.csv
  pw power plot sweep.csv --x voltage --y current
  ```
  ```toml
  # sweep.toml
  [[step]]
  pd = { pps = "5.0V", current = "1A" }
  [[step]]
  power = { mode = "on", max_voltage = "5.9V" }
  [[step]]
  sweep = { from = "5.0V", to = "4.5V", step = "-50mV", hold = "2s" }
  [[step]]
  sweep = { from = "4.5V", to = "5.0V", step = "50mV", hold = "2s" }
  ```
])

== What you should see

A device that needs close to 5 V shows it here: a USB display, a motor driver, or a board with a 4.5 V limit. The current
stays flat until the device's regulator drops out, then jumps (the device resets and boots again) or falls to nearly zero.
A board that runs from a 3.3 V regulator passes the whole sweep, and that is a result too. On the way up, the voltage where it starts again shows its brown-out hysteresis.

#safety[The plug follows the charger's voltage; the sequence's `max_voltage` caps it. Check what the device takes
  before you sweep above 5 V.]

== What next

- Lab "Charger inspector": which of your chargers have PPS.
