---
level: basic
icon: lucide/download
---

# Firmware update

Portwright's firmware is the program that runs on its microcontroller. A new firmware brings fixes and new
features, and a new `pw` sometimes needs one. You update the firmware over the same USB cable you use every day,
with no [[debug probe]]. This page shows how to check the version, how an update works, and what `pw` checks before it
writes anything. It ends with what to do when an update fails, and how to flash a board that has no firmware yet.

## Checking the version

The `pw fw version` command shows the firmware that runs now. The first line names the firmware, its version, whether
it is the standard or the lab firmware, and how it was built. The second line is the version of the interface between
the firmware and `pw`, the API version. The third line is the version of the boot page, a small program at the start
of the flash that checks the firmware before it starts it. The fourth line compares the firmware with the latest
release on GitHub and says whether an update is available:

```console
--8<-- "docs/generated/basic/firmware_update/version.txt"
```

In JSON, the field `git` holds the commit the firmware was built from, and `dirty` says whether the source had
changes that were not committed. A release build from a clean checkout has `dirty` false. The field `git` is null
here because this firmware was built outside a git checkout. The object `latest` holds the latest release.
Its field `refused` is null, or says why `pw` would refuse the release: it has no signature, or this `pw` has no key to
check one with. The signature itself is only checked on the download.

Without a network, the last line says that `pw` could not check for a newer release, and why. The [[exit code]]
stays 0, so a script that reads the version keeps working offline.

## Updating the firmware

The `pw fw update` command without a file takes the latest release. It downloads the firmware image, its checksum, and
its signature from GitHub, checks them, and writes the image to the [[dongle]]. The first line it prints names the
release it checked and the key that signed it. The second line shows the dongle's serial number, the old and the new
version, the image size, and the time the update took:

```console
--8<-- "docs/generated/basic/firmware_update/update.txt"
```

On a real dongle, the update takes about 45 s. The transcripts on this page come from a simulated dongle with a
small image, so they show shorter times. A progress bar on standard error shows each step. With `--format json`,
the command prints one object with the fields `serial`, `result`, `release`, `old`, `new`, `old_api`, `new_api`,
`bytes`, and `seconds`, and two fields for the boot page. The fields `old_api` and `new_api` hold the API version
before and after the update. The field `boot_page_version` holds the version of the boot page on the board, and
`image_boot_page_version` the one in the image.

A dongle that already runs the latest release is left alone, and the command says that it is up to date. A dongle with
a newer firmware than the latest release is left alone too, so nobody can bring back an old firmware by offering it as
the latest. In JSON, `result` is then `up_to_date` or `newer`. To write the release anyway, add `--force`.

The firmware and `pw` are released together. When the latest release is older than your `pw`, the command warns you on
standard error and goes on. Then either your `pw` is a development build, or someone offers an old release as the
latest. After the update, `pw` also warns you when the new firmware reports another version than the release.

An update keeps the kind of firmware that the dongle has, standard or lab. The page about
[the two firmwares](../advanced/variants.md) shows how to change from one to the other.

An update needs the network, unless you give it a file:

```console
--8<-- "docs/generated/basic/firmware_update/offline.txt"
```

## Writing a firmware file

To write a firmware you built yourself, or one you downloaded earlier, give its file to `pw fw update`. The file
is an ELF file, the format the Rust compiler writes. Pass its path, or `-` to read it from standard input:

```console
$ pw fw update fw/portwright/target/thumbv6m-none-eabi/release/portwright
```

That path is the release build in a checkout of the repository. A file is written whatever version it carries. A lab
firmware for a dongle that runs the standard one, or the other way around, needs `--variant` as well. For a file,
neither a checksum nor a signature is checked. The command says so on standard error. Only write a file that you built
yourself or that comes from someone you trust. The file must still fit the flash, as the next sections explain.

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

The `pw fw update` command works with a firmware on any wire line from version 0.41 on. It uses only the part of the
API that every firmware keeps: the version, the serial number, the boot page, and the restart into the ROM bootloader.
The other commands say which side to update, and `pw fw version` and `pw device list` point at `pw fw update`:

```console
--8<-- "docs/generated/basic/firmware_update/older_line.txt"
```

In JSON, `pw fw version` gives the wire line in the field `api_line`: `this_host`, `older`, or `newer`. A firmware
on a newer wire line than `pw` needs a newer `pw`, so update `pw` itself.

A `pw` from version 0.41 on cannot connect to a firmware older than 0.41. An older `pw` cannot connect to a firmware
from 0.41 on. To update a dongle with such an old firmware, hold its boot button while you plug it in.
Then write the firmware with `pw fw first-flash`. Do this only with a revision B board: a revision A board stays on
version 0.38.0.

## What pw checks before it writes

A firmware image runs with full control over the [[dongle]] and over the power it switches. So `pw` must only write
an image that comes from the Portwright project. It relies on four checks:

1. **The connection.** The release and its files come from GitHub over HTTPS. The `pw` tool checks GitHub's
   certificate against the standard set of root certificates and refuses any plain HTTP address, also in a redirect.
2. **The source.** The repository, `vhrdtech/portwright`, is built into `pw`. No configuration file or environment
   variable can point it at another one, and it refuses a download link outside that repository's releases.
3. **The checksum.** Each release carries the image's SHA-256 checksum in its own file. The `pw` tool downloads both
   and compares them before anything reaches the dongle.
4. **The signature.** The maintainer signs each image on their own computer, with a secret key that is never on GitHub.
   The matching public key is built into `pw`. The signature covers the image, its file name, its version, whether it is
   the standard or the lab firmware, and the board and revision it is for. The image also holds its version and its
   kind, and `pw` refuses one that differs from the release's.

<figure class="vz-figure" id="fig:update-checks" markdown="0">
--8<-- "docs/figures/firmware_update_checks.svg"
<figcaption>The image, its checksum, and its signature come from the latest release. Only an image that passes all
four checks reaches the dongle.</figcaption>
</figure>

When the checksum does not match, `pw` stops with [[exit code]] 1 and writes nothing:

```console
--8<-- "docs/generated/basic/firmware_update/mismatch.txt"
```

The checksum catches a download that broke or was cut short. It cannot catch a release that someone forged, because
whoever could change the image could change its checksum too. The signature catches that: someone who takes over the
GitHub repository still has no key to sign with. An old image under a new name fails as well, because its signature
names the old version. The signature protects the `pw` you have. It cannot protect you from a forged `pw`, so take care
where you install `pw` from.

You can build a `pw` without a release key. It cannot check signatures, so it refuses to write a release and only writes
a firmware file that you give it. Both `pw fw update` and `pw fw version` say so:

```console
--8<-- "docs/generated/basic/firmware_update/no_key.txt"
```

Every image, also a file you give, must pass two more checks before the dongle restarts:

- It lies entirely inside the microcontroller's flash.
- It carries a valid header. The build writes this header in front of the firmware, with the firmware's length and a
  checksum over all of it. An image without one, or one that changed after the build, is refused.

The header also names the flash layout, which says where the boot page, the header, and the firmware are. A board
without a boot page, or with one for another layout, cannot start the image. The `pw` tool then writes nothing and
names the way to change over: hold the button while you connect the board, and run `pw fw first-flash`.

The current firmware is for revision B of the board. The `pw` tool asks the dongle for its board revision before it
restarts it. The answer is what the running firmware says, not a measurement. A release is signed for one revision, so
`pw` refuses to write it to a board that reports another revision, or none, also with `--force`. It refuses a revision A
board even with a file. The pins of the two revisions differ, so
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
3. The tool erases the old header, writes the new firmware, and reads it back to verify it. It writes the new header
   last.
4. The dongle restarts. The boot page checks the new firmware and starts it.
5. The tool connects to the new firmware and reads its version.

An update never writes the boot page. When the image carries another version of it, `pw` says so, and the update still
works. To write the new boot page as well, use `pw fw first-flash`.

During the update, Portwright cannot switch or measure anything. The USB hub inside it stays up, so other devices
behind the hub stay connected, and so do the USB data of the [[plug]].

The [[device under test]] notices the update in one way: the plug's VBUS turns off when the microcontroller restarts.
It stays off after the update until you turn it on again, so a device that takes its power from the plug turns off.
The only exception is the setting `plug_vbus_at_boot`, which turns VBUS on again when the new firmware starts.
[[VIO]] turns off as well, and `vio_at_boot` brings it back in the same way.

Disconnect a device that must not lose its power, or update Portwright while nothing is on its [[plug]].

## When an update fails

The command exits with an [[exit code]] that says where it stopped:

| Code | What happened |
|---|---|
| 1 | The file or the release could not be read, its checksum differs, its signature is missing or wrong, the image is another version than the release, the image has no valid header, or writing or verifying the flash failed. |
| 3 | No dongle matched, or several did and you did not pick one. |
| 4 | The firmware refused to restart into the ROM bootloader, the board is revision A or not the revision the release is for, or the image does not fit its boot page. |
| 5 | The ROM bootloader or the new firmware did not show up in time. |

An update can stop halfway, for example because the power fails, the cable comes loose, or the computer shuts down.
You can repeat it from the computer, without a debug probe and without touching the board.

This works because of the order of the write. The header of the image is erased first and written last. At every
start, the boot page looks for the header, and it starts the ROM bootloader when the header is missing or damaged.
After a power-on, it also compares the whole firmware with the checksum in the header. Half an image therefore never
runs. What you do next depends on the moment the update stopped:

| The update stopped | Portwright after a power failure | Portwright that kept its power | Next command |
|---|---|---|---|
| Before the flash was erased | Starts the old firmware | Waits in the ROM bootloader | `pw fw update`, or `pw fw first-flash` from the bootloader |
| While the image was written | Starts the ROM bootloader | Waits in the ROM bootloader | `pw fw first-flash` |
| After the image was verified | Starts the new firmware | Waits in the ROM bootloader, or starts the new firmware | None, or `pw fw first-flash` from the bootloader |

The `pw fw update` command needs a running firmware, so it cannot write a board that waits in the ROM bootloader. It
says so, lists the board, and names the command that can:

```console
--8<-- "docs/generated/basic/firmware_update/interrupted.txt"
```

If a complete firmware does not work, Portwright rescues itself. A start counts as healthy once the firmware has a
working USB connection or has run for 10 s. The boot page counts the starts, and after three in a row that are not
healthy, it starts the ROM bootloader. A firmware that crashes early therefore cannot lock you out, because the dongle
stays reachable over USB.

A firmware that stops responding without a crash is caught as well. The boot page starts a watchdog, a timer in the
microcontroller that restarts it unless the firmware resets the timer in time. A firmware that hangs for about 8 s is
restarted, and a hang during the start counts as a start that is not healthy.

If no Portwright and no bootloader shows up, hold the button while you connect the board, and run
`pw fw first-flash`. The button works on every board whose [boot button option](#the-boot-button) is set.

## Flashing a board without firmware

A board that comes straight from assembly has an empty flash. Its microcontroller then starts the ROM bootloader,
so the board shows up on USB as `0483:df11` and not as a Portwright. The `pw fw first-flash` command finds such a
board, writes the latest release, and connects to the firmware that starts. It needs no debug probe. It writes the
standard firmware, unless you add `--variant lab`:

```console
--8<-- "docs/generated/basic/firmware_update/first_flash.txt"
```

Like `pw fw update`, the command checks the release's signature, and takes a firmware file in place of the release. It
also writes a dongle that has a firmware but waits in the ROM bootloader. Unlike an update, it writes the boot page
too. When the board already has the same boot page, the command leaves that page alone and writes only the firmware,
as an update does.

Every STM32 microcontroller of this family shows the same USB identity in its bootloader. When several boards wait,
`pw` lists them and writes none. Pick one with the start of its serial number or with its USB path:

```console
--8<-- "docs/generated/basic/firmware_update/first_flash_several.txt"
```

!!! warning "Flash revision B boards only"

    The bootloader cannot tell which revision a board has, so `pw fw first-flash` cannot refuse a revision A board as
    `pw fw update` does. Use the command only on a board that you know is revision B.

Before it writes anything, `pw` checks that the chip is the one Portwright uses and that nobody has locked it against
reading. When it writes the boot page, it writes the first eight bytes of the flash last. Without them, the
microcontroller counts its flash as empty. A board that loses its power during the write therefore starts in the
bootloader again. Run the command once more.

Two moments remain in which a power failure can leave those eight bytes damaged instead of empty: the erase of the
first flash page, which takes at most 40 ms, and the write of the eight bytes, which takes about 0.1 ms. If no
bootloader shows up afterwards, use the button, as the next section describes.

### The boot button

Portwright's button can also start the ROM bootloader: hold it while you connect the board. A new chip ignores the
button until one of its option bytes, the settings a chip keeps outside its program memory, is changed. The command
makes this change once, after the image is verified. It then restarts the board, reads the setting back, and prints it
as `FLASH_OPTR`. Every other setting keeps its value.

!!! warning "Keep the board plugged in while the option is written"

    The chip erases all its option bytes and writes them again to change one bit. If it loses its power in that
    moment, which lasts some milliseconds, it can lock itself for good. No tool can then repair it. ST describes this
    in the reference manual RM0444, section 3.4.2, and in the errata sheet ES0548, section 2.2.9. The command prints
    a line right before this step. From that line on, leave the board connected and connect nothing to its plug.
    The transcripts on this page show that line last, because it goes to standard error.

To leave the option bytes alone, add `--no-boot-button`. The board works as usual, except that the button cannot
start the bootloader. You can make the change at any later time with `pw fw boot-button`, which takes the same care:

```console
--8<-- "docs/generated/basic/firmware_update/boot_button_later.txt"
```

If the board does not come back after the option was written, the command exits with code 5 and does not write
again. Disconnect the board, connect it again, and run `pw fw boot-button`. It reads the setting first and writes only
when the setting is still wrong.

## Try it: Update Portwright itself

The lab [Update Portwright itself](https://github.com/vhrdtech/portwright/tree/main/labs/update-portwright) checks the
version and writes a new firmware.
