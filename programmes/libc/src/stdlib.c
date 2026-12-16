/* stdlib : fin du programme, conversions, tri, hasard. */
#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include "interne.h"

static void (*a_la_fin[32])(void);
static int nb_fin;

int atexit(void (*f)(void)) {
    if (nb_fin >= 32) return -1;
    a_la_fin[nb_fin++] = f;
    return 0;
}

_Noreturn void exit(int code) {
    while (nb_fin) a_la_fin[--nb_fin]();
    __stdio_vider();
    _Exit(code);
}

_Noreturn void _Exit(int code) {
    voxel_appel1(V_QUITTER, (int64_t)code);
    __builtin_unreachable();
}

_Noreturn void abort(void) {
    __stdio_vider();
    voxel_appel2(V_ENVOYER_SIGNAL, voxel_appel0(V_NUMERO), SIGKILL);
    for (;;) voxel_appel0(V_CEDER);
}

static unsigned long long convertir(const char *s, char **fin, int base, int *negatif, int *deborde, unsigned long long max) {
    const char *p = s;
    while (isspace((unsigned char)*p)) p++;
    *negatif = 0;
    if (*p == '+' || *p == '-') *negatif = *p++ == '-';
    if ((base == 0 || base == 16) && p[0] == '0' && (p[1] | 32) == 'x' && isxdigit((unsigned char)p[2])) {
        p += 2;
        base = 16;
    } else if (base == 0)
        base = *p == '0' ? 8 : 10;
    unsigned long long v = 0;
    const char *debut = p;
    *deborde = 0;
    for (;; p++) {
        int c = isdigit((unsigned char)*p) ? *p - '0' : isalpha((unsigned char)*p) ? (*p | 32) - 'a' + 10 : 99;
        if (c >= base) break;
        if (v > (max - (unsigned)c) / (unsigned)base) *deborde = 1;
        else v = v * (unsigned)base + (unsigned)c;
    }
    if (fin) *fin = (char *)(p == debut ? s : p);
    return v;
}

long long strtoll(const char *s, char **fin, int base) {
    int n, d;
    unsigned long long v = convertir(s, fin, base, &n, &d, ULLONG_MAX);
    if (d || (!n && v > LLONG_MAX) || (n && v > (unsigned long long)LLONG_MAX + 1)) {
        errno = ERANGE;
        return n ? LLONG_MIN : LLONG_MAX;
    }
    return n ? (long long)(0ull - v) : (long long)v;
}
unsigned long long strtoull(const char *s, char **fin, int base) {
    int n, d;
    unsigned long long v = convertir(s, fin, base, &n, &d, ULLONG_MAX);
    if (d) {
        errno = ERANGE;
        return ULLONG_MAX;
    }
    return n ? 0ull - v : v;
}
long strtol(const char *s, char **fin, int base) { return (long)strtoll(s, fin, base); }
unsigned long strtoul(const char *s, char **fin, int base) { return (unsigned long)strtoull(s, fin, base); }
int atoi(const char *s) { return (int)strtol(s, 0, 10); }
long atol(const char *s) { return strtol(s, 0, 10); }
long long atoll(const char *s) { return strtoll(s, 0, 10); }

double strtod(const char *s, char **fin) {
    const char *p = s;
    while (isspace((unsigned char)*p)) p++;
    int negatif = 0;
    if (*p == '+' || *p == '-') negatif = *p++ == '-';
    double v = 0;
    int chiffres = 0, exposant = 0;
    for (; isdigit((unsigned char)*p); p++, chiffres++) v = v * 10 + (*p - '0');
    if (*p == '.')
        for (p++; isdigit((unsigned char)*p); p++, chiffres++, exposant--) v = v * 10 + (*p - '0');
    if (!chiffres) {
        if (fin) *fin = (char *)s;
        return 0;
    }
    if ((*p | 32) == 'e') {
        char *f;
        long e = strtol(p + 1, &f, 10);
        if (f != p + 1) {
            exposant += (int)e;
            p = f;
        }
    }
    double b = 10;
    int e = exposant < 0 ? -exposant : exposant;
    double m = 1;
    while (e) {
        if (e & 1) m *= b;
        b *= b;
        e >>= 1;
    }
    v = exposant < 0 ? v / m : v * m;
    if (fin) *fin = (char *)p;
    return negatif ? -v : v;
}
double atof(const char *s) { return strtod(s, 0); }

int abs(int x) { return x < 0 ? -x : x; }
long labs(long x) { return x < 0 ? -x : x; }
long long llabs(long long x) { return x < 0 ? -x : x; }
div_t div(int a, int b) { return (div_t){ a / b, a % b }; }
ldiv_t ldiv(long a, long b) { return (ldiv_t){ a / b, a % b }; }

static void echanger(char *a, char *b, size_t t) {
    while (t--) {
        char c = *a;
        *a++ = *b;
        *b++ = c;
    }
}

/* Tri par tas : en place, sans récursion, n log n. */
void qsort(void *base, size_t n, size_t t, int (*cmp)(const void *, const void *)) {
    char *b = base;
    if (n < 2) return;
    for (size_t debut = n / 2; debut-- > 0;) {
        for (size_t r = debut;;) {
            size_t f = 2 * r + 1;
            if (f >= n) break;
            if (f + 1 < n && cmp(b + f * t, b + (f + 1) * t) < 0) f++;
            if (cmp(b + r * t, b + f * t) >= 0) break;
            echanger(b + r * t, b + f * t, t);
            r = f;
        }
    }
    for (size_t fin = n - 1; fin > 0; fin--) {
        echanger(b, b + fin * t, t);
        for (size_t r = 0;;) {
            size_t f = 2 * r + 1;
            if (f >= fin) break;
            if (f + 1 < fin && cmp(b + f * t, b + (f + 1) * t) < 0) f++;
            if (cmp(b + r * t, b + f * t) >= 0) break;
            echanger(b + r * t, b + f * t, t);
            r = f;
        }
    }
}

void *bsearch(const void *cle, const void *base, size_t n, size_t t, int (*cmp)(const void *, const void *)) {
    const char *b = base;
    while (n) {
        const char *m = b + (n / 2) * t;
        int c = cmp(cle, m);
        if (c == 0) return (void *)m;
        if (c > 0) {
            b = m + t;
            n -= n / 2 + 1;
        } else
            n /= 2;
    }
    return 0;
}

static unsigned long long graine = 1;
int rand(void) {
    graine = graine * 6364136223846793005ull + 1442695040888963407ull;
    return (int)(graine >> 33);
}
void srand(unsigned g) { graine = g; }
char *getenv(const char *nom) { (void)nom; return 0; }
int system(const char *commande) { (void)commande; return -1; }
