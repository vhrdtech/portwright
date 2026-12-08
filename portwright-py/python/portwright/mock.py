"""A mock dongle in this process (portwright-core's mock), so scripts and their tests run without hardware.

    from portwright.mock import MockDevice
    mock = MockDevice()
    mock.set_reading(voltage=5.02, current=0.25)
    pw = mock.open()
    assert pw.meter.read().current == 0.25

A bench scene puts a device under test on the receptacle; its readings follow the scene clock:

    mock = MockDevice(scene="phone")
    pw = mock.open()
    mock.advance(10.0)
    print(pw.meter.totals().charge_mah())
"""

from ._portwright import MockDevice

__all__ = ["MockDevice"]
