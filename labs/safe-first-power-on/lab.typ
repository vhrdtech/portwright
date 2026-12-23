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

Before the first power-on, measure the resistance between VBUS and GND on the board with a multimeter. A few ohms or less
is a short: find it first.

A healthy board also draws a short, high current at the start, because its input capacitors charge. A low limit can cut the
power on that peak alone. So start low, read the peak, and raise the limit once.

#steps(cli: [
  ```sh
  pw power off
  pw power totals --reset                # the peak current counts from here
  pw power on --trip 0.3                 # cut above 0.3 A
  sleep 1
  pw power status                        # is the plug's VBUS on, or did it trip?
  pw power totals                        # the peak current since the reset
  # it tripped: try once more with a higher limit
  pw power on --trip 1
  sleep 1
  pw power status                        # a healthy board stays on now
  pw power meter                         # the current now
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.power.off()
  for trip in (0.3, 1.0):                  # the second try is for the input capacitors
      pw.meter.reset_totals()
      pw.power.on(trip=trip)
      time.sleep(1.0)
      peak = pw.meter.totals().peak_current
      if not pw.power.state.tripped:
          break
  else:
      raise SystemExit(f"short? {pw.power.state.trip_reason} at {peak * 1e3:.0f} mA")
  print(f"on with a limit of {trip} A, peak {peak * 1e3:.0f} mA")
  ```
])

== What you should see

A healthy board may trip at 0.3 A, stays on at 1 A, and settles at its idle current. A board with a short trips both times:
`pw power status` shows `tripped (over-current)`, and the plug stays off until the next `pw power on`. Do not try a third
time with a higher limit: look for the fault. The Python script stops with an error in this case, so a production script
can do the same.

#safety[The firmware checks the trip current, the voltage, and the power about every 15 ms. A comparator also cuts the
  plug when the current goes over 5 A, without waiting for the firmware. This protects a board from burning; it is not a
  fuse rated for a dead short at 20 V.]

== What next

- Lab "The first 50 milliseconds": measure the startup peak of a good board, and set the limit just above it.
