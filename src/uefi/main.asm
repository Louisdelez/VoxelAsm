; main.asm — point d'entrée UEFI : efi_main(ImageHandle, SystemTable).
;
; Désactive le chien de garde, trouve l'écran (GOP), prépare horloge et vue interne, puis fait
; tourner la boucle du jeu (~60 images par seconde) jusqu'à ce que le jeu demande à quitter ;
; rend alors la main au firmware.

%define FRAME_US        16666                   ; durée visée d'une image
%define MAX_DT_US       100000                  ; pas de temps maximal transmis au jeu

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

        call    timer_init
        call    video_init
        test    eax, eax
        jz      .no_memory
        ; « Rendu : 640 x 360, agrandi x N »
        lea     rcx, [msg_render]
        call    console_print
        mov     ecx, [video_scale]
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print
        lea     rcx, [msg_press_esc]
        call    console_print

        mov     ecx, 1000000                    ; 1 s pour lire le texte
        mov     rax, [boot_services]
        call    [rax + BS_STALL]

        call    game_init
        call    time_now_us
        mov     r13, rax                        ; début de l'image précédente
        mov     r14, rax                        ; début de la mesure des images/s
        xor     r15d, r15d                      ; images depuis r14

.frame:
        call    time_now_us
        mov     rbx, rax                        ; début de cette image
        mov     rcx, rax
        sub     rcx, r13
        cmp     rcx, MAX_DT_US
        jbe     .dt_ok
        mov     ecx, MAX_DT_US                  ; après une pause, pas de saut géant
.dt_ok:
        mov     [frame + FR_DT_US], ecx
        mov     [frame + FR_TIME_US], rbx
        mov     r13, rbx

        inc     r15d                            ; images/s = images × 1 s / durée, chaque seconde
        mov     r12, rbx
        sub     r12, r14
        cmp     r12, 1000000
        jb      .input
        mov     eax, r15d
        imul    rax, rax, 1000000
        xor     edx, edx
        div     r12
        mov     [frame + FR_FPS], eax
        xor     r15d, r15d
        mov     r14, rbx

.input:
        lea     rcx, [input]
        call    input_poll
        lea     rcx, [input]
        lea     rdx, [frame]
        call    game_update
        test    eax, eax
        jz      .quit
        lea     rcx, [view]
        lea     rdx, [frame]
        call    game_draw
        call    video_present

        ; Attend la fin de l'image (~60 par seconde).
        call    time_now_us
        sub     rax, rbx
        cmp     rax, FRAME_US
        jae     .frame
        mov     ecx, FRAME_US
        sub     rcx, rax
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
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
        jmp     .fail
.no_memory:
        lea     rcx, [msg_no_memory]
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
        align   8
screen:                 times SURF_SIZE db 0    ; surface = framebuffer de l'écran
frame:                  times FR_SIZE db 0
input:                  times IN_SIZE db 0

gop_guid:               GUID GOP_GUID_VALUE

msg_hello:              WSTR `VoxelAsm demarre sans systeme d'exploitation.\r\n`
msg_screen:             WSTR `Ecran : `
msg_times:              WSTR ` x `
msg_newline:            WSTR `\r\n`
msg_render:             WSTR `Rendu : 640 x 360, agrandi x `
msg_press_esc:          WSTR `Echap pour quitter.\r\n`
msg_bye:                WSTR `VoxelAsm : au revoir.\r\n`
msg_no_gop:             WSTR `Erreur : aucun ecran graphique (GOP) trouve.\r\n`
msg_bad_format:         WSTR `Erreur : format de pixels non gere.\r\n`
msg_no_memory:          WSTR `Erreur : memoire ou ecran insuffisant.\r\n`

%endif
