#import "../lib.typ": *

#show: lab.with(
  title: [Hardware tests with pytest],
  time: "30 min",
  needs: ([Portwright], [a device under test], [Python with uv]),
  features: ("CORE-4", "CORE-9", "API-14", "CLI-77", "FW-97"),
)

== Goal

Write tests for a USB device as ordinary pytest tests: a fixture gives each test a freshly powered device and its
console, and puts its power numbers into the report.

== Steps

The console runs over Portwright's SBU lines, which work at the VIO level. VIO is off after a start, so the option
`--portwright-vio` sets it to the I/O voltage of the device.

#steps(python: [
  ```sh
  uv add --dev pytest pytest-portwright
  ```
  ```python
  # test_device.py
  def test_boots(dut):                       # dut: power-cycled, console open, meter running
      dut.console.expect("boot ok", timeout=5)

  def test_idle_current(dut):
      dut.console.expect("idle")
      assert dut.meter.measure(5).mean_current < 0.020

  def test_survives_unplug(dut):
      dut.usb.cycle(off=1.0, wait_for="c0de:cafe")
      dut.console.expect("usb reconnected")
  ```
  ```sh
  uv run pytest -v --portwright bench-1 --portwright-uart 115200 --portwright-vio 3.3
  ```
])

== What you should see

Each test starts from a clean power-on; the report shows energy and peak current per test, and a failing test keeps
the console output in its report.

== What next

- Lab "A test farm": many boards on one PC. Run the same tests for each board with its own `--portwright`.
