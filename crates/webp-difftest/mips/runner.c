// Case runner. Reads a case file on stdin, runs every case through the original libwebp MIPS code (as selected by the
// libwebp dispatch tables for this build variant) and writes one line per case on stdout: the FNV-1a/64 hash of the
// case buffer after the call (or, in dump mode, the buffer as hex).
//
// Case file (little endian): u32 magic 'MCAS', u32 dump, then records
//   u32 name_len, name bytes (padded to 4), u32 nparams, i32 params[nparams], u32 buf_len, buf bytes (padded to 4).
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "runner.h"

long rt_read(int fd, void* p, unsigned long n);
long rt_write(int fd, const void* p, unsigned long n);

#define MAX_FUNCS 512
static struct {
  const char* name;
  mips_case_fn fn;
} g_funcs[MAX_FUNCS];
static int g_nfuncs;

void mips_register(const char* name, mips_case_fn fn) {
  if (g_nfuncs < MAX_FUNCS) {
    g_funcs[g_nfuncs].name = name;
    g_funcs[g_nfuncs].fn = fn;
    ++g_nfuncs;
  }
}

static void put(const char* s, unsigned n) { rt_write(1, s, n); }

static uint32_t rd32(const uint8_t** p) {
  uint32_t v = (*p)[0] | ((uint32_t)(*p)[1] << 8) | ((uint32_t)(*p)[2] << 16) | ((uint32_t)(*p)[3] << 24);
  *p += 4;
  return v;
}

static void put_hex(uint64_t v, int digits, char* out) {
  static const char hex[] = "0123456789abcdef";
  for (int i = digits - 1; i >= 0; --i) {
    out[i] = hex[v & 15];
    v >>= 4;
  }
}

// Registration entry points of the case groups (one per C file group; each is compiled in only for the variants whose
// libwebp code it exercises, see `cargo xtask-env build-mips-oracle`).
MIPS_GROUPS(MIPS_DECLARE_GROUP)

// Pipeline self-test handler: buf[i] = buf[i] * params[0] + params[1] (mod 256).
static void selftest_affine(const int32_t* params, int nparams, uint8_t* buf, uint32_t buf_len) {
  (void)nparams;
  for (uint32_t i = 0; i < buf_len; ++i) buf[i] = (uint8_t)(buf[i] * params[0] + params[1]);
}

int main(void) {
  mips_register("selftest/affine", selftest_affine);
  MIPS_GROUPS(MIPS_CALL_GROUP)
  mips_init_libwebp();

  size_t cap = 0, len = 0;
  uint8_t* in = NULL;
  // Read stdin fully into the arena (grown by doubling).
  cap = 1u << 20;
  in = (uint8_t*)malloc(cap);
  for (;;) {
    if (len == cap) {
      size_t ncap = cap * 2;
      uint8_t* nin = (uint8_t*)malloc(ncap);
      if (!nin) return 3;
      memcpy(nin, in, len);
      in = nin;
      cap = ncap;
    }
    long r = rt_read(0, in + len, cap - len);
    if (r <= 0) break;
    len += (size_t)r;
  }
  const uint8_t* p = in;
  const uint8_t* end = in + len;
  if (len < 8) return 2;
  if (rd32(&p) != 0x5341434du) return 2;
  const uint32_t dump = rd32(&p);
  while (p + 4 <= end) {
    const uint32_t name_len = rd32(&p);
    const char* name = (const char*)p;
    p += (name_len + 3u) & ~3u;
    const uint32_t nparams = rd32(&p);
    int32_t params[32];
    if (nparams > 32) return 4;
    for (uint32_t i = 0; i < nparams; ++i) params[i] = (int32_t)rd32(&p);
    const uint32_t buf_len = rd32(&p);
    uint8_t* buf = (uint8_t*)p;  // the input buffer is mutated in place; records are consumed once
    p += (buf_len + 3u) & ~3u;
    mips_case_fn fn = NULL;
    for (int i = 0; i < g_nfuncs; ++i) {
      if (strlen(g_funcs[i].name) == name_len && memcmp(g_funcs[i].name, name, name_len) == 0) {
        fn = g_funcs[i].fn;
        break;
      }
    }
    char line[32];
    if (fn == NULL) {
      put("MISSING\n", 8);
      continue;
    }
    fn(params, (int)nparams, buf, buf_len);
    if (dump) {
      char hx[2];
      for (uint32_t i = 0; i < buf_len; ++i) {
        put_hex(buf[i], 2, hx);
        put(hx, 2);
      }
      put("\n", 1);
    } else {
      uint64_t h = 0xcbf29ce484222325ull;
      for (uint32_t i = 0; i < buf_len; ++i) {
        h ^= buf[i];
        h *= 0x100000001b3ull;
      }
      put_hex(h, 16, line);
      line[16] = '\n';
      put(line, 17);
    }
  }
  return 0;
}
