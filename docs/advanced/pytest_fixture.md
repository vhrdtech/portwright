---
level: advanced
icon: lucide/flask-conical
---

# Hardware tests with pytest

A shell script checks a few numbers well. A larger set of hardware tests needs names, reports, and a clean start for
each test, and [pytest](https://docs.pytest.org/) gives you all three. The `pytest-portwright` plugin adds a fixture
that gives each test a freshly powered board on Portwright's [[plug]], with the board's console open. The plugin also
records the board's energy and peak current in the test report.

## What a fixture does

A fixture is a function that prepares something a test needs and cleans up after the test. A test asks for a fixture
by naming it as an argument, and pytest runs the fixture before the test. The fixture hands over a value with
`yield`, and the code after the `yield` runs when the test is done, whether it passed or failed.

The plugin's fixture is named `dut`, for the [[device under test]]. Install the plugin next to pytest, and every test
can ask for `dut` without an import:

```sh
uv add --dev pytest pytest-portwright
```

## The dut fixture

<figure class="vz-figure" id="fig:fixture-steps" markdown="0">
--8<-- "docs/figures/fixture_steps.svg"
<figcaption>The <code>dut</code> fixture runs its steps around every test. The steps before <code>yield</code> prepare the board,
and the steps after it record the totals and turn the power off.</figcaption>
</figure>

The `dut` fixture does these steps before each test:

1. Turns the power off and waits 0.5 s, so that the board's capacitors discharge and it starts from the same state
   every time.
2. Resets the meter's totals, so that they count from this test's power-on.
3. Opens the [[plug]]'s UART as the board's console, so that the console keeps the board's boot log.
4. Turns the power on with a current limit of 1 A for the [[power guard]].

After the test, the plugin reads the meter's totals and records the energy and the peak current in the report. If the
power guard cut the power during the test, the test fails with the reason, such as
`Portwright cut the power: over_current`. Then the fixture turns the power off and closes the console.

The plugin locks the [[dongle]] for the whole test session, the same way as `pw device lock`. Another job that tries
to use the dongle meanwhile gets an error that names the pytest run.

The `dut` object gives the test the parts of the dongle it needs:

| Attribute | What it is |
|---|---|
| `dut.power` | The power switch of the plug, the same as `pw.power` |
| `dut.meter` | The power meter, with totals counted from this test's power-on |
| `dut.console` | The plug's UART, open since before power-on (see [The console](#the-console)) |
| `dut.usb` | The USB data lines of the plug |
| `dut.header` | The header pins |
| `dut.dongle` | The whole dongle, for everything else |

## The tests

These three tests check that the board boots, its start-up peak, and its idle current, with the same limits as the
[CI runner's script](ci_runner.md#the-test-script):

```python title="hil/test_board.py"
--8<-- "portwright-py/examples/hil/test_board.py:tests"
```

The idle test waits 1.5 s for the board to finish its start-up. Then it takes 10 readings, 100 ms apart, and checks
their mean. The example board blinks an LED once a second. The mean over 1 s includes one blink, so it reads a little
above the idle current alone.

## The console

The console is the [[plug]]'s UART, which the board prints its log on. The fixture opens it before the power goes on, so
the console holds everything the board printed since power-on. The console stays off unless you give its baud rate,
because the UART drives the plug's SBU pins.

The call `dut.console.expect("app: idle")` waits for a line that contains `app: idle` and returns that line. The search
starts after the line that the last `expect` matched, so a line that came before the call is found too. A line that
matches one of the `fail_on` patterns raises `portwright.ExpectFailed`, and no match within `timeout` seconds raises
`portwright.Timeout`. With `regex=True`, the pattern is a regular expression.

To talk to the board's shell, send a command with `dut.console.sendline("version")` and wait for its answer with
`expect`. The property `dut.console.log` holds the console's output as text.

### The signal level

The console runs at [[VIO]], which is off when the [[dongle]] starts unless its setting `vio_at_boot` gives a level.
Set the option `portwright_vio` to the I/O voltage of your board, for example `3.3`. The plugin sets VIO for the session and puts the old level back at the end. Without
the option, VIO stays as it is, and a test that opens the console while VIO is off ends with an error.

### The cable orientation

The console's transmit and receive lines follow the cable orientation of the [[plug]]'s SBU pins. Set the orientation
of your bench with the option `portwright_orientation`:

- `normal` or `swapped` fixes the orientation. If the console stays empty, the bench uses the other one.
- `auto`, the default, finds the orientation once the board has power: it listens on both lines and keeps the one
  that carries the board's first line, so the boot output is not lost.

When a test fails, the report shows the console's output in a section named `portwright console`. You see what the
board printed up to the failure without running the test again.

## Running the tests

A `pytest.ini` file next to the tests sets the plugin's options and the report. It turns the console on at 115200 baud,
sets VIO to 3.3 V and the cable orientation, and sets the [[power guard]]'s limit. It also makes pytest write a report
in the JUnit XML format, which CI servers read, in the variant that keeps the recorded properties:

```ini title="hil/pytest.ini"
--8<-- "portwright-py/examples/hil/pytest.ini:ini"
```

Run the tests with the board on the [[plug]] of the [[dongle]] labelled `board`. With `-v`, each passed test's line
ends with its energy and peak current:

```console
--8<-- "docs/generated/advanced/pytest_fixture/pass.txt"
```

The file `report.xml` holds the same numbers as a `<property>` element for each test. In a CI job, replace the script
step of the [workflow](ci_runner.md#the-workflow) with `uv run pytest hil --portwright board`, and keep `report.xml`
as an artifact.

The plugin's options can go on the command line or into `pytest.ini`:

| Option | `pytest.ini` | Default | What it sets |
|---|---|---|---|
| `--portwright DEVICE` | `portwright` | The only dongle | The dongle, the same way as `pw --device`: a serial number, an index, a USB path, or a label |
| `--portwright-uart LINE` | `portwright_uart` | No console | The console's baud rate, and optionally its framing: `115200` or `115200 8N1` |
| `--portwright-vio VOLTS` | `portwright_vio` | As it is | VIO for the session, in V: the I/O voltage of the board |
| `--portwright-orientation` | `portwright_orientation` | `auto` | The cable orientation of the plug's SBU pins for the session: `normal`, `swapped`, or `auto`; the dongle's own setting comes back after the session |
| `--portwright-mock SCENE` | | Hardware | A simulated dongle with this scene in place of hardware |
| | `portwright_trip_a` | `1.0` | The power guard's limit in A, or `none` for no limit |
| | `portwright_off_s` | `0.5` | How long the board stays off before each test, in s |
| | `portwright_lock_wait_s` | `0` | How long to wait for a dongle that another job holds, in s |
| | `portwright_console_log_max` | `1048576` | How many bytes of console output a test keeps |

A single test can set its own limit and off time with a marker. The marker `@pytest.mark.portwright(trip=2.0, off=1.0)`
gives the test a limit of 2 A and an off time of 1 s. The marker's `trip=None` turns the power on without a limit.

## Testing the tests without hardware

The option `--portwright-mock SCENE` runs the tests against the simulated [[dongle]] of `portwright.mock.MockDevice`
with the scene you name. The simulated board moves on only while a test waits on the dongle. With this option,
`time.sleep` therefore moves the simulated board on instead of waiting:

```sh
uv run pytest hil --portwright-mock booting-board
```

The tests run in a fraction of a second, with the same result on every run. The output on this page comes from such a
run, with the scene `booting-board`.

## Try it: Hardware tests with pytest

The lab [Hardware tests with pytest](https://github.com/vhrdtech/portwright/tree/main/labs/pytest-fixture) writes tests
for a USB device of your own with this plugin.
