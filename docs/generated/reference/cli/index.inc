## `portwright`

```help
Interact with a Portwright USB-dongle

Usage: portwright [OPTIONS] <COMMAND>

Commands:
  each         Run one command on every dongle whose label matches, in parallel:
               `each 'bench-*' -- led blink`
  info         Provides general information about the available dongles and the
               environment
  device       Enumerate and inspect dongles
  usb          USB data to the device under test (plug data switch)
  pd           USB PD source on the plug: offer 5 V to the DUT and show the
               contract
  power        Plug VBUS, the power meter and the header's switched VBUS and
               relay
  header       Header J701: switched VBUS and the relay
  hub          The USB hub: its state and a manual recovery
  input        The push button and the slide switch: their state, and each edge
               as it happens
  gpio         Read and drive general-purpose I/O pins
  i2c          Scan an I2C bus, read and write devices: the plug SBU lines or
               the header
  adc          Read the analog channels by name: VBUS, current, supply,
               temperature, header pins
  sbu          The plug SBU lines: who owns them (SWD, UART, ...), V_SBU,
               pull-ups, and the release to Hi-Z
  vio          VIO, the signal level of the plug SBU lines and header H1..H3:
               show it, set it (1.2 to 3.3 V)
  swd          SWD for a debugger, on the plug SBU lines or header J701: port,
               orientation, link check, release
  led          The power and status LEDs: mode, brightness, and a blink to find
               this dongle
  uart         Serial ports: a terminal on the plug (SBU) or header UART, the
               SBU monitor, break, line settings
  can          CAN and CAN FD on the plug (SBU) or the header: open a port,
               print and send frames in candump format
  trace        The console and the meter on one time axis: record a trace, see
               the current of each console line
  debug        Bring-up and production test: MCU pins by net name, boot pins,
               hub SMBus, UCPD, peripheral registers
  settings     Device settings kept in flash: plug VBUS at boot, button action,
               meter window/deadband, plug UART defaults
  fw           Firmware version, and update over USB without a debug probe
  udev         Manage the Linux udev rules granting access to a dongle
  config       Generate a default config, and inspect/evaluate the effective one
  completions  Shell completions with live values (device serials, ELF files):
               print the script or `--install` it
  help         Print this message or the help of the given subcommand(s)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

  -V, --version
          Print version
```

## Commands

- [`info`](cli/info.md): Provides general information about the available dongles and the environment
- [`device`](cli/device.md): Enumerate and inspect dongles
- [`each`](cli/each.md): Run one command on every dongle whose label matches, in parallel: `each 'bench-*' -- led blink`
- [`usb`](cli/usb.md): USB data to the device under test (plug data switch)
- [`power`](cli/power.md): Plug VBUS, the power meter and the header's switched VBUS and relay
- [`pd`](cli/pd.md): USB PD source on the plug: offer 5 V to the DUT and show the contract
- [`header`](cli/header.md): Header J701: switched VBUS and the relay
- [`hub`](cli/hub.md): The USB hub: its state and a manual recovery
- [`input`](cli/input.md): The push button and the slide switch: their state, and each edge as it happens
- [`gpio`](cli/gpio.md): Read and drive general-purpose I/O pins
- [`i2c`](cli/i2c.md): Scan an I2C bus, read and write devices: the plug SBU lines or the header
- [`adc`](cli/adc.md): Read the analog channels by name: VBUS, current, supply, temperature, header pins
- [`sbu`](cli/sbu.md): The plug SBU lines: who owns them (SWD, UART, ...), V_SBU, pull-ups, and the release to Hi-Z
- [`vio`](cli/vio.md): VIO, the signal level of the plug SBU lines and header H1..H3: show it, set it (1.2 to 3.3 V)
- [`swd`](cli/swd.md): SWD for a debugger, on the plug SBU lines or header J701: port, orientation, link check, release
- [`led`](cli/led.md): The power and status LEDs: mode, brightness, and a blink to find this dongle
- [`uart`](cli/uart.md): Serial ports: a terminal on the plug (SBU) or header UART, the SBU monitor, break, line settings
- [`can`](cli/can.md): CAN and CAN FD on the plug (SBU) or the header: open a port, print and send frames in candump format
- [`trace`](cli/trace.md): The console and the meter on one time axis: record a trace, see the current of each console line
- [`settings`](cli/settings.md): Device settings kept in flash: plug VBUS at boot, button action, meter window/deadband, plug UART defaults
- [`debug`](cli/debug.md): Bring-up and production test: MCU pins by net name, boot pins, hub SMBus, UCPD, peripheral registers
- [`fw`](cli/fw.md): Firmware version, and update over USB without a debug probe
- [`udev`](cli/udev.md): Manage the Linux udev rules granting access to a dongle
- [`config`](cli/config.md): Generate a default config, and inspect/evaluate the effective one
- [`completions`](cli/completions.md): Shell completions with live values (device serials, ELF files): print the script or `--install` it
