// Case handlers for the original libwebp lossless_msa.c and lossless_enc_msa.c code (build variant MSA). See runner.h
// for the handler contract.
//
// Buffer layouts (little endian, every array 4-byte aligned; the Rust test lays them out identically). Every buffer
// carries 16 trailing guard bytes: the MSA code loads a whole vector for the last 1..3 pixels (it reads, never stores,
// past the end of the array), so the C reads stay inside the case buffer.
//   add_green       params [n]                   buf: u32 src[n] | u32 dst[n] | guard
//   tci             params [g2r, g2b, r2b, n]    buf: u32 src[n] | u32 dst[n] | guard    (VP8LTransformColorInverse)
//   bgra_to_*       params [n, off]              buf: u32 src[n] | dst bytes (starting `off` bytes after the src array) | guard
//   subtract_green  params [n]                   buf: u32 data[n] | guard                (in place)
//   transform_color params [g2r, g2b, r2b, n]    buf: u32 data[n] | guard                (in place)
#include "runner.h"

#if defined(MIPS_VARIANT_MSA)
#include <stdint.h>

#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"

static void h_add_green(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  uint32_t* w = (uint32_t*)buf;
  (void)np; (void)len;
  VP8LAddGreenToBlueAndRed(w, p[0], w + p[0]);
}

static void h_tci(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  VP8LMultipliers m;
  uint32_t* w = (uint32_t*)buf;
  (void)np; (void)len;
  m.green_to_red = (uint8_t)p[0];
  m.green_to_blue = (uint8_t)p[1];
  m.red_to_blue = (uint8_t)p[2];
  VP8LTransformColorInverse(&m, w, p[3], w + p[3]);
}

#define CONV_HANDLER(NAME, FN)                                             \
  static void NAME(const int32_t* p, int np, uint8_t* buf, uint32_t len) { \
    (void)np; (void)len;                                                   \
    FN((const uint32_t*)buf, p[0], buf + 4 * p[0] + p[1]);                 \
  }
CONV_HANDLER(h_rgb, VP8LConvertBGRAToRGB)
CONV_HANDLER(h_rgba, VP8LConvertBGRAToRGBA)
CONV_HANDLER(h_bgr, VP8LConvertBGRAToBGR)

static void h_subtract_green(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np; (void)len;
  VP8LSubtractGreenFromBlueAndRed((uint32_t*)buf, p[0]);
}

static void h_transform_color(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  VP8LMultipliers m;
  (void)np; (void)len;
  m.green_to_red = (uint8_t)p[0];
  m.green_to_blue = (uint8_t)p[1];
  m.red_to_blue = (uint8_t)p[2];
  VP8LTransformColor(&m, (uint32_t*)buf, p[3]);
}

// Reports where the lossless dispatch pointers point (u32 addresses; the Rust test maps them to symbol names with nm).
// Order: VP8LConvertBGRAToRGBA, VP8LConvertBGRAToBGR, VP8LConvertBGRAToRGB, VP8LAddGreenToBlueAndRed,
// VP8LTransformColorInverse, VP8LSubtractGreenFromBlueAndRed, VP8LTransformColor, then (to show what MSA does NOT
// override) VP8LConvertBGRAToRGBA4444, VP8LConvertBGRAToRGB565, VP8LMapColor32b, VP8LMapColor8b, VP8LPredictors[5].
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  uint32_t* v = (uint32_t*)buf;
  (void)p; (void)np; (void)len;
  v[0] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGBA;
  v[1] = (uint32_t)(uintptr_t)VP8LConvertBGRAToBGR;
  v[2] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGB;
  v[3] = (uint32_t)(uintptr_t)VP8LAddGreenToBlueAndRed;
  v[4] = (uint32_t)(uintptr_t)VP8LTransformColorInverse;
  v[5] = (uint32_t)(uintptr_t)VP8LSubtractGreenFromBlueAndRed;
  v[6] = (uint32_t)(uintptr_t)VP8LTransformColor;
  v[7] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGBA4444;
  v[8] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGB565;
  v[9] = (uint32_t)(uintptr_t)VP8LMapColor32b;
  v[10] = (uint32_t)(uintptr_t)VP8LMapColor8b;
  v[11] = (uint32_t)(uintptr_t)VP8LPredictors[5];
}

void mips_reg_lossless_msa(void) {
  mips_register("msa/add_green", h_add_green);
  mips_register("msa/tci", h_tci);
  mips_register("msa/bgra_to_rgb", h_rgb);
  mips_register("msa/bgra_to_rgba", h_rgba);
  mips_register("msa/bgra_to_bgr", h_bgr);
  mips_register("msa/subtract_green", h_subtract_green);
  mips_register("msa/transform_color", h_transform_color);
  mips_register("msa/pointers_lossless", h_pointers);
}
#else
void mips_reg_lossless_msa(void) {}
#endif
