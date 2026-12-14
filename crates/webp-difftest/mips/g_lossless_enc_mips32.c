// Case handlers for the original libwebp lossless_enc_mips32 code (build variant MIPS32). See runner.h for the handler
// contract.
//
// Buffer layouts (little endian, every array 4-byte aligned; the Rust test lays them out identically):
//   slog2         params [n]       buf: u32 v[n] | u32 out[2 * n]   (out[2i] = low, out[2i+1] = high word of VP8LFastSLog2Slow(v[i]))
//   log2          params [n]       buf: u32 v[n] | u32 out[n]       (VP8LFastLog2Slow)
//   extra_cost    params [length]  buf: u32 pop[length] | u32 out
//   entropy       params [length, mask]  buf: u32 x[length] | u32 out[12]
//   combined      params [length, mask]  buf: u32 x[length] | u32 y[length] | u32 out[12]
//                 (mask != 0 zeroes the two entropy words in the output)
//                 out = entropy lo, entropy hi, sum, nonzeros, max_val, nonzero_code, counts[0], counts[1],
//                       streaks[0][0], streaks[0][1], streaks[1][0], streaks[1][1]
//   add_vector    params [size]    buf: u32 a[size] | u32 b[size] | u32 out[size]
//   add_vector_eq params [size]    buf: u32 a[size] | u32 out[size]  (out is also the second input)
#include <string.h>

#include "runner.h"

#if defined(MIPS_VARIANT_MIPS32)
#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"

static void h_slog2(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  for (int i = 0; i < p[0]; ++i) {
    const uint64_t r = VP8LFastSLog2Slow(w[i]);
    w[p[0] + 2 * i] = (uint32_t)r;
    w[p[0] + 2 * i + 1] = (uint32_t)(r >> 32);
  }
}

static void h_log2(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  for (int i = 0; i < p[0]; ++i) w[p[0] + i] = VP8LFastLog2Slow(w[i]);
}

static void h_extra_cost(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  w[p[0]] = VP8LExtraCost(w, p[0]);
}

static void put_entropy(const VP8LBitEntropy* e, const VP8LStreaks* s, uint32_t* o) {
  o[0] = (uint32_t)e->entropy;
  o[1] = (uint32_t)(e->entropy >> 32);
  o[2] = e->sum;
  o[3] = (uint32_t)e->nonzeros;
  o[4] = e->max_val;
  o[5] = e->nonzero_code;
  o[6] = (uint32_t)s->counts[0];
  o[7] = (uint32_t)s->counts[1];
  o[8] = (uint32_t)s->streaks[0][0];
  o[9] = (uint32_t)s->streaks[0][1];
  o[10] = (uint32_t)s->streaks[1][0];
  o[11] = (uint32_t)s->streaks[1][1];
}

static void h_entropy(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LBitEntropy e;
  VP8LStreaks s;
  memset(&e, 0xa5, sizeof(e));
  memset(&s, 0xa5, sizeof(s));
  VP8LGetEntropyUnrefined(w, p[0], &e, &s);
  put_entropy(&e, &s, w + p[0]);
  if (p[1]) w[p[0]] = w[p[0] + 1] = 0;
}

static void h_combined(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LBitEntropy e;
  VP8LStreaks s;
  memset(&e, 0xa5, sizeof(e));
  memset(&s, 0xa5, sizeof(s));
  VP8LGetCombinedEntropyUnrefined(w, w + p[0], p[0], &e, &s);
  put_entropy(&e, &s, w + 2 * p[0]);
  if (p[1]) w[2 * p[0]] = w[2 * p[0] + 1] = 0;
}

static void h_add_vector(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LAddVector(w, w + p[0], w + 2 * p[0], p[0]);
}

static void h_add_vector_eq(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LAddVectorEq(w, w + p[0], p[0]);
}

// Reports where the lossless encoder dispatch pointers point (u32 addresses; the Rust test maps them to symbol names
// with nm). Order: FastSLog2Slow, FastLog2Slow, ExtraCost, GetEntropyUnrefined, GetCombinedEntropyUnrefined, AddVector,
// AddVectorEq.
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p;
  (void)np;
  (void)len;
  uint32_t* v = (uint32_t*)buf;
  v[0] = (uint32_t)(uintptr_t)VP8LFastSLog2Slow;
  v[1] = (uint32_t)(uintptr_t)VP8LFastLog2Slow;
  v[2] = (uint32_t)(uintptr_t)VP8LExtraCost;
  v[3] = (uint32_t)(uintptr_t)VP8LGetEntropyUnrefined;
  v[4] = (uint32_t)(uintptr_t)VP8LGetCombinedEntropyUnrefined;
  v[5] = (uint32_t)(uintptr_t)VP8LAddVector;
  v[6] = (uint32_t)(uintptr_t)VP8LAddVectorEq;
}

void mips_reg_lossless_enc_mips32(void) {
  mips_register("mips32/pointers", h_pointers);
  mips_register("mips32/slog2", h_slog2);
  mips_register("mips32/log2", h_log2);
  mips_register("mips32/extra_cost", h_extra_cost);
  mips_register("mips32/entropy", h_entropy);
  mips_register("mips32/combined_entropy", h_combined);
  mips_register("mips32/add_vector", h_add_vector);
  mips_register("mips32/add_vector_eq", h_add_vector_eq);
}
#else
void mips_reg_lossless_enc_mips32(void) {}
#endif
