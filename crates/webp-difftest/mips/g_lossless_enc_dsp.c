// Case handlers for the original libwebp lossless_enc_mips_dsp_r2 code (build variant DSP). See runner.h for the
// handler contract.
//
// Buffer layouts (little endian, every array 4-byte aligned; the Rust test lays them out identically):
//   subtract_green  params [n]                         buf: u32 data[n]                (in place)
//   transform_color params [g2r, g2b, r2b, n]          buf: u32 data[n]                (in place)
//   collect_blue    params [stride, tw, th, g2b, r2b]  buf: u32 argb[stride * th] | u32 histo[256]
//   collect_red     params [stride, tw, th, g2r]       buf: u32 argb[stride * th] | u32 histo[256]
#include "runner.h"

#if defined(MIPS_VARIANT_DSP)
#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"

static void h_subtract_green(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  VP8LSubtractGreenFromBlueAndRed((uint32_t*)buf, p[0]);
}

static void h_transform_color(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  VP8LMultipliers m;
  m.green_to_red = (uint8_t)p[0];
  m.green_to_blue = (uint8_t)p[1];
  m.red_to_blue = (uint8_t)p[2];
  VP8LTransformColor(&m, (uint32_t*)buf, p[3]);
}

static void h_collect_blue(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LCollectColorBlueTransforms(w, p[0], p[1], p[2], p[3], p[4], w + p[0] * p[2]);
}

static void h_collect_red(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LCollectColorRedTransforms(w, p[0], p[1], p[2], p[3], w + p[0] * p[2]);
}

// Reports where the lossless encoder dispatch pointers point (u32 addresses; the Rust test maps them to symbol names
// with nm). Order: SubtractGreenFromBlueAndRed, TransformColor, CollectColorBlueTransforms, CollectColorRedTransforms,
// then the MIPS32 ones that are active in this variant too: FastSLog2Slow, FastLog2Slow, ExtraCost,
// GetEntropyUnrefined, GetCombinedEntropyUnrefined, AddVector, AddVectorEq.
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p;
  (void)np;
  (void)len;
  uint32_t* v = (uint32_t*)buf;
  v[0] = (uint32_t)(uintptr_t)VP8LSubtractGreenFromBlueAndRed;
  v[1] = (uint32_t)(uintptr_t)VP8LTransformColor;
  v[2] = (uint32_t)(uintptr_t)VP8LCollectColorBlueTransforms;
  v[3] = (uint32_t)(uintptr_t)VP8LCollectColorRedTransforms;
  v[4] = (uint32_t)(uintptr_t)VP8LFastSLog2Slow;
  v[5] = (uint32_t)(uintptr_t)VP8LFastLog2Slow;
  v[6] = (uint32_t)(uintptr_t)VP8LExtraCost;
  v[7] = (uint32_t)(uintptr_t)VP8LGetEntropyUnrefined;
  v[8] = (uint32_t)(uintptr_t)VP8LGetCombinedEntropyUnrefined;
  v[9] = (uint32_t)(uintptr_t)VP8LAddVector;
  v[10] = (uint32_t)(uintptr_t)VP8LAddVectorEq;
}

void mips_reg_lossless_enc_dsp(void) {
  mips_register("dsp/pointers_enc", h_pointers);
  mips_register("dsp/subtract_green", h_subtract_green);
  mips_register("dsp/transform_color", h_transform_color);
  mips_register("dsp/collect_blue", h_collect_blue);
  mips_register("dsp/collect_red", h_collect_red);
}
#else
void mips_reg_lossless_enc_dsp(void) {}
#endif
