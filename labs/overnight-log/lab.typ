#import "../lib.typ": *

#show: lab.with(
  title: [A night of power],
  time: "10 min + a night",
  needs: ([Portwright], [a device to charge or run overnight: phone, earbuds case, a board on a test]),
  features: ("API-12", "CLI-11", "FW-29", "CLI-29", "FW-74"),
)

== Goal

Record a whole charge cycle, or a night of a device running, and plot it in the morning. Learn where a phone's
charger slows down (constant current, then constant voltage) and how much energy a full charge takes.

== Setup

Keep the computer awake for the night and on its charger: `pw` can only log while the computer runs.

#photo[Phone charging through Portwright on the nightstand, laptop next to it]

== Steps

#steps(cli: [
  ```sh
  pw power on
  pw power totals --reset
  pw power watch --interval 1s --count 36000 -f jsonl > night.jsonl     # 10 hours, one reading a second
  # morning:
  pw power totals                      # charge, energy, and peak current since the reset
  ```
], python: [
  ```python
  import matplotlib.pyplot as plt      # uv add matplotlib pandas
  import pandas as pd
  df = pd.read_json("night.jsonl", lines=True)      # t_s, vbus_in_v, current_ma, power_mw
  df.plot(x="t_s", y="power_mw"); plt.show()
  ```
])

#cc-open()

#todo[Portwright does not keep a history of its own yet, so a computer that goes to sleep leaves a hole in the log
  (`FW-29`). `pw` cannot summarise or draw a log file either (`CLI-29`).]

== What you should see

A phone charges at full current for most of the way (the flat part of the plot), then the current falls off over the
last 20 % while the voltage stays put. Energy in is 10 to 30 % more than the battery's rated Wh: that is the
charging loss.

== What next

- Lab "Is it really asleep?": what the phone draws once it's full.
- Lab "Energy per operation": the same totals around a single action in a test.
