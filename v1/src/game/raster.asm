; raster.asm — rasterisation de triangles avec tampon de profondeur (rendu logiciel).
;
;   eax = raster_init()                          alloue le tampon de profondeur ; 1 = réussi
;   raster_begin(rcx = surface VIEW_W × VIEW_H, edx = couleur du haut du ciel, r8d = couleur du bas)
;                                                vise cette surface pour l'image qui commence
;   raster_band(ecx = première ligne, edx = dernière ligne)   [rbp : contexte] limite le dessin du cœur à ces
;                                                lignes de l'écran, y peint le ciel (dégradé vertical), y vide
;                                                la profondeur et remet ses compteurs à zéro
;   raster_triangle(rcx = 3 sommets, rdx = texture 16 × 16)   [rbp : contexte]
;                                                C_raster_blend du contexte : 1 = mélangé à moitié avec ce qui
;                                                est déjà dessiné, sans écrire la profondeur (eau)
;
; L'état d'un triangle en cours et les compteurs sont dans le contexte du cœur (context.asm, rbp) :
; plusieurs cœurs dessinent en même temps, chacun dans sa bande de lignes (même tampon de profondeur).
;
; Sommets « de découpage » (CV_SIZE octets) : position après projection (x, y, z, w), puis coordonnées
; de texture (u, v, en pixels de texture ; la texture se répète au-delà de 0…16), le brouillard s et la
; lumière l (0…255).
;
; Étapes d'un triangle :
;  1. Découpage dans l'espace de projection contre 5 plans : w ≥ NEAR_W (plan proche), −w ≤ x ≤ w,
;     clip_lo·w ≤ y ≤ clip_hi·w (bords de la bande, élargis d'un pixel ; ±1 pour tout l'écran). Triangle entièrement d'un côté d'un plan : rejeté ; entièrement
;     à l'intérieur : gardé tel quel ; sinon polygone découpé (Sutherland–Hodgman, ≤ 8 sommets).
;  2. Projection : x/w, y/w → pixels en virgule fixe 28.4 (1/16 de pixel) ; 1/w gardé pour la profondeur.
;  3. Chaque triangle de l'éventail : faces arrière éliminées (sens horaire à l'écran = face avant),
;     puis remplissage par fonctions d'arête, échantillon au centre des pixels, règle « haut-gauche »
;     (un pixel sur une arête partagée n'est dessiné qu'une fois). Sur chaque ligne, les bornes de la
;     portion couverte sont calculées directement à partir des trois arêtes (une division par arête) :
;     aucun pixel hors du triangle n'est parcouru.
;  4. Profondeur : 1/w, linéaire à l'écran ; plus grand = plus proche ; tampon vidé à 0.
;  5. Texture et lumière « en perspective » : u/w, v/w et l/w sont linéaires à l'écran (avec 1/w, dans un
;     seul registre SSE) ; par pixel, w = 1/(1/w) (approximation rcpss affinée d'une itération de Newton)
;     redonne u, v et l. Le pixel de texture est multiplié par la lumière l (par composante).
;  6. Brouillard : l'attribut s des sommets vaut (distance − début du brouillard) × 128 / (fin − début) ;
;     s/w est interpolé à part (second vecteur), puis borné à 0…128 par pixel : le pixel va vers
;     fog_color d'autant. Triangle dont aucun sommet n'est dans le brouillard : boucle sans brouillard.
;
; Compteurs (pour l'affichage de mise au point) : C_raster_drawn, C_raster_culled, C_raster_clipped par cœur ;
; raster_drawn, raster_culled, raster_clipped : leurs sommes, faites par l'appelant.

%define CV_X            0
%define CV_Y            4
%define CV_Z            8
%define CV_W            12
%define CV_U            16
%define CV_V            20
%define CV_S            24
%define CV_L            28
%define CV_SIZE         32
%define CLIP_PLANES     5
; Astres du ciel (sky_objects, remplis par ambiance.asm) : rectangle de pixels inclus, couleur
%define SO_X0           0
%define SO_Y0           4
%define SO_X1           8
%define SO_Y1           12
%define SO_COLOR        16
%define SO_VISIBLE      20
%define SO_SIZE         24
%define SKY_OBJECTS     2               ; soleil, lune
%define POLY_MAX        9               ; 3 sommets + 1 par plan, et une marge

%ifdef PART_CODE                                ; macros : définies une seule fois
; EDGE_SETUP a, b, nom : fonction d'arête E(P) = dx·(Py − Ya) − dy·(Px − Xa) + biais, évaluée au centre
; du premier pixel du rectangle ; pas par pixel (nom_dx = −16·dy) et par ligne (nom_dy = 16·dx).
; Règle haut-gauche : arête gauche (dy < 0) ou haute (dy = 0, dx > 0) → biais 0, sinon −1.
%macro EDGE_SETUP 3
        mov     eax, [rbp + C_tri_x%2]
        sub     eax, [rbp + C_tri_x%1]                  ; dx
        mov     ecx, [rbp + C_tri_y%2]
        sub     ecx, [rbp + C_tri_y%1]                  ; dy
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
        mov     [rbp + C_%{3}_dx], edx
        mov     edx, eax
        shl     edx, 4
        mov     [rbp + C_%{3}_dy], edx
        mov     edx, [rbp + C_box_y0]
        shl     edx, 4
        add     edx, 8
        sub     edx, [rbp + C_tri_y%1]                  ; Py − Ya
        movsxd  rdx, edx
        movsxd  rax, eax
        imul    rax, rdx                        ; dx·(Py − Ya)
        mov     edx, [rbp + C_box_x0]
        shl     edx, 4
        add     edx, 8
        sub     edx, [rbp + C_tri_x%1]                  ; Px − Xa
        movsxd  rdx, edx
        movsxd  rcx, ecx
        imul    rcx, rdx                        ; dy·(Px − Xa)
        sub     rax, rcx
        movsxd  r12, r12d
        add     rax, r12
        mov     [rbp + C_%{3}_row], eax
%endmacro

; SPAN_EDGE arête : resserre [r14d, r13d] aux x où l'arête est ≥ 0 sur la ligne courante ; ligne vide :
; saut à .next_row (étiquette de raster_screen_triangle). Utilise eax, ecx, edx.
; RASTER_ROWS brouillard (0/1), mélange (0/1) : parcours des lignes et des pixels du triangle (voir plus haut).
%macro RASTER_ROWS 2
        mov     r15d, [rbp + C_box_y0]
%%row:
        ; Portion de la ligne dans le triangle : pour chaque arête, E(x) = E(0) + x·pas est linéaire ;
        ; E ≥ 0 donne x ≥ ⌈−E(0)/pas⌉ (pas > 0) ou x ≤ ⌊E(0)/−pas⌋ (pas < 0). r14d = début, r13d = fin
        ; (relatifs à box_x0) ; exactement les pixels qu'un test pixel par pixel garderait.
        xor     r14d, r14d
        mov     r13d, [rbp + C_box_x1]
        sub     r13d, [rbp + C_box_x0]
        SPAN_EDGE e12, %%next_row
        SPAN_EDGE e20, %%next_row
        SPAN_EDGE e01, %%next_row
        cmp     r14d, r13d
        jg      %%next_row
        mov     rax, [raster_surface]
        mov     edi, [rax + SURF_PITCH]
        imul    edi, r15d
        add     edi, [rbp + C_box_x0]
        add     edi, r14d
        shl     rdi, 2
        add     rdi, [rax + SURF_BASE]          ; pixel
        mov     esi, r15d
        imul    esi, esi, VIEW_W
        add     esi, [rbp + C_box_x0]
        add     esi, r14d
        shl     rsi, 2
        add     rsi, [raster_depth]             ; profondeur
        cvtsi2ss xmm0, r14d
%if %1
        movss   xmm7, xmm0                      ; s/w au premier pixel
        mulss   xmm7, [rbp + C_fog_dx]
        addss   xmm7, [rbp + C_fog_row]
%endif
        shufps  xmm0, xmm0, 0
        mulps   xmm0, [rbp + C_attr_dx]
        addps   xmm0, [rbp + C_attr_row]                ; (1/w, u/w, v/w, l/w) au premier pixel
        movaps  xmm1, [rbp + C_attr_dx]
        mov     ecx, r13d
        sub     ecx, r14d
        inc     ecx
%%pixel:
        comiss  xmm0, [rsi]
        jbe     %%skip                           ; derrière ce qui est déjà dessiné
%if %2 == 0
        movss   [rsi], xmm0                     ; (l'eau n'écrit pas la profondeur)
%endif
        rcpss   xmm2, xmm0                      ; w ≈ 1/(1/w), puis Newton : w × (2 − (1/w) × w)
        movss   xmm3, xmm0
        mulss   xmm3, xmm2
        mulss   xmm3, xmm2
        addss   xmm2, xmm2
        subss   xmm2, xmm3
%if %1
        movss   xmm8, xmm7                      ; brouillard s = (s/w) × w, borné à 0…128
        mulss   xmm8, xmm2
        cvttss2si r8d, xmm8
        xor     r9d, r9d
        cmp     r8d, r9d
        cmovl   r8d, r9d
        mov     r9d, 128
        cmp     r8d, r9d
        cmovg   r8d, r9d
%endif
        shufps  xmm2, xmm2, 0
        mulps   xmm2, xmm0                      ; (1, u, v, l)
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
        packssdw xmm2, xmm2                     ; lumière (4e mot) dans les 4 mots bas
        pshuflw xmm5, xmm2, 0xFF
        pmullw  xmm3, xmm5
        psrlw   xmm3, 8
%if %1
        movd    xmm2, r8d                       ; couleur + (brouillard − couleur) × f / 128
        pshuflw xmm2, xmm2, 0
        movdqa  xmm8, xmm9
        psubw   xmm8, xmm3
        pmullw  xmm8, xmm2
        psraw   xmm8, 7
        paddw   xmm3, xmm8
%endif
%if %2
        movd    xmm8, [rdi]                     ; moitié de ce qui est déjà dessiné
        punpcklbw xmm8, xmm4
        paddw   xmm3, xmm8
        psrlw   xmm3, 1
%endif
        packuswb xmm3, xmm3
        movd    [rdi], xmm3
%%skip:
        addps   xmm0, xmm1
%if %1
        addss   xmm7, xmm10
%endif
        add     rdi, 4
        add     rsi, 4
        dec     ecx
        jnz     %%pixel
%%next_row:
        mov     eax, [rbp + C_e12_dy]
        add     [rbp + C_e12_row], eax
        mov     eax, [rbp + C_e20_dy]
        add     [rbp + C_e20_row], eax
        mov     eax, [rbp + C_e01_dy]
        add     [rbp + C_e01_row], eax
        movaps  xmm0, [rbp + C_attr_row]
        addps   xmm0, [rbp + C_attr_dy]
        movaps  [rbp + C_attr_row], xmm0
%if %1
        movss   xmm0, [rbp + C_fog_row]
        addss   xmm0, [rbp + C_fog_dy]
        movss   [rbp + C_fog_row], xmm0
%endif
        inc     r15d
        cmp     r15d, [rbp + C_box_y1]
        jbe     %%row
        jmp     .done
%endmacro

%macro SPAN_EDGE 2                              ; arête, étiquette de la ligne suivante
        mov     eax, [rbp + C_%1_row]
        mov     ecx, [rbp + C_%1_dx]
        test    ecx, ecx
        jg      %%rising
        jl      %%falling
        test    eax, eax                        ; arête horizontale : tout ou rien
        js      %2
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
        js      %2                              ; dehors et s'en éloigne
        neg     ecx
        xor     edx, edx
        div     ecx                             ; ⌊E/−pas⌋
        cmp     eax, r13d
        cmovb   r13d, eax
%%done:
%endmacro

; PLANE suffixe, sortie, vecteurs : sortie = (e12_suffixe·V0 + e20_suffixe·V1 + e01_suffixe·V2) × xmm4, où
; Vi est le vecteur du sommet i (tri_a : (1/w, u/w, v/w, l/w) ; tri_b : (s/w, 0, 0, 0)) ; xmm4 = 1/aire.
%macro PLANE 3
        cvtsi2ss xmm0, dword [rbp + C_e12_%1]
        shufps  xmm0, xmm0, 0
        mulps   xmm0, [rbp + C_%{3}0]
        cvtsi2ss xmm1, dword [rbp + C_e20_%1]
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [rbp + C_%{3}1]
        addps   xmm0, xmm1
        cvtsi2ss xmm1, dword [rbp + C_e01_%1]
        shufps  xmm1, xmm1, 0
        mulps   xmm1, [rbp + C_%{3}2]
        addps   xmm0, xmm1
        mulps   xmm0, xmm4
        movaps  [rbp + C_%2], xmm0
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
        mov     [raster_surface], rcx
        mov     [sky_top], edx
        mov     [sky_bottom], r8d
        ret

raster_band:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        mov     [rbp + C_band_top], ecx
        mov     [rbp + C_band_bottom], edx
        ; ciel et profondeur des lignes de la bande
        mov     ebx, ecx                        ; ligne
.sky_row:
        xor     r12d, r12d                      ; couleur : chaque composante de haut + (bas − haut) × y / VIEW_H
        mov     ecx, 16
.channel:
        mov     eax, [sky_top]
        shr     eax, cl
        and     eax, 0xFF
        mov     esi, [sky_bottom]
        shr     esi, cl
        and     esi, 0xFF
        sub     esi, eax
        imul    esi, ebx
        push    rax
        push    rdx
        mov     eax, esi
        cdq
        mov     esi, VIEW_H
        idiv    esi
        mov     esi, eax
        pop     rdx
        pop     rax
        add     eax, esi
        shl     eax, cl
        or      r12d, eax
        sub     ecx, 8
        jns     .channel
        mov     rax, [raster_surface]
        mov     edi, [rax + SURF_PITCH]
        imul    edi, ebx
        shl     rdi, 2
        add     rdi, [rax + SURF_BASE]
        mov     ecx, VIEW_W
        mov     eax, r12d
        rep     stosd
        mov     edi, ebx
        imul    edi, edi, VIEW_W * 4
        add     rdi, [raster_depth]
        mov     ecx, VIEW_W
        xor     eax, eax                        ; 0.0 = infiniment loin
        rep     stosd
        inc     ebx
        cmp     ebx, edx
        jbe     .sky_row
        ; soleil et lune (carrés déjà bornés à l'écran par ambiance.asm), sur les lignes de la bande
        lea     rsi, [sky_objects]
        mov     r12d, SKY_OBJECTS
.object:
        cmp     dword [rsi + SO_VISIBLE], 0
        je      .object_next
        mov     ebx, [rsi + SO_Y0]
        cmp     ebx, [rbp + C_band_top]
        cmovl   ebx, [rbp + C_band_top]
        mov     r8d, [rsi + SO_Y1]
        cmp     r8d, edx
        cmovg   r8d, edx
.object_row:
        cmp     ebx, r8d
        jg      .object_next
        mov     rax, [raster_surface]
        mov     ecx, [rax + SURF_PITCH]
        imul    ecx, ebx
        add     ecx, [rsi + SO_X0]
        mov     rdi, [rax + SURF_BASE]
        lea     rdi, [rdi + rcx*4]
        mov     ecx, [rsi + SO_X1]
        sub     ecx, [rsi + SO_X0]
        inc     ecx
        mov     eax, [rsi + SO_COLOR]
        rep     stosd
        inc     ebx
        jmp     .object_row
.object_next:
        add     rsi, SO_SIZE
        dec     r12d
        jnz     .object
        mov     ecx, [rbp + C_band_top]
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        xor     eax, eax
        mov     [rbp + C_raster_drawn], eax
        mov     [rbp + C_raster_culled], eax
        mov     [rbp + C_raster_clipped], eax
        ; ligne y de l'écran ↔ y/w = 1 − 2y / VIEW_H ; un pixel de marge de chaque côté
        dec     ecx
        cvtsi2ss xmm0, ecx
        mulss   xmm0, [two_over_h]
        movss   xmm1, [one]
        subss   xmm1, xmm0
        minss   xmm1, [one]
        movss   [rbp + C_clip_hi], xmm1
        add     edx, 2
        cvtsi2ss xmm0, edx
        mulss   xmm0, [two_over_h]
        movss   xmm1, [one]
        subss   xmm1, xmm0
        maxss   xmm1, [minus_one]
        movss   [rbp + C_clip_lo], xmm1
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
        mulss   xmm0, [rbp + C_clip_lo]         ; 4 : y ≥ clip_lo·w, distance y − clip_lo·w
        subss   xmm0, [rsi + CV_Y]
        xorps   xmm0, [sign_mask]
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
        mulss   xmm0, [rbp + C_clip_hi]         ; 3 : y ≤ clip_hi·w
        subss   xmm0, [rsi + CV_Y]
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
        mov     [rbp + C_raster_texture], rdx
        movss   xmm0, [rcx + CV_S]              ; brouillard : le plus grand s des sommets
        maxss   xmm0, [rcx + CV_SIZE + CV_S]
        maxss   xmm0, [rcx + 2*CV_SIZE + CV_S]
        xorps   xmm1, xmm1
        xor     eax, eax
        comiss  xmm0, xmm1
        seta    al                              ; 1 : brouillard
        mov     ecx, [rbp + C_raster_blend]
        lea     eax, [rax + rcx*2]              ; mode : 0 simple, 1 brouillard, 2 mélange, 3 les deux
        mov     [rbp + C_raster_mode], eax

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
        lea     rdi, [rbp + C_poly_a]
        mov     ecx, 3 * CV_SIZE / 8
        rep     movsq
        mov     ebx, 3                          ; nombre de sommets
        test    r14d, r14d
        jz      .project
        inc     dword [rbp + C_raster_clipped]
        lea     rsi, [rbp + C_poly_a]
        lea     rdi, [rbp + C_poly_b]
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
        lea     rsi, [rbp + C_poly_a]
.project_from_rsi:
        ; Projection : sommets → pixels 28.4 et 1/w
        xor     ecx, ecx
        lea     r8, [rbp + C_screen_x]
        lea     r9, [rbp + C_screen_y]
        lea     r10, [rbp + C_screen_a]
.vertex:
        mov     eax, ecx
        shl     eax, 5
        movss   xmm0, [one]
        divss   xmm0, [rsi + rax + CV_W]        ; 1/w
        mov     edx, ecx
        shl     edx, 4
        movss   [r10 + rdx], xmm0               ; (1/w, u/w, v/w, l/w)
        movss   xmm1, [rsi + rax + CV_U]
        mulss   xmm1, xmm0
        movss   [r10 + rdx + 4], xmm1
        movss   xmm1, [rsi + rax + CV_V]
        mulss   xmm1, xmm0
        movss   [r10 + rdx + 8], xmm1
        movss   xmm1, [rsi + rax + CV_L]
        mulss   xmm1, xmm0
        movss   [r10 + rdx + 12], xmm1
        movss   xmm1, [rsi + rax + CV_S]        ; (s/w, 0, 0, 0) : brouillard
        mulss   xmm1, xmm0
        movss   [r10 + rdx + POLY_MAX*16], xmm1 ; (C_screen_b suit C_screen_a)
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
        inc     dword [rbp + C_raster_culled]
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
        sub     rsp, 104
        movdqu  [rsp], xmm6                     ; (xmm6 … xmm10 : préservés par la convention d'appel)
        movdqu  [rsp + 16], xmm8
        movdqu  [rsp + 32], xmm9
        movdqu  [rsp + 48], xmm7
        movdqu  [rsp + 64], xmm10
        lea     rax, [rbp + C_screen_x]
        lea     r9, [rbp + C_screen_y]
        lea     r10, [rbp + C_screen_a]
        mov     r11d, [rax + rcx*4]
        mov     [rbp + C_tri_x0], r11d
        mov     r11d, [r9 + rcx*4]
        mov     [rbp + C_tri_y0], r11d
        shl     ecx, 4
        movaps  xmm0, [r10 + rcx]
        movaps  [rbp + C_tri_a0], xmm0
        movaps  xmm0, [r10 + rcx + POLY_MAX*16]
        movaps  [rbp + C_tri_b0], xmm0
        mov     r11d, [rax + rdx*4]
        mov     [rbp + C_tri_x1], r11d
        mov     r11d, [r9 + rdx*4]
        mov     [rbp + C_tri_y1], r11d
        shl     edx, 4
        movaps  xmm0, [r10 + rdx]
        movaps  [rbp + C_tri_a1], xmm0
        movaps  xmm0, [r10 + rdx + POLY_MAX*16]
        movaps  [rbp + C_tri_b1], xmm0
        mov     r11d, [rax + r8*4]
        mov     [rbp + C_tri_x2], r11d
        mov     r11d, [r9 + r8*4]
        mov     [rbp + C_tri_y2], r11d
        shl     r8d, 4
        movaps  xmm0, [r10 + r8]
        movaps  [rbp + C_tri_a2], xmm0
        movaps  xmm0, [r10 + r8 + POLY_MAX*16]
        movaps  [rbp + C_tri_b2], xmm0

        ; Aire ×2 = (x1−x0)(y2−y0) − (x2−x0)(y1−y0). Face avant : aire < 0 (sens horaire à l'écran,
        ; y vers le bas) ; on échange alors les sommets 1 et 2 pour travailler avec une aire positive.
        movsxd  rax, dword [rbp + C_tri_x1]
        movsxd  rdx, dword [rbp + C_tri_x0]
        sub     rax, rdx                        ; x1 − x0
        movsxd  rcx, dword [rbp + C_tri_y2]
        movsxd  rdx, dword [rbp + C_tri_y0]
        sub     rcx, rdx                        ; y2 − y0
        imul    rax, rcx
        movsxd  rcx, dword [rbp + C_tri_x2]
        movsxd  rdx, dword [rbp + C_tri_x0]
        sub     rcx, rdx                        ; x2 − x0
        movsxd  rdx, dword [rbp + C_tri_y1]
        movsxd  r9, dword [rbp + C_tri_y0]
        sub     rdx, r9                         ; y1 − y0
        imul    rcx, rdx
        sub     rax, rcx
        jns     .culled                         ; aire ≥ 0 : face arrière ou triangle plat
        neg     rax
        mov     [rbp + C_tri_area], rax
        mov     ecx, [rbp + C_tri_x1]                   ; échange des sommets 1 et 2
        xchg    ecx, [rbp + C_tri_x2]
        mov     [rbp + C_tri_x1], ecx
        mov     ecx, [rbp + C_tri_y1]
        xchg    ecx, [rbp + C_tri_y2]
        mov     [rbp + C_tri_y1], ecx
        movaps  xmm0, [rbp + C_tri_a1]
        movaps  xmm1, [rbp + C_tri_a2]
        movaps  [rbp + C_tri_a1], xmm1
        movaps  [rbp + C_tri_a2], xmm0
        movaps  xmm0, [rbp + C_tri_b1]
        movaps  xmm1, [rbp + C_tri_b2]
        movaps  [rbp + C_tri_b1], xmm1
        movaps  [rbp + C_tri_b2], xmm0

        ; Rectangle englobant, en pixels dont le centre (16·p + 8) est dans le triangle
        mov     eax, [rbp + C_tri_x0]
        mov     ecx, [rbp + C_tri_x1]
        mov     edx, [rbp + C_tri_x2]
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
        mov     eax, [rbp + C_tri_y0]
        mov     ecx, [rbp + C_tri_y1]
        mov     edx, [rbp + C_tri_y2]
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
        mov     eax, [rbp + C_band_top]         ; seulement les lignes de la bande de ce cœur
        cmp     r10d, eax
        cmovl   r10d, eax
        mov     eax, VIEW_W - 1
        cmp     r9d, eax
        cmovg   r9d, eax
        mov     eax, [rbp + C_band_bottom]
        cmp     r11d, eax
        cmovg   r11d, eax
        cmp     r8d, r9d
        jg      .done
        cmp     r10d, r11d
        jg      .done
        mov     [rbp + C_box_x0], r8d
        mov     [rbp + C_box_x1], r9d
        mov     [rbp + C_box_y0], r10d
        mov     [rbp + C_box_y1], r11d
        inc     dword [rbp + C_raster_drawn]

        ; Arêtes : 12 (opposée au sommet 0), 20 (opposée à 1), 01 (opposée à 2)
        EDGE_SETUP 1, 2, e12
        EDGE_SETUP 2, 0, e20
        EDGE_SETUP 0, 1, e01

        ; Plans de (1/w, u/w, v/w) : valeur au premier pixel, pas par pixel, pas par ligne
        cvtsi2ss xmm5, qword [rbp + C_tri_area]
        movss   xmm4, [one]
        divss   xmm4, xmm5
        shufps  xmm4, xmm4, 0                   ; 1 / aire
        PLANE   row, attr_row, tri_a
        PLANE   dx, attr_dx, tri_a
        PLANE   dy, attr_dy, tri_a
        test    dword [rbp + C_raster_mode], 1
        jz      .no_fog_plane
        PLANE   row, fog_row, tri_b
        PLANE   dx, fog_dx, tri_b
        PLANE   dy, fog_dy, tri_b
        movss   xmm10, [rbp + C_fog_dx]
.no_fog_plane:

        ; Registres du parcours : xmm4 = 0 (élargissement des octets), xmm6 = décalage de 16 (u, v ≥ 0
        ; avant troncature), xmm7 = s/w, xmm10 = son pas par pixel, xmm9 = couleur du brouillard, rbx = texture
        pxor    xmm4, xmm4
        movaps  xmm6, [tex_offset]
        mov     rbx, [rbp + C_raster_texture]
        movd    xmm9, [fog_color]               ; couleur du brouillard (4 mots)
        punpcklbw xmm9, xmm4
        mov     eax, [rbp + C_raster_mode]
        cmp     eax, 1
        je      .rows_fog
        cmp     eax, 2
        je      .rows_blend
        cmp     eax, 3
        je      .rows_fog_blend
        RASTER_ROWS 0, 0
.rows_fog:
        RASTER_ROWS 1, 0
.rows_blend:
        RASTER_ROWS 0, 1
.rows_fog_blend:
        RASTER_ROWS 1, 1
.culled:
        inc     dword [rbp + C_raster_culled]
.done:
        movdqu  xmm6, [rsp]
        movdqu  xmm8, [rsp + 16]
        movdqu  xmm9, [rsp + 32]
        movdqu  xmm7, [rsp + 48]
        movdqu  xmm10, [rsp + 64]
        add     rsp, 104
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
        align   16
tex_offset:             dd 16.0, 16.0, 16.0, 0.5  ; (u, v ≥ 0 avant troncature ; lumière arrondie)
raster_surface:         dq 0
fog_color:              dd 0                     ; couleur du brouillard (ambiance.asm)
sky_objects:            times SKY_OBJECTS * SO_SIZE db 0
sky_top:                dd 0                     ; couleurs du ciel de l'image en cours
sky_bottom:             dd 0
raster_depth:           dq 0
raster_drawn:           dd 0
raster_culled:          dd 0
raster_clipped:         dd 0
one:                    dd 1.0
near_w:                 dd 0.05
half_w16:               dd 5120.0                ; VIEW_W × 8 (moitié de la largeur, en 1/16 de pixel)
half_h16:               dd 2880.0                ; VIEW_H × 8
two_over_h:             dd 0.0055555556          ; 2 / VIEW_H
minus_one:              dd -1.0
%if VIEW_W * 8 != 5120 || VIEW_H * 8 != 2880 || VIEW_H != 360
  %error "raster.asm : half_w16/half_h16 à mettre à jour avec VIEW_W/VIEW_H"
%endif
%endif
