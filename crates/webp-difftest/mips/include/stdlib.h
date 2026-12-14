#ifndef MIPS_RT_STDLIB_H
#define MIPS_RT_STDLIB_H
#include <stddef.h>
void* malloc(size_t n);
void* calloc(size_t n, size_t m);
void* realloc(void* p, size_t n);
void free(void* p);
void abort(void);
static inline int abs(int x) { return x < 0 ? -x : x; }
#endif
