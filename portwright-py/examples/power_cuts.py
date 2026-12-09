"""Power-cut test: cut the power of the board on Portwright's plug at a random moment of its start-up, again and
again, and check after each cut that the board still starts up to its idle current.

Run it with the board on Portwright's plug: `uv run power_cuts.py`. The book's page "Power-cut and hotplug tests"
shows it and its output (portwright-py/tests/test_book_adv_automation.py checks both against the mock).
"""

# --8<-- [start:main]
import random
import statistics
import time

import portwright

START_UP_S = 1.2  # the board is idle after this long
IDLE_A = (0.035, 0.050)  # the board's idle current, from its own recordings


def idle_current(pw):
    """The mean of 10 readings over 1 s."""
    readings = []
    for _ in range(10):
        readings.append(pw.meter.read().current)
        time.sleep(0.1)
    return statistics.mean(readings)


def main(pw, rounds=10, seed=None):
    rng = random.Random(seed)
    pw.power.on(trip=1.0)
    failed = 0
    for n in range(1, rounds + 1):
        pw.power.cycle(off=0.2)  # a fresh start
        cut_s = rng.uniform(0.0, START_UP_S)
        time.sleep(cut_s)
        drawing = pw.meter.read().current
        pw.power.cycle(off=0.2)  # the cut

        time.sleep(START_UP_S)
        idle = idle_current(pw)
        ok = IDLE_A[0] <= idle <= IDLE_A[1]
        failed += not ok
        print(
            f"{n:3}  cut {cut_s * 1000:4.0f} ms after power-on at {drawing * 1000:5.1f} mA"
            f"  ->  idle {idle * 1000:4.1f} mA  {'ok' if ok else 'FAILED'}"
        )
    pw.power.off()
    print(f"{rounds - failed} of {rounds} cuts survived")
    return failed
# --8<-- [end:main]


# --8<-- [start:open]
if __name__ == "__main__":
    with portwright.open() as pw:
        raise SystemExit(1 if main(pw, rounds=1000) else 0)
# --8<-- [end:open]
