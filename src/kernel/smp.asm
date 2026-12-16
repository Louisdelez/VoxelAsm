; smp.asm — plusieurs cœurs en mode système : liste ACPI des cœurs, APIC local, démarrage INIT-SIPI-SIPI.
;
;   eax = acpi_read_cores()   (avant ExitBootServices) cœurs actifs de la table MADT ; 0 : pas de tables
;   smp_prepare()             (avant ExitBootServices) page de démarrage sous 1 Mio, piles des cœurs
;   eax = smp_start()         démarre les autres cœurs un par un ; rend le nombre de cœurs en marche
;   apic_nmi_others()         envoie une NMI à tous les autres cœurs (écran d'erreur)
;
; Un cœur réveillé par SIPI commence en mode réel 16 bits à l'adresse de la page de démarrage (tramp_*,
; copiée sous 1 Mio et complétée avec son adresse) : il passe en mode protégé, active PAE, nos tables de
; pages et le mode long, puis saute à ap_entry avec sa pile et son numéro. ap_entry charge nos tables
; (cpu_load) et attend les travaux de parallel_run (mêmes variables que mp.asm).
; Les cœurs démarrent un par un : le suivant seulement quand le précédent est arrivé (sinon on s'arrête là).
; On n'en démarre pas plus que le firmware n'en donnait (un contexte de travail a été réservé pour chacun).
; L'APIC local est piloté en mode xAPIC (mémoire) ou x2APIC (registres MSR), selon ce qu'a choisi le firmware.

%define MAX_APIC_IDS    64
%define AP_STACK        65536
%define APIC_BASE_MSR   0x1B
%define APIC_X2_ENABLE  0x400
%define X2APIC_ID_MSR   0x802
%define X2APIC_ICR_MSR  0x830
%define ICR_INIT        0x4500          ; INIT, niveau « assert »
%define ICR_SIPI        0x4600          ; Start-up IPI (vecteur = page >> 12)
%define ICR_NMI_OTHERS  0xC4400         ; NMI à tous sauf soi
%define AP_ARRIVAL_US   200000

%ifdef PART_CODE

acpi_read_cores:
        push    rbx
        push    rsi
        push    rdi
        mov     dword [core_apic_count], 0
        ; RSDP : table de configuration du firmware (ACPI 2.0, sinon 1.0)
        lea     rdx, [acpi20_guid]
        call    config_table
        test    rax, rax
        jnz     .rsdp
        lea     rdx, [acpi10_guid]
        call    config_table
        test    rax, rax
        jz      .done
.rsdp:
        mov     rsi, rax
        mov     edi, 4                          ; RSDT : adresses de 4 octets
        mov     ebx, [rsi + 16]
        cmp     byte [rsi + 15], 2
        jb      .root
        mov     rax, [rsi + 24]                 ; XSDT : 8 octets
        test    rax, rax
        jz      .root
        mov     rbx, rax
        mov     edi, 8
.root:
        test    rbx, rbx
        jz      .done
        mov     ecx, [rbx + 4]                  ; longueur
        lea     r8, [rbx + 36]
        lea     r9, [rbx + rcx]
.table:
        cmp     r8, r9
        jae     .done
        mov     eax, [r8]
        cmp     edi, 8
        jne     .address
        mov     rax, [r8]
.address:
        add     r8, rdi
        test    rax, rax
        jz      .table
        cmp     dword [rax], 'APIC'
        jne     .table
        ; MADT : entrées après 44 octets
        mov     ecx, [rax + 4]
        lea     r9, [rax + rcx]
        lea     r8, [rax + 44]
.entry:
        lea     rax, [r8 + 2]
        cmp     rax, r9
        ja      .done
        movzx   ecx, byte [r8 + 1]              ; longueur
        cmp     ecx, 2
        jb      .done
        cmp     byte [r8], 0                    ; APIC local
        jne     .x2
        test    byte [r8 + 4], 1                ; actif
        jz      .next
        movzx   ecx, byte [r8 + 3]
        call    core_apic_add
        jmp     .next
.x2:
        cmp     byte [r8], 9                    ; x2APIC local
        jne     .next
        test    byte [r8 + 8], 1
        jz      .next
        mov     ecx, [r8 + 4]
        call    core_apic_add
.next:
        movzx   ecx, byte [r8 + 1]
        add     r8, rcx
        cmp     r8, r9
        jb      .entry
.done:
        mov     eax, [core_apic_count]
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rax = config_table(rdx = GUID) : table de configuration du firmware ayant ce GUID, 0 sinon (feuille).
config_table:
        mov     rax, [system_table]
        mov     rcx, [rax + ST_NUMBER_OF_TABLES]
        mov     r10, [rax + ST_CONFIGURATION_TABLE]
        mov     r11, [rdx]
.entry:
        test    rcx, rcx
        jz      .none
        cmp     [r10], r11
        jne     .next
        mov     rax, [rdx + 8]
        cmp     [r10 + 8], rax
        jne     .next
        mov     rax, [r10 + CT_TABLE]
        ret
.next:
        add     r10, CT_SIZE
        dec     rcx
        jmp     .entry
.none:
        xor     eax, eax
        ret

; core_apic_add(ecx = identifiant APIC) : ajouté à la liste s'il n'y est pas (feuille, garde r8, r9).
core_apic_add:
        lea     r10, [core_apic_ids]
        xor     eax, eax
.seen:
        cmp     eax, [core_apic_count]
        jae     .add
        cmp     [r10 + rax*4], ecx
        je      .return
        inc     eax
        jmp     .seen
.add:
        cmp     eax, MAX_APIC_IDS
        jae     .return
        mov     [r10 + rax*4], ecx
        inc     dword [core_apic_count]
.return:
        ret

smp_prepare:
        push    rdi
        push    rsi
        sub     rsp, 40
        mov     byte [smp_ready], 0
        mov     ecx, 1
        mov     edx, 0x9FFFF                    ; page de démarrage sous 640 Kio
        call    alloc_below
        test    rax, rax
        jz      .return
        mov     [tramp_page], rax
        mov     ecx, MAX_CORES * AP_STACK
        call    platform_alloc
        test    rax, rax
        jz      .return
        mov     [ap_stacks], rax
        ; copie du programme de démarrage, puis ses adresses
        mov     rdi, [tramp_page]
        lea     rsi, [tramp_start]
        mov     ecx, tramp_end - tramp_start
        rep     movsb
        mov     rdi, [tramp_page]
        lea     eax, [rdi + (tramp_gdt - tramp_start)]
        mov     [rdi + (tramp_gdtr - tramp_start) + 2], eax
        lea     eax, [rdi + (tramp_protected - tramp_start)]
        mov     [rdi + (tramp_protected_ptr - tramp_start)], eax
        lea     eax, [rdi + (tramp_long - tramp_start)]
        mov     [rdi + (tramp_long_ptr - tramp_start)], eax
        mov     rax, [kernel_cr3]
        mov     [rdi + (tramp_cr3 - tramp_start)], eax
        lea     rax, [ap_entry]
        mov     [rdi + (tramp_entry - tramp_start)], rax
        mov     byte [smp_ready], 1
.return:
        add     rsp, 40
        pop     rsi
        pop     rdi
        ret

smp_start:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 32
        mov     r12d, 1                         ; cœurs en marche
        cmp     byte [smp_ready], 0
        je      .done
        call    apic_id_self
        mov     r13d, eax
        xor     esi, esi
.next:
        cmp     esi, [core_apic_count]
        jae     .done
        cmp     r12d, [firmware_cores]
        jae     .done
        cmp     r12d, MAX_CORES
        jae     .done
        lea     rax, [core_apic_ids]
        mov     ebx, [rax + rsi*4]
        inc     esi
        cmp     ebx, r13d
        je      .next                           ; (le cœur principal)
        ; numéro et pile du cœur
        mov     rdi, [tramp_page]
        mov     [rdi + (tramp_index - tramp_start)], r12d
        lea     eax, [r12 + 1]
        imul    rax, rax, AP_STACK
        add     rax, [ap_stacks]
        mov     [rdi + (tramp_stack - tramp_start)], rax
        mov     byte [ap_arrived], 0
        ; INIT, 10 ms, SIPI, 200 µs, SIPI (ignoré s'il a démarré au premier)
        mov     ecx, ebx
        mov     edx, ICR_INIT
        call    apic_send
        mov     ecx, 10000
        call    platform_wait_us
        mov     ecx, ebx
        mov     edx, [tramp_page]
        shr     edx, 12
        or      edx, ICR_SIPI
        call    apic_send
        mov     ecx, 200
        call    platform_wait_us
        mov     ecx, ebx
        mov     edx, [tramp_page]
        shr     edx, 12
        or      edx, ICR_SIPI
        call    apic_send
        call    time_now_us
        mov     rdi, rax
.wait:
        cmp     byte [ap_arrived], 0
        jne     .arrived
        pause
        call    time_now_us
        sub     rax, rdi
        cmp     rax, AP_ARRIVAL_US
        jb      .wait
        jmp     .done                           ; pas arrivé : on n'en démarre pas d'autre
.arrived:
        inc     r12d
        jmp     .next
.done:
        mov     eax, r12d
        add     rsp, 32
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; ap_entry(ecx = numéro du cœur) : arrivée d'un cœur en mode 64 bits, sur sa pile (alignée sur 16).
ap_entry:
        mov     ebx, ecx
        sub     rsp, 32
        fninit
        call    cpu_load
        mov     byte [ap_arrived], 1
        mov     esi, [job_seq]                  ; dernier travail vu
.idle:
        pause
        mov     eax, [job_seq]
        cmp     eax, esi
        je      .idle
        mov     esi, eax
        cmp     ebx, [core_count]
        jae     .idle
        mov     rcx, [job_arg]
        mov     edx, ebx
        call    [job_proc]
        lock inc dword [job_done]
        jmp     .idle

; rax = adresse de l'APIC local (mode xAPIC) ; CF = 1 en mode x2APIC (feuille : rax, rcx, rdx)
apic_base:
        mov     ecx, APIC_BASE_MSR
        rdmsr
        bt      eax, 10
        jc      .return
        and     eax, 0xFFFFF000
        shl     rdx, 32
        or      rax, rdx
        clc
.return:
        ret

apic_id_self:
        call    apic_base
        jc      .x2
        mov     eax, [rax + 0x20]
        shr     eax, 24
        ret
.x2:
        mov     ecx, X2APIC_ID_MSR
        rdmsr
        ret

; apic_send(ecx = identifiant APIC, edx = mot bas de l'ICR) : envoie une interruption entre cœurs.
apic_send:
        mov     r8d, ecx
        mov     r9d, edx
        call    apic_base
        jc      .x2
        shl     r8d, 24
        mov     [rax + 0x310], r8d
        mov     [rax + 0x300], r9d
        mov     ecx, 1000000
.delivered:
        test    dword [rax + 0x300], 0x1000
        jz      .return
        pause
        dec     ecx
        jnz     .delivered
.return:
        ret
.x2:
        mov     ecx, X2APIC_ICR_MSR
        mov     eax, r9d
        mov     edx, r8d
        wrmsr
        ret

apic_nmi_others:
        cmp     byte [system_mode], 0
        je      .return
        call    apic_base
        jc      .x2
        mov     dword [rax + 0x310], 0
        mov     dword [rax + 0x300], ICR_NMI_OTHERS
.return:
        ret
.x2:
        mov     ecx, X2APIC_ICR_MSR
        mov     eax, ICR_NMI_OTHERS
        xor     edx, edx
        wrmsr
        ret

%endif

%ifdef PART_DATA
        align   8
tramp_page:             dq 0
ap_stacks:              dq 0
core_apic_ids:          times MAX_APIC_IDS dd 0
core_apic_count:        dd 0
acpi20_guid:            GUID ACPI20_GUID_VALUE
acpi10_guid:            GUID ACPI10_GUID_VALUE
ap_arrived:             db 0
smp_ready:              db 0

; Programme de démarrage des cœurs, copié dans tramp_page (sous 1 Mio) puis complété (adresses).
        align   16
tramp_start:
        bits    16
        cli
        cld
        mov     ax, cs
        mov     ds, ax
        xor     ebx, ebx
        mov     bx, ax
        shl     ebx, 4                          ; ebx = adresse de la page
        o32 lgdt [tramp_gdtr - tramp_start]
        mov     eax, cr0
        or      eax, 1
        mov     cr0, eax
        o32 jmp far [tramp_protected_ptr - tramp_start]
        bits    32
tramp_protected:
        mov     ax, 0x10
        mov     ds, ax
        mov     es, ax
        mov     ss, ax
        mov     eax, 0x620                      ; PAE, OSFXSR, OSXMMEXCPT (SSE)
        mov     cr4, eax
        mov     eax, [ebx + (tramp_cr3 - tramp_start)]
        mov     cr3, eax
        mov     ecx, 0xC0000080                 ; EFER : mode long
        rdmsr
        or      eax, 0x100
        wrmsr
        mov     eax, cr0
        and     eax, 0x9FFFFFF3                 ; caches actifs (CD, NW à 0), FPU (EM, TS à 0)
        or      eax, 0x80000023                 ; pagination, NE, MP, mode protégé
        mov     cr0, eax
        jmp     far [ebx + (tramp_long_ptr - tramp_start)]
        bits    64
tramp_long:
        mov     ebx, ebx
        mov     rsp, [rbx + (tramp_stack - tramp_start)]
        mov     ecx, [rbx + (tramp_index - tramp_start)]
        mov     rax, [rbx + (tramp_entry - tramp_start)]
        jmp     rax
        align   8
tramp_gdt:              dq 0, 0x00CF9A000000FFFF, 0x00CF92000000FFFF, 0x00AF9A000000FFFF
tramp_gdtr:             dw 31
                        dd 0
        align   4
tramp_protected_ptr:    dd 0
                        dw 0x08
        align   4
tramp_long_ptr:         dd 0
                        dw 0x18
tramp_cr3:              dd 0
tramp_index:            dd 0
        align   8
tramp_stack:            dq 0
tramp_entry:            dq 0
tramp_end:                                      ; (bien moins qu'une page)
%endif
