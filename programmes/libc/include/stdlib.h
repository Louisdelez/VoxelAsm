#ifndef _STDLIB_H
#define _STDLIB_H
#include <stddef.h>

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#define RAND_MAX 0x7fffffff

typedef struct { int quot, rem; } div_t;
typedef struct { long quot, rem; } ldiv_t;

void *malloc(size_t n);
void *calloc(size_t n, size_t t);
void *realloc(void *p, size_t n);
void free(void *p);
_Noreturn void exit(int code);
_Noreturn void _Exit(int code);
_Noreturn void abort(void);
int atexit(void (*f)(void));
int atoi(const char *s);
long atol(const char *s);
long long atoll(const char *s);
double atof(const char *s);
long strtol(const char *s, char **fin, int base);
unsigned long strtoul(const char *s, char **fin, int base);
long long strtoll(const char *s, char **fin, int base);
unsigned long long strtoull(const char *s, char **fin, int base);
double strtod(const char *s, char **fin);
int abs(int x);
long labs(long x);
long long llabs(long long x);
div_t div(int a, int b);
ldiv_t ldiv(long a, long b);
void qsort(void *base, size_t n, size_t taille, int (*cmp)(const void *, const void *));
void *bsearch(const void *cle, const void *base, size_t n, size_t taille, int (*cmp)(const void *, const void *));
int rand(void);
void srand(unsigned graine);
char *getenv(const char *nom);
int system(const char *commande);
#endif
