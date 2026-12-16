/* Plan de l'image du noyau : tout dans les 2 derniers Gio de l'espace d'adressage (demarrage::NOYAU_VIRTUEL),
   trois segments alignés sur des pages : code, données en lecture seule, données. */
ENTRY(_start)

PHDRS
{
    code     PT_LOAD FLAGS(5);   /* lecture, exécution */
    lecture  PT_LOAD FLAGS(4);   /* lecture */
    donnees  PT_LOAD FLAGS(6);   /* lecture, écriture */
}

SECTIONS
{
    . = 0xFFFFFFFF80000000;

    .text : ALIGN(4096) { *(.text .text.*) } :code

    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) } :lecture

    . = ALIGN(4096);
    .data : { *(.data .data.*) } :donnees
    .bss : { *(.bss .bss.*) *(COMMON) } :donnees

    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
