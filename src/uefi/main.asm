; main.asm — point d'entrée UEFI : efi_main(ImageHandle, SystemTable).
;
; Désactive le chien de garde, prépare écran, horloge, clavier/souris et fichiers, reprend la partie
; sauvegardée, puis fait tourner la boucle du jeu (~60 images par seconde). Quand le jeu le demande,
; sauvegarde la partie puis éteint, redémarre, ou rend la main au firmware.

%define FRAME_US        16666                   ; durée visée d'une image
%define MAX_DT_US       100000                  ; pas de temps maximal transmis au jeu

; Résultats de video_init
%define VIDEO_OK        0
%define VIDEO_NO_GOP    1
%define VIDEO_NO_MODE   2
%define VIDEO_NO_MEMORY 3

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

        ; --- Écran ---
        call    video_init
        lea     rcx, [msg_no_gop]
        cmp     eax, VIDEO_NO_GOP
        je      .fail
        lea     rcx, [msg_no_mode]
        cmp     eax, VIDEO_NO_MODE
        je      .fail
        lea     rcx, [msg_no_memory]
        cmp     eax, VIDEO_NO_MEMORY
        je      .fail
        lea     rcx, [msg_screen]               ; « Ecran : L x H »
        call    console_print
        mov     ecx, [screen + SURF_WIDTH]
        call    console_print_u32
        lea     rcx, [msg_times]
        call    console_print
        mov     ecx, [screen + SURF_HEIGHT]
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print
        lea     rcx, [msg_render]               ; « Rendu : 640 x 360, agrandi x N »
        call    console_print
        mov     ecx, [video_scale]
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print

        ; --- Horloge, souris, fichiers ---
        call    timer_init
        call    mp_init                         ; « Processeur : N coeurs utilises »
        mov     ebx, eax
        lea     rcx, [msg_cores]
        call    console_print
        mov     ecx, ebx
        call    console_print_u32
        lea     rcx, [msg_cores_end]
        call    console_print
        call    input_init
        mov     ebx, eax
        lea     rcx, [msg_mouse]                ; « Souris : N peripherique(s) de pointage »
        call    console_print
        mov     ecx, ebx
        call    console_print_u32
        lea     rcx, [msg_mouse_end]
        call    console_print
        call    fs_init
        lea     rcx, [msg_fs_no]
        test    eax, eax
        jz      .fs_msg
        lea     rcx, [msg_fs_yes]
.fs_msg:
        call    console_print
        ; Mode système demandé ? (fichier \VOXELASM\SYSTEME sur le volume de démarrage, phases 13 à 15)
        lea     rcx, [path_system]
        lea     rdx, [save_buffer]
        mov     r8d, SAVE_MAX
        call    file_load
        test    rax, rax
        sets    al
        xor     al, 1
        mov     [system_wanted], al

        ; --- Partie : nouvelle, ou reprise depuis la sauvegarde ---
        call    game_init
        lea     rcx, [msg_no_memory]
        test    eax, eax
        jz      .fail
        lea     rcx, [path_save]
        lea     rdx, [save_buffer]
        mov     r8d, SAVE_MAX
        call    file_load
        test    rax, rax
        jle     .new_game
        lea     rcx, [save_buffer]
        mov     edx, eax
        call    game_load
        test    eax, eax
        jz      .new_game
        lea     rcx, [msg_resumed]
        call    console_print
.new_game:
        ; Blocs changés (gardés par game_start seulement s'ils sont de ce monde)
        call    edits_memory
        lea     rcx, [path_blocks]
        mov     r8d, edx
        mov     rdx, rax
        call    file_load
        mov     rcx, rax
        call    edits_loaded
        ; --- Monde : généré depuis sa graine (celle de la sauvegarde, ou une nouvelle) ---
        lea     rcx, [msg_generating]
        call    console_print
        call    time_now_us
        mov     rbx, rax
        call    game_start
        mov     esi, eax                        ; graine
        lea     rcx, [msg_seed]                 ; « Monde : graine N, genere en M ms »
        call    console_print
        mov     ecx, esi
        call    console_print_u32
        lea     rcx, [msg_generated]
        call    console_print
        call    time_now_us
        sub     rax, rbx
        xor     edx, edx
        mov     ecx, 1000
        div     rcx
        mov     ecx, eax
        call    console_print_u32
        lea     rcx, [msg_ms]
        call    console_print
        lea     rcx, [msg_edits]                ; « Blocs changes : N »
        call    console_print
        call    edits_count
        mov     ecx, eax
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print
        lea     rcx, [msg_press_esc]
        call    console_print

        mov     ecx, 1000000                    ; 1 s pour lire le texte
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        cmp     byte [system_wanted], 0
        je      .loop_start
        call    system_takeover                 ; le jeu prend la machine (ou reste en mode firmware)
.loop_start:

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
        cmp     eax, GAME_SAVE
        jne     .no_save
        call    save_all                        ; sauvegarde automatique
        mov     ecx, eax
        call    game_saved
        mov     eax, GAME_CONTINUE
.no_save:
        cmp     eax, GAME_CONTINUE
        jne     .leave
        call    time_now_us
        mov     [draw_start], rax
        lea     rcx, [view]
        lea     rdx, [frame]
        call    game_draw
        call    video_present

        ; Attend la fin de l'image (~60 par seconde).
        call    time_now_us
        mov     rcx, rax
        sub     rcx, [draw_start]
        mov     [frame + FR_WORK_US], ecx       ; (affiché à l'image suivante)
        sub     rax, rbx
        cmp     rax, FRAME_US
        jae     .frame
        mov     ecx, FRAME_US
        sub     rcx, rax
        call    platform_wait_us
        jmp     .frame

        ; --- Fin : sauvegarde, puis action demandée par le jeu (eax) ---
.leave:
        mov     r12d, eax
        call    console_clear
        call    save_all
        lea     rcx, [msg_save_failed]
        test    eax, eax
        jz      .save_msg
        lea     rcx, [msg_saved]
.save_msg:
        call    console_print
        lea     rcx, [msg_edits_saved]          ; « Blocs changes sauvegardes : N »
        call    console_print
        call    edits_count
        mov     ecx, eax
        call    console_print_u32
        lea     rcx, [msg_newline]
        call    console_print

        cmp     r12d, GAME_SHUTDOWN
        jne     .not_shutdown
        lea     rcx, [msg_shutdown]
        call    console_print
        mov     ecx, RESET_SHUTDOWN
        jmp     .reset
.not_shutdown:
        cmp     r12d, GAME_REBOOT
        jne     .exit
        lea     rcx, [msg_reboot]
        call    console_print
        mov     ecx, RESET_COLD
.reset:
        call    system_reset                    ; ne revient pas
.exit:
        cmp     byte [system_mode], 0
        je      .to_firmware
        lea     rcx, [msg_firmware_setup]       ; mode système : plus de firmware où revenir…
        call    console_print
        call    system_firmware                 ; … on redémarre sur ses réglages
.to_firmware:
        call    mp_stop                         ; les autres cœurs exécutent le code de cette image : à arrêter
        lea     rcx, [msg_bye]
        call    console_print
        xor     eax, eax                        ; EFI_SUCCESS : retour au firmware
        jmp     .return

.fail:                                          ; rcx = message d'erreur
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

; eax = save_all() : écrit la partie (PARTIE.DAT) et les blocs changés (BLOCS.DAT) ; 1 = tout est écrit.
save_all:
        push    rbx
        sub     rsp, 32
        lea     rcx, [save_buffer]
        call    game_save
        lea     rcx, [path_save]
        lea     rdx, [save_buffer]
        mov     r8d, eax
        call    file_save
        mov     ebx, eax
        call    edits_prepare
        lea     rcx, [path_blocks]
        mov     r8d, edx
        mov     rdx, rax
        call    file_save
        and     eax, ebx
        add     rsp, 32
        pop     rbx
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
screen:                 times SURF_SIZE db 0    ; surface = framebuffer de l'écran
frame:                  times FR_SIZE db 0
draw_start:             dq 0
input:                  times IN_SIZE db 0
        align   8
save_buffer:            times SAVE_MAX db 0

path_save:              WSTR `\\VOXELASM\\PARTIE.DAT`
path_blocks:            WSTR `\\VOXELASM\\BLOCS.DAT`
path_system:            WSTR `\\VOXELASM\\SYSTEME`
msg_firmware_setup:     WSTR `Redemarrage vers les reglages du firmware.\r\n`
system_wanted:          db 0
msg_hello:              WSTR `VoxelAsm demarre sans systeme d'exploitation.\r\n`
msg_screen:             WSTR `Ecran : `
msg_times:              WSTR ` x `
msg_newline:            WSTR `\r\n`
msg_render:             WSTR `Rendu : 640 x 360, agrandi x `
msg_cores:              WSTR `Processeur : `
msg_cores_end:          WSTR ` coeur(s) utilise(s)\r\n`
msg_mouse:              WSTR `Souris : `
msg_mouse_end:          WSTR ` peripherique(s) de pointage\r\n`
msg_fs_yes:             WSTR `Sauvegarde : sur le volume de demarrage\r\n`
msg_fs_no:              WSTR `Sauvegarde : indisponible\r\n`
msg_resumed:            WSTR `Partie reprise.\r\n`
msg_generating:         WSTR `Generation du monde...\r\n`
msg_seed:               WSTR `Monde : graine `
msg_generated:          WSTR `, genere en `
msg_ms:                 WSTR ` ms\r\n`
msg_edits:              WSTR `Blocs changes : `
msg_edits_saved:        WSTR `Blocs changes sauvegardes : `
msg_press_esc:          WSTR `Menu : fleches et Entree. En jeu, Echap : pause.\r\n`
msg_saved:              WSTR `Partie sauvegardee.\r\n`
msg_save_failed:        WSTR `Partie non sauvegardee.\r\n`
msg_shutdown:           WSTR `VoxelAsm : extinction.\r\n`
msg_reboot:             WSTR `VoxelAsm : redemarrage.\r\n`
msg_bye:                WSTR `VoxelAsm : au revoir.\r\n`
msg_no_gop:             WSTR `Erreur : aucun ecran graphique (GOP) trouve.\r\n`
msg_no_mode:            WSTR `Erreur : aucun mode video utilisable (640 x 360 minimum, 32 bits).\r\n`
msg_no_memory:          WSTR `Erreur : memoire insuffisante.\r\n`

%endif
