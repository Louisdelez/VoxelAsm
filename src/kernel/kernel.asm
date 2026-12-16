; kernel.asm — mode système : VoxelAsm quitte les services de démarrage du firmware et pilote la machine.
;
;   eax = system_takeover()   prend la machine ; 1 = mode système, 0 = refusé (on reste en mode firmware,
;                             la raison est affichée)
;   system_reset(ecx = RESET_COLD ou RESET_SHUTDOWN)   ne revient pas
;   system_firmware()         redémarre vers les réglages du firmware (s'il le permet ; sinon redémarre)
;   platform_wait_us(ecx)     attente : Stall du firmware, ou compteur du processeur en mode système
;   rax = alloc_below(ecx = pages, rdx = adresse maximale)   pages du firmware sous une adresse, mises à zéro
;   system_mode (u8)          1 après ExitBootServices
;
; system_takeover vérifie d'abord ce qu'il faut (contrôleur PS/2, liste des cœurs dans les tables ACPI),
; prépare dans la mémoire du firmware tout ce qui servira ensuite (tables de pages, GDT, IDT, TSS, page de
; démarrage des cœurs sous 1 Mio, piles), arrête les cœurs du firmware, puis appelle ExitBootServices.
; Ensuite : nos tables du processeur, la console série, les autres cœurs, le clavier PS/2.
; Toute la mémoire du jeu est réservée avant (game_init) : en mode système, plus rien n'est alloué.
; Les services d'exécution UEFI (ResetSystem, GetVariable, SetVariable) restent utilisables : on ne change
; pas les adresses (pas de SetVirtualAddressMap) et nos tables de pages gardent mémoire = adresse physique.

%define MEMMAP_PAGES    16
%define EBS_TRIES       4
%define OS_INDICATIONS_BOOT_TO_FW_UI 1
%define VAR_NV_BS_RT    7

%ifdef PART_CODE

system_takeover:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 56
        ; 1. De quoi jouer : un contrôleur PS/2 ou un contrôleur USB xHCI (et sa mémoire)
        call    ps2_detect
        call    usb_prepare                     ; (contrôleurs USB et de disques, réserve de mémoire DMA)
        call    disks_prepare                   ; (tampons des disques, marque du volume de démarrage)
        lea     rcx, [msg_sys_no_keyboard]
        cmp     byte [ps2_ok], 0
        jne     .keyboard
        cmp     dword [xhci_count], 0
        je      .refuse
.keyboard:
        ; 2. Les cœurs, dans les tables ACPI
        call    acpi_read_cores
        lea     rcx, [msg_sys_no_acpi]
        test    eax, eax
        jz      .refuse
        ; 3. Mémoire : tables du processeur, page de démarrage des cœurs, carte de la mémoire
        call    cpu_prepare
        lea     rcx, [msg_no_memory]
        test    eax, eax
        jz      .refuse
        call    smp_prepare                     ; (sans page sous 1 Mio : un seul cœur)
        mov     ecx, MEMMAP_PAGES * 4096
        call    platform_alloc
        lea     rcx, [msg_no_memory]
        test    rax, rax
        jz      .refuse
        mov     [memmap_buffer], rax
        ; 4. Les cœurs du firmware s'arrêtent (ils exécutent notre boucle sous son contrôle)
        mov     eax, [core_count]
        mov     [firmware_cores], eax           ; (un contexte par cœur a été réservé pour eux)
        call    mp_stop
        lea     rcx, [msg_sys_leaving]
        call    console_print
        ; 5. ExitBootServices, avec la clé de la carte de la mémoire lue juste avant
        mov     ebx, EBS_TRIES
.ebs:
        mov     qword [memmap_size], MEMMAP_PAGES * 4096
        lea     rcx, [memmap_size]
        mov     rdx, [memmap_buffer]
        lea     r8, [memmap_key]
        lea     r9, [memmap_desc_size]
        lea     rax, [memmap_desc_version]
        mov     [rsp + 32], rax
        mov     rax, [boot_services]
        call    [rax + BS_GET_MEMORY_MAP]
        test    rax, rax
        jnz     .ebs_failed
        mov     rcx, [image_handle]
        mov     rdx, [memmap_key]
        mov     rax, [boot_services]
        call    [rax + BS_EXIT_BOOT_SERVICES]
        test    rax, rax
        jz      .left
.ebs_failed:                                    ; (la carte a changé entre-temps : on la relit)
        dec     ebx
        jnz     .ebs
        call    mp_init                         ; on reste en mode firmware, avec ses cœurs
        lea     rcx, [msg_sys_ebs_failed]
        jmp     .refuse

.left:  ; --- La machine est à nous ---
        cli
        mov     byte [system_mode], 1
        xor     ecx, ecx
        call    cpu_load                        ; GDT, TSS, IDT, PAT, tables de pages (cœur 0)
        call    serial_init                     ; la console passe par le port série
        lea     rcx, [msg_sys_on]
        call    console_print
        call    apic_base                       ; registres de l'APIC local : sans cache
        jc      .x2apic
        mov     rcx, rax
        mov     edx, 4096
        call    map_uncached
.x2apic:
        call    smp_start                       ; eax = cœurs en marche, cœur principal compris
        mov     [core_count], eax
        mov     ebx, eax
        lea     rcx, [msg_sys_cores]
        call    console_print
        mov     ecx, ebx
        call    console_print_u32
        lea     rcx, [msg_sys_cores_end]
        call    console_print
        call    kb_init
        call    ps2_init
        cmp     byte [ps2_ok], 0
        je      .usb
        lea     rcx, [msg_sys_ps2]
        call    console_print
        lea     rcx, [msg_sys_ps2_mouse]
        cmp     byte [ps2_mouse], 0
        jne     .ps2_mouse
        lea     rcx, [msg_sys_ps2_end]
.ps2_mouse:
        call    console_print
.usb:
        call    usb_init
        call    disks_init                      ; SATA, NVMe ; volume de démarrage (clés USB : usb_init)
%ifdef TEST_PANNE
        ud2                                     ; essai de l'écran d'erreur (make qemu-test-systeme)
%endif
        mov     eax, 1
        jmp     .return
.refuse:
        call    console_print
        xor     eax, eax
.return:
        add     rsp, 56
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

system_reset:
        sub     rsp, 56
        mov     [rsp + 40], ecx
        xor     edx, edx                        ; EFI_SUCCESS, sans données
        xor     r8d, r8d
        xor     r9d, r9d
        mov     rax, [runtime_services]
        call    [rax + RS_RESET_SYSTEM]
        ; Firmware défaillant : redémarrage par le registre de reset du chipset (pas pour éteindre)
        cmp     dword [rsp + 40], RESET_SHUTDOWN
        je      .halt
        mov     dx, 0xCF9
        mov     al, 0x06
        out     dx, al
.halt:
        cli
        hlt
        jmp     .halt

system_firmware:
        sub     rsp, 56
        ; OsIndicationsSupported : le firmware sait-il démarrer sur ses réglages ?
        mov     qword [rsp + 48], 8
        lea     rcx, [var_os_supported]
        lea     rdx, [global_variable_guid]
        xor     r8d, r8d
        lea     r9, [rsp + 48]
        lea     rax, [os_indications]
        mov     [rsp + 32], rax
        mov     rax, [runtime_services]
        call    [rax + RS_GET_VARIABLE]
        test    rax, rax
        jnz     .reboot
        test    byte [os_indications], OS_INDICATIONS_BOOT_TO_FW_UI
        jz      .reboot
        mov     qword [os_indications], OS_INDICATIONS_BOOT_TO_FW_UI
        lea     rcx, [var_os_indications]
        lea     rdx, [global_variable_guid]
        mov     r8d, VAR_NV_BS_RT
        mov     r9d, 8
        lea     rax, [os_indications]
        mov     [rsp + 32], rax
        mov     rax, [runtime_services]
        call    [rax + RS_SET_VARIABLE]
.reboot:
        mov     ecx, RESET_COLD
        call    system_reset

platform_wait_us:
        cmp     byte [system_mode], 0
        jne     .spin
        sub     rsp, 40
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        add     rsp, 40
        ret
.spin:
        mov     r8d, ecx
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        mov     r9, rax
        mov     eax, r8d
        mul     qword [tsc_per_us]
        mov     r8, rax                         ; tics à attendre
.wait:
        pause
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        sub     rax, r9
        cmp     rax, r8
        jb      .wait
        ret

alloc_below:
        push    rdi
        push    rbx
        sub     rsp, 40
        mov     [rsp + 32], rdx                 ; adresse maximale, puis adresse obtenue
        mov     ebx, ecx
        mov     r8d, ecx
        mov     ecx, ALLOCATE_MAX_ADDRESS
        mov     edx, EFI_LOADER_DATA
        lea     r9, [rsp + 32]
        mov     rax, [boot_services]
        call    [rax + BS_ALLOCATE_PAGES]
        test    rax, rax
        jnz     .fail
        mov     rdi, [rsp + 32]
        mov     ecx, ebx
        shl     ecx, 9                          ; pages × 4096 / 8
        xor     eax, eax
        rep     stosq
        mov     rax, [rsp + 32]
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rbx
        pop     rdi
        ret

%endif

%ifdef PART_DATA
        align   8
memmap_buffer:          dq 0
memmap_size:            dq 0
memmap_key:             dq 0
memmap_desc_size:       dq 0
memmap_desc_version:    dd 0
firmware_cores:         dd 1
os_indications:         dq 0
global_variable_guid:   GUID GLOBAL_VARIABLE_GUID_VALUE
system_mode:            db 0
        align   2
var_os_supported:       WSTR `OsIndicationsSupported`
var_os_indications:     WSTR `OsIndications`
msg_sys_leaving:        WSTR `Mode systeme : le jeu quitte les services du firmware.\r\n`
msg_sys_on:             WSTR `Mode systeme : machine prise (GDT, IDT, pages).\r\n`
msg_sys_cores:          WSTR `Mode systeme : `
msg_sys_cores_end:      WSTR ` coeur(s) en marche.\r\n`
msg_sys_ps2:            WSTR `PS/2 : clavier`
msg_sys_ps2_mouse:      WSTR ` et souris.\r\n`
msg_sys_ps2_end:        WSTR `.\r\n`
msg_sys_no_keyboard:    WSTR `Mode systeme refuse (ni PS/2 ni USB xHCI) : mode firmware.\r\n`
msg_sys_no_acpi:        WSTR `Mode systeme refuse (tables ACPI introuvables) : mode firmware.\r\n`
msg_sys_ebs_failed:     WSTR `Mode systeme refuse (le firmware garde la main) : mode firmware.\r\n`
%endif
