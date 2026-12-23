#import "../lib.typ": *

#show: lab.with(
  title: [I2C on the header and the plug],
  time: "20 min",
  needs: ([Portwright], [an I2C sensor breakout with pull-ups (BME280, SHT40)], [4 jumper wires]),
  features: ("FW-10", "FW-97", "API-16", "CLI-12", "CLI-72", "CLI-77", "CORE-13"),
)

== Goal

Talk to an I2C chip: scan the bus, read a register, read a temperature. The steps use the header J701. A board with I2C on
its USB-C SBU pins works the same way over the plug, without wires.

== Setup

Connect the sensor breakout to the header J701:

- H1 (pin 2) → SCL.
- H2 (pin 3) → SDA.
- 3.3 V output (pin 5) → the 3.3 V supply pin of the breakout. It gives up to 300 mA.
- GND (pin 6) → GND.

The header has no pull-ups for I2C, so the breakout must have its own, as most do.

#photo[A BME280 breakout wired to Portwright's header J701]

== Steps

The header lines H1 to H3 and the SBU lines work at the VIO level, which is off after a start, so set VIO to the I/O
voltage of the sensor before you use them.

#steps(cli: [
  ```sh
  pw vio set 3.3                        # the sensor's I/O voltage
  pw i2c scan --bus header              # the BME280 answers at 0x76 or 0x77
  pw i2c read 0x76 1 --reg 0xD0 --bus header    # chip id: 60 = BME280
  pw i2c write 0x76 0xF4 0x27 --bus header      # normal mode
  pw i2c read 0x76 8 --reg 0xF7 --bus header -f json   # raw pressure, temperature, and humidity bytes
  ```
], python: [
  ```python
  import portwright, time
  pw = portwright.open()
  pw.vio.level = 3.3
  bus = pw.i2c.header()
  print([hex(a) for a in bus.scan()])
  print(bus.read_reg(0x76, 0xD0))       # chip id: 96 = 0x60 = BME280
  bus.write_reg(0x76, 0xF4, 0x27)       # normal mode
  time.sleep(0.1)
  print(bus.write_read(0x76, b"\xf7", 8).hex())   # raw pressure, temperature, and humidity bytes
  ```
])

For a board with SCL on SBU1 and SDA on SBU2, connect it to the plug, and use the plug's bus. This bus is the default of
`pw i2c`, and Portwright can add pull-ups of 2.2 kΩ to it:

#steps(cli: [
  ```sh
  pw power on                           # the board runs from VBUS
  pw vio set 3.3
  pw sbu pullups on                     # only if the board has no pull-ups of its own
  pw i2c scan
  ```
], python: [
  ```python
  pw.power.on()
  bus = pw.i2c.plug(pullups=True)       # leave `pullups` out if the board has its own
  print([hex(a) for a in bus.scan()])
  ```
])

== What you should see

`scan` lists the sensor's address. If it finds nothing on the header, check that SCL and SDA are not swapped, and that both
read high while the bus is idle.

On the plug, an idle I2C bus holds both lines high, so Portwright cannot detect the orientation for
I2C and takes the normal one. If the scan finds nothing and the plug may be the other way round, run
`pw sbu orientation swapped` and scan again.

== What next

- Lab "Header GPIO and ADC": the other uses of the header pins.
