; math3d.asm — maths 3D en SSE (flottants 32 bits), sans dépendance à la plateforme.
;
; Vecteurs : 4 flottants (x, y, z, w). Matrices 4×4 rangées par colonnes (m[colonne*4 + ligne]),
; repère main droite, y vers le haut ; la caméra regarde vers −z.
;
;   xmm0 = sin, xmm1 = cos  ← sincos(xmm0 = angle en radians)
;   mat4_identity(rcx = m)
;   mat4_mul(rcx = résultat, rdx = a, r8 = b)          résultat = a × b (peut être a ou b)
;   mat4_mul_vec4(rcx = résultat, rdx = m, r8 = v)     résultat = m × v (peut être v)
;   mat4_translation(rcx = m, xmm1 = x, xmm2 = y, xmm3 = z)
;   mat4_scale(rcx = m, xmm1 = s)                      agrandissement uniforme
;   mat4_rotation_x / _y / _z(rcx = m, xmm1 = angle)
;   mat4_perspective(rcx = m, xmm1 = f, xmm2 = rapport largeur/hauteur)
;       f = 1 / tan(champ vertical / 2). Donne x' = f/rapport·x, y' = f·y, w' = −z (z' inutilisé :
;       la profondeur est 1/w).
;
; N'utilise que xmm0–xmm5 (xmm6–xmm15 sont à préserver dans la convention Microsoft).

%ifdef PART_CODE

sincos:
        movss   [rsp + 8], xmm0                 ; espace fantôme de l'appelant
        fld     dword [rsp + 8]
        fsincos                                 ; st0 = cos, st1 = sin
        fstp    dword [rsp + 8]
        fstp    dword [rsp + 12]
        movss   xmm1, [rsp + 8]
        movss   xmm0, [rsp + 12]
        ret

mat4_identity:
        xorps   xmm0, xmm0
        movups  [rcx], xmm0
        movups  [rcx + 16], xmm0
        movups  [rcx + 32], xmm0
        movups  [rcx + 48], xmm0
        mov     eax, 0x3F800000                 ; 1.0
        mov     [rcx + 0], eax
        mov     [rcx + 20], eax
        mov     [rcx + 40], eax
        mov     [rcx + 60], eax
        ret

; Une colonne du produit : xmm4 = a × (colonne de b pointée par %1). Colonnes de a dans xmm0–xmm3.
%macro MUL_COLUMN 1
        movss   xmm4, [%1]
        shufps  xmm4, xmm4, 0
        mulps   xmm4, xmm0
        movss   xmm5, [%1 + 4]
        shufps  xmm5, xmm5, 0
        mulps   xmm5, xmm1
        addps   xmm4, xmm5
        movss   xmm5, [%1 + 8]
        shufps  xmm5, xmm5, 0
        mulps   xmm5, xmm2
        addps   xmm4, xmm5
        movss   xmm5, [%1 + 12]
        shufps  xmm5, xmm5, 0
        mulps   xmm5, xmm3
        addps   xmm4, xmm5
%endmacro

mat4_mul:
        movups  xmm0, [rdx]
        movups  xmm1, [rdx + 16]
        movups  xmm2, [rdx + 32]
        movups  xmm3, [rdx + 48]
        ; Chaque colonne de b est lue avant d'écrire la même colonne du résultat : le résultat peut
        ; donc être b (ou a, déjà en registres).
%assign j 0
%rep 4
        MUL_COLUMN r8 + j*16
        movups  [rcx + j*16], xmm4
%assign j j+1
%endrep
        ret

mat4_mul_vec4:
        movups  xmm0, [rdx]
        movups  xmm1, [rdx + 16]
        movups  xmm2, [rdx + 32]
        movups  xmm3, [rdx + 48]
        MUL_COLUMN r8
        movups  [rcx], xmm4
        ret

mat4_translation:
        call    mat4_identity
        movss   [rcx + 48], xmm1
        movss   [rcx + 52], xmm2
        movss   [rcx + 56], xmm3
        ret

mat4_scale:
        call    mat4_identity
        movss   [rcx + 0], xmm1
        movss   [rcx + 20], xmm1
        movss   [rcx + 40], xmm1
        ret

; Rotations : identité, puis sin/cos placés aux cases de l'axe.
;   X : col1 = (0, c, s, 0), col2 = (0, −s, c, 0)
;   Y : col0 = (c, 0, −s, 0), col2 = (s, 0, c, 0)
;   Z : col0 = (c, s, 0, 0), col1 = (−s, c, 0, 0)
%macro ROTATION 4                               ; cos→%1 et %2, sin→%3, −sin→%4 (décalages en octets)
        push    rbx
        sub     rsp, 32
        mov     rbx, rcx
        call    mat4_identity
        movaps  xmm0, xmm1
        call    sincos
        movss   [rbx + %1], xmm1
        movss   [rbx + %2], xmm1
        movss   [rbx + %3], xmm0
        xorps   xmm2, xmm2
        subss   xmm2, xmm0
        movss   [rbx + %4], xmm2
        add     rsp, 32
        pop     rbx
        ret
%endmacro

mat4_rotation_x:
        ROTATION 20, 40, 24, 36
mat4_rotation_y:
        ROTATION 0, 40, 32, 8
mat4_rotation_z:
        ROTATION 0, 20, 4, 16

mat4_perspective:
        xorps   xmm0, xmm0
        movups  [rcx], xmm0
        movups  [rcx + 16], xmm0
        movups  [rcx + 32], xmm0
        movups  [rcx + 48], xmm0
        movaps  xmm0, xmm1
        divss   xmm0, xmm2
        movss   [rcx + 0], xmm0                 ; f / rapport
        movss   [rcx + 20], xmm1                ; f
        mov     dword [rcx + 40], 0x3F800000    ; z' = z (inutilisé)
        mov     dword [rcx + 44], 0xBF800000    ; w' = −z
        ret

%endif
