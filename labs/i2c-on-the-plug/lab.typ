#import "../lib.typ": *

#show: lab.with(
  title: [I2C on the plug],
  time: "20 min",
  needs: ([Portwright], [an I2C sensor breakout (BME280, SHT40)], [the SBU breakout, 4 wires]),
  features: ("FW-10", "FW-97", "API-16", "CLI-12", "CLI-72", "CLI-77", "PKG-6", "CORE-13"),
)

== Goal

Talk to an I2C chip over the USB-C plug's SBU lines: scan the bus, read a register, read a temperature.

== Setup

SBU1 → SCL, SBU2 → SDA, and power and GND to the sensor. Take the sensor's power from VBUS only if the breakout has its
own 3.3 V regulator; otherwise use the 3.3 V output on pin 5 of Portwright's header J701. Portwright can add pull-ups of
2.2 kΩ to both lines.

#photo[A BME280 breakout wired to the SBU breakout on Portwright's plug]

== Steps

Portwright's SBU lines and its pull-ups work at the VIO level, which is off after a start, so set VIO to the I/O voltage
of the sensor before you use them.

#steps(cli: [
  ```sh
  pw power on                           # for a sensor that runs from VBUS
  pw vio set 3.3                        # the sensor's I/O voltage
  pw sbu pullups on                     # only if the breakout has no pull-ups of its own
  pw i2c scan                           # the BME280 answers at 0x76 or 0x77
  pw i2c read 0x76 1 --reg 0xD0         # chip id: 60 = BME280
  pw i2c write 0x76 0xF4 0x27           # normal mode
  pw i2c read 0x76 8 --reg 0xF7 -f json # raw pressure, temperature, and humidity bytes
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.power.on()
  pw.vio.level = 3.3
  bus = pw.i2c.plug(pullups=True)       # leave `pullups` out if the breakout has its own
  print([hex(a) for a in bus.scan()])
  print(bus.read_reg(0x76, 0xD0))       # chip id: 96 = 0x60 = BME280
  bus.write_reg(0x76, 0xF4, 0x27)       # normal mode
  time.sleep(0.1)
  print(bus.write_read(0x76, b"\xf7", 8).hex())   # raw pressure, temperature, and humidity bytes
  ```
])

== What you should see

`scan` lists the sensor's address. An idle I2C bus holds both lines high, so Portwright cannot detect the orientation for
I2C and takes the normal one. If the scan finds nothing and the plug may be the other way round, run
`pw sbu orientation swapped` and scan again.

== What next

- Lab "Header GPIO and ADC": the same from the 2.54 mm header, no breakout needed.
