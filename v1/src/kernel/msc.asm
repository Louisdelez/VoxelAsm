; msc.asm — clés et disques USB (classe « mass storage », transport Bulk-Only, commandes SCSI), sur usb.asm.
;
;   msc_alloc()            (dev_configure) entrée libre de la table, avec ses pages ; rax (0 : plus de place)
;   msc_start(rcx = clé)   (dev_configure, appareil rbx, contrôleur r15) points bulk configurés, disque
;                          interrogé (INQUIRY, TEST UNIT READY, READ CAPACITY) puis listé (disk.asm)
;   eax = msc_event(rcx = événement)   transfert terminé sur un point d'une clé : rangé (1), sinon 0
;   msc_detach()           (usb_detach_port, appareil rbx) clés de l'appareil arrêtées, disque retiré
;   eax = msc_rw(rdi = disque, rdx = secteur, r8d = nombre, r9 = tampon, r10d = 1 pour écrire)  (disk_io)
;   eax = msc_flush(rdi = disque)
;
; Chaque commande : bloc CBW de 31 octets (point sortant), données éventuelles, bloc d'état CSW de 13 octets
; (point entrant). Un point bloqué (STALL) est relancé et débloqué chez l'appareil ; une erreur de transport
; déclenche la remise à zéro « Bulk-Only » de l'interface. Les transferts sont attendus en lisant les
; événements du contrôleur (les claviers et souris continuent d'être lus pendant ce temps).

%define MSC_MAX         4
%define CC_STALL        6
%define TRB_STOP_EP     15

%ifdef PART_CODE

; Champs d'une clé (equ : usb.asm s'en sert avant ce fichier)
MS_DEV          equ 0
MS_IN           equ 8                   ; anneau du point entrant (R_…)
MS_OUT          equ 24                  ; anneau du point sortant
MS_BUF          equ 40                  ; page : CBW (0), CSW (64), petites réponses (512)
MS_EVENT        equ 48                  ; dernier événement de transfert (16 octets)
MS_DCI_IN       equ 64
MS_DCI_OUT      equ 65
MS_DONE         equ 66
MS_ACTIVE       equ 67                  ; 0 libre, 1 en marche, 2 réservée
MS_IFACE        equ 68
MS_EP_IN        equ 69
MS_EP_OUT       equ 70
MS_MPS_IN       equ 72                  ; u16
MS_MPS_OUT      equ 74                  ; u16
MS_TAG          equ 76                  ; u32
MS_DISK         equ 80
MS_SIZE         equ 96

msc_alloc:
        push    rdi
        push    rsi
        sub     rsp, 40
        lea     rdi, [usb_mscs]
.find:
        cmp     byte [rdi + MS_ACTIVE], 0
        je      .found
        add     rdi, MS_SIZE
        lea     rax, [usb_mscs + MSC_MAX * MS_SIZE]
        cmp     rdi, rax
        jb      .find
        xor     eax, eax
        jmp     .return
.found:
        mov     byte [rdi + MS_ACTIVE], 2
        mov     byte [rdi + MS_DCI_IN], 0
        mov     byte [rdi + MS_DCI_OUT], 0
        mov     qword [rdi + MS_DISK], 0
        xor     esi, esi
.page:                                          ; trois pages (anneaux, CBW/CSW) : prises une fois, puis remises à zéro
        lea     rax, [rel msc_page_fields]
        movzx   eax, byte [rax + rsi]
        mov     rcx, [rdi + rax]
        test    rcx, rcx
        jnz     .clear
        push    rax
        sub     rsp, 8
        call    dma_page
        add     rsp, 8
        pop     rdx
        test    rax, rax
        jz      .none
        mov     [rdi + rdx], rax
        mov     rcx, rax
.clear:
        call    zero_page
        inc     esi
        cmp     esi, 3
        jb      .page
        mov     rax, rdi
        jmp     .return
.none:
        mov     byte [rdi + MS_ACTIVE], 0
        xor     eax, eax
.return:
        add     rsp, 40
        pop     rsi
        pop     rdi
        ret

; msc_start(rcx = clé) : appareil rbx, contrôleur r15
msc_start:
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 48
        mov     rdi, rcx
        ; Contexte d'entrée : contexte de l'appareil recopié, deux points bulk ajoutés
        mov     r12, [rbx + UD_IN]
        mov     rcx, r12
        call    zero_page
        mov     rsi, [rbx + UD_OUT]
        mov     ecx, [r15 + XC_CSZ]
        xor     eax, eax
.copy:
        mov     edx, [rsi + rax]
        mov     [r12 + rcx + 0], edx
        add     rax, 4
        add     rcx, 4
        mov     edx, [r15 + XC_CSZ]
        add     edx, edx
        cmp     ecx, edx
        jb      .copy
        movzx   eax, byte [rdi + MS_DCI_IN]
        movzx   edx, byte [rdi + MS_DCI_OUT]
        mov     ecx, 1
        bts     ecx, eax
        bts     ecx, edx
        mov     [r12 + 4], ecx                  ; contextes ajoutés : appareil et les deux points
        cmp     eax, edx
        jae     .last
        mov     eax, edx
.last:
        mov     ecx, [r15 + XC_CSZ]
        mov     edx, [r12 + rcx]
        and     edx, 0x07FFFFFF
        shl     eax, 27
        or      edx, eax
        mov     [r12 + rcx], edx
        lea     rcx, [rdi + MS_IN]
        mov     rdx, [rdi + MS_IN + R_BASE]
        call    ring_init
        lea     rcx, [rdi + MS_OUT]
        mov     rdx, [rdi + MS_OUT + R_BASE]
        call    ring_init
        movzx   eax, byte [rdi + MS_DCI_IN]     ; point entrant : bulk IN (6)
        lea     rcx, [rdi + MS_IN]
        movzx   edx, word [rdi + MS_MPS_IN]
        mov     r8d, 6
        call    msc_ep_context
        movzx   eax, byte [rdi + MS_DCI_OUT]    ; point sortant : bulk OUT (2)
        lea     rcx, [rdi + MS_OUT]
        movzx   edx, word [rdi + MS_MPS_OUT]
        mov     r8d, 2
        call    msc_ep_context
        mov     rcx, r12
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        or      r8d, TRB_CONFIGURE << 10
        call    xhci_command
        cmp     eax, CC_SUCCESS
        jne     .failed
        mov     byte [rdi + MS_ACTIVE], 1
        ; INQUIRY : un disque (type 0), pas un lecteur de CD
        lea     rsi, [rsp + 32]
        xor     eax, eax
        mov     [rsi], rax
        mov     [rsi + 8], rax
        mov     byte [rsi], 0x12
        mov     byte [rsi + 4], 36
        mov     r9d, 36
        call    msc_query
        test    eax, eax
        jz      .failed
        mov     rax, [rdi + MS_BUF]
        test    byte [rax + 512], 0x1F
        jnz     .failed
        ; TEST UNIT READY, jusqu'à ce que le support soit prêt (dix essais)
        mov     r12d, 10
.ready:
        lea     rsi, [rsp + 32]
        xor     eax, eax
        mov     [rsi], rax
        mov     [rsi + 8], rax
        xor     r9d, r9d
        call    msc_query
        test    eax, eax
        jnz     .capacity
        call    msc_sense
        mov     ecx, 100000
        call    platform_wait_us
        dec     r12d
        jnz     .ready
        jmp     .failed
.capacity:
        ; READ CAPACITY (10) : dernier secteur et taille d'un secteur (gros-boutistes)
        mov     r12d, 3
.capacity_try:
        lea     rsi, [rsp + 32]
        xor     eax, eax
        mov     [rsi], rax
        mov     [rsi + 8], rax
        mov     byte [rsi], 0x25
        mov     r9d, 8
        call    msc_query
        test    eax, eax
        jnz     .capacity_ok
        call    msc_sense
        dec     r12d
        jnz     .capacity_try
        jmp     .failed
.capacity_ok:
        mov     rsi, [rdi + MS_BUF]
        mov     eax, [rsi + 512]
        bswap   eax
        cmp     eax, 0xFFFFFFFF                 ; (plus de 2 Tio : READ CAPACITY (16), non géré)
        je      .failed
        mov     r12d, eax
        inc     r12
        mov     eax, [rsi + 516]
        bswap   eax
        mov     edx, 9
        cmp     eax, 512
        je      .register
        mov     edx, 12
        cmp     eax, 4096
        jne     .failed
.register:
        mov     [rsp + 48 - 4], edx
        mov     ecx, DISK_USB
        call    disk_register
        test    rax, rax
        jz      .failed
        mov     [rdi + MS_DISK], rax
        mov     [rax + DK_REGS], rdi
        mov     [rax + DK_SECTORS], r12
        mov     edx, [rsp + 48 - 4]
        mov     [rax + DK_SHIFT], dl
        mov     dl, [rbx + UD_PORT]
        mov     [rax + DK_NUM], dl
        mov     byte [rax + DK_OK], 1
        mov     rcx, rax
        call    disk_message
        jmp     .return
.failed:
        mov     byte [rdi + MS_ACTIVE], 0
        lea     rcx, [msg_msc_failed]
        movzx   edx, byte [rbx + UD_PORT]
        call    usb_message
.return:
        add     rsp, 48
        pop     r12
        pop     rdi
        pop     rsi
        ret

; msc_ep_context(eax = numéro du point (DCI), rcx = anneau, edx = taille des paquets, r8d = sorte)
; contexte du point dans le contexte d'entrée r12 (feuille)
msc_ep_context:
        inc     eax
        imul    eax, [r15 + XC_CSZ]
        lea     r9, [r12 + rax]
        mov     dword [r9], 0
        shl     edx, 16
        shl     r8d, 3
        or      edx, r8d
        or      edx, 3 << 1                     ; 3 essais
        mov     [r9 + 4], edx
        mov     rax, [rcx + R_BASE]
        or      rax, 1                          ; cycle de départ
        mov     [r9 + 8], rax
        mov     dword [r9 + 16], 4096           ; longueur moyenne d'un TRB
        ret

; eax = msc_query(rdi = clé, rsi = commande SCSI, r9d = octets reçus dans MS_BUF + 512) : 1 = réussie
msc_query:
        mov     r8, [rdi + MS_BUF]
        add     r8, 512
        mov     r10d, 1
        jmp     msc_scsi

; msc_sense(rdi = clé) : REQUEST SENSE (efface l'état d'erreur de l'appareil ; le contenu n'est pas lu)
msc_sense:
        push    rsi
        sub     rsp, 32 + 16
        lea     rsi, [rsp + 32]
        xor     eax, eax
        mov     [rsi], rax
        mov     [rsi + 8], rax
        mov     byte [rsi], 0x03
        mov     byte [rsi + 4], 18
        mov     r9d, 18
        call    msc_query
        add     rsp, 32 + 16
        pop     rsi
        ret

; eax = msc_scsi(rdi = clé, rsi = commande (16 octets), r8 = tampon, r9d = octets, r10d = 1 si reçus)
; 1 = commande réussie (état 0). Appareil rbx, contrôleur r15.
msc_scsi:
        push    r12
        push    r13
        push    r14
        sub     rsp, 32
        mov     r12, r8
        mov     r13d, r9d
        mov     r14d, r10d
        mov     rax, [rdi + MS_BUF]             ; CBW
        mov     dword [rax], 0x43425355
        inc     dword [rdi + MS_TAG]
        mov     ecx, [rdi + MS_TAG]
        mov     [rax + 4], ecx
        mov     [rax + 8], r13d
        mov     ecx, r14d
        shl     ecx, 7
        mov     [rax + 12], cl                  ; sens : 0x80 = vers l'hôte
        mov     byte [rax + 13], 0              ; unité logique 0
        movzx   ecx, byte [rsi]                 ; longueur de la commande, d'après son groupe
        mov     edx, 6
        cmp     ecx, 0x20
        jb      .length
        mov     edx, 10
        cmp     ecx, 0x60
        jb      .length
        mov     edx, 16
        cmp     ecx, 0xA0
        jb      .length
        cmp     ecx, 0xC0
        jae     .length
        mov     edx, 12
.length:
        mov     [rax + 14], dl
        movups  xmm0, [rsi]
        movups  [rax + 15], xmm0
        xor     ecx, ecx
        mov     rdx, rax
        mov     r8d, 31
        call    msc_bulk
        cmp     eax, CC_SUCCESS
        jne     .reset
        test    r13d, r13d
        jz      .status
        mov     ecx, r14d
        mov     rdx, r12
        mov     r8d, r13d
        call    msc_bulk
        cmp     eax, CC_SUCCESS
        je      .status
        cmp     eax, CC_STALL                   ; données refusées : l'état dira pourquoi
        jne     .reset
.status:
        mov     ecx, 1
        mov     rdx, [rdi + MS_BUF]
        add     rdx, 64
        mov     r8d, 13
        call    msc_bulk
        cmp     eax, CC_STALL                   ; (un second essai, comme le prévoit la norme)
        jne     .status_done
        mov     ecx, 1
        mov     rdx, [rdi + MS_BUF]
        add     rdx, 64
        mov     r8d, 13
        call    msc_bulk
.status_done:
        cmp     eax, CC_SUCCESS
        jne     .reset
        mov     rax, [rdi + MS_BUF]
        cmp     dword [rax + 64], 0x53425355
        jne     .reset
        mov     ecx, [rdi + MS_TAG]
        cmp     [rax + 68], ecx
        jne     .reset
        movzx   ecx, byte [rax + 76]
        cmp     ecx, 2                          ; erreur de phase
        je      .reset
        xor     eax, eax
        test    ecx, ecx
        sete    al
        jmp     .return
.reset:
        call    msc_reset
        xor     eax, eax
.return:
        add     rsp, 32
        pop     r14
        pop     r13
        pop     r12
        ret

; eax = msc_bulk(rdi = clé, ecx = 1 entrant / 0 sortant, rdx = tampon, r8d = octets) : code de fin
; (CC_SHORT compte comme réussi ; 0 : pas de réponse). Point bloqué : relancé et débloqué, CC_STALL rendu.
msc_bulk:
        push    rsi
        push    r12
        push    r13
        sub     rsp, 32
        lea     rsi, [rdi + MS_OUT]
        movzx   r12d, byte [rdi + MS_DCI_OUT]
        mov     r9d, (TRB_NORMAL << 10) | (1 << 5)
        test    ecx, ecx
        jz      .push
        lea     rsi, [rdi + MS_IN]
        movzx   r12d, byte [rdi + MS_DCI_IN]
        or      r9d, 1 << 2                     ; ISP : un paquet court termine le transfert
.push:
        mov     byte [rdi + MS_DONE], 0
        mov     rcx, rsi
        call    ring_push
        movzx   ecx, byte [rbx + UD_SLOT]
        mov     edx, r12d
        call    doorbell
        call    time_now_us
        mov     r13, rax
.wait:
        call    xhci_events
        cmp     byte [rdi + MS_DONE], 0
        jne     .done
        call    time_now_us
        sub     rax, r13
        cmp     rax, DISK_TIMEOUT
        jb      .wait
        xor     eax, eax
        jmp     .return
.done:
        mov     eax, [rdi + MS_EVENT + 8]
        shr     eax, 24
        cmp     eax, CC_SHORT
        jne     .code
        mov     eax, CC_SUCCESS
.code:
        cmp     eax, CC_STALL
        jne     .return
        mov     ecx, r12d
        mov     rdx, rsi
        call    msc_unstall
        mov     eax, CC_STALL
.return:
        add     rsp, 32
        pop     r13
        pop     r12
        pop     rsi
        ret

; msc_unstall(ecx = DCI, rdx = anneau) : point relancé dans le contrôleur, puis CLEAR_FEATURE(ENDPOINT_HALT)
; chez l'appareil (clé rdi, appareil rbx)
msc_unstall:
        push    rsi
        sub     rsp, 32
        mov     esi, ecx
        call    ep_restart
        movzx   ecx, byte [rdi + MS_EP_OUT]
        test    esi, 1
        jz      .clear
        movzx   ecx, byte [rdi + MS_EP_IN]
.clear:
        shl     rcx, 32
        mov     rax, SETUP(0x02, 1, 0, 0, 0)
        or      rcx, rax
        call    usb_control
        add     rsp, 32
        pop     rsi
        ret

; msc_reset(rdi = clé) : points arrêtés (transfert en suspens abandonné), remise à zéro Bulk-Only de
; l'interface, points relancés et débloqués
msc_reset:
        push    rsi
        sub     rsp, 32
        movzx   esi, byte [rdi + MS_DCI_IN]
        call    .stop
        movzx   esi, byte [rdi + MS_DCI_OUT]
        call    .stop
        movzx   ecx, byte [rdi + MS_IFACE]
        shl     rcx, 32
        mov     rax, SETUP(0x21, 0xFF, 0, 0, 0)
        or      rcx, rax
        call    usb_control
        movzx   ecx, byte [rdi + MS_DCI_IN]
        lea     rdx, [rdi + MS_IN]
        call    msc_unstall
        movzx   ecx, byte [rdi + MS_DCI_OUT]
        lea     rdx, [rdi + MS_OUT]
        call    msc_unstall
        add     rsp, 32
        pop     rsi
        ret
.stop:                                          ; Stop Endpoint (esi = DCI)
        sub     rsp, 40
        xor     ecx, ecx
        xor     edx, edx
        movzx   r8d, byte [rbx + UD_SLOT]
        shl     r8d, 24
        mov     eax, esi
        shl     eax, 16
        or      r8d, eax
        or      r8d, TRB_STOP_EP << 10
        call    xhci_command
        add     rsp, 40
        ret

; eax = msc_event(rcx = événement de transfert) : 1 s'il concerne un point d'une clé (rangé dans MS_EVENT)
msc_event:
        mov     eax, [rcx + 12]
        mov     edx, eax
        shr     edx, 24                         ; emplacement
        shr     eax, 16
        and     eax, 31                         ; point
        lea     r8, [usb_mscs]
.find:
        cmp     byte [r8 + MS_ACTIVE], 1
        jne     .next
        mov     r9, [r8 + MS_DEV]
        cmp     [r9 + UD_CTRL], r15
        jne     .next
        cmp     [r9 + UD_SLOT], dl
        jne     .next
        cmp     [r8 + MS_DCI_IN], al
        je      .found
        cmp     [r8 + MS_DCI_OUT], al
        je      .found
.next:
        add     r8, MS_SIZE
        lea     r9, [usb_mscs + MSC_MAX * MS_SIZE]
        cmp     r8, r9
        jb      .find
        xor     eax, eax
        ret
.found:
        movups  xmm0, [rcx]
        movups  [r8 + MS_EVENT], xmm0
        mov     byte [r8 + MS_DONE], 1
        mov     eax, 1
        ret

; msc_detach() : clés de l'appareil rbx arrêtées, leur disque retiré
msc_detach:
        push    rdi
        sub     rsp, 32
        lea     rdi, [usb_mscs]
.find:
        cmp     byte [rdi + MS_ACTIVE], 0
        je      .next
        cmp     [rdi + MS_DEV], rbx
        jne     .next
        mov     byte [rdi + MS_ACTIVE], 0
        mov     rcx, [rdi + MS_DISK]
        test    rcx, rcx
        jz      .next
        mov     byte [rcx + DK_OK], 0
        mov     byte [rcx + DK_KIND], 0
        call    volume_lost
        mov     qword [rdi + MS_DISK], 0
.next:
        add     rdi, MS_SIZE
        lea     rax, [usb_mscs + MSC_MAX * MS_SIZE]
        cmp     rdi, rax
        jb      .find
        add     rsp, 32
        pop     rdi
        ret

; eax = msc_rw(rdi = disque, rdx = secteur, r8d = nombre, r9 = tampon, r10d = 1 pour écrire) : READ (10) ou
; WRITE (10) ; un second essai après REQUEST SENSE (l'appareil peut signaler un changement de support)
msc_rw:
        push    r15
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 32 + 32                    ; commande SCSI (16 octets), octets et sens (second essai)
        mov     rax, rdi
        mov     rdi, [rax + DK_REGS]
        cmp     byte [rdi + MS_ACTIVE], 1
        jne     .fail
        mov     rbx, [rdi + MS_DEV]
        mov     r15, [rbx + UD_CTRL]
        mov     rcx, rdx                        ; (READ (10) : secteurs sur 32 bits)
        shr     rcx, 32
        jnz     .fail
        lea     rsi, [rsp + 32]
        xor     ecx, ecx
        mov     [rsi], rcx
        mov     [rsi + 8], rcx
        mov     byte [rsi], 0x28
        test    r10d, r10d
        jz      .read
        mov     byte [rsi], 0x2A
.read:
        bswap   edx
        mov     [rsi + 2], edx
        mov     ecx, r8d
        xchg    cl, ch
        mov     [rsi + 7], cx
        movzx   ecx, byte [rax + DK_SHIFT]
        shl     r8d, cl
        mov     [rsp + 48], r8d                 ; (gardés pour le second essai)
        mov     [rsp + 52], r10d
        mov     r12, r9
        xor     r10d, 1                         ; lecture : données reçues
        mov     r9d, r8d
        mov     r8, r12
        call    msc_scsi
        test    eax, eax
        jnz     .return
        call    msc_sense
        mov     r8, r12
        mov     r9d, [rsp + 48]
        mov     r10d, [rsp + 52]
        xor     r10d, 1
        call    msc_scsi
        jmp     .return
.fail:
        xor     eax, eax
.return:
        add     rsp, 32 + 32
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        pop     r15
        ret

; eax = msc_flush(rdi = disque) : SYNCHRONIZE CACHE (10) ; une clé qui ne la connaît pas écrit sans cache
msc_flush:
        push    r15
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 40 + 16
        mov     rdi, [rdi + DK_REGS]
        cmp     byte [rdi + MS_ACTIVE], 1
        jne     .return
        mov     rbx, [rdi + MS_DEV]
        mov     r15, [rbx + UD_CTRL]
        lea     rsi, [rsp + 32]
        xor     eax, eax
        mov     [rsi], rax
        mov     [rsi + 8], rax
        mov     byte [rsi], 0x35
        xor     r8d, r8d
        xor     r9d, r9d
        xor     r10d, r10d
        call    msc_scsi
        test    eax, eax
        jnz     .return
        call    msc_sense
.return:
        mov     eax, 1
        add     rsp, 40 + 16
        pop     rdi
        pop     rsi
        pop     rbx
        pop     r15
        ret

%endif

%ifdef PART_DATA
        align   8
usb_mscs:               times MSC_MAX * MS_SIZE db 0
new_msc:                dq 0
msc_page_fields:        db MS_IN + R_BASE, MS_OUT + R_BASE, MS_BUF
        align   2
msg_msc_failed:         WSTR `USB : cle de stockage muette, port `

%endif
