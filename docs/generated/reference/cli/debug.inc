## `portwright debug`

```help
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

### `portwright debug pin`

```help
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

#### `portwright debug pin get`

```help
Registers of one pin: mode, pull, AF, the level it drives and the level it reads

Usage: portwright debug pin get [OPTIONS] <PIN>

Arguments:
  <PIN>
          Net name of the dongle's board (`RELAY_EN` on a B153A) or port pin
          (`PA5`)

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

#### `portwright debug pin set`

```help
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
          Net name of the dongle's board (`RELAY_EN` on a B153A) or port pin
          (`PA5`)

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

#### `portwright debug pin af`

```help
Put a pin on an alternate function 0..=7 (type and pull stay)

Usage: portwright debug pin af [OPTIONS] <PIN> <AF>

Arguments:
  <PIN>
          Net name of the dongle's board (`RELAY_EN` on a B153A) or port pin
          (`PA5`)

  <AF>
          Alternate function, 0..=7 (STM32G0B1 datasheet, tables 15-20)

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

### `portwright debug pins`

```help
Every bonded MCU pin with its net, mode and level

Usage: portwright debug pins [OPTIONS]

Options:
      --boot
          The pins as the firmware captured them at boot, before setting
          anything up

  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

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

### `portwright debug hub`

```help
The hub's SMBus registers

Usage: portwright debug hub [OPTIONS] <COMMAND>

Commands:
  read   Read registers of the hub (U301, USB2512B / USB2514B) over SMBus
  write  Write registers of the hub over SMBus (STATUS/COMMAND 0xFF is refused:
         use `pw hub recover`)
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

#### `portwright debug hub read`

```help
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

#### `portwright debug hub write`

```help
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

### `portwright debug ucpd`

```help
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
          Select the target dongle (serial number, index, USB path or label)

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

### `portwright debug reg`

```help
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
