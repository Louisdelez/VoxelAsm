; game.asm — cœur du jeu, sans dépendance à la plateforme.
;
;   game_init()
;   eax = game_update(rcx = INPUT, rdx = FRAME)   0 = quitter
;   game_draw(rcx = surface, rdx = FRAME)
;
; Phase 2 : scène d'essai de la couche plateforme. Un bloc se déplace (flèches, Q/D ou A/D) et saute
; (Espace), avec une gravité simple ; nuages animés ; informations de mise au point (F3).
; Positions et vitesses en virgule fixe 16.16 (pixels de la vue).

%define GROUND_Y        280             ; haut du sol
%define BLOCK           32              ; taille du bloc
%define SPEED           160             ; pixels par seconde
%define JUMP_SPEED      330             ; pixels par seconde
%define GRAVITY         900             ; pixels par seconde²

%define SKY_TOP         0x1B3A6B
%define SKY_BOTTOM      0x8CC4E8
%define CLOUD           0xEEF4FA
%define GRASS           0x5DAA45
%define GRASS_DARK      0x478A35
%define DIRT_A          0x7B5433
%define DIRT_B          0x725030
%define SHADOW          0x3F7A30
%define TEXT_SHADOW     0x101418
%define TEXT_COLOR      0xFFFFFF

%ifdef PART_CODE

game_init:
        mov     qword [block_x], ((VIEW_W - BLOCK) / 2) << 16
        mov     qword [block_y], (GROUND_Y - BLOCK) << 16
        mov     qword [vel_y], 0
        mov     byte [on_ground], 1
        mov     byte [show_debug], 1
        ret

game_update:
        mov     r8, rdx                         ; FRAME
        cmp     byte [rcx + IN_PRESSED + KEY_ESC], 0
        jne     .quit
        cmp     byte [rcx + IN_PRESSED + KEY_F3], 0
        je      .move
        xor     byte [show_debug], 1
.move:
        ; direction = droite − gauche
        movzx   eax, byte [rcx + IN_DOWN + KEY_RIGHT]
        or      al, [rcx + IN_DOWN + KEY_STRAFE_RIGHT]
        movzx   edx, byte [rcx + IN_DOWN + KEY_LEFT]
        or      dl, [rcx + IN_DOWN + KEY_STRAFE_LEFT]
        sub     eax, edx
        mov     r9d, [r8 + FR_DT_US]
        mov     r10d, 1000000
        movsxd  rax, eax
        imul    rax, rax, SPEED << 16
        imul    rax, r9
        cqo
        idiv    r10
        add     rax, [block_x]
        test    rax, rax
        jns     .x_min
        xor     eax, eax
.x_min:
        mov     rdx, (VIEW_W - BLOCK) << 16
        cmp     rax, rdx
        jle     .x_max
        mov     rax, rdx
.x_max:
        mov     [block_x], rax

        ; saut (Espace, flèche haut ou W/Z), seulement depuis le sol
        cmp     byte [on_ground], 0
        je      .fall
        mov     al, [rcx + IN_PRESSED + KEY_SPACE]
        or      al, [rcx + IN_PRESSED + KEY_UP]
        or      al, [rcx + IN_PRESSED + KEY_FORWARD]
        jz      .fall
        mov     qword [vel_y], -(JUMP_SPEED << 16)
        mov     byte [on_ground], 0
.fall:
        mov     eax, GRAVITY << 16
        imul    rax, r9
        cqo
        idiv    r10
        add     [vel_y], rax
        mov     rax, [vel_y]
        imul    rax, r9
        cqo
        idiv    r10
        add     rax, [block_y]
        mov     rdx, (GROUND_Y - BLOCK) << 16
        cmp     rax, rdx
        jl      .y_store
        mov     rax, rdx                        ; posé sur le sol
        mov     qword [vel_y], 0
        mov     byte [on_ground], 1
.y_store:
        mov     [block_y], rax
        mov     eax, 1
        ret
.quit:
        xor     eax, eax
        ret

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
; BRECT dx, dy, largeur, hauteur, couleur — rectangle relatif au point (r13d, r14d).
%macro BRECT 5
        mov     rcx, r12
        lea     edx, [r13 + (%1)]
        lea     r8d, [r14 + (%2)]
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

        ; Ciel
        mov     rcx, r12
        xor     edx, edx
        mov     r8d, GROUND_Y
        mov     r9d, SKY_TOP
        mov     dword [rsp + 32], SKY_BOTTOM
        call    draw_vgradient

        ; Nuages : x = (temps / 40 ms + départ) modulo 760 − 80
        lea     rsi, [clouds]
        mov     edi, CLOUD_COUNT
.cloud:
        mov     rax, [rbx + FR_TIME_US]
        xor     edx, edx
        mov     ecx, 40000
        div     rcx
        movzx   ecx, word [rsi]
        add     eax, ecx
        xor     edx, edx
        mov     ecx, 760
        div     ecx
        lea     r13d, [rdx - 80]
        movzx   r14d, word [rsi + 2]
        BRECT   0, 0, 56, 12, CLOUD
        BRECT   12, -8, 28, 8, CLOUD
        add     rsi, 4
        dec     edi
        jnz     .cloud

        ; Sol : herbe puis terre en damier discret
        RECT    0, GROUND_Y, VIEW_W, 6, GRASS
        RECT    0, GROUND_Y + 6, VIEW_W, 2, GRASS_DARK
        mov     r14d, GROUND_Y + 8
.dirt_row:
        xor     r13d, r13d
.dirt_col:
        mov     eax, r13d
        mov     ecx, r14d
        shr     eax, 4
        shr     ecx, 4
        add     eax, ecx
        mov     r15d, DIRT_A
        mov     ecx, DIRT_B
        test    eax, 1
        cmovnz  r15d, ecx
        RECT    r13d, r14d, 16, 16, r15d
        add     r13d, 16
        cmp     r13d, VIEW_W
        jb      .dirt_col
        add     r14d, 16
        cmp     r14d, VIEW_H
        jb      .dirt_row

        ; Bloc : position entière
        mov     rax, [block_x]
        sar     rax, 16
        mov     r13d, eax
        mov     rax, [block_y]
        sar     rax, 16
        mov     r14d, eax

        ; Ombre au sol, plus étroite quand le bloc est haut
        mov     eax, GROUND_Y - BLOCK
        sub     eax, r14d                       ; hauteur au-dessus du sol
        shr     eax, 2
        mov     r15d, BLOCK
        sub     r15d, eax
        cmp     r15d, 8
        jge     .shadow
        mov     r15d, 8
.shadow:
        mov     eax, BLOCK
        sub     eax, r15d
        shr     eax, 1
        lea     esi, [r13 + rax]
        RECT    esi, GROUND_Y, r15d, 3, SHADOW

        ; Bloc de pierre (couleurs propres au jeu)
        BRECT   0, 0, BLOCK, BLOCK, 0x2B2F36    ; contour
        BRECT   2, 2, BLOCK - 4, BLOCK - 4, 0x8E99A6
        BRECT   2, 2, BLOCK - 4, 6, 0xB9C3CE    ; face éclairée
        BRECT   BLOCK - 8, 8, 6, BLOCK - 10, 0x6D7783
        BRECT   8, 14, 4, 4, 0x7C8794
        BRECT   16, 21, 5, 3, 0x7C8794
        BRECT   6, 24, 3, 3, 0xA3ADB9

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
        mov     r15, rax                        ; fin de la chaîne
        mov     rax, [rbx + FR_TIME_US]
        xor     edx, edx
        mov     ecx, 1000000
        div     rcx
        mov     ecx, eax                        ; secondes
        mov     rax, r15
        APPEND_U32 ecx
        APPEND_STR str_seconds
        APPEND_STR str_block
        APPEND_U32 r13d
        APPEND_STR str_comma
        APPEND_U32 r14d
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
        align   8
block_x:                dq 0
block_y:                dq 0
vel_y:                  dq 0
on_ground:              db 0
show_debug:             db 0

; Nuages : (départ, hauteur)
        align   2
clouds:                 dw 0, 120, 260, 165, 520, 100
CLOUD_COUNT             equ ($ - clouds) / 4

str_title:              db "VoxelAsm", 0
str_fps:                db "Images/s : ", 0
str_time:               db 10, "Temps : ", 0
str_seconds:            db " s", 0
str_block:              db 10, "Bloc : x ", 0
str_comma:              db ", y ", 0
str_hide:               db 10, "F3 : masquer ces infos", 0
str_help:               db "Fleches ou Q/D : bouger   Espace : sauter   F3 : infos   Echap : quitter", 0
hud_buffer:             times 256 db 0
%endif
