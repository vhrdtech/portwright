---
level: basic
icon: lucide/download
---

# Firmware update

Portwright's firmware improves with each release, and a newer `pw` sometimes needs a newer firmware for a command.
This page shows how to check which firmware a [[dongle]] runs and how to update it over USB. It also explains what
`pw` checks before it writes anything to the dongle. You need no debug probe and no extra tools.

## Checking the version

The `pw fw version` command shows the firmware the [[dongle]] runs and the API version it speaks. It also asks GitHub
for the latest release and compares the two. The `latest` line says whether an update is available:

```console
--8<-- "docs/generated/basic/firmware_update/update.txt"
```

The `pw fw update` command without a file takes the latest release. It downloads the firmware image and its
checksum, compares them, and then writes the image. To do so, it reboots the dongle into the bootloader built into
its microcontroller and erases the flash. Then it writes and verifies the image and starts the new firmware. The result line
shows the old and the new version.

An update takes about 45 seconds on a real dongle. The transcripts on this page come from a simulated dongle with a
small image, so they show shorter times. The USB hub inside the dongle stays up the whole time, so devices behind
it keep working until the new firmware starts.

A dongle that already runs the latest release is left alone, and `pw fw update` says that it is up to date. To write
the same release again, add `--force`.

## Updating several dongles

With several [[dongle|dongles]] connected, `pw fw update` asks you to pick one with `--device`, as every command does. To update
all of them, use `--all`. The command updates one dongle after the other and prints one line for each:

```console
--8<-- "docs/generated/basic/firmware_update/all.txt"
```

If one dongle fails, the command still goes on with the others. Its [[exit code]] is then the one of the first failure,
so a script can tell that something went wrong. The [exit code reference](../reference/exit_codes.md) lists the
codes.

## What pw checks before it writes

A firmware image runs with full control over the [[dongle]] and over the power it switches. So `pw` must only write
an image that comes from the Portwright project. It relies on three checks:

1. **The connection.** The release and its files come from GitHub over HTTPS. `pw` checks GitHub's certificate
   against the standard set of root certificates and refuses any plain HTTP address, also in a redirect.
2. **The source.** The repository, `vhrdtech/portwright`, is built into `pw`. No configuration file or environment
   variable can point it at another one, and it refuses a download link outside that repository's releases.
3. **The checksum.** Each release carries the image's SHA-256 checksum in its own file. `pw` downloads both and
   compares them before anything reaches the dongle.

<figure class="vz-figure" markdown="0">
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

Every image, also one you give as a file, must lie entirely inside the microcontroller's flash. An image that does
not is refused before the dongle reboots.

## Without a network

Without a network, `pw fw version` still shows the running firmware and says that it could not check for a newer
one. Its [[exit code]] stays 0, so scripts that read the version keep working offline. An update needs the network,
unless you give it a file:

```console
--8<-- "docs/generated/basic/firmware_update/offline.txt"
```

## Writing a firmware you built

To write a firmware you built yourself, or one you downloaded earlier, give its ELF file to `pw fw update`. A `-`
reads the file from standard input. A release build of the firmware in the repository ends up in
`fw/portwright/target/thumbv6m-none-eabi/release/portwright`:

```sh
pw fw update fw/portwright/target/thumbv6m-none-eabi/release/portwright
```

A file is always written, whatever version it carries, and `pw` does not compare it with any checksum. The flash
check above still applies.
