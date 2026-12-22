/* The boot page: page 0 of the flash, all 2 KiB of it, and 1 KiB of stack at the start of the RAM. The firmware's
   stack is there too (flip-link), so nothing the firmware keeps across a reset is touched. No .data and no .bss. */
MEMORY
{
  PAGE  : ORIGIN = 0x08000000, LENGTH = 2K
  STACK : ORIGIN = 0x20000000, LENGTH = 1K
}

__stack_top = ORIGIN(STACK) + LENGTH(STACK);
ENTRY(reset)

SECTIONS
{
  .boot_page :
  {
    KEEP(*(.vectors))
    *(.text .text.*)
    *(.rodata .rodata.*)
    . = ALIGN(8);
    __code_end = .;
    . = ORIGIN(PAGE) + LENGTH(PAGE) - 8;
    KEEP(*(.page_info))
  } > PAGE =0xFFFFFFFF

  .refused : { *(.data .data.* .bss .bss.* COMMON) }
  /DISCARD/ : { *(.ARM.exidx .ARM.exidx.* .ARM.extab.*) }
}

ASSERT(SIZEOF(.refused) == 0, "the boot page has no static RAM");
ASSERT(SIZEOF(.boot_page) == LENGTH(PAGE), "the boot page is not exactly one page");
