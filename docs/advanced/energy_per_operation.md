---
level: advanced
icon: lucide/battery-charging
---

# Energy per operation

This page will teach you to measure the energy one operation of your device costs.

`pw power measure` zeroes the meter's totals, lets the operation run, and reads the totals again, so the numbers cover exactly that span: the time, the energy, the charge, the peak current, and the mean current and power.

The operation is a command, given after `--`. Portwright waits for the command to end, and `pw` exits with the command's own exit code, so a script still sees a failed operation. The command's output goes to stderr, which keeps stdout for the result.

```sh
pw power measure -- ./send-one-message.sh
```

When nothing on the host marks the span, measure a fixed time instead:

```console
--8<-- "docs/generated/advanced/energy_per_operation/for.txt"
```

One run varies, so run the operation several times and use the mean. `--repeat` does that and prints each run and their mean:

```console
--8<-- "docs/generated/advanced/energy_per_operation/repeat.txt"
```

With `--format json` the runs and the mean come as one object, in SI units (`energy_j`, `charge_c`, `peak_current_a`, `mean_current_a`, `mean_power_w`), with the command's exit code in each run.

The same measurement in Python is `meter.measure(duration)`, or a `with` block around the operation:

```python
with pw.meter.measuring() as m:
    do_the_operation()
print(m.result.energy, m.result.mean_power)
```

The meter has one set of totals, and `measure` zeroes them. It is not safe to run two measurements, or `pw power totals`, at the same time.
