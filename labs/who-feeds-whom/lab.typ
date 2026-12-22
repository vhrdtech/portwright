#import "../lib.typ": *

#show: lab.with(
  title: [Who feeds whom?],
  time: "10 min",
  needs: ([Portwright], [a phone that can charge other devices, or a USB-C power bank]),
  features: ("API-12", "CLI-11", "CORE-4", "API-24", "CLI-25", "CLI-28"),
)

== Goal

See which way power flows through Portwright, and learn what the sign of the current means: does the computer charge the
power bank, or does the power bank feed the computer?

== Setup

Portwright in the computer, a power bank (or a phone with reverse charging) on its plug.

#photo[Laptop, Portwright, power bank, with an arrow drawn for the direction]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw power watch                # positive: the computer charges the bank; negative: the bank feeds back
  pw power off
  ```
], python: [
  ```python
  import portwright
  pw = portwright.open()
  pw.power.on()
  for m in pw.meter.watch(interval=0.5, count=10):
      print(f"{m.current:+.3f} A", "to the bank" if m.current > 0 else "from the bank")
  ```
])

#todo[Portwright cannot ask the power bank to be the source yet: choosing the role on the plug's CC lines is not built
  (`API-24`, `CLI-25`), and neither is a direction column in `pw power watch` (`CLI-28`).]

== What you should see

The current is positive while the computer charges the bank, and falls towards zero when the bank is full.

#safety[Two sources on one VBUS can damage each other. If the current is negative, the bank feeds the computer: turn the
  plug off with `pw power off`.]

== What next

- Lab "Charge a laptop from a power bank, through Portwright": the other direction, on purpose and metered.
