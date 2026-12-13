// Flat C shims over the ORIGINAL libwebp for the dsp_pixel differential tests (yuv.c / yuv.h).
// Everything here only forwards to the original; no logic of its own beyond loops over inputs.
#include <stdint.h>
#include <string.h>

#include "src/dsp/yuv.h"
#include "src/dsp/dsp.h"
#include "src/webp/decode.h"

// ---- static-inline helpers of yuv.h ----
int shim_vp8_clip8(int v) { return VP8Clip8(v); }
int shim_mult_hi(int v, int c) { return MultHi(v, c); }
int shim_yuv_to_r(int y, int v) { return VP8YUVToR(y, v); }
int shim_yuv_to_g(int y, int u, int v) { return VP8YUVToG(y, u, v); }
int shim_yuv_to_b(int y, int u) { return VP8YUVToB(y, u); }
int shim_clip_uv(int uv, int rounding) { return VP8ClipUV(uv, rounding); }
int shim_rgb_to_y(int r, int g, int b, int rounding) { return VP8RGBToY(r, g, b, rounding); }
int shim_rgb_to_u(int r, int g, int b, int rounding) { return VP8RGBToU(r, g, b, rounding); }
int shim_rgb_to_v(int r, int g, int b, int rounding) { return VP8RGBToV(r, g, b, rounding); }

// fmt: 0 rgb, 1 bgr, 2 rgb565, 3 rgba4444, 4 argb, 5 bgra, 6 rgba
static const int kBpp[7] = {3, 3, 2, 2, 4, 4, 4};
int shim_yuv_bpp(int fmt) { return kBpp[fmt]; }

void shim_yuv_pixel(int fmt, int y, int u, int v, uint8_t* out) {
  switch (fmt) {
    case 0: VP8YuvToRgb(y, u, v, out); break;
    case 1: VP8YuvToBgr(y, u, v, out); break;
    case 2: VP8YuvToRgb565(y, u, v, out); break;
    case 3: VP8YuvToRgba4444(y, u, v, out); break;
    case 4: VP8YuvToArgb((uint8_t)y, (uint8_t)u, (uint8_t)v, out); break;
    case 5: VP8YuvToBgra((uint8_t)y, (uint8_t)u, (uint8_t)v, out); break;
    default: VP8YuvToRgba((uint8_t)y, (uint8_t)u, (uint8_t)v, out); break;
  }
}

// All 65536 (u, v) pairs for a fixed y: out[(u * 256 + v) * bpp ...].
void shim_yuv_cube(int fmt, int y, uint8_t* out) {
  int u, v;
  for (u = 0; u < 256; ++u) {
    for (v = 0; v < 256; ++v) {
      shim_yuv_pixel(fmt, y, u, v, out + (u * 256 + v) * kBpp[fmt]);
    }
  }
}

// All 65536 (g, b) pairs for a fixed r: out[(g * 256 + b) * 3 + {0,1,2}] = Y, U, V.
void shim_rgb_cube(int r, int rounding, uint8_t* out) {
  int g, b;
  for (g = 0; g < 256; ++g) {
    for (b = 0; b < 256; ++b) {
      uint8_t* o = out + (g * 256 + b) * 3;
      o[0] = VP8RGBToY(r, g, b, rounding);
      o[1] = VP8RGBToU(r, g, b, rounding);
      o[2] = VP8RGBToV(r, g, b, rounding);
    }
  }
}

// ---- samplers ----
int shim_sampler(int mode, const uint8_t* y, const uint8_t* u, const uint8_t* v,
                 uint8_t* dst, int len) {
  WebPInitSamplers();
  if (WebPSamplers[mode] == NULL) return 0;
  WebPSamplers[mode](y, u, v, dst, len);
  return 1;
}

int shim_sampler_plane(int mode, const uint8_t* y, int y_stride, const uint8_t* u,
                       const uint8_t* v, int uv_stride, uint8_t* dst, int dst_stride,
                       int width, int height) {
  WebPInitSamplers();
  if (WebPSamplers[mode] == NULL) return 0;
  WebPSamplerProcessPlane(y, y_stride, u, v, uv_stride, dst, dst_stride, width, height,
                          WebPSamplers[mode]);
  return 1;
}

// ---- ARGB -> YUV converters ----
void shim_convert_argb_to_y(const uint32_t* argb, uint8_t* y, int width) {
  WebPInitConvertARGBToYUV();
  WebPConvertARGBToY(argb, y, width);
}
void shim_convert_argb_to_uv(const uint32_t* argb, uint8_t* u, uint8_t* v, int src_width,
                             int do_store) {
  WebPInitConvertARGBToYUV();
  WebPConvertARGBToUV(argb, u, v, src_width, do_store);
}
void shim_convert_rgb_to_y(const uint8_t* rgb, uint8_t* y, int width, int step) {
  WebPInitConvertARGBToYUV();
  WebPConvertRGBToY(rgb, y, width, step);
}
void shim_convert_bgr_to_y(const uint8_t* bgr, uint8_t* y, int width, int step) {
  WebPInitConvertARGBToYUV();
  WebPConvertBGRToY(bgr, y, width, step);
}
void shim_convert_rgba32_to_uv(const uint16_t* rgb, uint8_t* u, uint8_t* v, int width) {
  WebPInitConvertARGBToYUV();
  WebPConvertRGBA32ToUV(rgb, u, v, width);
}

// ---- accumulate / import ----
void shim_accumulate_rgb(const uint8_t* r, const uint8_t* g, const uint8_t* b, int step,
                         int rgb_stride, uint16_t* dst, int width) {
  WebPInitGammaTables();
  WebPAccumulateRGB(r, g, b, step, rgb_stride, dst, width);
}
void shim_accumulate_rgba(const uint8_t* r, const uint8_t* g, const uint8_t* b,
                          const uint8_t* a, int rgb_stride, uint16_t* dst, int width) {
  WebPInitGammaTables();
  WebPAccumulateRGBA(r, g, b, a, rgb_stride, dst, width);
}

// r/g/b/a are byte offsets into src (a < 0: NULL a_ptr); dst_a may be NULL.
void shim_import_yuva(const uint8_t* src, int r, int g, int b, int a, int step,
                      int rgb_stride, int has_alpha, int width, int height,
                      uint16_t* tmp_rgb, int y_stride, int u_stride, int v_stride,
                      int a_stride, uint8_t* dst_y, uint8_t* dst_u, uint8_t* dst_v,
                      uint8_t* dst_a) {
  WebPInitConvertARGBToYUV();
  WebPInitAlphaProcessing();  // WebPExtractAlpha
  WebPImportYUVAFromRGBA(src + r, src + g, src + b, a < 0 ? NULL : src + a, step,
                         rgb_stride, has_alpha, width, height, tmp_rgb, y_stride,
                         u_stride, v_stride, a_stride, dst_y, dst_u, dst_v, dst_a);
}
void shim_import_yuva_last_line(const uint8_t* src, int r, int g, int b, int a, int step,
                                int has_alpha, int width, uint16_t* tmp_rgb, uint8_t* dst_y,
                                uint8_t* dst_u, uint8_t* dst_v, uint8_t* dst_a) {
  WebPInitConvertARGBToYUV();
  WebPInitAlphaProcessing();  // WebPExtractAlpha
  WebPImportYUVAFromRGBALastLine(src + r, src + g, src + b, a < 0 ? NULL : src + a, step,
                                 has_alpha, width, tmp_rgb, dst_y, dst_u, dst_v, dst_a);
}
