# portwright

Python bindings of the Portwright USB Type-C dongle: power, meter, USB data, header, UART console, pins, I2C, ADC, USB PD, inputs and settings, with SI values as floats. Calls block, or are awaited with `portwright.aio`. The extra `portwright[pandas]` adds `meter.record()`, which returns a data frame. Built with PyO3 and maturin over `portwright-core`.

```python
import portwright

with portwright.open("bench-1") as pw:
    pw.power.on(trip=1.5)
    for r in pw.meter.watch(interval=0.5, count=10):
        print(f"{r.voltage:.3f} V {r.current:.3f} A")
```

Documentation: <https://vhrdtech.github.io/portwright/basic/python/>
