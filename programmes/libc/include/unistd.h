#ifndef _UNISTD_H
#define _UNISTD_H
#include <sys/types.h>
#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2
ssize_t write(int fd, const void *p, size_t n);
ssize_t read(int fd, void *p, size_t n);
int close(int fd);
off_t lseek(int fd, off_t pos, int depuis);
pid_t getpid(void);
unsigned sleep(unsigned s);
int usleep(useconds_t us);
_Noreturn void _exit(int code);
int unlink(const char *chemin);
int rmdir(const char *chemin);
int sched_yield(void);
#endif
