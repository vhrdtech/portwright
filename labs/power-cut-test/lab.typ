#import "../lib.typ": *

#show: lab.with(
  title: [Pull the plug at the worst moment],
  time: "30 min + the run",
  needs: ([Portwright], [a device that writes to flash: a data logger, a board with a settings store]),
  features: ("CLI-11", "FW-32", "CLI-35", "CLI-77", "FW-97", "CORE-4", "CORE-9"),
)

== Goal

Cut the power at random moments while the device writes its flash, thousands of times, and check it boots and its
data is intact every time. This is how a settings store or a file system proves it is power-cut safe.

== Steps

Portwright's SBU lines, which carry the console, work at the VIO level. VIO is off after a start, so set it to the I/O
voltage of the device first.

#steps(cli: [
  ```bash
  pw power on
  pw vio set 3.3
  # cut at a random point 0-200 ms after the device prints "writing", then check its boot message
  for i in $(seq 1000); do
    pw uart expect "writing" --timeout 10s
    cut=$(printf '0.%03d' $((RANDOM % 200)))      # seconds
    sleep "$cut"
    pw uart expect "boot ok" --power-cycle 50ms --timeout 5s || { echo "round $i failed, cut after $cut s"; break; }
  done
  pw power pulse --off 300us            # a dropout shorter than a cycle: brown-out, not a cut
  ```
], python: [
  ```python
  import portwright, random
  pw = portwright.open()
  pw.power.on()
  pw.vio.level = 3.3
  with pw.uart.plug.open(baud=115200) as con:
      for i in range(1000):
          con.expect("writing", timeout=10)
          cut = random.uniform(0, 0.2)
          print(f"round {i}: cut after {cut * 1000:.0f} ms")
          pw.power.cycle(after=cut, off=0.05)    # timed by the firmware
          con.expect("boot ok", timeout=5)       # raises portwright.Timeout on a bad boot
  ```
])

== What you should see

Each round prints the matched lines or the cut time. A store that isn't power-cut safe fails within a few hundred
rounds, often at the same spot of its write sequence: the cut time tells where. The shell loop adds the delay of starting
`pw` to each cut; the Python script lets Portwright's own timer wait.

#tip[`pw power pulse` makes a short dropout, timed by the firmware. The power switch needs about 2 ms to turn on again, so
  the device sees a dropout of 2 ms or more. Its brown-out detector and its capacitors decide whether it notices: sweep
  the length to find where it starts to reset.]

== What next

- Lab "A week-long soak test": power cuts and USB cuts together, for days.
