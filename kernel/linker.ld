ENTRY(_start)
SECTIONS
{
  /* El arranque se copia solo hasta aca desde donde lo deje el bootloader. */
  . = 0x90000000;
  .text : { KEEP(*(.text.boot)) *(.text .text.*) }
  .rodata : ALIGN(4) { *(.rodata .rodata.*) }
  .data : ALIGN(4) { *(.data .data.*) . = ALIGN(4); }
  _data_end = .;
  .bss (NOLOAD) : ALIGN(4) { *(.bss .bss.*) *(COMMON) . = ALIGN(4); }
  _bss_end = .;
  _image_size = _data_end - _start;
  . = ALIGN(16);
  . += 0x40000;
  _stack_top = .;
  /* Pila aparte para errores y tabla de memoria virtual (16 KB alineada). */
  . += 0x2000;
  _exc_stack_top = .;
  . = ALIGN(0x4000);
  _ttb = .;
  . += 0x4000;
  ASSERT(. <= 0x90400000, "el kernel no entra en sus 4 MB")
  /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) *(.comment) *(.note*) *(.eh_frame*) }
}
