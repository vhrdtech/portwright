#import "../lib.typ": *

#show: lab.with(
  title: [Energy per operation],
  time: "20 min",
  needs: ([Portwright], [a device you can trigger from the computer: an OTA update, a photo, a sync]),
  features: ("API-12", "CLI-34", "CORE-4"),
)

== Goal

Measure how much energy one operation costs, repeat it to get a stable number, and turn it into a test that fails
when a new firmware gets hungrier.

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw power measure -- ./trigger-ota.sh   # runs the command, meters exactly that span
  pw power measure --repeat 5 -f json -- ./take-photo.sh | jq .mean.energy_j
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  with pw.meter.measuring() as m:
      take_photo()                       # your own function
  print(f"{m.result.energy_wh * 1000:.1f} mWh, peak {m.result.peak_current:.2f} A")
  assert m.result.energy_wh < 0.002, "a photo should cost under 2 mWh"
  ```
])

== What you should see

`pw power measure` prints the time, the energy, the charge, and the peak and mean current, and exits with the command's
exit code. The same operation costs nearly the same each time; the spread across `--repeat` tells you how much margin to give
a test limit. Put the assert in CI and a regression shows up the day it lands.

== What next

- Lab "A hardware CI runner": run this on every commit.
