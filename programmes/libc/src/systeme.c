/* unistd, fcntl, time, signal, errno, assert : au-dessus des appels système. */
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "interne.h"

int __erreur(int64_t r) {
    static const int correspondance[] = {
        0, ENOSYS, EINVAL, EACCES, ENOENT, ENOMEM, EBADF, ENOEXEC, EAGAIN, EPIPE, EIO, ESRCH, EEXIST, EFBIG, ENOTEMPTY,
        ENOSPC, ENETDOWN, ECONNREFUSED, ETIMEDOUT, ECONNRESET, EHOSTUNREACH, EADDRINUSE,
    };
    int64_t e = -r;
    errno = e > 0 && e < (int64_t)(sizeof correspondance / sizeof *correspondance) ? correspondance[e] : EINVAL;
    return -1;
}

ssize_t write(int fd, const void *p, size_t n) {
    if (fd == 1 || fd == 2) fflush(fd == 1 ? stdout : stderr);
    int64_t r = voxel_appel3(V_ECRIRE, fd, p, n);
    return r < 0 ? __erreur(r) : r;
}
ssize_t read(int fd, void *p, size_t n) {
    int64_t r = voxel_appel3(V_LIRE, fd, p, n);
    return r < 0 ? __erreur(r) : r;
}
int close(int fd) {
    int64_t r = voxel_appel1(V_FERMER, fd);
    return r < 0 ? __erreur(r) : 0;
}
off_t lseek(int fd, off_t pos, int depuis) {
    int64_t base = 0;
    if (depuis == SEEK_CUR) base = voxel_appel2(V_POSITIONNER, fd, ~0ull);
    else if (depuis == SEEK_END) base = voxel_appel1(V_TAILLE, fd);
    if (base < 0) return __erreur(base);
    int64_t r = voxel_appel2(V_POSITIONNER, fd, base + pos);
    return r < 0 ? __erreur(r) : r;
}
int open(const char *chemin, int drapeaux, ...) {
    uint64_t mode = (drapeaux & O_APPEND) ? V_AJOUT : (drapeaux & 3) ? V_ECRITURE : V_LECTURE;
    int64_t r = voxel_appel3(V_OUVRIR, chemin, strlen(chemin), mode);
    return r < 0 ? __erreur(r) : (int)r;
}
pid_t getpid(void) { return (pid_t)voxel_appel0(V_NUMERO); }
unsigned sleep(unsigned s) {
    voxel_appel1(V_DORMIR, (uint64_t)s * 1000);
    return 0;
}
int usleep(useconds_t us) {
    voxel_appel1(V_DORMIR, (us + 999) / 1000);
    return 0;
}
int sched_yield(void) { return (int)voxel_appel0(V_CEDER); }
_Noreturn void _exit(int code) { _Exit(code); }
int unlink(const char *chemin) { return remove(chemin); }
int rmdir(const char *chemin) { return remove(chemin); }

time_t time(time_t *t) {
    time_t v = (time_t)voxel_appel0(V_DATE);
    if (t) *t = v;
    return v;
}
clock_t clock(void) { return (clock_t)(voxel_appel0(V_TEMPS) / 1000); }
int clock_gettime(clockid_t h, struct timespec *t) {
    if (h == CLOCK_REALTIME) {
        t->tv_sec = time(0);
        t->tv_nsec = 0;
    } else {
        int64_t ns = voxel_appel0(V_TEMPS);
        t->tv_sec = ns / 1000000000;
        t->tv_nsec = ns % 1000000000;
    }
    return 0;
}
int nanosleep(const struct timespec *d, struct timespec *reste) {
    voxel_appel1(V_DORMIR, (uint64_t)d->tv_sec * 1000 + (uint64_t)(d->tv_nsec + 999999) / 1000000);
    if (reste) reste->tv_sec = reste->tv_nsec = 0;
    return 0;
}
struct tm *gmtime_r(const time_t *t, struct tm *r) {
    long long s = *t, jours = s / 86400, sec = s % 86400;
    if (sec < 0) sec += 86400, jours--;
    r->tm_hour = (int)(sec / 3600);
    r->tm_min = (int)(sec / 60 % 60);
    r->tm_sec = (int)(sec % 60);
    r->tm_wday = (int)((jours + 4) % 7 + 7) % 7;
    long long z = jours + 719468, ere = (z >= 0 ? z : z - 146096) / 146097;
    long long jde = z - ere * 146097, ade = (jde - jde / 1460 + jde / 36524 - jde / 146096) / 365;
    long long jda = jde - (365 * ade + ade / 4 - ade / 100), mp = (5 * jda + 2) / 153;
    int jour = (int)(jda - (153 * mp + 2) / 5 + 1), mois = (int)(mp < 10 ? mp + 3 : mp - 9);
    long long annee = ade + ere * 400 + (mois <= 2);
    r->tm_mday = jour;
    r->tm_mon = mois - 1;
    r->tm_year = (int)(annee - 1900);
    static const int cumul[] = {0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334};
    int bissextile = (annee % 4 == 0 && annee % 100 != 0) || annee % 400 == 0;
    r->tm_yday = cumul[mois - 1] + jour - 1 + (bissextile && mois > 2);
    r->tm_isdst = 0;
    return r;
}
struct tm *gmtime(const time_t *t) {
    static struct tm r;
    return gmtime_r(t, &r);
}

static sighandler_t gestionnaires[32];

static void trampoline(uint64_t s, void *contexte) {
    if (s < 32 && gestionnaires[s]) gestionnaires[s]((int)s);
    voxel_appel1(V_RETOUR_SIGNAL, contexte);
    __builtin_unreachable();
}

sighandler_t signal(int s, sighandler_t f) {
    if (s <= 0 || s >= 32 || s == SIGKILL) {
        errno = EINVAL;
        return SIG_ERR;
    }
    sighandler_t ancien = gestionnaires[s];
    int64_t r;
    if (f == SIG_DFL || f == SIG_IGN) {
        gestionnaires[s] = 0;
        r = voxel_appel2(V_GERER_SIGNAL, s, f == SIG_IGN);
    } else {
        gestionnaires[s] = f;
        r = voxel_appel2(V_GERER_SIGNAL, s, trampoline);
    }
    if (r < 0) return __erreur(r), SIG_ERR;
    return r == 1 ? SIG_IGN : ancien;
}
int kill(pid_t pid, int s) {
    int64_t r = voxel_appel2(V_ENVOYER_SIGNAL, pid, s);
    return r < 0 ? __erreur(r) : 0;
}
int raise(int s) {
    int r = kill(getpid(), s);
    voxel_appel0(V_CEDER); /* le signal arrive au retour dans le programme */
    return r;
}

_Noreturn void __assert_echec(const char *expr, const char *fichier, int ligne) {
    fprintf(stderr, "%s:%d : assertion fausse : %s\n", fichier, ligne, expr);
    abort();
}
