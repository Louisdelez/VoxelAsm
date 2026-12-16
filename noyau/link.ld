/* Plan de l'image du noyau : tout dans les 2 derniers Gio de l'espace d'adressage (demarrage::NOYAU_VIRTUEL),
   trois segments alignés sur des pages : code, données en lecture seule, données. Les symboles __* bornent ces
   parties pour que le noyau leur donne les bons droits (memoire.rs). */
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
    __debut_noyau = .;

    .text : ALIGN(4096) { *(.text .text.*) } :code

    . = ALIGN(4096);
    __fin_code = .;
    .rodata : { *(.rodata .rodata.*) } :lecture

    . = ALIGN(4096);
    __fin_lecture = .;
    .data : { *(.data .data.*) } :donnees
    .got : { *(.got .got.*) } :donnees
    .bss : { *(.bss .bss.*) *(COMMON) } :donnees
    __fin_noyau = .;

    /DISCARD/ : { *(.eh_frame*) *(.note*) *(.comment*) }
}
