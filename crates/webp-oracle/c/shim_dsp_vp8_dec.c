// Flat shims over the original libwebp VP8 decoder DSP function pointers (dec.c, dec_clip_tables.c), used by
// webp-difftest. The oracle is built scalar-only, so after VP8DspInit() the pointers hold the *_C versions.
#include <stdint.h>
#include <stddef.h>

#include "src/dec/common_dec.h"
#include "src/dsp/dsp.h"

void shim_vp8dec_init(void) { VP8DspInit(); }

void shim_vp8dec_transform(const int16_t* in, uint8_t* dst, int do_two) {
  VP8Transform(in, dst, do_two);
}
void shim_vp8dec_transform_ac3(const int16_t* in, uint8_t* dst) {
  VP8TransformAC3(in, dst);
}
void shim_vp8dec_transform_uv(const int16_t* in, uint8_t* dst) {
  VP8TransformUV(in, dst);
}
void shim_vp8dec_transform_dc(const int16_t* in, uint8_t* dst) {
  VP8TransformDC(in, dst);
}
void shim_vp8dec_transform_dcuv(const int16_t* in, uint8_t* dst) {
  VP8TransformDCUV(in, dst);
}
void shim_vp8dec_transform_wht(const int16_t* in, int16_t* out) {
  VP8TransformWHT(in, out);
}

void shim_vp8dec_pred_luma4(int mode, uint8_t* dst) { VP8PredLuma4[mode](dst); }
void shim_vp8dec_pred_luma16(int mode, uint8_t* dst) { VP8PredLuma16[mode](dst); }
void shim_vp8dec_pred_chroma8(int mode, uint8_t* dst) { VP8PredChroma8[mode](dst); }

void shim_vp8dec_simple_vfilter16(uint8_t* p, int stride, int thresh) {
  VP8SimpleVFilter16(p, stride, thresh);
}
void shim_vp8dec_simple_hfilter16(uint8_t* p, int stride, int thresh) {
  VP8SimpleHFilter16(p, stride, thresh);
}
void shim_vp8dec_simple_vfilter16i(uint8_t* p, int stride, int thresh) {
  VP8SimpleVFilter16i(p, stride, thresh);
}
void shim_vp8dec_simple_hfilter16i(uint8_t* p, int stride, int thresh) {
  VP8SimpleHFilter16i(p, stride, thresh);
}

// which: 0 VFilter16, 1 HFilter16, 2 VFilter16i, 3 HFilter16i
void shim_vp8dec_filter16(int which, uint8_t* p, int stride, int thresh,
                          int ithresh, int hev_t) {
  switch (which) {
    case 0: VP8VFilter16(p, stride, thresh, ithresh, hev_t); break;
    case 1: VP8HFilter16(p, stride, thresh, ithresh, hev_t); break;
    case 2: VP8VFilter16i(p, stride, thresh, ithresh, hev_t); break;
    default: VP8HFilter16i(p, stride, thresh, ithresh, hev_t); break;
  }
}
// which: 0 VFilter8, 1 HFilter8, 2 VFilter8i, 3 HFilter8i
void shim_vp8dec_filter8(int which, uint8_t* u, uint8_t* v, int stride,
                         int thresh, int ithresh, int hev_t) {
  switch (which) {
    case 0: VP8VFilter8(u, v, stride, thresh, ithresh, hev_t); break;
    case 1: VP8HFilter8(u, v, stride, thresh, ithresh, hev_t); break;
    case 2: VP8VFilter8i(u, v, stride, thresh, ithresh, hev_t); break;
    default: VP8HFilter8i(u, v, stride, thresh, ithresh, hev_t); break;
  }
}

void shim_vp8dec_dither_combine8x8(const uint8_t* dither, uint8_t* dst,
                                   int dst_stride) {
  VP8DitherCombine8x8(dither, dst, dst_stride);
}

// Clip tables (index may be negative).
int shim_vp8dec_kabs0(int i) { return VP8kabs0[i]; }
int shim_vp8dec_ksclip1(int i) { return VP8ksclip1[i]; }
int shim_vp8dec_ksclip2(int i) { return VP8ksclip2[i]; }
int shim_vp8dec_kclip1(int i) { return VP8kclip1[i]; }
