#!/usr/bin/env bash
# The firmware's linker: flip-link, then the image header (portwright_stamp, FW-104). rustc reads the kind of linker
# from the file name: a name of `link` would mean the MSVC one.
set -euo pipefail
flip-link "$@"
while [ "$1" != -o ]; do shift; done
elf=$(realpath "$2")
# a host tool of the workspace: not this build's toolchain, flags or target, and not its target directory, whose lock the
# build holds until this script ends
unset CARGO_TARGET_DIR RUSTUP_TOOLCHAIN CARGO_ENCODED_RUSTFLAGS RUSTFLAGS CARGO_MAKEFLAGS MAKEFLAGS
cd "$(dirname "$0")/../../.."
cargo run --quiet --locked -p portwright_stamp -- image "$elf"
