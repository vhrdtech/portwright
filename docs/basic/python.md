---
level: basic
icon: lucide/file-code
---

# First steps in Python

A shell script works well for a few commands in a row. When a test needs loops, calculations, or a test framework,
Python is the better tool. The Python package `portwright` drives the dongle with the same library that `pw` uses,
so everything on the earlier pages works from Python too. This page writes a first script and tests it without a
[[dongle]].

## Installing the package

The package is called `portwright`. It is not on PyPI yet, so you add it from a checkout of the repository. In a
project managed by [uv](https://docs.astral.sh/uv/), the Python package manager this book uses, add it once:

```console
$ uv add --editable path/to/portwright/portwright-py
```

The first `uv add` compiles the Rust library behind the package, so it needs the Rust toolchain from
[your first hour](../intro/first_hour.md#installing-pw). The
[installation reference](../reference/installation.md#install-the-python-package) also shows how to build a wheel,
a package file you can install elsewhere.

## A first script

The script prints which board it talks to and turns on the power of the device on the [[plug]]. It sets a current
limit of 2 A, watches the current for 2 s, and prints the totals:

```python title="first_steps.py"
--8<-- "portwright-py/examples/first_steps.py:main"
```

The values are plain numbers in SI units: `reading.voltage` is in volts and `reading.current` in amperes. The
script multiplies the current by 1000 to print it in mA. The `trip=2.0` argument is the current limit in amperes,
the same limit that `pw power on --trip 2A` sets.

The `pw.meter.watch()` call returns the readings one at a time, every `interval` seconds, and stops after `count`
readings. Without `count`, it never stops by itself: a `break` in the loop or Ctrl+C ends it.

## Opening the dongle

The function `main` takes an open [[dongle]] as its argument. The end of the script opens one and passes it in:

```python
--8<-- "portwright-py/examples/first_steps.py:open"
```

The `portwright.open()` call without an argument takes the only connected dongle. With several dongles, pass the
same selector that `pw --device` takes, such as `portwright.open("board")`. The `with` block closes the connection
when the block ends, even after an error.

A failure is an exception, not an [[exit code]]. Each category of the exit codes has its own exception class:
`NoDevice` for code 3, `DeviceError` for code 4, `Timeout` for code 5, and a few more. All of them are subclasses of
`portwright.Error`. The script catches `NoDevice` to print a short message instead of a traceback, and lets every
other error stop it.

## Running the script

Run the script with uv in the project directory, with a phone on Portwright's [[plug]]:

```console
--8<-- "docs/generated/basic/python/first_steps.txt"
```

The phone charges at about 1.4 A, under the 2 A limit, so the power stays on. The script leaves it on when it ends.
Call `pw.power.off()` at the end if your test needs the power off afterwards.

## Testing without a dongle

The package includes a simulated [[dongle]], `portwright.mock.MockDevice`. It runs in the same process and answers
like a real dongle with a device on its [[plug]]. A scene picks that device: `"phone"`, `"booting-board"`,
`"i2c-sensor"`, `"sensor-node"`, or `"charger"`.

Because `main` takes the dongle as an argument, a test can pass it a simulated one.

<figure class="vz-figure" id="fig:python-mock" markdown="0">
--8<-- "docs/figures/python_mock.svg"
<figcaption>The script passes a real Portwright to <code>main</code>, and a test passes a simulated one. The function
runs the same way with both.</figcaption>
</figure>

This test for [pytest](https://docs.pytest.org/) runs the first script against the phone scene and checks the result:

```python
--8<-- "portwright-py/tests/test_book_basic_scripting.py:test"
```

The test imports the script as the module `first_steps`, so it runs `main` and skips the part that opens a real
dongle. It needs no hardware, so it runs on any computer and on a build server. The output of the script on this
page comes from the same simulated phone.

The [Python API reference](../reference/python_api.md) lists every class, method, and exception of the package.

## Try it: Kill switch

The lab [Kill switch](https://github.com/vhrdtech/portwright/tree/main/labs/kill-switch) switches a USB device off and
on from Python and from `pw`.
