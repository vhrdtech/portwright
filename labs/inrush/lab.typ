#import "../lib.typ": *

#show: lab.with(
  title: [The first 50 milliseconds],
  time: "15 min",
  needs: ([Portwright], [a device with big input capacitors: a dev board, a USB hub, a display]),
  features: ("API-12", "API-11", "FW-114", "CLI-11", "CORE-4", "API-26", "CLI-29"),
)

== Goal

Capture the current spike when a device is switched on, how high it goes and how long the device takes to settle.
That decides whether it trips a laptop port and how to set Portwright's trip limit.

== Steps

#steps(cli: [
  ```sh
  pw power off
  pw power totals --reset
  pw power watch --samples --count 2800 -f jsonl > inrush.jsonl &   # every sample of the meter, for 2 s
  sleep 0.5
  pw power on
  wait
  jq -s 'max_by(.current_ma)' inrush.jsonl      # the sample with the highest current
  pw power totals                               # the peak current since the reset
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.power.off(); time.sleep(0.5)        # let the device's capacitors discharge
  pw.meter.reset_totals()
  pw.power.on(); time.sleep(0.5)
  print(f"peak {pw.meter.totals().peak_current:.2f} A")
  ```
])

#todo[The meter takes about 1400 samples per second, one every 0.7 ms, so a shorter spike can fall between two samples. A
  capture at 50 000 samples per second is not built (`API-26`, `CLI-29`).]

== What you should see

A board with 100 µF on its input draws 1-3 A for a millisecond or two, then drops to its running current. The
samples can show the spike that `pw power watch`, with its few readings a second, misses.

#safety[USB 2.0 allows 10 µF of input capacitance on a device; a big inrush can make a laptop port cut out.]

#tip[A limit below the inrush peak trips at every start. Give `pw power on --trip` a `--trip-delay` that is longer than the
  spike, such as 50 ms, and the limit can stay close to the running current.]

== What next

- Lab "Safe first power-on": use what you measured to choose the trip delay and the limit.
