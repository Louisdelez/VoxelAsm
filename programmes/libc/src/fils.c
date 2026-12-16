/* Fils (pthread) : chacun a sa pile, en haut de laquelle est son bloc ; verrous et conditions par attente sur une
   adresse. */
#include <errno.h>
#include <pthread.h>
#include "interne.h"

#define PAGES_PILE 32

static struct pthread principal;

void __fil_principal(void) {
    principal.soi = &principal;
    voxel_appel1(V_REGLER_FS, &principal);
}

struct pthread *__fil_courant(void) {
    struct pthread *t;
    __asm__("mov %%fs:0, %0" : "=r"(t));
    return t;
}

int *__errno_location(void) { return &__fil_courant()->erreur; }

void __attendre_adresse(volatile int *mot, int valeur, uint64_t delai_ms) {
    voxel_appel3(V_ATTENDRE_ADRESSE, mot, (uint32_t)valeur, delai_ms);
}
void __reveiller_adresse(volatile int *mot) { voxel_appel1(V_REVEILLER_ADRESSE, mot); }

static void fil_debut(struct pthread *t) {
    voxel_appel1(V_REGLER_FS, t);
    pthread_exit(t->debut(t->arg));
}

int pthread_create(pthread_t *f, const pthread_attr_t *a, void *(*debut)(void *), void *arg) {
    (void)a;
    int64_t pile = voxel_appel1(V_PROJETER, PAGES_PILE);
    if (pile < 0) return EAGAIN;
    uint64_t haut = (uint64_t)pile + PAGES_PILE * 4096;
    struct pthread *t = (struct pthread *)(haut - 64);
    t->soi = t;
    t->fini = 0;
    t->erreur = 0;
    t->debut = debut;
    t->arg = arg;
    t->pile = (uint64_t)pile;
    uint64_t rsp = ((haut - 64 - 16) & ~15ull) - 8;
    int64_t r = voxel_appel3(V_FIL, fil_debut, rsp, t);
    if (r < 0) {
        voxel_appel2(V_RETIRER, pile, PAGES_PILE);
        return EAGAIN;
    }
    *f = t;
    return 0;
}

_Noreturn void pthread_exit(void *resultat) {
    struct pthread *t = __fil_courant();
    t->resultat = resultat;
    if (t == &principal) {
        __stdio_vider();
        voxel_appel0(V_FIN_FIL);
    }
    /* « fini » en dernier, puis plus aucun accès à la pile (pthread_join la rend au noyau). */
    __asm__ volatile("movl $1, (%%rdi)\n\t"
                     "syscall\n\t"
                     "mov %2, %%eax\n\t"
                     "syscall\n\t"
                     "ud2"
                     :: "D"(&t->fini), "a"((uint64_t)V_REVEILLER_ADRESSE), "i"(V_FIN_FIL) : "rcx", "r11", "memory");
    __builtin_unreachable();
}

int pthread_join(pthread_t t, void **resultat) {
    while (__atomic_load_n(&t->fini, __ATOMIC_ACQUIRE) == 0) __attendre_adresse(&t->fini, 0, 1000);
    if (resultat) *resultat = t->resultat;
    if (t->pile) voxel_appel2(V_RETIRER, t->pile, PAGES_PILE);
    return 0;
}

pthread_t pthread_self(void) { return __fil_courant(); }
int pthread_equal(pthread_t a, pthread_t b) { return a == b; }

int pthread_mutex_init(pthread_mutex_t *m, const pthread_mutexattr_t *a) {
    (void)a;
    m->etat = 0;
    return 0;
}
int pthread_mutex_destroy(pthread_mutex_t *m) { (void)m; return 0; }

int pthread_mutex_lock(pthread_mutex_t *m) {
    int attendu = 0;
    if (__atomic_compare_exchange_n(&m->etat, &attendu, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED)) return 0;
    while (__atomic_exchange_n(&m->etat, 2, __ATOMIC_ACQUIRE) != 0) __attendre_adresse(&m->etat, 2, ~0ull);
    return 0;
}

int pthread_mutex_trylock(pthread_mutex_t *m) {
    int attendu = 0;
    return __atomic_compare_exchange_n(&m->etat, &attendu, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED) ? 0 : 16;
}

int pthread_mutex_unlock(pthread_mutex_t *m) {
    if (__atomic_exchange_n(&m->etat, 0, __ATOMIC_RELEASE) == 2) __reveiller_adresse(&m->etat);
    return 0;
}

int pthread_cond_init(pthread_cond_t *c, const pthread_condattr_t *a) {
    (void)a;
    c->sequence = 0;
    return 0;
}
int pthread_cond_destroy(pthread_cond_t *c) { (void)c; return 0; }

int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) {
    int s = __atomic_load_n(&c->sequence, __ATOMIC_ACQUIRE);
    pthread_mutex_unlock(m);
    __attendre_adresse(&c->sequence, s, ~0ull);
    pthread_mutex_lock(m);
    return 0;
}

int pthread_cond_signal(pthread_cond_t *c) {
    __atomic_fetch_add(&c->sequence, 1, __ATOMIC_RELEASE);
    __reveiller_adresse(&c->sequence);
    return 0;
}
int pthread_cond_broadcast(pthread_cond_t *c) { return pthread_cond_signal(c); }
