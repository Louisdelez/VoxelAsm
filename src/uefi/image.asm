; image.asm — construit BOOTX64.EFI : en-têtes PE32+ écrits à la main, puis le code et les données.
;
; Disposition dans le fichier = disposition en mémoire (décalage fichier == RVA) :
;   0x0000  en-têtes DOS + PE + table des sections
;   0x1000  .text   code (lecture + exécution)
;   ....    .data   données (lecture + écriture), alignées sur 4 Kio
;   ....    .reloc  table de relocation vide (le code est indépendant de la position)
;
; NASM en sortie brute ne sait pas calculer des adresses entre sections ; tout est donc dans une
; seule section NASM, et chaque module est inclus deux fois : une fois avec PART_CODE (son code),
; une fois avec PART_DATA (ses données).

        bits 64
        default rel

%include "inc/efi.inc"
%include "inc/game.inc"

%define PAGE            0x1000
%define ALIGN_PAGE(x)   (((x) + PAGE - 1) & ~(PAGE - 1))

%define SCN_CODE        0x00000020
%define SCN_IDATA       0x00000040
%define SCN_DISCARD     0x02000000
%define SCN_EXEC        0x20000000
%define SCN_READ        0x40000000
%define SCN_WRITE       0x80000000

image_start:

; --- En-tête DOS (seuls « MZ » et e_lfanew comptent) ----------------------------------------
        db      'MZ'
        times   0x3C - ($ - image_start) db 0
        dd      pe_signature - image_start          ; e_lfanew

; --- Signature et en-tête COFF --------------------------------------------------------------
pe_signature:
        db      'PE', 0, 0
        dw      0x8664                              ; Machine : x86-64
        dw      3                                   ; NumberOfSections
        dd      0                                   ; TimeDateStamp
        dd      0, 0                                ; table des symboles : aucune
        dw      optional_end - optional_start       ; SizeOfOptionalHeader
        dw      0x0222                              ; exécutable | adresses > 2 Gio | sans debug

; --- En-tête optionnel PE32+ ----------------------------------------------------------------
optional_start:
        dw      0x020B                              ; PE32+
        db      0, 0                                ; version de l'éditeur de liens
        dd      text_vsize                          ; SizeOfCode
        dd      data_vsize + reloc_vsize            ; SizeOfInitializedData
        dd      0                                   ; SizeOfUninitializedData
        dd      efi_main - image_start              ; AddressOfEntryPoint
        dd      text_start - image_start            ; BaseOfCode
        dq      0x400000                            ; ImageBase (préférence, non obligatoire)
        dd      PAGE                                ; SectionAlignment
        dd      0x200                               ; FileAlignment
        dw      0, 0, 0, 0, 0, 0                    ; versions OS / image / sous-système
        dd      0                                   ; Win32VersionValue
        dd      image_end - image_start             ; SizeOfImage
        dd      headers_end - image_start           ; SizeOfHeaders
        dd      0                                   ; CheckSum
        dw      10                                  ; Subsystem : EFI_APPLICATION
        dw      0                                   ; DllCharacteristics
        dq      0x10000, 0x10000, 0, 0              ; pile et tas (ignorés par l'UEFI)
        dd      0                                   ; LoaderFlags
        dd      16                                  ; NumberOfRvaAndSizes
        dq      0, 0, 0, 0, 0                       ; export, import, ressources, exceptions, sécurité
        dd      reloc_start - image_start, reloc_size ; [5] relocations
        times   10 dq 0                             ; répertoires 6 à 15
optional_end:

; --- Table des sections (40 octets chacune) -------------------------------------------------
        db      '.text', 0, 0, 0
        dd      text_vsize, text_start - image_start
        dd      text_vsize, text_start - image_start
        dd      0, 0
        dw      0, 0
        dd      SCN_CODE | SCN_EXEC | SCN_READ

        db      '.data', 0, 0, 0
        dd      data_vsize, data_start - image_start
        dd      data_vsize, data_start - image_start
        dd      0, 0
        dw      0, 0
        dd      SCN_IDATA | SCN_READ | SCN_WRITE

        db      '.reloc', 0, 0
        dd      reloc_vsize, reloc_start - image_start
        dd      reloc_vsize, reloc_start - image_start
        dd      0, 0
        dw      0, 0
        dd      SCN_IDATA | SCN_DISCARD | SCN_READ

        align   0x200, db 0
headers_end:

; --- Code -----------------------------------------------------------------------------------
        align   PAGE, db 0
text_start:
%define PART_CODE
%include "uefi/main.asm"
%include "uefi/console.asm"
%include "game/demo.asm"
%undef PART_CODE
text_end:
text_vsize equ ALIGN_PAGE(text_end - text_start)

; --- Données --------------------------------------------------------------------------------
        align   PAGE, db 0
data_start:
%define PART_DATA
%include "uefi/main.asm"
%include "uefi/console.asm"
%include "game/demo.asm"
%undef PART_DATA
data_end:
data_vsize equ ALIGN_PAGE(data_end - data_start)

; --- Relocations : un bloc sans effet (aucune adresse absolue dans l'image) ------------------
        align   PAGE, db 0
reloc_start:
        dd      0                                   ; PageRVA
        dd      12                                  ; SizeOfBlock (8 + 2 entrées)
        dw      0, 0                                ; IMAGE_REL_BASED_ABSOLUTE : rien à corriger
reloc_end:
reloc_size equ (reloc_end - reloc_start)
reloc_vsize equ ALIGN_PAGE(reloc_size)

        align   PAGE, db 0
image_end:
