/* Le registre : exemple de machine écrite en C. Posé sur un écran contre un coffre, il montre les documents du
   coffre (nom, genre, taille) ; ENTRÉE écrit leur liste dans un carnet « registre.txt » rangé dans ce coffre. */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <voxel.h>

#define L 320
#define H 200
#define MAX 64

static uint32_t *image;
static struct voxel_document docs[MAX];
static int nombre;
static char message[64];

static const char *genre(int g) {
    static const char *noms[] = {"carnet", "toile", "cristal", "bobine", "boite"};
    return g >= 0 && g <= 4 ? noms[g] : "?";
}

static void dessiner(void) {
    voxel_rectangle(image, L, H, 0, 0, L, H, 0x1C2430);
    voxel_rectangle(image, L, H, 0, 0, L, 13, 0x3A5A7A);
    voxel_texte(image, L, H, 4, 3, "REGISTRE DU COFFRE (C)", 1, 0xF0F4F8);
    char ligne[80];
    int n = nombre < MAX ? nombre : MAX;
    for (int k = 0; k < n && k < 18; k++) {
        snprintf(ligne, sizeof ligne, "%2d %-26.26s %-7s %8llu", k + 1, docs[k].nom, genre(docs[k].genre),
                 (unsigned long long)docs[k].taille);
        voxel_texte(image, L, H, 4, 17 + k * 9, ligne, 1, 0xC8D4E0);
    }
    if (nombre == 0) voxel_texte(image, L, H, 4, 17, "Le coffre est vide.", 1, 0xC8D4E0);
    voxel_rectangle(image, L, H, 0, H - 11, L, 11, 0x3A5A7A);
    voxel_texte(image, L, H, 4, H - 9, message[0] ? message : "ENTREE : ecrire le registre", 1, 0xD8E0E8);
    voxel_montrer();
}

static void relister(void) {
    int n = voxel_documents(docs, MAX);
    if (n < 0) {
        snprintf(message, sizeof message, "Pas de coffre voisin");
        nombre = 0;
    } else {
        nombre = n;
    }
}

static void ecrire_registre(void) {
    char *texte = malloc(MAX * 80 + 64);
    if (!texte) return;
    size_t t = (size_t)sprintf(texte, "Registre du coffre\n");
    uint32_t existant = 0;
    int n = nombre < MAX ? nombre : MAX;
    for (int k = 0; k < n; k++) {
        if (strcmp(docs[k].nom, "registre.txt") == 0) {
            existant = docs[k].id;
            continue;
        }
        t += (size_t)sprintf(texte + t, "%s (%s, %llu octets)\n", docs[k].nom, genre(docs[k].genre),
                             (unsigned long long)docs[k].taille);
    }
    long id = voxel_document_ecrire(existant, existant ? "" : "registre.txt", texte, t);
    if (id < 0) {
        snprintf(message, sizeof message, "Pas ecrit (erreur %d)", errno);
        printf("registre non ecrit : erreur %d\n", errno);
    } else {
        snprintf(message, sizeof message, "registre.txt ecrit (%zu octets)", t);
        printf("registre ecrit : document %ld, %zu octets\n", id, t);
    }
    free(texte);
    relister();
}

int main(void) {
    image = voxel_ecran(L, H);
    if (!image) {
        printf("pas d'ecran\n");
        return 1;
    }
    relister();
    printf("registre pret, %d document(s)\n", nombre);
    dessiner();
    for (;;) {
        struct voxel_entree e;
        if (voxel_entree(&e, 2000)) {
            if (e.genre == V_ENTREE_TOUCHE && e.appuyee && e.usage == V_TOUCHE_ENTREE) ecrire_registre();
        } else {
            relister();
        }
        dessiner();
    }
}
