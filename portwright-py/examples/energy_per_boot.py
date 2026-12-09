"""Energy per operation: the energy the board on Portwright's plug takes to start up, above what it takes when idle,
measured five times.

Run it with the board on Portwright's plug: `uv run energy_per_boot.py`. The book's page "Energy per operation"
shows it and its output (portwright-py/tests/test_book_adv_automation.py checks both against the mock).
"""

# --8<-- [start:main]
import statistics
import time

import portwright

START_UP_S = 1.2  # the board is idle after this long


def energy_for(pw, seconds):
    """Energy in J the board takes in the next `seconds`, and the time the meter counted it for."""
    pw.meter.reset_totals()
    time.sleep(seconds)
    totals = pw.meter.totals()
    return totals.energy, totals.since


def main(pw, runs=5):
    results = []
    for _ in range(runs):
        pw.power.off()
        time.sleep(0.5)  # let the board's capacitors discharge
        pw.power.on(trip=1.0)
        start_up_j, start_up_s = energy_for(pw, START_UP_S)
        idle_j, idle_s = energy_for(pw, 2.0)
        idle_w = idle_j / idle_s
        above_idle_j = start_up_j - idle_w * start_up_s
        results.append(above_idle_j)
        print(
            f"start-up {start_up_j * 1000:5.1f} mJ in {start_up_s:.2f} s, idle {idle_w * 1000:5.1f} mW"
            f"  ->  {above_idle_j * 1000:5.1f} mJ above idle"
        )
    pw.power.off()
    mean_mj = statistics.mean(results) * 1000
    print(f"mean {mean_mj:.1f} mJ, standard deviation {statistics.stdev(results) * 1000:.1f} mJ")
# --8<-- [end:main]


if __name__ == "__main__":
    with portwright.open() as pw:
        main(pw)
