---
level: basic
icon: lucide/download
---

# Firmware update

Portwright's firmware is the program that runs on its microcontroller. A new firmware brings fixes and new
features, and a new `pw` sometimes needs one. You update the firmware over the same USB cable you use every day,
with no debug probe. This page shows how to check the version, how an update works, and what to do when one fails.

## Checking the version

The `pw fw version` command shows the firmware that runs now. The first line names the firmware, its version, and
how it was built. The second line is the version of the interface between the firmware and `pw`, the API version:

```console
--8<-- "docs/generated/basic/firmware_update/version.txt"
```

In JSON, the field `git` holds the commit the firmware was built from, and `dirty` says whether the source had
changes that were not committed. A release build from a clean checkout has `dirty` false. The field `git` is null
here because this firmware was built outside a git checkout.

## Updating the firmware

The `pw fw update` command writes a firmware file to the dongle. The file is an ELF file, the format the Rust
compiler writes. Pass its path, or `-` to read it from standard input:

```console
$ pw fw update portwright.elf
```

Without a path, the command takes the release build in a checkout of the repository. That file is
`fw/portwright/target/thumbv6m-none-eabi/release/portwright`, so run the command from the top of the checkout after
you built the firmware.

The update takes about 45 s. A progress bar on standard error shows each step. When the new firmware runs, the command
prints the serial number of the [[dongle]] with the old and the new version. A second line gives the size of the image
and the time the update took. With `--format json`, it prints one object with the fields `serial`, `old`, `new`,
`bytes`, and `seconds`.

With several dongles connected, pick the one to update with `--device`, as on the page about
[several dongles](several_dongles.md).

## What happens during an update

The microcontroller has a bootloader in its read-only memory (ROM), put there by the chip maker. This ROM bootloader
can write the flash memory over USB, and nothing can erase it. An update therefore works even when the old firmware
is broken. The update runs in five steps:

<figure class="vz-figure" markdown="0">
--8<-- "docs/figures/firmware_update_steps.svg"
<figcaption>For most of the update, the ROM bootloader runs instead of the firmware. The hub stays up, but the
plug's VBUS turns off.</figcaption>
</figure>


1. The `pw` tool asks the running firmware to restart into the ROM bootloader.
2. The [[dongle]] leaves USB and comes back as the ROM bootloader, with the same serial number. The `pw` tool finds
   it by that serial number.
3. The tool erases the flash, writes the new image, and reads it back to verify it.
4. The ROM bootloader starts the new firmware.
5. The tool connects to the new firmware and reads its version.

During the update, Portwright cannot switch or measure anything. The USB hub inside it stays up, so other devices
behind the hub stay connected. The [[device under test]] notices the update in two ways:

- The [[plug]]'s VBUS turns off when the microcontroller restarts, and it stays off after the update until you turn it
  on again. A device that takes its power from the plug turns off. The only exception is the setting
  `plug_vbus_at_boot`, which turns VBUS on again when the new firmware starts.
- On rev A boards, the ROM bootloader also cuts the USB data of the plug. The device drops off USB for the whole
  update and comes back when the new firmware runs.

Disconnect a device that must not lose its power, or update Portwright while nothing is on its [[plug]].

## When an update fails

The command exits with an [[exit code]] that says where it stopped:

| Code | What happened |
|---|---|
| 1 | The file could not be read, or writing or verifying the flash failed. |
| 3 | No dongle matched, or several did and you did not pick one. |
| 4 | The firmware refused to restart into the ROM bootloader. |
| 5 | The ROM bootloader or the new firmware did not show up in time. |

A failed write leaves the [[dongle]] in the ROM bootloader, where it shows up as the USB device `0483:df11`.
Disconnect Portwright and connect it again: it then starts the firmware that is in its flash.

If that firmware does not start, Portwright rescues itself. A start counts as healthy once the firmware has a working
USB connection or has run for 10 s. After three starts in a row that are not healthy, the next start goes to the ROM
bootloader. A firmware that crashes early therefore
cannot lock you out, because the dongle stays reachable over USB.

The `pw fw update` command needs a running firmware to start the update, so it cannot write a dongle that already
waits in the ROM bootloader. The WireWeaver command-line tool `ww` can. Its `dfu stm32 list` command shows the
serial number of the waiting bootloader, and `dfu stm32 flash` writes the file to it. Put that serial number in
place of `SERIAL`:

```console
$ ww dfu stm32 list
$ ww dfu stm32 -s SERIAL flash portwright.elf --wait 10 --follow
```

The `--wait` option waits up to 10 s for the bootloader to appear, and `--follow` waits for the new firmware to start
after the write.

## Try it

Lab 17, [Update Portwright itself](https://github.com/vhrdtech/portwright/tree/main/labs/update-portwright), checks
the version and writes a new firmware.
