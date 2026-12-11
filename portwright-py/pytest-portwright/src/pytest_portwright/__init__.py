"""pytest plugin for hardware tests with a Portwright dongle: the `dut` fixture gives each test the device on the plug
freshly powered, with its console and meter, and the report gets each test's energy and peak current.

    def test_boots(dut):
        dut.console.expect("boot ok", timeout=5)
        assert dut.meter.totals().peak_current < 0.8

Run with `pytest --portwright bench-1 --portwright-uart 115200`. The plugin loads by itself once installed.
"""

from .plugin import Device, Dut, Settings

__all__ = ["Device", "Dut", "Settings"]
