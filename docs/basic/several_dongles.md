---
level: basic
icon: lucide/layers
---

# Several dongles

This page will teach you to tell several Portwrights apart by name, to see where each one is plugged in, and to run one command on a whole group of them.

## Name each dongle

Every dongle has a serial number, but a serial number is hard to remember. Give each dongle a short label instead: `pw --device 0A1B2C3D0001 device label rack-1` stores the name in the dongle itself, so it stays with the dongle when you move it to another port or another computer.

Choose labels that share a prefix for dongles that do the same job (`rack-1`, `rack-2`). The prefix lets you address the whole group later with a pattern.

## List the dongles

`pw device list` shows one line per dongle, ordered by USB path. `pw device list --tree` shows the same dongles by USB bus, hub, and port, which tells you which cable to follow when a dongle needs to be replugged.

```console
--8<-- "docs/generated/basic/several_dongles/list.txt"
```

A line without a name, such as `3-1` above, is a hub that has dongles behind it.

## Run one command on a group

`pw each PATTERN -- COMMAND` runs `COMMAND` on every dongle whose label matches `PATTERN`, all at the same time. The pattern is a glob: `*` stands for any text, `?` for one character, and case does not matter. `*` alone matches every dongle, including the ones without a label.

The command is any `pw` command, written without the `pw` and without `--device`. `each` prints one result line per dongle: the label, `ok` or the exit code, and the first line of what the command printed.

```console
--8<-- "docs/generated/basic/several_dongles/each.txt"
```

Add `--full` to print everything each dongle answered. With `--format json` or `--format jsonl`, you get a record per dongle with its label, serial number, `ok`, `exit`, `stdout`, and `stderr`.

## When one dongle fails

`each` exits with code 1 when any run failed, so a script can stop on it. The result line of a failed dongle carries that command's own exit code, and the number of failures goes to standard error. When no label matches, `each` exits with code 3, the same as for a missing dongle, and lists the labels it did find.

```console
--8<-- "docs/generated/basic/several_dongles/failed.txt"
```

## Permissions for several dongles

The udev rule that grants access to one dongle covers all of them, because it matches the dongle by its USB identifiers and not by its serial number. Run `sudo pw udev install` once per computer. The [udev command reference](../reference/cli/udev.md) lists the options.
