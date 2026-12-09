---
icon: lucide/package
---

# Packaging and distribution plan

This document outlines how we intend to ship Portwright. It is not an installation guide.

!!! info "Status: Draft"

    Package formats and distribution details are subject to change.

## Goals and scope

Ship the `portwright` CLI with its supporting files, reliable upgrades and a
clean uninstall, in this order:

1. **Linux:** `.rpm` and `.deb`
2. **macOS:** a Homebrew formula
3. **Windows:** a Chocolatey package

Start with x86-64 binaries for each OS and publish standalone binaries with
each release as a fallback for users without a package. DMG, MSI and other Linux formats can follow if needed.

!!! info

    A standalone binary will not set up shell completions, udev access or other system integration automatically.

!!! tip

    In the long run, using a tool like [nFPM](https://nfpm.goreleaser.com/) would make sense to provide a broader range of Linux packages.

## What packages contain

| Asset | Intended treatment |
| --- | --- |
| CLI | `portwright`, with `pw` installed as a symlink or Windows shim to the same binary. |
| Completions and man pages | Generated from the released CLI and installed in the appropriate locations for each package manager. |
| Linux udev rules | A package-owned rule in the distro's vendor rules directory; we will also ship a separate *inactive* group-rule example for headless/SSH hosts. |
| Config | A documented `portwright.toml.example` only. Never install an active system config or overwrite a user's config. |

## Firmware releases and trust

Each release tag `vX.Y.Z` carries the firmware next to the CLI (PKG-14): `portwright-fw-X.Y.Z.elf` and
`portwright-fw-X.Y.Z.elf.sha256` in `sha256sum` format, built by `.github/workflows/release.yml` through
`just fw-release`. The firmware reports the workspace version, so the dongle, the CLI and the release tag share
one version.

`pw fw update` without a file writes the latest release (CLI-60). What it trusts:

| Check | Catches | Does not catch |
| --- | --- | --- |
| TLS to GitHub (rustls, webpki roots, HTTPS only, redirects included) | A network attacker, a captive portal, plain HTTP | A compromised GitHub account or release |
| Repository `vhrdtech/portwright` pinned in `portwright_core::release`, not a setting | A `portwright.toml` or variable that points the download elsewhere; assets linked from another repository | The same |
| SHA-256 from the release's checksum file, compared before anything is written | A corrupt, truncated or mixed-up download | A forged release: its checksum file is forged too |
| Every segment inside the 512 KiB flash, also for a local file | An image built for another part or address | A valid image with harmful code |

The firmware is therefore trusted as much as the CLI, which comes from the same repository and releases. The
repository is code, not configuration, because the config search walks up from the working directory: a
`portwright.toml` in a cloned project must not be able to choose the firmware. Signed releases (CLI-61) close the
remaining gap: the workflow signs the image, and the CLI checks it against a key built into it before writing.

## References

- CLI asset generation: [clap_complete](https://docs.rs/clap_complete/latest/clap_complete/), [clap_mangen](https://docs.rs/clap_mangen/latest/clap_mangen/).
- Linux packaging: [RPM documentation](https://rpm.org/docs/), [Debian Policy](https://www.debian.org/doc/debian-policy/), [nFPM](https://nfpm.goreleaser.com/), [udev rules](https://www.freedesktop.org/software/systemd/man/latest/udev.html).
- macOS: [Homebrew Formula Cookbook](https://docs.brew.sh/Formula-Cookbook) and [bottles](https://docs.brew.sh/Bottles).
- Windows: [Chocolatey package creation](https://docs.chocolatey.org/en-us/create/create-packages/).
