"""First steps in Python: open Portwright, switch on the power of the device on its plug, and read the meter.

Run it with the device on Portwright's plug: `uv run first_steps.py`. The book's page "First steps in Python"
shows it and its output (portwright-py/tests/test_book_basic_scripting.py checks both against the mock).
"""

# --8<-- [start:main]
import portwright


def main(pw):
    info = pw.info()
    print(f"{info.board}, {info.firmware}")

    status = pw.power.on(trip=2.0)  # cut the power above 2 A
    print(f"power: {status.state}")

    for reading in pw.meter.watch(interval=0.5, count=4):
        print(f"{reading.voltage:.3f} V  {reading.current * 1000:6.1f} mA")

    totals = pw.meter.totals()
    print(f"{totals.charge_mah:.2f} mAh in {totals.since:.0f} s, peak {totals.peak_current:.2f} A")
# --8<-- [end:main]


# --8<-- [start:open]
if __name__ == "__main__":
    try:
        with portwright.open() as pw:
            main(pw)
    except portwright.NoDevice as e:
        raise SystemExit(f"no Portwright: {e}")
# --8<-- [end:open]
