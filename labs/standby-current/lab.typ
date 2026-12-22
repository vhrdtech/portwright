#import "../lib.typ": *

#show: lab.with(
  title: [Is it really asleep?],
  time: "15 min",
  needs: ([Portwright], [a battery-less device that sleeps: a dev board, a sensor node]),
  features: ("API-12", "CLI-34", "CORE-4", "API-25", "CLI-30"),
)

== Goal

Measure what a device draws when it should be idle, and compare two firmware versions. Learn the limits of
Portwright's meter at low currents.

== Steps

#steps(cli: [
  ```sh
  pw power off
  pw power measure --for 30s            # with the plug off, the mean current is the meter's own offset
  pw power on
  pw power measure --for 30s            # energy, peak, and mean over 30 s; subtract the offset from the mean
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.off()
  offset = pw.meter.measure(30).mean_current
  pw.power.on()
  m = pw.meter.measure(30)
  print(f"mean {(m.mean_current - offset) * 1e3:.1f} mA, peak {m.peak_current * 1e3:.0f} mA")
  ```
])

#todo[The meter cannot store its offset or show the uncertainty of a mean yet (`API-25`, `CLI-30`), so the lab measures
  the offset and subtracts it.]

== What you should see

A board that sleeps properly shows a few mA or less; one that never sleeps shows tens of mA with spikes every
tick. A long mean smooths out the noise of single readings.

#tip[Portwright's meter is built for amps: with its 5 mΩ shunt, one ADC step is about 3 mA. For microamp sleep currents, use
  a dedicated meter (Joulescope, Nordic PPK2) and let Portwright switch the power.]

== What next

- Lab "The first 50 milliseconds": what happens in the first milliseconds after power-on.
