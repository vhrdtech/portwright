# portwright_boot

What the boot page, the firmware, the image stamp and `pw` of a Portwright agree on, `no_std` and without dependencies:

- the flash layout and the header in front of a firmware image (`image`),
- the boot word, which survives a reset (`word`),
- what happens at a start: the firmware, the STM32 ROM bootloader or one reset (`decide`),
- with the feature `page`, the built boot page (`boot_page.bin`).

The boot page is the program in the first 2 KiB of the flash, `fw/boot_page`. `just boot-page` builds it and writes
`boot_page.bin`; `just boot-page --check` tells whether the file is what the source builds.
