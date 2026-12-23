#import "../lib.typ": *

#show: lab.with(
  title: [Who feeds whom?],
  time: "10 min",
  needs: ([Portwright], [a phone that can charge other devices, or a USB-C power bank]),
  features: ("API-12", "CLI-11", "CORE-4", "FW-98", "FW-74", "API-24", "CLI-25", "CLI-28"),
)

== Goal

See which way power flows through Portwright, and learn what the sign of the current means: does the computer charge the
power bank, or does the power bank feed the computer?

== Setup

Portwright in the computer, a power bank (or a phone with reverse charging) on its plug.

#photo[Laptop, Portwright, power bank, with an arrow drawn for the direction]

#safety[Two supplies on one VBUS can damage each other. Portwright refuses to turn the plug on while the device's voltage
  is more than 1 V above the computer's, but two supplies of about 5 V pass this check. So first read the plug's voltage
  with the switch off. If it is above 1 V, the bank supplies power by itself: stop here and do not turn the plug on.]

== Steps

#steps(cli: [
  ```sh
  pw power off
  pw adc read vbus_plug         # close to 0 V: the bank waits for power; above 1 V: stop
  pw power on --trip 2          # cut above 2 A in either direction
  pw power watch                # positive: the computer charges the bank; negative: the bank feeds back
  pw power off
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.off()
  if pw.meter.vbus_plug() > 1.0:
      raise SystemExit("the bank supplies power by itself")
  pw.power.on(trip=2.0)
  for m in pw.meter.watch(interval=0.5, count=10):
      print(f"{m.current:+.3f} A", "to the bank" if m.current > 0 else "from the bank")
  ```
])

#cc-open()

#todo[Portwright cannot ask the power bank to be the source yet: choosing the role on the plug's CC lines is not built
  (`API-24`, `CLI-25`), and neither is a direction column in `pw power watch` (`CLI-28`).]

== What you should see

The current is positive while the computer charges the bank, and falls towards zero when the bank is full. If it turns
negative, the bank feeds the computer: turn the plug off with `pw power off`. Values within 20 mA of zero say nothing about
the direction, because the meter has an offset of up to that size.

== What next

- Lab "Charge a laptop from a power bank, through Portwright": the other direction, on purpose and metered.
