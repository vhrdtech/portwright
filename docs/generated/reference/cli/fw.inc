## `portwright fw`

```help
Firmware version, and update over USB without a debug probe

Usage: portwright fw [OPTIONS] <COMMAND>

Commands:
  version      Show the running firmware and the latest release's: name,
               version, git commit, build profile, API version
  update       Write the latest firmware release, or a firmware ELF, over USB
               and wait for it to start
  first-flash  Flash a board that has no firmware yet, over USB: it waits in the
               STM32 ROM bootloader
  boot-button  Make the boot button of a running dongle work, when the first
               flash left it out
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
```

### `portwright fw version`

```help
Show the running firmware and the latest release's: name, version, git commit,
build profile, API version

The latest release is asked from GitHub. Without network the line says it could
not check, and the exit code stays 0.

Usage: portwright fw version [OPTIONS]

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

### `portwright fw update`

```help
Write the latest firmware release, or a firmware ELF, over USB and wait for it
to start

Without ELF, takes the latest release from GitHub and checks its SHA-256 and its
signature, made with a key built into pw, before anything is written: on a
mismatch, or without a signature, nothing is. A dongle that already runs the
latest release, or a newer version, is left alone unless --force. One whose
firmware reports another board revision than the release is signed for, or none,
is refused, also with --force.

An ELF given as a file is written without a signature check, and a line on
stderr says so: only give one you trust.

The dongle keeps the firmware variant it runs, standard or lab. --variant
switches it: standard has the USB network interface, lab has CAN in its room. A
switch says what is gained and lost and asks first; --yes answers for a script.
The settings stay. An ELF of the other variant is refused without --variant.

Reboots the dongle into the STM32 ROM bootloader, erases, writes and verifies
the image, starts it and prints the old and the new version. Takes about 45
seconds. The USB hub in the dongle stays up, so devices behind it are not
disturbed until the new firmware starts.

Interrupted, the board waits in the bootloader and `pw fw first-flash` writes it
from there. The boot page, the small program at the start of the flash that
checks the firmware at every start, is never written by an update. A board that
has none yet, or an ELF without one, is refused before anything is written.

Usage: portwright fw update [OPTIONS] [ELF]

Arguments:
  [ELF]
          Firmware ELF, `-` for stdin [default: the latest release]

Options:
      --all
          Update every connected dongle, one after another, a result line each;
          --device is not used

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

      --force
          Write the latest release also to a dongle that already runs it, or a
          newer version

      --color <WHEN>
          When to colourise output

          Possible values:
          - auto:   Colourise only when stderr/stdout is a TTY that supports it
          - always: Always emit colour escape sequences
          - never:  Never emit colour escape sequences

          [default: auto]

      --variant <VARIANT>
          Switch to this firmware variant: standard (USB network interface) or
          lab (CAN) [default: the one that runs]

          [possible values: standard, lab]

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -y, --yes
          Switch the variant without asking; other updates never ask

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')

Examples:
  pw fw update                 the latest release on the selected dongle
  pw fw update --all           the latest release on every connected dongle, one
  after another
  pw fw update --variant lab   switch to the lab firmware, which has CAN and no
  network interface
  pw fw update portwright.elf  an ELF built here
  (fw/portwright/target/thumbv6m-none-eabi/release/portwright)
```

### `portwright fw first-flash`

```help
Flash a board that has no firmware yet, over USB: it waits in the STM32 ROM
bootloader

A blank board shows up on USB as an STM32 bootloader (0483:df11), not as a
Portwright. Writes and verifies the latest release, or ELF, starts it and prints
the version that came up. The release's signature is checked as in `fw update`,
an ELF's is not. With several boards in the bootloader, pick one with --device
SERIAL or --device path:PATH; none is guessed.

Once the image is verified, sets the chip's option that makes the boot button
work (nBOOT_SEL = 0) and reads it back. Keep the board plugged in during that
step: losing power inside it can lock the chip for good. Interrupted anywhere
else, the board can be flashed again. The boot page is written too, unless the
board has the same one. The bootloader does not tell the board's revision: flash
revision B boards only.

Nor does it tell which firmware variant the board had: without --variant the
standard one is written, and a line on stderr says so.

Usage: portwright fw first-flash [OPTIONS] [ELF]

Arguments:
  [ELF]
          Firmware ELF, `-` for stdin [default: the latest release]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

          [env: PORTWRIGHT_DEVICE=]

      --no-boot-button
          Leave the chip's option bytes alone: the boot button does nothing
          until `pw fw boot-button`

  -f, --format <FORMAT>
          Output format

          Possible values:
          - text:  Human-readable, aligned, colourised on a TTY
          - json:  One JSON value
          - jsonl: Newline-delimited JSON (e.g. for streaming commands)

          [env: PORTWRIGHT_OUTPUT=]
          [default: text]

      --variant <VARIANT>
          The firmware variant to write: standard (USB network interface) or lab
          (CAN) [default: the ELF's, or standard]

          [possible values: standard, lab]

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
  pw fw first-flash                   the latest release on the only board in
  the bootloader
  pw --device 2038 fw first-flash     one of several, by the start of its serial
  pw fw first-flash portwright.elf    an ELF built here
  pw fw first-flash --no-boot-button  leave the chip's options as they are
```

### `portwright fw boot-button`

```help
Make the boot button of a running dongle work, when the first flash left it out

Reboots the dongle into the STM32 ROM bootloader, reads the chip's option bytes
and changes nBOOT_SEL to 0 only when it is not 0 yet, reads it back and starts
the firmware again. Keep the dongle plugged in: losing power inside the write
can lock the chip for good.

Usage: portwright fw boot-button [OPTIONS]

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
