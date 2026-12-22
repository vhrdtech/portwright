#import "../lib.typ": *

#show: lab.with(
  title: [Logs next to current],
  time: "30 min",
  needs: ([Portwright], [a board that prints its log on a UART on its USB-C SBU pins]),
  features: ("CLI-38", "FW-7", "FW-97", "API-12", "CLI-77", "FW-34"),
)

== Goal

See which line of your firmware's log goes with which current spike: Portwright reads the board's console and stamps it
with the same clock as its power meter.

== Steps

Portwright's SBU lines work at the VIO level, which is off after a start, so set VIO to the I/O voltage of the board
before you record.

#steps(cli: [
  ```sh
  pw power on
  pw vio set 3.3                         # the board's I/O voltage
  pw trace record --power-cycle --for 30s --baud 115200 --out trace.jsonl
  pw trace view trace.jsonl              # the current from each log line to the next
  pw trace view trace.jsonl --html trace.html     # the same as a page for the browser
  ```
])

== What you should see

`pw trace view` shows each log line with the mean and peak current and the charge until the next line. A radio
transmission, a flash write or a display refresh shows up next to the line that started it, so "where does the energy go"
becomes a list of lines.

#todo[A log over SWD (RTT, defmt) needs the reader on the dongle, which is not built (`FW-34`).]

== What next

- Lab "Energy per operation": put numbers on the spikes you found.
