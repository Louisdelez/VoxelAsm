/* Appels système du noyau VoxelAsm (valeurs de la caisse Rust `appels`, à garder identiques). */
#ifndef VOXEL_H
#define VOXEL_H

#include <stdint.h>

enum {
    V_QUITTER = 0, V_ECRIRE = 1, V_LIRE = 2, V_OUVRIR = 3, V_FERMER = 4, V_CEDER = 5, V_DORMIR = 6, V_TEMPS = 7,
    V_PROJETER = 8, V_RETIRER = 9, V_LANCER = 10, V_ATTENDRE = 11, V_NUMERO = 12, V_FIL = 13, V_FIN_FIL = 14,
    V_GERER_SIGNAL = 15, V_ENVOYER_SIGNAL = 16, V_RETOUR_SIGNAL = 17, V_CANAL = 18, V_ENVOYER = 19,
    V_RECEVOIR = 20, V_PARTAGE = 21, V_PROJETER_PARTAGE = 22, V_REGLER_FS = 23, V_ATTENDRE_ADRESSE = 24,
    V_REVEILLER_ADRESSE = 25, V_DOSSIER = 26, V_FIL_NUMERO = 27, V_SUPPRIMER = 28, V_CREER_DOSSIER = 29,
    V_TAILLE = 30, V_POSITIONNER = 31, V_DATE = 32,
};
enum { V_LECTURE = 0, V_ECRITURE = 1, V_AJOUT = 2 };
enum { V_DROIT_LIRE = 1, V_DROIT_ECRIRE = 2, V_DROIT_LANCER = 4, V_DROIT_SIGNAUX = 8 };

static inline int64_t voxel_appel(uint64_t n, uint64_t a, uint64_t b, uint64_t c, uint64_t d, uint64_t e, uint64_t f) {
    int64_t r;
    register uint64_t r10 __asm__("r10") = d;
    register uint64_t r8 __asm__("r8") = e;
    register uint64_t r9 __asm__("r9") = f;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r;
}
#define voxel_appel0(n) voxel_appel((n), 0, 0, 0, 0, 0, 0)
#define voxel_appel1(n, a) voxel_appel((n), (uint64_t)(a), 0, 0, 0, 0, 0)
#define voxel_appel2(n, a, b) voxel_appel((n), (uint64_t)(a), (uint64_t)(b), 0, 0, 0, 0)
#define voxel_appel3(n, a, b, c) voxel_appel((n), (uint64_t)(a), (uint64_t)(b), (uint64_t)(c), 0, 0, 0)
#define voxel_appel4(n, a, b, c, d) voxel_appel((n), (uint64_t)(a), (uint64_t)(b), (uint64_t)(c), (uint64_t)(d), 0, 0)

/* Erreur du noyau (négative) vers errno. */
int __voxel_errno(int64_t r);

#endif
