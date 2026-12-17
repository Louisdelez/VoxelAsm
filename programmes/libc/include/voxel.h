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
    V_TAILLE = 30, V_POSITIONNER = 31, V_DATE = 32, V_ECRAN = 33, V_MONTRER = 34, V_ENTREE = 35, V_SON = 36,
    V_MONDE = 37, V_RESEAU_ETAT = 38, V_RESOUDRE = 39, V_CONNECTER = 40, V_ECOUTER = 41, V_ACCEPTER = 42,
    V_UDP_OUVRIR = 43, V_UDP_ENVOYER = 44, V_UDP_RECEVOIR = 45, V_ECHO = 46, V_ALEATOIRE = 47,
};
enum { V_LECTURE = 0, V_ECRITURE = 1, V_AJOUT = 2 };
enum { V_DROIT_LIRE = 1, V_DROIT_ECRIRE = 2, V_DROIT_LANCER = 4, V_DROIT_SIGNAUX = 8, V_DROIT_DOCUMENTS = 16, V_DROIT_RESEAU = 32 };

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

/* ---- Programme d'une machine du monde : écran, entrées, son, documents du coffre voisin ------------------- */

#include <stddef.h>

/* L'image du programme : largeur x hauteur pixels 0x00RRVVBB, ligne par ligne (au plus 1280 x 800), montrée par
   le monde sur la face de sa machine. NULL en cas d'erreur (errno). */
uint32_t *voxel_ecran(int largeur, int hauteur);
/* L'image est prête : le monde la prend. */
void voxel_montrer(void);

enum { V_ENTREE_TOUCHE = 1, V_ENTREE_SOURIS = 2 };
/* Touches (usages USB). */
enum {
    V_TOUCHE_ENTREE = 0x28, V_TOUCHE_EFFACER = 0x2A, V_TOUCHE_TAB = 0x2B, V_TOUCHE_ESPACE = 0x2C, V_TOUCHE_F1 = 0x3A,
    V_TOUCHE_F2 = 0x3B, V_TOUCHE_DROITE = 0x4F, V_TOUCHE_GAUCHE = 0x50, V_TOUCHE_BAS = 0x51, V_TOUCHE_HAUT = 0x52,
};
/* Touche : usage, appuyee, caractere (0 si aucun). Souris : x, y sur l'image, boutons (bit 0 gauche), molette. */
struct voxel_entree {
    uint32_t genre, usage, appuyee, caractere;
    int32_t x, y;
    uint32_t boutons;
    int32_t molette;
};
/* La prochaine entrée (quand le joueur a pris la machine en main), en attendant au plus delai_ms
   (UINT64_MAX : sans limite). 1 si une entrée est arrivée, 0 sinon. */
int voxel_entree(struct voxel_entree *e, uint64_t delai_ms);

/* Dessin dans l'image (coupé aux bords). Le texte utilise la police 5 x 7 du système (en capitales), agrandie
   « taille » fois ; rend sa largeur en pixels. */
void voxel_rectangle(uint32_t *image, int largeur, int hauteur, int x, int y, int l, int h, uint32_t couleur);
int voxel_texte(uint32_t *image, int largeur, int hauteur, int x, int y, const char *texte, int taille, uint32_t couleur);

/* Son : trames (gauche, droite) de 16 bits à 48 kHz, entendues depuis la machine. Attend au plus delai_ms qu'il y
   ait de la place ; rend le nombre de trames prises, ou -1 (errno). */
enum { V_SON_FREQUENCE = 48000 };
long voxel_son(const int16_t (*trames)[2], size_t nombre, uint64_t delai_ms);

/* Les documents du coffre posé contre la machine (droit V_DROIT_DOCUMENTS, donné aux programmes des machines). */
enum { V_CARNET = 0, V_TOILE = 1, V_CRISTAL = 2, V_BOBINE = 3, V_BOITE = 4 };
struct voxel_document {
    uint32_t id;
    uint8_t genre;
    uint64_t taille;
    int64_t modifie; /* secondes depuis 1970 */
    char nom[256];   /* UTF-8, terminé par 0 */
};
/* Remplit au plus max fiches ; rend le nombre de documents du coffre (il peut dépasser max), ou -1 (errno). */
int voxel_documents(struct voxel_document *liste, int max);
/* Lit au plus longueur octets (au plus 1 Mio) du document depuis decalage ; rend le nombre lu, ou -1. */
long voxel_document_lire(uint32_t id, uint64_t decalage, void *tampon, uint32_t longueur);
/* Écrit un document : id 0 en crée un dans le coffre (son nom dit son genre : .txt carnet, .png toile…),
   sinon le carnet id est réécrit (renommé si nom n'est pas vide). Rend son numéro, ou -1 (errno). */
long voxel_document_ecrire(uint32_t id, const char *nom, const void *contenu, size_t longueur);

/* Le circuit qui touche la machine : 1 si elle est alimentée, 0 sinon, -1 en cas d'erreur (errno). */
int voxel_circuit_entree(void);
/* La machine alimente (valeur 1) ou non (0) ses six voisins ; 0, ou -1 (errno). */
int voxel_circuit_sortie(int valeur);


/* ---- Réseau (droit V_DROIT_RESEAU) ------------------------------------------------------------------------- */

/* Une adresse IPv4 a.b.c.d en nombre. */
#define VOXEL_IP(a, b, c, d) (((uint32_t)(a) << 24) | ((uint32_t)(b) << 16) | ((uint32_t)(c) << 8) | (uint32_t)(d))

struct voxel_reseau {
    uint8_t mac[6];
    uint8_t origine; /* 0 : pas d'adresse, 1 : DHCP, 2 : lien local, 3 : fixe */
    uint8_t lien;
    uint8_t ip[4], masque[4], passerelle[4], dns[4];
    uint64_t recues, emises;
};
int voxel_reseau_etat(struct voxel_reseau *e);
/* L'adresse d'un nom (DNS) dans *ip ; 0, ou -1 (errno). */
int voxel_resoudre(const char *nom, uint32_t *ip, uint64_t delai_ms);
/* Une connexion TCP : un descripteur pour read, write et close (read rend 0 quand l'autre a fermé). */
int voxel_connecter(uint32_t ip, uint16_t port, uint64_t delai_ms);
int voxel_ecouter(uint16_t port);
int voxel_accepter(int ecouteur, uint64_t delai_ms);
/* Lit au plus n octets, au plus delai_ms ; -1 et errno EAGAIN si rien n'est venu. */
long voxel_recevoir(int connexion, void *tampon, size_t n, uint64_t delai_ms);
/* Prises UDP (port 0 : un port libre) ; l'adresse 0xFFFFFFFF diffuse sur le réseau local. */
int voxel_udp(uint16_t port);
int voxel_udp_envoyer(int prise, uint32_t ip, uint16_t port, const void *d, size_t n);
long voxel_udp_recevoir(int prise, void *tampon, size_t n, uint64_t delai_ms, uint32_t *ip, uint16_t *port);
/* Temps d'un aller-retour (écho ICMP) en ms, ou -1. */
long voxel_echo(uint32_t ip, uint64_t delai_ms);

#endif
