/* Ce que les parties de la bibliothèque C se partagent. */
#ifndef INTERNE_H
#define INTERNE_H
#include <stddef.h>
#include <stdint.h>
#include <voxel.h>

/* Bloc d'un fil : pointé par la base de FS (fs:0 = lui-même). */
struct pthread {
    struct pthread *soi;
    volatile int fini;
    int erreur;
    void *resultat;
    void *(*debut)(void *);
    void *arg;
    uint64_t pile;
};

struct pthread *__fil_courant(void);
void __fil_principal(void);
void __stdio_vider(void);
void __attendre_adresse(volatile int *mot, int valeur, uint64_t delai_ms);
void __reveiller_adresse(volatile int *mot);

/* Fixe errno d'après une erreur du noyau ; rend -1. */
int __erreur(int64_t r);
#endif
