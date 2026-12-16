; disk.asm — disques en mode système : SATA (AHCI), NVMe, et la table des disques (clés USB : msc.asm).
;
;   disks_prepare()   (avant ExitBootServices, après usb_prepare) tampons d'échange dans la réserve DMA ;
;                     marque du volume de démarrage écrite par le firmware (\VOXELASM\DISQUE.ID)
;   disks_init()      (après usb_init) contrôleurs AHCI et NVMe repris et réinitialisés, disques listés,
;                     puis volume de démarrage recherché (fat.asm)
;   eax = disk_read(rcx = disque, rdx = premier secteur, r8d = nombre, r9 = tampon DMA)      1 = réussi
;   eax = disk_write(rcx = disque, rdx = premier secteur, r8d = nombre, r9 = tampon DMA)     1 = réussi
;   eax = disk_flush(rcx = disque)    cache du disque vidé sur le support
;   rax = disk_register(ecx = sorte)  entrée libre de la table des disques (0 : plus de place)
;   disk_message(rcx = disque)        « Disque : … » sur la console
;
; Tampons DMA (sous 4 Gio, adresse = adresse physique) : io_buf (64 Kio, aligné sur 64 Kio : un transfert ne
; franchit jamais une frontière de 64 Kio, comme l'exige le xHCI), sec_buf et fat_buf (une page chacun). Un
; transfert fait au plus 64 Kio. Sans interruptions : chaque commande est attendue en lisant les registres
; ou la file de fin (une seule commande en cours par disque).

%define DISKS_MAX       8
%define DISK_CTRL_MAX   4
%define DISK_AHCI       1
%define DISK_NVME       2
%define DISK_USB        3
%define IO_BYTES        65536

; Contrôleur trouvé par pci_scan (16 octets)
%define DC_PCI          0               ; u32
%define DC_KIND         4               ; u32
%define DC_BASE         8               ; registres

; Disque
%define DK_KIND         0               ; u8 0 libre, DISK_…
%define DK_SHIFT        1               ; u8 taille d'un secteur = 1 << DK_SHIFT (9 ou 12)
%define DK_NUM          2               ; u8 port (AHCI, USB)
%define DK_OK           3               ; u8 1 : en marche
%define DK_NSID         4               ; u32 espace de noms (NVMe)
%define DK_SECTORS      8               ; u64
%define DK_REGS         16              ; registres du port (AHCI) ; stockage USB (MS_…)
%define DK_PAGE         24              ; liste de commandes, FIS reçus, table de commande (AHCI)
%define DK_Q0           32              ; file d'administration (NVMe, Q_…)
%define DK_Q1           64              ; file d'entrées-sorties (NVMe)
%define DK_STRIDE       96              ; u32 écart entre sonnettes (NVMe)
%define DK_QSIZE        100             ; u32 entrées par file
%define DK_CID          104             ; u32 numéro de la dernière commande
%define DK_BASE         112             ; registres du contrôleur (NVMe)
%define DK_SIZE         128
%define Q_SQ            0               ; file de soumission (64 octets par entrée)
%define Q_CQ            8               ; file de fin (16 octets par entrée)
%define Q_TAIL          16              ; u32
%define Q_HEAD          20              ; u32
%define Q_PHASE         24              ; u32

; AHCI : registres d'un port
%define AP_CLB          0x00
%define AP_FB           0x08
%define AP_IS           0x10
%define AP_IE           0x14
%define AP_CMD          0x18
%define AP_TFD          0x20
%define AP_SIG          0x24
%define AP_SSTS         0x28
%define AP_SERR         0x30
%define AP_CI           0x38
%define ATA_IDENTIFY    0xEC
%define ATA_READ_EXT    0x25            ; READ DMA EXT
%define ATA_WRITE_EXT   0x35            ; WRITE DMA EXT
%define ATA_FLUSH_EXT   0xEA            ; FLUSH CACHE EXT
%define DISK_TIMEOUT    10000000        ; µs

%ifdef PART_CODE

disks_prepare:
        push    rbx
        sub     rsp, 32
        cmp     qword [dma_next], 0
        je      .return
        mov     rax, [dma_next]                 ; io_buf : 16 pages alignées sur 64 Kio
        add     rax, IO_BYTES - 1
        and     rax, -IO_BYTES
        lea     rdx, [rax + IO_BYTES + 3 * 4096]
        cmp     rdx, [dma_end]
        ja      .return
        mov     [io_buf], rax
        add     rax, IO_BYTES
        mov     [sec_buf], rax
        add     rax, 4096
        mov     [fat_buf], rax
        add     rax, 4096
        mov     [prp_list], rax                 ; liste PRP (NVMe) des pages 2 à 16 de io_buf
        add     rax, 4096
        mov     [dma_next], rax
        mov     rax, [prp_list]
        mov     rdx, [io_buf]
        xor     ecx, ecx
.prp:
        add     rdx, 4096
        mov     [rax + rcx*8], rdx
        inc     ecx
        cmp     ecx, 15
        jb      .prp
        ; Marque du volume de démarrage : 16 octets tirés de l'horloge du processeur, écrits par le firmware.
        ; Après ExitBootServices, le volume FAT qui porte ce fichier avec ces octets est celui de démarrage.
        rdtsc
        shl     rdx, 32
        or      rax, rdx
        lea     rdx, [disks_prepare]
        xor     rax, rdx
        mov     rbx, 0x9E3779B97F4A7C15
        imul    rax, rbx
        mov     rdx, rax
        shr     rdx, 29
        xor     rax, rdx
        mov     [disk_token], rax
        imul    rax, rbx
        rdtsc
        xor     [disk_token], rax
        mov     rax, [disk_token]
        imul    rax, rbx
        mov     rdx, rax
        shr     rdx, 31
        xor     rax, rdx
        mov     [disk_token + 8], rax
        lea     rcx, [path_disk_id]
        lea     rdx, [disk_token]
        mov     r8d, 16
        call    file_save
        mov     [disk_token_ok], al
.return:
        add     rsp, 32
        pop     rbx
        ret

disks_init:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        cmp     qword [io_buf], 0
        je      .return
        xor     ebx, ebx
.controller:
        cmp     ebx, [disk_ctrl_count]
        jae     .volume
        mov     esi, ebx
        shl     esi, 4
        lea     rax, [disk_ctrls]
        add     rsi, rax
        mov     rcx, [rsi + DC_BASE]
        mov     edx, 0x4000
        call    map_uncached
        test    eax, eax
        jz      .failed
        mov     ecx, [rsi + DC_PCI]
        call    pci_enable
        mov     rcx, rsi
        cmp     dword [rsi + DC_KIND], DISK_AHCI
        jne     .nvme
        call    ahci_init
        jmp     .next
.nvme:
        call    nvme_init
        test    eax, eax
        jnz     .next
.failed:
        lea     rcx, [msg_disk_failed]
        call    console_print
.next:
        inc     ebx
        jmp     .controller
.volume:
        call    volume_find
.return:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; rax = disk_register(ecx = sorte) : entrée remise à zéro, DK_KIND posé (feuille)
disk_register:
        push    rdi
        lea     rax, [disks]
        lea     rdx, [disks + DISKS_MAX * DK_SIZE]
.find:
        cmp     byte [rax + DK_KIND], 0
        je      .found
        add     rax, DK_SIZE
        cmp     rax, rdx
        jb      .find
        xor     eax, eax
        pop     rdi
        ret
.found:
        mov     rdx, rax
        mov     rdi, rax
        mov     r8d, ecx
        xor     eax, eax
        mov     ecx, DK_SIZE / 8
        rep     stosq
        mov     rax, rdx
        mov     [rax + DK_KIND], r8b
        mov     byte [rax + DK_SHIFT], 9
        pop     rdi
        ret

; disk_message(rcx = disque) : « Disque : SATA, port N, M Mo. »
disk_message:
        push    rbx
        sub     rsp, 32
        mov     rbx, rcx
        lea     rcx, [msg_disk]
        call    console_print
        lea     rcx, [msg_disk_sata]
        cmp     byte [rbx + DK_KIND], DISK_AHCI
        je      .kind
        lea     rcx, [msg_disk_nvme]
        cmp     byte [rbx + DK_KIND], DISK_NVME
        je      .kind
        lea     rcx, [msg_disk_usb]
.kind:
        call    console_print
        cmp     byte [rbx + DK_KIND], DISK_NVME
        je      .size
        lea     rcx, [msg_disk_port]
        call    console_print
        movzx   ecx, byte [rbx + DK_NUM]
        call    console_print_u32
.size:
        lea     rcx, [msg_disk_comma]
        call    console_print
        mov     rax, [rbx + DK_SECTORS]
        movzx   ecx, byte [rbx + DK_SHIFT]
        shl     rax, cl
        shr     rax, 20
        mov     ecx, eax
        call    console_print_u32
        lea     rcx, [msg_disk_mb]
        call    console_print
        add     rsp, 32
        pop     rbx
        ret

; --- Lecture, écriture ---

disk_read:
        xor     eax, eax
        jmp     disk_io
disk_write:
        mov     eax, 1
; disk_io : lecture (eax = 0) ou écriture (eax = 1)
disk_io:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     rdi, rcx
        mov     ebx, eax
        xor     eax, eax
        test    rdi, rdi
        jz      .return
        cmp     byte [rdi + DK_OK], 1
        jne     .return
        test    r8d, r8d
        jz      .return
        mov     esi, r8d                        ; transfert de 64 Kio au plus…
        movzx   ecx, byte [rdi + DK_SHIFT]
        shl     rsi, cl
        cmp     rsi, IO_BYTES
        ja      .return
        mov     rsi, rdx                        ; … dans le disque
        add     rsi, r8
        cmp     rsi, [rdi + DK_SECTORS]
        ja      .return
        mov     r10d, ebx
        cmp     byte [rdi + DK_KIND], DISK_AHCI
        je      .ahci
        cmp     byte [rdi + DK_KIND], DISK_NVME
        je      .nvme
        call    msc_rw
        jmp     .return
.ahci:
        mov     ecx, ATA_READ_EXT
        test    ebx, ebx
        jz      .ahci_go
        mov     ecx, ATA_WRITE_EXT
.ahci_go:
        mov     r10d, r8d
        movzx   eax, byte [rdi + DK_SHIFT]
        xchg    ecx, eax
        shl     r10d, cl
        mov     ecx, eax
        call    ahci_cmd
        jmp     .return
.nvme:
        call    nvme_rw
.return:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

disk_flush:
        push    rsi
        push    rdi
        sub     rsp, 40
        mov     rdi, rcx
        xor     eax, eax
        test    rdi, rdi
        jz      .return
        cmp     byte [rdi + DK_OK], 1
        jne     .return
        cmp     byte [rdi + DK_KIND], DISK_AHCI
        je      .ahci
        cmp     byte [rdi + DK_KIND], DISK_NVME
        je      .nvme
        call    msc_flush
        jmp     .return
.ahci:
        mov     ecx, ATA_FLUSH_EXT
        xor     edx, edx
        xor     r8d, r8d
        xor     r9d, r9d
        xor     r10d, r10d
        call    ahci_cmd
        jmp     .return
.nvme:
        sub     rsp, 64                         ; commande FLUSH (opcode 0)
        mov     rcx, rsp
        call    nvme_clear
        mov     eax, [rdi + DK_NSID]
        mov     [rsp + 4], eax
        mov     rsi, rsp
        mov     ecx, 1
        call    nvme_cmd
        add     rsp, 64
.return:
        add     rsp, 40
        pop     rdi
        pop     rsi
        ret

; --- AHCI (SATA) ---

; ahci_init(rcx = contrôleur DC_…) : contrôleur repris au firmware, chaque port avec un disque mis en marche
ahci_init:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rbx, [rcx + DC_BASE]
        mov     eax, [rbx + 0x04]               ; GHC : mode AHCI, sans interruptions
        or      eax, 0x80000000
        and     eax, ~2
        mov     [rbx + 0x04], eax
        test    dword [rbx + 0x24], 1           ; CAP2.BOH : le firmware garde la main tant qu'on ne la demande pas
        jz      .ports
        mov     eax, [rbx + 0x28]
        or      eax, 2                          ; BOHC.OOS
        mov     [rbx + 0x28], eax
        lea     rcx, [rbx + 0x28]
        mov     edx, 1                          ; BOHC.BOS : le firmware a rendu la main
        xor     r8d, r8d
        mov     r9d, 2000000
        call    wait_reg
.ports:
        mov     r12d, [rbx + 0x0C]              ; ports présents (PI)
        xor     esi, esi
.port:
        cmp     esi, 32
        jae     .return
        bt      r12d, esi
        jnc     .next
        mov     ecx, esi
        shl     ecx, 7
        lea     rcx, [rbx + rcx + 0x100]
        mov     edx, esi
        call    ahci_port
.next:
        inc     esi
        jmp     .port
.return:
        mov     eax, 1
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; ahci_port(rcx = registres du port, edx = numéro) : disque SATA présent → mis en marche, identifié, listé
ahci_port:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     rbx, rcx
        mov     r12d, edx
        mov     eax, [rbx + AP_SSTS]
        and     eax, 15
        cmp     eax, 3                          ; appareil présent, liaison établie
        jne     .return
        cmp     dword [rbx + AP_SIG], 0x00000101  ; disque ATA (pas un lecteur ATAPI ni un multiplicateur)
        jne     .return
        call    dma_page
        test    rax, rax
        jz      .return
        mov     rsi, rax
        mov     rcx, rax
        call    zero_page
        mov     rcx, rbx
        call    ahci_stop
        test    eax, eax
        jz      .return
        mov     [rbx + AP_CLB], esi             ; liste de commandes (1 Kio), FIS reçus (256 octets)
        mov     dword [rbx + AP_CLB + 4], 0
        lea     eax, [rsi + 0x400]
        mov     [rbx + AP_FB], eax
        mov     dword [rbx + AP_FB + 4], 0
        mov     rcx, rbx
        call    ahci_start
        test    eax, eax
        jz      .return
        mov     ecx, DISK_AHCI
        call    disk_register
        test    rax, rax
        jz      .return
        mov     rdi, rax
        mov     [rdi + DK_REGS], rbx
        mov     [rdi + DK_PAGE], rsi
        mov     [rdi + DK_NUM], r12b
        mov     byte [rdi + DK_OK], 1
        mov     ecx, ATA_IDENTIFY
        xor     edx, edx
        xor     r8d, r8d
        mov     r9, [sec_buf]
        mov     r10d, 512
        call    ahci_cmd
        test    eax, eax
        jz      .unregister
        mov     rsi, [sec_buf]
        mov     eax, [rsi + 120]                ; mots 60-61 : secteurs (LBA 28 bits)
        test    word [rsi + 166], 1 << 10       ; mot 83, bit 10 : LBA 48 bits
        jz      .count
        mov     rax, [rsi + 200]                ; mots 100-103
.count:
        mov     [rdi + DK_SECTORS], rax
        movzx   eax, word [rsi + 212]           ; mot 106 : secteurs logiques plus grands que 512 octets ?
        and     eax, 0xD000
        cmp     eax, 0x5000
        jne     .size
        mov     eax, [rsi + 234]                ; mots 117-118 : taille en mots de 16 bits
        cmp     eax, 2048
        jne     .unregister                     ; (seuls 512 et 4096 octets sont gérés)
        mov     byte [rdi + DK_SHIFT], 12
.size:
        cmp     qword [rdi + DK_SECTORS], 0
        je      .unregister
        mov     rcx, rdi
        call    disk_message
        jmp     .return
.unregister:
        mov     byte [rdi + DK_KIND], 0
        mov     byte [rdi + DK_OK], 0
.return:
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; eax = ahci_stop(rcx = port) : moteur de commandes et réception des FIS arrêtés (1 = réussi)
ahci_stop:
        push    rbx
        sub     rsp, 32
        mov     rbx, rcx
        and     dword [rbx + AP_CMD], ~1        ; ST
        lea     rcx, [rbx + AP_CMD]
        mov     edx, 1 << 15                    ; CR
        xor     r8d, r8d
        mov     r9d, 500000
        call    wait_reg
        test    eax, eax
        jz      .return
        and     dword [rbx + AP_CMD], ~0x10     ; FRE
        lea     rcx, [rbx + AP_CMD]
        mov     edx, 1 << 14                    ; FR
        xor     r8d, r8d
        mov     r9d, 500000
        call    wait_reg
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = ahci_start(rcx = port) : erreurs effacées, réception des FIS puis moteur de commandes en marche
ahci_start:
        push    rbx
        sub     rsp, 32
        mov     rbx, rcx
        mov     dword [rbx + AP_SERR], -1
        mov     dword [rbx + AP_IS], -1
        mov     dword [rbx + AP_IE], 0
        or      dword [rbx + AP_CMD], 0x10      ; FRE
        lea     rcx, [rbx + AP_TFD]             ; disque prêt (ni BSY ni DRQ)
        mov     edx, 0x88
        xor     r8d, r8d
        mov     r9d, 1000000
        call    wait_reg
        test    eax, eax
        jz      .return
        or      dword [rbx + AP_CMD], 1         ; ST
        mov     eax, 1
.return:
        add     rsp, 32
        pop     rbx
        ret

; eax = ahci_cmd(rdi = disque, ecx = commande ATA, rdx = secteur, r8d = nombre, r9 = tampon, r10d = octets)
; 1 = réussi. Une commande en cours à la fois (emplacement 0) ; en cas d'erreur, le port est relancé.
ahci_cmd:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     rbx, [rdi + DK_REGS]
        mov     rsi, [rdi + DK_PAGE]
        lea     r11, [rsi + 0x500]              ; table de commande
        push    rdi
        push    rcx
        mov     rdi, r11
        xor     eax, eax
        mov     ecx, 0x90 / 8
        rep     stosq
        pop     rcx
        pop     rdi
        mov     eax, 5                          ; en-tête : FIS de 5 mots, écriture ?, une entrée PRDT
        cmp     ecx, ATA_WRITE_EXT
        jne     .header
        or      eax, 0x40
.header:
        test    r10d, r10d
        jz      .header_done
        or      eax, 1 << 16
.header_done:
        mov     [rsi], eax
        mov     dword [rsi + 4], 0
        mov     [rsi + 8], r11
        mov     byte [r11], 0x27                ; FIS hôte → disque
        mov     byte [r11 + 1], 0x80            ; (commande)
        mov     [r11 + 2], cl
        mov     [r11 + 4], dl                   ; secteur, octets 0 à 2…
        mov     rax, rdx
        shr     rax, 8
        mov     [r11 + 5], ax
        mov     byte [r11 + 7], 0x40            ; mode LBA
        shr     rax, 16
        mov     [r11 + 8], eax                  ; … 3 à 5
        mov     byte [r11 + 11], 0
        mov     [r11 + 12], r8w                 ; nombre de secteurs
        mov     [r11 + 0x80], r9                ; PRDT : tampon, octets − 1
        lea     eax, [r10d - 1]
        mov     [r11 + 0x8C], eax
        mov     dword [rbx + AP_IS], -1
        mfence
        mov     dword [rbx + AP_CI], 1
        call    time_now_us
        mov     rsi, rax
.wait:
        test    dword [rbx + AP_IS], 1 << 30    ; TFES : le disque a signalé une erreur
        jnz     .error
        test    dword [rbx + AP_CI], 1
        jz      .done
        pause
        call    time_now_us
        sub     rax, rsi
        cmp     rax, DISK_TIMEOUT
        jb      .wait
        jmp     .error
.done:
        test    dword [rbx + AP_TFD], 1         ; ERR
        jnz     .error
        mov     eax, 1
        jmp     .return
.error:
        mov     rcx, rbx
        call    ahci_stop
        mov     rcx, rbx
        call    ahci_start
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

; --- NVMe ---

; eax = nvme_init(rcx = contrôleur DC_…) : contrôleur réinitialisé, files créées, premier espace de noms listé
nvme_init:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        push    r13
        sub     rsp, 32 + 64
        mov     rbx, [rcx + DC_BASE]
        mov     eax, [rbx + 4]                  ; CAP (haut) : pages de 4 Kio permises, jeu de commandes NVM
        test    eax, 0x000F0000                 ; MPSMIN = 0
        jnz     .fail
        test    eax, 1 << 5                     ; CSS : NVM
        jz      .fail
        and     eax, 15                         ; DSTRD
        mov     ecx, eax
        mov     r13d, 4
        shl     r13d, cl
        mov     eax, [rbx]                      ; CAP (bas) : MQES, délai
        movzx   ecx, ax
        inc     ecx
        cmp     ecx, 16
        jbe     .qsize
        mov     ecx, 16
.qsize:
        mov     r12d, ecx
        shr     eax, 24                         ; TO, par 500 ms
        test    eax, eax
        jnz     .to
        inc     eax
.to:
        imul    eax, eax, 500000
        mov     [rsp + 32], eax
        mov     ecx, DISK_NVME
        call    disk_register
        test    rax, rax
        jz      .fail
        mov     rdi, rax
        mov     [rdi + DK_BASE], rbx
        mov     [rdi + DK_STRIDE], r13d
        mov     [rdi + DK_QSIZE], r12d
        ; Contrôleur arrêté (ce qui efface les files du firmware)
        and     dword [rbx + 0x14], ~1          ; CC.EN
        lea     rcx, [rbx + 0x1C]               ; CSTS.RDY = 0
        mov     edx, 1
        xor     r8d, r8d
        mov     r9d, [rsp + 32]
        call    wait_reg
        test    eax, eax
        jz      .unregister
        ; Quatre files, une page chacune (l'identification est lue dans sec_buf)
        lea     rsi, [rdi + DK_Q0 + Q_SQ]
        mov     r13d, 4
.pages:
        call    dma_page
        test    rax, rax
        jz      .unregister
        mov     [rsi], rax
        mov     rcx, rax
        call    zero_page
        add     rsi, 8
        cmp     r13d, 3                         ; (Q0 : SQ, CQ ; Q1 : SQ, CQ)
        jne     .page_next
        lea     rsi, [rdi + DK_Q1 + Q_SQ]
.page_next:
        dec     r13d
        jnz     .pages
        mov     dword [rdi + DK_Q0 + Q_PHASE], 1
        mov     dword [rdi + DK_Q1 + Q_PHASE], 1
        lea     eax, [r12d - 1]                 ; AQA
        mov     ecx, eax
        shl     ecx, 16
        or      eax, ecx
        mov     [rbx + 0x24], eax
        mov     rax, [rdi + DK_Q0 + Q_SQ]       ; ASQ, ACQ
        mov     [rbx + 0x28], eax
        shr     rax, 32
        mov     [rbx + 0x2C], eax
        mov     rax, [rdi + DK_Q0 + Q_CQ]
        mov     [rbx + 0x30], eax
        shr     rax, 32
        mov     [rbx + 0x34], eax
        mov     dword [rbx + 0x14], 0x00460001  ; CC : entrées de 16 et 64 octets, pages de 4 Kio, EN
        lea     rcx, [rbx + 0x1C]
        mov     edx, 3                          ; RDY, sans CFS
        mov     r8d, 1
        mov     r9d, [rsp + 32]
        call    wait_reg
        test    eax, eax
        jz      .unregister
        ; Espaces de noms actifs (CNS 2) : le premier sert
        lea     rcx, [rsp + 32]
        call    nvme_clear
        mov     byte [rsp + 32], 6              ; IDENTIFY
        mov     rax, [sec_buf]
        mov     [rsp + 32 + 24], rax
        mov     dword [rsp + 32 + 40], 2
        lea     rsi, [rsp + 32]
        xor     ecx, ecx
        call    nvme_cmd
        test    eax, eax
        jz      .unregister
        mov     rax, [sec_buf]
        mov     eax, [rax]
        test    eax, eax
        jz      .unregister
        mov     [rdi + DK_NSID], eax
        lea     rcx, [rsp + 32]                 ; l'espace de noms (CNS 0) : taille, format des secteurs
        call    nvme_clear
        mov     byte [rsp + 32], 6
        mov     eax, [rdi + DK_NSID]
        mov     [rsp + 32 + 4], eax
        mov     rax, [sec_buf]
        mov     [rsp + 32 + 24], rax
        lea     rsi, [rsp + 32]
        xor     ecx, ecx
        call    nvme_cmd
        test    eax, eax
        jz      .unregister
        mov     rsi, [sec_buf]
        mov     rax, [rsi]                      ; NSZE
        mov     [rdi + DK_SECTORS], rax
        movzx   eax, byte [rsi + 26]            ; FLBAS → LBADS
        and     eax, 15
        mov     eax, [rsi + 128 + rax*4]
        shr     eax, 16
        and     eax, 0xFF
        cmp     eax, 9
        je      .lbads
        cmp     eax, 12
        jne     .unregister
.lbads:
        mov     [rdi + DK_SHIFT], al
        lea     rcx, [rsp + 32]                 ; file de fin 1
        call    nvme_clear
        mov     byte [rsp + 32], 5
        mov     rax, [rdi + DK_Q1 + Q_CQ]
        mov     [rsp + 32 + 24], rax
        lea     eax, [r12d - 1]
        shl     eax, 16
        or      eax, 1
        mov     [rsp + 32 + 40], eax
        mov     dword [rsp + 32 + 44], 1        ; contiguë, sans interruption
        lea     rsi, [rsp + 32]
        xor     ecx, ecx
        call    nvme_cmd
        test    eax, eax
        jz      .unregister
        lea     rcx, [rsp + 32]                 ; file de soumission 1, liée à la file de fin 1
        call    nvme_clear
        mov     byte [rsp + 32], 1
        mov     rax, [rdi + DK_Q1 + Q_SQ]
        mov     [rsp + 32 + 24], rax
        lea     eax, [r12d - 1]
        shl     eax, 16
        or      eax, 1
        mov     [rsp + 32 + 40], eax
        mov     dword [rsp + 32 + 44], (1 << 16) | 1
        lea     rsi, [rsp + 32]
        xor     ecx, ecx
        call    nvme_cmd
        test    eax, eax
        jz      .unregister
        mov     byte [rdi + DK_OK], 1
        mov     rcx, rdi
        call    disk_message
        mov     eax, 1
        jmp     .return
.unregister:
        mov     byte [rdi + DK_KIND], 0
        mov     byte [rdi + DK_OK], 0
.fail:
        xor     eax, eax
.return:
        add     rsp, 32 + 64
        pop     r13
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret

; nvme_clear(rcx = commande de 64 octets) : remise à zéro (feuille)
nvme_clear:
        xorps   xmm0, xmm0
        movups  [rcx], xmm0
        movups  [rcx + 16], xmm0
        movups  [rcx + 32], xmm0
        movups  [rcx + 48], xmm0
        ret

; eax = nvme_cmd(rdi = disque, ecx = file (0 administration, 1 entrées-sorties), rsi = commande) : 1 = réussie
nvme_cmd:
        push    rbx
        push    r12
        push    r13
        sub     rsp, 32
        mov     r12d, ecx
        mov     ebx, ecx
        shl     ebx, 5
        lea     rbx, [rdi + rbx + DK_Q0]        ; file
        inc     dword [rdi + DK_CID]
        mov     eax, [rdi + DK_CID]
        mov     [rsi + 2], ax                   ; numéro de la commande
        mov     eax, [rbx + Q_TAIL]
        shl     eax, 6
        add     rax, [rbx + Q_SQ]
        movups  xmm0, [rsi]
        movups  [rax], xmm0
        movups  xmm0, [rsi + 16]
        movups  [rax + 16], xmm0
        movups  xmm0, [rsi + 32]
        movups  [rax + 32], xmm0
        movups  xmm0, [rsi + 48]
        movups  [rax + 48], xmm0
        mov     eax, [rbx + Q_TAIL]
        inc     eax
        cmp     eax, [rdi + DK_QSIZE]
        jb      .tail
        xor     eax, eax
.tail:
        mov     [rbx + Q_TAIL], eax
        sfence
        lea     ecx, [r12 + r12]                ; sonnette de la file de soumission
        imul    ecx, [rdi + DK_STRIDE]
        mov     rdx, [rdi + DK_BASE]
        mov     [rdx + rcx + 0x1000], eax
        call    time_now_us
        mov     r13, rax
.wait:
        mov     eax, [rbx + Q_HEAD]
        shl     eax, 4
        add     rax, [rbx + Q_CQ]
        mov     edx, [rax + 12]
        mov     ecx, edx
        shr     ecx, 16
        and     ecx, 1
        cmp     ecx, [rbx + Q_PHASE]
        je      .done
        pause
        call    time_now_us
        sub     rax, r13
        cmp     rax, DISK_TIMEOUT
        jb      .wait
        xor     eax, eax
        jmp     .return
.done:
        mov     r13d, edx
        mov     eax, [rbx + Q_HEAD]
        inc     eax
        cmp     eax, [rdi + DK_QSIZE]
        jb      .head
        xor     eax, eax
        xor     dword [rbx + Q_PHASE], 1
.head:
        mov     [rbx + Q_HEAD], eax
        lea     ecx, [r12 + r12 + 1]            ; sonnette de la file de fin
        imul    ecx, [rdi + DK_STRIDE]
        mov     rdx, [rdi + DK_BASE]
        mov     [rdx + rcx + 0x1000], eax
        shr     r13d, 17                        ; état : 0 = réussie
        xor     eax, eax
        test    r13d, 0x7FFF
        sete    al
.return:
        add     rsp, 32
        pop     r13
        pop     r12
        pop     rbx
        ret

; eax = nvme_rw(rdi = disque, rdx = secteur, r8d = nombre, r9 = tampon, r10d = 1 pour écrire) : 1 = réussi
nvme_rw:
        push    rsi
        sub     rsp, 32 + 64
        lea     rcx, [rsp + 32]
        call    nvme_clear
        mov     eax, 2                          ; READ
        test    r10d, r10d
        jz      .opcode
        mov     eax, 1                          ; WRITE
.opcode:
        mov     [rsp + 32], al
        mov     eax, [rdi + DK_NSID]
        mov     [rsp + 32 + 4], eax
        mov     [rsp + 32 + 24], r9             ; PRP1
        mov     eax, r8d                        ; octets
        movzx   ecx, byte [rdi + DK_SHIFT]
        shl     eax, cl
        cmp     eax, 4096
        jbe     .prp
        lea     rcx, [r9 + 4096]                ; deux pages : PRP2 = la seconde
        cmp     eax, 8192
        jbe     .prp2
        mov     rcx, [prp_list]                 ; plus : liste des pages (préparée pour io_buf)
.prp2:
        mov     [rsp + 32 + 32], rcx
.prp:
        mov     [rsp + 32 + 40], rdx            ; secteur (CDW10-11)
        lea     eax, [r8d - 1]
        mov     [rsp + 32 + 48], eax            ; nombre − 1
        lea     rsi, [rsp + 32]
        mov     ecx, 1
        call    nvme_cmd
        add     rsp, 32 + 64
        pop     rsi
        ret

%endif

%ifdef PART_DATA
        align   8
disk_ctrl_count:        dd 0
disk_ctrls:             times DISK_CTRL_MAX * 16 db 0
disks:                  times DISKS_MAX * DK_SIZE db 0
io_buf:                 dq 0
sec_buf:                dq 0
fat_buf:                dq 0
prp_list:               dq 0
disk_token:             dq 0, 0
disk_token_ok:          db 0
        align   2                               ; (chaînes UTF-16 : adresse paire, l'EDK2 le vérifie)
path_disk_id:           WSTR `\\VOXELASM\\DISQUE.ID`
msg_disk:               WSTR `Disque : `
msg_disk_sata:          WSTR `SATA`
msg_disk_nvme:          WSTR `NVMe`
msg_disk_usb:           WSTR `cle USB`
msg_disk_port:          WSTR `, port `
msg_disk_comma:         WSTR `, `
msg_disk_mb:            WSTR ` Mo.\r\n`
msg_disk_failed:        WSTR `Disque : controleur muet, laisse de cote.\r\n`

%endif
