"""pytest fixtures for hardware tests with Portwright: `dongle` opens it once per session, and `dut` gives each test
the board on Portwright's plug freshly powered and records its energy and peak current in the report.

The book's page "A pytest fixture" shows it (portwright-py/tests/test_book_adv_automation.py runs it on the mock).
"""

# --8<-- [start:conftest]
import time

import portwright
import pytest


def pytest_addoption(parser):
    parser.addoption("--portwright", help="the Portwright to use: serial number, index, USB path, or label")


@pytest.fixture(scope="session")
def dongle(request):
    with portwright.open(request.config.getoption("--portwright")) as pw:
        yield pw


@pytest.fixture
def dut(dongle, record_property):
    dongle.power.off()
    time.sleep(0.5)  # let the board's capacitors discharge
    dongle.meter.reset_totals()
    dongle.power.on(trip=1.0)

    yield dongle

    totals = dongle.meter.totals()
    record_property("energy_mwh", round(totals.energy_wh * 1000, 2))
    record_property("peak_ma", round(totals.peak_current * 1000))
    state = dongle.power.state
    dongle.power.off()
    assert not state.tripped, f"Portwright cut the power: {state.trip_reason}"
# --8<-- [end:conftest]
