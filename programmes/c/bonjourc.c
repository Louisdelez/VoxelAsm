/* Programme C : printf, malloc, tri, calcul flottant dans deux fils en même temps (les registres SSE de chacun
   doivent survivre aux changements de tâche), signal, fichier. */
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int compare(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }

static double somme(long n) {
    double s = 0;
    for (long i = 1; i <= n; i++) s += 1.0 / ((double)i * (double)i);
    return s;
}

static void *travail(void *arg) {
    static double resultats[2];
    long k = (long)arg;
    resultats[k] = somme(3000000);
    return &resultats[k];
}

static volatile sig_atomic_t recus;
static void gestionnaire(int s) {
    (void)s;
    double x = 1.5; /* le gestionnaire se sert aussi des registres SSE */
    for (int i = 0; i < 10; i++) x = x * 1.0001 + 0.5;
    recus += x > 0;
}

int main(int argc, char **argv) {
    printf("Bonjour depuis C ! Processus %d, %d argument(s) :", getpid(), argc - 1);
    for (int i = 1; i < argc; i++) printf(" %s", argv[i]);
    printf("\n");
    printf("printf : [%5d] [%-5d] [%05.1f] [%x] [%#o] [%c] [%.3s] [%%] [%e] [%g] [%g]\n", 42, 42, 3.14159, 255, 8, 'Z',
           "texte", 12345.678, 0.0001, 1e20);

    int t[] = {42, 7, 19, 3, 88, 1, 56};
    qsort(t, 7, sizeof(int), compare);
    printf("trié :");
    for (int i = 0; i < 7; i++) printf(" %d", t[i]);
    printf("\n");

    char *s = malloc(100);
    snprintf(s, 100, "%s-%ld-%lu", "malloc", strtol("-1234", 0, 10), strtoul("0x10", 0, 0));
    char *grand = calloc(100000, 1);
    printf("%s (%zu octets), grand bloc %s\n", s, strlen(s), grand && grand[99999] == 0 ? "à zéro" : "?");
    free(grand);
    free(s);

    pthread_t f[2];
    for (long k = 0; k < 2; k++) pthread_create(&f[k], 0, travail, (void *)k);
    double *r[2];
    for (int k = 0; k < 2; k++) pthread_join(f[k], (void **)&r[k]);
    double seul = somme(3000000);
    printf("somme des 1/n² : %.12f et %.12f (%s), pi²/6 = %.12f\n", *r[0], *r[1],
           *r[0] == seul && *r[1] == seul ? "identiques" : "DIFFÉRENTES", 3.14159265358979323846 * 3.14159265358979323846 / 6);

    signal(SIGUSR1, gestionnaire);
    double avant = 2.0 / 3.0;
    raise(SIGUSR1);
    raise(SIGUSR1);
    printf("signaux reçus : %d, registres flottants %s\n", (int)recus, avant == 2.0 / 3.0 ? "intacts" : "ABÎMÉS");

    FILE *e = fopen("/VOXELASM/C.TXT", "w");
    if (e) {
        fprintf(e, "ligne un\nligne deux\n");
        fclose(e);
    }
    FILE *l = fopen("/VOXELASM/C.TXT", "r");
    char ligne[64];
    int n = 0;
    while (l && fgets(ligne, sizeof ligne, l)) n++;
    if (l) fclose(l);
    printf("fichier : %d lignes relues\n", n);

    time_t maintenant = time(0);
    struct tm d;
    gmtime_r(&maintenant, &d);
    printf("date : %04d-%02d-%02d %02d:%02d\n", d.tm_year + 1900, d.tm_mon + 1, d.tm_mday, d.tm_hour, d.tm_min);
    return 3;
}
