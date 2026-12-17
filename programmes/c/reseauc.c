/* Le réseau en C : un nom, une page HTTP, un écho UDP. Argument : « a.b.c.d:port » du serveur d'essai. */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <voxel.h>

int main(int argc, char **argv) {
    const char *serveur = argc > 1 ? argv[1] : "10.0.2.2:47100";
    const char *dp = strchr(serveur, ':');
    int base = dp ? atoi(dp + 1) : 47100;
    struct voxel_reseau e;
    for (int k = 0; k < 150 && (voxel_reseau_etat(&e) != 0 || e.origine == 0); k++) usleep(100000);
    uint32_t ip;
    if (voxel_resoudre("monde.essai", &ip, 5000) != 0) {
        printf("resoudre : erreur %d\n", errno);
        return 1;
    }
    printf("monde.essai -> %u.%u.%u.%u\n", ip >> 24, (ip >> 16) & 255, (ip >> 8) & 255, ip & 255);
    int c = voxel_connecter(ip, base + 80, 5000);
    if (c < 0) {
        printf("connecter : erreur %d\n", errno);
        return 2;
    }
    const char *req = "GET /bonjour HTTP/1.0\r\n\r\n";
    write(c, req, strlen(req));
    char page[1024];
    size_t n = 0;
    long k;
    while (n < sizeof page - 1 && (k = read(c, page + n, sizeof page - 1 - n)) > 0) n += (size_t)k;
    page[n] = 0;
    close(c);
    char *corps = strstr(page, "\r\n\r\n");
    printf("page : %s\n", corps ? corps + 4 : "(sans corps)");
    int u = voxel_udp(0);
    voxel_udp_envoyer(u, ip, base + 7, "depuis C", 8);
    char t[64];
    uint16_t port;
    long m = voxel_udp_recevoir(u, t, sizeof t - 1, 2000, NULL, &port);
    t[m > 0 ? m : 0] = 0;
    printf("udp : %ld octets, \"%s\" du port %u\n", m, t, port);
    close(u);
    long ms = voxel_echo(ip, 1000);
    printf("connexion refusee : %s\n", voxel_connecter(ip, base + 99, 3000) < 0 && errno == ECONNREFUSED ? "oui" : "non");
    (void)ms;
    return corps && m == 8 ? 0 : 3;
}
