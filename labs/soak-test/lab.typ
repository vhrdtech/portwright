#import "../lib.typ": *

#show: lab.with(
  title: [A week-long soak test],
  time: "1 h to set up, a week to run",
  needs: ([Portwright], [your device under test], [a computer that stays on]),
  features: ("CLI-43", "CLI-26", "FW-32", "CLI-35", "FW-29", "FW-31", "FW-97", "CLI-77"),
)

== Goal

Find the rare bugs: let your device live through days of random but realistic events (power cuts, unplugs, short
dropouts, reconnects), check after each that it recovers, and log everything for the morning.

#todo[`pw soak` is not built (`CLI-43`). Everything it calls exists, so a script with `pw power cycle`, `pw usb cycle`,
  `pw power pulse`, and `pw uart expect` does the same today, without the report and the replay.]

== Steps

The check reads the console over Portwright's SBU lines, which work at the VIO level. VIO is off after a start, so set it to
the I/O voltage of the device before the test.

#steps(cli: [
  ```toml
  # soak.toml
  [check]
  after_each = "pw uart expect 'ready' --timeout 20s"

  [[event]]
  kind = "power-cycle"
  off = "200ms..5s"
  weight = 3

  [[event]]
  kind = "usb-cycle"
  off = "100ms..2s"
  weight = 3

  [[event]]
  kind = "power-pulse"
  off = "200us..20ms"          # the switch needs about 2 ms to turn on again
  weight = 2

  [[event]]
  kind = "idle"
  for = "1m..30m"
  weight = 5
  ```
  ```sh
  pw power on
  pw vio set 3.3
  pw soak soak.toml --for 7d --seed 42 -o soak.jsonl
  pw soak report soak.jsonl         # events, failures with the console before each, recovery times
  pw soak replay soak.jsonl --from 1834   # rerun the events that led to failure #3, same seed
  ```
])

== What you should see

Most events pass. A failure is logged with the event, its parameters, the console lines before it and the meter's
trace; `replay` repeats the same sequence, so a once-a-week bug reproduces in minutes.

== What next

- Lab "A rack console from dongles": a soak test for each board in a rack.
