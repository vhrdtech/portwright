/* Image 1: no boot page, the vector table at the start of flash, as 0.38.0.
   build.rs writes it as memory.x into OUT_DIR. The regions are those of ../portwright/memory.x. */
MEMORY
{
  FLASH : ORIGIN = 0x08000000, LENGTH = 0x7E000
  /* the ww_settings store, where every release has it: an image never covers it */
  SETTINGS : ORIGIN = 0x0807E000, LENGTH = 8K
  RAM : ORIGIN = 0x20000000, LENGTH = 144K
  /* TAMP_BKP0R..3R for cnt; TAMP_BKP4R is the boot word */
  BKPSRAM : ORIGIN = 0x4000B100, LENGTH = 0x10
}

/* SETTINGS: offsets from the start of flash, as embassy's flash driver expects */
__settings_start = ORIGIN(SETTINGS) - ORIGIN(FLASH);
__settings_end = ORIGIN(SETTINGS) + LENGTH(SETTINGS) - ORIGIN(FLASH);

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
