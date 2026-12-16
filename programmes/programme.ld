/* Plan d'un programme : placé à partir de 4 Mio (appels::DEBUT_PROGRAMME), code, données en lecture seule et
   données dans trois segments alignés sur des pages (le noyau leur donne les droits demandés). */
ENTRY(_start)

PHDRS
{
    code     PT_LOAD FLAGS(5);
    lecture  PT_LOAD FLAGS(4);
    donnees  PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0x400000;
    .text : ALIGN(4096) { *(.text.demarrage) *(.text .text.*) } :code
    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) } :lecture
    . = ALIGN(4096);
    .data : { *(.data .data.*) *(.got .got.*) } :donnees
    .bss : { *(.bss .bss.*) *(COMMON) } :donnees
    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
