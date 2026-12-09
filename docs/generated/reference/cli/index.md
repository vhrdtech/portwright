## `portwright`

```text
Interact with a Portwright USB-dongle

Usage: portwright [OPTIONS] <COMMAND>

Commands:
  info         Provides general information about the available dongles and the
               environment
  device       Enumerate and inspect dongles
  usb          USB data to the device under test (plug data switch)
  pd           USB PD source on the plug: offer 5 V to the DUT and show the
               contract
  power        Plug VBUS, the power meter and the header's switched VBUS and
               relay
  gpio         Read and drive general-purpose I/O pins
  header       Header J101: switched VBUS and the relay
  swd          SWD-host pins on the plug SBU lines: cable orientation and the
               Hi-Z release
  led          The power and status LEDs: mode, brightness, and a blink to find
               this dongle
  uart         Serial ports: set the header UART's baud rate and framing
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
          Select the target dongle (serial number, index or USB path)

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

- [`info`](info.md): Provides general information about the available dongles and the environment
- [`device`](device.md): Enumerate and inspect dongles
- [`usb`](usb.md): USB data to the device under test (plug data switch)
- [`power`](power.md): Plug VBUS, the power meter and the header's switched VBUS and relay
- [`pd`](pd.md): USB PD source on the plug: offer 5 V to the DUT and show the contract
- [`header`](header.md): Header J101: switched VBUS and the relay
- [`gpio`](gpio.md): Read and drive general-purpose I/O pins
- [`swd`](swd.md): SWD-host pins on the plug SBU lines: cable orientation and the Hi-Z release
- [`led`](led.md): The power and status LEDs: mode, brightness, and a blink to find this dongle
- [`uart`](uart.md): Serial ports: set the header UART's baud rate and framing
- [`settings`](settings.md): Device settings kept in flash: plug VBUS at boot, button action, meter window/deadband, plug UART defaults
- [`debug`](debug.md): Bring-up and production test: MCU pins by net name, boot pins, hub SMBus, UCPD, peripheral registers
- [`fw`](fw.md): Firmware version, and update over USB without a debug probe
- [`udev`](udev.md): Manage the Linux udev rules granting access to a dongle
- [`config`](config.md): Generate a default config, and inspect/evaluate the effective one
- [`completions`](completions.md): Shell completions with live values (device serials, ELF files): print the script or `--install` it
