/* malloc : classes de 16 octets à 2 Kio (en-tête de 16 octets compris) découpées dans des blocs de 64 Kio, et les
   grandes allocations en pages demandées au noyau. Chaque allocation a son en-tête : classe, ou nombre de pages. */
#include <stdlib.h>
#include <string.h>
#include "interne.h"

#define CLASSES 8
#define BLOC (64 * 1024)
#define GRANDE 0xFFu

static void *libres[CLASSES];
static volatile int pris;

static void prendre(void) {
    while (__atomic_exchange_n(&pris, 1, __ATOMIC_ACQUIRE)) __builtin_ia32_pause();
}
static void rendre(void) { __atomic_store_n(&pris, 0, __ATOMIC_RELEASE); }

static int classe(size_t total) {
    int c = 0;
    while ((16u << c) < total) c++;
    return c;
}

void *malloc(size_t n) {
    if (n > (1ull << 40)) return 0;
    size_t total = n + 16;
    if (total > 2048) {
        uint64_t pages = (total + 4095) / 4096;
        int64_t p = voxel_appel1(V_PROJETER, pages);
        if (p < 0) return 0;
        *(uint64_t *)p = (pages << 8) | GRANDE;
        return (char *)p + 16;
    }
    int c = classe(total);
    prendre();
    if (!libres[c]) {
        int64_t b = voxel_appel1(V_PROJETER, BLOC / 4096);
        if (b < 0) {
            rendre();
            return 0;
        }
        size_t t = 16u << c;
        for (size_t i = 0; i + t <= BLOC; i += t) {
            void **p = (void **)((char *)b + i);
            *p = libres[c];
            libres[c] = p;
        }
    }
    void **p = libres[c];
    libres[c] = *p;
    rendre();
    *(uint64_t *)p = (uint64_t)c;
    return (char *)p + 16;
}

static size_t capacite(void *p) {
    uint64_t h = *(uint64_t *)((char *)p - 16);
    if ((h & 0xFF) == GRANDE) return (h >> 8) * 4096 - 16;
    return (16u << h) - 16;
}

void free(void *p) {
    if (!p) return;
    char *h = (char *)p - 16;
    uint64_t e = *(uint64_t *)h;
    if ((e & 0xFF) == GRANDE) {
        voxel_appel2(V_RETIRER, h, e >> 8);
        return;
    }
    prendre();
    *(void **)h = libres[e];
    libres[e] = h;
    rendre();
}

void *calloc(size_t n, size_t t) {
    if (t && n > (size_t)-1 / t) return 0;
    void *p = malloc(n * t);
    if (p) memset(p, 0, n * t);
    return p;
}

void *realloc(void *p, size_t n) {
    if (!p) return malloc(n);
    if (n == 0) {
        free(p);
        return 0;
    }
    size_t c = capacite(p);
    if (n <= c) return p;
    void *q = malloc(n);
    if (!q) return 0;
    memcpy(q, p, c);
    free(p);
    return q;
}
