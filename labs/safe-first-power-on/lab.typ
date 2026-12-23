#import "../lib.typ": *

#show: lab.with(
  title: [Safe first power-on],
  time: "10 min",
  needs: ([Portwright], [a freshly assembled board with a USB-C port]),
  features: ("API-11", "FW-114", "CLI-11", "CLI-87", "API-12", "FW-76", "CORE-4"),
)

== Goal

Power a board for the first time without risking it: if there is a short or a part in backwards, Portwright cuts the
power within tens of milliseconds instead of letting it burn.

== Steps

Before the first power-on, measure the resistance between VBUS and GND on the board with a multimeter. A few ohms or less
is a short: find it first.

A healthy board also draws a short, high current at the start, because its input capacitors charge. A low limit alone would
cut the power on that peak. The option `--trip-delay` leaves the current unchecked for a set time after each switch-on, so
the limit can stay low.

#steps(cli: [
  ```sh
  pw power off
  pw power totals --reset                    # the peak current counts from here
  pw power on --trip 0.3 --trip-delay 50ms   # after 50 ms, cut above 0.3 A
  pw power meter                             # the current now
  pw power totals                            # the peak current since the reset
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.off()
  pw.meter.reset_totals()
  status = pw.power.on(trip=0.3, trip_delay=0.05)
  if status.tripped:
      raise SystemExit(f"short? {status.trip_reason}")
  print(f"on, now {pw.meter.read().current * 1e3:.0f} mA")
  print(f"peak {pw.meter.totals().peak_current * 1e3:.0f} mA")
  ```
])

== What you should see

A healthy board stays on and settles at its idle current, and the totals show the peak of its input capacitors. With a
short, `pw power on` prints `tripped (over-current)` with the peak and exits with code 1. The plug stays off until the
next `pw power on`. Do not try again with a higher limit until you know what the board should draw: look for the fault
first. The Python script stops with an error in this case, so a production script can do the same.

#safety[During the trip delay, only the 5 A comparator, the over-voltage check, and the check for a current that flows back
  protect the board. Keep the delay short: 50 ms is enough for most input capacitors.]

#safety[The firmware checks the trip current, the voltage, and the power about every 15 ms. A comparator also cuts the
  plug when the current goes over 5 A, without waiting for the firmware. This protects a board from burning; it is not a
  fuse rated for a dead short at 20 V.]

== What next

- Lab "The first 50 milliseconds": measure how high the startup peak of a good board is, and how long it lasts.
