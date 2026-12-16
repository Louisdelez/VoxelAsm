; menu.asm — Écran titre et menus (phase 12)
;
; Menus au clavier (flèches ou ZQSD : choisir ; Entrée, Espace ou clic gauche : valider ; gauche/droite : changer un
; réglage ; Échap : retour) :
;   titre        : jouer, nouveau monde, réglages, éteindre, redémarrer, revenir au firmware
;   pause        : reprendre, réglages, écran titre (la partie est sauvegardée), éteindre, redémarrer, firmware
;   réglages     : distance de vue, sensibilité et sens de la souris, infos à l'écran, disposition du clavier
;                  (mode système) ; gardés dans la sauvegarde
;   confirmation : un nouveau monde efface l'actuel et ses blocs changés
; À l'écran titre, le monde est chargé derrière le menu et la caméra tourne lentement ; le temps du jeu est arrêté
; dans tous les menus.
;
; Interface :
;   eax = menu_update(rcx = INPUT, rdx = FRAME)   au lieu du jeu quand un menu est ouvert ; renvoie un code GAME_…
;   menu_open(ecx = menu, edx = élément choisi)
;   menu_draw()                                   panneau du menu ouvert, sur la surface r12
;   hud_center(edx = y, r8 = chaîne, r9d = taille) texte centré (sur sa première ligne), sur la surface r12
;   menu (u8) : menu ouvert (MENU_…, 0 = on joue) ; title_mode (u8) : 1 = écran titre (pas encore en jeu)
;   mouse_level (u32), mouse_invert (u8) : réglages de la souris (utilisés par game_update)
;   title_angle (f32) : rotation de la vue à l'écran titre, ajoutée au lacet par game_draw

%ifdef PART_CODE

%define ACT_PLAY        1               ; jouer, reprendre
%define ACT_NEW         2               ; nouveau monde (demande confirmation)
%define ACT_SETTINGS    3
%define ACT_SHUTDOWN    4
%define ACT_REBOOT      5
%define ACT_FIRMWARE    6
%define ACT_TITLE       7               ; écran titre
%define ACT_KEEP        8               ; garder ce monde
%define ACT_ERASE       9               ; nouveau monde, confirmé
%define ACT_BACK        10              ; réglages : retour
%define ACT_VIEW        11              ; réglages (à partir d'ici : une valeur)
%define ACT_SENS        12
%define ACT_INVERT      13
%define ACT_DEBUG       14
%define ACT_LAYOUT      15
%define SETTING_VALUES  5               ; les 5 premiers réglages affichent une valeur

%define MENU_X          180             ; panneau
%define MENU_W          280
%define MENU_PAD        10
%define MENU_ROW        14
%define MENU_TOP_TITLE  112
%define MENU_TOP_GAME   72
%define MENU_SELECT     0x3C5A86        ; bande de l'élément choisi

menu_open:
        mov     [menu], cl
        mov     [menu_sel], edx
        ret

; eax = menu_count() : nombre d'éléments du menu ouvert.
menu_count:
        push    rbx
        sub     rsp, 32
        xor     ebx, ebx
.count:
        mov     ecx, ebx
        call    menu_text
        test    rax, rax
        jz      .counted
        inc     ebx
        jmp     .count
.counted:
        mov     eax, ebx
        add     rsp, 32
        pop     rbx
        ret

menu_update:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rbx, rcx                        ; INPUT
        mov     r12, rdx                        ; FRAME
        mov     dword [rsp + 32], GAME_CONTINUE
        call    menu_count
        mov     edi, eax
        ; haut, bas : chaque frappe (répétitions comprises) déplace le choix, en boucle
        movzx   eax, byte [rbx + IN_STROKES + KEY_DOWN]
        movzx   ecx, byte [rbx + IN_STROKES + KEY_BACK]
        add     eax, ecx
        movzx   ecx, byte [rbx + IN_STROKES + KEY_UP]
        sub     eax, ecx
        movzx   ecx, byte [rbx + IN_STROKES + KEY_FORWARD]
        sub     eax, ecx
        add     eax, [menu_sel]
        cdq
        idiv    edi
        test    edx, edx
        jns     .chosen
        add     edx, edi
.chosen:
        mov     esi, edx
        mov     [menu_sel], esi
        movzx   eax, byte [menu]
        lea     rdx, [menu_actions]
        lea     rdx, [rdx + rax*8]
        movzx   edi, byte [rdx + rsi]           ; action de l'élément choisi

        ; gauche, droite : changer un réglage
        movzx   edx, byte [rbx + IN_STROKES + KEY_RIGHT]
        movzx   eax, byte [rbx + IN_STROKES + KEY_STRAFE_RIGHT]
        add     edx, eax
        movzx   eax, byte [rbx + IN_STROKES + KEY_LEFT]
        sub     edx, eax
        movzx   eax, byte [rbx + IN_STROKES + KEY_STRAFE_LEFT]
        sub     edx, eax
        jz      .escape
        mov     ecx, edi
        xor     r8d, r8d
        call    setting_change
.escape:
        cmp     byte [rbx + IN_STROKES + KEY_ESC], 0
        jne     .back
        mov     al, [rbx + IN_STROKES + KEY_ENTER]
        or      al, [rbx + IN_STROKES + KEY_SPACE]
        mov     cl, [rbx + IN_CLICKS]
        and     cl, MOUSE_LEFT
        or      al, cl
        jz      .spin

        ; valider
        cmp     edi, ACT_VIEW
        jae     .value
        cmp     edi, ACT_PLAY
        je      .play
        cmp     edi, ACT_NEW
        je      .ask_new
        cmp     edi, ACT_SETTINGS
        je      .settings
        mov     eax, GAME_SHUTDOWN
        cmp     edi, ACT_SHUTDOWN
        je      .result
        mov     eax, GAME_REBOOT
        cmp     edi, ACT_REBOOT
        je      .result
        mov     eax, GAME_EXIT
        cmp     edi, ACT_FIRMWARE
        je      .result
        cmp     edi, ACT_TITLE
        je      .to_title
        cmp     edi, ACT_KEEP
        je      .keep
        cmp     edi, ACT_ERASE
        je      .erase
        cmp     edi, ACT_BACK
        je      .leave_settings
        jmp     .spin
.value:                                         ; Entrée sur un réglage : valeur suivante (en boucle)
        mov     ecx, edi
        mov     edx, 1
        mov     r8d, 1
        call    setting_change
        jmp     .spin
.play:
        mov     byte [menu], MENU_NONE
        mov     byte [title_mode], 0
        jmp     .spin
.ask_new:
        mov     ecx, MENU_CONFIRM
        xor     edx, edx                        ; « non » choisi d'abord
        call    menu_open
        jmp     .spin
.settings:
        mov     al, [menu]
        mov     [settings_parent], al
        mov     [settings_parent_sel], esi
        mov     ecx, MENU_SETTINGS
        xor     edx, edx
        call    menu_open
        jmp     .spin
.to_title:
        mov     byte [title_mode], 1
        mov     ecx, MENU_TITLE
        xor     edx, edx
        call    menu_open
        mov     eax, GAME_SAVE                  ; en revenant au titre, la partie est sauvegardée
        jmp     .result
.keep:
        mov     ecx, MENU_TITLE
        mov     edx, 1                          ; sur « nouveau monde »
        call    menu_open
        jmp     .spin
.erase:
        call    new_world
        mov     ecx, MENU_TITLE
        xor     edx, edx
        call    menu_open
        mov     eax, GAME_SAVE                  ; l'ancien monde est remplacé aussi sur le disque
        jmp     .result
.back:                                          ; Échap
        movzx   eax, byte [menu]
        cmp     eax, MENU_PAUSE
        je      .play
        cmp     eax, MENU_CONFIRM
        je      .keep
        cmp     eax, MENU_SETTINGS
        jne     .spin                           ; écran titre : rien
.leave_settings:
        movzx   ecx, byte [settings_parent]
        mov     edx, [settings_parent_sel]
        call    menu_open
        jmp     .spin
.result:
        mov     [rsp + 32], eax

.spin:                                          ; écran titre : la vue tourne lentement (pas le joueur)
        cmp     byte [title_mode], 0
        je      .done
        cvtsi2ss xmm0, dword [r12 + FR_DT_US]
        mulss   xmm0, [title_spin]
        addss   xmm0, [title_angle]
        comiss  xmm0, [two_pi]
        jb      .angle
        subss   xmm0, [two_pi]
.angle:
        movss   [title_angle], xmm0
.done:
        mov     eax, [rsp + 32]
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; setting_change(ecx = action, edx = écart (un oui/non change si l'écart est impair),
;                r8d = 1 : revenir au minimum après le maximum)
setting_change:
        cmp     ecx, ACT_VIEW
        je      .view
        cmp     ecx, ACT_SENS
        je      .sens
        cmp     ecx, ACT_INVERT
        je      .invert
        cmp     ecx, ACT_LAYOUT
        je      .layout
        cmp     ecx, ACT_DEBUG
        jne     .return
        and     dl, 1
        xor     [show_debug], dl
        ret
.layout:                                        ; disposition suivante ou précédente, en boucle
        movzx   eax, byte [kb_layout]
        add     eax, edx
        add     eax, LAYOUT_COUNT * 4
        xor     edx, edx
        mov     ecx, LAYOUT_COUNT
        div     ecx
        mov     [kb_layout], dl
        ret
.invert:
        and     dl, 1
        xor     [mouse_invert], dl
        ret
.view:
        lea     rax, [view_distance]
        mov     r9d, VIEW_MIN
        mov     r10d, VIEW_MAX
        jmp     .number
.sens:
        lea     rax, [mouse_level]
        mov     r9d, SENS_MIN
        mov     r10d, SENS_MAX
.number:
        mov     ecx, [rax]
        add     ecx, edx
        cmp     ecx, r9d
        jge     .not_low
        mov     ecx, r9d
.not_low:
        cmp     ecx, r10d
        jle     .store
        mov     ecx, r10d
        test    r8d, r8d
        jz      .store
        mov     ecx, r9d
.store:
        mov     [rax], ecx
.return:
        ret

; rax = menu_text(ecx = numéro) : texte d'un élément du menu ouvert (0 après le dernier). Les réglages sont écrits
; avec leur valeur dans menu_line (valable jusqu'à l'appel suivant).
menu_text:
        push    rbx
        sub     rsp, 32
        mov     ebx, ecx
        movzx   eax, byte [menu]
        lea     rdx, [menu_lists]
        movzx   eax, word [rdx + rax*2]
        lea     rdx, [menu_base]
        add     rax, rdx
.walk:
        cmp     byte [rax], 0                   ; chaîne vide : fin de la liste
        je      .none
        test    ecx, ecx
        jz      .found
.skip:
        mov     dl, [rax]
        inc     rax
        test    dl, dl
        jnz     .skip
        dec     ecx
        jmp     .walk
.none:
        xor     eax, eax
        jmp     .return
.found:
        cmp     byte [menu], MENU_SETTINGS
        jne     .return
        cmp     ebx, SETTING_VALUES
        jae     .return
        lea     rcx, [menu_line]
        mov     byte [rcx], 0
        mov     rdx, rax
        call    str_append
        cmp     ebx, 1
        jb      .view
        je      .sens
        cmp     ebx, 4
        je      .layout
        lea     rdx, [str_no]
        lea     rcx, [str_yes]
        cmp     ebx, 2
        je      .invert
        cmp     byte [show_debug], 0
        cmovne  rdx, rcx
        jmp     .append
.invert:
        cmp     byte [mouse_invert], 0
        cmovne  rdx, rcx
        jmp     .append
.layout:                                        ; n-ième nom de layout_names
        lea     rdx, [layout_names]
        movzx   ecx, byte [kb_layout]
.layout_name:
        test    ecx, ecx
        jz      .append
.layout_skip:
        cmp     byte [rdx], 0
        lea     rdx, [rdx + 1]
        jne     .layout_skip
        dec     ecx
        jmp     .layout_name
.append:
        mov     rcx, rax
        call    str_append
        jmp     .line
.view:
        APPEND_U32 [view_distance]
        jmp     .line
.sens:
        APPEND_U32 [mouse_level]
.line:
        lea     rax, [menu_line]
.return:
        add     rsp, 32
        pop     rbx
        ret

hud_center:
        xor     eax, eax
.length:
        mov     cl, [r8 + rax]
        test    cl, cl
        jz      .measured
        cmp     cl, 10
        je      .measured
        inc     eax
        jmp     .length
.measured:
        imul    eax, r9d
        imul    eax, eax, 6                     ; 6 pixels par caractère × taille
        mov     ecx, VIEW_W
        sub     ecx, eax
        sar     ecx, 1
        jmp     hud_print

menu_draw:
        push    rbx
        push    rsi
        push    rdi
        push    r13
        push    r14
        push    r15
        sub     rsp, 56
        call    menu_count
        mov     ebx, eax
        movzx   esi, byte [menu]
        lea     rdx, [menu_heads]
        movzx   r13d, word [rdx + rsi*2]        ; titre du menu (0 : aucun)
        lea     rdx, [menu_notes]
        movzx   r14d, word [rdx + rsi*2]        ; ligne d'explication (0 : aucune)
        ; hauteur du panneau
        mov     eax, ebx
        imul    eax, eax, MENU_ROW
        add     eax, 2 * MENU_PAD - 4
        lea     ecx, [rax + 26]
        test    r13d, r13d
        cmovnz  eax, ecx
        lea     ecx, [rax + 16]
        test    r14d, r14d
        cmovnz  eax, ecx
        mov     r15d, eax
        mov     edi, MENU_TOP_GAME
        cmp     byte [title_mode], 0
        je      .panel
        mov     edi, MENU_TOP_TITLE
.panel:
        lea     r10d, [rdi - 2]
        lea     r11d, [r15 + 4]
        RECT    MENU_X - 2, r10d, MENU_W + 4, r11d, PANEL_BORDER
        RECT    MENU_X, edi, MENU_W, r15d, PANEL
        add     edi, MENU_PAD
        test    r13d, r13d
        jz      .note
        lea     r8, [menu_base]
        add     r8, r13
        mov     edx, edi
        mov     r9d, 2
        call    hud_center
        add     edi, 26
.note:
        test    r14d, r14d
        jz      .items
        lea     r8, [menu_base]
        add     r8, r14
        mov     edx, edi
        mov     r9d, 1
        call    hud_center
        add     edi, 16
.items:
        xor     esi, esi
.item:
        cmp     esi, ebx
        jae     .help
        cmp     esi, [menu_sel]
        jne     .text
        lea     r10d, [rdi - 3]
        RECT    MENU_X + 6, r10d, MENU_W - 12, MENU_ROW - 1, MENU_SELECT
.text:
        mov     ecx, esi
        call    menu_text
        mov     r8, rax
        mov     edx, edi
        mov     r9d, 1
        call    hud_center
        add     edi, MENU_ROW
        inc     esi
        jmp     .item
.help:
        lea     r8, [str_menu_help]
        lea     rax, [str_settings_help]
        cmp     byte [menu], MENU_SETTINGS
        cmove   r8, rax
        mov     edx, VIEW_H - 16                ; écran titre : en bas de l'écran
        lea     eax, [rdi + MENU_PAD + 6]       ; en jeu : sous le panneau (l'aide du jeu est en bas)
        cmp     byte [title_mode], 0
        cmove   edx, eax
        mov     r9d, 1
        call    hud_center
        add     rsp, 56
        pop     r15
        pop     r14
        pop     r13
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; new_world() : nouvelle graine, blocs changés effacés, joueur au point de départ (le matin)
new_world:
        sub     rsp, 40
        mov     byte [resumed], 0               ; game_start tire une nouvelle graine
        mov     byte [edits_valid], 0           ; edits_begin vide la table
        mov     dword [cam_yaw], 0
        mov     eax, [pitch_start]
        mov     [cam_pitch], eax
        mov     dword [game_time], 0
        mov     qword [pl_vy], 0
        mov     byte [pl_fly], 0
        mov     byte [target_valid], 0
        mov     dword [autosave_us], 0
        call    game_start
        add     rsp, 40
        ret

%endif

%ifdef PART_DATA

menu:                   db START_MENU           ; menu ouvert (game_init)
title_mode:             db 0
settings_parent:        db MENU_PAUSE           ; menu d'où l'on est venu aux réglages
        align   4
menu_sel:               dd 0
settings_parent_sel:    dd 0
mouse_level:            dd SENS_DEFAULT
mouse_invert:           db 0
        align   4
title_spin:             dd 0.00000006           ; radians par µs (0,06 par seconde)
title_angle:            dd 0.0

; Action de chaque élément : 8 par menu (aucun, titre, pause, réglages, confirmation)
menu_actions:
        db 0, 0, 0, 0, 0, 0, 0, 0
        db ACT_PLAY, ACT_NEW, ACT_SETTINGS, ACT_SHUTDOWN, ACT_REBOOT, ACT_FIRMWARE, 0, 0
        db ACT_PLAY, ACT_SETTINGS, ACT_TITLE, ACT_SHUTDOWN, ACT_REBOOT, ACT_FIRMWARE, 0, 0
        db ACT_VIEW, ACT_SENS, ACT_INVERT, ACT_DEBUG, ACT_LAYOUT, ACT_BACK, 0, 0
        db ACT_KEEP, ACT_ERASE, 0, 0, 0, 0, 0, 0
%if MENU_NONE != 0 || MENU_TITLE != 1 || MENU_PAUSE != 2 || MENU_SETTINGS != 3 || MENU_CONFIRM != 4
  %error "menu.asm : menu_actions, menu_lists, menu_heads et menu_notes suivent l'ordre des MENU_…"
%endif

; Textes : décalages depuis menu_base (0 : aucun) ; une liste d'éléments finit par une chaîne vide.
menu_lists:             dw m_none - menu_base, m_title - menu_base, m_pause - menu_base
                        dw m_settings - menu_base, m_confirm - menu_base
menu_heads:             dw 0, 0, h_pause - menu_base, h_settings - menu_base, h_confirm - menu_base
menu_notes:             dw 0, 0, 0, 0, n_confirm - menu_base
menu_base:              db 0
m_none:                 db 0
m_title:                db "Jouer", 0, "Nouveau monde", 0, "Reglages", 0, "Eteindre la machine", 0
                        db "Redemarrer", 0, "Revenir au firmware", 0, 0
m_pause:                db "Reprendre", 0, "Reglages", 0, "Ecran titre", 0, "Eteindre la machine", 0
                        db "Redemarrer", 0, "Revenir au firmware", 0, 0
m_settings:             db "Distance de vue : ", 0, "Sensibilite de la souris : ", 0
                        db "Inverser la souris : ", 0, "Infos a l'ecran (F3) : ", 0, "Clavier : ", 0
                        db "Retour", 0, 0
m_confirm:              db "Non, garder ce monde", 0, "Oui, nouveau monde", 0, 0
h_pause:                db "Pause", 0
h_settings:             db "Reglages", 0
h_confirm:              db "Nouveau monde ?", 0
n_confirm:              db "Ce monde et ses blocs changes seront effaces.", 0
str_yes:                db "oui", 0
str_no:                 db "non", 0
str_subtitle:           db "Un monde de blocs qui demarre sans systeme d'exploitation", 0
str_menu_help:          db "Fleches ou ZQSD : choisir   Entree ou clic : valider   Echap : retour", 0
str_settings_help:      db "Fleches haut/bas : choisir   Gauche/droite ou Entree : changer   Echap : retour", 0
menu_line:              times 64 db 0

%endif
