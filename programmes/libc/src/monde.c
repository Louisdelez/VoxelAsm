/* Programmes des machines du monde : écran, entrées, son, documents du coffre voisin (voir voxel.h). */
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "interne.h"
#include "police.h"

uint32_t *voxel_ecran(int largeur, int hauteur) {
    int64_t r = voxel_appel2(V_ECRAN, largeur, hauteur);
    if (r < 0) {
        __erreur(r);
        return NULL;
    }
    return (uint32_t *)(uintptr_t)r;
}

void voxel_montrer(void) { voxel_appel0(V_MONTRER); }

int voxel_entree(struct voxel_entree *e, uint64_t delai_ms) { return voxel_appel2(V_ENTREE, e, delai_ms) == 1; }

void voxel_rectangle(uint32_t *image, int largeur, int hauteur, int x, int y, int l, int h, uint32_t couleur) {
    int x0 = x < 0 ? 0 : x, y0 = y < 0 ? 0 : y;
    int x1 = x + l > largeur ? largeur : x + l, y1 = y + h > hauteur ? hauteur : y + h;
    for (int yy = y0; yy < y1; yy++)
        for (int xx = x0; xx < x1; xx++) image[yy * largeur + xx] = couleur;
}

int voxel_texte(uint32_t *image, int largeur, int hauteur, int x, int y, const char *texte, int taille, uint32_t couleur) {
    int cx = x;
    for (const unsigned char *p = (const unsigned char *)texte; *p; p++) {
        unsigned c = *p;
        if (c >= 0x80 && c < 0xC0) continue; /* suite d'un caractère UTF-8 : déjà compté */
        if (c >= 'a' && c <= 'z') c -= 32;
        if (c < 32 || c > 90) c = '?';
        const unsigned char *g = POLICE[c - 32];
        for (int ligne = 0; ligne < 7; ligne++)
            for (int col = 0; col < 5; col++)
                if (g[ligne] & (1 << (4 - col)))
                    voxel_rectangle(image, largeur, hauteur, cx + col * taille, y + ligne * taille, taille, taille, couleur);
        cx += 6 * taille;
    }
    return cx - x;
}

long voxel_son(const int16_t (*trames)[2], size_t nombre, uint64_t delai_ms) {
    if (nombre == 0) return 0;
    int64_t r = voxel_appel3(V_SON, trames, nombre, delai_ms);
    return r < 0 ? __erreur(r) : (long)r;
}

/* Une demande au monde ; la réponse dans *reponse (allouée, à libérer), sa longueur rendue (ou -1). */
static long demander(const void *requete, size_t longueur, uint8_t **reponse) {
    size_t place = 4096;
    for (;;) {
        uint8_t *r = malloc(place);
        if (!r) {
            errno = ENOMEM;
            return -1;
        }
        int64_t n = voxel_appel(V_MONDE, (uint64_t)(uintptr_t)requete, longueur, (uint64_t)(uintptr_t)r, place, 10000, 0);
        if (n < 0) {
            free(r);
            return __erreur(n);
        }
        if ((size_t)n <= place) {
            *reponse = r;
            return (long)n;
        }
        free(r);
        place = (size_t)n;
    }
}

static uint64_t lire_le(const uint8_t *p, int n) {
    uint64_t v = 0;
    for (int i = n - 1; i >= 0; i--) v = v << 8 | p[i];
    return v;
}

int voxel_documents(struct voxel_document *liste, int max) {
    uint8_t q = 1, *r;
    long n = demander(&q, 1, &r);
    if (n < 4) {
        if (n >= 0) free(r), errno = EINVAL;
        return -1;
    }
    int total = (int)lire_le(r, 4);
    long i = 4;
    for (int k = 0; k < total && i + 23 <= n; k++) {
        size_t l = (size_t)lire_le(r + i + 21, 2);
        if (i + 23 + (long)l > n) break;
        if (k < max) {
            struct voxel_document *d = &liste[k];
            d->id = (uint32_t)lire_le(r + i, 4);
            d->genre = r[i + 4];
            d->taille = lire_le(r + i + 5, 8);
            d->modifie = (int64_t)lire_le(r + i + 13, 8);
            size_t c = l < sizeof d->nom - 1 ? l : sizeof d->nom - 1;
            memcpy(d->nom, r + i + 23, c);
            d->nom[c] = 0;
        }
        i += 23 + (long)l;
    }
    free(r);
    return total;
}

long voxel_document_lire(uint32_t id, uint64_t decalage, void *tampon, uint32_t longueur) {
    uint8_t q[17] = {2};
    for (int k = 0; k < 4; k++) q[1 + k] = (uint8_t)(id >> (8 * k));
    for (int k = 0; k < 8; k++) q[5 + k] = (uint8_t)(decalage >> (8 * k));
    for (int k = 0; k < 4; k++) q[13 + k] = (uint8_t)(longueur >> (8 * k));
    uint8_t *r;
    long n = demander(q, sizeof q, &r);
    if (n < 0) return -1;
    if ((uint64_t)n > longueur) n = longueur;
    memcpy(tampon, r, (size_t)n);
    free(r);
    return n;
}

long voxel_document_ecrire(uint32_t id, const char *nom, const void *contenu, size_t longueur) {
    size_t l = nom ? strlen(nom) : 0;
    if (l > 255) l = 255;
    uint8_t *q = malloc(7 + l + longueur);
    if (!q) {
        errno = ENOMEM;
        return -1;
    }
    q[0] = 3;
    for (int k = 0; k < 4; k++) q[1 + k] = (uint8_t)(id >> (8 * k));
    q[5] = (uint8_t)l;
    q[6] = (uint8_t)(l >> 8);
    memcpy(q + 7, nom, l);
    memcpy(q + 7 + l, contenu, longueur);
    uint8_t *r;
    long n = demander(q, 7 + l + longueur, &r);
    free(q);
    if (n < 4) {
        if (n >= 0) free(r), errno = EINVAL;
        return -1;
    }
    long v = (long)lire_le(r, 4);
    free(r);
    return v;
}

int voxel_circuit_entree(void) {
    uint8_t q = 4, *r;
    long n = demander(&q, 1, &r);
    if (n < 2) {
        if (n >= 0) free(r), errno = EINVAL;
        return -1;
    }
    int v = r[0] != 0;
    free(r);
    return v;
}

int voxel_circuit_sortie(int valeur) {
    uint8_t q[2] = {5, valeur != 0}, *r;
    long n = demander(q, 2, &r);
    if (n < 0) return -1;
    free(r);
    return 0;
}
