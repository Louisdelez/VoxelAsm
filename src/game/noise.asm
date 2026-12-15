; noise.asm — bruit de gradient (type Perlin) en 3 dimensions, et graine aléatoire.
;
;   xmm0 = noise3(ecx = canal, xmm1 = x, xmm2 = y, xmm3 = z)   valeur lisse dans [−1, 1] environ
;   xmm0 = fbm3(ecx = canal, xmm1 = x, xmm2 = y, xmm3 = z, [pile] octaves)
;            somme d'octaves (fréquence ×2, amplitude ÷2 à chaque fois), ramenée dans [−1, 1]
;   eax = random_seed()                      nombre aléatoire : rdrand si le processeur l'a, sinon l'horloge
;   noise_seed : graine du monde (u32) ; le « canal » sépare des bruits indépendants (relief, grottes…)
;
; Principe : un vecteur pseudo-aléatoire (gradient) est attaché à chaque point entier de l'espace par un
; hachage de ses coordonnées, de la graine et du canal ; la valeur en un point est l'interpolation lisse
; (courbe 6t⁵ − 15t⁴ + 10t³) des produits scalaires entre les gradients des 8 coins du cube qui l'entoure
; et les vecteurs coin → point. Un bruit 2D s'obtient avec y = 0.

%ifdef PART_CODE                                ; macros : définies une seule fois
; FLOOR xmm, reg32, xmm temporaire : reg = ⌊xmm⌋, xmm = partie fractionnaire (dans [0, 1[)
%macro FLOOR 3
        cvttss2si %2, %1
        cvtsi2ss %3, %2
        comiss  %1, %3
        jae     %%floor
        dec     %2                              ; négatif non entier : la troncature a arrondi vers le haut
        subss   %3, [one]
%%floor:
        subss   %1, %3
%endmacro

; FADE xmm, xmm temporaire : xmm = t³ (t (6t − 15) + 10)
%macro FADE 2
        movaps  %2, %1
        mulss   %2, [noise_six]
        subss   %2, [noise_fifteen]
        mulss   %2, %1
        addss   %2, [noise_ten]
        mulss   %2, %1
        mulss   %2, %1
        mulss   %2, %1
        movaps  %1, %2
%endmacro
%endif

%ifdef PART_CODE

; eax = noise_hash(ecx = x, edx = y, r8d = z, r9d = graine du canal) : mélange des bits (eax, r10 seulement).
noise_hash:
        imul    eax, ecx, 0x8DA6B343
        imul    r10d, edx, 0xD8163841
        add     eax, r10d
        imul    r10d, r8d, 0xCB1AB31F
        add     eax, r10d
        add     eax, r9d
        mov     r10d, eax
        shr     r10d, 15
        xor     eax, r10d
        imul    eax, eax, 0x2C1B3C6D
        mov     r10d, eax
        shr     r10d, 12
        xor     eax, r10d
        imul    eax, eax, 0x297A2D39
        mov     r10d, eax
        shr     r10d, 15
        xor     eax, r10d
        ret

noise3:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r15
        imul    r15d, ecx, 0x632BE5AB           ; graine propre au canal
        add     r15d, [noise_seed]
        FLOOR   xmm1, ebx, xmm0                 ; ebx = ⌊x⌋, xmm1 = x − ⌊x⌋
        FLOOR   xmm2, esi, xmm0
        FLOOR   xmm3, edi, xmm0
        movss   [noise_f], xmm1
        movss   [noise_f + 4], xmm2
        movss   [noise_f + 8], xmm3
        mov     dword [noise_f + 12], 0
        FADE    xmm1, xmm0
        movss   [noise_fade], xmm1              ; u
        FADE    xmm2, xmm0
        movss   [noise_fade + 4], xmm2          ; v
        FADE    xmm3, xmm0
        movss   [noise_fade + 8], xmm3          ; w

        ; produit scalaire gradient · (point − coin) pour chacun des 8 coins
        xor     r12d, r12d
.corner:
        mov     eax, r12d
        and     eax, 1
        lea     ecx, [rbx + rax]
        mov     eax, r12d
        shr     eax, 1
        and     eax, 1
        lea     edx, [rsi + rax]
        mov     eax, r12d
        shr     eax, 2
        lea     r8d, [rdi + rax]
        mov     r9d, r15d
        call    noise_hash
        and     eax, 15
        shl     eax, 4
        lea     rcx, [noise_gradients]
        movaps  xmm1, [rcx + rax]
        mov     eax, r12d
        shl     eax, 4
        lea     rcx, [noise_corners]
        movaps  xmm0, [noise_f]
        subps   xmm0, [rcx + rax]
        mulps   xmm0, xmm1
        movaps  xmm1, xmm0
        shufps  xmm1, xmm1, 0x55
        addss   xmm1, xmm0
        movhlps xmm0, xmm0
        addss   xmm0, xmm1                      ; (4e composante nulle)
        lea     rcx, [noise_dots]
        movss   [rcx + r12*4], xmm0
        inc     r12d
        cmp     r12d, 8
        jb      .corner

        ; interpolations : en x (4 paires d'un coup), puis en y, puis en z
        movaps  xmm0, [noise_dots]              ; d0 d1 d2 d3
        movaps  xmm1, [noise_dots + 16]         ; d4 d5 d6 d7
        movaps  xmm2, xmm0
        shufps  xmm2, xmm1, 0x88                ; d0 d2 d4 d6 (x = 0)
        shufps  xmm0, xmm1, 0xDD                ; d1 d3 d5 d7 (x = 1)
        subps   xmm0, xmm2
        movss   xmm3, [noise_fade]
        shufps  xmm3, xmm3, 0
        mulps   xmm0, xmm3
        addps   xmm0, xmm2                      ; a0 a1 a2 a3 : (y, z) = (0,0) (1,0) (0,1) (1,1)
        movaps  xmm2, xmm0
        shufps  xmm2, xmm2, 0x08                ; a0 a2 (y = 0)
        shufps  xmm0, xmm0, 0x0D                ; a1 a3 (y = 1)
        subps   xmm0, xmm2
        movss   xmm3, [noise_fade + 4]
        shufps  xmm3, xmm3, 0
        mulps   xmm0, xmm3
        addps   xmm0, xmm2                      ; b0 b1 : z = 0, z = 1
        movaps  xmm1, xmm0
        shufps  xmm1, xmm1, 0x55
        subss   xmm1, xmm0
        mulss   xmm1, [noise_fade + 8]
        addss   xmm0, xmm1
        pop     r15
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

fbm3:
        push    rbx
        push    rsi
        sub     rsp, 56
        mov     ebx, ecx                        ; canal (un par octave : canal × 16 + octave)
        shl     ebx, 4
        mov     esi, [rsp + 56 + 16 + 40]       ; octaves
        movss   [fbm_x], xmm1
        movss   [fbm_y], xmm2
        movss   [fbm_z], xmm3
        xorps   xmm0, xmm0
        movss   [fbm_sum], xmm0
        movss   [fbm_norm], xmm0
        mov     eax, [one]
        mov     [fbm_amp], eax
.octave:
        mov     ecx, ebx
        movss   xmm1, [fbm_x]
        movss   xmm2, [fbm_y]
        movss   xmm3, [fbm_z]
        call    noise3
        mulss   xmm0, [fbm_amp]
        addss   xmm0, [fbm_sum]
        movss   [fbm_sum], xmm0
        movss   xmm0, [fbm_amp]
        addss   xmm0, [fbm_norm]
        movss   [fbm_norm], xmm0
        movss   xmm0, [fbm_amp]
        mulss   xmm0, [noise_half]
        movss   [fbm_amp], xmm0
        movss   xmm0, [fbm_x]                   ; fréquence × 2
        addss   xmm0, xmm0
        movss   [fbm_x], xmm0
        movss   xmm0, [fbm_y]
        addss   xmm0, xmm0
        movss   [fbm_y], xmm0
        movss   xmm0, [fbm_z]
        addss   xmm0, xmm0
        movss   [fbm_z], xmm0
        inc     ebx
        dec     esi
        jnz     .octave
        movss   xmm0, [fbm_sum]
        divss   xmm0, [fbm_norm]
        add     rsp, 56
        pop     rsi
        pop     rbx
        ret

random_seed:
        push    rbx
        mov     eax, 1
        cpuid                                   ; (efface rbx, rcx, rdx)
        bt      ecx, 30                         ; RDRAND présent ?
        jnc     .clock
        mov     ecx, 10                         ; quelques essais (il peut être momentanément épuisé)
.try:
        rdrand  eax
        jc      .done
        dec     ecx
        jnz     .try
.clock:
        rdtsc
        imul    edx, edx, 0x9E3779B1
        xor     eax, edx
        imul    eax, eax, 0x85EBCA6B
.done:
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   16
; 16 gradients : les 12 milieux d'arêtes d'un cube, dont 4 répétés (répartition classique)
noise_gradients:        dd  1.0,  1.0,  0.0, 0.0,  -1.0,  1.0,  0.0, 0.0,   1.0, -1.0,  0.0, 0.0,  -1.0, -1.0,  0.0, 0.0
                        dd  1.0,  0.0,  1.0, 0.0,  -1.0,  0.0,  1.0, 0.0,   1.0,  0.0, -1.0, 0.0,  -1.0,  0.0, -1.0, 0.0
                        dd  0.0,  1.0,  1.0, 0.0,   0.0, -1.0,  1.0, 0.0,   0.0,  1.0, -1.0, 0.0,   0.0, -1.0, -1.0, 0.0
                        dd  1.0,  1.0,  0.0, 0.0,  -1.0,  1.0,  0.0, 0.0,   0.0, -1.0,  1.0, 0.0,   0.0, -1.0, -1.0, 0.0
; Les 8 coins du cube unité : bit 0 → x, bit 1 → y, bit 2 → z
noise_corners:
%assign c 0
%rep 8
  %assign bit 1
  %rep 3
    %if c & bit
        dd 1.0
    %else
        dd 0.0
    %endif
    %assign bit bit*2
  %endrep
        dd 0.0
  %assign c c+1
%endrep
noise_f:                times 4 dd 0            ; partie fractionnaire du point (x, y, z, 0)
noise_dots:             times 8 dd 0
noise_fade:             times 4 dd 0
noise_six:              dd 6.0
noise_fifteen:          dd 15.0
noise_ten:              dd 10.0
noise_half:             dd 0.5
noise_seed:             dd 0
fbm_x:                  dd 0
fbm_y:                  dd 0
fbm_z:                  dd 0
fbm_sum:                dd 0
fbm_norm:               dd 0
fbm_amp:                dd 0
%endif
