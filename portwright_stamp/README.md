# portwright_stamp

Build tool of the Portwright firmware (FW-104), not shipped:

- `portwright_stamp image ELF` writes the image header (length, CRC, layout) into a linked firmware ELF. The firmware's
  link step runs it, so `cargo build` and `cargo run` give stamped images.
- `portwright_stamp page ELF OUT [--check]` writes the boot page of its ELF to `OUT`, or compares. `just boot-page` runs
  it.
