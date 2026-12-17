/* Le réseau : état de la carte, noms, TCP, UDP, écho (voir voxel.h). */
#include <errno.h>
#include <stdint.h>
#include <string.h>
#include "interne.h"

static int64_t verifier(int64_t r) { return r < 0 ? __erreur(r) : r; }

int voxel_reseau_etat(struct voxel_reseau *e) { return (int)verifier(voxel_appel1(V_RESEAU_ETAT, e)) < 0 ? -1 : 0; }

int voxel_resoudre(const char *nom, uint32_t *ip, uint64_t delai_ms) {
    int64_t r = verifier(voxel_appel3(V_RESOUDRE, nom, strlen(nom), delai_ms));
    if (r < 0) return -1;
    *ip = (uint32_t)r;
    return 0;
}

int voxel_connecter(uint32_t ip, uint16_t port, uint64_t delai_ms) { return (int)verifier(voxel_appel3(V_CONNECTER, ip, port, delai_ms)); }
int voxel_ecouter(uint16_t port) { return (int)verifier(voxel_appel1(V_ECOUTER, port)); }
int voxel_accepter(int e, uint64_t delai_ms) { return (int)verifier(voxel_appel2(V_ACCEPTER, e, delai_ms)); }
long voxel_recevoir(int c, void *t, size_t n, uint64_t delai_ms) { return (long)verifier(voxel_appel4(V_RECEVOIR, c, t, n, delai_ms)); }
int voxel_udp(uint16_t port) { return (int)verifier(voxel_appel1(V_UDP_OUVRIR, port)); }

int voxel_udp_envoyer(int u, uint32_t ip, uint16_t port, const void *d, size_t n) {
    return verifier(voxel_appel(V_UDP_ENVOYER, u, ip, port, (uint64_t)d, n, 0)) < 0 ? -1 : 0;
}

long voxel_udp_recevoir(int u, void *t, size_t n, uint64_t delai_ms, uint32_t *ip, uint16_t *port) {
    uint64_t exp = 0;
    int64_t r = verifier(voxel_appel(V_UDP_RECEVOIR, u, (uint64_t)t, n, delai_ms, (uint64_t)&exp, 0));
    if (r >= 0) {
        if (ip) *ip = (uint32_t)(exp >> 16);
        if (port) *port = (uint16_t)exp;
    }
    return (long)r;
}

long voxel_echo(uint32_t ip, uint64_t delai_ms) { return (long)verifier(voxel_appel2(V_ECHO, ip, delai_ms)); }
