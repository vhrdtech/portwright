#import "../lib.typ": *

#show: lab.with(
  title: [How long does it take to boot?],
  time: "20 min",
  needs: ([Portwright], [a board that prints its boot messages on a UART on its USB-C SBU pins]),
  features: ("CLI-38", "FW-7", "FW-97", "API-12", "CLI-11", "CLI-77"),
)

== Goal

Measure the time from power-on to each line that a board prints while it starts, and see what each phase costs in current.
Compare two firmware versions, and find out which step makes the start slow.

== Setup

Portwright switches the power, reads the console, and measures the current, all on one clock. So the time of a line does
not depend on how fast the computer is.

#photo[A dev board on Portwright's plug, the boot timeline open in a browser]

== Steps

Portwright's SBU lines, which carry the console, work at the VIO level. VIO is off after a start, so set it to the I/O
voltage of the board first.

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                         # the board's I/O voltage
  pw trace record --power-cycle --for 5s --baud 115200 --out old.jsonl
  pw trace view old.jsonl                # each line with its time and its current
  # flash the other firmware version, then:
  pw trace record --power-cycle --for 5s --baud 115200 --out new.jsonl
  pw trace view new.jsonl
  pw trace view new.jsonl --html boot.html    # the same as a page for the browser
  ```
])

== What you should see

`pw trace view` lists each line with the mean and peak current until the next one. A long gap between two lines is the step
to look at: a crystal that starts slowly, a sensor that needs time, or a radio calibration. A gap with a high current costs
energy at each start, which matters for a board that wakes up often.

#tip[Record each version a few times. If the times differ from run to run by more than the two versions do, the difference
  between the versions means nothing.]

#todo[The steps ran on the simulated board only. Paste a real timeline from rev B.]

== What next

- Lab "Logs next to current": the same recording while the board works.
