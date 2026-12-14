// Case handlers for the original libwebp enc_dsp code (build variant DSP). See runner.h for the handler contract.
//
// Every handler copies the case buffer into an aligned scratch area (the asm uses aligned lw/sw in places), calls the
// libwebp dispatch pointer (which points at the DSP R2 code after mips_init_libwebp()), and copies the whole scratch
// area back. The buffer layouts are documented next to each handler and mirrored in tests/mips_encdsp.rs.
#include "runner.h"
#include <string.h>

#include "src/dsp/dsp.h"
#include "src/enc/vp8i_enc.h"

#if defined(MIPS_VARIANT_DSP)

#define BPS_ 32
#define SCRATCH_SIZE 8192
static uint8_t g_scratch[SCRATCH_SIZE] __attribute__((aligned(16)));

#define IN_SCRATCH(buf, len) memcpy(g_scratch, (buf), (len))
#define OUT_SCRATCH(buf, len) memcpy((buf), g_scratch, (len))

static void put_i32(uint8_t* p, int v) { memcpy(p, &v, 4); }

// buf: src[4*BPS] ref[4*BPS] out[16 x i16]
static void h_ftransform(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams;
  IN_SCRATCH(buf, len);
  VP8FTransform(g_scratch, g_scratch + 4 * BPS_, (int16_t*)(g_scratch + 8 * BPS_));
  OUT_SCRATCH(buf, len);
}

// params: do_two. buf: ref[4*BPS] in[32 x i16] dst[4*BPS]
static void h_itransform(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  IN_SCRATCH(buf, len);
  VP8ITransform(g_scratch, (const int16_t*)(g_scratch + 4 * BPS_), g_scratch + 4 * BPS_ + 64, params[0]);
  OUT_SCRATCH(buf, len);
}

// buf: in[256 x i16] out[16 x i16]
static void h_ftransform_wht(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams;
  IN_SCRATCH(buf, len);
  VP8FTransformWHT((const int16_t*)g_scratch, (int16_t*)(g_scratch + 512));
  OUT_SCRATCH(buf, len);
}

// buf: a[4*BPS] b[4*BPS] w[16 x u16] result[i32]
static void h_tdisto4x4(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams;
  IN_SCRATCH(buf, len);
  int r = VP8TDisto4x4(g_scratch, g_scratch + 4 * BPS_, (const uint16_t*)(g_scratch + 8 * BPS_));
  OUT_SCRATCH(buf, len);
  put_i32(buf + 8 * BPS_ + 32, r);
}

// buf: a[16*BPS] b[16*BPS] w[16 x u16] result[i32]
static void h_tdisto16x16(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams;
  IN_SCRATCH(buf, len);
  int r = VP8TDisto16x16(g_scratch, g_scratch + 16 * BPS_, (const uint16_t*)(g_scratch + 32 * BPS_));
  OUT_SCRATCH(buf, len);
  put_i32(buf + 32 * BPS_ + 32, r);
}

// SSE: buf: a[16*BPS] b[16*BPS] result[i32]
#define SSE_HANDLER(NAME, FN)                                                                  \
  static void NAME(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {          \
    (void)params; (void)nparams;                                                               \
    IN_SCRATCH(buf, len);                                                                      \
    int r = FN(g_scratch, g_scratch + 16 * BPS_);                                              \
    OUT_SCRATCH(buf, len);                                                                     \
    put_i32(buf + 32 * BPS_, r);                                                               \
  }
SSE_HANDLER(h_sse16x16, VP8SSE16x16)
SSE_HANDLER(h_sse16x8, VP8SSE16x8)
SSE_HANDLER(h_sse8x8, VP8SSE8x8)
SSE_HANDLER(h_sse4x4, VP8SSE4x4)

#define PRED_SIZE (56 * BPS_)
// params: has_left, has_top. buf: dst[PRED_SIZE] left[32] (left[-1] at index 0) top[32]
static void h_pred_luma16(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  IN_SCRATCH(buf, len);
  uint8_t* left = g_scratch + PRED_SIZE;
  uint8_t* top = g_scratch + PRED_SIZE + 32;
  VP8EncPredLuma16(g_scratch, params[0] ? left + 1 : NULL, params[1] ? top : NULL);
  OUT_SCRATCH(buf, len);
}
static void h_pred_chroma8(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  IN_SCRATCH(buf, len);
  uint8_t* left = g_scratch + PRED_SIZE;
  uint8_t* top = g_scratch + PRED_SIZE + 32;
  VP8EncPredChroma8(g_scratch, params[0] ? left + 1 : NULL, params[1] ? top : NULL);
  OUT_SCRATCH(buf, len);
}
// buf: dst[PRED_SIZE] top[16] (top[-5] at index 0, so C's top = index 5)
static void h_pred_luma4(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams;
  IN_SCRATCH(buf, len);
  VP8EncPredLuma4(g_scratch, g_scratch + PRED_SIZE + 5);
  OUT_SCRATCH(buf, len);
}

// Matrix layout (224 bytes): q[16] u16, iq[16] u16, bias[16] u32, zthresh[16] u32, sharpen[16] u16.
static void load_matrix(VP8Matrix* m, const uint8_t* p) {
  memcpy(m->q, p, 32);
  memcpy(m->iq, p + 32, 32);
  memcpy(m->bias, p + 64, 64);
  memcpy(m->zthresh, p + 128, 64);
  memcpy(m->sharpen, p + 192, 32);
}
#define MATRIX_BYTES 224

// params: nblocks (1 or 2), which (0 = QuantizeBlock/2Blocks, 1 = QuantizeBlockWHT).
// buf: in[16*nblocks x i16] out[16*nblocks x i16] matrix[224] result[i32]
static void h_quantize(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  const int nb = params[0];
  static VP8Matrix mtx;
  IN_SCRATCH(buf, len);
  int16_t* in = (int16_t*)g_scratch;
  int16_t* out = (int16_t*)(g_scratch + 32 * nb);
  load_matrix(&mtx, g_scratch + 64 * nb);
  int r;
  if (params[1]) {
    r = VP8EncQuantizeBlockWHT(in, out, &mtx);
  } else if (nb == 1) {
    r = VP8EncQuantizeBlock(in, out, &mtx);
  } else {
    r = VP8EncQuantize2Blocks(in, out, &mtx);
  }
  OUT_SCRATCH(buf, len);
  put_i32(buf + 64 * nb + MATRIX_BYTES, r);
}

// params: start_block, end_block. buf: ref[16*BPS] pred[16*BPS] histo{max_value,last_non_zero}[2 x i32]
static void h_collect_histogram(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)nparams;
  IN_SCRATCH(buf, len);
  VP8Histogram histo;
  histo.max_value = -1;
  histo.last_non_zero = -1;
  VP8CollectHistogram(g_scratch, g_scratch + 16 * BPS_, params[0], params[1], &histo);
  OUT_SCRATCH(buf, len);
  put_i32(buf + 32 * BPS_, histo.max_value);
  put_i32(buf + 32 * BPS_ + 4, histo.last_non_zero);
}

// Reports which functions the dispatch pointers point at (u32 addresses in order: FTransform, FTransform2,
// FTransformWHT, ITransform, TDisto4x4, TDisto16x16, EncPredLuma16, EncPredChroma8, EncPredLuma4, SSE16x16, SSE8x8,
// SSE16x8, SSE4x4, EncQuantizeBlock, EncQuantize2Blocks, EncQuantizeBlockWHT, CollectHistogram, Mean16x4, Copy4x4,
// Copy16x8). The Rust test maps the addresses to symbol names of the runner ELF.
static void h_pointers(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams; (void)len;
  const void* v[20] = {(const void*)VP8FTransform, (const void*)VP8FTransform2, (const void*)VP8FTransformWHT,
                       (const void*)VP8ITransform, (const void*)VP8TDisto4x4, (const void*)VP8TDisto16x16,
                       (const void*)VP8EncPredLuma16, (const void*)VP8EncPredChroma8, (const void*)VP8EncPredLuma4,
                       (const void*)VP8SSE16x16, (const void*)VP8SSE8x8, (const void*)VP8SSE16x8,
                       (const void*)VP8SSE4x4, (const void*)VP8EncQuantizeBlock, (const void*)VP8EncQuantize2Blocks,
                       (const void*)VP8EncQuantizeBlockWHT, (const void*)VP8CollectHistogram,
                       (const void*)VP8Mean16x4, (const void*)VP8Copy4x4, (const void*)VP8Copy16x8};
  uint32_t a[20];
  for (int i = 0; i < 20; ++i) a[i] = (uint32_t)(uintptr_t)v[i];
  memcpy(buf, a, sizeof(a));
}

void mips_reg_enc_dsp(void) {
  mips_register("dsp/Pointers", h_pointers);
  mips_register("dsp/VP8FTransform", h_ftransform);
  mips_register("dsp/VP8ITransform", h_itransform);
  mips_register("dsp/VP8FTransformWHT", h_ftransform_wht);
  mips_register("dsp/VP8TDisto4x4", h_tdisto4x4);
  mips_register("dsp/VP8TDisto16x16", h_tdisto16x16);
  mips_register("dsp/VP8SSE16x16", h_sse16x16);
  mips_register("dsp/VP8SSE16x8", h_sse16x8);
  mips_register("dsp/VP8SSE8x8", h_sse8x8);
  mips_register("dsp/VP8SSE4x4", h_sse4x4);
  mips_register("dsp/VP8EncPredLuma16", h_pred_luma16);
  mips_register("dsp/VP8EncPredChroma8", h_pred_chroma8);
  mips_register("dsp/VP8EncPredLuma4", h_pred_luma4);
  mips_register("dsp/VP8EncQuantize", h_quantize);
  mips_register("dsp/VP8CollectHistogram", h_collect_histogram);
}
#else
// Reports which functions the dispatch pointers point at (u32 addresses in order: FTransform, FTransform2,
// FTransformWHT, ITransform, TDisto4x4, TDisto16x16, EncPredLuma16, EncPredChroma8, EncPredLuma4, SSE16x16, SSE8x8,
// SSE16x8, SSE4x4, EncQuantizeBlock, EncQuantize2Blocks, EncQuantizeBlockWHT, CollectHistogram, Mean16x4, Copy4x4,
// Copy16x8). The Rust test maps the addresses to symbol names of the runner ELF.
static void h_pointers(const int32_t* params, int nparams, uint8_t* buf, uint32_t len) {
  (void)params; (void)nparams; (void)len;
  const void* v[20] = {(const void*)VP8FTransform, (const void*)VP8FTransform2, (const void*)VP8FTransformWHT,
                       (const void*)VP8ITransform, (const void*)VP8TDisto4x4, (const void*)VP8TDisto16x16,
                       (const void*)VP8EncPredLuma16, (const void*)VP8EncPredChroma8, (const void*)VP8EncPredLuma4,
                       (const void*)VP8SSE16x16, (const void*)VP8SSE8x8, (const void*)VP8SSE16x8,
                       (const void*)VP8SSE4x4, (const void*)VP8EncQuantizeBlock, (const void*)VP8EncQuantize2Blocks,
                       (const void*)VP8EncQuantizeBlockWHT, (const void*)VP8CollectHistogram,
                       (const void*)VP8Mean16x4, (const void*)VP8Copy4x4, (const void*)VP8Copy16x8};
  uint32_t a[20];
  for (int i = 0; i < 20; ++i) a[i] = (uint32_t)(uintptr_t)v[i];
  memcpy(buf, a, sizeof(a));
}

void mips_reg_enc_dsp(void) {
  mips_register("dsp/Pointers", h_pointers);}
#endif
