// Minimal freestanding runtime for the MIPS oracle runner: Linux o32 syscalls, a bump allocator and the handful of
// libc functions the libwebp dsp/utils sources reference. Runs under qemu-user (qemu-mipsel-static).
#include <stddef.h>
#include <stdint.h>

#define SYS_exit_group 4246
#define SYS_read 4003
#define SYS_write 4004

static long sys3(long n, long a, long b, long c) {
  register long v0 __asm__("$2") = n;
  register long a0 __asm__("$4") = a;
  register long a1 __asm__("$5") = b;
  register long a2 __asm__("$6") = c;
  register long a3 __asm__("$7");
  __asm__ volatile("syscall"
                   : "+r"(v0), "=r"(a3)
                   : "r"(a0), "r"(a1), "r"(a2)
                   : "memory", "$1", "$3", "$8", "$9", "$10", "$11", "$12", "$13", "$14", "$15", "$24", "$25", "hi",
                     "lo");
  return v0;
}

long rt_read(int fd, void* p, unsigned long n) { return sys3(SYS_read, fd, (long)p, (long)n); }
long rt_write(int fd, const void* p, unsigned long n) { return sys3(SYS_write, fd, (long)p, (long)n); }
void rt_exit(int code) {
  sys3(SYS_exit_group, code, 0, 0);
  for (;;) {
  }
}

__attribute__((optnone, noinline)) void* memcpy(void* d, const void* s, size_t n) {
  uint8_t* dd = (uint8_t*)d;
  const uint8_t* ss = (const uint8_t*)s;
  while (n--) *dd++ = *ss++;
  return d;
}
__attribute__((optnone, noinline)) void* memmove(void* d, const void* s, size_t n) {
  uint8_t* dd = (uint8_t*)d;
  const uint8_t* ss = (const uint8_t*)s;
  if (dd < ss) {
    while (n--) *dd++ = *ss++;
  } else {
    dd += n;
    ss += n;
    while (n--) *--dd = *--ss;
  }
  return d;
}
__attribute__((optnone, noinline)) void* memset(void* d, int c, size_t n) {
  uint8_t* dd = (uint8_t*)d;
  while (n--) *dd++ = (uint8_t)c;
  return d;
}
__attribute__((optnone, noinline)) int memcmp(const void* a, const void* b, size_t n) {
  const uint8_t* x = (const uint8_t*)a;
  const uint8_t* y = (const uint8_t*)b;
  for (; n; --n, ++x, ++y) {
    if (*x != *y) return *x - *y;
  }
  return 0;
}
size_t strlen(const char* s) {
  size_t n = 0;
  while (s[n]) ++n;
  return n;
}

// 192 MiB arena (zero-initialised .bss, touched lazily); free() is a no-op.
static uint8_t arena[192u << 20] __attribute__((aligned(16)));
static size_t arena_used;
void* malloc(size_t n) {
  n = (n + 15u) & ~(size_t)15u;
  if (n > sizeof(arena) - arena_used) return 0;
  void* p = arena + arena_used;
  arena_used += n;
  return p;
}
void* calloc(size_t n, size_t m) { return malloc(n * m); }  // arena memory is zero-initialised and never reused
void* realloc(void* p, size_t n) {
  void* q = malloc(n);
  if (p && q) memcpy(q, p, n);
  return q;
}
void free(void* p) { (void)p; }
void abort(void) { rt_exit(134); }

int main(void);
void __start(void) { rt_exit(main()); }

// log(): the MIPS32 lossless-encoder code calls libm's log() (only for v >= 256 or so). Freestanding build, so this is
// a small stand-in: argument reduction to [sqrt(1/2), sqrt(2)) and the atanh series in double arithmetic. It is not
// glibc's log (results can differ in the last bit); the Rust port's f64::ln has the same property, see the report.
double log(double x) {
  if (!(x > 0)) return x == 0 ? -1.0 / 0.0 : 0.0 / 0.0;
  union {
    double d;
    uint64_t u;
  } v = {x};
  int e = (int)((v.u >> 52) & 0x7ff) - 1023;
  v.u = (v.u & 0x000fffffffffffffull) | 0x3ff0000000000000ull;  // mantissa in [1, 2)
  double m = v.d;
  if (m > 1.4142135623730951) {
    m *= 0.5;
    ++e;
  }
  const double s = (m - 1.0) / (m + 1.0);
  const double s2 = s * s;
  double sum = 0.0;
  for (int k = 41; k >= 1; k -= 2) sum = sum * s2 + 1.0 / k;  // 1/41 .. 1/1 (Horner in s^2)
  const double ln2_hi = 6.93147180369123816490e-01, ln2_lo = 1.90821492927058770002e-10;
  return (e * ln2_hi) + (2.0 * s * sum + e * ln2_lo);
}
double pow(double x, double y) {
  (void)x;
  (void)y;
  abort();
  return 0;
}

#if defined(MIPS_VARIANT_MSA)
// The MSA variant is hard-float with 64-bit FPRs; Zig's compiler-rt build for that CPU is not usable here, so the three
// 64-bit helpers the dsp sources reference (never executed by the oracle cases) are provided directly.
uint64_t __udivdi3(uint64_t n, uint64_t d) {
  uint64_t q = 0, r = 0;
  if (d == 0) return 0;
  for (int i = 63; i >= 0; --i) {
    r = (r << 1) | ((n >> i) & 1);
    if (r >= d) {
      r -= d;
      q |= (uint64_t)1 << i;
    }
  }
  return q;
}
double __floatundidf(uint64_t v) { return (double)(uint32_t)(v >> 32) * 4294967296.0 + (double)(uint32_t)v; }
uint64_t __fixunsdfdi(double d) {
  if (d <= 0) return 0;
  const uint32_t hi = (uint32_t)(d / 4294967296.0);
  const uint32_t lo = (uint32_t)(d - (double)hi * 4294967296.0);
  return ((uint64_t)hi << 32) | lo;
}
#endif
