// Case handlers for the original libwebp dec_msa code (build variant MSA). See runner.h for the handler contract.
// Every function MSA's VP8DspInitMSA installs is called through its libwebp dispatch pointer (after the MIPS32 init,
// the MSA init overrides them).
//
// Buffer layouts (shared with crates/webp-difftest/tests/mips_msa_dec.rs):
//   transforms : coefficients (int16[64], 128 bytes) then the 8-row work area (8 * BPS bytes); dst = buf + 128.
//   WHT        : input (int16[16], 32 bytes) then output (int16[256], 512 bytes).
//   filters    : plane u (1024 bytes) then plane v (1024 bytes); the filtered edge is at (row 4, col 4) of each
//                plane (params[0] = stride): p = plane + 4 * stride + 4.
//   predictors : 20 rows of BPS bytes; params = {mode, d} with d the byte offset of the C `dst` pointer.
// The handler works on a 16-byte aligned copy of the case buffer (the case buffers themselves are only 4-byte
// aligned); alignment of `dst` inside the work area is then exactly the Rust test's `d` / plane offsets.
#include "runner.h"

#if defined(MIPS_VARIANT_MSA)
#include <string.h>

#include "src/dsp/dsp.h"

#define COEFS_BYTES 128
#define PLANE 1024
#define SCRATCH_MAX 4096

static uint8_t scratch[SCRATCH_MAX] __attribute__((aligned(16)));

static uint8_t* enter(const uint8_t* buf, uint32_t len) {
  if (len > SCRATCH_MAX) for (;;) {}  // harness bug: never happens
  memcpy(scratch, buf, len);
  return scratch;
}
static void leave(uint8_t* buf, uint32_t len) { memcpy(buf, scratch, len); }

#define BEGIN uint8_t* b = enter(buf, len); (void)n
#define END leave(buf, len)

static void h_transform(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8Transform((const int16_t*)b, b + COEFS_BYTES, p[0]);
  END;
}
static void h_transform_wht(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  (void)p;
  VP8TransformWHT((const int16_t*)b, (int16_t*)(b + 32));
  END;
}
static void h_transform_dc(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  (void)p;
  VP8TransformDC((const int16_t*)b, b + COEFS_BYTES);
  END;
}
static void h_transform_ac3(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  (void)p;
  VP8TransformAC3((const int16_t*)b, b + COEFS_BYTES);
  END;
}

// Predictors: params = {mode, d}.
static void h_pred_luma4(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8PredLuma4[p[0]](b + p[1]);
  END;
}
static void h_pred_chroma8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8PredChroma8[p[0]](b + p[1]);
  END;
}
static void h_pred_luma16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8PredLuma16[p[0]](b + p[1]);
  END;
}

#define PTR(plane) (b + (plane) * PLANE + 4 * p[0] + 4)

static void h_vfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8VFilter16(PTR(0), p[0], p[1], p[2], p[3]);
  END;
}
static void h_hfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8HFilter16(PTR(0), p[0], p[1], p[2], p[3]);
  END;
}
static void h_vfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8VFilter16i(PTR(0), p[0], p[1], p[2], p[3]);
  END;
}
static void h_hfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8HFilter16i(PTR(0), p[0], p[1], p[2], p[3]);
  END;
}
static void h_vfilter8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8VFilter8(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
  END;
}
static void h_hfilter8(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8HFilter8(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
  END;
}
static void h_vfilter8i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8VFilter8i(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
  END;
}
static void h_hfilter8i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8HFilter8i(PTR(0), PTR(1), p[0], p[1], p[2], p[3]);
  END;
}
static void h_simple_vfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8SimpleVFilter16(PTR(0), p[0], p[1]);
  END;
}
static void h_simple_hfilter16(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8SimpleHFilter16(PTR(0), p[0], p[1]);
  END;
}
static void h_simple_vfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8SimpleVFilter16i(PTR(0), p[0], p[1]);
  END;
}
static void h_simple_hfilter16i(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  BEGIN;
  VP8SimpleHFilter16i(PTR(0), p[0], p[1]);
  END;
}

// Debug aid: stores the addresses the dispatch pointers hold (u32, little endian) so that a test can check them
// against the symbol table of the runner (they must be the static dec_msa.c functions, not the *_C ones).
// Order: VP8TransformWHT, VP8Transform, VP8TransformDC, VP8TransformAC3, 12 loop filters (V16 H16 V16i H16i V8 H8 V8i
// H8i, simple V16 H16 V16i H16i), PredLuma4[0,1,2,4,6], PredLuma16[0..6], PredChroma8[0..6].
static void h_dispatch_ptrs(const int32_t* p, int n, uint8_t* buf, uint32_t len) {
  uint32_t v[43];
  int k = 0, i;
  (void)p; (void)n; (void)len;
  v[k++] = (uint32_t)(uintptr_t)VP8TransformWHT;
  v[k++] = (uint32_t)(uintptr_t)VP8Transform;
  v[k++] = (uint32_t)(uintptr_t)VP8TransformDC;
  v[k++] = (uint32_t)(uintptr_t)VP8TransformAC3;
  v[k++] = (uint32_t)(uintptr_t)VP8VFilter16;
  v[k++] = (uint32_t)(uintptr_t)VP8HFilter16;
  v[k++] = (uint32_t)(uintptr_t)VP8VFilter16i;
  v[k++] = (uint32_t)(uintptr_t)VP8HFilter16i;
  v[k++] = (uint32_t)(uintptr_t)VP8VFilter8;
  v[k++] = (uint32_t)(uintptr_t)VP8HFilter8;
  v[k++] = (uint32_t)(uintptr_t)VP8VFilter8i;
  v[k++] = (uint32_t)(uintptr_t)VP8HFilter8i;
  v[k++] = (uint32_t)(uintptr_t)VP8SimpleVFilter16;
  v[k++] = (uint32_t)(uintptr_t)VP8SimpleHFilter16;
  v[k++] = (uint32_t)(uintptr_t)VP8SimpleVFilter16i;
  v[k++] = (uint32_t)(uintptr_t)VP8SimpleHFilter16i;
  v[k++] = (uint32_t)(uintptr_t)VP8PredLuma4[0];
  v[k++] = (uint32_t)(uintptr_t)VP8PredLuma4[1];
  v[k++] = (uint32_t)(uintptr_t)VP8PredLuma4[2];
  v[k++] = (uint32_t)(uintptr_t)VP8PredLuma4[4];
  v[k++] = (uint32_t)(uintptr_t)VP8PredLuma4[6];
  for (i = 0; i < 7; ++i) v[k++] = (uint32_t)(uintptr_t)VP8PredLuma16[i];
  for (i = 0; i < 7; ++i) v[k++] = (uint32_t)(uintptr_t)VP8PredChroma8[i];
  memcpy(buf, v, sizeof(v) < len ? sizeof(v) : len);
}

void mips_reg_dec_msa(void) {
  mips_register("msa/DispatchPtrs", h_dispatch_ptrs);
  mips_register("msa/VP8Transform", h_transform);
  mips_register("msa/VP8TransformWHT", h_transform_wht);
  mips_register("msa/VP8TransformDC", h_transform_dc);
  mips_register("msa/VP8TransformAC3", h_transform_ac3);
  mips_register("msa/VP8PredLuma4", h_pred_luma4);
  mips_register("msa/VP8PredChroma8", h_pred_chroma8);
  mips_register("msa/VP8PredLuma16", h_pred_luma16);
  mips_register("msa/VP8VFilter16", h_vfilter16);
  mips_register("msa/VP8HFilter16", h_hfilter16);
  mips_register("msa/VP8VFilter16i", h_vfilter16i);
  mips_register("msa/VP8HFilter16i", h_hfilter16i);
  mips_register("msa/VP8VFilter8", h_vfilter8);
  mips_register("msa/VP8HFilter8", h_hfilter8);
  mips_register("msa/VP8VFilter8i", h_vfilter8i);
  mips_register("msa/VP8HFilter8i", h_hfilter8i);
  mips_register("msa/VP8SimpleVFilter16", h_simple_vfilter16);
  mips_register("msa/VP8SimpleHFilter16", h_simple_hfilter16);
  mips_register("msa/VP8SimpleVFilter16i", h_simple_vfilter16i);
  mips_register("msa/VP8SimpleHFilter16i", h_simple_hfilter16i);
}
#else
void mips_reg_dec_msa(void) {}
#endif
