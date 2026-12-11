"""Drive a Portwright USB Type-C dongle: a blocking API with SI values as floats (V, A, W, s, C, J).

    import portwright
    pw = portwright.open()            # the only dongle, or by label, serial, index or USB path
    pw.power.on()
    for r in pw.meter.watch(interval=0.5, count=10):
        print(r.voltage, r.current)

`pw.uart.plug.open()` opens the device's console: `console.expect("ready")` waits for a line.
`portwright.mock.MockDevice` runs a dongle in this process for tests without hardware.
"""

from ._portwright import (
    Console,
    Deadband,
    DeviceError,
    DeviceInfo,
    Dongle,
    Error,
    ExpectFailed,
    Header,
    Incompatible,
    Info,
    Leds,
    LinkError,
    Lock,
    Locked,
    Measuring,
    Meter,
    MeterWatch,
    NoDevice,
    Power,
    Reading,
    Settings,
    Timeout,
    Totals,
    UartConfig,
    UartPort,
    Uarts,
    Unimplemented,
    Usb,
    VbusMode,
    VbusPulse,
    VbusStatus,
    Vio,
    __version__,
    list,
    lock,
    open,
)

__all__ = [
    "Console",
    "Deadband",
    "DeviceError",
    "DeviceInfo",
    "Dongle",
    "Error",
    "ExpectFailed",
    "Header",
    "Incompatible",
    "Info",
    "Leds",
    "LinkError",
    "Lock",
    "Locked",
    "Meter",
    "Measuring",
    "MeterWatch",
    "NoDevice",
    "Power",
    "Reading",
    "Settings",
    "Timeout",
    "Totals",
    "UartConfig",
    "UartPort",
    "Uarts",
    "Unimplemented",
    "Usb",
    "VbusMode",
    "VbusPulse",
    "VbusStatus",
    "Vio",
    "__version__",
    "list",
    "lock",
    "open",
]
