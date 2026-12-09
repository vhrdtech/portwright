"""Find a trip current that lets a board start: try each limit, watch the board for half a second, and report
whether the power guard cut it. Then print the inrush peak from the totals.

Run it with the board on Portwright's plug: `uv run trip_finder.py`, or `uv run trip_finder.py bench-1` to pick a
dongle. The book's page "Python in full" shows it and its output (portwright-py/tests/test_book_advanced_python.py
checks both against the mock).
"""

# --8<-- [start:main]
import sys

import portwright

TRIPS_A = (0.3, 0.5, 1.0)


def main(pw):
    pw.meter.reset_totals()
    for trip in TRIPS_A:
        pw.power.on(trip=trip)
        for _ in pw.meter.watch(interval=0.1, count=5):
            pass  # half a second for the board to start
        status = pw.power.state
        if status.tripped:
            print(f"trip {trip:.1f} A: cut, {status.trip_reason}")
        else:
            print(f"trip {trip:.1f} A: runs")
            break
    totals = pw.meter.totals()
    print(f"inrush peak {totals.peak_current:.2f} A")
    pw.power.off()
# --8<-- [end:main]


# --8<-- [start:open]
if __name__ == "__main__":
    selector = sys.argv[1] if len(sys.argv) > 1 else None
    try:
        with portwright.open(selector) as pw:
            main(pw)
    except portwright.NoDevice as e:
        raise SystemExit(f"no Portwright: {e}")
# --8<-- [end:open]
