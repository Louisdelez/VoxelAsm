; player.asm — physique du joueur : boîte de collision, gravité, saut, nage, modes marche et vol.
;
;   player_place()                 place le joueur d'après la caméra (cam_x, cam_y, cam_z) : au démarrage
;   player_update(rcx = INPUT)     une image de déplacement (durée : dt), puis met la caméra à jour
;
; Le joueur est une boîte de 0,6 × 1,8 × 0,6 blocs ; ses yeux (la caméra) sont à 1,62 au-dessus des pieds.
; Sa position est gardée en double précision : à 100 000 blocs de l'origine, un flottant simple ne
; distingue plus que des 1/128 de bloc, trop peu pour poser la boîte exactement contre un bloc.
;
; Collisions : le déplacement de l'image est découpé en pas de moins de 0,4 bloc ; à chaque pas, on avance
; sur x, puis z, puis y, et si la boîte touche un bloc plein on la recolle contre lui (seule la tranche de
; blocs nouvellement atteinte peut être en cause : la boîte était libre avant le pas).
; Sont pleins : tous les blocs sauf l'air et l'eau ; sous le monde (y < 0) ; les colonnes pas encore
; générées (on n'y entre pas, on n'y tombe pas). Au-dessus du monde, c'est de l'air.
;
; Modes : marche (gravité, saut à Espace) et vol (Espace et C montent et descendent) ; V passe de l'un à
; l'autre. Dans l'eau (bas du corps dans un bloc d'eau) : chute lente, Espace fait remonter, et contre un
; bord, Espace fait sauter hors de l'eau.

%define PLAYER_MAX_STEPS 64

%ifdef PART_CODE

; DFLOOR r32, xmm : r32 = ⌊xmm⌋ (double ; |xmm| < 2³¹) ; utilise xmm5.
%macro DFLOOR 2
        cvttsd2si %1, %2
        cvtsi2sd xmm5, %1
        comisd  %2, xmm5
        jae     %%done
        dec     %1                              ; négatif non entier : la troncature a arrondi vers le haut
%%done:
%endmacro

; eax = block_solid(ecx = x, edx = y, r8d = z) : 1 si le bloc arrête le joueur (voir plus haut).
block_solid:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     ebx, ecx
        mov     esi, edx
        mov     edi, r8d
        test    esi, esi
        js      .solid                          ; sous le monde
        cmp     esi, WORLD_Y
        jge     .free                           ; au-dessus
        mov     ecx, ebx
        sar     ecx, CHUNK_SHIFT
        mov     edx, edi
        sar     edx, CHUNK_SHIFT
        call    column_state
        test    al, COL_GENERATED
        jz      .solid                          ; pas encore générée
        mov     ecx, ebx
        mov     edx, esi
        mov     r8d, edi
        call    world_get
        test    eax, eax
        jz      .free
        cmp     eax, BLOCK_WATER
        je      .free
        cmp     eax, BLOCK_TORCH
        je      .free
.solid:
        mov     eax, 1
        jmp     .done
.free:
        xor     eax, eax
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; box_range() : blocs touchés par la boîte du joueur, de box_lo à box_hi (inclus) sur chaque axe.
; Une boîte posée exactement contre un bloc ne le touche pas (marge de 10⁻⁶ bloc).
box_range:
        lea     r8, [pl_pos]
        lea     r9, [lo_off]
        lea     r10, [hi_off]
        lea     r11, [box_lo]
        xor     edx, edx                        ; axe
.axis:
        movsd   xmm0, [r8 + rdx*8]
        addsd   xmm0, [r9 + rdx*8]
        addsd   xmm0, [box_eps]
        DFLOOR  eax, xmm0
        mov     [r11 + rdx*4], eax
        movsd   xmm0, [r8 + rdx*8]
        addsd   xmm0, [r10 + rdx*8]
        subsd   xmm0, [box_eps]
        DFLOOR  eax, xmm0
        mov     [r11 + rdx*4 + 12], eax         ; box_hi suit box_lo
        inc     edx
        cmp     edx, 3
        jb      .axis
        ret

; eax = box_blocked() : 1 si la boîte du joueur touche un bloc plein.
box_blocked:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        call    box_range
        mov     ebx, [box_lo]
.x:
        mov     esi, [box_lo + 4]
.y:
        mov     edi, [box_lo + 8]
.z:
        mov     ecx, ebx
        mov     edx, esi
        mov     r8d, edi
        call    block_solid
        test    eax, eax
        jnz     .done
        inc     edi
        cmp     edi, [box_hi + 8]
        jle     .z
        inc     esi
        cmp     esi, [box_hi + 4]
        jle     .y
        inc     ebx
        cmp     ebx, [box_hi]
        jle     .x
        xor     eax, eax
.done:
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = move_axis(ecx = axe 0/1/2, xmm0 = déplacement) : avance la boîte ; 1 si un bloc l'a arrêtée
; (elle est alors recollée contre lui).
move_axis:
        push    rbx
        sub     rsp, 48
        mov     ebx, ecx
        movsd   [rsp + 32], xmm0
        lea     rax, [pl_pos]
        movsd   xmm1, [rax + rbx*8]
        addsd   xmm1, xmm0
        movsd   [rax + rbx*8], xmm1
        call    box_blocked
        test    eax, eax
        jz      .done
        movsd   xmm0, [rsp + 32]
        xorpd   xmm1, xmm1
        comisd  xmm0, xmm1
        ja      .positive
        lea     rcx, [box_lo]                   ; en reculant : contre la face haute du bloc touché
        mov     edx, [rcx + rbx*4]
        inc     edx
        cvtsi2sd xmm0, edx
        lea     rcx, [lo_off]
        subsd   xmm0, [rcx + rbx*8]
        jmp     .store
.positive:
        lea     rcx, [box_hi]                   ; en avançant : contre sa face basse
        cvtsi2sd xmm0, dword [rcx + rbx*4]
        lea     rcx, [hi_off]
        subsd   xmm0, [rcx + rbx*8]
.store:
        lea     rax, [pl_pos]
        movsd   [rax + rbx*8], xmm0
        mov     eax, 1
.done:
        add     rsp, 48
        pop     rbx
        ret

; player_unstuck() : si la boîte est dans un bloc plein (sauvegarde, point de départ), la monte bloc par bloc
; jusqu'à un endroit libre.
player_unstuck:
        push    rbx
        sub     rsp, 32
        mov     ebx, WORLD_Y + 4
.try:
        call    box_blocked
        test    eax, eax
        jz      .done
        movsd   xmm0, [pl_pos + 8]
        DFLOOR  eax, xmm0
        inc     eax
        cvtsi2sd xmm0, eax
        movsd   [pl_pos + 8], xmm0
        mov     qword [pl_vy], 0
        dec     ebx
        jnz     .try
.done:
        add     rsp, 32
        pop     rbx
        ret

; player_camera() : caméra aux yeux du joueur.
player_camera:
        cvtsd2ss xmm0, [pl_pos]
        movss   [cam_x], xmm0
        movsd   xmm0, [pl_pos + 8]
        addsd   xmm0, [eye_height]
        cvtsd2ss xmm0, xmm0
        movss   [cam_y], xmm0
        cvtsd2ss xmm0, [pl_pos + 16]
        movss   [cam_z], xmm0
        ret

player_place:
        sub     rsp, 40
        cvtss2sd xmm0, [cam_x]
        movsd   [pl_pos], xmm0
        cvtss2sd xmm0, [cam_y]
        subsd   xmm0, [eye_height]
        movsd   [pl_pos + 8], xmm0
        cvtss2sd xmm0, [cam_z]
        movsd   [pl_pos + 16], xmm0
        mov     qword [pl_vy], 0
        mov     byte [pl_ground], 0
        mov     byte [pl_wall], 0
        call    player_unstuck
        call    player_camera
        add     rsp, 40
        ret

; DAXIS xmm, touche +, touche − : xmm = (tenue +) − (tenue −), en double ; rbx = INPUT
%macro DAXIS 3
        movzx   eax, byte [rbx + IN_DOWN + %2]
        movzx   ecx, byte [rbx + IN_DOWN + %3]
        sub     eax, ecx
        cvtsi2sd %1, eax
%endmacro

player_update:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     rbx, rcx                        ; INPUT

        cmp     byte [rbx + IN_PRESSED + KEY_FLY], 0
        je      .mode
        xor     byte [pl_fly], 1                ; V : marche ↔ vol
        mov     qword [pl_vy], 0
.mode:
        cvtss2sd xmm0, [dt]
        minsd   xmm0, [dt_max]                  ; (image très longue : on ne traverse rien)
        movsd   [pl_dt], xmm0
        call    player_unstuck

        ; Dans l'eau ? (bloc au niveau du bas du corps)
        movsd   xmm0, [pl_pos]
        DFLOOR  ecx, xmm0
        movsd   xmm0, [pl_pos + 8]
        addsd   xmm0, [water_probe]
        DFLOOR  edx, xmm0
        movsd   xmm0, [pl_pos + 16]
        DFLOOR  r8d, xmm0
        call    world_get
        cmp     eax, BLOCK_WATER
        sete    byte [pl_water]

        ; Vitesse voulue dans le plan horizontal, selon le lacet :
        ;   avant = (−sin, 0, −cos), droite = (cos, 0, −sin) ; en diagonale, ramenée à la même vitesse.
        movss   xmm0, [cam_yaw]
        call    sincos
        cvtss2sd xmm4, xmm0                     ; sin
        cvtss2sd xmm1, xmm1                     ; cos
        DAXIS   xmm2, KEY_FORWARD, KEY_BACK     ; f
        DAXIS   xmm3, KEY_STRAFE_RIGHT, KEY_STRAFE_LEFT ; s
        movsd   xmm0, [walk_speed]
        cmp     byte [pl_water], 0
        je      .land_speed
        movsd   xmm0, [swim_speed]
.land_speed:
        cmp     byte [pl_fly], 0
        je      .speed
        movsd   xmm0, [fly_speed]
.speed:
        xorpd   xmm5, xmm5
        comisd  xmm2, xmm5
        je      .straight
        comisd  xmm3, xmm5
        je      .straight
        mulsd   xmm0, [diagonal]
.straight:
        mulsd   xmm0, [pl_dt]                   ; distance de cette image
        ; dx = (cos·s − sin·f) × d
        movsd   xmm5, xmm1
        mulsd   xmm5, xmm3                      ; cos·s
        movsd   [pl_step], xmm5
        movsd   xmm5, xmm4
        mulsd   xmm5, xmm2                      ; sin·f
        movsd   [pl_step + 8], xmm5
        movsd   xmm5, [pl_step]
        subsd   xmm5, [pl_step + 8]
        mulsd   xmm5, xmm0
        movsd   [pl_step], xmm5                 ; dx
        ; dz = −(cos·f + sin·s) × d
        mulsd   xmm1, xmm2                      ; cos·f
        mulsd   xmm4, xmm3                      ; sin·s
        addsd   xmm1, xmm4
        mulsd   xmm1, xmm0
        xorpd   xmm5, xmm5
        subsd   xmm5, xmm1
        movsd   [pl_step + 16], xmm5            ; dz

        ; Vitesse verticale
        cmp     byte [pl_fly], 0
        je      .walk
        DAXIS   xmm0, KEY_SPACE, KEY_DESCEND    ; vol : Espace monte, C descend
        mulsd   xmm0, [fly_speed]
        movsd   [pl_vy], xmm0
        jmp     .vertical
.walk:
        movsd   xmm0, [pl_vy]
        cmp     byte [pl_water], 0
        je      .gravity
        movsd   xmm1, [water_gravity]           ; nage : chute lente, Espace fait remonter
        mulsd   xmm1, [pl_dt]
        subsd   xmm0, xmm1
        maxsd   xmm0, [sink_max]
        cmp     byte [rbx + IN_DOWN + KEY_SPACE], 0
        je      .store_vy
        movsd   xmm0, [swim_up]
        cmp     byte [pl_wall], 0
        je      .store_vy
        movsd   xmm0, [jump_speed]              ; contre un bord : on saute hors de l'eau
        jmp     .store_vy
.gravity:
        cmp     byte [pl_ground], 0
        je      .fall
        cmp     byte [rbx + IN_DOWN + KEY_SPACE], 0
        je      .fall
        movsd   xmm0, [jump_speed]              ; saut
.fall:
        movsd   xmm1, [gravity]
        mulsd   xmm1, [pl_dt]
        subsd   xmm0, xmm1
        maxsd   xmm0, [fall_max]
.store_vy:
        movsd   [pl_vy], xmm0
.vertical:
        movsd   xmm0, [pl_vy]
        mulsd   xmm0, [pl_dt]
        movsd   [pl_step + 8], xmm0             ; dy

        ; Pas : le plus grand déplacement découpé en morceaux de moins de 0,4 bloc
        movsd   xmm0, [pl_step]
        andpd   xmm0, [abs_mask]
        movsd   xmm1, [pl_step + 8]
        andpd   xmm1, [abs_mask]
        maxsd   xmm0, xmm1
        movsd   xmm1, [pl_step + 16]
        andpd   xmm1, [abs_mask]
        maxsd   xmm0, xmm1
        mulsd   xmm0, [steps_per_block]
        cvttsd2si esi, xmm0
        inc     esi
        cmp     esi, PLAYER_MAX_STEPS
        jbe     .steps
        mov     esi, PLAYER_MAX_STEPS
.steps:
        cvtsi2sd xmm1, esi
        xor     edi, edi                        ; axe
.divide:
        lea     rax, [pl_step]
        movsd   xmm0, [rax + rdi*8]
        divsd   xmm0, xmm1
        movsd   [rax + rdi*8], xmm0
        inc     edi
        cmp     edi, 3
        jb      .divide
        mov     byte [pl_wall], 0
        mov     byte [pl_ground], 0
.step:
        xor     edi, edi                        ; x, z, puis y
        call    .axis_step
        mov     edi, 2
        call    .axis_step
        mov     edi, 1
        call    .axis_step
        dec     esi
        jnz     .step

        ; Le monde est infini, la précision des nombres non
        movsd   xmm0, [pl_pos]
        maxsd   xmm0, [world_min_d]
        minsd   xmm0, [world_max_d]
        movsd   [pl_pos], xmm0
        movsd   xmm0, [pl_pos + 16]
        maxsd   xmm0, [world_min_d]
        minsd   xmm0, [world_max_d]
        movsd   [pl_pos + 16], xmm0
        call    player_camera
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; Un pas sur l'axe edi (sous-programme local : pile décalée de 8, réalignée ici).
.axis_step:
        sub     rsp, 40
        lea     rax, [pl_step]
        movsd   xmm0, [rax + rdi*8]
        xorpd   xmm1, xmm1
        ucomisd xmm0, xmm1
        je      .moved                          ; rien à faire sur cet axe
        mov     ecx, edi
        call    move_axis
        test    eax, eax
        jz      .moved
        lea     rax, [pl_step]                  ; arrêté : plus de déplacement sur cet axe pour cette image
        movsd   xmm0, [rax + rdi*8]
        mov     qword [rax + rdi*8], 0
        cmp     edi, 1
        je      .hit_y
        mov     byte [pl_wall], 1
        jmp     .moved
.hit_y:
        mov     qword [pl_vy], 0
        xorpd   xmm1, xmm1
        comisd  xmm0, xmm1
        jae     .moved
        mov     byte [pl_ground], 1             ; posé sur un bloc
.moved:
        add     rsp, 40
        ret

%endif

%ifdef PART_DATA
        align   16
abs_mask:               dq 0x7FFFFFFFFFFFFFFF, 0x7FFFFFFFFFFFFFFF
pl_pos:                 dq 0.0, 0.0, 0.0        ; pieds du joueur (x, y, z), en double
pl_vy:                  dq 0.0                  ; vitesse verticale (blocs/s)
pl_step:                dq 0.0, 0.0, 0.0        ; déplacement d'un pas
pl_dt:                  dq 0.0
lo_off:                 dq -0.3, 0.0, -0.3      ; boîte : de pl_pos + lo_off …
hi_off:                 dq 0.3, 1.8, 0.3        ; … à pl_pos + hi_off
box_eps:                dq 0.000001
eye_height:             dq 1.62
water_probe:            dq 0.4                  ; hauteur du point qui dit « dans l'eau »
walk_speed:             dq 4.5                  ; blocs par seconde
swim_speed:             dq 3.0
fly_speed:              dq 10.0
diagonal:               dq 0.70710678118654752
gravity:                dq 28.0                 ; blocs/s²
jump_speed:             dq 8.4                  ; saut d'environ 1,26 bloc (v² / 2g)
fall_max:               dq -50.0
water_gravity:          dq 6.0
sink_max:               dq -2.5
swim_up:                dq 3.5
dt_max:                 dq 0.1
steps_per_block:        dq 2.5                  ; pas de 0,4 bloc au plus
world_min_d:            dq -100000.0            ; ±WORLD_LIMIT : au-delà, les flottants de la caméra perdent en précision
world_max_d:            dq 100000.0
box_lo:                 dd 0, 0, 0              ; blocs touchés par la boîte (box_range)
box_hi:                 dd 0, 0, 0
pl_fly:                 db 0                    ; 1 = vol, 0 = marche
pl_ground:              db 0                    ; 1 = posé sur un bloc (peut sauter)
pl_wall:                db 0                    ; 1 = arrêté par un bloc à l'horizontale pendant l'image
pl_water:               db 0                    ; 1 = dans l'eau
%endif
