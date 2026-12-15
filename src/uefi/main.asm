; main.asm — point d'entrée UEFI : efi_main(ImageHandle, SystemTable).
;
; Phase 1 : désactive le chien de garde, écrit un message, trouve l'écran (GOP) et y dessine
; une animation jusqu'à l'appui sur Échap, puis rend la main au firmware.

%ifdef PART_CODE

; EFI_STATUS efi_main(EFI_HANDLE rcx, EFI_SYSTEM_TABLE *rdx)
efi_main:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 40                         ; 32 d'espace fantôme + 8 d'alignement

        mov     [image_handle], rcx
        mov     [system_table], rdx
        mov     rax, [rdx + ST_BOOT_SERVICES]
        mov     [boot_services], rax
        mov     rax, [rdx + ST_RUNTIME_SERVICES]
        mov     [runtime_services], rax
        mov     rax, [rdx + ST_CON_OUT]
        mov     [con_out], rax
        mov     rax, [rdx + ST_CON_IN]
        mov     [con_in], rax

        ; Le firmware redémarre la machine au bout de 5 minutes si on ne coupe pas le chien de garde.
        xor     ecx, ecx
        xor     edx, edx
        xor     r8d, r8d
        xor     r9d, r9d
        mov     rax, [boot_services]
        call    [rax + BS_SET_WATCHDOG_TIMER]

        call    console_clear
        lea     rcx, [msg_hello]
        call    console_print

        ; Écran : LocateProtocol(&GOP_GUID, NULL, &gop)
        lea     rcx, [gop_guid]
        xor     edx, edx
        lea     r8, [gop]
        mov     rax, [boot_services]
        call    [rax + BS_LOCATE_PROTOCOL]
        test    rax, rax
        jnz     .no_gop

        mov     rax, [gop]
        mov     rax, [rax + GOP_MODE]
        mov     rcx, [rax + GOPMODE_FB_BASE]
        mov     [screen + SURF_BASE], rcx
        mov     rdx, [rax + GOPMODE_INFO]
        mov     ecx, [rdx + GOPINFO_HRES]
        mov     [screen + SURF_WIDTH], ecx
        mov     ecx, [rdx + GOPINFO_VRES]
        mov     [screen + SURF_HEIGHT], ecx
        mov     ecx, [rdx + GOPINFO_PIXELS_PER_LINE]
        mov     [screen + SURF_PITCH], ecx
        mov     ecx, [rdx + GOPINFO_PIXEL_FORMAT]
        mov     [screen + SURF_FORMAT], ecx
        cmp     ecx, PIXEL_BGRX
        ja      .bad_format                     ; masque de bits ou Blt seul : pas encore géré

        ; « Écran : L x H »
        lea     rcx, [msg_screen]
        call    console_print
        mov     ecx, [screen + SURF_WIDTH]
        call    console_print_u32
        lea     rcx, [msg_times]
        call    console_print
        mov     ecx, [screen + SURF_HEIGHT]
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print
        lea     rcx, [msg_press_esc]
        call    console_print

        mov     ecx, 2000000                    ; 2 s pour lire le texte
        mov     rax, [boot_services]
        call    [rax + BS_STALL]

        xor     r12d, r12d                      ; temps de l'animation
.frame:
        lea     rcx, [screen]
        mov     edx, r12d
        call    demo_draw

        ; Touche ? ReadKeyStroke(ConIn, &key) — renvoie EFI_NOT_READY s'il n'y en a pas.
        mov     rcx, [con_in]
        lea     rdx, [key]
        call    [rcx + CONIN_READ_KEY_STROKE]
        test    rax, rax
        jnz     .no_key
        cmp     word [key], SCAN_ESC
        je      .quit
.no_key:
        mov     ecx, 16000                      ; ~60 images par seconde
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        add     r12d, 2
        jmp     .frame

.quit:
        call    console_clear
        lea     rcx, [msg_bye]
        call    console_print
        xor     eax, eax                        ; EFI_SUCCESS : retour au firmware
        jmp     .return

.no_gop:
        lea     rcx, [msg_no_gop]
        jmp     .fail
.bad_format:
        lea     rcx, [msg_bad_format]
.fail:
        call    console_print
        mov     ecx, 5000000
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        mov     rax, EFI_UNSUPPORTED

.return:
        add     rsp, 40
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        pop     rbp
        ret

%endif

%ifdef PART_DATA

        align   8
image_handle:           dq 0
system_table:           dq 0
boot_services:          dq 0
runtime_services:       dq 0
con_out:                dq 0
con_in:                 dq 0
gop:                    dq 0
key:                    dd 0                    ; EFI_INPUT_KEY
        align   8
screen:                 times SURF_SIZE db 0    ; surface = framebuffer de l'écran

gop_guid:               GUID GOP_GUID_VALUE

msg_hello:              WSTR `VoxelAsm demarre sans systeme d'exploitation.\r\n`
msg_screen:             WSTR `Ecran : `
msg_times:              WSTR ` x `
msg_newline:            WSTR `\r\n`
msg_press_esc:          WSTR `Echap pour quitter.\r\n`
msg_bye:                WSTR `VoxelAsm : au revoir.\r\n`
msg_no_gop:             WSTR `Erreur : aucun ecran graphique (GOP) trouve.\r\n`
msg_bad_format:         WSTR `Erreur : format de pixels non gere.\r\n`

%endif
