#ifndef _TIME_H
#define _TIME_H
#include <sys/types.h>
#define CLOCKS_PER_SEC 1000000L
#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 1
typedef int clockid_t;
struct timespec { time_t tv_sec; long tv_nsec; };
struct tm { int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday, tm_isdst; };
time_t time(time_t *t);
clock_t clock(void);
int clock_gettime(clockid_t horloge, struct timespec *t);
int nanosleep(const struct timespec *d, struct timespec *reste);
struct tm *gmtime(const time_t *t);
struct tm *gmtime_r(const time_t *t, struct tm *r);
#endif
