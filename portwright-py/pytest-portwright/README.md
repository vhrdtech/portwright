# pytest-portwright

A pytest plugin for hardware tests with the Portwright USB Type-C dongle. The `dut` fixture gives each test the device on the dongle's plug freshly powered, with its console and its meter, and holds the dongle's lock for the session. The report gets each test's energy and peak current, and a failed test shows the console output.

```python
def test_boots(dut):
    dut.console.expect("boot ok", timeout=5)
    assert dut.meter.totals().peak_current < 0.8
```

```console
$ uv run pytest --portwright bench-1 --portwright-uart 115200 --portwright-orientation normal -v
```

Set the cable orientation of the plug's SBU lines (`normal` or `swapped`) on a bench with a console. The default, `auto`, reads it when the console opens, before the board has power, so it takes `normal` until the firmware learns to find it once the board is up.

Documentation: <https://vhrdtech.github.io/portwright/advanced/pytest_fixture/>
