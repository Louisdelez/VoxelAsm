#ifndef _STDIO_H
#define _STDIO_H
#include <stdarg.h>
#include <stddef.h>
#include <sys/types.h>

#define EOF (-1)
#define BUFSIZ 1024
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2

typedef struct FILE FILE;
extern FILE *stdin, *stdout, *stderr;

int printf(const char *f, ...);
int fprintf(FILE *s, const char *f, ...);
int sprintf(char *t, const char *f, ...);
int snprintf(char *t, size_t n, const char *f, ...);
int vprintf(const char *f, va_list a);
int vfprintf(FILE *s, const char *f, va_list a);
int vsprintf(char *t, const char *f, va_list a);
int vsnprintf(char *t, size_t n, const char *f, va_list a);

int putchar(int c);
int puts(const char *s);
int fputc(int c, FILE *s);
int putc(int c, FILE *s);
int fputs(const char *t, FILE *s);
int fgetc(FILE *s);
int getc(FILE *s);
int getchar(void);
char *fgets(char *t, int n, FILE *s);
size_t fread(void *p, size_t t, size_t n, FILE *s);
size_t fwrite(const void *p, size_t t, size_t n, FILE *s);
FILE *fopen(const char *chemin, const char *mode);
int fclose(FILE *s);
int fflush(FILE *s);
int fseek(FILE *s, long pos, int depuis);
long ftell(FILE *s);
void rewind(FILE *s);
int feof(FILE *s);
int ferror(FILE *s);
void clearerr(FILE *s);
int remove(const char *chemin);
void perror(const char *s);
#endif
