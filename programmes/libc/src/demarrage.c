/* Démarrage d'un programme C : bloc du fil principal, arguments, main, exit. */
#include <stdlib.h>
#include <string.h>
#include "interne.h"

int main(int argc, char **argv);

__attribute__((naked, section(".text.demarrage"))) void _start(void) {
    __asm__("xor %ebp, %ebp\n\t"
            "and $-16, %rsp\n\t"
            "call __demarrer\n\t"
            "ud2");
}

static char *argv_vide[] = { "programme", 0 };

__attribute__((used)) _Noreturn void __demarrer(const char *args, size_t longueur, uint64_t objets) {
    (void)objets;
    __fil_principal();
    int argc = 1;
    char **argv = argv_vide;
    char *copie = malloc(longueur + 1);
    char **liste = malloc(sizeof(char *) * (longueur / 2 + 3));
    if (copie && liste) {
        memcpy(copie, args, longueur);
        copie[longueur] = 0;
        liste[0] = "programme";
        char *reste = 0;
        for (char *m = strtok_r(copie, " \t\n", &reste); m; m = strtok_r(0, " \t\n", &reste))
            liste[argc++] = m;
        liste[argc] = 0;
        argv = liste;
    }
    exit(main(argc, argv));
}
