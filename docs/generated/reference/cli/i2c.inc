## `portwright i2c`

```help
Scan an I2C bus, read and write devices: the plug SBU lines or the header

Usage: portwright i2c [OPTIONS] <COMMAND>

Commands:
  scan   Addresses on the bus that answer
  read   Read bytes from a device, optionally from one of its registers
  write  Write bytes to a device
  help   Print this message or the help of the given subcommand(s)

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
```

### `portwright i2c scan`

```help
Addresses on the bus that answer

Usage: portwright i2c scan [OPTIONS]

Options:
      --bus <BUS>
          Which bus

          Possible values:
          - plug:   The plug SBU lines
          - header: Header J101 IO7 (SCL) and IO8 (SDA)

          [default: plug]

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

      --speed <HZ>
          SCL frequency in Hz, 10000 to 400000

          [default: 100000]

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

Examples:
  pw i2c scan
  pw i2c scan --bus header --speed 400000
```

### `portwright i2c read`

```help
Read bytes from a device, optionally from one of its registers

Usage: portwright i2c read [OPTIONS] <ADDRESS> <LEN>

Arguments:
  <ADDRESS>
          7-bit device address, 0x48 or 72

  <LEN>
          Number of bytes

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --reg <BYTE>
          Register (or any bytes) written first, then a repeated start

      --bus <BUS>
          Which bus

          Possible values:
          - plug:   The plug SBU lines
          - header: Header J101 IO7 (SCL) and IO8 (SDA)

          [default: plug]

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

      --speed <HZ>
          SCL frequency in Hz, 10000 to 400000

          [default: 100000]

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

Examples:
  pw i2c read 0x48 2 --reg 0x00
  pw i2c read 0x50 16 --bus header
```

### `portwright i2c write`

```help
Write bytes to a device

Usage: portwright i2c write [OPTIONS] <ADDRESS> <BYTE>...

Arguments:
  <ADDRESS>
          7-bit device address, 0x48 or 72

  <BYTE>...
          Bytes: 0x60 or 96; the first is usually a register

Options:
      --bus <BUS>
          Which bus

          Possible values:
          - plug:   The plug SBU lines
          - header: Header J101 IO7 (SCL) and IO8 (SDA)

          [default: plug]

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

      --speed <HZ>
          SCL frequency in Hz, 10000 to 400000

          [default: 100000]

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

Example: pw i2c write 0x48 0x01 0x60 0xa0
```

