; game.asm — cœur du jeu, sans dépendance à la plateforme (hormis platform_alloc et time_now_us).
;
;   eax = game_init()                             1 = prêt, 0 = mémoire insuffisante
;   eax = game_update(rcx = INPUT, rdx = FRAME)   GAME_CONTINUE, GAME_SAVE (toutes les AUTOSAVE_US),
;                                                 GAME_EXIT, GAME_SHUTDOWN, GAME_REBOOT
;   game_saved(ecx = 1 réussie, 0 ratée)          la plateforme a sauvegardé (affiché quelques secondes)
;   game_draw(rcx = surface, rdx = FRAME)
;   eax = game_save(rcx = tampon de SAVE_MAX octets)   taille écrite
;   eax = game_load(rcx = données, edx = taille)        1 = partie reprise, 0 = données refusées
;   eax = game_start()      après game_init et l'éventuel game_load : génère le monde autour du joueur
;                           (graine de la sauvegarde, ou nouvelle graine au hasard) ; rend la graine
;
; Phase 11 : les blocs changés sont gardés et sauvegardés (edits.asm), et la partie l'est aussi toutes les
; deux minutes.
; Phase 10 : jour et nuit, brouillard, eau transparente (ambiance.asm, raster.asm).
; Phase 9 : on vise un bloc (contour), on le casse ou on en pose un, choisi dans la barre d'objets (interact.asm).
; Phase 8 : le joueur marche (gravité, saut, nage) ou vole (touche V), arrêté par les blocs (player.asm).
; Phase 7 : un monde infini généré à partir d'une graine (world.asm, noise.asm), chargé par colonnes de
; tronçons de 16 × 16 × 16 autour du joueur jusqu'à la distance de vue (touches + et −), maillés en ne
; gardant que les faces visibles, fusionnées en rectangles (mesh.asm). Caméra libre (déplacement au
; clavier, regard aux flèches ou à la souris) ; infos de mise au point (F3) ; menu pause (Échap).
; Unités : 1 = un bloc. Angles en radians.

%define SPAWN_SEARCH    56              ; distance maximale à l'origine pour trouver la terre ferme
%define SPAWN_X         8               ; point de départ de la recherche (centre de la colonne 0, 0)
%define SPAWN_Z         8
%define LOAD_BUDGET_US  4000            ; temps par image pour générer et mailler autour du joueur
%define AUTOSAVE_US     120000000       ; sauvegarde automatique toutes les 2 minutes de jeu
%define NOTICE_US       2500000         ; durée du message « sauvegardée »
%define TEXT_SHADOW     0x101418
%define TEXT_COLOR      0xFFFFFF
%define PANEL           0x1A2230
%define PANEL_BORDER    0x8E99A6
%if PANEL != TORCH_BACK
  %error "game.asm : TORCH_BACK (textures.asm) doit valoir PANEL"
%endif

; Sauvegarde : « VXAS », version, caméra, temps de l'animation.
%define SAVE_MAGIC      'VXAS'
%define SAVE_VERSION    4               ; (la version 3, sans les réglages de la souris, se lit encore)
%define SV_MAGIC        0               ; u32
%define SV_VERSION      4               ; u32
%define SV_FLOATS       8               ; 6 flottants : x, y, z, lacet, tangage, temps
%define SV_FLOAT_COUNT  6
%define SV_SHOW_DEBUG   32              ; u8
%define SV_VIEW         33              ; u8 distance de vue (0 : par défaut)
%define SV_FLY          34              ; u8 1 = en vol, 0 = à pied (les sauvegardes d'avant : à pied)
%define SV_SLOT         35              ; u8 case choisie dans la barre d'objets (0 à 8)
%define SV_SEED         36              ; u32 graine du monde
%define SV3_SIZE        40              ; (fin de la version 3)
%define SV_SENS         40              ; u8 sensibilité de la souris (SENS_MIN … SENS_MAX)
%define SV_INVERT       41              ; u8 1 = souris inversée (haut/bas)
%define SV_LAYOUT       42              ; u8 disposition du clavier en mode système (0 dans les sauvegardes d'avant)
%define SV_SIZE         48

%ifdef PART_CODE                                ; macros : définies une seule fois

; CLAMP registre 32 bits, min, max (signé)
%macro CLAMP 3
        cmp     %1, %2
        jge     %%above
        mov     %1, %2
%%above:
        cmp     %1, %3
        jle     %%below
        mov     %1, %3
%%below:
%endmacro

; FCLAMP xmm, [min], [max]
%macro FCLAMP 3
        maxss   %1, %2
        minss   %1, %3
%endmacro

; AXIS xmm, touche +, touche − : xmm = (tenue +) − (tenue −), en flottant ; rbx = INPUT
%macro AXIS 3
        movzx   eax, byte [rbx + IN_DOWN + %2]
        movzx   ecx, byte [rbx + IN_DOWN + %3]
        sub     eax, ecx
        cvtsi2ss %1, eax
%endmacro

; RECT x, y, largeur, hauteur, couleur — registres ou constantes, sur la surface r12.
%macro RECT 5
        mov     rcx, r12
        mov     edx, %1
        mov     r8d, %2
        mov     r9d, %3
        mov     dword [rsp + 32], %4
        mov     dword [rsp + 40], %5
        call    draw_rect
%endmacro

; Ajout à la chaîne dont la fin est dans rax.
%macro APPEND_STR 1
        mov     rcx, rax
        lea     rdx, [%1]
        call    str_append
%endmacro
%macro APPEND_U32 1
        mov     edx, %1                         ; avant rcx : %1 peut être ecx
        mov     rcx, rax
        call    str_append_u32
%endmacro
%macro APPEND_I32 1
        mov     edx, %1
        mov     rcx, rax
        call    str_append_i32
%endmacro

%endif

%ifdef PART_CODE

; --- Initialisation, sauvegarde -------------------------------------------------------------

game_init:
        sub     rsp, 40
        call    raster_init
        test    eax, eax
        jz      .return
        call    tex_init
        test    eax, eax
        jz      .return
        call    context_init                    ; un contexte de travail par cœur
        test    eax, eax
        jz      .return
        call    world_init
        test    eax, eax
        jz      .return
        call    edits_init
        test    eax, eax
        jz      .return
        mov     dword [cam_yaw], 0
        mov     eax, [pitch_start]
        mov     [cam_pitch], eax
        mov     dword [game_time], 0
        mov     byte [show_debug], 1
        mov     byte [menu], START_MENU
        mov     byte [title_mode], START_MENU == MENU_TITLE
        mov     dword [mouse_level], SENS_DEFAULT
        mov     byte [mouse_invert], 0
        mov     byte [resumed], 0
        mov     byte [pl_fly], 0
        mov     dword [hotbar_slot], 0
        mov     byte [target_valid], 0
        lea     rcx, [m_proj]
        movss   xmm1, [proj_f]
        movss   xmm2, [aspect]
        call    mat4_perspective
        mov     eax, 1
.return:
        add     rsp, 40
        ret

game_save:
        push    rdi
        mov     rdx, rcx
        mov     rdi, rcx
        xor     eax, eax
        mov     ecx, SV_SIZE / 8
        rep     stosq
        pop     rdi
        mov     dword [rdx + SV_MAGIC], SAVE_MAGIC
        mov     dword [rdx + SV_VERSION], SAVE_VERSION
        lea     r8, [cam_x]                     ; cam_x … game_time se suivent
        xor     ecx, ecx
.float:
        mov     eax, [r8 + rcx*4]
        mov     [rdx + SV_FLOATS + rcx*4], eax
        inc     ecx
        cmp     ecx, SV_FLOAT_COUNT
        jb      .float
        mov     al, [show_debug]
        mov     [rdx + SV_SHOW_DEBUG], al
        mov     eax, [world_seed]
        mov     [rdx + SV_SEED], eax
        mov     al, [view_distance]
        mov     [rdx + SV_VIEW], al
        mov     al, [pl_fly]
        mov     [rdx + SV_FLY], al
        mov     al, [hotbar_slot]
        mov     [rdx + SV_SLOT], al
        mov     al, [mouse_level]
        mov     [rdx + SV_SENS], al
        mov     al, [mouse_invert]
        mov     [rdx + SV_INVERT], al
        mov     al, [kb_layout]
        mov     [rdx + SV_LAYOUT], al
        mov     eax, SV_SIZE
        ret

game_load:
        cmp     dword [rcx + SV_MAGIC], SAVE_MAGIC
        jne     .reject
        mov     eax, SV_SIZE
        cmp     dword [rcx + SV_VERSION], SAVE_VERSION
        je      .size
        mov     eax, SV3_SIZE
        cmp     dword [rcx + SV_VERSION], 3
        jne     .reject                         ; version plus ancienne : nouvelle partie
.size:
        cmp     edx, eax
        jne     .reject
        xor     edx, edx                        ; valeurs non finies ou absurdes : refusées
.check:
        movss   xmm0, [rcx + SV_FLOATS + rdx*4]
        comiss  xmm0, [save_min]
        jb      .reject                         ; (NaN aussi : comparaison « non ordonnée »)
        comiss  xmm0, [save_max]
        ja      .reject
        inc     edx
        cmp     edx, SV_FLOAT_COUNT
        jb      .check
        lea     r8, [cam_x]
        xor     edx, edx
.copy:
        mov     eax, [rcx + SV_FLOATS + rdx*4]
        mov     [r8 + rdx*4], eax
        inc     edx
        cmp     edx, SV_FLOAT_COUNT
        jb      .copy
        movss   xmm0, [cam_pitch]
        FCLAMP  xmm0, [pitch_min], [pitch_max]
        movss   [cam_pitch], xmm0
        mov     al, [rcx + SV_SHOW_DEBUG]
        and     al, 1
        mov     [show_debug], al
        mov     al, [rcx + SV_FLY]
        and     al, 1
        mov     [pl_fly], al
        movzx   eax, byte [rcx + SV_SLOT]
        cmp     eax, HOTBAR_SLOTS
        jb      .slot
        xor     eax, eax
.slot:
        mov     [hotbar_slot], eax
        mov     eax, [rcx + SV_SEED]
        mov     [world_seed], eax
        movzx   eax, byte [rcx + SV_VIEW]
        cmp     eax, VIEW_MIN
        jb      .default_view
        cmp     eax, VIEW_MAX
        jbe     .view
.default_view:
        mov     eax, VIEW_DEFAULT
.view:
        mov     [view_distance], eax
        mov     dword [mouse_level], SENS_DEFAULT
        mov     byte [mouse_invert], 0
        cmp     dword [rcx + SV_VERSION], 3
        je      .mouse_done                     ; version 3 : réglages de la souris par défaut
        movzx   eax, byte [rcx + SV_SENS]
        cmp     eax, SENS_MIN
        jb      .mouse_invert
        cmp     eax, SENS_MAX
        ja      .mouse_invert
        mov     [mouse_level], eax
.mouse_invert:
        mov     al, [rcx + SV_INVERT]
        and     al, 1
        mov     [mouse_invert], al
        movzx   eax, byte [rcx + SV_LAYOUT]
        cmp     eax, LAYOUT_COUNT
        jae     .mouse_done
        mov     [kb_layout], al
.mouse_done:
        mov     byte [resumed], 1
        mov     eax, 1
        ret
.reject:
        xor     eax, eax
        ret

game_start:
        sub     rsp, 40
        cmp     byte [resumed], 0
        jne     .build
        call    random_seed                     ; nouvelle partie : nouveau monde
        mov     [world_seed], eax
.build:
        mov     ecx, [world_seed]
        call    edits_begin                     ; blocs changés de ce monde (ou aucun)
        mov     ecx, [world_seed]
        call    world_start
        cmp     byte [resumed], 0
        jne     .load
        mov     ecx, SPAWN_X                    ; nouvelle partie : le monde autour de l'origine, puis
        mov     edx, SPAWN_Z                    ; la terre ferme la plus proche
        xor     r8d, r8d
        call    world_update
        call    find_spawn
.load:
        cvttss2si ecx, [cam_x]                  ; tout ce qui est visible depuis la position de départ
        cvttss2si edx, [cam_z]
        xor     r8d, r8d
        call    world_update
        call    player_place                    ; le joueur, hors des blocs
        mov     eax, [world_seed]
        add     rsp, 40
        ret

; find_spawn() : joueur debout sur la terre ferme la plus proche de (SPAWN_X, SPAWN_Z) (cherchée sur des carrés
; de plus en plus grands autour du centre) : herbe, sable ou neige au-dessus de la mer (pas sur un arbre).
find_spawn:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        xor     ebx, ebx                        ; demi-côté du carré
.ring:
        mov     esi, ebx
        neg     esi                             ; dx
.ring_x:
        mov     edi, ebx
        neg     edi                             ; dz
.ring_z:
        ; seulement le pourtour du carré
        mov     eax, esi
        cdq
        xor     eax, edx
        sub     eax, edx
        cmp     eax, ebx
        je      .candidate
        mov     eax, edi
        cdq
        xor     eax, edx
        sub     eax, edx
        cmp     eax, ebx
        jne     .next
.candidate:
        lea     ecx, [rsi + SPAWN_X]
        lea     edx, [rdi + SPAWN_Z]
        call    world_top
        cmp     eax, SEA_LEVEL + 1
        jbe     .next                           ; pas plus haut que l'eau
        push    rax
        sub     rsp, 8
        lea     ecx, [rsi + SPAWN_X]
        lea     edx, [rax - 1]
        lea     r8d, [rdi + SPAWN_Z]
        call    world_get                       ; le bloc du dessus
        mov     ecx, eax
        add     rsp, 8
        pop     rax
        cmp     ecx, BLOCK_LEAVES
        je      .next
        cmp     ecx, BLOCK_LOG
        jne     .found
.next:
        inc     edi
        cmp     edi, ebx
        jle     .ring_z
        inc     esi
        cmp     esi, ebx
        jle     .ring_x
        inc     ebx
        cmp     ebx, SPAWN_SEARCH
        jbe     .ring
        xor     esi, esi                        ; que de l'eau : le centre
        xor     edi, edi
        mov     ecx, SPAWN_X
        mov     edx, SPAWN_Z
        call    world_top
.found:
        cvtsi2ss xmm0, eax                      ; pieds sur le dessus de la colonne
        addss   xmm0, [eye_f]
        movss   [cam_y], xmm0
        lea     eax, [rsi + SPAWN_X]
        cvtsi2ss xmm0, eax
        addss   xmm0, [half_block]
        movss   [cam_x], xmm0
        lea     eax, [rdi + SPAWN_Z]
        cvtsi2ss xmm0, eax
        addss   xmm0, [half_block]
        movss   [cam_z], xmm0
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; --- Mise à jour ----------------------------------------------------------------------------

game_update:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     rbx, rcx                        ; INPUT
        mov     rsi, rdx                        ; FRAME
        mov     dword [rsp + 32], GAME_CONTINUE ; ce que la plateforme doit faire
        cmp     byte [menu], MENU_NONE
        je      .no_menu
        mov     rcx, rbx                        ; menu ouvert : le monde est figé
        mov     rdx, rsi
        call    menu_update
        mov     [rsp + 32], eax
        jmp     .continue
.no_menu:
        cmp     byte [rbx + IN_PRESSED + KEY_ESC], 0
        je      .playing
        mov     ecx, MENU_PAUSE
        xor     edx, edx
        call    menu_open
        jmp     .continue

.playing:
        cmp     byte [rbx + IN_PRESSED + KEY_F3], 0
        je      .view_keys
        xor     byte [show_debug], 1
.view_keys:                                     ; distance de vue : + (ou =) et −
        movzx   edx, word [rbx + IN_CHAR]
        mov     eax, [view_distance]
        cmp     edx, '+'
        je      .farther
        cmp     edx, '='
        je      .farther
        cmp     edx, 't'
        je      .later
        cmp     edx, '-'
        jne     .time
        cmp     eax, VIEW_MIN
        jbe     .time
        dec     dword [view_distance]
        jmp     .time
.later:                                         ; T : une heure plus tard
        movss   xmm0, [game_time]
        addss   xmm0, [one_hour]
        comiss  xmm0, [time_wrap]
        jb      .later_store
        subss   xmm0, [time_unwrap]             ; (un nombre entier de journées : même heure)
.later_store:
        movss   [game_time], xmm0
        jmp     .time
.farther:
        cmp     eax, VIEW_MAX
        jae     .time
        inc     dword [view_distance]
.time:
        cvtsi2ss xmm0, dword [rsi + FR_DT_US]
        mulss   xmm0, [micro]
        movss   [dt], xmm0                      ; secondes
        movss   xmm1, [game_time]
        addss   xmm1, xmm0
        movss   [game_time], xmm1

        ; Regard : flèches (vitesse angulaire) et souris (angle par 1/8 mm)
        AXIS    xmm0, KEY_LEFT, KEY_RIGHT
        mulss   xmm0, [turn_speed]
        mulss   xmm0, [dt]
        addss   xmm0, [cam_yaw]
        cvtsi2ss xmm1, dword [rbx + IN_MOUSE_DX]
        cvtsi2ss xmm2, dword [mouse_level]
        mulss   xmm1, xmm2
        mulss   xmm1, [mouse_unit]
        subss   xmm0, xmm1
        movss   [cam_yaw], xmm0
        AXIS    xmm0, KEY_UP, KEY_DOWN
        mulss   xmm0, [turn_speed]
        mulss   xmm0, [dt]
        addss   xmm0, [cam_pitch]
        cvtsi2ss xmm1, dword [rbx + IN_MOUSE_DY]
        cvtsi2ss xmm2, dword [mouse_level]
        mulss   xmm1, xmm2
        mulss   xmm1, [mouse_unit]
        cmp     byte [mouse_invert], 0
        je      .mouse_y
        xorps   xmm1, [sign_bit]
.mouse_y:
        subss   xmm0, xmm1
        FCLAMP  xmm0, [pitch_min], [pitch_max]
        movss   [cam_pitch], xmm0

        ; Déplacement : marche ou vol, arrêté par les blocs
        mov     rcx, rbx
        call    player_update
        mov     rcx, rbx                        ; bloc visé, casser, poser
        call    interact_update
.continue:
        ; monde autour du joueur : quelques millisecondes de génération et de maillage par image
        cvttss2si ecx, [cam_x]
        cvttss2si edx, [cam_z]
        mov     r8d, LOAD_BUDGET_US
        call    world_update
        mov     eax, [rsi + FR_DT_US]           ; message de sauvegarde, sauvegarde automatique (en jeu)
        sub     [notice_left], eax
        jns     .notice_ok
        mov     dword [notice_left], 0
.notice_ok:
        cmp     byte [menu], MENU_NONE
        jne     .result
        add     [autosave_us], eax
        cmp     dword [autosave_us], AUTOSAVE_US
        jb      .result
        mov     dword [autosave_us], 0
        mov     dword [rsp + 32], GAME_SAVE
.result:
        mov     eax, [rsp + 32]
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; --- Dessin ---------------------------------------------------------------------------------

game_draw:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        mov     r12, rcx                        ; surface
        mov     rbx, rdx                        ; FRAME

        ; Vue = Rx(−tangage) × Ry(−lacet) ; vue-projection = P × vue. La translation de la caméra n'y est pas :
        ; world_draw place chaque tronçon relativement à la caméra (précision loin de l'origine).
        lea     rcx, [m_view]
        movss   xmm1, [cam_yaw]
        cmp     byte [title_mode], 0
        je      .yaw
        addss   xmm1, [title_angle]             ; écran titre : la vue tourne lentement
.yaw:
        xorps   xmm1, [sign_bit]
        call    mat4_rotation_y
        lea     rcx, [m_b]
        movss   xmm1, [cam_pitch]
        xorps   xmm1, [sign_bit]
        call    mat4_rotation_x
        lea     rcx, [m_view]
        lea     rdx, [m_b]
        lea     r8, [m_view]
        call    mat4_mul
        lea     rcx, [m_vp]
        lea     rdx, [m_proj]
        lea     r8, [m_view]
        call    mat4_mul

        ; Moment de la journée : ciel, lumière, brouillard, astres ; puis la scène, sur le ciel en dégradé
        ; (peint par bandes, avec la profondeur, par les cœurs qui dessinent)
        call    ambiance_update
        mov     rcx, r12
        mov     edx, [sky_now_top]
        mov     r8d, [sky_now_bottom]
        call    raster_begin

        lea     rcx, [m_vp]
        lea     rdx, [cam_x]
        call    world_draw
        cmp     byte [title_mode], 0
        je      .hud
        mov     edx, 34                         ; écran titre : nom du jeu, menu
        lea     r8, [str_title]
        mov     r9d, 5
        call    hud_center
        mov     edx, 90
        lea     r8, [str_subtitle]
        mov     r9d, 1
        call    hud_center
        call    menu_draw
        jmp     .notice
.hud:
        mov     rcx, r12                        ; contour du bloc visé, barre d'objets
        call    interact_draw

        ; Réticule au centre
        RECT    VIEW_W / 2 - 4, VIEW_H / 2, 9, 1, TEXT_COLOR
        RECT    VIEW_W / 2, VIEW_H / 2 - 4, 1, 9, TEXT_COLOR

        ; Textes
        mov     ecx, 8
        mov     edx, 8
        lea     r8, [str_title]
        mov     r9d, 2
        call    hud_print
        cmp     byte [show_debug], 0
        je      .help
        lea     rax, [hud_buffer]
        APPEND_STR str_fps
        APPEND_U32 [rbx + FR_FPS]
        APPEND_STR str_time
        mov     r15, rax
        mov     rax, [rbx + FR_TIME_US]
        xor     edx, edx
        mov     ecx, 1000000
        div     rcx
        mov     ecx, eax
        mov     rax, r15
        APPEND_U32 ecx
        APPEND_STR str_seconds
        APPEND_STR str_hour
        mov     r15, rax
        mov     eax, [day_minutes]
        xor     edx, edx
        mov     ecx, 60
        div     ecx
        mov     r14d, edx                       ; minutes
        mov     ecx, eax                        ; heures
        mov     rax, r15
        call    append_2digits
        mov     byte [rax], ':'
        inc     rax
        mov     ecx, r14d
        call    append_2digits
        APPEND_STR str_work
        mov     r15, rax
        mov     eax, [rbx + FR_WORK_US]
        add     eax, 50
        xor     edx, edx
        mov     ecx, 100
        div     ecx                             ; dixièmes de milliseconde
        xor     edx, edx
        mov     ecx, 10
        div     ecx
        mov     r14d, edx                       ; chiffre des dixièmes
        mov     ecx, eax
        mov     rax, r15
        APPEND_U32 ecx
        mov     byte [rax], '.'
        inc     rax
        APPEND_U32 r14d
        APPEND_STR str_ms
        APPEND_STR str_tris
        APPEND_U32 [raster_drawn]
        APPEND_STR str_tris_drawn
        APPEND_U32 [raster_culled]
        APPEND_STR str_tris_culled
        APPEND_U32 [raster_clipped]
        APPEND_STR str_tris_clipped
        APPEND_STR str_seed
        APPEND_U32 [world_seed]
        APPEND_STR str_generated
        APPEND_U32 [gen_columns]
        APPEND_STR str_columns
        APPEND_STR str_view
        APPEND_U32 [view_distance]
        APPEND_STR str_view_keys
        APPEND_U32 [chunks_drawn]
        APPEND_STR str_chunks_drawn
        APPEND_STR str_quads
        APPEND_U32 [quads_drawn]
        APPEND_STR str_quads_total
        APPEND_U32 [mesh_quads]
        APPEND_STR str_quads_pages
        APPEND_U32 [pages_used]
        APPEND_STR str_quads_end
        cmp     byte [mesh_full], 0
        je      .pages_ok
        APPEND_STR str_mesh_full
.pages_ok:
        APPEND_STR str_camera
        cvtss2si ecx, [cam_x]
        APPEND_I32 ecx
        APPEND_STR str_y
        cvtss2si ecx, [cam_y]
        APPEND_I32 ecx
        APPEND_STR str_z
        cvtss2si ecx, [cam_z]
        APPEND_I32 ecx
        APPEND_STR str_mode
        lea     rdx, [str_walking]
        lea     rcx, [str_swimming]
        cmp     byte [pl_water], 0
        cmovne  rdx, rcx
        lea     rcx, [str_flying]
        cmp     byte [pl_fly], 0
        cmovne  rdx, rcx
        mov     rcx, rax
        call    str_append
        APPEND_STR str_target
        cmp     byte [target_valid], 0
        jne     .target
        APPEND_STR str_nothing
        jmp     .target_done
.target:
        mov     r15, rax
        mov     ecx, [target_block]
        call    block_name
        mov     rdx, rax
        mov     rcx, r15
        call    str_append
        APPEND_STR str_at
        APPEND_I32 [target_x]
        APPEND_STR str_comma
        APPEND_I32 [target_y]
        APPEND_STR str_comma
        APPEND_I32 [target_z]
        APPEND_STR str_close
.target_done:
        APPEND_STR str_game
        lea     rdx, [str_new]
        lea     rcx, [str_resumed]
        cmp     byte [resumed], 0
        cmovne  rdx, rcx
        mov     rcx, rax
        call    str_append
        APPEND_STR str_hide
        mov     ecx, 8
        mov     edx, 30
        lea     r8, [hud_buffer]
        mov     r9d, 1
        call    hud_print
.help:
        mov     ecx, 8
        mov     edx, VIEW_H - 22
        lea     r8, [str_help]
        lea     rax, [str_help_fly]
        cmp     byte [pl_fly], 0
        cmovne  r8, rax
        mov     r9d, 1
        call    hud_print

        ; Message de sauvegarde, en haut à droite
.notice:
        cmp     dword [notice_left], 0
        je      .no_notice
        mov     r8, [notice_text]
        xor     ecx, ecx
.notice_length:
        cmp     byte [r8 + rcx], 0
        je      .notice_measured
        inc     ecx
        jmp     .notice_length
.notice_measured:
        imul    ecx, ecx, -6
        add     ecx, VIEW_W - 8
        mov     edx, 8
        mov     r9d, 1
        call    hud_print
.no_notice:

        ; Menu en jeu (pause, réglages) : scène assombrie, panneau au centre
        cmp     byte [menu], MENU_NONE
        je      .done
        cmp     byte [title_mode], 0
        jne     .done                           ; (écran titre : déjà dessiné)
        mov     rcx, r12
        call    draw_dim
        call    menu_draw
.done:
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rax = append_2digits(rax = fin de chaîne, ecx = 0…99) : nombre sur deux chiffres (« 07 »).
append_2digits:
        push    rbx
        mov     rbx, rax
        mov     eax, ecx
        xor     edx, edx
        mov     ecx, 10
        div     ecx
        add     al, '0'
        add     dl, '0'
        mov     [rbx], al
        mov     [rbx + 1], dl
        mov     byte [rbx + 2], 0
        lea     rax, [rbx + 2]
        pop     rbx
        ret

game_saved:
        lea     rax, [str_saved]
        lea     rdx, [str_save_failed]
        test    ecx, ecx
        cmovz   rax, rdx
        mov     [notice_text], rax
        mov     dword [notice_left], NOTICE_US
        ret

; hud_print(ecx = x, edx = y, r8 = chaîne, r9d = taille) : texte blanc avec ombre, sur la surface r12.
hud_print:
        push    rbx
        push    rsi
        push    rdi
        push    r13
        sub     rsp, 56
        mov     ebx, ecx
        mov     esi, edx
        mov     rdi, r8
        mov     r13d, r9d
        mov     rcx, r12
        lea     edx, [rbx + r13]
        lea     r8d, [rsi + r13]
        mov     r9, rdi
        mov     dword [rsp + 32], TEXT_SHADOW
        mov     [rsp + 40], r13d
        call    draw_text
        mov     rcx, r12
        mov     edx, ebx
        mov     r8d, esi
        mov     r9, rdi
        mov     dword [rsp + 32], TEXT_COLOR
        mov     [rsp + 40], r13d
        call    draw_text
        add     rsp, 56
        pop     r13
        pop     rdi
        pop     rsi
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   16
m_proj:                 times 16 dd 0
m_view:                 times 16 dd 0
m_vp:                   times 16 dd 0
m_a:                    times 16 dd 0
m_b:                    times 16 dd 0
sign_bit:               dd 0x80000000, 0, 0, 0          ; (xorps : 16 octets alignés)

; Caméra et temps : cam_x … game_time se suivent (sauvegarde)
cam_x:                  dd 0.0
cam_y:                  dd 0.0
cam_z:                  dd 0.0
cam_yaw:                dd 0.0
cam_pitch:              dd 0.0
game_time:              dd 0.0
dt:                     dd 0.0

; Réglages
half_block:             dd 0.5
autosave_us:            dd 0                    ; temps de jeu depuis la dernière sauvegarde automatique
notice_left:            dd 0                    ; µs restantes du message de sauvegarde
        align   8
notice_text:            dq 0
one_hour:               dd 50.0                 ; DAY_LENGTH / 24
time_wrap:              dd 72000.0              ; DAY_LENGTH × 60 : game_time reste loin de la limite de la sauvegarde
time_unwrap:            dd 60000.0              ; DAY_LENGTH × 50
eye_f:                  dd 1.62                 ; hauteur des yeux (comme eye_height, player.asm)
pitch_start:            dd -0.35
proj_f:                 dd 1.4281480            ; 1 / tan(35°) : champ vertical de 70°
aspect:                 dd 1.7777778            ; 640 / 360
micro:                  dd 0.000001
turn_speed:             dd 1.8                  ; radians par seconde
mouse_unit:             dd 0.0008               ; radians par 1/8 mm, par niveau de sensibilité (5 : 0,004)
pitch_min:              dd -1.5
pitch_max:              dd 1.5
save_min:               dd -100000.0
save_max:               dd 100000.0

world_seed:             dd 0                    ; graine du monde
show_debug:             db 0
resumed:                db 0                    ; 1 = partie reprise depuis une sauvegarde

str_title:              db "VoxelAsm", 0
str_fps:                db "Images/s : ", 0
str_time:               db 10, "Temps : ", 0
str_seconds:            db " s", 0
str_saved:              db "Partie sauvegardee", 0
str_save_failed:        db "Sauvegarde impossible", 0
str_hour:               db "   Heure : ", 0
str_work:               db "   Dessin : ", 0
str_ms:                 db " ms", 0
str_tris:               db 10, "Triangles : ", 0
str_tris_drawn:         db " dessines, ", 0
str_tris_culled:        db " elimines, ", 0
str_tris_clipped:       db " decoupes", 0
str_seed:               db 10, "Monde : graine ", 0
str_generated:          db ", ", 0
str_columns:            db " colonnes generees", 0
str_view:               db 10, "Rendu : distance de vue ", 0
str_view_keys:          db " troncons (+/-), ", 0
str_chunks_drawn:       db " troncons dessines", 0
str_quads:              db 10, "Faces : ", 0
str_quads_total:        db " dessinees sur ", 0
str_quads_pages:        db " en memoire (", 0
str_quads_end:          db " pages de 4 Kio)", 0
str_mesh_full:          db " PLEIN", 0
str_camera:             db 10, "Camera : x ", 0
str_y:                  db ", y ", 0
str_z:                  db ", z ", 0
str_game:               db 10, "Partie : ", 0
str_new:                db "nouvelle", 0
str_resumed:            db "reprise", 0
str_hide:               db 10, "F3 : masquer ces infos", 0
str_help:               db "ZQSD/WASD : avancer  Fleches/souris : regarder  Espace : sauter  V : voler  Echap : pause", 10
                        db "Clic gauche ou X : casser  Clic droit ou E : poser  1 a 9 : bloc  T : +1 heure", 0
str_help_fly:           db "ZQSD/WASD : avancer  Souris : regarder  Espace/C : haut/bas  V : marcher  Echap : pause", 10
                        db "Clic gauche ou X : casser  Clic droit ou E : poser  1 a 9 : bloc  T : +1 heure", 0
str_target:             db 10, "Vise : ", 0
str_nothing:            db "rien", 0
str_at:                 db " (", 0
str_comma:              db ", ", 0
str_close:              db ")", 0
str_mode:               db 10, "Joueur : ", 0
str_walking:            db "a pied (V : voler)", 0
str_swimming:           db "dans l'eau (V : voler)", 0
str_flying:             db "en vol (V : marcher)", 0
hud_buffer:             times 1024 db 0       ; (infos F3 : environ 450 caractères)
%endif
