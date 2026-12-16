/* stdio : FILE (sortie et erreurs vers le journal du système, fichiers ouverts par le noyau) et printf. */
#include <errno.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "interne.h"

struct FILE {
    int objet;
    int erreur, fin;
    int ligne;     /* vidé à chaque fin de ligne */
    int tamponne;  /* sortie gardée en mémoire jusqu'à un vidage */
    size_t n;
    char tampon[BUFSIZ];
};

static FILE f_entree = { 0, 0, 0, 0, 0, 0, {0} };
static FILE f_sortie = { 1, 0, 0, 1, 1, 0, {0} };
static FILE f_erreurs = { 2, 0, 0, 0, 0, 0, {0} };
FILE *stdin = &f_entree, *stdout = &f_sortie, *stderr = &f_erreurs;

int fflush(FILE *s) {
    if (!s) {
        fflush(stdout);
        return 0;
    }
    if (s->n) {
        int64_t r = voxel_appel3(V_ECRIRE, s->objet, s->tampon, s->n);
        s->n = 0;
        if (r < 0) {
            s->erreur = 1;
            return __erreur(r), EOF;
        }
    }
    return 0;
}

void __stdio_vider(void) {
    fflush(stdout);
    fflush(stderr);
}

static size_t ecrire_flux(FILE *s, const char *p, size_t n) {
    if (!s->tamponne) {
        int64_t r = voxel_appel3(V_ECRIRE, s->objet, p, n);
        if (r < 0) {
            s->erreur = 1;
            __erreur(r);
            return 0;
        }
        return n;
    }
    for (size_t i = 0; i < n; i++) {
        s->tampon[s->n++] = p[i];
        if (s->n == BUFSIZ || (s->ligne && p[i] == '\n')) fflush(s);
    }
    return n;
}

FILE *fopen(const char *chemin, const char *mode) {
    uint64_t m = mode[0] == 'w' ? V_ECRITURE : mode[0] == 'a' ? V_AJOUT : V_LECTURE;
    int64_t r = voxel_appel3(V_OUVRIR, chemin, strlen(chemin), m);
    if (r < 0) return __erreur(r), (FILE *)0;
    FILE *s = calloc(1, sizeof(FILE));
    if (!s) {
        voxel_appel1(V_FERMER, r);
        errno = ENOMEM;
        return 0;
    }
    s->objet = (int)r;
    return s;
}

int fclose(FILE *s) {
    fflush(s);
    int64_t r = voxel_appel1(V_FERMER, s->objet);
    if (s != stdin && s != stdout && s != stderr) free(s);
    return r < 0 ? (__erreur(r), EOF) : 0;
}

size_t fwrite(const void *p, size_t t, size_t n, FILE *s) {
    if (!t || !n) return 0;
    return ecrire_flux(s, p, t * n) / t;
}

size_t fread(void *p, size_t t, size_t n, FILE *s) {
    if (!t || !n) return 0;
    size_t total = t * n, fait = 0;
    while (fait < total) {
        int64_t r = voxel_appel3(V_LIRE, s->objet, (char *)p + fait, total - fait);
        if (r < 0) {
            s->erreur = 1;
            __erreur(r);
            break;
        }
        if (r == 0) {
            s->fin = 1;
            break;
        }
        fait += (size_t)r;
    }
    return fait / t;
}

int fputc(int c, FILE *s) {
    char x = (char)c;
    return ecrire_flux(s, &x, 1) == 1 ? (unsigned char)c : EOF;
}
int putc(int c, FILE *s) { return fputc(c, s); }
int putchar(int c) { return fputc(c, stdout); }
int fputs(const char *t, FILE *s) { return ecrire_flux(s, t, strlen(t)) == strlen(t) ? 0 : EOF; }
int puts(const char *t) { return fputs(t, stdout) == 0 && fputc('\n', stdout) != EOF ? 0 : EOF; }

int fgetc(FILE *s) {
    unsigned char c;
    return fread(&c, 1, 1, s) == 1 ? c : EOF;
}
int getc(FILE *s) { return fgetc(s); }
int getchar(void) { return fgetc(stdin); }

char *fgets(char *t, int n, FILE *s) {
    int i = 0;
    while (i < n - 1) {
        int c = fgetc(s);
        if (c == EOF) break;
        t[i++] = (char)c;
        if (c == '\n') break;
    }
    if (i == 0) return 0;
    t[i] = 0;
    return t;
}

int fseek(FILE *s, long pos, int depuis) {
    long base = 0;
    if (depuis == SEEK_CUR) base = ftell(s);
    else if (depuis == SEEK_END) base = (long)voxel_appel1(V_TAILLE, s->objet);
    int64_t r = voxel_appel2(V_POSITIONNER, s->objet, base + pos);
    if (r < 0) return __erreur(r);
    s->fin = 0;
    return 0;
}
long ftell(FILE *s) {
    fflush(s);
    int64_t r = voxel_appel2(V_POSITIONNER, s->objet, ~0ull); /* position actuelle, sans la changer */
    return r < 0 ? (__erreur(r), -1L) : (long)r;
}
void rewind(FILE *s) { fseek(s, 0, SEEK_SET); s->erreur = 0; }
int feof(FILE *s) { return s->fin; }
int ferror(FILE *s) { return s->erreur; }
void clearerr(FILE *s) { s->erreur = s->fin = 0; }
int remove(const char *chemin) {
    int64_t r = voxel_appel2(V_SUPPRIMER, chemin, strlen(chemin));
    return r < 0 ? __erreur(r) : 0;
}
void perror(const char *s) {
    if (s && *s) fprintf(stderr, "%s : %s\n", s, strerror(errno));
    else fprintf(stderr, "%s\n", strerror(errno));
}

/* --- printf ------------------------------------------------------------------------------------------------- */

typedef struct {
    char *t;
    size_t n, taille; /* vers une chaîne */
    FILE *s;          /* ou vers un flux */
    int total;
} Sortie;

static void sortir(Sortie *o, const char *p, size_t n) {
    if (o->s) ecrire_flux(o->s, p, n);
    else
        for (size_t i = 0; i < n; i++, o->n++)
            if (o->n + 1 < o->taille) o->t[o->n] = p[i];
    o->total += (int)n;
}

static void repeter(Sortie *o, char c, int n) {
    while (n-- > 0) sortir(o, &c, 1);
}

enum { MOINS = 1, PLUS = 2, ESPACE = 4, DIESE = 8, ZERO = 16 };

/* Écrit `corps` (de `n` octets) précédé de `signe`/`prefixe`, avec largeur et drapeaux. */
static void champ(Sortie *o, const char *prefixe, const char *corps, int n, int zeros, int largeur, int d) {
    int lp = (int)strlen(prefixe);
    int plein = lp + zeros + n;
    if (!(d & MOINS) && !(d & ZERO)) repeter(o, ' ', largeur - plein);
    sortir(o, prefixe, lp);
    if (!(d & MOINS) && (d & ZERO)) repeter(o, '0', largeur - plein);
    repeter(o, '0', zeros);
    sortir(o, corps, n);
    if (d & MOINS) repeter(o, ' ', largeur - plein);
}

static void entier(Sortie *o, unsigned long long v, int negatif, int base, int maj, int largeur, int precision, int d) {
    char t[32];
    int n = 0;
    const char *chiffres = maj ? "0123456789ABCDEF" : "0123456789abcdef";
    while (v) {
        t[31 - n++] = chiffres[v % base];
        v /= base;
    }
    if (precision < 0 && n == 0) t[31 - n++] = '0';
    char prefixe[4] = {0};
    int p = 0;
    if (negatif) prefixe[p++] = '-';
    else if (d & PLUS) prefixe[p++] = '+';
    else if (d & ESPACE) prefixe[p++] = ' ';
    if ((d & DIESE) && base == 16 && n && !(n == 1 && t[31] == '0')) {
        prefixe[p++] = '0';
        prefixe[p++] = maj ? 'X' : 'x';
    }
    if ((d & DIESE) && base == 8 && t[32 - n] != '0') t[31 - n++] = '0';
    int zeros = precision > n ? precision - n : 0;
    if (precision >= 0) d &= ~ZERO;
    champ(o, prefixe, t + 32 - n, n, zeros, largeur, d);
}

static double puissance10(int e) {
    double r = 1, b = 10;
    int neg = e < 0;
    if (neg) e = -e;
    while (e) {
        if (e & 1) r *= b;
        b *= b;
        e >>= 1;
    }
    return neg ? 1 / r : r;
}

/* Chiffres de v (≥ 0) avec `precision` décimales : partie entière puis décimales, arrondies. */
static int chiffres_fixes(char *t, int max, double v, int precision) {
    double ent = 0;
    int e = 0;
    while (e < 308 && puissance10(e + 1) <= v) e++;
    char tmp[400];
    int n = 0;
    double reste = v;
    for (int k = e; k >= 0; k--) {
        double p = puissance10(k);
        int c = (int)(reste / p);
        if (c > 9) c = 9;
        if (c < 0) c = 0;
        tmp[n++] = (char)('0' + c);
        reste -= c * p;
    }
    ent = reste;
    for (int k = 0; k <= precision && n < 398; k++) {
        ent *= 10;
        int c = (int)ent;
        if (c > 9) c = 9;
        tmp[n++] = (char)('0' + c);
        ent -= c;
    }
    /* Arrondi sur le chiffre en trop. */
    int retenue = tmp[n - 1] >= '5';
    n--;
    for (int i = n - 1; i >= 0 && retenue; i--) {
        if (tmp[i] == '9') tmp[i] = '0';
        else {
            tmp[i]++;
            retenue = 0;
        }
    }
    int l = 0;
    if (retenue && l < max) t[l++] = '1';
    int entiers = n - precision;
    for (int i = 0; i < n && l < max - 1; i++) {
        if (i == entiers) t[l++] = '.';
        t[l++] = tmp[i];
    }
    return l;
}

static void flottant(Sortie *o, double v, char conv, int largeur, int precision, int d) {
    char t[420];
    int n = 0, negatif = v < 0 || (v == 0 && 1 / v < 0);
    if (negatif) v = -v;
    char prefixe[2] = {negatif ? '-' : (d & PLUS) ? '+' : (d & ESPACE) ? ' ' : 0, 0};
    int maj = conv == 'F' || conv == 'E' || conv == 'G';
    if (v != v || v > 1.7976931348623157e308) {
        const char *s = v != v ? (maj ? "NAN" : "nan") : (maj ? "INF" : "inf");
        champ(o, prefixe, s, 3, 0, largeur, d & ~ZERO);
        return;
    }
    if (precision < 0) precision = 6;
    if (precision > 300) precision = 300;
    char c = (char)(conv | 32);
    int exposant = 0;
    if (v != 0) {
        while (v >= puissance10(exposant + 1)) exposant++;
        while (v < puissance10(exposant)) exposant--;
    }
    int enleve = 0;
    if (c == 'g') {
        int p = precision ? precision : 1;
        if (p > exposant && exposant >= -4) {
            c = 'f';
            precision = p - 1 - exposant;
        } else {
            c = 'e';
            precision = p - 1;
        }
        enleve = !(d & DIESE);
    }
    if (c == 'f') {
        n = chiffres_fixes(t, 400, v, precision);
    } else {
        double m = v == 0 ? 0 : v / puissance10(exposant);
        n = chiffres_fixes(t, 400, m, precision);
        if (t[0] == '1' && t[1] == '0') { /* 9.99… arrondi en 10.0 */
            exposant++;
            n = chiffres_fixes(t, 400, v / puissance10(exposant), precision);
        }
    }
    if (enleve && memchr(t, '.', n)) {
        while (t[n - 1] == '0') n--;
        if (t[n - 1] == '.') n--;
    } else if (precision == 0 && (d & DIESE)) t[n++] = '.';
    if (c == 'e') {
        t[n++] = maj ? 'E' : 'e';
        t[n++] = exposant < 0 ? '-' : '+';
        int x = exposant < 0 ? -exposant : exposant;
        if (x >= 100) t[n++] = (char)('0' + x / 100);
        t[n++] = (char)('0' + x / 10 % 10);
        t[n++] = (char)('0' + x % 10);
    }
    champ(o, prefixe, t, n, 0, largeur, d);
}

static int formater(Sortie *o, const char *f, va_list a) {
    for (; *f; f++) {
        if (*f != '%') {
            const char *debut = f;
            while (f[1] && f[1] != '%') f++;
            sortir(o, debut, (size_t)(f - debut + 1));
            continue;
        }
        f++;
        int d = 0;
        for (;; f++) {
            if (*f == '-') d |= MOINS;
            else if (*f == '+') d |= PLUS;
            else if (*f == ' ') d |= ESPACE;
            else if (*f == '#') d |= DIESE;
            else if (*f == '0') d |= ZERO;
            else break;
        }
        int largeur = 0, precision = -1;
        if (*f == '*') {
            largeur = va_arg(a, int);
            if (largeur < 0) d |= MOINS, largeur = -largeur;
            f++;
        } else
            while (*f >= '0' && *f <= '9') largeur = largeur * 10 + (*f++ - '0');
        if (*f == '.') {
            f++;
            precision = 0;
            if (*f == '*') {
                precision = va_arg(a, int);
                f++;
            } else
                while (*f >= '0' && *f <= '9') precision = precision * 10 + (*f++ - '0');
        }
        int longueur = 0; /* 1 l, 2 ll, -1 h, -2 hh, 3 z/j/t */
        for (;; f++) {
            if (*f == 'l') longueur = longueur == 1 ? 2 : 1;
            else if (*f == 'h') longueur = longueur == -1 ? -2 : -1;
            else if (*f == 'z' || *f == 'j' || *f == 't') longueur = 3;
            else if (*f == 'L') {}
            else break;
        }
        switch (*f) {
        case 'd': case 'i': {
            long long v = longueur >= 2 ? va_arg(a, long long) : longueur == 1 ? va_arg(a, long) : va_arg(a, int);
            if (longueur == -1) v = (short)v;
            if (longueur == -2) v = (signed char)v;
            entier(o, v < 0 ? 0ull - (unsigned long long)v : (unsigned long long)v, v < 0, 10, 0, largeur, precision, d);
            break;
        }
        case 'u': case 'x': case 'X': case 'o': {
            unsigned long long v = longueur >= 2 ? va_arg(a, unsigned long long) : longueur == 1 ? va_arg(a, unsigned long) : va_arg(a, unsigned);
            if (longueur == -1) v = (unsigned short)v;
            if (longueur == -2) v = (unsigned char)v;
            int base = *f == 'u' ? 10 : *f == 'o' ? 8 : 16;
            entier(o, v, 0, base, *f == 'X', largeur, precision, d & ~(PLUS | ESPACE));
            break;
        }
        case 'p':
            entier(o, (uintptr_t)va_arg(a, void *), 0, 16, 0, largeur, precision, d | DIESE);
            break;
        case 'c': {
            char c = (char)va_arg(a, int);
            champ(o, "", &c, 1, 0, largeur, d & ~ZERO);
            break;
        }
        case 's': {
            const char *s = va_arg(a, const char *);
            if (!s) s = "(nul)";
            int n = precision >= 0 ? (int)strnlen(s, (size_t)precision) : (int)strlen(s);
            champ(o, "", s, n, 0, largeur, d & ~ZERO);
            break;
        }
        case 'f': case 'F': case 'e': case 'E': case 'g': case 'G':
            flottant(o, va_arg(a, double), *f, largeur, precision, d);
            break;
        case 'n':
            *va_arg(a, int *) = o->total;
            break;
        case '%':
            sortir(o, "%", 1);
            break;
        case 0:
            return o->total;
        default:
            sortir(o, f - 1, 2);
        }
    }
    return o->total;
}

int vsnprintf(char *t, size_t n, const char *f, va_list a) {
    Sortie o = { t, 0, n, 0, 0 };
    formater(&o, f, a);
    if (n) t[o.n < n ? o.n : n - 1] = 0;
    return o.total;
}
int vsprintf(char *t, const char *f, va_list a) { return vsnprintf(t, (size_t)-1 / 2, f, a); }
int vfprintf(FILE *s, const char *f, va_list a) {
    Sortie o = { 0, 0, 0, s, 0 };
    return formater(&o, f, a);
}
int vprintf(const char *f, va_list a) { return vfprintf(stdout, f, a); }

#define VARIADIQUE(appel) \
    va_list a;            \
    va_start(a, f);       \
    int r = appel;        \
    va_end(a);            \
    return r
int printf(const char *f, ...) { VARIADIQUE(vfprintf(stdout, f, a)); }
int fprintf(FILE *s, const char *f, ...) { VARIADIQUE(vfprintf(s, f, a)); }
int sprintf(char *t, const char *f, ...) { VARIADIQUE(vsprintf(t, f, a)); }
int snprintf(char *t, size_t n, const char *f, ...) { VARIADIQUE(vsnprintf(t, n, f, a)); }
