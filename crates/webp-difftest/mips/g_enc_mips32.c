// Case handlers for the original libwebp enc_mips32 code (build variant MIPS32). See runner.h for the handler contract.
//
// Every handler calls the libwebp function through its dispatch pointer (set by VP8EncDspInit -> VP8EncDspInitMIPS32).
// Buffer layouts (all offsets are multiples of 4; BPS = 32) are mirrored by crates/webp-difftest/tests/mips_enc32.rs:
//   ITransform   : params {do_two};  ref[4*BPS] | in[32 x i16] | dst[4*BPS]
//   FTransform   : params {};        src[4*BPS] | ref[4*BPS]   | out[16 x i16]
//   FTransform2  : params {};        src[4*BPS] | ref[4*BPS]   | out[32 x i16]
//   Quantize*    : params {which};   in[32 x i16] | out[32 x i16] | q[16 x u16] | iq[16 x u16] | bias[16 x u32]
//                                    | zthresh[16 x u32] | sharpen[16 x u16] | ret[i32]
//                  which: 0 VP8EncQuantizeBlock, 1 VP8EncQuantize2Blocks, 2 VP8EncQuantizeBlockWHT
//   SSE*/Disto*  : params {};        a[16*BPS] | b[16*BPS] | w[16 x u16] | ret[i32]
#include <stdint.h>
#include <string.h>

#include "runner.h"

#include "src/dsp/dsp.h"
#include "src/enc/vp8i_enc.h"
#include "src/enc/cost_enc.h"
#if defined(MIPS_VARIANT_MIPS32)

static void h_itransform(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  VP8ITransform(buf, (const int16_t*)(buf + 4 * BPS), buf + 4 * BPS + 64, p[0]);
}

static void h_ftransform(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p; (void)np; (void)len;
  VP8FTransform(buf, buf + 4 * BPS, (int16_t*)(buf + 8 * BPS));
}

static void h_ftransform2(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p; (void)np; (void)len;
  VP8FTransform2(buf, buf + 4 * BPS, (int16_t*)(buf + 8 * BPS));
}

static void h_quantize(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  VP8Matrix m;
  memcpy(m.q, buf + 128, 32);
  memcpy(m.iq, buf + 160, 32);
  memcpy(m.bias, buf + 192, 64);
  memcpy(m.zthresh, buf + 256, 64);
  memcpy(m.sharpen, buf + 320, 32);
  int16_t* in = (int16_t*)buf;
  int16_t* out = (int16_t*)(buf + 64);
  int ret = 0;
  switch (p[0]) {
    case 0: ret = VP8EncQuantizeBlock(in, out, &m); break;
    case 1: ret = VP8EncQuantize2Blocks(in, out, &m); break;
    default: ret = VP8EncQuantizeBlockWHT(in, out, &m); break;
  }
  memcpy(buf + 352, &ret, 4);
}

#define METRIC_HANDLER(NAME, CALL)                                                       \
  static void NAME(const int32_t* p, int np, uint8_t* buf, uint32_t len) {               \
    (void)p; (void)np; (void)len;                                                        \
    const uint8_t* a = buf;                                                              \
    const uint8_t* b = buf + 16 * BPS;                                                   \
    const uint16_t* w = (const uint16_t*)(buf + 32 * BPS);                               \
    int ret = CALL;                                                                      \
    (void)w;                                                                             \
    memcpy(buf + 32 * BPS + 32, &ret, 4);                                                \
  }
METRIC_HANDLER(h_sse16x16, VP8SSE16x16(a, b))
METRIC_HANDLER(h_sse16x8, VP8SSE16x8(a, b))
METRIC_HANDLER(h_sse8x8, VP8SSE8x8(a, b))
METRIC_HANDLER(h_sse4x4, VP8SSE4x4(a, b))
METRIC_HANDLER(h_disto4x4, VP8TDisto4x4(a, b, w))
METRIC_HANDLER(h_disto16x16, VP8TDisto16x16(a, b, w))

// Reports which functions the dispatch pointers point at (u32 addresses; the Rust test maps them to symbol names with nm).
// Order: ITransform, FTransform, FTransform2, EncQuantizeBlock, EncQuantize2Blocks, EncQuantizeBlockWHT, TDisto4x4,
// TDisto16x16, SSE16x16, SSE8x8, SSE16x8, SSE4x4, GetResidualCost, SetResidualCoeffs
extern void VP8EncDspCostInit(void);
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p; (void)np; (void)len;
  VP8EncDspCostInit();
  uint32_t v[14];
  v[0] = (uint32_t)(uintptr_t)VP8ITransform;
  v[1] = (uint32_t)(uintptr_t)VP8FTransform;
  v[2] = (uint32_t)(uintptr_t)VP8FTransform2;
  v[3] = (uint32_t)(uintptr_t)VP8EncQuantizeBlock;
  v[4] = (uint32_t)(uintptr_t)VP8EncQuantize2Blocks;
  v[5] = (uint32_t)(uintptr_t)VP8EncQuantizeBlockWHT;
  v[6] = (uint32_t)(uintptr_t)VP8TDisto4x4;
  v[7] = (uint32_t)(uintptr_t)VP8TDisto16x16;
  v[8] = (uint32_t)(uintptr_t)VP8SSE16x16;
  v[9] = (uint32_t)(uintptr_t)VP8SSE8x8;
  v[10] = (uint32_t)(uintptr_t)VP8SSE16x8;
  v[11] = (uint32_t)(uintptr_t)VP8SSE4x4;
  v[12] = (uint32_t)(uintptr_t)VP8GetResidualCost;
  v[13] = (uint32_t)(uintptr_t)VP8SetResidualCoeffs;
  memcpy(buf, v, sizeof(v));
}

void mips_reg_enc_mips32(void) {
  mips_register("mips32/Pointers", h_pointers);
  mips_register("mips32/ITransform", h_itransform);
  mips_register("mips32/FTransform", h_ftransform);
  mips_register("mips32/FTransform2", h_ftransform2);
  mips_register("mips32/Quantize", h_quantize);
  mips_register("mips32/SSE16x16", h_sse16x16);
  mips_register("mips32/SSE16x8", h_sse16x8);
  mips_register("mips32/SSE8x8", h_sse8x8);
  mips_register("mips32/SSE4x4", h_sse4x4);
  mips_register("mips32/Disto4x4", h_disto4x4);
  mips_register("mips32/Disto16x16", h_disto16x16);
}
#else
// Reports which functions the dispatch pointers point at (u32 addresses; the Rust test maps them to symbol names with nm).
// Order: ITransform, FTransform, FTransform2, EncQuantizeBlock, EncQuantize2Blocks, EncQuantizeBlockWHT, TDisto4x4,
// TDisto16x16, SSE16x16, SSE8x8, SSE16x8, SSE4x4, GetResidualCost, SetResidualCoeffs
extern void VP8EncDspCostInit(void);
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p; (void)np; (void)len;
  VP8EncDspCostInit();
  uint32_t v[14];
  v[0] = (uint32_t)(uintptr_t)VP8ITransform;
  v[1] = (uint32_t)(uintptr_t)VP8FTransform;
  v[2] = (uint32_t)(uintptr_t)VP8FTransform2;
  v[3] = (uint32_t)(uintptr_t)VP8EncQuantizeBlock;
  v[4] = (uint32_t)(uintptr_t)VP8EncQuantize2Blocks;
  v[5] = (uint32_t)(uintptr_t)VP8EncQuantizeBlockWHT;
  v[6] = (uint32_t)(uintptr_t)VP8TDisto4x4;
  v[7] = (uint32_t)(uintptr_t)VP8TDisto16x16;
  v[8] = (uint32_t)(uintptr_t)VP8SSE16x16;
  v[9] = (uint32_t)(uintptr_t)VP8SSE8x8;
  v[10] = (uint32_t)(uintptr_t)VP8SSE16x8;
  v[11] = (uint32_t)(uintptr_t)VP8SSE4x4;
  v[12] = (uint32_t)(uintptr_t)VP8GetResidualCost;
  v[13] = (uint32_t)(uintptr_t)VP8SetResidualCoeffs;
  memcpy(buf, v, sizeof(v));
}

void mips_reg_enc_mips32(void) {
  mips_register("mips32/Pointers", h_pointers);}
#endif
