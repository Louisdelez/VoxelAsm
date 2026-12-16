; mp.asm — plusieurs cœurs : services MP de l'UEFI (EFI_MP_SERVICES_PROTOCOL).
;
;   eax = mp_init()          démarre les cœurs ouvriers ; rend le nombre de cœurs utilisés (au moins 1)
;   mp_stop()                arrête les ouvriers (avant de rendre la main au firmware)
;   eax = platform_cores()   nombre de cœurs utilisés (1 … MAX_CORES)
;   parallel_run(rcx = procédure, rdx = argument)
;                            appelle procédure(rcx = argument, edx = numéro du cœur) sur chaque cœur à la
;                            fois (le cœur principal a le numéro 0) et attend qu'ils aient tous fini
;
; Les cœurs secondaires (« AP ») sont lancés une seule fois, au démarrage, par StartupAllAPs en mode non
; bloquant : chacun exécute mp_worker, une boucle qui attend un travail (job_seq change), l'exécute et le
; signale (job_done), jusqu'à ce que mp_quit les fasse revenir. Pendant ce temps le cœur principal
; continue à utiliser le firmware normalement ; les AP, eux, ne l'appellent jamais (ils n'en ont pas le
; droit) : ils ne font que du calcul en mémoire.
; Ordre des écritures : x86-64 ne réordonne pas les écritures entre elles ni les lectures entre elles ;
; la procédure et l'argument sont écrits avant job_seq, les résultats avant job_done.
; Sans protocole MP (ou un seul cœur), parallel_run appelle simplement la procédure sur le cœur principal.

%define WORKER_WAIT_US  1000000         ; attente maximale du démarrage des ouvriers

%ifdef PART_CODE

mp_init:
        push    rbx
        sub     rsp, 64
        mov     dword [core_count], 1
        lea     rcx, [mp_guid]
        xor     edx, edx
        lea     r8, [mp_protocol]
        mov     rax, [boot_services]
        call    [rax + BS_LOCATE_PROTOCOL]
        test    rax, rax
        jnz     .single
        mov     rcx, [mp_protocol]
        lea     rdx, [mp_total]
        lea     r8, [mp_enabled]
        call    [rcx + MP_GET_NUMBER_OF_PROCESSORS]
        test    rax, rax
        jnz     .single
        mov     rbx, [mp_enabled]               ; (cœur principal compris)
        cmp     rbx, MAX_CORES
        jbe     .count
        mov     ebx, MAX_CORES
.count:
        cmp     ebx, 2
        jb      .single
        mov     [core_target], ebx
        ; événement signalé par le firmware quand tous les AP ont rendu la main
        xor     ecx, ecx
        mov     edx, TPL_CALLBACK
        xor     r8d, r8d
        xor     r9d, r9d
        lea     rax, [mp_event]
        mov     [rsp + 32], rax
        mov     rax, [boot_services]
        call    [rax + BS_CREATE_EVENT]
        test    rax, rax
        jnz     .single
        ; StartupAllAPs(This, mp_worker, SingleThread = non, WaitEvent, durée illimitée, argument, échecs)
        mov     rcx, [mp_protocol]
        lea     rdx, [mp_worker]
        xor     r8d, r8d
        mov     r9, [mp_event]
        mov     qword [rsp + 32], 0
        mov     qword [rsp + 40], 0
        mov     qword [rsp + 48], 0
        call    [rcx + MP_STARTUP_ALL_APS]
        test    rax, rax
        jnz     .no_workers
        mov     byte [mp_started], 1
        ; les ouvriers prennent un numéro en arrivant ; on attend ceux qui viennent (1 s au plus)
        call    time_now_us
        mov     rbx, rax
.wait:
        mov     eax, [workers_ready]
        inc     eax
        cmp     eax, [core_target]
        jae     .ready
        pause
        call    time_now_us
        sub     rax, rbx
        cmp     rax, WORKER_WAIT_US
        jb      .wait
.ready:
        mov     eax, [workers_ready]
        inc     eax
        cmp     eax, [core_target]
        jbe     .use
        mov     eax, [core_target]
.use:
        mov     [core_count], eax               ; (un ouvrier arrivé trop tard ne fera rien)
        jmp     .done
.no_workers:
        mov     rcx, [mp_event]
        mov     rax, [boot_services]
        call    [rax + BS_CLOSE_EVENT]
.single:
        mov     dword [core_count], 1
.done:
        mov     eax, [core_count]
        add     rsp, 64
        pop     rbx
        ret

; mp_worker(rcx = argument inutilisé) : boucle d'un cœur secondaire.
mp_worker:
        push    rbx
        push    rsi
        sub     rsp, 40
        mov     ebx, 1
        lock xadd [workers_ready], ebx
        inc     ebx                             ; numéro de ce cœur (1, 2, …)
        lock inc dword [workers_alive]
        mov     esi, [job_seq]                  ; dernier travail vu
.idle:
        pause
        cmp     byte [mp_quit], 0
        jne     .quit
        mov     eax, [job_seq]
        cmp     eax, esi
        je      .idle
        mov     esi, eax
        cmp     ebx, [core_count]
        jae     .idle                           ; arrivé trop tard : pas compté
        mov     rcx, [job_arg]
        mov     edx, ebx
        call    [job_proc]
        lock inc dword [job_done]
        jmp     .idle
.quit:
        lock dec dword [workers_alive]
        add     rsp, 40
        pop     rsi
        pop     rbx
        ret

platform_cores:
        mov     eax, [core_count]
        ret

parallel_run:
        push    rbx
        push    rsi
        push    rdi
        sub     rsp, 32
        mov     rbx, rcx
        mov     rsi, rdx
        mov     edi, [core_count]
        dec     edi                             ; ouvriers
        jz      .alone
        mov     [job_proc], rcx
        mov     [job_arg], rdx
        mov     dword [job_done], 0
        lock inc dword [job_seq]                ; (verrouillé : tout ce qui précède est visible)
.alone:
        mov     rcx, rsi
        xor     edx, edx
        call    rbx                             ; la part du cœur principal
        test    edi, edi
        jz      .done
.wait:
        cmp     [job_done], edi
        jae     .done
        pause
        jmp     .wait
.done:
        add     rsp, 32
        pop     rdi
        pop     rsi
        pop     rbx
        ret

mp_stop:
        push    rbx
        sub     rsp, 32
        cmp     byte [mp_started], 0
        je      .done
        mov     byte [mp_quit], 1
        mov     dword [core_count], 1
        ; attend que les ouvriers soient sortis de leur boucle, puis que le firmware l'ait constaté
        mov     ebx, 1000                       ; (1 s au plus)
.wait:
        cmp     dword [workers_alive], 0
        jne     .later
        mov     rcx, [mp_event]
        mov     rax, [boot_services]
        call    [rax + BS_CHECK_EVENT]
        test    rax, rax
        jz      .finished                       ; EFI_SUCCESS : événement signalé
.later:
        mov     ecx, 1000
        mov     rax, [boot_services]
        call    [rax + BS_STALL]
        dec     ebx
        jnz     .wait
.finished:
        mov     rcx, [mp_event]
        mov     rax, [boot_services]
        call    [rax + BS_CLOSE_EVENT]
        mov     byte [mp_started], 0
.done:
        add     rsp, 32
        pop     rbx
        ret

%endif

%ifdef PART_DATA
        align   8
mp_guid:                GUID MP_SERVICES_GUID_VALUE
mp_protocol:            dq 0
mp_total:               dq 0
mp_enabled:             dq 0
mp_event:               dq 0
job_proc:               dq 0
job_arg:                dq 0
core_count:             dd 1
core_target:            dd 0
job_seq:                dd 0
job_done:               dd 0
workers_ready:          dd 0
workers_alive:          dd 0
mp_started:             db 0
mp_quit:                db 0
%endif
