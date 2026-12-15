; game.asm — cœur du jeu, sans dépendance à la plateforme (hormis platform_alloc, via raster_init).
;
;   eax = game_init()                             1 = prêt, 0 = mémoire insuffisante
;   eax = game_update(rcx = INPUT, rdx = FRAME)   GAME_CONTINUE, GAME_EXIT, GAME_SHUTDOWN, GAME_REBOOT
;   game_draw(rcx = surface, rdx = FRAME)
;   eax = game_save(rcx = tampon de SAVE_MAX octets)   taille écrite
;   eax = game_load(rcx = données, edx = taille)        1 = partie reprise, 0 = données refusées
;
; Phase 4 : scène d'essai du rendu 3D logiciel texturé. Un sol d'herbe, un bloc d'herbe qui tourne au
; centre, un anneau de blocs en orbite (un par matière), un arbre, un mur, un bassin et des marches ;
; caméra libre (déplacement au clavier, regard aux flèches ou à la souris) ; infos de mise au point (F3) ;
; menu pause (Échap).
; Unités : 1 = un bloc. Angles en radians.

%define TILE_COUNT      16              ; sol : 16 × 16 cases de 2 × 2 blocs
%define TILE_VERTS      (TILE_COUNT + 1)
%define RING_COUNT      8

%define SKY_TOP         0x1B3A6B
%define SKY_BOTTOM      0x9CCDEB
%define GROUND_SHADE    232             ; luminosité du sol (face vers le haut, voir draw_cube)

; Blocs : textures du dessus, des côtés, du dessous (table block_textures)
%define B_GRASS         0
%define B_DIRT          1
%define B_STONE         2
%define B_SAND          3
%define B_LOG           4
%define B_LEAVES        5
%define B_PLANKS        6
%define B_COBBLE        7
%define B_BRICK         8
%define B_WATER         9
%define SCENERY_END     -128            ; fin de la liste du décor
%define TEXT_SHADOW     0x101418
%define TEXT_COLOR      0xFFFFFF
%define PANEL           0x1A2230
%define PANEL_BORDER    0x8E99A6

; Sauvegarde : « VXAS », version, caméra, temps de l'animation.
%define SAVE_MAGIC      'VXAS'
%define SAVE_VERSION    2
%define SV_MAGIC        0               ; u32
%define SV_VERSION      4               ; u32
%define SV_FLOATS       8               ; 6 flottants : x, y, z, lacet, tangage, temps
%define SV_FLOAT_COUNT  6
%define SV_SHOW_DEBUG   32              ; u8
%define SV_SIZE         40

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

; HSUM3 xmm : xmm[0] = x + y + z (utilise xmm2, xmm3)
%macro HSUM3 1
        movaps  xmm2, %1
        shufps  xmm2, xmm2, 0x55
        movaps  xmm3, %1
        shufps  xmm3, xmm3, 0xAA
        addss   %1, xmm2
        addss   %1, xmm3
%endmacro

; MODEL_MUL m : m_model = m × m_model
%macro MODEL_MUL 1
        lea     rcx, [m_model]
        lea     rdx, [%1]
        lea     r8, [m_model]
        call    mat4_mul
%endmacro

; CUBE_VERTEX n, k : sommet n du triangle `tri` = coin k (0…3) de la face r14d (rdi = ses coins)
%macro CUBE_VERTEX 2
        movzx   eax, byte [rdi + %2]
        shl     eax, 4
        lea     rcx, [cube_clip]
        movups  xmm0, [rcx + rax]
        movups  [tri + %1*CV_SIZE + CV_X], xmm0
        mov     eax, r14d
        shl     eax, 5                          ; 4 coins × (u, v)
        lea     rcx, [face_uv]
        movq    xmm0, [rcx + rax + %2*8]
        movq    [tri + %1*CV_SIZE + CV_U], xmm0
%endmacro

; GROUND_VERTEX n, gx, gz : sommet n du triangle `tri` = point (gx, gz) de la grille du sol
; (registres 32 bits autres que r8d, r9d, ecx ; utilise eax, ecx, r8, r9, xmm0)
%macro GROUND_VERTEX 3
        mov     r8d, %2
        mov     r9d, %3
        imul    eax, r9d, TILE_VERTS
        add     eax, r8d
        shl     eax, 4
        lea     rcx, [ground_clip]
        movups  xmm0, [rcx + rax]
        movups  [tri + %1*CV_SIZE + CV_X], xmm0
        cvtsi2ss xmm0, r8d
        mulss   xmm0, [ground_uv]
        movss   [tri + %1*CV_SIZE + CV_U], xmm0
        cvtsi2ss xmm0, r9d
        mulss   xmm0, [ground_uv]
        movss   [tri + %1*CV_SIZE + CV_V], xmm0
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
        mov     eax, [cam_start]
        mov     [cam_x], eax
        mov     eax, [cam_start + 4]
        mov     [cam_y], eax
        mov     eax, [cam_start + 8]
        mov     [cam_z], eax
        mov     dword [cam_yaw], 0
        mov     eax, [pitch_start]
        mov     [cam_pitch], eax
        mov     dword [game_time], 0
        mov     byte [show_debug], 1
        mov     byte [paused], 0
        mov     byte [resumed], 0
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
        mov     eax, SV_SIZE
        ret

game_load:
        cmp     edx, SV_SIZE
        jne     .reject
        cmp     dword [rcx + SV_MAGIC], SAVE_MAGIC
        jne     .reject
        cmp     dword [rcx + SV_VERSION], SAVE_VERSION
        jne     .reject                         ; ancienne version : nouvelle partie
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
        mov     byte [resumed], 1
        mov     eax, 1
        ret
.reject:
        xor     eax, eax
        ret

; --- Mise à jour ----------------------------------------------------------------------------

game_update:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     rbx, rcx                        ; INPUT
        mov     rsi, rdx                        ; FRAME
        cmp     byte [paused], 0
        jne     .pause_menu
        cmp     byte [rbx + IN_PRESSED + KEY_ESC], 0
        je      .playing
        mov     byte [paused], 1
        jmp     .continue
.pause_menu:                                    ; en pause : le monde est figé
        mov     al, [rbx + IN_PRESSED + KEY_ESC]
        or      al, [rbx + IN_PRESSED + KEY_ENTER]
        jz      .menu_keys
        mov     byte [paused], 0
.menu_keys:
        movzx   edx, word [rbx + IN_CHAR]
        mov     eax, GAME_SHUTDOWN
        cmp     edx, 'e'
        je      .return
        mov     eax, GAME_REBOOT
        cmp     edx, 'r'
        je      .return
        mov     eax, GAME_EXIT
        cmp     edx, 'f'
        je      .return
        jmp     .continue

.playing:
        cmp     byte [rbx + IN_PRESSED + KEY_F3], 0
        je      .time
        xor     byte [show_debug], 1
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
        mulss   xmm1, [mouse_sens]
        subss   xmm0, xmm1
        movss   [cam_yaw], xmm0
        AXIS    xmm0, KEY_UP, KEY_DOWN
        mulss   xmm0, [turn_speed]
        mulss   xmm0, [dt]
        addss   xmm0, [cam_pitch]
        cvtsi2ss xmm1, dword [rbx + IN_MOUSE_DY]
        mulss   xmm1, [mouse_sens]
        subss   xmm0, xmm1
        FCLAMP  xmm0, [pitch_min], [pitch_max]
        movss   [cam_pitch], xmm0

        ; Déplacement dans le plan horizontal, selon le lacet :
        ;   avant = (−sin, 0, −cos), droite = (cos, 0, −sin)
        movss   xmm0, [cam_yaw]
        call    sincos
        movss   [yaw_sin], xmm0
        movss   [yaw_cos], xmm1
        movss   xmm5, [move_speed]
        mulss   xmm5, [dt]                      ; distance de cette image
        AXIS    xmm2, KEY_FORWARD, KEY_BACK     ; f
        AXIS    xmm3, KEY_STRAFE_RIGHT, KEY_STRAFE_LEFT ; s
        ; x += (cos·s − sin·f) × d
        movss   xmm0, [yaw_cos]
        mulss   xmm0, xmm3
        movss   xmm1, [yaw_sin]
        mulss   xmm1, xmm2
        subss   xmm0, xmm1
        mulss   xmm0, xmm5
        addss   xmm0, [cam_x]
        movss   [cam_x], xmm0
        ; z −= (cos·f + sin·s) × d
        movss   xmm0, [yaw_cos]
        mulss   xmm0, xmm2
        movss   xmm1, [yaw_sin]
        mulss   xmm1, xmm3
        addss   xmm0, xmm1
        mulss   xmm0, xmm5
        movss   xmm1, [cam_z]
        subss   xmm1, xmm0
        movss   [cam_z], xmm1
        ; y += (Espace − C) × d
        AXIS    xmm0, KEY_SPACE, KEY_DESCEND
        mulss   xmm0, xmm5
        addss   xmm0, [cam_y]
        movss   [cam_y], xmm0
.continue:
        mov     eax, GAME_CONTINUE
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

        ; Ciel, puis la scène par-dessus
        mov     rcx, r12
        xor     edx, edx
        mov     r8d, VIEW_H
        mov     r9d, SKY_TOP
        mov     dword [rsp + 32], SKY_BOTTOM
        call    draw_vgradient
        mov     rcx, r12
        call    raster_begin

        ; Vue = Rx(−tangage) × Ry(−lacet) × T(−position) ; vue-projection = P × vue
        lea     rcx, [m_a]
        movss   xmm1, [cam_x]
        xorps   xmm1, [sign_bit]
        movss   xmm2, [cam_y]
        xorps   xmm2, [sign_bit]
        movss   xmm3, [cam_z]
        xorps   xmm3, [sign_bit]
        call    mat4_translation
        lea     rcx, [m_b]
        movss   xmm1, [cam_yaw]
        xorps   xmm1, [sign_bit]
        call    mat4_rotation_y
        lea     rcx, [m_view]
        lea     rdx, [m_b]
        lea     r8, [m_a]
        call    mat4_mul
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

        call    draw_ground

        ; Cube central : T(0, 1.5, 0) × Ry(t) × Rx(0.7 t) × S(1.6)
        lea     rcx, [m_model]
        movss   xmm1, [center_size]
        call    mat4_scale
        lea     rcx, [m_a]
        movss   xmm1, [game_time]
        mulss   xmm1, [center_tilt_speed]
        call    mat4_rotation_x
        MODEL_MUL m_a
        lea     rcx, [m_a]
        movss   xmm1, [game_time]
        call    mat4_rotation_y
        MODEL_MUL m_a
        lea     rcx, [m_a]
        xorps   xmm1, xmm1
        movss   xmm2, [center_height]
        xorps   xmm3, xmm3
        call    mat4_translation
        MODEL_MUL m_a
        lea     rcx, [m_model]
        mov     edx, B_GRASS
        call    draw_cube

        ; Anneau : cube k à l'angle t·vitesse + k·π/4, rayon 6, tournant sur lui-même
        xor     r13d, r13d
.ring:
        cvtsi2ss xmm0, r13d
        mulss   xmm0, [quarter_pi]
        movss   xmm1, [game_time]
        mulss   xmm1, [ring_speed]
        addss   xmm0, xmm1
        call    sincos
        mulss   xmm0, [ring_radius]
        mulss   xmm1, [ring_radius]
        movss   [ring_z], xmm0
        movss   [ring_x], xmm1
        lea     rcx, [m_model]
        cvtsi2ss xmm1, r13d
        movss   xmm0, [game_time]
        mulss   xmm0, [ring_spin]
        addss   xmm1, xmm0
        call    mat4_rotation_y
        lea     rcx, [m_a]
        movss   xmm1, [ring_x]
        movss   xmm2, [ring_height]
        movss   xmm3, [ring_z]
        call    mat4_translation
        MODEL_MUL m_a
        lea     rcx, [m_model]
        lea     edx, [r13 + B_DIRT]             ; une matière par cube
        call    draw_cube
        inc     r13d
        cmp     r13d, RING_COUNT
        jb      .ring

        ; Décor fixe : blocs entiers posés sur le sol (le bloc (x, y, z) occupe x…x+1, y…y+1, z…z+1)
        lea     r14, [scenery]
.scenery:
        movsx   eax, byte [r14]
        cmp     eax, SCENERY_END
        je      .scenery_done
        cvtsi2ss xmm1, eax
        addss   xmm1, [half]
        movsx   eax, byte [r14 + 1]
        cvtsi2ss xmm2, eax
        addss   xmm2, [half]
        movsx   eax, byte [r14 + 2]
        cvtsi2ss xmm3, eax
        addss   xmm3, [half]
        lea     rcx, [m_model]
        call    mat4_translation
        lea     rcx, [m_model]
        movzx   edx, byte [r14 + 3]
        call    draw_cube
        add     r14, 4
        jmp     .scenery
.scenery_done:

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
        APPEND_STR str_camera
        cvtss2si ecx, [cam_x]
        APPEND_I32 ecx
        APPEND_STR str_y
        cvtss2si ecx, [cam_y]
        APPEND_I32 ecx
        APPEND_STR str_z
        cvtss2si ecx, [cam_z]
        APPEND_I32 ecx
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
        mov     edx, VIEW_H - 12
        lea     r8, [str_help]
        mov     r9d, 1
        call    hud_print

        ; Menu pause : scène assombrie, panneau au centre
        cmp     byte [paused], 0
        je      .done
        mov     rcx, r12
        call    draw_dim
        RECT    150, 96, 340, 156, PANEL_BORDER
        RECT    152, 98, 336, 152, PANEL
        mov     ecx, 290
        mov     edx, 110
        lea     r8, [str_pause]
        mov     r9d, 2
        call    hud_print
        mov     ecx, 172
        mov     edx, 146
        lea     r8, [str_pause_menu]
        mov     r9d, 1
        call    hud_print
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

; draw_cube(rcx = matrice du modèle, edx = bloc B_…) : cube unité (−0.5…0.5) transformé, texture de
; la face selon le bloc, éclairée selon l'orientation de la face (lumière directionnelle + ambiante).
draw_cube:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 32
        mov     r12, rcx
        lea     r13, [block_textures]
        lea     r13, [r13 + rdx*4]              ; textures du bloc : dessus, côtés, dessous
        lea     rcx, [m_mvp]
        lea     rdx, [m_vp]
        mov     r8, r12
        call    mat4_mul
        xor     ebx, ebx                        ; les 8 coins dans l'espace de projection
.corner:
        mov     eax, ebx
        shl     eax, 4
        lea     rcx, [cube_clip]
        add     rcx, rax
        lea     r8, [cube_corners]
        add     r8, rax
        lea     rdx, [m_mvp]
        call    mat4_mul_vec4
        inc     ebx
        cmp     ebx, 8
        jb      .corner

        xor     r14d, r14d                      ; face
.face:
        ; normale dans le monde (w = 0 : sans translation), puis éclairage
        mov     eax, r14d
        shl     eax, 4
        lea     r8, [cube_normals]
        add     r8, rax
        lea     rcx, [normal_world]
        mov     rdx, r12
        call    mat4_mul_vec4
        movups  xmm0, [normal_world]
        lea     rcx, [light_dir]
        movups  xmm4, [rcx]
        mulps   xmm4, xmm0                      ; n · lumière (composantes)
        mulps   xmm0, xmm0                      ; |n|² (composantes)
        HSUM3   xmm0
        sqrtss  xmm0, xmm0
        HSUM3   xmm4
        divss   xmm4, xmm0
        xorps   xmm1, xmm1
        maxss   xmm4, xmm1
        mulss   xmm4, [diffuse]
        addss   xmm4, [ambient]
        mulss   xmm4, [f256]
        cvttss2si r15d, xmm4                    ; luminosité 0…256
        ; texture de la face
        lea     rax, [face_slot]
        movzx   eax, byte [rax + r14]
        movzx   ecx, byte [r13 + rax]
        call    tex_address
        mov     rsi, rax
        ; deux triangles : (a, b, c) et (a, c, d)
        lea     rdi, [cube_faces]
        lea     rdi, [rdi + r14*4]
        CUBE_VERTEX 0, 0
        CUBE_VERTEX 1, 1
        CUBE_VERTEX 2, 2
        lea     rcx, [tri]
        mov     rdx, rsi
        mov     r8d, r15d
        call    raster_triangle
        CUBE_VERTEX 1, 2
        CUBE_VERTEX 2, 3
        lea     rcx, [tri]
        mov     rdx, rsi
        mov     r8d, r15d
        call    raster_triangle
        inc     r14d
        cmp     r14d, 6
        jb      .face
        add     rsp, 32
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; draw_ground() : damier de TILE_COUNT² cases de 2 × 2 au niveau y = 0, centré sur l'origine.
draw_ground:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        ; sommets de la grille dans l'espace de projection
        xor     r13d, r13d                      ; gz
        lea     rbx, [ground_clip]
.vrow:
        xor     r12d, r12d                      ; gx
.vcol:
        cvtsi2ss xmm0, r12d
        mulss   xmm0, [tile_size]
        addss   xmm0, [ground_min]
        movss   [point + 0], xmm0
        mov     dword [point + 4], 0
        cvtsi2ss xmm0, r13d
        mulss   xmm0, [tile_size]
        addss   xmm0, [ground_min]
        movss   [point + 8], xmm0
        mov     dword [point + 12], 0x3F800000  ; w = 1
        mov     rcx, rbx
        lea     rdx, [m_vp]
        lea     r8, [point]
        call    mat4_mul_vec4
        add     rbx, 16
        inc     r12d
        cmp     r12d, TILE_VERTS
        jb      .vcol
        inc     r13d
        cmp     r13d, TILE_VERTS
        jb      .vrow

        ; cases : a = (gx, gz), b = (gx, gz+1), c = (gx+1, gz+1), d = (gx+1, gz) — sens direct vu d'en haut
        mov     ecx, TEX_GRASS_TOP
        call    tex_address
        mov     rsi, rax
        xor     r13d, r13d
.trow:
        xor     r12d, r12d
.tcol:
        GROUND_VERTEX 0, r12d, r13d             ; a
        lea     eax, [r13 + 1]
        GROUND_VERTEX 1, r12d, eax              ; b
        lea     eax, [r12 + 1]
        lea     edx, [r13 + 1]
        GROUND_VERTEX 2, eax, edx               ; c
        lea     rcx, [tri]
        mov     rdx, rsi
        mov     r8d, GROUND_SHADE
        call    raster_triangle
        lea     eax, [r12 + 1]
        lea     edx, [r13 + 1]
        GROUND_VERTEX 1, eax, edx               ; c
        lea     eax, [r12 + 1]
        GROUND_VERTEX 2, eax, r13d              ; d
        lea     rcx, [tri]
        mov     rdx, rsi
        mov     r8d, GROUND_SHADE
        call    raster_triangle
        inc     r12d
        cmp     r12d, TILE_COUNT
        jb      .tcol
        inc     r13d
        cmp     r13d, TILE_COUNT
        jb      .trow
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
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
m_model:                times 16 dd 0
m_mvp:                  times 16 dd 0
normal_world:           times 4 dd 0
point:                  times 4 dd 0
light_dir:              dd 0.4240, 0.8480, 0.3180, 0.0   ; (0.4, 0.8, 0.3) normalisé
        align   16
sign_bit:               dd 0x80000000, 0, 0, 0          ; (xorps : 16 octets alignés)

; Cube unité : coin i = (bit 0 → x, bit 1 → y, bit 2 → z), −0.5 ou +0.5, w = 1
cube_corners:
%assign i 0
%rep 8
  %if i & 1
        dd 0.5
  %else
        dd -0.5
  %endif
  %if i & 2
        dd 0.5
  %else
        dd -0.5
  %endif
  %if i & 4
        dd 0.5
  %else
        dd -0.5
  %endif
        dd 1.0
  %assign i i+1
%endrep
cube_normals:           dd 1.0, 0.0, 0.0, 0.0,   -1.0, 0.0, 0.0, 0.0
                        dd 0.0, 1.0, 0.0, 0.0,   0.0, -1.0, 0.0, 0.0
                        dd 0.0, 0.0, 1.0, 0.0,   0.0, 0.0, -1.0, 0.0
; Faces (+X, −X, +Y, −Y, +Z, −Z) : coins dans le sens direct vus de l'extérieur
cube_faces:             db 1, 3, 7, 5,  0, 4, 6, 2,  2, 6, 7, 3,  0, 1, 5, 4,  4, 5, 7, 6,  0, 2, 3, 1
; Texture de chaque face parmi celles du bloc : 0 dessus, 1 côtés, 2 dessous
face_slot:              db 1, 1, 0, 2, 1, 1
; Coordonnées de texture (u, v) des coins de chaque face, dans l'ordre de cube_faces. Faces latérales :
; v = 0 en haut, u vers la droite vu de l'extérieur ; légèrement en retrait des bords (0.02) pour
; qu'un arrondi ne prenne jamais la colonne d'en face de la texture.
%define T0 0.02
%define T1 15.98
        align   16
face_uv:                dd T1,T1, T1,T0, T0,T0, T0,T1       ; +X
                        dd T0,T1, T1,T1, T1,T0, T0,T0       ; −X
                        dd T0,T0, T0,T1, T1,T1, T1,T0       ; +Y
                        dd T0,T0, T1,T0, T1,T1, T0,T1       ; −Y
                        dd T0,T1, T1,T1, T1,T0, T0,T0       ; +Z
                        dd T1,T1, T1,T0, T0,T0, T0,T1       ; −Z
; Textures de chaque bloc : dessus, côtés, dessous (et un octet de remplissage)
block_textures:         db TEX_GRASS_TOP, TEX_GRASS_SIDE, TEX_DIRT, 0        ; B_GRASS
                        db TEX_DIRT, TEX_DIRT, TEX_DIRT, 0                   ; B_DIRT
                        db TEX_STONE, TEX_STONE, TEX_STONE, 0                ; B_STONE
                        db TEX_SAND, TEX_SAND, TEX_SAND, 0                   ; B_SAND
                        db TEX_LOG_TOP, TEX_LOG_SIDE, TEX_LOG_TOP, 0         ; B_LOG
                        db TEX_LEAVES, TEX_LEAVES, TEX_LEAVES, 0             ; B_LEAVES
                        db TEX_PLANKS, TEX_PLANKS, TEX_PLANKS, 0             ; B_PLANKS
                        db TEX_COBBLE, TEX_COBBLE, TEX_COBBLE, 0             ; B_COBBLE
                        db TEX_BRICK, TEX_BRICK, TEX_BRICK, 0                ; B_BRICK
                        db TEX_WATER, TEX_WATER, TEX_WATER, 0                ; B_WATER
; Décor : x, y, z, bloc ; terminé par SCENERY_END
scenery:
        db -8, 0, -6, B_LOG,  -8, 1, -6, B_LOG,  -8, 2, -6, B_LOG,  -8, 3, -6, B_LOG       ; arbre
%assign lz -7
%rep 3
  %assign lx -9
  %rep 3
    %if !(lx == -8 && lz == -6)
        db lx, 3, lz, B_LEAVES
    %endif
        db lx, 4, lz, B_LEAVES
    %assign lx lx+1
  %endrep
  %assign lz lz+1
%endrep
        db -8, 5, -6, B_LEAVES,  -9, 5, -6, B_LEAVES,  -7, 5, -6, B_LEAVES
        db -8, 5, -7, B_LEAVES,  -8, 5, -5, B_LEAVES
        db 4, 0, -9, B_BRICK,  5, 0, -9, B_BRICK,  6, 0, -9, B_BRICK                       ; mur
        db 4, 1, -9, B_BRICK,  5, 1, -9, B_BRICK,  6, 1, -9, B_BRICK
        db 6, 0, 5, B_WATER,  7, 0, 5, B_WATER,  8, 0, 5, B_WATER                         ; bassin
        db 6, 0, 6, B_WATER,  7, 0, 6, B_WATER,  8, 0, 6, B_WATER
        db 5, 0, 5, B_SAND,  5, 0, 6, B_SAND
        db -7, 0, 6, B_STONE,  -6, 0, 6, B_COBBLE,  -6, 1, 6, B_COBBLE                    ; marches
        db -5, 0, 6, B_PLANKS,  -5, 1, 6, B_PLANKS,  -5, 2, 6, B_PLANKS
        db SCENERY_END
        align   16
        align   16
cube_clip:              times 8 * 4 dd 0
tri:                    times 3 * CV_SIZE db 0
ground_clip:            times TILE_VERTS * TILE_VERTS * 4 dd 0


; Caméra et temps : cam_x … game_time se suivent (sauvegarde)
cam_x:                  dd 0.0
cam_y:                  dd 0.0
cam_z:                  dd 0.0
cam_yaw:                dd 0.0
cam_pitch:              dd 0.0
game_time:              dd 0.0
dt:                     dd 0.0
yaw_sin:                dd 0.0
yaw_cos:                dd 0.0
ring_x:                 dd 0.0
ring_z:                 dd 0.0

; Réglages
cam_start:              dd 0.0, 2.5, 8.0
pitch_start:            dd -0.18
proj_f:                 dd 1.4281480            ; 1 / tan(35°) : champ vertical de 70°
aspect:                 dd 1.7777778            ; 640 / 360
micro:                  dd 0.000001
turn_speed:             dd 1.8                  ; radians par seconde
mouse_sens:             dd 0.004                ; radians par 1/8 mm
move_speed:             dd 4.0                  ; blocs par seconde
pitch_min:              dd -1.5
pitch_max:              dd 1.5
save_min:               dd -100000.0
save_max:               dd 100000.0
ambient:                dd 0.35
diffuse:                dd 0.65
f256:                   dd 256.0
center_size:            dd 1.6
center_height:          dd 1.5
center_tilt_speed:      dd 0.7
quarter_pi:             dd 0.78539816
ring_speed:             dd 0.25
ring_spin:              dd 1.3
ring_radius:            dd 6.0
ring_height:            dd 0.5
tile_size:              dd 2.0
ground_uv:              dd 32.0                 ; pixels de texture par case (2 blocs × 16)
half:                   dd 0.5
ground_min:             dd -16.0

show_debug:             db 0
paused:                 db 0
resumed:                db 0                    ; 1 = partie reprise depuis une sauvegarde

str_title:              db "VoxelAsm", 0
str_fps:                db "Images/s : ", 0
str_time:               db 10, "Temps : ", 0
str_seconds:            db " s", 0
str_work:               db "   Dessin : ", 0
str_ms:                 db " ms", 0
str_tris:               db 10, "Triangles : ", 0
str_tris_drawn:         db " dessines, ", 0
str_tris_culled:        db " elimines, ", 0
str_tris_clipped:       db " decoupes", 0
str_camera:             db 10, "Camera : x ", 0
str_y:                  db ", y ", 0
str_z:                  db ", z ", 0
str_game:               db 10, "Partie : ", 0
str_new:                db "nouvelle", 0
str_resumed:            db "reprise", 0
str_hide:               db 10, "F3 : masquer ces infos", 0
str_help:               db "ZQSD/WASD : avancer  Fleches/souris : regarder  Espace/C : monter/descendre  Echap : pause", 0
str_pause:              db "Pause", 0
str_pause_menu:         db "Entree ou Echap : reprendre", 10
                        db "E : eteindre la machine", 10
                        db "R : redemarrer", 10
                        db "F : revenir au firmware", 10, 10
                        db "La partie est sauvegardee en quittant.", 0
hud_buffer:             times 256 db 0
%endif
