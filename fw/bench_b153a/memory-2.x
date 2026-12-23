/* Image 2: behind the boot page, as the release.
   build.rs writes it as memory.x into OUT_DIR. The regions are those of ../portwright/memory.x. */
MEMORY
{
  BOOT_PAGE : ORIGIN = 0x08000000, LENGTH = 2K
  HEADER : ORIGIN = 0x08000800, LENGTH = 256
  FLASH : ORIGIN = 0x08000900, LENGTH = 0x7D700
  /* the ww_settings store, where every release has it: an image never covers it */
  SETTINGS : ORIGIN = 0x0807E000, LENGTH = 8K
  RAM : ORIGIN = 0x20000000, LENGTH = 144K
  /* TAMP_BKP0R..3R for cnt; TAMP_BKP4R is the boot word */
  BKPSRAM : ORIGIN = 0x4000B100, LENGTH = 0x10
}

/* SETTINGS: offsets from the start of flash, as embassy's flash driver expects */
__settings_start = ORIGIN(SETTINGS) - ORIGIN(BOOT_PAGE);
__settings_end = ORIGIN(SETTINGS) + LENGTH(SETTINGS) - ORIGIN(BOOT_PAGE);

/* GNU build id (--build-id=sha1 in build.rs): the firmware's identity, a host finds the ELF by it. Kept in flash;
   ww_firmware_info::build_id() reads it through the two symbols. */
SECTIONS
{
  .note.gnu.build-id : ALIGN(4)
  {
    __build_id_start = .;
    KEEP(*(.note.gnu.build-id))
    __build_id_end = .;
  } > FLASH
} INSERT AFTER .rodata;
