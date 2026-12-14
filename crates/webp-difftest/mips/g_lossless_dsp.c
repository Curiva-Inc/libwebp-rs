// Case handlers for the original libwebp lossless_dsp code (build variant DSP). See runner.h for the handler contract.
//
// Buffer layouts (little endian, every array 4-byte aligned; the Rust test lays them out identically):
//   predictor      params [mode, t]        buf: u32 out | u32 left | u32 top[]       out = VP8LPredictors[mode](&left, top + t)
//   map32          params [y0, y1, w]      buf: u32 color_map[256] | u32 src[n] | u32 dst[n]       n = (y1 - y0) * w
//   map8           params [y0, y1, w]      buf: u32 color_map[256] | u8 src[n] | pad to 4 | u8 dst[n]
//   add_green      params [n]              buf: u32 src[n] | u32 dst[n]
//   tci            params [g2r, g2b, r2b, n]  buf: u32 src[n] | u32 dst[n]   (VP8LTransformColorInverse)
//   bgra_to_*      params [n, off]         buf: u32 src[n] | dst bytes (starting `off` bytes after the src array)
#include <string.h>

#include "runner.h"

#if defined(MIPS_VARIANT_DSP)
#include "src/dsp/lossless.h"
#include "src/dsp/lossless_common.h"

static void h_predictor(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  w[0] = VP8LPredictors[p[0]](&w[1], &w[2 + p[1]]);
}

static void h_map32(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  const int n = (p[1] - p[0]) * p[2];
  uint32_t* w = (uint32_t*)buf;
  const uint32_t* cmap = w;
  const uint32_t* src = w + 256;
  uint32_t* dst = w + 256 + n;
  VP8LMapColor32b(src, cmap, dst, p[0], p[1], p[2]);
}

static void h_map8(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  const int n = (p[1] - p[0]) * p[2];
  const uint32_t* cmap = (const uint32_t*)buf;
  const uint8_t* src = buf + 1024;
  uint8_t* dst = buf + 1024 + ((n + 3) & ~3);
  VP8LMapColor8b(src, cmap, dst, p[0], p[1], p[2]);
}

static void h_add_green(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  uint32_t* w = (uint32_t*)buf;
  VP8LAddGreenToBlueAndRed(w, p[0], w + p[0]);
}

static void h_tci(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)np;
  (void)len;
  VP8LMultipliers m;
  m.green_to_red = (uint8_t)p[0];
  m.green_to_blue = (uint8_t)p[1];
  m.red_to_blue = (uint8_t)p[2];
  uint32_t* w = (uint32_t*)buf;
  VP8LTransformColorInverse(&m, w, p[3], w + p[3]);
}

#define CONV_HANDLER(NAME, FN)                                                       \
  static void NAME(const int32_t* p, int np, uint8_t* buf, uint32_t len) {           \
    (void)np;                                                                        \
    (void)len;                                                                       \
    FN((const uint32_t*)buf, p[0], buf + 4 * p[0] + p[1]);                           \
  }
CONV_HANDLER(h_rgb, VP8LConvertBGRAToRGB)
CONV_HANDLER(h_rgba, VP8LConvertBGRAToRGBA)
CONV_HANDLER(h_rgba4444, VP8LConvertBGRAToRGBA4444)
CONV_HANDLER(h_rgb565, VP8LConvertBGRAToRGB565)
CONV_HANDLER(h_bgr, VP8LConvertBGRAToBGR)

// Reports where the lossless decoder dispatch pointers point (u32 addresses; the Rust test maps them to symbol names
// with nm). Order: VP8LPredictors[5..13], MapColor32b, MapColor8b, AddGreenToBlueAndRed, TransformColorInverse,
// ConvertBGRAToRGB, RGBA, RGBA4444, RGB565, BGR.
static void h_pointers(const int32_t* p, int np, uint8_t* buf, uint32_t len) {
  (void)p;
  (void)np;
  (void)len;
  uint32_t* v = (uint32_t*)buf;
  for (int i = 0; i < 9; ++i) v[i] = (uint32_t)(uintptr_t)VP8LPredictors[5 + i];
  v[9] = (uint32_t)(uintptr_t)VP8LMapColor32b;
  v[10] = (uint32_t)(uintptr_t)VP8LMapColor8b;
  v[11] = (uint32_t)(uintptr_t)VP8LAddGreenToBlueAndRed;
  v[12] = (uint32_t)(uintptr_t)VP8LTransformColorInverse;
  v[13] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGB;
  v[14] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGBA;
  v[15] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGBA4444;
  v[16] = (uint32_t)(uintptr_t)VP8LConvertBGRAToRGB565;
  v[17] = (uint32_t)(uintptr_t)VP8LConvertBGRAToBGR;
}

void mips_reg_lossless_dsp(void) {
  mips_register("dsp/pointers_dec", h_pointers);
  mips_register("dsp/predictor", h_predictor);
  mips_register("dsp/map32", h_map32);
  mips_register("dsp/map8", h_map8);
  mips_register("dsp/add_green", h_add_green);
  mips_register("dsp/tci", h_tci);
  mips_register("dsp/bgra_to_rgb", h_rgb);
  mips_register("dsp/bgra_to_rgba", h_rgba);
  mips_register("dsp/bgra_to_rgba4444", h_rgba4444);
  mips_register("dsp/bgra_to_rgb565", h_rgb565);
  mips_register("dsp/bgra_to_bgr", h_bgr);
}
#else
void mips_reg_lossless_dsp(void) {}
#endif
