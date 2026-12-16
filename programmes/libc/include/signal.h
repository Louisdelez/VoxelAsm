#ifndef _SIGNAL_H
#define _SIGNAL_H
#include <sys/types.h>
typedef void (*sighandler_t)(int);
typedef int sig_atomic_t;
#define SIG_DFL ((sighandler_t)0)
#define SIG_IGN ((sighandler_t)1)
#define SIG_ERR ((sighandler_t)-1)
#define SIGTERM 1
#define SIGINT 1
#define SIGKILL 2
#define SIGSEGV 3
#define SIGBUS 3
#define SIGILL 4
#define SIGTRAP 4
#define SIGFPE 5
#define SIGUSR1 6
#define SIGUSR2 7
#define SIGABRT 2
sighandler_t signal(int s, sighandler_t f);
int raise(int s);
int kill(pid_t pid, int s);
#endif
