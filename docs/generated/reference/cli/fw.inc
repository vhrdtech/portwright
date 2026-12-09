## `portwright fw`

```help
Firmware version, and update over USB without a debug probe

Usage: portwright fw [OPTIONS] <COMMAND>

Commands:
  version  Show the running firmware and the latest release's: name, version,
           git commit, build profile, API version
  update   Write the latest firmware release, or a firmware ELF, over USB and
           wait for it to start
  help     Print this message or the help of the given subcommand(s)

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

Without ELF, takes the latest release from GitHub, downloads its image and
SHA-256 and compares them before anything is written: a mismatch writes nothing.
A dongle that already runs the latest release is left alone unless --force.

Reboots the dongle into the STM32 ROM bootloader, erases, writes and verifies
the image, starts it and prints the old and the new version. Takes about 45
seconds. The USB hub in the dongle stays up, so devices behind it are not
disturbed until the new firmware starts.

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
          Write the latest release also to a dongle that already runs it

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
  pw fw update                 the latest release on the selected dongle
  pw fw update --all           the latest release on every connected dongle, one
  after another
  pw fw update portwright.elf  an ELF built here
  (fw/portwright/target/thumbv6m-none-eabi/release/portwright)
```

