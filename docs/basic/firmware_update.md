---
level: basic
icon: lucide/download
---

# Firmware update

Portwright's firmware is the program that runs on its microcontroller. A new firmware brings fixes and new
features, and a new `pw` sometimes needs one. You update the firmware over the same USB cable you use every day,
with no [[debug probe]]. This page shows how to check the version, how an update works, and what `pw` checks before it
writes anything. It ends with what to do when an update fails.

## Checking the version

The `pw fw version` command shows the firmware that runs now. The first line names the firmware, its version, and
how it was built. The second line is the version of the interface between the firmware and `pw`, the API version.
The third line compares the firmware with the latest release on GitHub and says whether an update is available:

```console
--8<-- "docs/generated/basic/firmware_update/version.txt"
```

In JSON, the field `git` holds the commit the firmware was built from, and `dirty` says whether the source had
changes that were not committed. A release build from a clean checkout has `dirty` false. The field `git` is null
here because this firmware was built outside a git checkout. The object `latest` holds the latest release.

Without a network, the third line says that `pw` could not check for a newer release, and why. The [[exit code]]
stays 0, so a script that reads the version keeps working offline.

## Updating the firmware

The `pw fw update` command without a file takes the latest release. It downloads the firmware image and its
checksum from GitHub, compares them, and writes the image to the [[dongle]]. The first line it prints names the
release it checked. The second line shows the dongle's serial number, the old and the new version, the image size,
and the time the update took:

```console
--8<-- "docs/generated/basic/firmware_update/update.txt"
```

On a real dongle, the update takes about 45 s. The transcripts on this page come from a simulated dongle with a
small image, so they show shorter times. A progress bar on standard error shows each step. With `--format json`,
the command prints one object with the fields `serial`, `result`, `release`, `old`, `new`, `old_api`, `new_api`,
`bytes`, and `seconds`. The fields `old_api` and `new_api` hold the API version before and after the update.

A dongle that already runs the latest release is left alone, and the command says that it is up to date. To write
the same release again, add `--force`. An update needs the network, unless you give it a file:

```console
--8<-- "docs/generated/basic/firmware_update/offline.txt"
```

## Writing a firmware file

To write a firmware you built yourself, or one you downloaded earlier, give its file to `pw fw update`. The file
is an ELF file, the format the Rust compiler writes. Pass its path, or `-` to read it from standard input:

```console
$ pw fw update fw/portwright/target/thumbv6m-none-eabi/release/portwright
```

That path is the release build in a checkout of the repository. A file is always written, whatever version it
carries, and no checksum is compared. The file must still fit the flash, as the next sections explain.

## Updating several dongles

With several [[dongle|dongles]] connected, pick the one to update with `--device`, as on the page about
[several dongles](several_dongles.md). To update all of them, use `--all`. The command updates one dongle after the
other and prints one line for each:

```console
--8<-- "docs/generated/basic/firmware_update/all.txt"
```

If one dongle fails, the command still goes on with the others. Its [[exit code]] is then the one of the first
failure, so a script can tell that something went wrong.

## Updating a firmware on an older wire line

The API between the firmware and `pw` changes over time. Most changes keep both sides working together. A change
that does not starts a new wire line, a new generation of the API. The first number of the wire version names the
line: `wire w4.1` is line 4.

Once the next wire line ships, `pw` will talk to the firmware of every wire line. It will carry the older lines
next to its own, so a new `pw` keeps working with a dongle that you have not updated. You then update the firmware
when you want its new features, not because `pw` changed.

Until then, a `pw` talks only to a firmware on its own wire line. After a `pw` upgrade, an older firmware refuses
every command except the firmware commands.

The `pw fw update` command works with a firmware on any wire line. It uses only the part of the API that every
firmware keeps: the version, the serial number, and the restart into the ROM bootloader. The other commands say
which side to update, and `pw fw version` and `pw device list` point at `pw fw update`:

```console
--8<-- "docs/generated/basic/firmware_update/older_line.txt"
```

In JSON, `pw fw version` gives the wire line in the field `api_line`: `this_host`, `older`, or `newer`. A firmware
on a newer wire line than `pw` needs a newer `pw`, so update `pw` itself.

## What pw checks before it writes

A firmware image runs with full control over the [[dongle]] and over the power it switches. So `pw` must only write
an image that comes from the Portwright project. It relies on three checks:

1. **The connection.** The release and its files come from GitHub over HTTPS. The `pw` tool checks GitHub's
   certificate against the standard set of root certificates and refuses any plain HTTP address, also in a redirect.
2. **The source.** The repository, `vhrdtech/portwright`, is built into `pw`. No configuration file or environment
   variable can point it at another one, and it refuses a download link outside that repository's releases.
3. **The checksum.** Each release carries the image's SHA-256 checksum in its own file. The `pw` tool downloads both
   and compares them before anything reaches the dongle.

<figure class="vz-figure" id="fig:update-checks" markdown="0">
--8<-- "docs/figures/firmware_update_checks.svg"
<figcaption>The image and its checksum come from the latest release. Only an image that passes all three checks
reaches the dongle.</figcaption>
</figure>

When the checksum does not match, `pw` stops with [[exit code]] 1 and writes nothing:

```console
--8<-- "docs/generated/basic/firmware_update/mismatch.txt"
```

The checksum catches a download that broke or was cut short. It cannot catch a release that someone forged, because
whoever could change the image could change its checksum too. In that respect, the firmware is as trustworthy as
the `pw` you installed from the same repository. Signed releases, which `pw` would check against a key built into
it, are planned.

Every image, also a file you give, must lie entirely inside the microcontroller's flash. An image that does not is
refused before the dongle restarts.

The current firmware is for revision B of the board. The `pw` tool asks the dongle for its board revision before it
restarts it, and refuses a revision A board, also with `--force` or with a file. The pins of the two revisions differ, so
the new firmware would switch the wrong lines there. The last firmware for revision A is release v0.38.0, at the tag
`rev-a-final`, and `pw` 0.38.0 writes it.

## What happens during an update

The microcontroller has a bootloader in its ROM, put there by the chip maker. This ROM bootloader
can write the flash memory over USB, and nothing can erase it. An update therefore works even when the old firmware
is broken. The update runs in five steps, as [[fig:update-steps]] shows:

<figure class="vz-figure" id="fig:update-steps" markdown="0">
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
behind the hub stay connected, and so do the USB data of the [[plug]].

The [[device under test]] notices the update in one way: the plug's VBUS turns off when the microcontroller restarts.
It stays off after the update until you turn it on again, so a device that takes its power from the plug turns off.
The only exception is the setting `plug_vbus_at_boot`, which turns VBUS on again when the new firmware starts.

Disconnect a device that must not lose its power, or update Portwright while nothing is on its [[plug]].

## When an update fails

The command exits with an [[exit code]] that says where it stopped:

| Code | What happened |
|---|---|
| 1 | The file or the release could not be read, its checksum differs, or writing or verifying the flash failed. |
| 3 | No dongle matched, or several did and you did not pick one. |
| 4 | The firmware refused to restart into the ROM bootloader, or the board is revision A. |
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

## Try it: Update Portwright itself

The lab [Update Portwright itself](https://github.com/vhrdtech/portwright/tree/main/labs/update-portwright) checks the
version and writes a new firmware.
