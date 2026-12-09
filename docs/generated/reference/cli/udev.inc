## `portwright udev`

```help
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

### `portwright udev generate`

```help
Write the rules to stdout for inspection

Nothing is installed, and `pw` needs no root. Pipe the output to the rules file
yourself, or save it to
review and edit first:

  portwright udev generate --group plugdev | sudo tee
  /etc/udev/rules.d/60-portwright.rules
  sudo udevadm control --reload-rules
  sudo udevadm trigger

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

### `portwright udev install`

```help
Install the rules and reload udev

Writes the rules file and reloads udev so the change applies to an already
connected dongle. Run it as your own user: only the file write and `udevadm` go
through `sudo` (or `pkexec`), each shown before it runs. `pw` itself never runs
as root.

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

      --lock-wait <DURATION>
          Wait up to DURATION for a dongle another job holds (`device lock`)
          instead of failing at once

          [env: PORTWRIGHT_LOCK_WAIT=]
          [default: 0s]

  -n, --dry-run
          Show what would happen without touching the filesystem

      --no-reload
          Do not run `udevadm control --reload-rules && udevadm trigger`
          afterwards

          Without a reload the change only takes effect after the dongle is
          replugged or the machine is rebooted.

  -v, --verbosity...
          Increase diagnostic detail on stderr (repeatable)

      --force
          Overwrite an existing rules file

  -q, --quiet
          Suppress non-essential stderr output

  -h, --help
          Print help (see a summary with '-h')
```

### `portwright udev uninstall`

```help
Remove previously installed rules and reload udev

Only the file removal and `udevadm` go through `sudo` (or `pkexec`), as in
`install`.

Usage: portwright udev uninstall [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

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

### `portwright udev status`

```help
Report whether the rules are installed and the device is accessible

Useful when a command fails with a permission error: it reports the installed
rule, the owner/mode of the device node and whether the current user matches.

Usage: portwright udev status [OPTIONS]

Options:
  -d, --device <SELECTOR>
          Select the target dongle (serial number, index, USB path or label)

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
