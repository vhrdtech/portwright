#import "../lib.typ": *

#show: lab.with(
  title: [Reviving a hung board],
  time: "20 min",
  needs: ([Portwright], [a board that sometimes hangs: a single-board computer, a dev board on a long test]),
  features: ("CLI-11", "CORE-4", "CLI-33", "FW-31"),
)

== Goal

Power-cycle a device automatically when it stops answering, from a script on the computer.

== Steps

#steps(cli: [
  ```sh
  # ping the board every 10 s, cycle it after 3 missed answers in a row
  pw power on
  misses=0
  while sleep 10; do
    if ping -c1 -W2 sbc.local > /dev/null; then misses=0; else misses=$((misses + 1)); fi
    if [ "$misses" -eq 3 ]; then
      date; pw power cycle --off 2s
      misses=0; sleep 60                 # time to boot
    fi
  done
  ```
], python: [
  ```python
  import portwright, subprocess, time
  pw = portwright.open()
  pw.power.on()
  misses = 0
  while True:
      ok = subprocess.run(["ping", "-c1", "-W2", "sbc.local"]).returncode == 0
      misses = 0 if ok else misses + 1
      if misses == 3:
          pw.power.cycle(off=2.0); misses = 0; time.sleep(60)
      time.sleep(10)
  ```
])

#todo[A watchdog in Portwright itself, which watches a pin or a line on the board's UART and also works while the computer
  sleeps, is not built (`CLI-33`, `FW-31`).]

== What you should see

The shell script prints the date and time of every power cycle, so its output shows how often the board hung over a week.
Unplug the board's network cable to test it: the power goes off after three missed answers.

== What next

- Lab "A test farm": a watchdog for each board in a rack.
