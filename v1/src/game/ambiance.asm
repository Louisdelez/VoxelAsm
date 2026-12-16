; ambiance.asm — moment de la journée, ciel, lumière, brouillard, soleil et lune.
;
;   ambiance_update()      d'après game_time et la position du joueur, avant le dessin (après m_vp) :
;                          sky_now_top/bottom, fog_color, fog_start/fog_scale, light_level, sky_objects,
;                          day_minutes (heure affichée)
;
; Une journée dure DAY_LENGTH secondes de jeu ; game_time = 0 tombe vers 8 h. Le soleil tourne dans le plan
; vertical est-ouest (un peu incliné vers +z), la lune à l'opposé. Lumière : de NIGHT_LIGHT/256 la nuit à
; 1 le jour, avec une transition à l'aube et au crépuscule, où l'horizon se teinte d'orange.
; Le brouillard commence à mi-distance de vue et cache le bord du monde chargé ; sous l'eau, il est
; bleu sombre et proche.

%define DAY_LENGTH      1200            ; secondes de jeu par journée
%define NIGHT_TOP       0x060B1C
%define NIGHT_BOTTOM    0x18213A
%define DAY_TOP         0x1B3A6B
%define DAY_BOTTOM      0x9CCDEB
%define DUSK_BOTTOM     0xE8905A
%define WATER_FOG       0x14466E
%define SUN_COLOR       0xFFF2C4
%define MOON_COLOR      0xD8DFEA
%define SUN_HALF        9               ; demi-côté en pixels de la vue
%define MOON_HALF       6
%define NIGHT_LIGHT     56

%ifdef PART_CODE

ambiance_update:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32

        ; Moment de la journée : fraction f de la journée, heure, angle du soleil
        movss   xmm0, [game_time]
        mulss   xmm0, [inv_day]
        addss   xmm0, [day_phase]
        FLOOR   xmm0, eax, xmm1                 ; xmm0 = f ∈ [0, 1)
        movss   [day_frac], xmm0
        mulss   xmm0, [minutes_per_day]
        cvttss2si eax, xmm0
        add     eax, 6 * 60                     ; f = 0 : 6 h, lever du soleil
        cmp     eax, 24 * 60
        jb      .clock
        sub     eax, 24 * 60
.clock:
        mov     [day_minutes], eax
        movss   xmm0, [day_frac]
        mulss   xmm0, [two_pi]
        call    sincos
        movss   [sun_sin], xmm0
        movss   [sun_cos], xmm1

        ; Jour : 0 la nuit … 256 en plein jour
        mulss   xmm0, [four]
        addss   xmm0, [dawn_bias]
        maxss   xmm0, [zero_f]
        minss   xmm0, [one_f]
        mulss   xmm0, [f256]
        cvttss2si ebx, xmm0
        imul    eax, ebx, 256 - NIGHT_LIGHT
        shr     eax, 8
        add     eax, NIGHT_LIGHT
        mov     [light_level], eax

        ; Ciel : nuit → jour, horizon orangé à l'aube et au crépuscule
        mov     ecx, NIGHT_TOP
        mov     edx, DAY_TOP
        mov     r8d, ebx
        call    color_lerp
        mov     [sky_now_top], eax
        mov     ecx, NIGHT_BOTTOM
        mov     edx, DAY_BOTTOM
        mov     r8d, ebx
        call    color_lerp
        mov     esi, eax
        movss   xmm0, [sun_sin]
        andps   xmm0, [abs_f]
        mulss   xmm0, [four]
        movss   xmm1, [one_f]
        subss   xmm1, xmm0
        maxss   xmm1, [zero_f]
        mulss   xmm1, [dusk_strength]
        cvttss2si r8d, xmm1
        mov     ecx, esi
        mov     edx, DUSK_BOTTOM
        call    color_lerp
        mov     [sky_now_bottom], eax
        mov     [fog_color], eax

        ; Brouillard : de la moitié de la distance de vue jusqu'à son bord
        mov     eax, [view_distance]
        shl     eax, CHUNK_SHIFT
        sub     eax, 2
        cvtsi2ss xmm0, eax                      ; fin
        movss   xmm1, xmm0
        mulss   xmm1, [half_f]                  ; début
        movss   [fog_start], xmm1
        subss   xmm0, xmm1
        movss   xmm1, [f128]
        divss   xmm1, xmm0
        movss   [fog_scale], xmm1

        ; Sous l'eau ? (bloc des yeux)
        movsd   xmm0, [pl_pos]
        DFLOOR  ecx, xmm0
        movsd   xmm0, [pl_pos + 8]
        addsd   xmm0, [eye_height]
        DFLOOR  edx, xmm0
        movsd   xmm0, [pl_pos + 16]
        DFLOOR  r8d, xmm0
        call    world_get
        cmp     eax, BLOCK_WATER
        jne     .sky
        mov     ecx, WATER_FOG
        mov     edx, [light_level]
        call    color_scale
        mov     [sky_now_top], eax
        mov     [sky_now_bottom], eax
        mov     [fog_color], eax
        mov     eax, [half_f]
        mov     [fog_start], eax
        mov     eax, [water_fog_scale]
        mov     [fog_scale], eax
        lea     rax, [sky_objects]
        mov     dword [rax + SO_VISIBLE], 0
        mov     dword [rax + SO_SIZE + SO_VISIBLE], 0
        jmp     .done

.sky:   ; Soleil (cos, sin, inclinaison) et lune à l'opposé
        lea     rcx, [sky_objects]
        movss   xmm0, [sun_cos]
        movss   xmm1, [sun_sin]
        movss   xmm2, [sun_tilt]
        mov     edx, SUN_HALF
        mov     r8d, SUN_COLOR
        call    place_object
        lea     rcx, [sky_objects]
        add     rcx, SO_SIZE
        xorps   xmm0, xmm0
        subss   xmm0, [sun_cos]
        xorps   xmm1, xmm1
        subss   xmm1, [sun_sin]
        xorps   xmm2, xmm2
        subss   xmm2, [sun_tilt]
        mov     edx, MOON_HALF
        mov     r8d, MOON_COLOR
        call    place_object
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; place_object(rcx = astre, xmm0..2 = direction, edx = demi-côté, r8d = couleur) : carré centré sur la
; direction projetée (m_vp), borné à l'écran ; invisible sous l'horizon ou derrière la caméra.
place_object:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     rbx, rcx
        mov     esi, edx
        mov     edi, r8d
        mov     dword [rbx + SO_VISIBLE], 0
        comiss  xmm1, [horizon_y]
        jb      .done                           ; sous l'horizon
        movss   [amb_vec], xmm0
        movss   [amb_vec + 4], xmm1
        movss   [amb_vec + 8], xmm2
        mov     eax, [one_f]
        mov     [amb_vec + 12], eax
        lea     rcx, [amb_clip]
        lea     rdx, [m_vp]
        lea     r8, [amb_vec]
        call    mat4_mul_vec4
        movss   xmm2, [amb_clip + 12]           ; w
        comiss  xmm2, [near_w]
        jb      .done                           ; derrière la caméra
        movss   xmm0, [one_f]
        divss   xmm0, xmm2
        movss   xmm1, [amb_clip]
        mulss   xmm1, xmm0
        addss   xmm1, [one_f]
        mulss   xmm1, [half_view_w]
        maxss   xmm1, [screen_min]
        minss   xmm1, [screen_max]
        cvtss2si eax, xmm1                      ; x du centre
        movss   xmm1, [amb_clip + 4]
        mulss   xmm1, xmm0
        movss   xmm3, [one_f]
        subss   xmm3, xmm1
        mulss   xmm3, [half_view_h]
        maxss   xmm3, [screen_min]
        minss   xmm3, [screen_max]
        cvtss2si edx, xmm3                      ; y du centre
        ; rectangle borné à l'écran
        mov     ecx, eax
        sub     ecx, esi
        xor     r8d, r8d
        cmp     ecx, r8d
        cmovl   ecx, r8d
        mov     [rbx + SO_X0], ecx
        lea     ecx, [rax + rsi]
        mov     r8d, VIEW_W - 1
        cmp     ecx, r8d
        cmovg   ecx, r8d
        mov     [rbx + SO_X1], ecx
        mov     ecx, edx
        sub     ecx, esi
        xor     r8d, r8d
        cmp     ecx, r8d
        cmovl   ecx, r8d
        mov     [rbx + SO_Y0], ecx
        lea     ecx, [rdx + rsi]
        mov     r8d, VIEW_H - 1
        cmp     ecx, r8d
        cmovg   ecx, r8d
        mov     [rbx + SO_Y1], ecx
        mov     eax, [rbx + SO_X0]
        cmp     eax, [rbx + SO_X1]
        jg      .done
        mov     eax, [rbx + SO_Y0]
        cmp     eax, [rbx + SO_Y1]
        jg      .done
        mov     [rbx + SO_COLOR], edi
        mov     dword [rbx + SO_VISIBLE], 1
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   16
amb_vec:                dd 0, 0, 0, 0
amb_clip:               dd 0, 0, 0, 0
abs_f:                  dd 0x7FFFFFFF, 0x7FFFFFFF, 0x7FFFFFFF, 0x7FFFFFFF
inv_day:                dd 0.00083333333        ; 1 / DAY_LENGTH
%if DAY_LENGTH != 1200
  %error "ambiance.asm, game.asm : inv_day, one_hour, time_wrap, time_unwrap à mettre à jour avec DAY_LENGTH"
%endif
day_phase:              dd 0.08                 ; game_time = 0 : un peu avant 8 h
minutes_per_day:        dd 1440.0
two_pi:                 dd 6.2831853
four:                   dd 4.0
dawn_bias:              dd 0.3                  ; le jour se lève un peu avant le soleil
f256:                   dd 256.0
f128:                   dd 128.0
half_f:                 dd 0.5
dusk_strength:          dd 150.0                ; teinte orangée au plus fort (sur 256)
water_fog_scale:        dd 8.0                  ; sous l'eau : brouillard complet à 16 blocs
sun_tilt:               dd 0.35
horizon_y:              dd -0.05
day_frac:               dd 0.0
sun_sin:                dd 0.0
sun_cos:                dd 0.0
day_minutes:            dd 0                    ; heure du jeu, en minutes depuis minuit
sky_now_top:            dd DAY_TOP
sky_now_bottom:         dd DAY_BOTTOM
%endif
