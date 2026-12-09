"""What a refused call and a wrong argument look like in Python: a `DeviceError` with its kind and the item that
refused, and a `ValueError` raised before anything is sent.

The book's page "Python in full" shows it and its output (portwright-py/tests/test_book_advanced_python.py).
"""

# --8<-- [start:main]
import portwright


def main(pw):
    pw.power.off()
    try:
        pw.power.cycle(off=1.0)  # a cycle needs the power on
    except portwright.DeviceError as e:
        print(f"refused: kind {e.kind}, item {e.item}")

    try:
        pw.meter.watch(interval=-1.0)
    except ValueError as e:
        print(f"not sent: {e}")
# --8<-- [end:main]


if __name__ == "__main__":
    with portwright.open() as pw:
        main(pw)
