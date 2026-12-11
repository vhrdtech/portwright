---
level: basic
icon: lucide/download
---

# Installation

This page teaches you to install `pw`, the command-line tool of Portwright, and to give your user access to the dongle. `pw` is the short name of the program `portwright`: both names start the same binary.

There is no package repository yet. Packages are built on every CI run of the repository and kept as downloadable artifacts, and a source build works on any system with a Rust toolchain. Linux is the supported system; packages for macOS and Windows are planned, and the plan is in the [packaging notes](https://github.com/vhrdtech/portwright/blob/main/design/packaging/index.md).

## Install a Linux package

The `.deb` and `.rpm` packages hold the same files:

- `portwright`, built in release mode, at `/usr/bin/portwright`.
- `pw`, a symbolic link to `portwright` at `/usr/bin/pw`. The post-install step creates it, so both names point at the same binary after an upgrade.
- A manual page for every command and subcommand, such as `man portwright-device-list`, generated from the same command tree as `--help`. `man pw` points to `portwright(1)`.
- Shell completions for bash, zsh, and fish, for both names.
- A [[udev rule]], `/usr/lib/udev/rules.d/60-portwright.rules`, which gives the user logged in at the local seat access to the dongle.

Download the package from the artifacts of a CI run, then install it with your distribution's tool:

```console
$ sudo apt install ./portwright-cli_*.deb      # Debian, Ubuntu
$ sudo dnf install ./portwright-cli-*.rpm      # Fedora, RHEL
```

The post-install step reloads the udev rules, so a dongle that is already plugged in works without replugging. Removing the package removes the `pw` link and reloads the rules again.

## Build from source

In a checkout of the repository, `just install` builds `portwright` in deploy mode, puts it on your `PATH`, links `pw` to it, and installs the shell completions for your user. It installs no manual pages and no udev rule. Without `just`, run `cargo install --path portwright-cli --locked` and link `pw` yourself.

## Give your user access to the dongle

On Linux, a user needs permission to open the dongle's USB device. The package's rule grants it to the user logged in at a local seat. That does not cover a session over SSH or a machine without a screen, and a source build installs no rule at all.

For these cases, [`pw udev generate`](cli/udev.md) prints a rule that grants access to the members of a group. Write it to the system and reload udev:

```console
$ pw udev generate --group plugdev | sudo tee /etc/udev/rules.d/60-portwright.rules
$ sudo udevadm control --reload-rules
$ sudo udevadm trigger
```

Your user must be a member of the group. Create the group if your system does not have it, add your user to it, then log out and in again:

```console
$ sudo groupadd --force plugdev
$ sudo usermod -aG plugdev $USER
```

The command `pw udev status` tells you whether the rules are installed and whether your user can open the dongle.

To remove the rule, delete the file and reload udev:

```console
$ sudo rm /etc/udev/rules.d/60-portwright.rules
$ sudo udevadm control --reload-rules
$ sudo udevadm trigger
```

The option `--access` picks the policy. The default `uaccess` grants the logged-in local user. `group` grants the members of a group, which works over SSH, and `all` grants every local user. The rules `pw udev` writes also cover the microcontroller's built-in bootloader (USB ID 0483:df11), which [`pw fw update`](cli/fw.md) reboots into. The rule inside the package covers the dongle only (USB ID c0de:cafe).

## Install the Python package

The Python package `portwright` is not on PyPI yet. Build the wheel in a checkout of the repository with `just py-build`, which writes it to `target/dist`, or add the checkout to a uv project:

```console
$ uv add --editable path/to/portwright/portwright-py
```

The [Python API](python_api.md) lists what the package offers.

## License

The firmware, the Rust libraries, the Python module, and the command-line tool are licensed under either of the [Apache License, Version 2.0](https://github.com/vhrdtech/portwright/blob/main/LICENSE-APACHE) or the [MIT license](https://github.com/vhrdtech/portwright/blob/main/LICENSE-MIT), at your option. The hardware is licensed separately, under CERN-OHL-S-2.0.
