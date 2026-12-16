; edits.asm — blocs changés par le joueur, gardés et sauvegardés.
;
;   eax = edits_init()                      alloue la table ; 1 = réussi
;   rax = edits_memory(), edx = taille max  zone où lire le fichier des blocs (EDITS_FILE_MAX octets)
;   edits_loaded(rcx = octets lus, −1 = absent)   vérifie ce qui a été lu (refusé : table vide)
;   edits_begin(ecx = graine)               table de ce monde : vidée si elle vient d'un autre monde
;   eax = edits_record(ecx = x, edx = y, r8d = z, r9d = bloc)   garde le changement ; 0 = table pleine
;   edits_apply(ecx = cx, edx = cz, r8 = blocs de la colonne)   y remet les blocs changés (plusieurs cœurs à
;                                           la fois possible : ne fait que lire la table)
;   rax = edits_prepare(), edx = taille     contenu du fichier des blocs, prêt à écrire
;   eax = edits_count()                     nombre de blocs changés gardés
;
; Une colonne se génère toujours à l'identique depuis la graine (world.asm) : il suffit de garder les blocs
; que le joueur a changés, et de les remettre chaque fois que leur colonne est générée. La table est
; aussi le contenu du fichier (\VOXELASM\BLOCS.DAT) : un en-tête, puis les changements, chacun une seule
; fois (le dernier bloc posé à cet endroit). Pour les retrouver vite, chaque changement est chaîné aux
; autres de la même case de hachage (d'après sa colonne) ; ces chaînes sont refaites au chargement.
; La table n'est écrite que par le cœur principal, hors des travaux parallèles.

%define EDITS_MAX       131072                  ; changements gardés au plus (2 Mio)
%define EDIT_BUCKETS    4096                    ; cases de hachage (colonnes)
%define EDITS_MAGIC     'VXBL'
%define EDITS_VERSION   1
; En-tête (EH_SIZE octets)
%define EH_MAGIC        0
%define EH_VERSION      4
%define EH_SEED         8
%define EH_COUNT        12
%define EH_SIZE         16
; Changement (EE_SIZE octets)
%define EE_X            0                       ; i32 coordonnées du bloc
%define EE_Z            4
%define EE_Y            8                       ; u8
%define EE_BLOCK        9                       ; u8
%define EE_NEXT         12                      ; i32 changement suivant de la même case de hachage, −1 : fin
%define EE_SIZE         16
%define EDITS_FILE_MAX  (EH_SIZE + EDITS_MAX * EE_SIZE)

%ifdef PART_CODE
; EDIT_BUCKET r32 cx, r32 cz, r32 sortie, r32 temporaire : case de hachage de la colonne (cx, cz)
%macro EDIT_BUCKET 4
        imul    %3, %1, 73856093
        imul    %4, %2, 19349663
        xor     %3, %4
        and     %3, EDIT_BUCKETS - 1
%endmacro

edits_init:
        sub     rsp, 40
        mov     ecx, EDITS_FILE_MAX
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [edits_area], rax
        mov     dword [rax + EH_COUNT], 0
        mov     ecx, EDIT_BUCKETS * 4
        call    platform_alloc
        test    rax, rax
        jz      .fail
        mov     [edits_heads], rax
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        xor     eax, eax
        add     rsp, 40
        ret

edits_memory:
        mov     rax, [edits_area]
        mov     edx, EDITS_FILE_MAX
        ret

edits_loaded:
        mov     rax, [edits_area]
        cmp     rcx, EH_SIZE
        jl      .refused
        cmp     dword [rax + EH_MAGIC], EDITS_MAGIC
        jne     .refused
        cmp     dword [rax + EH_VERSION], EDITS_VERSION
        jne     .refused
        mov     edx, [rax + EH_COUNT]
        cmp     edx, EDITS_MAX
        ja      .refused
        shl     rdx, 4                          ; × EE_SIZE
        add     rdx, EH_SIZE
        cmp     rcx, rdx
        jl      .refused                        ; fichier tronqué
        mov     byte [edits_valid], 1
        ret
.refused:
        mov     dword [rax + EH_COUNT], 0
        mov     byte [edits_valid], 0
        ret

edits_begin:
        push    rbx
        push    rdi
        mov     rax, [edits_area]
        cmp     byte [edits_valid], 0
        je      .empty
        cmp     [rax + EH_SEED], ecx
        je      .keep
.empty:
        mov     dword [rax + EH_COUNT], 0       ; autre monde (ou rien de lu) : rien à remettre
.keep:
        mov     dword [rax + EH_MAGIC], EDITS_MAGIC
        mov     dword [rax + EH_VERSION], EDITS_VERSION
        mov     [rax + EH_SEED], ecx
        ; chaînes : vides, puis chaque changement en tête de la chaîne de sa colonne
        mov     rdi, [edits_heads]
        push    rdi
        mov     ecx, EDIT_BUCKETS
        mov     eax, -1
        rep     stosd
        pop     rdi
        mov     r8, [edits_area]
        lea     r9, [r8 + EH_SIZE]              ; changement
        xor     r10d, r10d                      ; numéro
.entry:
        cmp     r10d, [r8 + EH_COUNT]
        jae     .done
        mov     ecx, [r9 + EE_X]
        sar     ecx, CHUNK_SHIFT
        mov     edx, [r9 + EE_Z]
        sar     edx, CHUNK_SHIFT
        EDIT_BUCKET ecx, edx, ebx, eax
        mov     eax, [rdi + rbx*4]
        mov     [r9 + EE_NEXT], eax
        mov     [rdi + rbx*4], r10d
        add     r9, EE_SIZE
        inc     r10d
        jmp     .entry
.done:
        pop     rdi
        pop     rbx
        ret

edits_record:
        push    rbx
        push    rsi
        push    rdi
        mov     esi, ecx                        ; x
        mov     edi, r8d                        ; z
        mov     r10d, ecx
        sar     r10d, CHUNK_SHIFT
        mov     r11d, r8d
        sar     r11d, CHUNK_SHIFT
        EDIT_BUCKET r10d, r11d, ebx, eax
        mov     r8, [edits_area]
        mov     r10, [edits_heads]
        mov     eax, [r10 + rbx*4]              ; déjà changé à cet endroit ?
.search:
        test    eax, eax
        js      .append
        mov     r11d, eax
        shl     r11, 4
        lea     r11, [r8 + r11 + EH_SIZE]
        cmp     [r11 + EE_X], esi
        jne     .next
        cmp     [r11 + EE_Z], edi
        jne     .next
        cmp     [r11 + EE_Y], dl
        jne     .next
        mov     [r11 + EE_BLOCK], r9b           ; oui : nouveau bloc
        jmp     .recorded
.next:
        mov     eax, [r11 + EE_NEXT]
        jmp     .search
.append:
        mov     eax, [r8 + EH_COUNT]
        cmp     eax, EDITS_MAX
        jae     .full
        inc     dword [r8 + EH_COUNT]
        mov     r11d, eax
        shl     r11, 4
        lea     r11, [r8 + r11 + EH_SIZE]
        mov     [r11 + EE_X], esi
        mov     [r11 + EE_Z], edi
        mov     [r11 + EE_Y], dl
        mov     [r11 + EE_BLOCK], r9b
        mov     word [r11 + 10], 0
        mov     ecx, [r10 + rbx*4]
        mov     [r11 + EE_NEXT], ecx
        mov     [r10 + rbx*4], eax
.recorded:
        mov     eax, 1
        jmp     .return
.full:
        xor     eax, eax
.return:
        pop     rdi
        pop     rsi
        pop     rbx
        ret

edits_apply:
        push    rbx
        push    rsi
        mov     r10d, ecx
        mov     r11d, edx
        EDIT_BUCKET r10d, r11d, ebx, eax
        mov     rsi, [edits_area]
        mov     rax, [edits_heads]
        mov     eax, [rax + rbx*4]
.entry:
        test    eax, eax
        js      .done
        mov     r9d, eax
        shl     r9, 4
        lea     r9, [rsi + r9 + EH_SIZE]
        mov     ecx, [r9 + EE_X]
        mov     edx, [r9 + EE_Z]
        mov     eax, ecx
        sar     eax, CHUNK_SHIFT
        cmp     eax, r10d
        jne     .next                           ; autre colonne, même case de hachage
        mov     eax, edx
        sar     eax, CHUNK_SHIFT
        cmp     eax, r11d
        jne     .next
        movzx   eax, byte [r9 + EE_Y]
        shl     eax, 8
        and     edx, CHUNK_SIZE - 1
        shl     edx, 4
        add     eax, edx
        and     ecx, CHUNK_SIZE - 1
        add     eax, ecx
        movzx   ecx, byte [r9 + EE_BLOCK]
        mov     [r8 + rax], cl
.next:
        mov     eax, [r9 + EE_NEXT]
        jmp     .entry
.done:
        pop     rsi
        pop     rbx
        ret

edits_count:
        mov     rax, [edits_area]
        mov     eax, [rax + EH_COUNT]
        ret

edits_prepare:
        mov     rax, [edits_area]
        mov     edx, [rax + EH_COUNT]
        shl     edx, 4
        add     edx, EH_SIZE
        ret

%endif

%ifdef PART_DATA
        align   8
edits_area:             dq 0                    ; en-tête et changements (contenu du fichier)
edits_heads:            dq 0                    ; premier changement de chaque case de hachage, −1 : aucun
edits_valid:            db 0                    ; 1 = le fichier lu est correct
%endif
