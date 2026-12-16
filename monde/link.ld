/* Plan de l'image du moteur du monde : dans le dernier Gio de l'espace d'adressage (services::MONDE_VIRTUEL),
   trois segments alignés sur des pages (code, lecture seule, données) que le noyau projette avec ces droits. */
ENTRY(demarrer)

PHDRS
{
    code     PT_LOAD FLAGS(5);
    lecture  PT_LOAD FLAGS(4);
    donnees  PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0xFFFFFFFFC0000000;
    .text : ALIGN(4096) { *(.text .text.*) } :code
    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) } :lecture
    . = ALIGN(4096);
    .data : { *(.data .data.*) } :donnees
    .bss : { *(.bss .bss.*) *(COMMON) } :donnees

    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) *(.init_array*) *(.fini_array*) }
}
