; cpu.asm — tables du processeur du mode système : pages, GDT, TSS, IDT, et l'écran d'erreur.
;
;   eax = cpu_prepare()       (avant ExitBootServices) réserve et remplit les tables ; 1 = réussi
;   cpu_load(ecx = cœur)      charge GDT, TSS du cœur, IDT, PAT et tables de pages sur le cœur qui l'appelle
;   eax = map_uncached(rcx = adresse, rdx = taille)   registres d'un périphérique : pages sans cache ; 1 = réussi
;
; Pages : mémoire = adresse physique (comme sous le firmware), par pages de 1 Gio quand le processeur les a,
; de 2 Mio autour de l'écran : ses pages ont l'attribut PAT 1, réglé en « write-combining » (les écritures
; de l'image se regroupent : copie à l'écran bien plus rapide). Le reste est en write-back côté PAT ; les
; registres MTRR du firmware laissent la mémoire des périphériques non cachée.
; Exceptions : toutes (0 à 31) vont à l'écran d'erreur, qui affiche l'exception, le cœur et les registres
; (et les envoie sur le port série), arrête les autres cœurs (NMI) et redémarre avec Entrée ou Échap.
; Les fautes graves (NMI, double faute, machine check) ont leur propre pile (IST 1), au cas où la pile
; courante serait la cause.

%define KERNEL_CS       0x08
%define KERNEL_DS       0x10
%define TSS_SEL0        0x18            ; TSS du cœur n : TSS_SEL0 + 16 × n
%define TSS_SIZE        104
%define GDT_SIZE        (TSS_SEL0 + 16 * MAX_CORES)
%define IST_SIZE        16384
%define IDT_VECTORS     32
%define PT_PAGES        80              ; PML4, PDPT, 64 répertoires de pages de 2 Mio, 14 de réserve (map_uncached)
%define SMALL_GB_MAX    64              ; sans pages de 1 Gio : les 64 premiers Gio
%define PAT_MSR         0x277
%define PAT_LOW         0x00070106      ; PA0 WB, PA1 WC (au lieu de WT), PA2 UC-, PA3 UC
%define PAT_HIGH        0x00070406      ; PA4 WB, PA5 WT, PA6 UC-, PA7 UC (par défaut)
%define PAGE_LARGE      0x83            ; présente, écriture, grande page
%define PAGE_WC         0x08            ; PWT : entrée PAT 1
%define CRASH_BACK      0x202428
%define CRASH_TEXT      0xFFFFFF

%ifdef PART_CODE

cpu_prepare:
        push    rbx
        sub     rsp, 32
        mov     ecx, PT_PAGES
        mov     edx, 0xFFFFFFFF                 ; sous 4 Gio : les cœurs la chargent en mode 32 bits
        call    alloc_below
        test    rax, rax
        jz      .fail
        mov     [page_tables], rax
        mov     ecx, MAX_CORES * IST_SIZE
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [ist_stacks], rax
        call    paging_build
        call    descriptors_build
        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 32
        pop     rbx
        ret

paging_build:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        ; Largeur des adresses physiques, pages de 1 Gio
        mov     r15d, 36
        mov     eax, 0x80000000
        cpuid
        cmp     eax, 0x80000008
        jb      .width
        mov     eax, 0x80000008
        cpuid
        movzx   r15d, al
.width:
        xor     r14d, r14d
        mov     eax, 0x80000001
        cpuid
        bt      edx, 26
        setc    r14b
        ; Gio couverts : 2^(largeur − 30), au plus 512 (une PDPT) ; 64 sans pages de 1 Gio
        lea     ecx, [r15 - 30]
        cmp     ecx, 1
        jge     .low_ok
        mov     ecx, 1
.low_ok:
        cmp     ecx, 9
        jle     .high_ok
        mov     ecx, 9
.high_ok:
        mov     r13d, 1
        shl     r13d, cl
        test    r14b, r14b
        jnz     .count
        cmp     r13d, SMALL_GB_MAX
        jbe     .count
        mov     r13d, SMALL_GB_MAX
.count:
        ; L'écran : [r8, r9[ ; ses Gio : r10 … r11
        mov     r8, [screen + SURF_BASE]
        mov     eax, [screen + SURF_PITCH]
        imul    eax, [screen + SURF_HEIGHT]
        lea     r9, [r8 + rax*4]
        mov     r10, r8
        shr     r10, 30
        lea     r11, [r9 - 1]
        shr     r11, 30
        mov     rbx, [page_tables]              ; PML4
        lea     rsi, [rbx + 4096]               ; PDPT
        lea     rdi, [rbx + 8192]               ; répertoires suivants
        lea     rax, [rsi + 3]
        mov     [rbx], rax
        xor     r12d, r12d                      ; Gio
.gb:
        cmp     r12d, r13d
        jae     .done
        test    r14b, r14b
        jz      .small
        cmp     r12, r10
        jb      .large
        cmp     r12, r11
        ja      .large
.small:                                         ; 512 pages de 2 Mio
        lea     rax, [rdi + 3]
        mov     [rsi + r12*8], rax
        mov     rcx, r12
        shl     rcx, 30
        xor     edx, edx
.page:
        mov     rax, rcx
        or      rax, PAGE_LARGE
        cmp     rcx, r9
        jae     .store
        lea     r15, [rcx + 0x200000]
        cmp     r15, r8
        jbe     .store
        or      rax, PAGE_WC                    ; la page touche l'écran
.store:
        mov     [rdi + rdx*8], rax
        add     rcx, 0x200000
        inc     edx
        cmp     edx, 512
        jb      .page
        add     rdi, 4096
        jmp     .next
.large:
        mov     rax, r12
        shl     rax, 30
        or      rax, PAGE_LARGE
        mov     [rsi + r12*8], rax
.next:
        inc     r12d
        jmp     .gb
.done:
        mov     [pt_next], rdi
        mov     rax, [page_tables]
        mov     [kernel_cr3], rax
        add     rax, PT_PAGES * 4096
        mov     [pt_end], rax
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

descriptors_build:
        push    rbx
        push    rsi
        push    rdi
        lea     rdi, [gdt]
        mov     qword [rdi], 0
        mov     rax, 0x00AF9A000000FFFF         ; code 64 bits
        mov     [rdi + KERNEL_CS], rax
        mov     rax, 0x00CF92000000FFFF         ; données
        mov     [rdi + KERNEL_DS], rax
        xor     ecx, ecx
.tss:                                           ; une TSS par cœur, avec sa pile IST 1
        imul    esi, ecx, TSS_SIZE
        lea     rax, [tss_area]
        add     rsi, rax
        lea     eax, [rcx + 1]
        imul    rax, rax, IST_SIZE
        add     rax, [ist_stacks]
        mov     [rsi + 36], rax                 ; IST1
        mov     word [rsi + 102], TSS_SIZE      ; pas de carte des ports
        mov     rdx, rcx
        shl     rdx, 4
        lea     rdx, [rdi + rdx + TSS_SEL0]
        mov     rax, rsi                        ; descripteur de 16 octets
        and     eax, 0xFFFFFF
        shl     rax, 16
        or      rax, TSS_SIZE - 1
        mov     r8, 0x89                        ; TSS 64 bits disponible, présente
        shl     r8, 40
        or      rax, r8
        mov     r8, rsi
        shr     r8, 24
        and     r8, 0xFF
        shl     r8, 56
        or      rax, r8
        mov     [rdx], rax
        mov     rax, rsi
        shr     rax, 32
        mov     [rdx + 8], rax
        inc     ecx
        cmp     ecx, MAX_CORES
        jb      .tss
        mov     word [gdt_ptr], GDT_SIZE - 1
        mov     [gdt_ptr + 2], rdi
        ; IDT : une porte d'interruption par exception
        lea     rdi, [idt]
        lea     rsi, [exc_stub_offsets]
        xor     ecx, ecx
.gate:
        mov     eax, [rsi + rcx*4]
        lea     rdx, [exc_stubs]
        add     rdx, rax                        ; adresse du point d'entrée
        mov     rax, rdx
        and     eax, 0xFFFF
        mov     r8d, KERNEL_CS
        shl     r8, 16
        or      rax, r8
        xor     r8d, r8d                        ; pile IST 1 pour NMI, double faute, machine check
        cmp     ecx, 2
        je      .ist
        cmp     ecx, 8
        je      .ist
        cmp     ecx, 18
        jne     .no_ist
.ist:
        mov     r8d, 1
.no_ist:
        shl     r8, 32
        or      rax, r8
        mov     r8, 0x8E                        ; porte d'interruption 64 bits, présente
        shl     r8, 40
        or      rax, r8
        mov     r8, rdx
        shr     r8, 16
        and     r8, 0xFFFF
        shl     r8, 48
        or      rax, r8
        mov     rbx, rcx
        shl     rbx, 4
        mov     [rdi + rbx], rax
        shr     rdx, 32
        mov     [rdi + rbx + 8], rdx
        inc     ecx
        cmp     ecx, IDT_VECTORS
        jb      .gate
        mov     word [idt_ptr], IDT_VECTORS * 16 - 1
        mov     [idt_ptr + 2], rdi
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; Les pages de 2 Mio qui couvrent [adresse, adresse + taille[ passent en PAT 3 (sans cache) ; une page de 1 Gio
; est d'abord découpée en pages de 2 Mio, et une adresse au-delà de ce que couvrent les tables (au-delà de
; 512 Gio : le firmware y place parfois les registres des périphériques) reçoit les niveaux qui manquent
; (pages prises dans la réserve). Les autres cœurs n'ont jamais lu ces adresses : seul le cœur qui appelle
; recharge CR3.
map_uncached:
        push    rbx
        push    rsi
        push    rdi
        lea     rsi, [rcx + rdx - 1]
        shr     rsi, 21                         ; dernière page de 2 Mio
        mov     rbx, rcx
        shr     rbx, 21                         ; première
.page:
        cmp     rbx, rsi
        ja      .done
        mov     rax, rbx
        shr     rax, 18                         ; tranche de 512 Gio : entrée de la PML4
        cmp     rax, 512
        jae     .fail
        mov     rdi, [page_tables]
        lea     rdi, [rdi + rax*8]
        mov     rdx, [rdi]
        test    rdx, 1
        jnz     .pdpt
        mov     r8, [pt_next]                   ; PDPT vide (la réserve est à zéro)
        cmp     r8, [pt_end]
        jae     .fail
        add     qword [pt_next], 4096
        lea     rdx, [r8 + 3]
        mov     [rdi], rdx
.pdpt:
        and     rdx, -4096
        mov     rax, rbx
        shr     rax, 9                          ; Gio
        mov     ecx, eax
        and     ecx, 511
        lea     rdi, [rdx + rcx*8]              ; entrée de la PDPT
        mov     rdx, [rdi]
        test    rdx, 1
        jz      .directory                      ; (Gio non couvert)
        test    rdx, 0x80
        jz      .have
.directory:                                     ; répertoire de 512 pages de 2 Mio, même correspondance
        mov     r8, [pt_next]
        cmp     r8, [pt_end]
        jae     .fail
        add     qword [pt_next], 4096
        mov     r9, rax
        shl     r9, 30
        or      r9, PAGE_LARGE
        xor     ecx, ecx
.fill:
        mov     [r8 + rcx*8], r9
        add     r9, 0x200000
        inc     ecx
        cmp     ecx, 512
        jb      .fill
        lea     rdx, [r8 + 3]
        mov     [rdi], rdx
.have:
        and     rdx, -4096
        mov     ecx, ebx
        and     ecx, 511
        or      qword [rdx + rcx*8], 0x18       ; PCD | PWT : entrée PAT 3, sans cache
        inc     rbx
        jmp     .page
.done:
        mov     rax, cr3
        mov     cr3, rax
        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        pop     rdi
        pop     rsi
        pop     rbx
        ret

cpu_load:
        lgdt    [gdt_ptr]
        lea     rax, [.code]
        push    KERNEL_CS
        push    rax
        o64 retf                                ; recharge CS
.code:
        mov     eax, KERNEL_DS
        mov     ds, ax
        mov     es, ax
        mov     ss, ax
        xor     eax, eax
        mov     fs, ax
        mov     gs, ax
        shl     ecx, 4
        add     ecx, TSS_SEL0
        ltr     cx
        lidt    [idt_ptr]
        wbinvd                                  ; (changer la PAT : caches vidés avant et après)
        mov     ecx, PAT_MSR
        mov     eax, PAT_LOW
        mov     edx, PAT_HIGH
        wrmsr
        wbinvd
        mov     rax, [kernel_cr3]
        mov     cr3, rax
        ret

; Points d'entrée des exceptions : code d'erreur (0 si le processeur n'en donne pas), puis numéro.
exc_stubs:
%assign v 0
%rep IDT_VECTORS
exc_stub_ %+ v:
  %if v == 8 || v == 10 || v == 11 || v == 12 || v == 13 || v == 14 || v == 17 || v == 21 || v == 29 || v == 30
        push    v
  %else
        push    0
        push    v
  %endif
        jmp     exception_entry
  %assign v v + 1
%endrep

; Pile : r15 … rax (15 registres), numéro, code d'erreur, puis RIP, CS, RFLAGS, RSP, SS (le processeur).
%define FR_VECTOR       120
%define FR_ERROR        128
%define FR_RIP          136
%define FR_RFLAGS       152
%define FR_RSP          160
exception_entry:
        push    rax
        push    rbx
        push    rcx
        push    rdx
        push    rsi
        push    rdi
        push    rbp
        push    r8
        push    r9
        push    r10
        push    r11
        push    r12
        push    r13
        push    r14
        push    r15
        mov     rcx, rsp
        and     rsp, -16
        sub     rsp, 32
        cld
        call    crash_report                    ; ne revient pas

; crash_report(rcx = registres sauvés) : écran d'erreur, puis redémarrage sur Entrée ou Échap.
crash_report:
        lock bts dword [crash_lock], 0
        jc      .halt                           ; une autre exception est déjà affichée (ou NMI reçue)
        mov     rbx, rcx
        sub     rsp, 56
        call    apic_nmi_others                 ; les autres cœurs s'arrêtent
        ; Texte
        lea     rcx, [crash_text]
        lea     rdx, [str_crash_exception]
        call    str_append
        mov     rcx, rax
        mov     rdx, [rbx + FR_VECTOR]
        lea     r8, [exception_names]           ; nom : n-ième chaîne de la liste
.name:
        test    edx, edx
        jz      .named
.skip:
        cmp     byte [r8], 0
        lea     r8, [r8 + 1]
        jne     .skip
        dec     edx
        jmp     .name
.named:
        mov     rdx, r8
        call    str_append
        mov     rcx, rax
        lea     rdx, [str_crash_vector]
        call    str_append
        mov     rcx, rax
        mov     edx, [rbx + FR_VECTOR]
        call    str_append_u32
        mov     rcx, rax
        lea     rdx, [str_crash_core]
        call    str_append
        mov     rcx, rax
        str     edx                             ; TSS chargée : TSS_SEL0 + 16 × cœur
        sub     edx, TSS_SEL0
        shr     edx, 4
        call    str_append_u32
        mov     rcx, rax
        lea     rdx, [str_crash_error]
        call    str_append
        mov     rcx, rax
        mov     rdx, [rbx + FR_ERROR]
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_crash_cr2]
        call    str_append
        mov     rcx, rax
        mov     rdx, cr2
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_crash_rip]
        call    str_append
        mov     rcx, rax
        mov     rdx, [rbx + FR_RIP]
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_crash_rsp]
        call    str_append
        mov     rcx, rax
        mov     rdx, [rbx + FR_RSP]
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_crash_rflags]
        call    str_append
        mov     rcx, rax
        mov     rdx, [rbx + FR_RFLAGS]
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_newline]
        call    str_append
        xor     esi, esi                        ; registres, trois par ligne
.register:
        mov     [rsp + 48], rax
        lea     rdx, [crash_reg_names]          ; noms de 5 octets
        lea     rax, [rsi + rsi*4]
        add     rdx, rax
        mov     rcx, [rsp + 48]
        call    str_append
        mov     rcx, rax
        lea     rdx, [crash_reg_offsets]
        movzx   edx, byte [rdx + rsi]
        mov     rdx, [rbx + rdx]
        call    str_append_hex
        mov     rcx, rax
        lea     rdx, [str_crash_gap]
        imul    edi, esi, 0xAB                  ; (i mod 3 = 2 : fin de ligne) i × 171 >> 9 = i / 3
        shr     edi, 9
        imul    edi, edi, 3
        neg     edi
        add     edi, esi
        cmp     edi, 2
        jne     .gap
        lea     rdx, [str_newline]
.gap:
        call    str_append
        inc     esi
        cmp     esi, 15
        jb      .register
        mov     rcx, rax
        lea     rdx, [str_crash_restart]
        call    str_append
        ; Écran : fond, titre, texte
        lea     rcx, [screen]
        xor     edx, edx
        xor     r8d, r8d
        mov     r9d, [screen + SURF_WIDTH]
        mov     eax, [screen + SURF_HEIGHT]
        mov     [rsp + 32], eax
        mov     dword [rsp + 40], CRASH_BACK
        call    draw_rect
        mov     esi, 1                          ; taille du texte : 2 sur un grand écran
        cmp     dword [screen + SURF_WIDTH], 1200
        jb      .size
        mov     esi, 2
.size:
        lea     rcx, [screen]
        mov     edx, 24
        mov     r8d, 24
        lea     r9, [str_crash_title]
        mov     dword [rsp + 32], CRASH_TEXT
        lea     eax, [rsi + 1]
        mov     [rsp + 40], eax
        call    draw_text
        lea     rcx, [screen]
        mov     edx, 24
        imul    r8d, esi, 40
        add     r8d, 24
        lea     r9, [crash_text]
        mov     dword [rsp + 32], CRASH_TEXT
        mov     [rsp + 40], esi
        call    draw_text
        ; Port série
        lea     rcx, [str_crash_title]
        call    serial_print_ascii
        lea     rcx, [str_newline]
        call    serial_print_ascii
        lea     rcx, [crash_text]
        call    serial_print_ascii
        lea     rcx, [str_newline]
        call    serial_print_ascii
        ; Entrée ou Échap (clavier PS/2 ou USB) : redémarrer ; sinon au bout d'une minute
        call    time_now_us
        mov     rdi, rax
        lea     rcx, [crash_input]
        call    kb_begin
.key:
        pause
        cmp     byte [ps2_ok], 0
        je      .usb
        in      al, 0x64
        test    al, 1
        jz      .usb
        test    al, 0x20
        in      al, 0x60
        jnz     .usb                            ; (octet de la souris)
        cmp     al, 0x1C
        je      .restart
        cmp     al, 0x01
        je      .restart
.usb:
        call    usb_poll
        lea     rax, [kb_counts]
        cmp     byte [rax + KEY_ENTER], 0
        jne     .restart
        cmp     byte [rax + KEY_ESC], 0
        jne     .restart
        call    time_now_us
        sub     rax, rdi
        cmp     rax, 60000000
        jb      .key
.restart:
        mov     ecx, RESET_COLD
        call    system_reset
.halt:
        cli
        hlt
        jmp     .halt

; rax = str_append_hex(rcx = fin de chaîne, rdx = valeur) : « 0x » et 16 chiffres hexadécimaux.
str_append_hex:
        mov     word [rcx], '0x'
        add     rcx, 2
        mov     r8d, 16
.digit:
        rol     rdx, 4
        mov     eax, edx
        and     eax, 15
        add     eax, '0'
        cmp     eax, '9'
        jbe     .put
        add     eax, 'A' - '9' - 1
.put:
        mov     [rcx], al
        inc     rcx
        dec     r8d
        jnz     .digit
        mov     byte [rcx], 0
        mov     rax, rcx
        ret

%endif

%ifdef PART_DATA
        align   8
page_tables:            dq 0
pt_next:                dq 0                    ; répertoires de pages en réserve : prochain…
pt_end:                 dq 0                    ; … et fin
kernel_cr3:             dq 0
ist_stacks:             dq 0
        align   16
gdt:                    times GDT_SIZE db 0
        align   16
idt:                    times IDT_VECTORS * 16 db 0
        align   16
tss_area:               times MAX_CORES * TSS_SIZE db 0
        align   8
gdt_ptr:                dw 0
                        dq 0
        align   8
idt_ptr:                dw 0
                        dq 0
crash_lock:             dd 0
exc_stub_offsets:
%assign v 0
%rep IDT_VECTORS
                        dd exc_stub_ %+ v - exc_stubs
  %assign v v + 1
%endrep
crash_reg_names:        db "RAX ", 0, "RBX ", 0, "RCX ", 0, "RDX ", 0, "RSI ", 0, "RDI ", 0, "RBP ", 0
                        db "R8  ", 0, "R9  ", 0, "R10 ", 0, "R11 ", 0, "R12 ", 0, "R13 ", 0, "R14 ", 0
                        db "R15 ", 0
crash_reg_offsets:      db 112, 104, 96, 88, 80, 72, 64, 56, 48, 40, 32, 24, 16, 8, 0
exception_names:        db "division par zero", 0, "debogage", 0, "NMI", 0, "point d'arret", 0
                        db "debordement", 0, "hors limites", 0, "instruction invalide", 0, "pas de FPU", 0
                        db "double faute", 0, "-", 0, "TSS invalide", 0, "segment absent", 0
                        db "faute de pile", 0, "protection generale", 0, "defaut de page", 0, "-", 0
                        db "erreur x87", 0, "alignement", 0, "machine check", 0, "erreur SIMD", 0
                        db "virtualisation", 0, "protection du flot", 0
%rep IDT_VECTORS - 22
                        db "reservee", 0
%endrep
str_crash_title:        db "VoxelAsm s'est arrete", 0
str_crash_exception:    db "Exception : ", 0
str_crash_vector:       db " (vecteur ", 0
str_crash_core:         db "), coeur ", 0
str_crash_error:        db 10, "Code d'erreur ", 0
str_crash_cr2:          db "   CR2 ", 0
str_crash_rip:          db 10, "RIP ", 0
str_crash_rsp:          db "   RSP ", 0
str_crash_rflags:       db "   RFLAGS ", 0
str_crash_gap:          db "   ", 0
str_crash_restart:      db 10, "Entree ou Echap : redemarrer (sinon dans une minute)", 0
str_newline:            db 10, 0
crash_text:             times 1024 db 0
crash_input:            times IN_SIZE db 0
%endif
