; raster.asm — rasterisation de triangles avec tampon de profondeur (rendu logiciel).
;
;   eax = raster_init()                          alloue le tampon de profondeur ; 1 = réussi
;   raster_begin(rcx = surface VIEW_W × VIEW_H)  vise cette surface, vide la profondeur et les compteurs
;   raster_triangle(rcx = 3 sommets, rdx = texture 16 × 16, r8d = luminosité 0…256)
;
; Sommets « de découpage » (CV_SIZE octets) : position après projection (x, y, z, w), puis coordonnées
; de texture (u, v, en pixels de texture ; la texture se répète au-delà de 0…16) et un attribut libre s.
;
; Étapes d'un triangle :
;  1. Découpage dans l'espace de projection contre 5 plans : w ≥ NEAR_W (plan proche), −w ≤ x ≤ w,
;     −w ≤ y ≤ w (bords de l'écran). Triangle entièrement d'un côté d'un plan : rejeté ; entièrement
;     à l'intérieur : gardé tel quel ; sinon polygone découpé (Sutherland–Hodgman, ≤ 8 sommets).
;  2. Projection : x/w, y/w → pixels en virgule fixe 28.4 (1/16 de pixel) ; 1/w gardé pour la profondeur.
;  3. Chaque triangle de l'éventail : faces arrière éliminées (sens horaire à l'écran = face avant),
;     puis remplissage par fonctions d'arête, échantillon au centre des pixels, règle « haut-gauche »
;     (un pixel sur une arête partagée n'est dessiné qu'une fois). Sur chaque ligne, les bornes de la
;     portion couverte sont calculées directement à partir des trois arêtes (une division par arête) :
;     aucun pixel hors du triangle n'est parcouru.
;  4. Profondeur : 1/w, linéaire à l'écran ; plus grand = plus proche ; tampon vidé à 0.
;  5. Texture « en perspective » : u/w et v/w sont linéaires à l'écran (avec 1/w, dans un seul registre
;     SSE) ; par pixel, w = 1/(1/w) (approximation rcpss affinée d'une itération de Newton) redonne u, v.
;     Le pixel de texture est éclairé par la luminosité du triangle (multiplication par composante).
;
; Compteurs (pour l'affichage de mise au point) : raster_drawn, raster_culled, raster_clipped.

%define CV_X            0
%define CV_Y            4
%define CV_Z            8
%define CV_W            12
%define CV_U            16
%define CV_V            20
%define CV_S            24
%define CV_SIZE         32
%define CLIP_PLANES     5
%define POLY_MAX        9               ; 3 sommets + 1 par plan, et une marge

%ifdef PART_CODE                                ; macros : définies une seule fois
; EDGE_SETUP a, b, nom : fonction d'arête E(P) = dx·(Py − Ya) − dy·(Px − Xa) + biais, évaluée au centre
; du premier pixel du rectangle ; pas par pixel (nom_dx = −16·dy) et par ligne (nom_dy = 16·dx).
; Règle haut-gauche : arête gauche (dy < 0) ou haute (dy = 0, dx > 0) → biais 0, sinon −1.
%macro EDGE_SETUP 3
        mov     eax, [tri_x%2]
        sub     eax, [tri_x%1]                  ; dx
        mov     ecx, [tri_y%2]
        sub     ecx, [tri_y%1]                  ; dy
        xor     r12d, r12d                      ; biais
        test    ecx, ecx
        js      %%top_left
        jnz     %%not_top_left
        test    eax, eax
        jg      %%top_left
%%not_top_left:
        mov     r12d, -1
%%top_left:
        mov     edx, ecx
        imul    edx, edx, -16
        mov     [%{3}_dx], edx
        mov     edx, eax
        shl     edx, 4
        mov     [%{3}_dy], edx
        mov     edx, [box_y0]
        shl     edx, 4
        add     edx, 8
        sub     edx, [tri_y%1]                  ; Py − Ya
        movsxd  rdx, edx
        movsxd  rax, eax
        imul    rax, rdx                        ; dx·(Py − Ya)
        mov     edx, [box_x0]
        shl     edx, 4
        add     edx, 8
        sub     edx, [tri_x%1]                  ; Px − Xa
        movsxd  rdx, edx
        movsxd  rcx, ecx
        imul    rcx, rdx                        ; dy·(Px − Xa)
        sub     rax, rcx
        movsxd  r12, r12d
        add     rax, r12
        mov     [%{3}_row], eax
%endmacro

; SPAN_EDGE arête : resserre [r14d, r13d] aux x où l'arête est ≥ 0 sur la ligne courante ; ligne vide :
; saut à .next_row (étiquette de raster_screen_triangle). Utilise eax, ecx, edx.
%macro SPAN_EDGE 1
        mov     eax, [%1_row]
        mov     ecx, [%1_dx]
        test    ecx, ecx
        jg      %%rising
        jl      %%falling
        test    eax, eax                        ; arête horizontale : tout ou rien
        js      .next_row
        jmp     %%done
%%rising:
        test    eax, eax
        jns     %%done                          ; déjà dedans au début de la ligne
        neg     eax
        lea     eax, [rax + rcx - 1]
        xor     edx, edx
        div     ecx                             ; ⌈−E/pas⌉
        cmp     eax, r14d
        cmova   r14d, eax
        jmp     %%done
%%falling:
        test    eax, eax
        js      .next_row                       ; dehors et s'en éloigne
        neg     ecx
        xor     edx, edx
        div     ecx                             ; ⌊E/−pas⌋
        cmp     eax, r13d
        cmovb   r13d, eax
%%done:
%endmacro

; PLANE suffixe, sortie : sortie = (e12_suffixe·A0 + e20_suffixe·A1 + e01_suffixe·A2) × xmm4, où Ai est le
; vecteur (1/w, u/w, v/w, 0) du sommet i ; xmm4 = 1/aire dans les 4 composantes.
%macro PLANE 2
        cvtsi2ss xmm0, dword [e12_%1]
        shufps  xmm0, xmm0, 0
        mulps   xmm0, [tri_a0]
        cvtsi2ss xmm1, dword [e20_%1]
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [tri_a1]
        addps   xmm0, xmm1
        cvtsi2ss xmm1, dword [e01_%1]
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [tri_a2]
        addps   xmm0, xmm1
        mulps   xmm0, xmm4
        movaps  [%2], xmm0
%endmacro

%endif

%ifdef PART_CODE

raster_init:
        sub     rsp, 40
        mov     ecx, VIEW_W * VIEW_H * 4
        call    platform_alloc
        mov     [raster_depth], rax
        test    rax, rax
        setnz   al
        movzx   eax, al
        add     rsp, 40
        ret

raster_begin:
        push    rdi
        mov     [raster_surface], rcx
        mov     rdi, [raster_depth]
        mov     ecx, VIEW_W * VIEW_H
        xor     eax, eax                        ; 0.0 = infiniment loin
        rep     stosd
        mov     [raster_drawn], eax
        mov     [raster_culled], eax
        mov     [raster_clipped], eax
        pop     rdi
        ret

; xmm0 = clip_distance(rsi = sommet, edx = plan) : ≥ 0 du bon côté du plan.
clip_distance:
        movss   xmm0, [rsi + CV_W]
        cmp     edx, 1
        jb      .near
        je      .right
        cmp     edx, 3
        jb      .left
        je      .top
        addss   xmm0, [rsi + CV_Y]              ; 4 : y ≥ −w
        ret
.near:
        subss   xmm0, [near_w]                  ; 0 : w ≥ NEAR_W
        ret
.right:
        subss   xmm0, [rsi + CV_X]              ; 1 : x ≤ w
        ret
.left:
        addss   xmm0, [rsi + CV_X]              ; 2 : x ≥ −w
        ret
.top:
        subss   xmm0, [rsi + CV_Y]              ; 3 : y ≤ w
        ret

; eax = outcode(rsi = sommet) : bit p = 1 si le sommet est du mauvais côté du plan p.
outcode:
        push    rbx
        xor     ebx, ebx
        xor     edx, edx
.plane:
        call    clip_distance
        xorps   xmm1, xmm1
        comiss  xmm0, xmm1
        jae     .inside
        bts     ebx, edx
.inside:
        inc     edx
        cmp     edx, CLIP_PLANES
        jb      .plane
        mov     eax, ebx
        pop     rbx
        ret

; eax = clip_polygon(rsi = entrée, ecx = nombre, rdi = sortie, edx = plan) : nombre de sommets gardés.
clip_polygon:
        push    rbx
        push    r12
        push    r13
        push    r14
        push    r15
        mov     r12, rsi                        ; entrée
        mov     r13d, ecx                       ; nombre
        mov     r14d, edx                       ; plan
        xor     r15d, r15d                      ; sommets écrits
        xor     ebx, ebx                        ; sommet courant
.vertex:
        cmp     ebx, r13d
        jae     .done
        mov     eax, ebx
        shl     eax, 5                          ; × CV_SIZE
        lea     rsi, [r12 + rax]                ; courant
        mov     edx, r14d
        call    clip_distance
        movss   xmm3, xmm0                      ; distance du courant
        lea     eax, [ebx + 1]
        cmp     eax, r13d
        jb      .next_ok
        xor     eax, eax
.next_ok:
        shl     eax, 5
        lea     r8, [r12 + rax]                 ; suivant
        push    rsi
        mov     rsi, r8
        mov     edx, r14d
        call    clip_distance                   ; xmm0 = distance du suivant
        pop     rsi
        xorps   xmm2, xmm2
        comiss  xmm3, xmm2
        jb      .cur_out
        ; courant dedans : il est gardé
        movups  xmm4, [rsi]
        movups  [rdi], xmm4
        movups  xmm4, [rsi + 16]
        movups  [rdi + 16], xmm4
        add     rdi, CV_SIZE
        inc     r15d
        comiss  xmm0, xmm2
        jae     .advance                        ; suivant dedans aussi : pas d'intersection
        jmp     .cross
.cur_out:
        comiss  xmm0, xmm2
        jb      .advance                        ; les deux dehors
.cross:
        ; t = d_courant / (d_courant − d_suivant) ; nouveau = courant + t × (suivant − courant)
        movss   xmm1, xmm3
        subss   xmm1, xmm0
        movss   xmm5, xmm3
        divss   xmm5, xmm1
        shufps  xmm5, xmm5, 0
        movups  xmm1, [rsi]
        movups  xmm4, [r8]
        subps   xmm4, xmm1
        mulps   xmm4, xmm5
        addps   xmm4, xmm1
        movups  [rdi], xmm4
        movups  xmm1, [rsi + 16]
        movups  xmm4, [r8 + 16]
        subps   xmm4, xmm1
        mulps   xmm4, xmm5
        addps   xmm4, xmm1
        movups  [rdi + 16], xmm4
        add     rdi, CV_SIZE
        inc     r15d
.advance:
        inc     ebx
        jmp     .vertex
.done:
        mov     eax, r15d
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rbx
        ret

raster_triangle:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        mov     r12, rcx
        mov     [raster_texture], rdx
        mov     [raster_shade], r8d

        ; Codes de sortie des trois sommets
        mov     rsi, r12
        call    outcode
        mov     r13d, eax                       ; ET des codes
        mov     r14d, eax                       ; OU des codes
        lea     rsi, [r12 + CV_SIZE]
        call    outcode
        and     r13d, eax
        or      r14d, eax
        lea     rsi, [r12 + 2*CV_SIZE]
        call    outcode
        and     r13d, eax
        or      r14d, eax
        test    r13d, r13d
        jnz     .rejected                       ; tout le triangle hors d'un même plan

        ; Polygone de départ : les 3 sommets
        mov     rsi, r12
        lea     rdi, [poly_a]
        mov     ecx, 3 * CV_SIZE / 8
        rep     movsq
        mov     ebx, 3                          ; nombre de sommets
        test    r14d, r14d
        jz      .project
        inc     dword [raster_clipped]
        lea     rsi, [poly_a]
        lea     rdi, [poly_b]
        xor     edx, edx                        ; plan
.clip:
        bt      r14d, edx
        jnc     .next_plane
        push    rsi
        push    rdi
        push    rdx
        mov     ecx, ebx
        call    clip_polygon
        pop     rdx
        pop     rdi
        pop     rsi
        mov     ebx, eax
        xchg    rsi, rdi                        ; la sortie devient l'entrée
        cmp     ebx, 3
        jb      .done
.next_plane:
        inc     edx
        cmp     edx, CLIP_PLANES
        jb      .clip
        jmp     .project_from_rsi
.project:
        lea     rsi, [poly_a]
.project_from_rsi:
        ; Projection : sommets → pixels 28.4 et 1/w
        xor     ecx, ecx
        lea     r8, [screen_x]
        lea     r9, [screen_y]
        lea     r10, [screen_a]
.vertex:
        mov     eax, ecx
        shl     eax, 5
        movss   xmm0, [one]
        divss   xmm0, [rsi + rax + CV_W]        ; 1/w
        mov     edx, ecx
        shl     edx, 4
        movss   [r10 + rdx], xmm0               ; (1/w, u/w, v/w, 0)
        movss   xmm1, [rsi + rax + CV_U]
        mulss   xmm1, xmm0
        movss   [r10 + rdx + 4], xmm1
        movss   xmm1, [rsi + rax + CV_V]
        mulss   xmm1, xmm0
        movss   [r10 + rdx + 8], xmm1
        mov     dword [r10 + rdx + 12], 0
        movss   xmm1, [rsi + rax + CV_X]
        mulss   xmm1, xmm0                      ; x/w dans [−1, 1]
        mulss   xmm1, [half_w16]
        addss   xmm1, [half_w16]
        cvtss2si edx, xmm1
        mov     [r8 + rcx*4], edx
        movss   xmm1, [rsi + rax + CV_Y]
        mulss   xmm1, xmm0
        movss   xmm2, [half_h16]
        mulss   xmm1, xmm2
        subss   xmm2, xmm1                      ; (1 − y/w) × hauteur/2 : y vers le bas
        cvtss2si edx, xmm2
        mov     [r9 + rcx*4], edx
        inc     ecx
        cmp     ecx, ebx
        jb      .vertex
        ; Éventail : (0, i, i+1)
        mov     r13d, 1
.fan:
        lea     eax, [r13d + 1]
        cmp     eax, ebx
        jae     .done
        xor     ecx, ecx
        mov     edx, r13d
        mov     r8d, eax
        call    raster_screen_triangle
        inc     r13d
        jmp     .fan
.rejected:
        inc     dword [raster_culled]
.done:
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; raster_screen_triangle(ecx, edx, r8d = indices dans screen_x/screen_y/screen_a)
raster_screen_triangle:
        push    rbx
        push    rbp
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 40
        movdqu  [rsp], xmm6                     ; (xmm6 : préservé par la convention d'appel)
        lea     rax, [screen_x]
        lea     r9, [screen_y]
        lea     r10, [screen_a]
        mov     r11d, [rax + rcx*4]
        mov     [tri_x0], r11d
        mov     r11d, [r9 + rcx*4]
        mov     [tri_y0], r11d
        shl     ecx, 4
        movaps  xmm0, [r10 + rcx]
        movaps  [tri_a0], xmm0
        mov     r11d, [rax + rdx*4]
        mov     [tri_x1], r11d
        mov     r11d, [r9 + rdx*4]
        mov     [tri_y1], r11d
        shl     edx, 4
        movaps  xmm0, [r10 + rdx]
        movaps  [tri_a1], xmm0
        mov     r11d, [rax + r8*4]
        mov     [tri_x2], r11d
        mov     r11d, [r9 + r8*4]
        mov     [tri_y2], r11d
        shl     r8d, 4
        movaps  xmm0, [r10 + r8]
        movaps  [tri_a2], xmm0

        ; Aire ×2 = (x1−x0)(y2−y0) − (x2−x0)(y1−y0). Face avant : aire < 0 (sens horaire à l'écran,
        ; y vers le bas) ; on échange alors les sommets 1 et 2 pour travailler avec une aire positive.
        movsxd  rax, dword [tri_x1]
        movsxd  rdx, dword [tri_x0]
        sub     rax, rdx                        ; x1 − x0
        movsxd  rcx, dword [tri_y2]
        movsxd  rdx, dword [tri_y0]
        sub     rcx, rdx                        ; y2 − y0
        imul    rax, rcx
        movsxd  rcx, dword [tri_x2]
        movsxd  rdx, dword [tri_x0]
        sub     rcx, rdx                        ; x2 − x0
        movsxd  rdx, dword [tri_y1]
        movsxd  r9, dword [tri_y0]
        sub     rdx, r9                         ; y1 − y0
        imul    rcx, rdx
        sub     rax, rcx
        jns     .culled                         ; aire ≥ 0 : face arrière ou triangle plat
        neg     rax
        mov     [tri_area], rax
        mov     ecx, [tri_x1]                   ; échange des sommets 1 et 2
        xchg    ecx, [tri_x2]
        mov     [tri_x1], ecx
        mov     ecx, [tri_y1]
        xchg    ecx, [tri_y2]
        mov     [tri_y1], ecx
        movaps  xmm0, [tri_a1]
        movaps  xmm1, [tri_a2]
        movaps  [tri_a1], xmm1
        movaps  [tri_a2], xmm0

        ; Rectangle englobant, en pixels dont le centre (16·p + 8) est dans le triangle
        mov     eax, [tri_x0]
        mov     ecx, [tri_x1]
        mov     edx, [tri_x2]
        mov     r8d, eax
        cmp     ecx, r8d
        cmovl   r8d, ecx
        cmp     edx, r8d
        cmovl   r8d, edx                        ; x min
        mov     r9d, eax
        cmp     ecx, r9d
        cmovg   r9d, ecx
        cmp     edx, r9d
        cmovg   r9d, edx                        ; x max
        add     r8d, 7
        sar     r8d, 4
        sub     r9d, 8
        sar     r9d, 4
        mov     eax, [tri_y0]
        mov     ecx, [tri_y1]
        mov     edx, [tri_y2]
        mov     r10d, eax
        cmp     ecx, r10d
        cmovl   r10d, ecx
        cmp     edx, r10d
        cmovl   r10d, edx                       ; y min
        mov     r11d, eax
        cmp     ecx, r11d
        cmovg   r11d, ecx
        cmp     edx, r11d
        cmovg   r11d, edx                       ; y max
        add     r10d, 7
        sar     r10d, 4
        sub     r11d, 8
        sar     r11d, 4
        xor     eax, eax
        cmp     r8d, eax
        cmovl   r8d, eax
        cmp     r10d, eax
        cmovl   r10d, eax
        mov     eax, VIEW_W - 1
        cmp     r9d, eax
        cmovg   r9d, eax
        mov     eax, VIEW_H - 1
        cmp     r11d, eax
        cmovg   r11d, eax
        cmp     r8d, r9d
        jg      .done
        cmp     r10d, r11d
        jg      .done
        mov     [box_x0], r8d
        mov     [box_x1], r9d
        mov     [box_y0], r10d
        mov     [box_y1], r11d
        inc     dword [raster_drawn]

        ; Arêtes : 12 (opposée au sommet 0), 20 (opposée à 1), 01 (opposée à 2)
        EDGE_SETUP 1, 2, e12
        EDGE_SETUP 2, 0, e20
        EDGE_SETUP 0, 1, e01

        ; Plans de (1/w, u/w, v/w) : valeur au premier pixel, pas par pixel, pas par ligne
        cvtsi2ss xmm5, qword [tri_area]
        movss   xmm4, [one]
        divss   xmm4, xmm5
        shufps  xmm4, xmm4, 0                   ; 1 / aire
        PLANE   row, attr_row
        PLANE   dx, attr_dx
        PLANE   dy, attr_dy

        ; Registres du parcours : xmm4 = 0 (élargissement des octets), xmm5 = luminosité (4 mots),
        ; xmm6 = décalage de 16 (u, v ≥ 0 avant troncature), rbx = texture
        pxor    xmm4, xmm4
        movd    xmm5, [raster_shade]
        pshuflw xmm5, xmm5, 0
        movaps  xmm6, [tex_offset]
        mov     rbx, [raster_texture]
        mov     r15d, [box_y0]
.row:
        ; Portion de la ligne dans le triangle : pour chaque arête, E(x) = E(0) + x·pas est linéaire ;
        ; E ≥ 0 donne x ≥ ⌈−E(0)/pas⌉ (pas > 0) ou x ≤ ⌊E(0)/−pas⌋ (pas < 0). r14d = début, r13d = fin
        ; (relatifs à box_x0) ; exactement les pixels qu'un test pixel par pixel garderait.
        xor     r14d, r14d
        mov     r13d, [box_x1]
        sub     r13d, [box_x0]
        SPAN_EDGE e12
        SPAN_EDGE e20
        SPAN_EDGE e01
        cmp     r14d, r13d
        jg      .next_row
        mov     rax, [raster_surface]
        mov     edi, [rax + SURF_PITCH]
        imul    edi, r15d
        add     edi, [box_x0]
        add     edi, r14d
        shl     rdi, 2
        add     rdi, [rax + SURF_BASE]          ; pixel
        mov     esi, r15d
        imul    esi, esi, VIEW_W
        add     esi, [box_x0]
        add     esi, r14d
        shl     rsi, 2
        add     rsi, [raster_depth]             ; profondeur
        cvtsi2ss xmm0, r14d
        shufps  xmm0, xmm0, 0
        mulps   xmm0, [attr_dx]
        addps   xmm0, [attr_row]                ; (1/w, u/w, v/w, 0) au premier pixel
        movaps  xmm1, [attr_dx]
        mov     ecx, r13d
        sub     ecx, r14d
        inc     ecx
.pixel:
        comiss  xmm0, [rsi]
        jbe     .skip                           ; derrière ce qui est déjà dessiné
        movss   [rsi], xmm0
        rcpss   xmm2, xmm0                      ; w ≈ 1/(1/w), puis Newton : w × (2 − (1/w) × w)
        movss   xmm3, xmm0
        mulss   xmm3, xmm2
        mulss   xmm3, xmm2
        addss   xmm2, xmm2
        subss   xmm2, xmm3
        shufps  xmm2, xmm2, 0
        mulps   xmm2, xmm0                      ; (1, u, v, 0)
        addps   xmm2, xmm6
        cvttps2dq xmm2, xmm2
        pshufd  xmm3, xmm2, 0x55
        movd    eax, xmm3                       ; u
        pshufd  xmm3, xmm2, 0xAA
        movd    edx, xmm3                       ; v
        and     eax, TEX_SIZE - 1
        and     edx, TEX_SIZE - 1
        shl     edx, 4
        add     eax, edx
        movd    xmm3, [rbx + rax*4]             ; pixel de texture
        punpcklbw xmm3, xmm4
        pmullw  xmm3, xmm5
        psrlw   xmm3, 8
        packuswb xmm3, xmm3
        movd    [rdi], xmm3
.skip:
        addps   xmm0, xmm1
        add     rdi, 4
        add     rsi, 4
        dec     ecx
        jnz     .pixel
.next_row:
        mov     eax, [e12_dy]
        add     [e12_row], eax
        mov     eax, [e20_dy]
        add     [e20_row], eax
        mov     eax, [e01_dy]
        add     [e01_row], eax
        movaps  xmm0, [attr_row]
        addps   xmm0, [attr_dy]
        movaps  [attr_row], xmm0
        inc     r15d
        cmp     r15d, [box_y1]
        jbe     .row
        jmp     .done
.culled:
        inc     dword [raster_culled]
.done:
        movdqu  xmm6, [rsp]
        add     rsp, 40
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbp
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   16
poly_a:                 times POLY_MAX * CV_SIZE db 0
poly_b:                 times POLY_MAX * CV_SIZE db 0
screen_x:               times POLY_MAX dd 0
screen_y:               times POLY_MAX dd 0
        align   16
screen_a:               times POLY_MAX * 4 dd 0      ; (1/w, u/w, v/w, 0) par sommet
tri_a0:                 times 4 dd 0
tri_a1:                 times 4 dd 0
tri_a2:                 times 4 dd 0
attr_row:               times 4 dd 0
attr_dx:                times 4 dd 0
attr_dy:                times 4 dd 0
tex_offset:             dd 16.0, 16.0, 16.0, 16.0
raster_surface:         dq 0
raster_depth:           dq 0
raster_texture:         dq 0
raster_shade:           dd 0
tri_area:               dq 0
raster_drawn:           dd 0
raster_culled:          dd 0
raster_clipped:         dd 0
tri_x0:                 dd 0
tri_y0:                 dd 0
tri_x1:                 dd 0
tri_y1:                 dd 0
tri_x2:                 dd 0
tri_y2:                 dd 0
box_x0:                 dd 0
box_x1:                 dd 0
box_y0:                 dd 0
box_y1:                 dd 0
e12_row:                dd 0
e12_dx:                 dd 0
e12_dy:                 dd 0
e20_row:                dd 0
e20_dx:                 dd 0
e20_dy:                 dd 0
e01_row:                dd 0
e01_dx:                 dd 0
e01_dy:                 dd 0
one:                    dd 1.0
near_w:                 dd 0.05
half_w16:               dd 5120.0                ; VIEW_W × 8 (moitié de la largeur, en 1/16 de pixel)
half_h16:               dd 2880.0                ; VIEW_H × 8
%if VIEW_W * 8 != 5120 || VIEW_H * 8 != 2880
  %error "raster.asm : half_w16/half_h16 à mettre à jour avec VIEW_W/VIEW_H"
%endif
%endif
