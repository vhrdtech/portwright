---
level: advanced
icon: lucide/flask-conical
---

# A pytest fixture

A shell script checks a few numbers well. A larger set of hardware tests needs names, reports, and a clean start for
each test, and [pytest](https://docs.pytest.org/) gives you all three. This page writes a pytest fixture that gives each
test a freshly powered board on Portwright's [[plug]]. The fixture also records the board's energy and peak current in
the test report.

## What a fixture does

A fixture is a function that prepares something a test needs and cleans up after the test. A test asks for a fixture
by naming it as an argument, and pytest runs the fixture before the test. The fixture hands over a value with
`yield`, and the code after the `yield` runs when the test is done, whether it passed or failed.

The fixtures go into a file named `conftest.py` next to the tests. Every test in that directory can use them without
an import.

## The fixtures

The file defines two fixtures. The `dongle` fixture opens Portwright once for the whole test session, and the `dut`
fixture prepares the [[device under test]] for one test:

```python title="hil/conftest.py"
--8<-- "portwright-py/examples/hil/conftest.py:conftest"
```

<figure class="vz-figure" markdown="0">
--8<-- "docs/figures/fixture_steps.svg"
<figcaption>The <code>dut</code> fixture runs its steps around every test. The code before <code>yield</code> prepares the board,
and the code after it records the totals and turns the power off.</figcaption>
</figure>

The `dut` fixture does these steps before each test:

1. Turns the power off and waits 0.5 s, so that the board's capacitors discharge and it starts from the same state
   every time.
2. Resets the meter's totals, so that they count from this test's power-on.
3. Turns the power on with a current limit of 1 A for the [[power guard]].

After the test, the fixture reads the totals and records the energy and the peak current with `record_property`. Then it
turns the power off. If the power guard cut the power during the test, the last `assert` fails. The test then gets an
error with the reason, such as `Portwright cut the power: over_current`.

The option `--portwright` selects the [[dongle]] the same way as `pw --device`: a serial number, an index, a USB path,
or a label. Without it, `portwright.open()` takes the only connected dongle.

## The tests

A test asks for `dut` and gets the open [[dongle]], with the board already powered. These two tests check the start-up
peak and the idle current, the same limits as the [CI runner's script](ci_runner.md#the-test-script):

```python title="hil/test_board.py"
--8<-- "portwright-py/examples/hil/test_board.py:tests"
```

The idle test waits 1.5 s for the board to finish its start-up. Then it takes 10 readings, 100 ms apart, and checks
their mean. The example board blinks an LED once a second. The mean over 1 s includes one blink, so it reads a little
above the idle current alone.

## Running the tests

A `pytest.ini` file next to the tests sets two options. It makes pytest write a report in the JUnit XML format, which CI
servers read. It also picks the variant of that format that keeps the recorded properties:

```ini title="hil/pytest.ini"
--8<-- "portwright-py/examples/hil/pytest.ini:ini"
```

Run the tests with the board on the [[plug]] of the [[dongle]] labelled `board`:

```console
--8<-- "docs/generated/advanced/pytest_fixture/pass.txt"
```

The two tests take 4 s together, almost all of it waiting for the board. The file `report.xml` holds a
`<property>` element for the energy and the peak current of each test. In a CI job, replace the script step of the
[workflow](ci_runner.md#the-workflow) with `uv run pytest hil --portwright board`, and keep `report.xml` as an
artifact.

## Testing the tests without hardware

The tests wait with `time.sleep`, and a simulated [[dongle]] can use that. The simulated board of
`portwright.mock.MockDevice` moves on only while a script watches the meter or when you call `advance`. A test can
therefore replace `time.sleep` with a function that advances the simulation instead of waiting:

```python
--8<-- "portwright-py/tests/test_book_adv_automation.py:scene_time"
```

With `time.sleep` replaced and `portwright.open` returning the simulated dongle, the same `conftest.py` and
`test_board.py` run in a fraction of a second, with the same result on every run. The output on this page comes from
such a run, with the scene `"booting-board"`.

## Try it

Lab 23, [Hardware tests with pytest](https://github.com/vhrdtech/portwright/tree/main/labs/pytest-fixture), writes
tests for a USB device of your own with a fixture like this one.
