; context.asm — contexte de travail de chaque cœur.
;
;   eax = context_init()      alloue un contexte par cœur (platform_cores) ; 1 = réussi
;   rax = context_of(ecx = numéro du cœur)
;
; Le rendu, la génération et le maillage tournent sur plusieurs cœurs à la fois (parallel_run) : tout ce
; qu'ils modifient en cours de route est rangé dans le contexte du cœur, que rbp désigne pendant tout le
; travail (les fonctions concernées le lisent en [rbp + C_…] et ne touchent pas à rbp). Ce qui est commun
; (monde, réserve de pages, matrice, caméra…) n'est écrit que par le cœur principal entre deux travaux
; parallèles, ou sous verrou.

%ifdef PART_CODE
struc CTX
; Rasteriseur
        alignb  16
C_poly_a:               resb POLY_MAX * CV_SIZE
C_poly_b:               resb POLY_MAX * CV_SIZE
C_screen_x:             resd POLY_MAX
C_screen_y:             resd POLY_MAX
        alignb  16
C_screen_a:             resd POLY_MAX * 4       ; (1/w, u/w, v/w, l/w) par sommet
C_screen_b:             resd POLY_MAX * 4       ; (s/w, 0, 0, 0) par sommet (juste après C_screen_a)
C_tri_a0:               resd 4
C_tri_a1:               resd 4
C_tri_a2:               resd 4
C_tri_b0:               resd 4
C_tri_b1:               resd 4
C_tri_b2:               resd 4
C_attr_row:             resd 4
C_attr_dx:              resd 4
C_attr_dy:              resd 4
C_fog_row:              resd 4
C_fog_dx:               resd 4
C_fog_dy:               resd 4
C_raster_texture:       resq 1
C_tri_area:             resq 1
C_raster_mode:          resd 1                  ; boucle du triangle : 1 brouillard + 2 mélange
C_raster_blend:         resd 1                  ; 1 = eau (mélangée, sans profondeur)
C_raster_drawn:         resd 1                  ; compteurs de ce cœur (additionnés pour l'affichage)
C_raster_culled:        resd 1
C_raster_clipped:       resd 1
C_tri_x0:               resd 1
C_tri_y0:               resd 1
C_tri_x1:               resd 1
C_tri_y1:               resd 1
C_tri_x2:               resd 1
C_tri_y2:               resd 1
C_box_x0:               resd 1
C_box_x1:               resd 1
C_box_y0:               resd 1
C_box_y1:               resd 1
C_e12_row:              resd 1
C_e12_dx:               resd 1
C_e12_dy:               resd 1
C_e20_row:              resd 1
C_e20_dx:               resd 1
C_e20_dy:               resd 1
C_e01_row:              resd 1
C_e01_dx:               resd 1
C_e01_dy:               resd 1
C_band_top:             resd 1                  ; bande d'écran dessinée : lignes band_top … band_bottom
C_band_bottom:          resd 1
C_clip_hi:              resd 1                  ; … et ses bords pour le découpage : y ≤ clip_hi·w, y ≥ clip_lo·w
C_clip_lo:              resd 1
; Dessin des tronçons
        alignb  16
C_chunk_base:           resd 4
C_box_vertex:           resd 4
C_camera_local:         resd 4
C_chunk_origin:         resd 4
C_quad_vertices:        resb 5 * CV_SIZE        ; 4 sommets, plus le sommet 0 recopié pour (2, 3, 0)
C_draw_cx:              resd 1
C_draw_cz:              resd 1
C_draw_left:            resd 1
C_draw_slot:            resd 1                  ; case de la colonne dessinée
C_chunks_drawn:         resd 1
C_quads_drawn:          resd 1
C_quad_out:             resd 1                  ; ET des codes de sortie des coins de la face en cours
C_quad_torch:           resd 1                  ; 1 = face de torche
; Maillage
C_mesh_ox:              resd 1
C_mesh_oy:              resd 1
C_mesh_oz:              resd 1
C_mesh_pos:             resd 3
C_mesh_ext:             resd 3
C_axis_n:               resd 1
C_axis_a:               resd 1
C_axis_b:               resd 1
C_normal_x:             resd 1
C_normal_y:             resd 1
C_normal_z:             resd 1
C_face_slot_cur:        resd 1
C_mesh_left:            resd 1
C_mesh_count:           resd 1
        alignb  8
C_mesh_write:           resq 1
C_mesh_link:            resq 1
C_mesh_pass:            resd 1                  ; 0 blocs pleins, 1 eau
C_mesh_water:           resd 1                  ; 1 = le tronçon contient de l'eau
C_mesh_mask:            resb CHUNK_SIZE * CHUNK_SIZE
        alignb  8
C_mesh_light:           resq CHUNK_SIZE * CHUNK_SIZE    ; lumière des coins des faces du masque
; Lumière (light.asm) : région de 3 × 3 colonnes, hauteurs, file de propagation
C_light_head:           resd 1
C_light_tail:           resd 1
C_light_top:            resb LR_SY
        alignb  8
C_light:                resb LR_SIZE
        alignb  4
C_light_queue:          resd LR_QUEUE
; Bruit
        alignb  16
C_noise_f:              resd 4
C_noise_dots:           resd 8
C_noise_fade:           resd 4
C_fbm_x:                resd 1
C_fbm_y:                resd 1
C_fbm_z:                resd 1
C_fbm_sum:              resd 1
C_fbm_norm:             resd 1
C_fbm_amp:              resd 1
; Génération
C_gen_fx:               resd 1
C_gen_fz:               resd 1
C_gen_cont:             resd 1
C_gen_hills:            resd 1
C_gen_temp:             resd 1
C_gen_cave_x:           resd 1
C_gen_cave_y:           resd 1
C_gen_cave_z:           resd 1
C_gen_cave_a:           resd 1
C_gen_ox:               resd 1
C_gen_oz:               resd 1
C_ci_top:               resb 1
C_ci_under:             resb 1
C_ci_biome:             resb 1
        alignb  8
C_gen_base:             resq 1
C_gen_heights:          resb CHUNK_SIZE * CHUNK_SIZE
        alignb  64                              ; (deux cœurs n'écrivent jamais dans la même ligne de cache)
endstruc

context_init:
        sub     rsp, 40
        call    platform_cores
        imul    ecx, eax, CTX_size
        call    platform_alloc
        mov     [contexts], rax
        test    rax, rax
        setnz   al
        movzx   eax, al
        add     rsp, 40
        ret

context_of:
        imul    eax, ecx, CTX_size
        add     rax, [contexts]
        ret
%endif

%ifdef PART_DATA
        align   8
contexts:               dq 0
%endif
