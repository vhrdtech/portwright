#import "../lib.typ": *

#show: lab.with(
  title: [Safe first power-on],
  time: "10 min",
  needs: ([Portwright], [a freshly assembled board with a USB-C port]),
  features: ("API-11", "CLI-11", "API-12", "FW-76", "CORE-4"),
)

== Goal

Power a board for the first time without risking it: if there is a short or a part in backwards, Portwright cuts the
power within tens of milliseconds instead of letting it burn.

== Steps

#steps(cli: [
  ```sh
  pw power totals --reset                # the peak current counts from here
  pw power on --trip 0.1                 # cut above 0.1 A
  pw power status                        # is the plug's VBUS on, or did it trip?
  pw power meter                         # the current now
  pw power totals                        # the peak current since the reset
  pw power on --trip 0.3                 # once it looks sane, a looser limit for normal work
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.meter.reset_totals()
  pw.power.on(trip=0.1)
  time.sleep(1.0)
  peak = pw.meter.totals().peak_current
  if pw.power.state.tripped:
      raise SystemExit(f"short? {pw.power.state.trip_reason} at {peak * 1e3:.0f} mA")
  ```
])

== What you should see

A healthy board settles at its idle current well under the trip. A board with a short trips: `pw power status` then
shows `tripped (over-current)` and the plug stays off until the next `pw power on`. The Python script above stops with an
error, so a production script can do the same.

#safety[The firmware checks the trip current, the voltage, and the power about every 15 ms. A comparator also cuts the
  plug when the current goes over 5 A, without waiting for the firmware. This protects a board from burning; it is not a
  fuse rated for a dead short at 20 V.]

== What next

- Lab "The first 50 milliseconds": measure the startup peak to pick a tight trip.
