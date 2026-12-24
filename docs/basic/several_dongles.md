---
level: basic
icon: lucide/layers
---

# Several dongles

A test bench often has more than one Portwright. One charges a phone, another powers a board under development, and a
third runs a board overnight. Every `pw` command then has to know which [[dongle]] you mean. This page shows how to pick
one, how to give each a name, and how to keep that choice for a project.

## Listing the dongles

The `pw device list` command lists every Portwright on the computer. With two connected, a command that does not
say which one to use stops with [[exit code]] 3 and lists the candidates:

```console
--8<-- "docs/generated/basic/several_dongles/list.txt"
```

Each line shows a [[dongle]]'s index, serial number, USB path, API version, board, and label. The index is the position
in the list, sorted by USB path. The USB path names the port of the computer and of any hubs on the way. It stays the
same as long as the cables stay in the same ports. The board is its number and revision, `b153b` for a B153 of revision
B, and `-` when the firmware is too old to name it.

<figure class="vz-figure" id="fig:two-dongles" markdown="0">
--8<-- "docs/figures/two_dongles.svg"
<figcaption>The two dongles of the transcript. Each one has an index, a USB path, a serial number, and a label, and
any of the four picks it.</figcaption>
</figure>

To see the dongles by USB bus, hub, and port, add `--tree`. The tree tells you which cable to follow when a dongle needs
to be replugged. A line without a label, such as `3-1` below, is a hub with dongles behind it:

```console
--8<-- "docs/generated/basic/several_dongles/tree.txt"
```

## Picking a dongle with a selector

The global option `--device`, short `-d`, takes a selector. A selector is a value that matches exactly one
[[dongle]].
It can take four forms:

| Selector | Example | Matches |
|---|---|---|
| Index | `1` | The dongle at that position in `pw device list` |
| Serial number | `0035` | The dongle whose serial number starts with these characters, in any case |
| USB path | `3-1.4.1` | The dongle on that USB port |
| Label | `board` | The dongle with this label, in any case |

The transcript picks the phone's dongle by its index and the board's dongle by its label. Then it picks the phone's
dongle again by the start of its serial number:

```console
--8<-- "docs/generated/basic/several_dongles/select.txt"
```

A plain value of up to three digits is an index, and a value such as `3-1.4.1` is a USB path. Any other value is the
start of a serial number, and it is a label only when no serial number starts with it. A label such as `cafe` also looks
like the start of a serial number. To make the meaning explicit, write the form in front: `label:cafe`, `serial:0035`,
`index:1`, or `path:3-1.4.1`.

The index changes when you connect a dongle to another port, and the USB path changes when you move a cable. The
serial number and the label belong to the dongle itself, so they are the safer choice in a script. A selector that
matches no dongle, or more than one, stops the command with [[exit code]] 3.

To see which physical dongle a selector picks, let it blink its LEDs: `pw --device board led identify` blinks for
5 s.

## Giving a dongle a label

A label is a name you give a [[dongle]], with free-text notes beside it. Portwright keeps both in its flash, so the
label stays with the dongle through restarts and on another computer. The name can be up to 32 bytes long and the notes
up to 256 bytes:

```console
--8<-- "docs/generated/basic/several_dongles/label.txt"
```

Without a name, `pw device label` shows the current name and notes. The dongle reports its label to the computer
only when it connects. The list therefore shows a new label after Portwright restarts or you connect it again.

## Running one command on a group

The command `pw each PATTERN -- COMMAND` runs `COMMAND` on every dongle whose label matches `PATTERN`, all at the same
time. The pattern is a glob: `*` stands for any text, `?` for one character, and case does not matter. A `*` alone
matches every dongle, including the ones without a label. Give [[dongle|dongles]] that do the same job labels with a
common start, such as `rack-1` and `rack-2`, and the pattern `rack-*` addresses them together.

The examples below use three dongles, labelled `rack-1`, `rack-2`, and `sensor`. The command is any `pw` command,
written without the `pw` and without `--device`. The command `pw each` prints one result line per dongle: the label,
`ok` or the [[exit code]], and the first line of what the command printed.

```console
--8<-- "docs/generated/basic/several_dongles/each.txt"
```

Add `--full` to print everything each dongle answered. With `--format json` or `--format jsonl`, you get a record per
dongle with its label, serial number, `ok`, `exit`, `stdout`, and `stderr`.

The command `pw each` exits with code 1 when any run failed, so a script can stop on it. The result line of a failed
dongle carries that command's own exit code, and standard error gives the number of failures. When no label matches,
`pw each` exits with code 3, the same as for a missing dongle, and lists the labels it found:

```console
--8<-- "docs/generated/basic/several_dongles/failed.txt"
```

## Choosing a dongle for every command

You can set the [[dongle]] once instead of typing `--device` on every line, in one of two ways. For a shell session or a
script, set the variable `PORTWRIGHT_DEVICE`:

```console
$ export PORTWRIGHT_DEVICE=board
$ pw power meter
```

For a project directory, `pw device select` writes the choice into a configuration file:

```console
$ pw device select board
```

The command looks up the dongle and writes its serial number to the key `device` of `portwright.toml` in the
current directory. Every `pw` command started in that directory, or in a directory below it, then uses that dongle.
Because the file holds the serial number, the choice still holds when you move the dongle to another port.

## Keeping the choice in a configuration file

Configuration files can hold three keys: `device` for the selector, `output` for the format, and `color` for the use
of colour. The `pw` tool reads them from these places, and a later place overrides an earlier one, key by key:

1. `/etc/portwright/portwright.toml`, for every user of the computer
2. `~/.config/portwright/portwright.toml`, for your user
3. `portwright.toml` in the current directory, or the nearest one above it
4. The variables `PORTWRIGHT_DEVICE`, `PORTWRIGHT_OUTPUT`, and `PORTWRIGHT_COLOR`
5. The options on the command line

The `pw config` commands show how this works out:

```console
$ pw config path
$ pw config show --origin
$ pw config generate
```

The `pw config path` command lists the files it searches and whether each exists. The `pw config show --origin`
command prints each key with its value and the place the value comes from. The `pw config generate` command prints
a configuration file with every key, commented out, to start from.

## Access to every dongle

On Linux, a [[udev rule]] lets your user open Portwright without administrator rights. The rule that
`pw udev generate` prints matches every Portwright by its USB vendor and product ID, so a second [[dongle]] needs no
further setup. The rule also covers the ROM bootloader that a [firmware update](firmware_update.md) passes through.
[Installation](../reference/installation.md#give-your-user-access-to-the-dongle) shows how to install it. The
`pw udev status` command reports whether the rules are installed and whether `pw` can open the connected dongles.

## Try it: Hello Portwright

The lab [Hello Portwright](https://github.com/vhrdtech/portwright/tree/main/labs/hello) checks that the computer sees a
new [[dongle]] and gives it a name.
