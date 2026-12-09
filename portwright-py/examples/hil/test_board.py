"""Hardware tests of the board on Portwright's plug. Each test gets the board freshly powered from the `dut` fixture
in conftest.py, and the meter counts its totals from power-on.
"""

# --8<-- [start:tests]
import time
from statistics import mean


def test_start_up_peak(dut):
    time.sleep(0.5)
    assert dut.meter.totals().peak_current < 0.8


def test_idle_current(dut):
    time.sleep(1.5)  # the board is idle after its start-up
    readings = []
    for _ in range(10):
        readings.append(dut.meter.read().current)
        time.sleep(0.1)
    assert 0.035 < mean(readings) < 0.050
# --8<-- [end:tests]
