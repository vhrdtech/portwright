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

Each release tag `vX.Y.Z` carries the firmware next to the CLI (PKG-14, CLI-61), in both variants (PKG-22): `standard` and
`lab`. For each, three files with VARIANT in their names, six in all:

| File | Made by | Holds |
| --- | --- | --- |
| `portwright-fw-VARIANT-X.Y.Z.elf` | `just fw-release` | The image |
| `portwright-fw-VARIANT-X.Y.Z.elf.sha256` | `just fw-release` | Its SHA-256 in `sha256sum` format |
| `portwright-fw-VARIANT-X.Y.Z.elf.minisig` | `just fw-sign` | Its signature, and in the signed trusted comment its file name, variant, version, board and revision |

The firmware reports the workspace version, so the dongle, the CLI and the release tag share one version. The ELF also
holds it as a record behind the image header (`portwright_boot::image`). `xtask` and `pw` refuse a release image that
says another version than its tag, or none. A second record holds the variant, and one that is not the variant of the
file name is refused the same way. A release has both variants or is not published: `just fw-check` fails when any of
the six files is missing.

The goal: a compromised GitHub account or release cannot ship firmware that `pw fw update` accepts. So the secret key is
never on GitHub and never in the repository, and signing is a step on the maintainer's own computer. `pw` holds the
public keys it accepts, `RELEASE_KEYS` in `portwright_core::signature`.

### Who can do what

| Who, or what | Can | Stopped by |
| --- | --- | --- |
| Network attacker, captive portal | Answer in GitHub's place | TLS (rustls, webpki roots, HTTPS only, redirects included), then the signature |
| A `portwright.toml` or a variable in a cloned project | Try to choose the firmware's source | The repository is a constant of `portwright_core::release`, not a setting |
| GitHub account, or a token of it | Replace a release's files, publish releases, move tags | The signature: no key on GitHub makes one |
| CI, a changed workflow or action | Build and attach another image | The same. CI's image is a build check and is never signed |
| A mirror or cache in front of GitHub | Serve other files | The same |
| Old signed release under a new tag | Bring back a fixed bug | The signed version must be the tag's version |
| Old signed release offered as the latest | The same | `pw fw update` leaves a dongle on a newer version alone; only `--force` goes back. `pw` warns when the release is older than itself |
| Old build signed by mistake as the new version | The same | The version inside the image is compared when it is signed and when it is downloaded |
| Renamed file | Pass one image off as another | Files are taken by the exact name of the tag's version, and the name is signed |
| Lab image offered as standard, or the reverse | Take the network or CAN away without a word | The variant is in the signed name and statement, and the image itself says it |
| Signature moved to another file | The same | The signature covers the image's bytes |
| Image for another board or revision | Switch the wrong lines | Board and revision are signed; `pw fw update` refuses a release when the dongle reports another revision, or none, also with `--force` |
| Broken or cut download | Leave half an image | The SHA-256, compared first for a clear message |

What stays possible:

- Whoever controls the repository can publish a changed `pw` with another key. Signatures protect the `pw` that is
  already installed.
- A release can be withheld, or an older signed one, still newer than the dongle's firmware, offered as the latest. `pw`
  and the firmware are released together, so `pw` warns on stderr when the latest release is older than itself. It does
  not refuse, and it cannot tell when `pw` is as old as the release.
- `pw fw first-flash` has no running version to compare, so it takes any signed release that is offered as the latest,
  with the same warning.
- The revision is what the running firmware says, and today's firmware says a constant. A board that runs a firmware for
  another revision passes the check. The ROM bootloader tells no revision, so `pw fw first-flash` cannot check it.
- The maintainer's computer is trusted: a build script or a program on it could change the image before it is signed.
- A stolen key works until people install a `pw` without it.
- A local ELF is written without a signature check, and `pw` says so on stderr. Its segments and header are checked.

A `pw` whose key list is empty refuses every downloaded firmware and says that it cannot check signatures.

### Why minisign

| | minisign | Plain ed25519 | Sigstore |
| --- | --- | --- | --- |
| Signed statement next to the image | The trusted comment | Own format | Certificate and log entry |
| Key file with a password | Yes | Own format | No key |
| In `pw` | `minisign-verify`: no dependencies, only verifies | A curve library and own parsing | A large dependency tree |
| Trusts a GitHub login | No | No | Yes, with keyless signing |

`pw` links only `minisign-verify`. The signer in `xtask` uses `minisign`, by the same author. Files and keys are those
of the stock `minisign` tool, so anyone can check a release without `pw`:

```sh
minisign -V -H -m portwright-fw-standard-X.Y.Z.elf -x portwright-fw-standard-X.Y.Z.elf.minisig -P PUBLIC_KEY
```

It prints the trusted comment, which must name the same file and version.

Only Ed25519 keys are accepted: every version of `minisign` can check their signatures. minisign 2 makes an SLH-DSA key
unless told otherwise, and versions before 2.0 cannot check its signatures. `pw` and `xtask` refuse such a key, and a
signature without prehashing (`minisign -S -l`), with a text that names the reason.

### Making a key

On the maintainer's own computer, once:

1. Run `minisign -G -E -p release.pub -s release.key` in a directory outside of the repository. `-E` makes an Ed25519
   key. minisign 0.12 and older do not have `-E` and make one without it. Choose a strong password. The second line of
   `release.pub` must start with `RW`; one that starts with `U0` is an SLH-DSA key.
2. Attach `release.key` to an entry of a KeePassXC database, then delete the file. `xtask/src/release_flow.rs` names
   the entry and the attachment.
3. Put `release.pub` into `deploy/release-keys/` under the key's name, and add it to `RELEASE_KEYS`.
4. Make the next key the same way, and add it too.

The first `pw` release with the keys is the first one that accepts a downloaded firmware.

### Signing a release

1. The pushed tag `vX.Y.Z` makes `.github/workflows/release.yml` build the firmware as a check and create a draft
   release. A draft is not the latest release, so `pw` does not see it yet.
2. On the maintainer's computer, compare the tag's commit with the one that was reviewed: the tag comes from GitHub.
3. Set `PORTWRIGHT_RELEASE_KDBX` to the path of the KeePassXC database and run `just release-sign X.Y.Z` in a terminal.
   It makes a checkout of the tag in `target/release-sign/X.Y.Z` and runs the `xtask` of the tag there. Before the
   build it checks the checkout, the database's path, `keepassxc-cli` and `gh`. It refuses a changed checkout, another
   tag, an image that says another version, and a key that is not in `RELEASE_KEYS`.
4. A yellow frame marks each point where you must act. The first one asks for the password of the database, and shows
   the version, and for each variant the file, the SHA-256 and the statement that is signed. The second one asks for the key's password.
   Each typed character shows as `*`. A wrong password is asked again, three times at most. Opening the key takes a
   second or two and 1 GiB of memory, on purpose.
5. The third frame asks whether to publish. Before the answer, write each image to a board with its `pw fw update`
   command, printed above the frame, and check that it works.
6. After `y` or `yes` it uploads the files to the draft, downloads them again, makes the checks `pw` makes, and
   publishes the draft only when they pass. Then it removes the checkout. After any other answer the signed files stay
   where they are, and it prints the `just fw-publish` command that goes on from here.

### Signing step by step

The steps also run on their own in a checkout of the tag: `just fw-sign vX.Y.Z`, `just fw-publish vX.Y.Z`, which asks
the same question, and `just fw-check vX.Y.Z`. Signing and publishing refuse to run without a terminal.

The passwords and the key are never in a file, an argument, an environment variable or a message. The password of the
database goes to `keepassxc-cli` through a pipe, and the key comes back the same way. The parts that talk to a person
are crates of [vhrd_cli](https://github.com/vhrdtech/vhrd_cli): `vc_prompt`, `vc_steps` and `vc_release_key`.

The maintainer's own build is signed, not CI's: a signature of a file downloaded from GitHub would vouch for whatever
GitHub served.

### Changing the key

1. The next key is already in `RELEASE_KEYS` of the released `pw`s. Sign the next release with it.
2. In the same release, remove the old key and add a new next one.

A `pw` older than the next key refuses the new releases, so its user updates `pw` first. When a key is lost, change to
the next one. When a key is stolen, do the same at once, and publish a security notice that asks everyone to update
`pw`: an installed `pw` accepts the stolen key until then.

## References

- CLI asset generation: [clap_complete](https://docs.rs/clap_complete/latest/clap_complete/), [clap_mangen](https://docs.rs/clap_mangen/latest/clap_mangen/).
- Linux packaging: [RPM documentation](https://rpm.org/docs/), [Debian Policy](https://www.debian.org/doc/debian-policy/), [nFPM](https://nfpm.goreleaser.com/), [udev rules](https://www.freedesktop.org/software/systemd/man/latest/udev.html).
- macOS: [Homebrew Formula Cookbook](https://docs.brew.sh/Formula-Cookbook) and [bottles](https://docs.brew.sh/Bottles).
- Windows: [Chocolatey package creation](https://docs.chocolatey.org/en-us/create/create-packages/).
