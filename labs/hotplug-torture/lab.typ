#import "../lib.typ": *

#show: lab.with(
  title: [Hot-plug torture],
  time: "30 min + the run",
  needs: ([Portwright], [the USB device under test], [its VID:PID (`lsusb`)]),
  features: ("CLI-26", "CORE-4"),
)

== Goal

Plug and unplug a USB device a thousand times without touching it, and count the times it didn't come back or came
back slowly. Firmware USB stacks and host drivers fail here in ways a person never reproduces by hand.

== Steps

#steps(cli: [
  ```sh
  pw power on
  for i in $(seq 1000); do
    pw usb cycle --off 500ms --wait c0de:cafe --timeout 5s || echo "round $i failed"
  done | tee hotplug.log
  grep -c failed hotplug.log             # how many rounds failed
  pw usb cycle --off 500ms --with-power --wait c0de:cafe     # one round with VBUS too
  ```
], python: [
  ```python
  import portwright, statistics
  pw = portwright.open()
  pw.power.on()
  times, failed = [], 0
  for i in range(1000):
      try:
          times.append(pw.usb.cycle(off=0.5, wait_for="c0de:cafe", timeout=5.0))
      except portwright.Timeout:
          failed += 1
          pw.power.cycle(off=2.0)            # bring it back for the next round
  print(f"failed {failed}, median {statistics.median(times):.2f} s, max {max(times):.2f} s")
  ```
])

== What you should see

A healthy device comes back every time in a steady 0.3-1.5 s. A slow tail or a few failures point at the device's
USB stack (it misses a reset) or the host driver. The log file has the time of every attempt for a histogram.

== What next

- Lab "Pull the plug at the worst moment": the same idea for power instead of data.
