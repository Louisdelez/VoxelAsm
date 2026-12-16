#ifndef _PTHREAD_H
#define _PTHREAD_H
#include <sys/types.h>
typedef struct pthread *pthread_t;
typedef struct { int _r; } pthread_attr_t;
typedef struct { volatile int etat; } pthread_mutex_t;
typedef struct { int _r; } pthread_mutexattr_t;
typedef struct { volatile int sequence; } pthread_cond_t;
typedef struct { int _r; } pthread_condattr_t;
#define PTHREAD_MUTEX_INITIALIZER { 0 }
#define PTHREAD_COND_INITIALIZER { 0 }
int pthread_create(pthread_t *f, const pthread_attr_t *a, void *(*debut)(void *), void *arg);
int pthread_join(pthread_t f, void **resultat);
_Noreturn void pthread_exit(void *resultat);
pthread_t pthread_self(void);
int pthread_equal(pthread_t a, pthread_t b);
int pthread_mutex_init(pthread_mutex_t *m, const pthread_mutexattr_t *a);
int pthread_mutex_destroy(pthread_mutex_t *m);
int pthread_mutex_lock(pthread_mutex_t *m);
int pthread_mutex_trylock(pthread_mutex_t *m);
int pthread_mutex_unlock(pthread_mutex_t *m);
int pthread_cond_init(pthread_cond_t *c, const pthread_condattr_t *a);
int pthread_cond_destroy(pthread_cond_t *c);
int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m);
int pthread_cond_signal(pthread_cond_t *c);
int pthread_cond_broadcast(pthread_cond_t *c);
#endif
