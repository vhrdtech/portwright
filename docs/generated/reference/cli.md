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

### `portwright info`

```text
Provides general information about the available dongles and the environment

Usage: portwright info [OPTIONS]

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
```

### `portwright device`

```text
Enumerate and inspect dongles

Usage: portwright device [OPTIONS] <COMMAND>

Commands:
  list         List connected dongles
  info         Show identity, serial and firmware version
  select       Persist a default device for this project
  label        Show or set the user label (`UserInfo`): a name and free-text
               notes
  log          Stored defmt log, decoded with the firmware's ELF (API-10)
  counters     `cnt` counters, decoded with the firmware's ELF (API-9)
  reset-cause  Cause of the last reset, and the crash record if there is one
               (API-9)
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
```

#### `portwright device list`

```text
List connected dongles

Usage: portwright device list [OPTIONS]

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
```

#### `portwright device info`

```text
Show identity, serial and firmware version

Usage: portwright device info [OPTIONS]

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
```

#### `portwright device select`

```text
Persist a default device for this project

Resolves SELECTOR against the connected dongles and writes its serial number to
the `device` key of `./portwright.toml`, so later commands in this directory
(and below it) pick it without `--device`.

Usage: portwright device select [OPTIONS] <SELECTOR>

Arguments:
  <SELECTOR>
          Device selector (serial number, index or USB path)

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
```

#### `portwright device label`

```text
Show or set the user label (`UserInfo`): a name and free-text notes

Usage: portwright device label [OPTIONS] [NAME]

Arguments:
  [NAME]
          New name, at most 32 bytes; omit to show the current name and notes

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --notes <NOTES>
          New notes, at most 256 bytes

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
```

#### `portwright device log`

```text
Stored defmt log, decoded with the firmware's ELF (API-10)

Usage: portwright device log [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --elf <FILE>
          Firmware ELF to decode with, instead of the one found by the device's
          build id

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --force
          Use the ELF although its build id differs from the device's

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --follow
          Keep printing new lines as the device logs them, until Ctrl+C

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright device counters`

```text
`cnt` counters, decoded with the firmware's ELF (API-9)

Usage: portwright device counters [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --elf <FILE>
          Firmware ELF to decode with, instead of the one found by the device's
          build id

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --force
          Use the ELF although its build id differs from the device's

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --watch
          Keep reading until Ctrl+C, printing a snapshot every `--interval`
          (poll, until CLT-28 adds observe)

      --interval <INTERVAL>
          Time between reads in `--watch`, in milliseconds

          [default: 1000]

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright device reset-cause`

```text
Cause of the last reset, and the crash record if there is one (API-9)

Usage: portwright device reset-cause [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --elf <FILE>
          Firmware ELF to decode the call chain with, instead of the one found
          by the record's build id

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --force
          Use the ELF although its build id differs from the record's

      --clear
          Forget the crash record and zero the boot counter, after printing them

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
```

### `portwright usb`

```text
USB data to the device under test (plug data switch)

Usage: portwright usb [OPTIONS] <COMMAND>

Commands:
  status      Show whether USB data reaches the DUT
  connect     Connect USB data (D+/D-) to the DUT
  disconnect  Disconnect USB data from the DUT, without touching VBUS
  help        Print this message or the help of the given subcommand(s)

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
```

#### `portwright usb status`

```text
Show whether USB data reaches the DUT

Usage: portwright usb status [OPTIONS]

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
```

#### `portwright usb connect`

```text
Connect USB data (D+/D-) to the DUT

Usage: portwright usb connect [OPTIONS]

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
```

#### `portwright usb disconnect`

```text
Disconnect USB data from the DUT, without touching VBUS

Usage: portwright usb disconnect [OPTIONS]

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
```

### `portwright power`

```text
Plug VBUS, the power meter and the header's switched VBUS and relay

Usage: portwright power [OPTIONS] <COMMAND>

Commands:
  status  Plug VBUS, header VBUS_SW and the meter in one table
  on      Turn plug VBUS on (`ForceOn`, or `Auto` with `--trip`)
  off     Turn plug VBUS off
  cycle   Off for a while, then back to the mode it was in
  meter   One meter reading: VBUS_IN, current to the DUT, power
  watch   Stream meter readings until interrupted (Ctrl-C) or `--count` readings
  plot    Live charts of current and power in the terminal, each axis in the
          unit that suits it (µA, mA, A)
  totals  Charge and energy totals since boot or the last reset
  help    Print this message or the help of the given subcommand(s)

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
```

#### `portwright power status`

```text
Plug VBUS, header VBUS_SW and the meter in one table

Usage: portwright power status [OPTIONS]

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
```

#### `portwright power on`

```text
Turn plug VBUS on (`ForceOn`, or `Auto` with `--trip`)

Usage: portwright power on [OPTIONS]

Options:
      --allow-voltage <VOLT>
          Raise the voltage limit above the 5.5 V default (e.g. for a PD
          charger): `20` or `20V`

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

      --trip <AMPERE>
          Switch to Auto mode and cut above this current: `2` or `2A`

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
```

#### `portwright power off`

```text
Turn plug VBUS off

Usage: portwright power off [OPTIONS]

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
```

#### `portwright power cycle`

```text
Off for a while, then back to the mode it was in

Usage: portwright power cycle [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --off <DURATION>
          How long to stay off

          [default: 500ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --release-sbu
          Take the plug SBU lines to Hi-Z first, so nothing on them back-powers
          the DUT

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
```

#### `portwright power meter`

```text
One meter reading: VBUS_IN, current to the DUT, power

Usage: portwright power meter [OPTIONS]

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
```

#### `portwright power watch`

```text
Stream meter readings until interrupted (Ctrl-C) or `--count` readings

Each line is stamped with the device's time since the first reading.

Usage: portwright power watch [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -i, --interval <DURATION>
          Delay between two samples, the on-change debounce with `--on-change`,
          or how old a batch of samples may get with `--samples`

          [env: PORTWRIGHT_POWER_INTERVAL=]
          [default: 200ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --on-change
          Send only when the reading moves beyond the meter's deadband, instead
          of every interval

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --samples
          Every ADC sequence (~1.6 kHz, not averaged over the meter window),
          each with its device time

  -n, --count <N>
          Stop after this many readings (CLI-58)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw power watch
  pw power watch --interval 1s --count 5
  pw power watch --on-change --format jsonl
```

#### `portwright power plot`

```text
Live charts of current and power in the terminal, each axis in the unit that
suits it (µA, mA, A)

VBUS shows as a number on the top line; v adds its chart. Keys: s and S step the
reading rate from 1s down to the meter window, then every sample (firmware with
meter-samples), scaling the time window with it; space pauses, + and - zoom the
time window, q quits.

Usage: portwright power plot [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -i, --interval <DURATION>
          Delay between two readings, the on-change debounce with `--on-change`,
          or how old a batch of samples may get with `--samples`

          [env: PORTWRIGHT_POWER_INTERVAL=]
          [default: 100ms]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -w, --window <DURATION>
          How much time the charts show, 100ms to 1h (+ and - zoom it, s and S
          scale it with the rate)

          [default: 30s]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --on-change
          Plot only when the reading moves beyond the meter's deadband

      --samples
          Every ADC sequence (~1.6 kHz, not averaged over the meter window), at
          its device time

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw power plot
  pw power plot --window 5m --interval 1s
  pw power plot --samples --window 2s
```

#### `portwright power totals`

```text
Charge and energy totals since boot or the last reset

Usage: portwright power totals [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --reset
          Zero the totals first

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
```

### `portwright pd`

```text
USB PD source on the plug: offer 5 V to the DUT and show the contract

Usage: portwright pd [OPTIONS] <COMMAND>

Commands:
  status  Show the PD source's setting and where it stands
  source  Start or stop the PD source on the plug
  log     Log the source's messages as `pd_log` JSON lines (LOG-1), decoded on
          screen the same way `pd-log print` does; `pd-log merge` lines this up
          with a rePort sink's log by host time
  help    Print this message or the help of the given subcommand(s)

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
```

#### `portwright pd status`

```text
Show the PD source's setting and where it stands

Usage: portwright pd status [OPTIONS]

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
```

#### `portwright pd source`

```text
Start or stop the PD source on the plug

Usage: portwright pd source [OPTIONS] <COMMAND>

Commands:
  on    Offer 5 V to the DUT over USB PD; plug VBUS comes on once a sink
        attaches
  off   Stop the PD source: CC open, plug VBUS off
  help  Print this message or the help of the given subcommand(s)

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
```

##### `portwright pd source on`

```text
Offer 5 V to the DUT over USB PD; plug VBUS comes on once a sink attaches

Usage: portwright pd source on [OPTIONS]

Options:
      --current <CURRENT>
          Current the 5 V PDO offers, in A (0.1 to 3); no more than the computer
          side can give

          [default: 0.5]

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

      --sender-response-ms <SENDER_RESPONSE_MS>
          SenderResponseTimer in ms (24 to 1000) instead of the spec's 30 ms:
          out of spec, for a slow sink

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
```

##### `portwright pd source off`

```text
Stop the PD source: CC open, plug VBUS off

Usage: portwright pd source off [OPTIONS]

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
```

#### `portwright pd log`

```text
Log the source's messages as `pd_log` JSON lines (LOG-1), decoded on screen the
same way `pd-log print` does; `pd-log merge` lines this up with a rePort sink's
log by host time

Usage: portwright pd log [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --follow
          Keep logging until interrupted (Ctrl-C), instead of stopping after
          `--for`

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -o, --out <FILE>
          Write `pd_log` JSON lines to this file as they come in, in addition to
          the screen

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --restart
          Stop the running source and start it again, to see a negotiation from
          the attach on

      --for <SECONDS>
          Stop after this many seconds

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright header`

```text
Header J101: switched VBUS and the relay

Usage: portwright header [OPTIONS] <COMMAND>

Commands:
  vbus   Header VBUS_SW (J101 pin 10)
  relay  The isolated relay contact (J101 pins 11/12)
  help   Print this message or the help of the given subcommand(s)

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
```

#### `portwright header vbus`

```text
Header VBUS_SW (J101 pin 10)

Usage: portwright header vbus [OPTIONS] <COMMAND>

Commands:
  status  Switch state and mode
  on      Turn VBUS_SW on (`ForceOn`, or `Auto` with `--trip`)
  off     Turn VBUS_SW off
  help    Print this message or the help of the given subcommand(s)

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
```

##### `portwright header vbus status`

```text
Switch state and mode

Usage: portwright header vbus status [OPTIONS]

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
```

##### `portwright header vbus on`

```text
Turn VBUS_SW on (`ForceOn`, or `Auto` with `--trip`)

VBUS_SW carries the computer's own VBUS, not a regulated 5 V supply: above 5.5 V
(a PD charger renegotiated), pass `--allow-voltage` to confirm the higher limit.

Usage: portwright header vbus on [OPTIONS]

Options:
      --allow-voltage <VOLT>
          Raise the voltage limit above the 5.5 V default (e.g. for a PD
          charger): `20` or `20V`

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

      --trip <AMPERE>
          Switch to Auto mode and cut above this current: `2` or `2A`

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
```

##### `portwright header vbus off`

```text
Turn VBUS_SW off

Usage: portwright header vbus off [OPTIONS]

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
```

#### `portwright header relay`

```text
The isolated relay contact (J101 pins 11/12)

Usage: portwright header relay [OPTIONS] <COMMAND>

Commands:
  status  Contact state
  on      Close the relay contact
  off     Open the relay contact
  help    Print this message or the help of the given subcommand(s)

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
```

##### `portwright header relay status`

```text
Contact state

Usage: portwright header relay status [OPTIONS]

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
```

##### `portwright header relay on`

```text
Close the relay contact

Usage: portwright header relay on [OPTIONS]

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
```

##### `portwright header relay off`

```text
Open the relay contact

Usage: portwright header relay off [OPTIONS]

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
```

### `portwright gpio`

```text
Read and drive general-purpose I/O pins

Usage: portwright gpio [OPTIONS] <COMMAND>

Commands:
  status  Every plug pin: mode, pull, the level it drives and the level it reads
  read    Read the input level of one or more pins
  write   Drive a pin high or low
  toggle  Flip an output's level
  mode    Set a pin's mode: input, output, open-drain, or off to let go of it
  watch   Print the input levels of pins whenever one changes, until Ctrl-C
  help    Print this message or the help of the given subcommand(s)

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
```

#### `portwright gpio status`

```text
Every plug pin: mode, pull, the level it drives and the level it reads

Usage: portwright gpio status [OPTIONS]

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

Example: pw gpio status
```

#### `portwright gpio read`

```text
Read the input level of one or more pins

Usage: portwright gpio read [OPTIONS] <PIN>...

Arguments:
  <PIN>...
          Pin(s): sbu1, sbu2, a2, b2 on the plug; io7..io10 on the header

          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - a2:   Plug A2 (TX1+)
          - b2:   Plug B2 (TX2+)
          - io7:  Header IO7
          - io8:  Header IO8
          - io9:  Header IO9
          - io10: Header IO10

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

Example: pw gpio read sbu1 sbu2
```

#### `portwright gpio write`

```text
Drive a pin high or low

A pin that is not an output yet becomes a push-pull output at that level; an
open-drain output stays open drain. The plug pins drive 3.3 V: power the DUT
first, or it is fed through them.

Usage: portwright gpio write [OPTIONS] <PIN> <LEVEL>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - a2:   Plug A2 (TX1+)
          - b2:   Plug B2 (TX2+)
          - io7:  Header IO7
          - io8:  Header IO8
          - io9:  Header IO9
          - io10: Header IO10

  <LEVEL>
          Possible values:
          - high: Logic high [aliases: 1, hi, on]
          - low:  Logic low [aliases: 0, lo, off]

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

Examples:
  pw gpio write sbu1 low
  pw gpio write sbu2 high
```

#### `portwright gpio toggle`

```text
Flip an output's level

Usage: portwright gpio toggle [OPTIONS] <PIN>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - a2:   Plug A2 (TX1+)
          - b2:   Plug B2 (TX2+)
          - io7:  Header IO7
          - io8:  Header IO8
          - io9:  Header IO9
          - io10: Header IO10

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
```

#### `portwright gpio mode`

```text
Set a pin's mode: input, output, open-drain, or off to let go of it

Usage: portwright gpio mode [OPTIONS] <PIN> <MODE>

Arguments:
  <PIN>
          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - a2:   Plug A2 (TX1+)
          - b2:   Plug B2 (TX2+)
          - io7:  Header IO7
          - io8:  Header IO8
          - io9:  Header IO9
          - io10: Header IO10

  <MODE>
          Possible values:
          - input:      Input, read with `gpio read`
          - output:     Push-pull output: drives high and low
          - open-drain: Open-drain output: drives low, lets go for high
          - off:        Let go of the pin: analog, high impedance, free for an
            SWD session again

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --pull <PULL>
          Internal pull resistor: up or down on an input, up on an open-drain
          output

          [possible values: none, up, down]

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

Examples:
  pw gpio mode sbu1 input --pull up
  pw gpio mode sbu1 off
```

#### `portwright gpio watch`

```text
Print the input levels of pins whenever one changes, until Ctrl-C

Samples the pins at the interval. Combine with `--format jsonl` to append the
stream to a log file.

Usage: portwright gpio watch [OPTIONS] <PIN>...

Arguments:
  <PIN>...
          Pin(s): sbu1, sbu2, a2, b2 on the plug; io7..io10 on the header

          Possible values:
          - sbu1: Plug SBU1 (A8)
          - sbu2: Plug SBU2 (B8)
          - a2:   Plug A2 (TX1+)
          - b2:   Plug B2 (TX2+)
          - io7:  Header IO7
          - io8:  Header IO8
          - io9:  Header IO9
          - io10: Header IO10

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -i, --interval <DURATION>
          Delay between two samples, e.g. `250ms`, `1s` or `1m30s`

          [env: PORTWRIGHT_GPIO_INTERVAL=]
          [default: 100ms]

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

Example: pw gpio watch sbu1 sbu2 -i 50ms
```

### `portwright swd`

```text
SWD-host pins on the plug SBU lines: cable orientation and the Hi-Z release

Usage: portwright swd [OPTIONS] <COMMAND>

Commands:
  orientation  Show or set the cable orientation used for SWD-over-SBU, and the
               one a connected session uses
  release      Release the SWD-host pins to Hi-Z (SWCLK, SWDIO and the SBU level
               shifter), independent of any CMSIS-DAP session
  memtest      Check the SWD link end to end: crafted patterns written to the
               target's RAM and read back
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
```

#### `portwright swd orientation`

```text
Show or set the cable orientation used for SWD-over-SBU, and the one a connected
session uses

Takes effect on the next CMSIS-DAP `DAP_Connect`; does not affect an already
connected probe-rs session. With `auto` the firmware detects it at each connect
from the SBU levels of a target like B129A; `in use` shows the result while a
session is connected.

Examples: `pw swd orientation`, `pw swd orientation auto`, `pw swd orientation
--format json`.

Usage: portwright swd orientation [OPTIONS] [ORIENTATION]

Arguments:
  [ORIENTATION]
          New orientation; omit to show the current one

          Possible values:
          - auto:    Detected at each SWD connect from the SBU levels, normal
            where nothing is detected
          - normal:  SBU1 = SWCLK, SBU2 = SWDIO
          - swapped: SBU1 = SWDIO, SBU2 = SWCLK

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
```

#### `portwright swd release`

```text
Release the SWD-host pins to Hi-Z (SWCLK, SWDIO and the SBU level shifter),
independent of any CMSIS-DAP session

For a test harness to call right before cutting the DUT's power, so nothing on
the plug SBU lines can back-power it.

Usage: portwright swd release [OPTIONS]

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
```

#### `portwright swd memtest`

```text
Check the SWD link end to end: crafted patterns written to the target's RAM and
read back

Halts the target, saves the RAM region, runs memtest-style patterns (data bus,
address bus, solid, checkerboard, address-in-address, moving inversions, byte
lanes, seeded random) at each SWD speed, then restores the region and lets the
target run on. Any mismatch is a link error: the address and the bits that
flipped are printed. Exit code 1 on any mismatch.

Usage: portwright swd memtest [OPTIONS] --chip <CHIP>

Options:
      --chip <CHIP>
          probe-rs target name of the chip behind the probe, e.g. STM32G0B1CETx

          [env: PORTWRIGHT_SWD_CHIP=]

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

      --probe <PROBE>
          Debug probe as VID:PID[:SERIAL]; any CMSIS-DAP probe works, Portwright
          by default

          [env: PORTWRIGHT_SWD_PROBE=]
          [default: c0de:cafe]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --speed <SPEED>
          SWD speeds to test in kHz, comma separated; the probe may round them

          [default: 1000]

      --base <BASE>
          Start of the RAM region (0x... or decimal); default: the chip's
          largest RAM region

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

      --size <SIZE>
          Size of the region in bytes (0x..., decimal, or with K/M); default: up
          to the end of that RAM region

      --pattern <PATTERN>
          Patterns to run, comma separated; default: all

          [possible values: data-bus, address-bus, solid, checkerboard,
          address-in-address, moving-inversions, byte-lanes, random]

      --seed <SEED>
          Seed of the random pattern; default: from the clock (printed, so a
          failure can be replayed)

      --passes <PASSES>
          Repeat the whole run this many times

          [default: 1]

      --no-restore
          Leave the target halted with test data in RAM instead of restoring the
          region and resuming

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright led`

```text
The power and status LEDs: mode, brightness, and a blink to find this dongle

Usage: portwright led [OPTIONS] <COMMAND>

Commands:
  mode        Show or set what the LEDs do
  brightness  Show or set the LED brightness
  identify    Blink the LEDs so this dongle can be found on a bench, then return
              to the mode
  help        Print this message or the help of the given subcommand(s)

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
```

#### `portwright led mode`

```text
Show or set what the LEDs do

Usage: portwright led mode [OPTIONS] [MODE]

Arguments:
  [MODE]
          New mode; omit to show the current one

          Possible values:
          - all-off:   Every LED off, including alerts
          - essential: Only what must stay visible: faults and power
          - normal:    Every LED behaves as designed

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
```

#### `portwright led brightness`

```text
Show or set the LED brightness

Usage: portwright led brightness [OPTIONS] [LEVEL]

Arguments:
  [LEVEL]
          New brightness; omit to show the current one

          Possible values:
          - lowest:  Night mode, non-distracting
          - low:     Day mode, non-distracting
          - normal:  Good visibility inside
          - high:    For alerts inside
          - highest: Visible outside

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
```

#### `portwright led identify`

```text
Blink the LEDs so this dongle can be found on a bench, then return to the mode

Usage: portwright led identify [OPTIONS] [SECONDS]

Arguments:
  [SECONDS]
          How long to blink in seconds (`5` or `5s`, at most 600)

          [default: 5]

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
```

### `portwright uart`

```text
Serial ports: set the header UART's baud rate and framing

Usage: portwright uart [OPTIONS] <COMMAND>

Commands:
  configure  Set the line (baud rate, framing) until the dongle resets, print
             what was set
  help       Print this message or the help of the given subcommand(s)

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
```

#### `portwright uart configure`

```text
Set the line (baud rate, framing) until the dongle resets, print what was set

The header UART runs at 4 Bd ..= 8 Mbaud; above 4 Mbaud only 64 MHz / k is
possible: 8, 7.11, 6.4, 5.82, 5.33 Mbaud. 9 data bits, 5 and 6 are refused.

Usage: portwright uart configure [OPTIONS] <BAUD> [FRAMING]

Arguments:
  <BAUD>
          Baud rate; the dongle sets the nearest its divider can do and says
          which

  [FRAMING]
          Data bits, parity, stop bits, e.g. `8N1` or `7E2`

          [default: 8N1]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --port <PORT>
          Which UART

          Possible values:
          - header: Header J101: IO7 (pin 1) TX, IO8 (pin 2) RX
          - plug:   The plug SBU lines (not implemented in the firmware yet)

          [default: header]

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
```

### `portwright settings`

```text
Device settings kept in flash: plug VBUS at boot, button action, meter
window/deadband, plug UART defaults

Usage: portwright settings [OPTIONS] <COMMAND>

Commands:
  show   Show every setting
  set    Change one setting; prints the value actually stored
  reset  Every setting and the label back to defaults; factory data stays
  help   Print this message or the help of the given subcommand(s)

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
```

#### `portwright settings show`

```text
Show every setting

Usage: portwright settings show [OPTIONS]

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
```

#### `portwright settings set`

```text
Change one setting; prints the value actually stored

Usage: portwright settings set [OPTIONS] <KEY> [VALUE]

Arguments:
  <KEY>
          Setting to change

          Possible values:
          - plug_vbus_at_boot: `plug.vbus_mode` at boot: `off`, `on
            [--max-voltage V]`, `auto --trip A [--max-voltage V]`
          - button_action:     Boot value of `inputs.button_action`: `off`,
            `toggle-vbus`, `cycle-vbus` or `toggle-data`
          - meter_window:      Boot value of `meter.window`: a duration, 0.9
            ms..=14.9 ms (one ADC buffer), e.g. `10ms`
          - meter_deadband:    Boot value of `meter.deadband`: `VOLT,AMPERE`
            (e.g. `20mV,10mA`), or `--voltage`/`--current`
          - uart_plug:         Default config of `uart[0]`: `"BAUD
            BITSPARITYSTOP"` (quoted), e.g. `"115200 8N1"`

  [VALUE]
          New value; see the key's help for its shape. Quote it if it has a
          space (`uart_plug`)

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --max-voltage <VOLT>
          `plug_vbus_at_boot on|auto`: the voltage limit of the switch at boot
          (default 5.5 V)

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --trip <AMPERE>
          `plug_vbus_at_boot auto`: cut above this current

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --voltage <VOLT>
          `meter_deadband`: the voltage part, instead of VALUE (needs
          `--current` too)

      --current <AMPERE>
          `meter_deadband`: the current part, instead of VALUE (needs
          `--voltage` too)

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright settings reset`

```text
Every setting and the label back to defaults; factory data stays

Usage: portwright settings reset [OPTIONS]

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
```

### `portwright debug`

```text
Bring-up and production test: MCU pins by net name, boot pins, hub SMBus, UCPD,
peripheral registers

Usage: portwright debug [OPTIONS] <COMMAND>

Commands:
  pin   One MCU pin by net name or port pin
  pins  Every bonded MCU pin with its net, mode and level
  hub   The hub's SMBus registers
  ucpd  UCPD ports: role and CC line states; `--role` sets one
  reg   Read 32-bit words of peripheral space (never memory)
  help  Print this message or the help of the given subcommand(s)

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
```

#### `portwright debug pin`

```text
One MCU pin by net name or port pin

Usage: portwright debug pin [OPTIONS] <COMMAND>

Commands:
  get   Registers of one pin: mode, pull, AF, the level it drives and the level
        it reads
  set   Set a pin up: `high` / `low` (push-pull output), or a mode with an
        optional level
  af    Put a pin on an alternate function 0..=7 (type and pull stay)
  help  Print this message or the help of the given subcommand(s)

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
```

##### `portwright debug pin get`

```text
Registers of one pin: mode, pull, AF, the level it drives and the level it reads

Usage: portwright debug pin get [OPTIONS] <PIN>

Arguments:
  <PIN>
          Net name (`RELAY_EN`, `~PWR_FLT`) or port pin (`PA5`)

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
```

##### `portwright debug pin set`

```text
Set a pin up: `high` / `low` (push-pull output), or a mode with an optional
level

Refused always: NRST, supply pins, our own USB and SWD, CC_DA_EN, the VBUS
enables (use `pw power` / `pw header`), the hub's reset and I2C (use `pw debug
hub`). Refused while a function runs on them: the LEDs, the meter and button
inputs, the header UART, V_SBU select, an SWD session, a UCPD role. Refused when
the change would make two pins fight on the board (tied nets, SBU_OE with PA0 /
PA1).

Usage: portwright debug pin set [OPTIONS] <PIN> <SETTING> [LEVEL]

Arguments:
  <PIN>
          Net name (`RELAY_EN`, `~PWR_FLT`) or port pin (`PA5`)

  <SETTING>
          `high`, `low`, or a mode

          Possible values:
          - high:               Push-pull output, high [aliases: 1, hi]
          - low:                Push-pull output, low [aliases: 0, lo]
          - analog:             Analog: input buffer off, the reset state
          - input:              Input, floating [aliases: in]
          - input-pull-up:      Input with the internal pull-up [aliases: pu]
          - input-pull-down:    Input with the internal pull-down [aliases: pd]
          - push-pull:          Push-pull output [aliases: out, pp]
          - open-drain:         Open-drain output [aliases: od]
          - open-drain-pull-up: Open-drain output with the internal pull-up
            [aliases: odpu]

  [LEVEL]
          Level of an output mode (kept as it is when left out)

          Possible values:
          - high: High [aliases: 1, hi]
          - low:  Low [aliases: 0, lo]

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
```

##### `portwright debug pin af`

```text
Put a pin on an alternate function 0..=7 (type and pull stay)

Usage: portwright debug pin af [OPTIONS] <PIN> <AF>

Arguments:
  <PIN>
          Net name (`RELAY_EN`, `~PWR_FLT`) or port pin (`PA5`)

  <AF>
          Alternate function, 0..=7 (STM32G0B1 datasheet, tables 15-20)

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
```

#### `portwright debug pins`

```text
Every bonded MCU pin with its net, mode and level

Usage: portwright debug pins [OPTIONS]

Options:
      --boot
          The pins as the firmware captured them at boot, before setting
          anything up

  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --diff
          Only the pins not in their reset state (the level a pin reads is not
          compared)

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
```

#### `portwright debug hub`

```text
The hub's SMBus registers

Usage: portwright debug hub [OPTIONS] <COMMAND>

Commands:
  read   Read registers of the hub (U301, USB2512B / USB2514B) over SMBus
  write  Write registers of the hub over SMBus (STATUS/COMMAND 0xFF is refused:
         use `pw hub recover`)
  help   Print this message or the help of the given subcommand(s)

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
```

##### `portwright debug hub read`

```text
Read registers of the hub (U301, USB2512B / USB2514B) over SMBus

Usage: portwright debug hub read [OPTIONS] <REG> [LEN]

Arguments:
  <REG>
          First register, decimal or 0x hex

  [LEN]
          Bytes to read, 1..=32

          [default: 1]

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
```

##### `portwright debug hub write`

```text
Write registers of the hub over SMBus (STATUS/COMMAND 0xFF is refused: use `pw
hub recover`)

Usage: portwright debug hub write [OPTIONS] <REG> <BYTE>...

Arguments:
  <REG>
          First register, decimal or 0x hex

  <BYTE>...
          Bytes, decimal or 0x hex, 1..=32 of them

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
```

#### `portwright debug ucpd`

```text
UCPD ports: role and CC line states; `--role` sets one

Usage: portwright debug ucpd [OPTIONS] [PORT]

Arguments:
  [PORT]
          Port, both when left out

          Possible values:
          - 1: UCPD1: the receptacle, to the computer
          - 2: UCPD2: the plug, to the device under test

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --role <ROLE>
          Set this CC role first (needs PORT)

          Possible values:
          - off:   CC PHY off, the CC pins released
          - rd:    Sink: Rd on both CC lines
          - rp0a9: Source: Rp for default USB current (not on UCPD1 of rev A)
          - rp1a5: Source: Rp for 1.5 A (not on UCPD1 of rev A)
          - rp3a0: Source: Rp for 3.0 A (not on UCPD1 of rev A)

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
```

#### `portwright debug reg`

```text
Read 32-bit words of peripheral space (never memory)

Usage: portwright debug reg [OPTIONS] <ADDR> [N]

Arguments:
  <ADDR>
          Address, word aligned, decimal or 0x hex

  [N]
          Words to read, 1..=32

          [default: 1]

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
```

### `portwright fw`

```text
Firmware version, and update over USB without a debug probe

Usage: portwright fw [OPTIONS] <COMMAND>

Commands:
  version  Show the running firmware: name, version, git commit, build profile
           and API version
  update   Write a firmware ELF over USB and wait for it to start
  help     Print this message or the help of the given subcommand(s)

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
```

#### `portwright fw version`

```text
Show the running firmware: name, version, git commit, build profile and API
version

Usage: portwright fw version [OPTIONS]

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
```

#### `portwright fw update`

```text
Write a firmware ELF over USB and wait for it to start

Reboots the dongle into the STM32 ROM bootloader, erases, writes and verifies
the image, starts it and prints the old and the new version. Takes about 45
seconds. The USB hub in the dongle stays up, so devices behind it are not
disturbed until the new firmware starts.

Usage: portwright fw update [OPTIONS] [ELF]

Arguments:
  [ELF]
          Firmware ELF, `-` for stdin [default:
          fw/portwright/target/thumbv6m-none-eabi/release/portwright]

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
```

### `portwright udev`

```text
Manage the Linux udev rules granting access to a dongle

Usage: portwright udev [OPTIONS] <COMMAND>

Commands:
  generate   Write the rules to stdout for inspection
  install    Install the rules and reload udev
  uninstall  Remove previously installed rules and reload udev
  status     Report whether the rules are installed and the device is accessible
  help       Print this message or the help of the given subcommand(s)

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
```

#### `portwright udev generate`

```text
Write the rules to stdout for inspection

Nothing is installed; redirect the output yourself to review or hand-edit it:

  portwright udev generate > 60-portwright.rules
  sudo install -m 644 60-portwright.rules /etc/udev/rules.d/

Usage: portwright udev generate [OPTIONS]

Options:
  -a, --access <POLICY>
          Access policy encoded in the rule

          `uaccess` is the modern systemd-logind mechanism and the safest
          default, but it only grants access to a user logged in at a local
          seat, so it does nothing on a headless or SSH-only machine. `group`
          works everywhere but requires the group to exist and the user to be a
          member (`plugdev` is absent on some distributions). `all` is maximally
          compatible and least restrictive - it exposes the dongle to every
          local user, so prefer it only on single-user or lab machines.

          Possible values:
          - uaccess: Grant access to the locally logged-in user, TAG+="uaccess"
            [aliases: logind, seat]
          - group:   Grant access to members of --group, MODE="0660" [aliases:
            plugdev]
          - all:     Grant access to every local user, MODE="0666"

          [env: PORTWRIGHT_UDEV_ACCESS=]
          [default: uaccess]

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

  -g, --group <GROUP>
          Group granted access to the device node

          Implies `--access group`, so `--group dialout` is enough; the group
          must exist and the user must be a member of it. Ignored by the other
          access policies.

          [env: PORTWRIGHT_UDEV_GROUP=]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

  -o, --output <PATH>
          Write to a file instead of stdout

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright udev install`

```text
Install the rules and reload udev

Writes the rules file and reloads udev so the change applies to an already
connected dongle. Requires root, so run it under `sudo` or use `generate` and
install the file yourself.

Usage: portwright udev install [OPTIONS]

Options:
  -a, --access <POLICY>
          Access policy encoded in the rule

          `uaccess` is the modern systemd-logind mechanism and the safest
          default, but it only grants access to a user logged in at a local
          seat, so it does nothing on a headless or SSH-only machine. `group`
          works everywhere but requires the group to exist and the user to be a
          member (`plugdev` is absent on some distributions). `all` is maximally
          compatible and least restrictive - it exposes the dongle to every
          local user, so prefer it only on single-user or lab machines.

          Possible values:
          - uaccess: Grant access to the locally logged-in user, TAG+="uaccess"
            [aliases: logind, seat]
          - group:   Grant access to members of --group, MODE="0660" [aliases:
            plugdev]
          - all:     Grant access to every local user, MODE="0666"

          [env: PORTWRIGHT_UDEV_ACCESS=]
          [default: uaccess]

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

  -g, --group <GROUP>
          Group granted access to the device node

          Implies `--access group`, so `--group dialout` is enough; the group
          must exist and the user must be a member of it. Ignored by the other
          access policies.

          [env: PORTWRIGHT_UDEV_GROUP=]

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

  -p, --path <PATH>
          Path of the rules file to write or remove

          [env: PORTWRIGHT_UDEV_RULES=]
          [default: /etc/udev/rules.d/60-portwright.rules]

  -n, --dry-run
          Show what would happen without touching the filesystem

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --no-reload
          Do not run `udevadm control --reload-rules && udevadm trigger`
          afterwards

          Without a reload the change only takes effect after the dongle is
          replugged or the machine is rebooted.

  -q, --quiet
          Suppress non-essential stderr output

      --force
          Overwrite an existing rules file

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright udev uninstall`

```text
Remove previously installed rules and reload udev

Requires root, same as `install`.

Usage: portwright udev uninstall [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -p, --path <PATH>
          Path of the rules file to write or remove

          [env: PORTWRIGHT_UDEV_RULES=]
          [default: /etc/udev/rules.d/60-portwright.rules]

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

  -n, --dry-run
          Show what would happen without touching the filesystem

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --no-reload
          Do not run `udevadm control --reload-rules && udevadm trigger`
          afterwards

          Without a reload the change only takes effect after the dongle is
          replugged or the machine is rebooted.

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

#### `portwright udev status`

```text
Report whether the rules are installed and the device is accessible

Useful when a command fails with a permission error: it reports the installed
rule, the owner/mode of the device node and whether the current user matches.

Usage: portwright udev status [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -p, --path <PATH>
          Path of the rules file to look for

          [env: PORTWRIGHT_UDEV_RULES=]
          [default: /etc/udev/rules.d/60-portwright.rules]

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
```

### `portwright config`

```text
Generate a default config, and inspect/evaluate the effective one

Usage: portwright config [OPTIONS] <COMMAND>

Commands:
  generate  Write a documented default configuration file
  show      Show the effective configuration and where every value comes from
  path      List the configuration files that are searched, in precedence order
  validate  Check a configuration file for unknown keys and invalid values
  help      Print this message or the help of the given subcommand(s)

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
```

#### `portwright config generate`

```text
Write a documented default configuration file

Without `--output` the file is printed to stdout, so it can be reviewed
or redirected before it is installed:

  portwright config generate > portwright.toml

Usage: portwright config generate [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -o, --output <PATH>
          Write to a file instead of stdout

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --force
          Overwrite an existing file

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
```

#### `portwright config show`

```text
Show the effective configuration and where every value comes from

Merges the defaults, the configuration files, the `PORTWRIGHT_*` environment
variables and the global command line flags, then prints the result -
this is exactly what the other commands see.

Pass a KEY to print a single value, which makes it usable in scripts:

  portwright config show usb.port

Usage: portwright config show [OPTIONS] [KEY]

Arguments:
  [KEY]
          Print only this key, e.g. `usb.port` or `udev.access`

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

  -O, --origin
          Annotate every value with the source it was taken from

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
```

#### `portwright config path`

```text
List the configuration files that are searched, in precedence order

Marks which candidates exist, so a file that is ignored because it sits in the
wrong directory is easy to spot.

Usage: portwright config path [OPTIONS] [SCOPE]

Arguments:
  [SCOPE]
          Print only the path of this scope [aliases: local, global, etc]

          Possible values:
          - project: Project configuration, ./portwright.toml [alias: local]
          - user:    User configuration,
            $XDG_CONFIG_HOME/portwright/portwright.toml [alias: global]
          - system:  System configuration, /etc/portwright/portwright.toml
            [alias: etc]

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
```

#### `portwright config validate`

```text
Check a configuration file for unknown keys and invalid values

Without PATH every file in the search path is checked. Exits with a non-zero
status when a file is rejected, so it works as a CI check.

Usage: portwright config validate [OPTIONS] [PATH]

Arguments:
  [PATH]
          File to check instead of the ones in the search path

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
```

### `portwright completions`

```text
Shell completions with live values (device serials, ELF files): print the script
or `--install` it

Usage: portwright completions [OPTIONS] [SHELL]

Arguments:
  [SHELL]
          Shell to generate completions for (with `--install`: just this one,
          default bash, zsh and fish)

          [possible values: bash, elvish, fish, powershell, zsh]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index or USB path)

          [env: PORTWRIGHT_DEVICE=]

      --install
          Write the scripts for `portwright` and `pw` into the shell's per-user
          completion directory instead of printing

      --bin <NAME>
          Command name the script completes

          [default: portwright]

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
```

