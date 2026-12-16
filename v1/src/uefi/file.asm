; file.asm — fichiers sur le volume de démarrage (la partition FAT de la clé ou du SSD).
;
;   eax = fs_init()                                     1 = volume accessible (crée le dossier \VOXELASM)
;   eax = file_save(rcx = chemin CHAR16, rdx = données, r8 = taille)   1 = écrit en entier
;   rax = file_load(rcx = chemin CHAR16, rdx = tampon, r8 = taille max) octets lus, −1 = absent ou erreur
;
; Chemins absolus depuis la racine du volume, séparateur « \ ». file_save remplace le fichier entier
; (il supprime l'ancien d'abord, pour ne pas laisser de reste d'une version plus longue).
; En mode système, les mêmes appels passent par nos pilotes : fat_save et fat_load (kernel/fat.asm).

%ifdef PART_CODE

fs_init:
        sub     rsp, 40                         ; 32 d'espace fantôme + 5e argument
        ; volume d'où le jeu a été chargé : LoadedImage → DeviceHandle → SimpleFileSystem
        mov     rcx, [image_handle]
        lea     rdx, [loaded_image_guid]
        lea     r8, [loaded_image]
        mov     rax, [boot_services]
        call    [rax + BS_HANDLE_PROTOCOL]
        test    rax, rax
        jnz     .fail
        mov     rcx, [loaded_image]
        mov     rcx, [rcx + LI_DEVICE_HANDLE]
        lea     rdx, [simple_fs_guid]
        lea     r8, [simple_fs]
        mov     rax, [boot_services]
        call    [rax + BS_HANDLE_PROTOCOL]
        test    rax, rax
        jnz     .fail
        mov     rcx, [simple_fs]
        lea     rdx, [fs_root]
        call    [rcx + SFS_OPEN_VOLUME]
        test    rax, rax
        jnz     .fail
        ; dossier du jeu (créé s'il n'existe pas)
        mov     rcx, [fs_root]
        lea     rdx, [fs_dir]
        lea     r8, [path_game_dir]
        mov     r9, FILE_MODE_READ | FILE_MODE_WRITE | FILE_MODE_CREATE
        mov     qword [rsp + 32], FILE_DIRECTORY
        call    [rcx + FILE_OPEN]
        test    rax, rax
        jnz     .root_only
        mov     rcx, [fs_dir]
        call    [rcx + FILE_CLOSE]
.root_only:
        mov     eax, 1
        add     rsp, 40
        ret
.fail:
        mov     qword [fs_root], 0
        xor     eax, eax
        add     rsp, 40
        ret

file_save:
        cmp     byte [system_mode], 0           ; mode système : nos propres pilotes de disques (kernel/fat.asm)
        jne     fat_save
.firmware:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 56                         ; 32 + 5e argument + poignée + taille
        mov     r12, rcx                        ; chemin
        mov     rsi, rdx                        ; données
        mov     rdi, r8                         ; taille
        mov     rcx, [fs_root]
        test    rcx, rcx
        jz      .fail
        ; ancien fichier : supprimé (Delete ferme aussi la poignée)
        lea     rdx, [rsp + 40]
        mov     r8, r12
        mov     r9, FILE_MODE_READ | FILE_MODE_WRITE
        mov     qword [rsp + 32], 0
        call    [rcx + FILE_OPEN]
        test    rax, rax
        jnz     .create
        mov     rcx, [rsp + 40]
        call    [rcx + FILE_DELETE]
.create:
        mov     rcx, [fs_root]
        lea     rdx, [rsp + 40]
        mov     r8, r12
        mov     r9, FILE_MODE_READ | FILE_MODE_WRITE | FILE_MODE_CREATE
        mov     qword [rsp + 32], 0
        call    [rcx + FILE_OPEN]
        test    rax, rax
        jnz     .fail
        mov     [rsp + 48], rdi
        mov     rcx, [rsp + 40]
        lea     rdx, [rsp + 48]
        mov     r8, rsi
        call    [rcx + FILE_WRITE]
        mov     rbx, rax
        mov     rcx, [rsp + 40]
        call    [rcx + FILE_CLOSE]              ; écrit aussi les données sur le disque
        test    rbx, rbx
        jnz     .fail
        cmp     [rsp + 48], rdi
        jne     .fail
        mov     eax, 1
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 56
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

file_load:
        cmp     byte [system_mode], 0
        jne     fat_load
.firmware:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 64                         ; 32 + 5e argument + poignée + taille
        mov     rsi, rdx                        ; tampon
        mov     rdi, r8                         ; taille max
        mov     r8, rcx                         ; chemin
        mov     rcx, [fs_root]
        test    rcx, rcx
        jz      .fail
        lea     rdx, [rsp + 40]
        mov     r9d, FILE_MODE_READ
        mov     qword [rsp + 32], 0
        call    [rcx + FILE_OPEN]
        test    rax, rax
        jnz     .fail
        mov     [rsp + 48], rdi
        mov     rcx, [rsp + 40]
        lea     rdx, [rsp + 48]
        mov     r8, rsi
        call    [rcx + FILE_READ]
        mov     rbx, rax
        mov     rcx, [rsp + 40]
        call    [rcx + FILE_CLOSE]
        test    rbx, rbx
        jnz     .fail
        mov     rax, [rsp + 48]
        jmp     .return
.fail:
        mov     rax, -1
.return:
        add     rsp, 64
        pop     rdi
        pop     rsi
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   8
loaded_image:           dq 0
simple_fs:              dq 0
fs_root:                dq 0                    ; EFI_FILE_PROTOCOL du volume, 0 = indisponible
fs_dir:                 dq 0
loaded_image_guid:      GUID LOADED_IMAGE_GUID_VALUE
simple_fs_guid:         GUID SIMPLE_FS_GUID_VALUE
path_game_dir:          WSTR `\\VOXELASM`
%endif
