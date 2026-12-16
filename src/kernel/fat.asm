; fat.asm — fichiers en mode système : partitions (GPT, MBR) et volume FAT32 de démarrage, en lecture et écriture.
;
;   volume_find()          (disks_init) cherche, sur chaque disque, la partition FAT32 qui porte \VOXELASM\DISQUE.ID
;                          avec la marque écrite avant ExitBootServices (disks_prepare) ; affiche le résultat
;   volume_lost(rcx = disque)    disque disparu (clé débranchée) : plus de volume s'il était dessus
;   rax = fat_load(rcx = chemin CHAR16, rdx = tampon, r8 = taille max)   octets lus, −1 = absent ou erreur
;   eax = fat_save(rcx = chemin CHAR16, rdx = données, r8 = taille)      1 = écrit en entier
;
; Mêmes règles que file.asm : chemins absolus « \DOSSIER\FICHIER.EXT » en noms courts (8.3), le dossier existe
; déjà (créé par le firmware), fat_save remplace le fichier entier. Ordre d'écriture prudent contre une coupure :
; nouvelles données dans des clusters libres, puis la table FAT (toutes ses copies), puis l'entrée du dossier qui
; bascule vers les nouvelles données, et seulement ensuite l'ancienne chaîne est libérée. Une coupure laisse
; donc l'ancien fichier ou le nouveau, au pire des clusters perdus (que fsck récupère). Le secteur FSInfo
; (clusters libres, prochain libre) est tenu à jour s'il est valide.
;
; Tampons : sec_buf (secteurs de dossier, partitions), fat_buf (un secteur de la table, gardé en cache),
; io_buf (un cluster de données, 64 Kio au plus).

%define FAT_EOC         0x0FFFFFFF
%define PART_MAX        16

%ifdef PART_CODE

volume_find:
        sub     rsp, 40
        call    volume_search
        lea     rcx, [msg_vol_found]
        test    eax, eax
        jnz     .message
        lea     rcx, [msg_vol_none]
        cmp     byte [disk_token_ok], 0
        jne     .message
        lea     rcx, [msg_vol_no_token]
.message:
        call    console_print
        add     rsp, 40
        ret

volume_lost:
        cmp     [vol_disk], rcx
        jne     .return
        mov     qword [vol_disk], 0
.return:
        ret

; eax = volume_search() : 1 si le volume de démarrage est monté (vol_…)
volume_search:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40 + 32
        mov     qword [vol_disk], 0
        cmp     byte [disk_token_ok], 0
        je      .none
        cmp     qword [io_buf], 0
        je      .none
        lea     rdi, [disks]
.disk:
        cmp     byte [rdi + DK_OK], 1
        jne     .next_disk
        call    part_scan
        mov     r12d, eax
        xor     ebx, ebx
.part:
        cmp     ebx, r12d
        jae     .next_disk
        lea     rax, [part_list]
        mov     rdx, [rax + rbx*8]
        call    vol_mount
        test    eax, eax
        jz      .next_part
        lea     rcx, [path_disk_id]             ; la marque est-elle là ?
        lea     rdx, [rsp + 40]
        mov     r8d, 32
        call    fat_load
        cmp     rax, 16
        jne     .unmount
        mov     rax, [rsp + 40]
        cmp     rax, [disk_token]
        jne     .unmount
        mov     rax, [rsp + 48]
        cmp     rax, [disk_token + 8]
        jne     .unmount
        mov     eax, 1
        jmp     .return
.unmount:
        mov     qword [vol_disk], 0
.next_part:
        inc     ebx
        jmp     .part
.next_disk:
        add     rdi, DK_SIZE
        lea     rax, [disks + DISKS_MAX * DK_SIZE]
        cmp     rdi, rax
        jb      .disk
.none:
        xor     eax, eax
.return:
        add     rsp, 40 + 32
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = part_scan(rdi = disque) : débuts des partitions candidates dans part_list (nombre rendu)
; FAT32 sans table (« superfloppy »), table GPT (entrées d'un type non nul), ou MBR (hors partitions étendues).
part_scan:
        push    rbx
        push    rsi
        push    r12
        push    r13
        push    r14
        sub     rsp, 64                         ; (32 d'espace fantôme, puis variables)
        xor     ebx, ebx                        ; candidates
        mov     rcx, rdi
        xor     edx, edx
        mov     r8d, 1
        mov     r9, [sec_buf]
        call    disk_read
        test    eax, eax
        jz      .return
        mov     rsi, [sec_buf]
        mov     rax, 0x2020203233544146         ; « FAT32   » : volume sans table de partitions
        cmp     [rsi + 82], rax
        jne     .table
        lea     rax, [part_list]
        mov     qword [rax], 0
        mov     ebx, 1
        jmp     .return
.table:
        cmp     word [rsi + 510], 0xAA55
        jne     .return
        cmp     byte [rsi + 446 + 4], 0xEE      ; MBR protecteur : table GPT
        je      .gpt
        xor     ecx, ecx
.mbr:
        mov     edx, ecx
        shl     edx, 4
        lea     rdx, [rsi + rdx + 446]          ; entrée de 16 octets
        movzx   eax, byte [rdx + 4]
        test    eax, eax
        jz      .mbr_next
        cmp     eax, 0x05                       ; étendues
        je      .mbr_next
        cmp     eax, 0x0F
        je      .mbr_next
        cmp     eax, 0x85
        je      .mbr_next
        mov     eax, [rdx + 8]
        test    eax, eax
        jz      .mbr_next
        lea     rdx, [part_list]
        mov     [rdx + rbx*8], rax
        inc     ebx
.mbr_next:
        inc     ecx
        cmp     ecx, 4
        jb      .mbr
        jmp     .return
.gpt:
        mov     rcx, rdi                        ; en-tête GPT (secteur 1)
        mov     edx, 1
        mov     r8d, 1
        mov     r9, [sec_buf]
        call    disk_read
        test    eax, eax
        jz      .return
        mov     rax, 0x5452415020494645         ; « EFI PART »
        cmp     [rsi], rax
        jne     .return
        mov     r12, [rsi + 72]                 ; premier secteur des entrées
        mov     r13d, [rsi + 80]                ; nombre d'entrées
        cmp     r13d, 128
        jbe     .count
        mov     r13d, 128
.count:
        mov     r14d, [rsi + 84]                ; taille d'une entrée
        cmp     r14d, 128
        jb      .return
        movzx   ecx, byte [rdi + DK_SHIFT]
        mov     eax, 1
        shl     eax, cl
        cmp     r14d, eax
        ja      .return
        mov     qword [rsp + 40], -1            ; secteur lu en dernier
        xor     r9d, r9d                        ; numéro de l'entrée
.entry:
        cmp     r9d, r13d
        jae     .return
        mov     eax, r9d
        imul    eax, r14d                       ; position en octets
        movzx   ecx, byte [rdi + DK_SHIFT]
        mov     edx, eax
        shr     edx, cl
        add     rdx, r12                        ; secteur…
        mov     r10d, 1
        shl     r10d, cl
        dec     r10d
        and     eax, r10d                       ; … et position dans le secteur
        mov     [rsp + 48], eax
        cmp     rdx, [rsp + 40]
        je      .entry_read
        mov     [rsp + 40], rdx
        mov     [rsp + 56], r9d
        mov     rcx, rdi
        mov     r8d, 1
        mov     r9, [sec_buf]
        call    disk_read
        mov     r9d, [rsp + 56]
        test    eax, eax
        jz      .return
.entry_read:
        mov     eax, [rsp + 48]
        lea     rdx, [rsi + rax]
        mov     rax, [rdx]                      ; type nul : entrée libre
        or      rax, [rdx + 8]
        jz      .entry_next
        mov     rax, [rdx + 32]                 ; premier secteur
        lea     rdx, [part_list]
        mov     [rdx + rbx*8], rax
        inc     ebx
        cmp     ebx, PART_MAX
        jae     .return
.entry_next:
        inc     r9d
        jmp     .entry
.return:
        mov     eax, ebx
        add     rsp, 64
        pop     r14
        pop     r13
        pop     r12
        pop     rsi
        pop     rbx
        ret

; eax = vol_mount(rdi = disque, rdx = premier secteur de la partition) : 1 si c'est un volume FAT32 utilisable
vol_mount:
        push    rbx
        push    rsi
        push    r12
        sub     rsp, 32
        mov     [vol_disk], rdi
        mov     r12, rdx
        call    read_sec
        test    eax, eax
        jz      .fail
        mov     rsi, [sec_buf]
        cmp     word [rsi + 510], 0xAA55
        jne     .fail
        movzx   ecx, byte [rdi + DK_SHIFT]
        mov     eax, 1
        shl     eax, cl
        movzx   edx, word [rsi + 11]            ; octets par secteur = ceux du disque
        cmp     edx, eax
        jne     .fail
        mov     [vol_bps], eax
        movzx   eax, byte [rsi + 13]            ; secteurs par cluster : puissance de 2
        test    eax, eax
        jz      .fail
        lea     edx, [rax - 1]
        test    eax, edx
        jnz     .fail
        mov     [vol_spc], eax
        shl     eax, cl
        cmp     eax, IO_BYTES
        ja      .fail
        mov     [vol_cbytes], eax
        cmp     word [rsi + 17], 0              ; FAT32 : pas de dossier racine fixe ni de FAT 16 bits
        jne     .fail
        cmp     word [rsi + 22], 0
        jne     .fail
        movzx   eax, byte [rsi + 16]            ; copies de la FAT
        test    eax, eax
        jz      .fail
        cmp     eax, 4
        ja      .fail
        mov     [vol_nfats], eax
        mov     eax, [rsi + 36]                 ; secteurs par FAT
        test    eax, eax
        jz      .fail
        mov     [vol_fat_size], eax
        movzx   ebx, word [rsi + 14]            ; secteurs réservés
        test    ebx, ebx
        jz      .fail
        lea     rax, [r12 + rbx]
        mov     [vol_fat], rax
        mov     eax, [vol_fat_size]
        imul    eax, [vol_nfats]
        add     rax, [vol_fat]
        mov     [vol_data], rax
        movzx   eax, word [rsi + 19]            ; secteurs du volume
        test    eax, eax
        jnz     .total
        mov     eax, [rsi + 32]
.total:
        mov     edx, [vol_fat_size]
        imul    edx, [vol_nfats]
        add     edx, ebx                        ; avant les données
        sub     eax, edx
        jbe     .fail
        xor     edx, edx
        div     dword [vol_spc]
        add     eax, 2                          ; clusters 2 à N + 1
        mov     edx, [vol_fat_size]             ; (pas plus que la FAT n'en décrit)
        movzx   ecx, byte [rdi + DK_SHIFT]
        shl     rdx, cl
        shr     rdx, 2
        cmp     rax, rdx
        jbe     .clusters
        mov     eax, edx
.clusters:
        cmp     eax, 3
        jb      .fail
        mov     [vol_clusters], eax
        mov     eax, [rsi + 44]                 ; dossier racine
        cmp     eax, 2
        jb      .fail
        cmp     eax, [vol_clusters]
        jae     .fail
        mov     [vol_root], eax
        mov     dword [fat_sector], -1
        mov     byte [fat_dirty], 0
        mov     qword [vol_fsinfo], 0
        mov     dword [vol_free], -1
        mov     dword [vol_next], 2
        movzx   eax, word [rsi + 48]            ; FSInfo
        test    eax, eax
        jz      .ok
        cmp     eax, ebx
        jae     .ok
        lea     rdx, [r12 + rax]
        mov     rbx, rdx
        call    read_sec
        test    eax, eax
        jz      .fail
        call    fsinfo_valid
        test    eax, eax
        jz      .ok
        mov     [vol_fsinfo], rbx
        mov     eax, [rsi + 488]
        mov     [vol_free], eax
        mov     eax, [rsi + 492]
        mov     [vol_next], eax
.ok:
        mov     eax, 1
        jmp     .return
.fail:
        mov     qword [vol_disk], 0
        xor     eax, eax
.return:
        add     rsp, 32
        pop     r12
        pop     rsi
        pop     rbx
        ret

; eax = fsinfo_valid() : 1 si sec_buf contient un secteur FSInfo (feuille)
fsinfo_valid:
        mov     rax, [sec_buf]
        cmp     dword [rax], 0x41615252
        jne     .no
        cmp     dword [rax + 484], 0x61417272
        jne     .no
        cmp     dword [rax + 508], 0xAA550000
        jne     .no
        mov     eax, 1
        ret
.no:
        xor     eax, eax
        ret

; eax = read_sec(rdx = secteur) / write_sec(rdx = secteur) : un secteur du volume ↔ sec_buf
read_sec:
        sub     rsp, 40
        mov     rcx, [vol_disk]
        mov     r8d, 1
        mov     r9, [sec_buf]
        call    disk_read
        add     rsp, 40
        ret
write_sec:
        sub     rsp, 40
        mov     rcx, [vol_disk]
        mov     r8d, 1
        mov     r9, [sec_buf]
        call    disk_write
        add     rsp, 40
        ret

; rax = clu_lba(ecx = cluster) : premier secteur du cluster (feuille)
clu_lba:
        lea     eax, [rcx - 2]
        imul    rax, qword [vol_spc_q]
        add     rax, [vol_data]
        ret

; --- Table FAT ---

; rax = fat_entry(ecx = cluster) : adresse de son entrée dans fat_buf (0 : erreur de lecture)
fat_entry:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, ecx
        shl     ebx, 2                          ; position en octets
        mov     rcx, [vol_disk]
        movzx   ecx, byte [rcx + DK_SHIFT]
        mov     esi, ebx
        shr     esi, cl                         ; secteur dans la FAT
        mov     eax, [vol_bps]
        dec     eax
        and     ebx, eax                        ; position dans le secteur
        cmp     esi, [fat_sector]
        je      .found
        call    fat_flush
        test    eax, eax
        jz      .fail
        mov     dword [fat_sector], -1
        mov     rcx, [vol_disk]
        mov     edx, esi
        add     rdx, [vol_fat]
        mov     r8d, 1
        mov     r9, [fat_buf]
        call    disk_read
        test    eax, eax
        jz      .fail
        mov     [fat_sector], esi
.found:
        mov     rax, [fat_buf]
        add     rax, rbx
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; eax = fat_flush() : secteur modifié de la table écrit dans chacune de ses copies (1 = réussi)
fat_flush:
        push    rbx
        sub     rsp, 32
        mov     eax, 1
        cmp     byte [fat_dirty], 0
        je      .return
        xor     ebx, ebx
.copy:
        cmp     ebx, [vol_nfats]
        jae     .done
        mov     eax, ebx
        imul    eax, [vol_fat_size]
        add     eax, [fat_sector]
        mov     edx, eax
        add     rdx, [vol_fat]
        mov     rcx, [vol_disk]
        mov     r8d, 1
        mov     r9, [fat_buf]
        call    disk_write
        test    eax, eax
        jz      .return
        inc     ebx
        jmp     .copy
.done:
        mov     byte [fat_dirty], 0
        mov     eax, 1
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = fat_get(ecx = cluster) : cluster suivant (FAT_EOC si erreur)
fat_get:
        sub     rsp, 40
        call    fat_entry
        test    rax, rax
        jz      .error
        mov     eax, [rax]
        and     eax, 0x0FFFFFFF
        add     rsp, 40
        ret
.error:
        mov     eax, FAT_EOC
        add     rsp, 40
        ret

; eax = fat_set(ecx = cluster, edx = valeur) : 1 = réussi (les 4 bits hauts de l'entrée sont gardés)
fat_set:
        push    rbx
        sub     rsp, 32
        mov     ebx, edx
        call    fat_entry
        test    rax, rax
        jz      .return
        mov     edx, [rax]
        and     edx, 0xF0000000
        and     ebx, 0x0FFFFFFF
        or      edx, ebx
        mov     [rax], edx
        mov     byte [fat_dirty], 1
        mov     eax, 1
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = fat_alloc() : cluster libre, marqué fin de chaîne (0 : volume plein ou erreur)
fat_alloc:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, [vol_next]
        mov     esi, [vol_clusters]
        sub     esi, 2                          ; clusters à essayer
.try:
        cmp     ebx, 2
        jb      .wrap
        cmp     ebx, [vol_clusters]
        jb      .check
.wrap:
        mov     ebx, 2
.check:
        mov     ecx, ebx
        call    fat_entry
        test    rax, rax
        jz      .none
        test    dword [rax], 0x0FFFFFFF
        jz      .found
        inc     ebx
        dec     esi
        jnz     .try
.none:
        xor     eax, eax
        jmp     .return
.found:
        mov     ecx, ebx
        mov     edx, FAT_EOC
        call    fat_set
        test    eax, eax
        jz      .none
        lea     eax, [rbx + 1]
        mov     [vol_next], eax
        cmp     dword [vol_free], -1
        je      .counted
        dec     dword [vol_free]
.counted:
        mov     eax, ebx
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; fat_free_chain(ecx = premier cluster) : chaîne rendue libre
fat_free_chain:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, ecx
        mov     esi, [vol_clusters]             ; (garde-fou contre une chaîne qui boucle)
.next:
        cmp     ebx, 2
        jb      .return
        cmp     ebx, [vol_clusters]
        jae     .return
        mov     ecx, ebx
        call    fat_get
        mov     [rsp + 32], eax
        mov     ecx, ebx
        xor     edx, edx
        call    fat_set
        test    eax, eax
        jz      .return
        cmp     dword [vol_free], -1
        je      .counted
        inc     dword [vol_free]
.counted:
        mov     ebx, [rsp + 32]
        dec     esi
        jnz     .next
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; --- Chemins et dossiers ---

; eax = path_next() : composant suivant du chemin [path_pos] en nom court dans path_name (11 octets) ;
; 1 = valide, 0 = invalide ; path_last = 1 si c'était le dernier (feuille)
path_next:
        push    rsi
        push    rdi
        mov     rsi, [path_pos]
        lea     rdi, [path_name]
        mov     rax, 0x2020202020202020
        mov     [rdi], rax
        mov     dword [rdi + 7], 0x20202020
.skip:
        cmp     word [rsi], '\'
        jne     .start
        add     rsi, 2
        jmp     .skip
.start:
        xor     ecx, ecx                        ; position dans la partie
        xor     edx, edx                        ; 0 : nom, 8 : extension
.char:
        movzx   eax, word [rsi]
        test    eax, eax
        jz      .end
        cmp     eax, '\'
        je      .end
        add     rsi, 2
        cmp     eax, '.'
        jne     .plain
        test    edx, edx
        jnz     .invalid
        test    ecx, ecx
        jz      .invalid
        mov     edx, 8
        xor     ecx, ecx
        jmp     .char
.plain:
        cmp     eax, 'a'
        jb      .upper
        cmp     eax, 'z'
        ja      .upper
        sub     eax, 32
.upper:
        cmp     eax, 0x20
        jbe     .invalid
        cmp     eax, 0x7E
        ja      .invalid
        mov     r8d, 8                          ; 8 caractères de nom, 3 d'extension
        test    edx, edx
        jz      .limit
        mov     r8d, 3
.limit:
        cmp     ecx, r8d
        jae     .invalid
        lea     r8d, [rdx + rcx]
        mov     [rdi + r8], al
        inc     ecx
        jmp     .char
.end:
        cmp     byte [rdi], ' '
        je      .invalid
        mov     byte [path_last], 1
        test    eax, eax
        jz      .done
        mov     byte [path_last], 0
        add     rsi, 2                          ; (le « \ » qui suit)
.done:
        mov     [path_pos], rsi
        mov     eax, 1
        pop     rdi
        pop     rsi
        ret
.invalid:
        xor     eax, eax
        pop     rdi
        pop     rsi
        ret

; eax = dir_search(ecx = premier cluster du dossier) : cherche path_name.
; 1 trouvé (entry_lba, entry_off, entry_copy), 0 absent, −1 erreur.
; Note aussi la première place libre (free_lba, free_off, free_ok) et le dernier cluster (dir_last).
dir_search:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 48
        mov     ebx, ecx
        mov     byte [free_ok], 0
        mov     r13d, [vol_clusters]            ; garde-fou
.cluster:
        cmp     ebx, 2
        jb      .error
        cmp     ebx, [vol_clusters]
        jae     .error
        mov     [dir_last], ebx
        xor     r12d, r12d                      ; secteur dans le cluster
.sector:
        cmp     r12d, [vol_spc]
        jae     .next_cluster
        mov     ecx, ebx
        call    clu_lba
        lea     rdx, [rax + r12]
        mov     [rsp + 32], rdx                 ; secteur lu
        call    read_sec
        test    eax, eax
        jz      .error
        mov     rsi, [sec_buf]
        xor     edi, edi                        ; position de l'entrée
.entry:
        cmp     edi, [vol_bps]
        jae     .next_sector
        lea     rdx, [rsi + rdi]
        movzx   eax, byte [rdx]
        test    eax, eax
        jz      .end                            ; fin du dossier
        cmp     eax, 0xE5
        je      .free
        mov     al, [rdx + 11]
        cmp     al, 0x0F                        ; nom long : sauté
        je      .next_entry
        test    al, 0x08                        ; nom du volume
        jnz     .next_entry
        mov     rax, [rdx]
        cmp     rax, [path_name]
        jne     .next_entry
        mov     eax, [rdx + 7]
        cmp     eax, [path_name + 7]
        jne     .next_entry
        mov     rax, [rsp + 32]
        mov     [entry_lba], rax
        mov     [entry_off], edi
        movups  xmm0, [rdx]
        movups  [entry_copy], xmm0
        movups  xmm0, [rdx + 16]
        movups  [entry_copy + 16], xmm0
        mov     eax, 1
        jmp     .return
.free:
        call    .note_free
.next_entry:
        add     edi, 32
        jmp     .entry
.next_sector:
        inc     r12d
        jmp     .sector
.next_cluster:
        mov     ecx, ebx
        call    fat_get
        cmp     eax, 0x0FFFFFF8
        jae     .absent
        mov     ebx, eax
        dec     r13d
        jnz     .cluster
.error:
        mov     eax, -1
        jmp     .return
.end:
        call    .note_free
.absent:
        xor     eax, eax
.return:
        add     rsp, 48
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret
.note_free:                                     ; (première place libre)
        cmp     byte [free_ok], 0
        jne     .noted
        mov     rax, [rsp + 8 + 32]
        mov     [free_lba], rax
        mov     [free_off], edi
        mov     byte [free_ok], 1
.noted:
        ret

; eax = path_parent(rcx = chemin) : dossier qui contient le dernier composant (edx = son premier cluster,
; path_name = nom du dernier composant) ; 0 = chemin invalide ou dossier absent
path_parent:
        push    rbx
        sub     rsp, 32
        mov     [path_pos], rcx
        mov     ebx, [vol_root]
.component:
        call    path_next
        test    eax, eax
        jz      .fail
        cmp     byte [path_last], 0
        jne     .found
        mov     ecx, ebx
        call    dir_search
        cmp     eax, 1
        jne     .fail
        test    byte [entry_copy + 11], 0x10    ; un dossier
        jz      .fail
        movzx   ebx, word [entry_copy + 20]
        shl     ebx, 16
        mov     bx, [entry_copy + 26]
        test    ebx, ebx
        jnz     .component
        mov     ebx, [vol_root]                 ; (« .. » vers la racine : 0)
        jmp     .component
.found:
        mov     edx, ebx
        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = vol_ready() : 1 si le volume est utilisable (cherché de nouveau s'il manque : clé rebranchée…)
vol_ready:
        sub     rsp, 40
        mov     rax, [vol_disk]
        test    rax, rax
        jz      .search
        cmp     byte [rax + DK_OK], 1
        je      .ok
.search:
        call    volume_search
        jmp     .return
.ok:
        mov     eax, 1
.return:
        add     rsp, 40
        ret

; --- Fichiers ---

fat_load:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        sub     rsp, 40
        mov     rdi, rdx
        mov     r12, r8
        mov     [rsp + 32], rcx
        mov     rax, [vol_disk]                 ; (volume_search appelle fat_load : pas de nouvelle recherche alors)
        test    rax, rax
        jz      .fail
        cmp     byte [rax + DK_OK], 1
        jne     .fail
        mov     rcx, [rsp + 32]
        call    path_parent
        test    eax, eax
        jz      .fail
        mov     ecx, edx
        call    dir_search
        cmp     eax, 1
        jne     .fail
        test    byte [entry_copy + 11], 0x10
        jnz     .fail
        mov     eax, [entry_copy + 28]          ; taille
        cmp     rax, r12
        jae     .size
        mov     r12, rax
.size:
        movzx   ebx, word [entry_copy + 20]     ; premier cluster
        shl     ebx, 16
        mov     bx, [entry_copy + 26]
        xor     r13d, r13d                      ; octets copiés
.cluster:
        cmp     r13, r12
        jae     .done
        cmp     ebx, 2
        jb      .fail
        cmp     ebx, [vol_clusters]
        jae     .fail
        mov     ecx, ebx
        call    clu_lba
        mov     rdx, rax
        mov     rcx, [vol_disk]
        mov     r8d, [vol_spc]
        mov     r9, [io_buf]
        call    disk_read
        test    eax, eax
        jz      .fail
        mov     r14, r12
        sub     r14, r13
        mov     eax, [vol_cbytes]
        cmp     r14, rax
        jbe     .copy
        mov     r14, rax
.copy:
        mov     rsi, [io_buf]
        lea     rax, [rdi + r13]
        push    rdi
        mov     rdi, rax
        mov     rcx, r14
        rep     movsb
        pop     rdi
        add     r13, r14
        mov     ecx, ebx
        call    fat_get
        mov     ebx, eax
        jmp     .cluster
.done:
        mov     rax, r12
        jmp     .return
.fail:
        mov     rax, -1
.return:
        add     rsp, 40
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

fat_save:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        push    r14
        push    r15
        sub     rsp, 48
        mov     rsi, rdx                        ; données
        mov     r12, r8                         ; taille
        mov     [rsp + 32], rcx
        mov     rax, r12                        ; (taille d'un fichier FAT : 32 bits)
        shr     rax, 32
        jnz     .fail
        call    vol_ready
        test    eax, eax
        jz      .fail
        mov     rcx, [rsp + 32]
        call    path_parent
        test    eax, eax
        jz      .fail
        mov     ecx, edx
        call    dir_search
        cmp     eax, -1
        je      .fail
        mov     [rsp + 40], al                  ; 1 : le fichier existe déjà
        xor     r15d, r15d                      ; ancienne chaîne
        test    eax, eax
        jz      .write
        test    byte [entry_copy + 11], 0x18    ; dossier ou nom de volume : refusé
        jnz     .fail
        movzx   r15d, word [entry_copy + 20]
        shl     r15d, 16
        mov     r15w, [entry_copy + 26]
.write:
        ; 1. Les données, dans des clusters libres
        xor     ebx, ebx                        ; premier cluster de la nouvelle chaîne
        xor     r14d, r14d                      ; cluster précédent
        xor     r13d, r13d                      ; octets écrits
.cluster:
        cmp     r13, r12
        jae     .table
        call    fat_alloc
        test    eax, eax
        jz      .rollback
        mov     edi, eax
        test    ebx, ebx
        jnz     .link
        mov     ebx, edi
        jmp     .fill
.link:
        mov     ecx, r14d
        mov     edx, edi
        call    fat_set
        test    eax, eax
        jz      .rollback
.fill:
        mov     r14d, edi
        mov     rcx, r12                        ; morceau : un cluster au plus, le reste à zéro
        sub     rcx, r13
        mov     eax, [vol_cbytes]
        cmp     rcx, rax
        jbe     .chunk
        mov     rcx, rax
.chunk:
        push    rsi
        push    rdi
        push    rcx
        add     rsi, r13
        mov     rdi, [io_buf]
        rep     movsb
        pop     rax
        add     r13, rax
        mov     ecx, [vol_cbytes]
        sub     ecx, eax
        xor     eax, eax
        rep     stosb
        pop     rdi
        pop     rsi
        mov     ecx, edi
        call    clu_lba
        mov     rdx, rax
        mov     rcx, [vol_disk]
        mov     r8d, [vol_spc]
        mov     r9, [io_buf]
        call    disk_write
        test    eax, eax
        jz      .rollback
        jmp     .cluster
.table:
        ; 2. La table FAT
        call    fat_flush
        test    eax, eax
        jz      .rollback
        ; 3. L'entrée du dossier (existante, ou nouvelle à la première place libre)
        call    rtc_dos
        mov     [rsp + 44], eax
        cmp     byte [rsp + 40], 0
        je      .new_entry
        mov     rdx, [entry_lba]
        call    read_sec
        test    eax, eax
        jz      .rollback
        mov     edi, [entry_off]
        add     rdi, [sec_buf]
        or      byte [rdi + 11], 0x20           ; (archive)
        jmp     .entry
.new_entry:
        cmp     byte [free_ok], 0
        jne     .slot
        call    dir_extend
        test    eax, eax
        jz      .rollback
.slot:
        mov     rdx, [free_lba]
        call    read_sec
        test    eax, eax
        jz      .rollback
        mov     edi, [free_off]
        add     rdi, [sec_buf]
        xorps   xmm0, xmm0
        movups  [rdi], xmm0
        movups  [rdi + 16], xmm0
        mov     rax, [path_name]
        mov     [rdi], rax
        mov     eax, [path_name + 7]
        mov     [rdi + 7], eax
        mov     byte [rdi + 11], 0x20
        mov     eax, [rsp + 44]
        mov     [rdi + 14], eax                 ; création : heure, date
        mov     rax, [free_lba]
        mov     [entry_lba], rax
.entry:
        mov     eax, [rsp + 44]
        mov     [rdi + 22], eax                 ; modification : heure, date
        shr     eax, 16
        mov     [rdi + 18], ax                  ; dernier accès
        mov     eax, ebx
        shr     eax, 16
        mov     [rdi + 20], ax
        mov     [rdi + 26], bx
        mov     [rdi + 28], r12d
        mov     rdx, [entry_lba]
        call    write_sec
        test    eax, eax
        jz      .rollback
        ; 4. L'ancienne chaîne, rendue libre
        test    r15d, r15d
        jz      .fsinfo
        mov     ecx, r15d
        call    fat_free_chain
        call    fat_flush
.fsinfo:
        ; 5. FSInfo, puis le cache du disque vidé
        mov     rdx, [vol_fsinfo]
        test    rdx, rdx
        jz      .flush
        call    read_sec
        test    eax, eax
        jz      .flush
        call    fsinfo_valid
        test    eax, eax
        jz      .flush
        mov     rax, [sec_buf]
        mov     edx, [vol_free]
        mov     [rax + 488], edx
        mov     edx, [vol_next]
        mov     [rax + 492], edx
        mov     rdx, [vol_fsinfo]
        call    write_sec
.flush:
        mov     rcx, [vol_disk]
        call    disk_flush
        mov     eax, 1
        jmp     .return
.rollback:                                      ; (l'entrée du dossier n'a pas changé : l'ancien fichier reste)
        test    ebx, ebx
        jz      .fail
        mov     ecx, ebx
        call    fat_free_chain
        call    fat_flush
.fail:
        xor     eax, eax
.return:
        add     rsp, 48
        pop     r15
        pop     r14
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = dir_extend() : dossier plein → un cluster de plus (mis à zéro), place libre à son début (1 = réussi)
dir_extend:
        push    rbx
        sub     rsp, 32
        call    fat_alloc
        test    eax, eax
        jz      .return
        mov     ebx, eax
        push    rdi
        mov     rdi, [io_buf]
        mov     ecx, [vol_cbytes]
        xor     eax, eax
        rep     stosb
        pop     rdi
        mov     ecx, ebx
        call    clu_lba
        mov     [free_lba], rax
        mov     dword [free_off], 0
        mov     byte [free_ok], 1
        mov     rdx, rax
        mov     rcx, [vol_disk]
        mov     r8d, [vol_spc]
        mov     r9, [io_buf]
        call    disk_write
        test    eax, eax
        jz      .return
        mov     ecx, [dir_last]
        mov     edx, ebx
        call    fat_set
        test    eax, eax
        jz      .return
        call    fat_flush
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = rtc_dos() : date et heure de l'horloge CMOS au format FAT (date << 16 | heure) (feuille)
rtc_dos:
        push    rbx
        mov     ecx, 100000
.uip:                                           ; mise à jour de l'horloge en cours : attendre
        mov     al, 0x0A
        out     0x70, al
        in      al, 0x71
        test    al, 0x80
        jz      .read
        dec     ecx
        jnz     .uip
.read:
        mov     al, 0x0B
        out     0x70, al
        in      al, 0x71
        mov     bl, al                          ; état B : bit 2 binaire, bit 1 24 heures
        xor     r8d, r8d
        lea     r9, [rtc_regs]
        lea     r10, [rtc_values]
.reg:
        mov     al, [r9 + r8]
        out     0x70, al
        in      al, 0x71
        mov     ah, al
        test    bl, 4
        jnz     .binary
        and     ah, 0x80                        ; (bit « après-midi » de l'heure)
        and     al, 0x7F
        movzx   edx, al
        shr     edx, 4
        imul    edx, edx, 10
        and     al, 15
        add     al, dl
        or      al, ah
.binary:
        mov     [r10 + r8], al
        inc     r8d
        cmp     r8d, 6
        jb      .reg
        movzx   eax, byte [r10 + 2]             ; heure
        test    bl, 2
        jnz     .hour24
        mov     edx, eax
        and     eax, 0x7F
        cmp     eax, 12
        jne     .pm
        xor     eax, eax
.pm:
        test    edx, 0x80
        jz      .hour24
        add     eax, 12
.hour24:
        and     eax, 31
        shl     eax, 11
        movzx   edx, byte [r10 + 1]             ; minutes
        shl     edx, 5
        or      eax, edx
        movzx   edx, byte [r10]                 ; secondes / 2
        shr     edx, 1
        or      eax, edx
        movzx   edx, byte [r10 + 5]             ; année (20xx) depuis 1980
        add     edx, 20
        shl     edx, 9
        movzx   ecx, byte [r10 + 4]             ; mois
        shl     ecx, 5
        or      edx, ecx
        movzx   ecx, byte [r10 + 3]             ; jour
        or      edx, ecx
        shl     edx, 16
        or      eax, edx
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   8
vol_disk:               dq 0                    ; disque du volume de démarrage (0 : aucun)
vol_fat:                dq 0                    ; premier secteur de la FAT
vol_data:               dq 0                    ; premier secteur du cluster 2
vol_fsinfo:             dq 0                    ; secteur FSInfo (0 : aucun)
vol_spc_q:                                      ; (secteurs par cluster, lu sur 64 bits par clu_lba)
vol_spc:                dd 0, 0
vol_bps:                dd 0
vol_cbytes:             dd 0
vol_nfats:              dd 0
vol_fat_size:           dd 0
vol_root:               dd 0
vol_clusters:           dd 0                    ; numéro du dernier cluster + 1
vol_free:               dd 0                    ; clusters libres (−1 : inconnu)
vol_next:               dd 0                    ; prochain cluster libre probable
fat_sector:             dd -1                   ; secteur de la FAT dans fat_buf
dir_last:               dd 0
entry_off:              dd 0
free_off:               dd 0
        align   8
entry_lba:              dq 0
free_lba:               dq 0
path_pos:               dq 0
entry_copy:             times 32 db 0
part_list:              times PART_MAX dq 0
path_name:              times 12 db 0
fat_dirty:              db 0
free_ok:                db 0
path_last:              db 0
rtc_regs:               db 0x00, 0x02, 0x04, 0x07, 0x08, 0x09    ; secondes, minutes, heure, jour, mois, année
rtc_values:             times 6 db 0
        align   2
msg_vol_found:          WSTR `Sauvegardes : volume de demarrage retrouve.\r\n`
msg_vol_none:           WSTR `Sauvegardes : volume de demarrage introuvable (pas de sauvegarde).\r\n`
msg_vol_no_token:       WSTR `Sauvegardes : marque du volume non ecrite (pas de sauvegarde).\r\n`

%endif
