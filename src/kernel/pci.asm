; pci.asm — bus PCI : espace de configuration et recherche des contrôleurs USB xHCI.
;
;   eax = pci_read(ecx = adresse, edx = registre)       adresse : bus << 16 | appareil << 11 | fonction << 8
;   pci_write(ecx = adresse, edx = registre, r8d = valeur)
;   pci_scan()            parcourt les 256 bus ; remplit xhci_ctrls (adresse PCI, identifiant, registres) et xhci_count
;
; Accès par les ports 0xCF8/0xCFC (« mécanisme 1 ») : présent sur tous les PC x86, suffisant pour les registres
; standards (les 256 premiers octets). L'accès PCI Express par la mémoire (table ACPI MCFG) viendra s'il faut
; les registres étendus.

%define PCI_ADDRESS     0xCF8
%define PCI_DATA        0xCFC
%define PCI_XHCI_CLASS  0x0C0330        ; série (0C), USB (03), xHCI (30)

%ifdef PART_CODE

pci_read:
        mov     eax, ecx
        and     edx, 0xFC
        or      eax, edx
        or      eax, 0x80000000
        mov     dx, PCI_ADDRESS
        out     dx, eax
        mov     dx, PCI_DATA
        in      eax, dx
        ret

pci_write:
        mov     eax, ecx
        and     edx, 0xFC
        or      eax, edx
        or      eax, 0x80000000
        mov     dx, PCI_ADDRESS
        out     dx, eax
        mov     dx, PCI_DATA
        mov     eax, r8d
        out     dx, eax
        ret

pci_scan:
        push    rbx
        push    rsi
        push    rdi
        push    r12
        sub     rsp, 40
        mov     dword [xhci_count], 0
        xor     esi, esi                        ; bus × 32 + appareil
.device:
        mov     edi, esi
        shl     edi, 11
        xor     r12d, r12d                      ; fonction
.function:
        mov     ebx, r12d
        shl     ebx, 8
        or      ebx, edi
        mov     ecx, ebx
        xor     edx, edx
        call    pci_read
        cmp     ax, 0xFFFF
        je      .absent
        mov     [rsp + 32], eax                 ; fabricant, modèle
        mov     ecx, ebx
        mov     edx, 8
        call    pci_read
        shr     eax, 8
        cmp     eax, PCI_XHCI_CLASS
        jne     .next_function
        mov     eax, [xhci_count]
        cmp     eax, XHCI_MAX
        jae     .next_function
        imul    eax, eax, XC_SIZE
        lea     r9, [xhci_ctrls]
        add     r9, rax
        mov     ecx, ebx
        mov     edx, 0x10                       ; BAR 0 : registres du contrôleur
        call    pci_read
        test    al, 1
        jnz     .next_function                  ; (ports d'entrée-sortie : pas un xHCI)
        mov     r10d, eax
        xor     r11d, r11d
        and     al, 6
        cmp     al, 4
        jne     .bar32
        mov     ecx, ebx                        ; adresse sur 64 bits
        mov     edx, 0x14
        call    pci_read
        mov     r11d, eax
.bar32:
        and     r10d, -16
        shl     r11, 32
        or      r10, r11
        test    r10, r10
        jz      .next_function                  ; (pas d'adresse attribuée par le firmware)
        mov     [r9 + XC_BASE], r10
        mov     [r9 + XC_PCI], ebx
        mov     eax, [rsp + 32]
        mov     [r9 + XC_ID], eax
        inc     dword [xhci_count]
.next_function:
        test    r12d, r12d
        jnz     .more
        mov     ecx, ebx                        ; fonction 0 : appareil à plusieurs fonctions ?
        mov     edx, 0x0C
        call    pci_read
        test    eax, 0x800000
        jz      .next_device
.more:
        inc     r12d
        cmp     r12d, 8
        jb      .function
.next_device:
        inc     esi
        cmp     esi, 256 * 32
        jb      .device
        add     rsp, 40
        pop     r12
        pop     rdi
        pop     rsi
        pop     rbx
        ret
.absent:
        test    r12d, r12d
        jz      .next_device
        jmp     .more

%endif
